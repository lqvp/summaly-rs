use crate::{
    config::Config,
    summary::{Player, Summary},
};
use anyhow::{Context, anyhow};
use futures_util::StreamExt;
use http::{
    HeaderMap,
    header::{ACCEPT, ACCEPT_LANGUAGE, CONTENT_TYPE, LOCATION, ORIGIN, USER_AGENT},
};
use regex::Regex;
#[cfg(not(target_arch = "wasm32"))]
use reqwest::{Client, redirect::Policy};
use scraper::{Html, Selector};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;
use url::Url;

#[derive(Clone, Copy)]
enum FetchMethod {
    Get,
    Head,
}

enum ProbeResult {
    Exists,
    Missing,
    Inconclusive,
}

#[derive(Clone, Copy)]
struct FetchHeaders<'a> {
    accept: Option<&'a str>,
    user_agent: &'a str,
    origin: Option<&'a str>,
    lang: Option<&'a str>,
}

struct TransportResponse {
    status: u16,
    headers: HeaderMap,
    body: Vec<u8>,
}

#[derive(Clone)]
pub struct Summarizer {
    config: Config,
}

impl Summarizer {
    pub fn new(config: Config) -> anyhow::Result<Self> {
        Ok(Self { config })
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn pinned_client(
        &self,
        url: &Url,
        addresses: &[std::net::SocketAddr],
    ) -> anyhow::Result<Client> {
        let host = url
            .host_str()
            .ok_or_else(|| anyhow!("URL host is required"))?;
        let builder = Client::builder()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_millis(self.config.response_timeout_ms))
            .timeout(Duration::from_millis(self.config.operation_timeout_ms));
        let builder = if addresses.is_empty() {
            builder
        } else {
            builder.resolve_to_addrs(host, addresses)
        };
        Ok(builder.build()?)
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn fetch_once(
        &self,
        url: &Url,
        method: FetchMethod,
        headers: FetchHeaders<'_>,
        limit: usize,
    ) -> anyhow::Result<TransportResponse> {
        let addresses = validate_public_target(url, self.config.allow_private_networks).await?;
        let client = self.pinned_client(url, &addresses)?;
        let method = match method {
            FetchMethod::Get => reqwest::Method::GET,
            FetchMethod::Head => reqwest::Method::HEAD,
        };
        let mut request = client
            .request(method, url.clone())
            .header(USER_AGENT, headers.user_agent);
        if let Some(origin) = headers.origin {
            request = request.header(ORIGIN, origin);
        }
        if let Some(accept) = headers.accept {
            request = request.header(ACCEPT, accept);
        }
        if let Some(lang) = valid_lang(headers.lang) {
            request = request.header(ACCEPT_LANGUAGE, lang);
        }

        let response = request.send().await?;
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        // Redirect bodies are never used; skip reading them so a stalled
        // body cannot prevent following the redirect.
        let body = if (300..400).contains(&status) {
            Vec::new()
        } else {
            read_body_limited(response, limit).await?
        };
        Ok(TransportResponse {
            status,
            headers,
            body,
        })
    }

    #[cfg(target_arch = "wasm32")]
    async fn fetch_once(
        &self,
        url: &Url,
        method: FetchMethod,
        headers: FetchHeaders<'_>,
        limit: usize,
    ) -> anyhow::Result<TransportResponse> {
        validate_public_target(url, self.config.allow_private_networks).await?;
        let request_headers = worker::Headers::new();
        request_headers
            .set(USER_AGENT.as_str(), headers.user_agent)
            .map_err(|error| anyhow!(error.to_string()))?;
        if let Some(origin) = headers.origin {
            request_headers
                .set(ORIGIN.as_str(), origin)
                .map_err(|error| anyhow!(error.to_string()))?;
        }
        if let Some(accept) = headers.accept {
            request_headers
                .set(ACCEPT.as_str(), accept)
                .map_err(|error| anyhow!(error.to_string()))?;
        }
        if let Some(lang) = valid_lang(headers.lang) {
            request_headers
                .set(ACCEPT_LANGUAGE.as_str(), lang)
                .map_err(|error| anyhow!(error.to_string()))?;
        }

        let method = match method {
            FetchMethod::Get => worker::Method::Get,
            FetchMethod::Head => worker::Method::Head,
        };
        let mut init = worker::RequestInit::new();
        init.with_method(method)
            .with_redirect(worker::RequestRedirect::Manual)
            .with_headers(request_headers);
        let request = worker::Request::new_with_init(url.as_str(), &init)
            .map_err(|error| anyhow!(error.to_string()))?;
        let signal = worker::AbortSignal::from(worker::web_sys::AbortSignal::timeout_with_u32(
            self.config.operation_timeout_ms.min(u32::MAX as u64) as u32,
        ));
        let mut response = worker::Fetch::Request(request)
            .send_with_signal(&signal)
            .await
            .map_err(|error| anyhow!(error.to_string()))?;
        let status = response.status_code();
        let headers = worker_headers_to_http(response.headers());
        // Redirect bodies are never used; skip reading them so a stalled
        // body cannot prevent following the redirect.
        let body = if (300..400).contains(&status) {
            Vec::new()
        } else {
            read_worker_body_limited(&mut response, limit).await?
        };
        Ok(TransportResponse {
            status,
            headers,
            body,
        })
    }

    pub async fn summarize(&self, input_url: &str, lang: Option<&str>) -> anyhow::Result<Summary> {
        let url = Url::parse(input_url).context("invalid URL")?;
        validate_public_target(&url, self.config.allow_private_networks).await?;

        let mut partial_plugin: Option<Summary> = None;
        if let Some(result) = crate::plugins::summarize(self, &url, lang).await {
            match result {
                Ok(summary)
                    if summary
                        .title
                        .as_deref()
                        .is_some_and(|title| !title.trim().is_empty()) =>
                {
                    return Ok(summary);
                }
                // A plugin result without a title is degraded, but its player,
                // medias and thumbnail may not be recoverable from the generic
                // HTML extraction, so keep it for merging or as a last resort.
                Ok(summary) => {
                    tracing::warn!(%url, "built-in site module returned no title");
                    partial_plugin = Some(summary);
                }
                Err(error) => tracing::warn!(%url, %error, "built-in site module failed"),
            }
        }

        let general = async {
            // Some sites (notably x.com) answer bot fetchers with a bare
            // SPA shell at random, depending on which edge node serves the
            // request. A thin successful result (no description, thumbnail,
            // player or medias) is likely such a shell, so refetch a couple
            // of times and keep the first rich result. Error statuses are
            // stable answers and are never retried.
            const MAX_ATTEMPTS: usize = 3;
            let mut thin_fallback: Option<Summary> = None;
            let mut last_error: Option<anyhow::Error> = None;
            let mut picked: Option<Summary> = None;

            for attempt in 0..MAX_ATTEMPTS {
                let fetched = match self.fetch_html(&url, lang).await {
                    Ok(fetched) => fetched,
                    Err(error) => {
                        last_error = Some(error);
                        break;
                    }
                };
                let error_status = !(200..300).contains(&fetched.status);
                let parsed = parse_general(&fetched.final_url, &fetched.body, &fetched.headers)
                    // Challenge/interstitial titles are only meaningless on error
                    // statuses; a 200 page owns its title even when it looks like one.
                    .filter(|summary| {
                        !error_status || !is_interstitial_title(summary.title.as_deref())
                    });
                let Some(mut summary) = parsed else {
                    last_error = Some(anyhow!("HTTP status {}: failed summarize", fetched.status));
                    break;
                };
                if error_status {
                    // Best effort for error statuses: keep the preview but refresh it sooner.
                    summary.cache_max_age = Some(summary.cache_max_age.unwrap_or(3600).min(3600));
                }
                summary.url = fetched.final_url.to_string();

                // Enrich before judging thinness: an oEmbed link may become
                // a player (making the result rich and not worth retrying),
                // or may yield nothing (photo type, invalid html), in which
                // case the page is thin and retrying is worthwhile.
                let mut summary = self
                    .enrich_oembed_and_icon(&fetched.final_url, summary)
                    .await;
                summary.sanitize_urls();

                if !error_status && is_thin_summary(&summary) && attempt + 1 < MAX_ATTEMPTS {
                    thin_fallback = Some(summary);
                    continue;
                }
                picked = Some(summary);
                break;
            }

            let summary = match (picked, thin_fallback, last_error) {
                (Some(summary), _, _) => summary,
                (None, Some(thin), _) => thin,
                (None, None, Some(error)) => return Err(error),
                (None, None, None) => return Err(anyhow!("fetch failed")),
            };
            Ok::<Summary, anyhow::Error>(summary)
        }
        .await;

        match (general, partial_plugin) {
            (Ok(mut summary), plugin) => {
                if let Some(plugin) = plugin {
                    if summary.player.url.is_none() {
                        summary.player = plugin.player;
                    }
                    if summary.medias.is_none() {
                        summary.medias = plugin.medias;
                    }
                    if summary.thumbnail.is_none() {
                        summary.thumbnail = plugin.thumbnail;
                    }
                    if summary.description.is_none() {
                        summary.description = plugin.description;
                    }
                    // Sensitivity must never be downgraded by merging.
                    summary.sensitive = summary.sensitive || plugin.sensitive;
                    summary.sanitize_urls();
                }
                Ok(cap_thin_cache_age(summary))
            }
            (Err(_), Some(mut plugin)) => {
                // A titleless plugin fallback is degraded; refresh it sooner.
                plugin.cache_max_age = Some(plugin.cache_max_age.unwrap_or(3600).min(3600));
                Ok(cap_thin_cache_age(plugin))
            }
            (Err(error), None) => Err(error),
        }
    }

    async fn enrich_oembed_and_icon(&self, page_url: &Url, mut summary: Summary) -> Summary {
        let oembed_url = summary
            .extra
            .get("__oembedUrl")
            .and_then(|value| value.as_str())
            .and_then(|href| page_url.join(href).ok());
        summary.extra.remove("__oembedUrl");

        if let Some(oembed_url) = oembed_url
            && let Some(player) = self.fetch_oembed_player(&oembed_url).await
        {
            summary.player = player;
        }

        if let Some(icon) = summary.icon.clone()
            && !self.head_exists(&icon).await
        {
            summary.icon = None;
        }
        summary
    }

    async fn fetch_html(&self, url: &Url, lang: Option<&str>) -> anyhow::Result<FetchedPage> {
        self.fetch_text_impl(
            url,
            FetchHeaders {
                accept: Some("text/html,application/xhtml+xml"),
                user_agent: &self.config.user_agent.clone(),
                origin: None,
                lang,
            },
            self.config.follow_redirects,
            false,
        )
        .await
    }

    pub(crate) fn twitch_player_parent(&self) -> Option<&str> {
        self.config.twitch_player_parent.as_deref()
    }

    pub(crate) async fn fetch_text(
        &self,
        url: &Url,
        lang: Option<&str>,
        accept: &str,
        user_agent: &str,
        follow_redirects: bool,
    ) -> anyhow::Result<FetchedPage> {
        self.fetch_text_impl(
            url,
            FetchHeaders {
                accept: Some(accept),
                user_agent,
                origin: None,
                lang,
            },
            follow_redirects,
            true,
        )
        .await
    }

    pub(crate) async fn fetch_text_with_origin(
        &self,
        url: &Url,
        lang: Option<&str>,
        accept: &str,
        user_agent: &str,
        origin: &str,
        follow_redirects: bool,
    ) -> anyhow::Result<FetchedPage> {
        self.fetch_text_impl(
            url,
            FetchHeaders {
                accept: Some(accept),
                user_agent,
                origin: Some(origin),
                lang,
            },
            follow_redirects,
            true,
        )
        .await
    }

    async fn fetch_text_impl(
        &self,
        url: &Url,
        headers: FetchHeaders<'_>,
        follow_redirects: bool,
        strict_status: bool,
    ) -> anyhow::Result<FetchedPage> {
        let mut current = url.clone();
        for redirect_count in 0..=10 {
            let response = self
                .fetch_once(
                    &current,
                    FetchMethod::Get,
                    headers,
                    self.config.content_length_limit,
                )
                .await?;
            if (300..400).contains(&response.status) && follow_redirects {
                let Some(location) = response.headers.get(LOCATION) else {
                    return Err(anyhow!("redirect without location"));
                };
                let location = location.to_str().context("invalid redirect location")?;
                current = current.join(location).context("invalid redirect URL")?;
                validate_url_scheme(&current)?;
                if redirect_count == 10 {
                    return Err(anyhow!("too many redirects"));
                }
                continue;
            }

            if strict_status && !(200..300).contains(&response.status) {
                return Err(anyhow!("HTTP status {}", response.status));
            }

            let final_url = current.clone();
            validate_public_target(&final_url, self.config.allow_private_networks).await?;
            let headers = response.headers;
            let content_length = declared_content_length(&headers);
            if self.config.content_length_required && content_length.is_none() {
                return Err(anyhow!("content-length is required"));
            }
            // Oversized bodies are truncated while reading, so a declared
            // content-length above the limit is not a hard failure.
            let body = decode_html(&response.body, &headers);
            return Ok(FetchedPage {
                final_url,
                headers,
                body,
                status: response.status,
            });
        }
        Err(anyhow!("too many redirects"))
    }

    async fn fetch_oembed_player(&self, oembed_url: &Url) -> Option<Player> {
        let response = self
            .fetch_once(
                oembed_url,
                FetchMethod::Get,
                FetchHeaders {
                    accept: None,
                    user_agent: &self.config.user_agent,
                    origin: None,
                    lang: None,
                },
                self.config.content_length_limit,
            )
            .await
            .ok()?;
        if !(200..300).contains(&response.status) {
            return None;
        }
        let value: serde_json::Value = serde_json::from_slice(&response.body).ok()?;
        if value.get("version")?.as_str()? != "1.0" {
            return None;
        }
        if !matches!(value.get("type")?.as_str()?, "rich" | "video") {
            return None;
        }
        let html = value.get("html")?.as_str()?;
        if !html.starts_with("<iframe ") || !html.ends_with("</iframe>") {
            return None;
        }
        parse_oembed_iframe(html, value.get("width"), value.get("height"))
    }

    async fn head_exists(&self, raw_url: &str) -> bool {
        match self.probe_url(raw_url, FetchMethod::Head).await {
            ProbeResult::Exists => return true,
            ProbeResult::Missing => {}
            // Some servers reject or mis-handle HEAD; confirm with a small GET.
            ProbeResult::Inconclusive => {}
        }
        matches!(
            self.probe_url(raw_url, FetchMethod::Get).await,
            ProbeResult::Exists
        )
    }

    async fn probe_url(&self, raw_url: &str, method: FetchMethod) -> ProbeResult {
        let Ok(mut current) = Url::parse(raw_url) else {
            return ProbeResult::Missing;
        };
        let limit = match method {
            FetchMethod::Head => self.config.content_length_limit,
            FetchMethod::Get => self.config.content_length_limit.min(64 * 1024),
        };
        for redirect_count in 0..=5 {
            let Ok(response) = self
                .fetch_once(
                    &current,
                    method,
                    FetchHeaders {
                        accept: None,
                        user_agent: &self.config.user_agent,
                        origin: None,
                        lang: None,
                    },
                    limit,
                )
                .await
            else {
                return ProbeResult::Inconclusive;
            };
            if (300..400).contains(&response.status) {
                if redirect_count == 5 {
                    return ProbeResult::Inconclusive;
                }
                let Some(location) = response
                    .headers
                    .get(LOCATION)
                    .and_then(|value| value.to_str().ok())
                else {
                    return ProbeResult::Inconclusive;
                };
                let Ok(next) = current.join(location) else {
                    return ProbeResult::Inconclusive;
                };
                if validate_url_scheme(&next).is_err() {
                    return ProbeResult::Inconclusive;
                }
                current = next;
                continue;
            }
            return if (200..300).contains(&response.status) {
                ProbeResult::Exists
            } else if matches!(method, FetchMethod::Head) {
                ProbeResult::Inconclusive
            } else {
                ProbeResult::Missing
            };
        }
        ProbeResult::Inconclusive
    }
}

/// A thin summary carries only a title: no description, thumbnail, player
/// or medias. For successful responses this usually means the server sent
/// a bare SPA shell instead of the real page, so the result is degraded
/// and worth both retrying and re-fetching soon.
pub(crate) fn is_thin_summary(summary: &Summary) -> bool {
    summary.description.is_none()
        && summary.thumbnail.is_none()
        && summary.player.url.is_none()
        && summary.medias.is_none()
}

fn cap_thin_cache_age(mut summary: Summary) -> Summary {
    if is_thin_summary(&summary) {
        summary.cache_max_age = Some(summary.cache_max_age.unwrap_or(300).min(300));
    }
    summary
}

fn declared_content_length(headers: &HeaderMap) -> Option<usize> {
    headers
        .get(http::header::CONTENT_LENGTH)?
        .to_str()
        .ok()?
        .parse()
        .ok()
}

#[cfg(target_arch = "wasm32")]
fn worker_headers_to_http(headers: &worker::Headers) -> HeaderMap {
    let mut result = HeaderMap::new();
    for (name, value) in headers {
        let Ok(name) = http::header::HeaderName::from_bytes(name.as_bytes()) else {
            continue;
        };
        let Ok(value) = http::header::HeaderValue::from_str(&value) else {
            continue;
        };
        result.append(name, value);
    }
    result
}

#[cfg(target_arch = "wasm32")]
async fn read_worker_body_limited(
    response: &mut worker::Response,
    limit: usize,
) -> anyhow::Result<Vec<u8>> {
    let mut body = Vec::new();
    match response.body() {
        worker::ResponseBody::Empty => return Ok(body),
        worker::ResponseBody::Body(bytes) => {
            return Ok(bytes[..bytes.len().min(limit)].to_vec());
        }
        worker::ResponseBody::Stream(_) => {}
    }
    let mut stream = response
        .stream()
        .map_err(|error| anyhow!(error.to_string()))?;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| anyhow!(error.to_string()))?;
        let remaining = limit.saturating_sub(body.len());
        if remaining == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
    }
    Ok(body)
}

