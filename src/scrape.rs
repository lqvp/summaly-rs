use crate::{
    config::Config,
    summary::{Player, Summary},
};
use anyhow::{Context, anyhow};
use futures_util::StreamExt;
use regex::Regex;
use reqwest::{
    Client,
    header::{ACCEPT, ACCEPT_LANGUAGE, CONTENT_TYPE, HeaderMap, USER_AGENT},
    redirect::Policy,
};
use scraper::{Html, Selector};
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    time::Duration,
};
use url::Url;

#[derive(Clone)]
pub struct Summarizer {
    config: Config,
}

impl Summarizer {
    pub fn new(config: Config) -> anyhow::Result<Self> {
        Ok(Self { config })
    }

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

    pub async fn summarize(&self, input_url: &str, lang: Option<&str>) -> anyhow::Result<Summary> {
        let url = Url::parse(input_url).context("invalid URL")?;
        validate_public_target(&url, self.config.allow_private_networks).await?;

        if let Some(result) = crate::plugins::summarize(self, &url, lang).await {
            match result {
                Ok(summary) => return Ok(summary),
                Err(error) => tracing::warn!(%url, %error, "built-in site module failed"),
            }
        }

        let fetched = self.fetch_html(&url, lang).await?;
        let mut summary = parse_general(&fetched.final_url, &fetched.body, &fetched.headers)
            .ok_or_else(|| anyhow!("failed summarize"))?;
        summary.url = fetched.final_url.to_string();

        let mut summary = self
            .enrich_oembed_and_icon(&fetched.final_url, summary)
            .await;
        summary.sanitize_urls();
        Ok(summary)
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
        self.fetch_text(
            url,
            lang,
            "text/html,application/xhtml+xml",
            &self.config.user_agent.clone(),
            self.config.follow_redirects,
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
        let mut current = url.clone();
        for redirect_count in 0..=10 {
            let addresses =
                validate_public_target(&current, self.config.allow_private_networks).await?;
            let client = self.pinned_client(&current, &addresses)?;

            let mut request = client
                .get(current.clone())
                .header(ACCEPT, accept)
                .header(USER_AGENT, user_agent);
            if let Some(lang) = valid_lang(lang) {
                request = request.header(ACCEPT_LANGUAGE, lang);
            }

            let response = request.send().await?;
            let status = response.status();
            if status.is_redirection() && follow_redirects {
                let Some(location) = response.headers().get(reqwest::header::LOCATION) else {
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

            if !status.is_success() {
                return Err(anyhow!("HTTP status {status}"));
            }

            let final_url = response.url().clone();
            validate_public_target(&final_url, self.config.allow_private_networks).await?;
            let headers = response.headers().clone();
            if self.config.content_length_required && response.content_length().is_none() {
                return Err(anyhow!("content-length is required"));
            }
            if response
                .content_length()
                .is_some_and(|length| length as usize > self.config.content_length_limit)
            {
                return Err(anyhow!("content-length limit exceeded"));
            }

            let body = read_body_limited(response, self.config.content_length_limit).await?;
            let body = decode_html(&body, &headers);
            return Ok(FetchedPage {
                final_url,
                headers,
                body,
            });
        }
        Err(anyhow!("too many redirects"))
    }

    async fn fetch_oembed_player(&self, oembed_url: &Url) -> Option<Player> {
        let addresses = validate_public_target(oembed_url, self.config.allow_private_networks)
            .await
            .ok()?;
        let client = self.pinned_client(oembed_url, &addresses).ok()?;
        let response = client
            .get(oembed_url.clone())
            .header(USER_AGENT, &self.config.user_agent)
            .send()
            .await
            .ok()?;
        let body = read_body_limited(response, self.config.content_length_limit)
            .await
            .ok()?;
        let value: serde_json::Value = serde_json::from_slice(&body).ok()?;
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
        let Ok(mut current) = Url::parse(raw_url) else {
            return false;
        };
        for redirect_count in 0..=5 {
            let Ok(addresses) =
                validate_public_target(&current, self.config.allow_private_networks).await
            else {
                return false;
            };
            let Ok(client) = self.pinned_client(&current, &addresses) else {
                return false;
            };
            let Ok(response) = client
                .head(current.clone())
                .header(USER_AGENT, &self.config.user_agent)
                .send()
                .await
            else {
                return false;
            };
            if response.status().is_redirection() {
                if redirect_count == 5 {
                    return false;
                }
                let Some(location) = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|value| value.to_str().ok())
                else {
                    return false;
                };
                let Ok(next) = current.join(location) else {
                    return false;
                };
                if validate_url_scheme(&next).is_err() {
                    return false;
                }
                current = next;
                continue;
            }
            return response.status().is_success();
        }
        false
    }
}

pub(crate) struct FetchedPage {
    pub(crate) final_url: Url,
    pub(crate) headers: HeaderMap,
    pub(crate) body: String,
}

pub fn parse_general(url: &Url, body: &str, headers: &HeaderMap) -> Option<Summary> {
    let document = Html::parse_document(body);
    let base_url = attr_content(&document, "base[href]", "href")
        .and_then(|href| url.join(&href).ok())
        .unwrap_or_else(|| url.clone());
    let twitter_card = meta_content(&document, "twitter:card");

    let mut title = first_non_empty([
        meta_content(&document, "og:title"),
        meta_content(&document, "twitter:title"),
        element_text(&document, "title"),
    ])?;
    title = clip(&normalize_spaces(&title), 100);

    let image = first_non_empty([
        meta_content(&document, "og:image"),
        meta_content(&document, "twitter:image"),
        attr_content(&document, r#"link[rel="image_src"]"#, "href"),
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

async fn read_body_limited(response: reqwest::Response, limit: usize) -> anyhow::Result<Vec<u8>> {
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        if body.len() + chunk.len() > limit {
            return Err(anyhow!("content length limit exceeded"));
        }
        body.extend_from_slice(&chunk);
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

fn valid_lang(lang: Option<&str>) -> Option<&str> {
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