pub(crate) struct FetchedPage {
    pub(crate) final_url: Url,
    pub(crate) headers: HeaderMap,
    pub(crate) body: String,
    pub(crate) status: u16,
}

pub fn parse_general(url: &Url, body: &str, headers: &HeaderMap) -> Option<Summary> {
    let document = Html::parse_document(body);
    let base_url = attr_content(&document, "base[href]", "href")
        .and_then(|href| url.join(&href).ok())
        .unwrap_or_else(|| url.clone());
    let twitter_card = meta_content(&document, "twitter:card");

    // SPA shells ship a static <title> and no og meta, but often carry
    // page-specific data in JSON-LD or framework hydration state
    // (__NEXT_DATA__ etc). Embedded data beats the HTML <title> for such
    // pages, while proper og/twitter meta always wins.
    let embedded = crate::spa::extract_embedded_metadata(&document, &base_url);

    let mut title = first_non_empty([
        meta_content(&document, "og:title"),
        meta_content(&document, "twitter:title"),
        embedded.title.clone(),
        element_text(&document, "title"),
    ])?;
    title = clip(&normalize_spaces(&title), 100);

    let image = first_non_empty([
        meta_content(&document, "og:image"),
        meta_content(&document, "twitter:image"),
        attr_content(&document, r#"link[rel="image_src"]"#, "href"),
        embedded.image.clone(),
        attr_content(&document, r#"link[rel="apple-touch-icon"]"#, "href"),
        attr_content(
            &document,
            r#"link[rel="apple-touch-icon image_src"]"#,
            "href",
        ),
    ])
    .and_then(|value| resolve_url(&base_url, &value));

    let thumbnail_style = match twitter_card.as_deref() {
        Some("summary_large_image") => Some("summary_large_image".into()),
        Some("summary") => Some("summary".into()),
        _ => None,
    };

    let player_url = if twitter_card.as_deref() != Some("summary_large_image") {
        first_non_empty([
            meta_content(&document, "twitter:player"),
            meta_content(&document, "og:video"),
            meta_content(&document, "og:video:secure_url"),
            meta_content(&document, "og:video:url"),
        ])
    } else {
        first_non_empty([
            meta_content(&document, "og:video"),
            meta_content(&document, "og:video:secure_url"),
            meta_content(&document, "og:video:url"),
        ])
    }
    .and_then(|value| resolve_url(&base_url, &value));

    let player_width = first_non_empty([
        meta_content(&document, "twitter:player:width"),
        meta_content(&document, "og:video:width"),
    ])
    .and_then(|value| value.parse::<u32>().ok());
    let player_height = first_non_empty([
        meta_content(&document, "twitter:player:height"),
        meta_content(&document, "og:video:height"),
    ])
    .and_then(|value| value.parse::<u32>().ok());

    let mut description = first_non_empty([
        meta_content(&document, "og:description"),
        meta_content(&document, "twitter:description"),
        embedded.description.clone(),
        meta_content_exact_name(&document, "description"),
    ])
    .map(|value| clip(&normalize_spaces(&value), 300));
    if description.as_deref() == Some(title.as_str()) {
        description = None;
    }

    let sitename = first_non_empty([
        meta_content(&document, "og:site_name"),
        meta_content_exact_name(&document, "application-name"),
    ])
    .unwrap_or_else(|| url.host_str().unwrap_or_default().to_string());

    let favicon = first_non_empty([
        attr_content(&document, r#"link[rel="shortcut icon"]"#, "href"),
        attr_content(&document, r#"link[rel="icon"]"#, "href"),
    ])
    .unwrap_or_else(|| "/favicon.ico".into());
    let icon = resolve_url(&base_url, &favicon);

    let activity_pub = attr_content(
        &document,
        r#"link[rel="alternate"][type="application/activity+json"]"#,
        "href",
    )
    .and_then(|value| resolve_url(&base_url, &value));
    let fediverse_creator = meta_content_exact_name(&document, "fediverse:creator");
    let sensitive = is_sensitive(&document, headers);

    title = cleanup_title(&title, &sitename);
    if title.is_empty() {
        title = sitename.clone();
    }

    let mut extra = serde_json::Map::new();
    if let Some(oembed) = attr_content(&document, r#"link[type="application/json+oembed"]"#, "href")
    {
        extra.insert(
            "__oembedUrl".into(),
            base_url
                .join(&oembed)
                .ok()
                .map(|url| url.to_string())
                .into(),
        );
    }

    Some(Summary {
        title: non_empty(title),
        icon,
        description,
        thumbnail: image,
        thumbnail_style,
        sitename: non_empty(sitename),
        player: Player {
            url: player_url,
            width: player_width,
            height: player_height,
            allow: vec![
                "autoplay".into(),
                "encrypted-media".into(),
                "fullscreen".into(),
            ],
        },
        sensitive,
        activity_pub,
        fediverse_creator,
        url: url.to_string(),
        cache_max_age: None,
        medias: None,
        extra,
    })
}

pub(crate) fn parse_oembed_iframe(
    html: &str,
    fallback_width: Option<&serde_json::Value>,
    fallback_height: Option<&serde_json::Value>,
) -> Option<Player> {
    let fragment = Html::parse_fragment(html);
    let selector = Selector::parse("iframe").ok()?;
    let iframes: Vec<_> = fragment.select(&selector).collect();
    if iframes.len() != 1 {
        return None;
    }
    let iframe = iframes[0];
    let url = iframe.value().attr("src")?.to_string();
    if Url::parse(&url).ok()?.scheme() != "https" {
        return None;
    }

    let width = iframe
        .value()
        .attr("width")
        .and_then(|value| value.parse::<u32>().ok())
        .or_else(|| fallback_width.and_then(json_u32));
    let height = iframe
        .value()
        .attr("height")
        .and_then(|value| value.parse::<u32>().ok())
        .or_else(|| fallback_height.and_then(json_u32))?;
    if height == 0 || height > 1024 {
        return None;
    }

    let safe_list = [
        "autoplay",
        "clipboard-write",
        "fullscreen",
        "encrypted-media",
        "picture-in-picture",
        "web-share",
    ];
    let ignored_list = ["gyroscope", "accelerometer"];
    let mut allow: Vec<String> = iframe
        .value()
        .attr("allow")
        .unwrap_or_default()
        .split(';')
        .filter_map(|feature| feature.split_whitespace().next())
        .filter(|value| !value.is_empty() && !ignored_list.contains(value))
        .map(str::to_string)
        .collect();
    if iframe.value().attr("allowfullscreen").is_some()
        && !allow.iter().any(|value| value == "fullscreen")
    {
        allow.push("fullscreen".into());
    }
    if allow
        .iter()
        .any(|value| !safe_list.contains(&value.as_str()))
    {
        return None;
    }

    Some(Player {
        url: Some(url),
        width,
        height: Some(height),
        allow,
    })
}

#[cfg(not(target_arch = "wasm32"))]
async fn read_body_limited(response: reqwest::Response, limit: usize) -> anyhow::Result<Vec<u8>> {
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        let remaining = limit.saturating_sub(body.len());
        if remaining == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
    }
    Ok(body)
}

fn decode_html(bytes: &[u8], headers: &HeaderMap) -> String {
    let content_type = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let header_charset = Regex::new(r#"(?i)charset\s*=\s*["']?([\w-]+)"#)
        .ok()
        .and_then(|regex| regex.captures(content_type))
        .and_then(|captures| captures.get(1).map(|capture| capture.as_str()));

    let encoding = header_charset
        .and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes()))
        .or_else(|| {
            let prefix = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]);
            Regex::new(r#"(?i)charset\s*=\s*["']?([\w-]+)"#)
                .ok()?
                .captures(&prefix)?
                .get(1)
                .and_then(|capture| encoding_rs::Encoding::for_label(capture.as_str().as_bytes()))
        })
        .unwrap_or_else(|| {
            let mut detector =
                chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Allow);
            detector.feed(bytes, true);
            detector.guess(None, chardetng::Utf8Detection::Allow)
        });
    encoding.decode(bytes).0.into_owned()
}

#[cfg(not(target_arch = "wasm32"))]
async fn validate_public_target(
    url: &Url,
    allow_private_networks: bool,
) -> anyhow::Result<Vec<std::net::SocketAddr>> {
    validate_url_scheme(url)?;
    if allow_private_networks {
        return Ok(Vec::new());
    }
    let port = url.port_or_known_default().unwrap_or(443);
    let addresses: Vec<_> = match url.host() {
        Some(url::Host::Ipv4(ip)) => vec![std::net::SocketAddr::new(ip.into(), port)],
        Some(url::Host::Ipv6(ip)) => vec![std::net::SocketAddr::new(ip.into(), port)],
        Some(url::Host::Domain(host)) => tokio::net::lookup_host((host, port)).await?.collect(),
        None => return Err(anyhow!("URL host is required")),
    };
    if addresses.is_empty() {
        return Err(anyhow!("host did not resolve"));
    }
    if addresses.iter().any(|address| !is_public_ip(address.ip())) {
        return Err(anyhow!(
            "local or private network addresses are not allowed"
        ));
    }
    Ok(addresses)
}

#[cfg(target_arch = "wasm32")]
async fn validate_public_target(
    url: &Url,
    allow_private_networks: bool,
) -> anyhow::Result<Vec<std::net::SocketAddr>> {
    validate_url_scheme(url)?;
    if allow_private_networks {
        return Ok(Vec::new());
    }
    match url.host() {
        Some(url::Host::Ipv4(ip)) if !is_public_ipv4(ip) => Err(anyhow!(
            "local or private network addresses are not allowed"
        )),
        Some(url::Host::Ipv6(ip)) if !is_public_ip(IpAddr::V6(ip)) => Err(anyhow!(
            "local or private network addresses are not allowed"
        )),
        Some(_) => Ok(Vec::new()),
        None => Err(anyhow!("URL host is required")),
    }
}

fn validate_url_scheme(url: &Url) -> anyhow::Result<()> {
    if matches!(url.scheme(), "http" | "https") {
        Ok(())
    } else {
        Err(anyhow!("only http and https URLs are supported"))
    }
}

fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_ipv4(ip),
        IpAddr::V6(ip) => ip
            .to_ipv4_mapped()
            .map(is_public_ipv4)
            .unwrap_or_else(|| is_public_ipv6(ip)),
    }
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || octets[0] == 0
        || octets[0] == 100 && (64..=127).contains(&octets[1])
        || octets[0] >= 224)
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    let segments = ip.segments();
    !(ip.is_loopback()
        || ip.is_multicast()
        || ip.is_unspecified()
        || (segments[0] & 0xfe00) == 0xfc00
        || (segments[0] & 0xffc0) == 0xfe80)
}

pub(crate) fn valid_lang(lang: Option<&str>) -> Option<&str> {
    lang.filter(|value| {
        !value.is_empty()
            && value.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | ',' | ' ')
            })
    })
}

pub(crate) fn meta_content(document: &Html, key: &str) -> Option<String> {
    first_non_empty([
        attr_content(document, &format!(r#"meta[property="{key}"]"#), "content"),
        attr_content(document, &format!(r#"meta[name="{key}"]"#), "content"),
    ])
}

pub(crate) fn meta_content_exact_name(document: &Html, key: &str) -> Option<String> {
    attr_content(document, &format!(r#"meta[name="{key}"]"#), "content")
}

pub(crate) fn attr_content(document: &Html, selector: &str, attr: &str) -> Option<String> {
    let selector = Selector::parse(selector).ok()?;
    document
        .select(&selector)
        .find_map(|element| element.value().attr(attr))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

pub(crate) fn element_text(document: &Html, selector: &str) -> Option<String> {
    let selector = Selector::parse(selector).ok()?;
    document
        .select(&selector)
        .next()
        .map(|element| element.text().collect::<String>())
}

pub(crate) fn first_non_empty(values: impl IntoIterator<Item = Option<String>>) -> Option<String> {
    values
        .into_iter()
        .flatten()
        .map(|value| value.trim().to_string())
        .find(|value| !value.is_empty())
}

pub(crate) fn resolve_url(base: &Url, value: &str) -> Option<String> {
    base.join(value).ok().map(|url| url.to_string())
}

pub(crate) fn normalize_spaces(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn clip(value: &str, max_chars: usize) -> String {
    let mut clipped: String = value.chars().take(max_chars).collect();
    if value.chars().count() > max_chars {
        clipped.push_str("...");
    }
    clipped
}

fn cleanup_title(title: &str, sitename: &str) -> String {
    let title = title.trim();
    let sitename = sitename.trim();
    if sitename.is_empty() {
        return title.to_string();
    }
    for separator in [" - ", " | ", " : ", " ・ ", "-", "|", ":", "・"] {
        let suffix = format!("{separator}{sitename}");
        if title.ends_with(&suffix) {
            return title[..title.len() - suffix.len()].trim().to_string();
        }
    }
    title.to_string()
}

fn is_sensitive(document: &Html, headers: &HeaderMap) -> bool {
    let rating_header = headers
        .get_all("rating")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .any(|value| {
            value.eq_ignore_ascii_case("adult")
                || value.eq_ignore_ascii_case("RTA-5042-1996-1400-1577-RTA")
        });
    rating_header
        || meta_content(document, "mixi:content-rating").as_deref() == Some("1")
        || meta_content_exact_name(document, "rating").as_deref() == Some("adult")
        || meta_content_exact_name(document, "rating")
            .is_some_and(|value| value.eq_ignore_ascii_case("RTA-5042-1996-1400-1577-RTA"))
}

fn is_interstitial_title(title: Option<&str>) -> bool {
    let Some(title) = title else {
        return false;
    };
    let normalized = title.trim().to_ascii_lowercase();
    [
        "just a moment",
        "attention required",
        "checking your browser",
        "please wait",
        "access denied",
    ]
    .iter()
    .any(|marker| normalized.starts_with(marker))
}

fn json_u32(value: &serde_json::Value) -> Option<u32> {
    value
        .as_u64()
        .or_else(|| value.as_str()?.parse::<u64>().ok())
        .and_then(|value| u32::try_from(value).ok())
}

pub(crate) fn non_empty(value: String) -> Option<String> {
    if value.is_empty() { None } else { Some(value) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_general_summary() {
        let html = r#"
            <html><head>
            <title>Example Title - Example Site</title>
            <meta property="og:title" content="OG Title - Example Site">
            <meta property="og:description" content="A useful description">
            <meta property="og:image" content="/image.jpg">
            <meta property="og:site_name" content="Example Site">
            <meta name="twitter:card" content="summary_large_image">
            <meta name="fediverse:creator" content="@example@example.com">
            <link rel="alternate" type="application/activity+json" href="/ap.json">
            <link rel="icon" href="/icon.png">
            </head></html>
        "#;
        let summary = parse_general(
            &Url::parse("https://example.com/articles/1").unwrap(),
            html,
            &HeaderMap::new(),
        )
        .unwrap();
        assert_eq!(summary.title.as_deref(), Some("OG Title"));
        assert_eq!(summary.description.as_deref(), Some("A useful description"));
        assert_eq!(
            summary.thumbnail.as_deref(),
            Some("https://example.com/image.jpg")
        );
        assert_eq!(
            summary.thumbnail_style.as_deref(),
            Some("summary_large_image")
        );
        assert_eq!(
            summary.activity_pub.as_deref(),
            Some("https://example.com/ap.json")
        );
        assert_eq!(
            summary.fediverse_creator.as_deref(),
            Some("@example@example.com")
        );
    }

    #[test]
    fn rejects_powerful_oembed_permissions() {
        let player = parse_oembed_iframe(
            r#"<iframe src="https://example.com/embed" width="200" height="113" allow="autoplay; camera"></iframe>"#,
            None,
            None,
        );
        assert!(player.is_none());
    }

    #[test]
    fn accepts_safe_oembed_permissions() {
        let player = parse_oembed_iframe(
            r#"<iframe src="https://example.com/embed" width="200" height="113" allow="autoplay; encrypted-media" allowfullscreen></iframe>"#,
            None,
            None,
        )
        .unwrap();
        assert_eq!(player.width, Some(200));
        assert_eq!(player.height, Some(113));
        assert!(
            player
                .allow
                .iter()
                .any(|permission| permission == "fullscreen")
        );
    }
    #[test]
    fn accepts_oembed_permission_allowlists_and_numeric_string_dimensions() {
        let player = parse_oembed_iframe(
            r#"<iframe src="https://embed.music.apple.com/us/album/thriller/269572838" height="450" allow="autoplay *; encrypted-media *; fullscreen *; clipboard-write"></iframe>"#,
            Some(&serde_json::json!("660")),
            Some(&serde_json::json!("450")),
        )
        .unwrap();
        assert_eq!(player.width, Some(660));
        assert_eq!(player.height, Some(450));
        assert_eq!(
            player.allow,
            vec![
                "autoplay",
                "encrypted-media",
                "fullscreen",
                "clipboard-write"
            ]
        );
    }
}
