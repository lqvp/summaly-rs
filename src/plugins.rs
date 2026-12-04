use crate::{
    scrape::{
        Summarizer, attr_content, clip, element_text, meta_content, normalize_spaces,
        parse_oembed_iframe, resolve_url,
    },
    summary::{Player, Summary},
};
use anyhow::{Context, bail};
use regex::Regex;
use scraper::{Html, Selector};
use serde_json::{Map, Value, json};
use std::sync::LazyLock;
use url::Url;

pub(crate) async fn summarize(
    fetcher: &Summarizer,
    url: &Url,
    lang: Option<&str>,
) -> Option<anyhow::Result<Summary>> {
    if (host_matches(url, "x.com") || host_matches(url, "twitter.com")) && tweet_id(url).is_some() {
        return Some(x_tweet(fetcher, url, lang).await);
    }
    if (host_matches(url, "youtube.com") || host_matches(url, "youtu.be"))
        && youtube_id(url).is_some()
    {
        return Some(youtube(fetcher, url, lang).await);
    }
    if host_matches(url, "open.spotify.com") {
        return Some(spotify(fetcher, url).await);
    }
    if host_matches(url, "iwara.tv") && path_regex(url, r"^/videos?/([A-Za-z0-9]+)").is_some() {
        return Some(iwara(fetcher, url).await);
    }
    if host_matches(url, "komiflo.com") && komiflo_id(url).is_some() {
        return Some(komiflo(fetcher, url).await);
    }
    if host_matches(url, "dlsite.com") && path_regex(url, r"/product_id/([A-Z]{2}\d+)").is_some() {
        return Some(dlsite(fetcher, url, lang).await);
    }
    if host_matches(url, "nijie.info") && url.path() == "/view.php" && query(url, "id").is_some() {
        return Some(nijie(fetcher, url).await);
    }
    if host_matches(url, "wikipedia.org") && url.path().starts_with("/wiki/") {
        return Some(wikipedia(fetcher, url).await);
    }
    if is_amazon(url) && path_regex(url, r"/(?:dp|gp/product)/([A-Z0-9]{10})").is_some() {
        return Some(amazon(fetcher, url).await);
    }
    None
}

fn host_matches(url: &Url, domain: &str) -> bool {
    let host = url
        .host_str()
        .unwrap_or_default()
        .trim_start_matches("www.");
    host == domain || host.ends_with(&format!(".{domain}"))
}
fn path_regex(url: &Url, pattern: &str) -> Option<String> {
    Regex::new(pattern)
        .ok()?
        .captures(url.path())?
        .get(1)
        .map(|m| m.as_str().into())
}
fn query(url: &Url, key: &str) -> Option<String> {
    url.query_pairs()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}
fn js(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(|v| v.as_str())
        .filter(|v| !v.is_empty())
        .map(Into::into)
}
fn put(target: &mut Map<String, Value>, key: &str, value: Option<&Value>) {
    if let Some(value) = value.filter(|v| !v.is_null()) {
        target.insert(key.into(), value.clone());
    }
}
fn extra(value: Value) -> Map<String, Value> {
    let mut flattened = Map::new();
    flattened.insert("extra".into(), value);
    flattened
}
fn summary(url: &Url, title: Option<String>) -> Summary {
    Summary {
        title,
        url: url.to_string(),
        ..Summary::default()
    }
}
fn json_ld(html: &str, kind: &str) -> Option<Value> {
    let document = Html::parse_document(html);
    let selector = Selector::parse(r#"script[type="application/ld+json"]"#).ok()?;
    document.select(&selector).find_map(|script| {
        let text = script.text().collect::<String>();
        let parsed: Value = serde_json::from_str(&escape_json_controls(text.trim())).ok()?;
        let values = if parsed.is_array() {
            parsed.as_array().unwrap().clone()
        } else {
            vec![parsed]
        };
        values
            .into_iter()
            .find(|item| js(item, "@type").as_deref() == Some(kind))
    })
}
fn escape_json_controls(input: &str) -> String {
    let mut output = String::new();
    let mut in_string = false;
    let mut escaped = false;
    for ch in input.chars() {
        match ch {
            '\\' if in_string => {
                escaped = !escaped;
                output.push(ch);
            }
            '"' if !escaped => {
                in_string = !in_string;
                output.push(ch);
            }
            '\n' | '\r' | '\t' if in_string => output.push_str(if ch == '\n' {
                "\\n"
            } else if ch == '\r' {
                "\\r"
            } else {
                "\\t"
            }),
            _ => {
                escaped = false;
                output.push(ch);
            }
        }
        if ch != '\\' {
            escaped = false;
        }
    }
    output
}
fn balanced_json(text: &str, start: usize) -> Option<String> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (index, byte) in bytes.iter().enumerate().skip(start) {
        match *byte {
            b'\\' if in_string => escaped = !escaped,
            b'"' if !escaped => in_string = !in_string,
            b'{' if !in_string => depth += 1,
            b'}' if !in_string => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(text[start..=index].to_string());
                }
            }
            _ => {}
        }
        if *byte != b'\\' {
            escaped = false;
        }
    }
    None
}

static TWEET_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/[^/]+/status(?:es)?/(\d+)").unwrap());
fn tweet_id(url: &Url) -> Option<String> {
    TWEET_RE
        .captures(url.path())?
        .get(1)
        .map(|m| m.as_str().into())
}
async fn x_tweet(fetcher: &Summarizer, url: &Url, lang: Option<&str>) -> anyhow::Result<Summary> {
    let id = tweet_id(url).context("not a tweet")?;
    let mut api = Url::parse("https://cdn.syndication.twimg.com/tweet-result")?;
    api.query_pairs_mut()
        .append_pair("id", &id)
        .append_pair("token", "x");
    if let Some(lang) = lang {
        api.query_pairs_mut().append_pair("lang", lang);
    }
    let fetched = fetcher
        .fetch_text(&api, None, "application/json", "Mozilla/5.0", true)
        .await?;
    let tweet: Value = serde_json::from_str(&fetched.body)?;
    if js(&tweet, "id_str").is_none() {
        bail!("tweet payload was empty");
    }
    let user = tweet.get("user").cloned().unwrap_or(Value::Null);
    let mut text = js(&tweet, "text").unwrap_or_default();
    let media = tweet
        .get("mediaDetails")
        .or_else(|| tweet.get("media_details"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !media.is_empty() {
        let mut parts: Vec<_> = text.split_whitespace().collect();
        if parts.last().is_some_and(|part| part.starts_with("http")) {
            parts.pop();
        }
        text = parts.join(" ");
    }
    let photos: Vec<String> = media
        .iter()
        .filter_map(|m| js(m, "media_url_https"))
        .collect();
    let thumbnail = photos
        .first()
        .cloned()
        .or_else(|| js(&user, "profile_image_url_https"));
    let mut author = Map::new();
    put(&mut author, "name", user.get("name"));
    put(&mut author, "username", user.get("screen_name"));
    put(&mut author, "avatar", user.get("profile_image_url_https"));
    let mut stats = Map::new();
    put(&mut stats, "likes", tweet.get("favorite_count"));
    put(&mut stats, "replies", tweet.get("conversation_count"));
    put(&mut stats, "retweets", tweet.get("retweet_count"));
    let mut detail = Map::new();
    detail.insert("author".into(), author.into());
    detail.insert("stats".into(), stats.into());
    detail.insert("media".into(), Value::Array(media.clone()));
    let mut result = summary(
        url,
        Some(format!(
            "{} on X",
            js(&user, "name").unwrap_or_else(|| "Post".into())
        )),
    );
    result.description = (!text.is_empty()).then(|| clip(&normalize_spaces(&text), 300));
    result.icon = Some("https://abs.twimg.com/favicons/twitter.3.ico".into());
    result.thumbnail = thumbnail.clone();
    result.thumbnail_style = thumbnail.as_ref().map(|_| "summary_large_image".into());
    result.sitename = Some("X".into());
    result.medias = (!photos.is_empty()).then_some(photos);
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

fn youtube_id(url: &Url) -> Option<String> {
    if host_matches(url, "youtu.be") {
        return url
            .path_segments()?
            .nth(1)
            .filter(|v| !v.is_empty())
            .map(Into::into);
    }
    if url.path() == "/watch" {
        return query(url, "v");
    }
    path_regex(url, r"^/(?:shorts|embed|live)/([\w-]+)")
}
async fn youtube(fetcher: &Summarizer, url: &Url, lang: Option<&str>) -> anyhow::Result<Summary> {
    let id = youtube_id(url).context("not a YouTube video")?;
    let watch = Url::parse(&format!("https://www.youtube.com/watch?v={id}"))?;
    let mut oembed_url = Url::parse("https://www.youtube.com/oembed")?;
    oembed_url
        .query_pairs_mut()
        .append_pair("url", watch.as_str())
        .append_pair("format", "json");
    let oembed_text = fetcher
        .fetch_text(&oembed_url, lang, "application/json", "Mozilla/5.0", true)
        .await?
        .body;
    let oembed: Value = serde_json::from_str(&oembed_text)?;
    let page = fetcher
        .fetch_text(&watch, lang, "text/html", "Mozilla/5.0", true)
        .await?
        .body;
    let details = page
        .find("ytInitialPlayerResponse")
        .and_then(|pos| page[pos..].find('{').map(|off| pos + off))
        .and_then(|start| balanced_json(&page, start))
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|v| v.get("videoDetails").cloned())
        .unwrap_or(Value::Null);
    let player = js(&oembed, "html")
        .and_then(|html| parse_oembed_iframe(&html, oembed.get("width"), oembed.get("height")))
        .unwrap_or_default();
    let thumbnail = js(&oembed, "thumbnail_url")
        .or_else(|| Some(format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg")));
    let mut video = Map::new();
    for key in [
        "videoId",
        "shortDescription",
        "lengthSeconds",
        "viewCount",
        "keywords",
        "isLiveContent",
        "channelId",
        "author",
    ] {
        put(&mut video, key, details.get(key));
    }
    let mut detail = Map::new();
    detail.insert("video".into(), video.into_iter().collect());
    let mut result = summary(url, js(&oembed, "title").or_else(|| js(&details, "title")));
    result.description = js(&details, "shortDescription").map(|v| clip(&normalize_spaces(&v), 300));
    result.icon = Some("https://www.youtube.com/favicon.ico".into());
    result.thumbnail = thumbnail.clone();
    result.thumbnail_style = thumbnail.map(|_| "summary_large_image".into());
    result.sitename = Some("YouTube".into());
    result.player = player;
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

async fn spotify(fetcher: &Summarizer, url: &Url) -> anyhow::Result<Summary> {
    let mut oembed_url = Url::parse("https://open.spotify.com/oembed")?;
    oembed_url
        .query_pairs_mut()
        .append_pair("url", url.as_str());
    let text = fetcher
        .fetch_text(&oembed_url, None, "application/json", "Mozilla/5.0", true)
        .await?
        .body;
    let data: Value = serde_json::from_str(&text)?;
    let player = js(&data, "html")
        .and_then(|html| parse_oembed_iframe(&html, data.get("width"), data.get("height")))
        .unwrap_or_default();
    let segments: Vec<_> = url
        .path_segments()
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect();
    let offset = usize::from(segments.first().is_some_and(|s| s.starts_with("intl-")));
    let entity_type = segments.get(offset).map(|v| v.to_string());
    let entity_id = segments.get(offset + 1).map(|v| v.to_string());
    let mut entity = Map::new();
    if let Some(v) = entity_type {
        entity.insert("type".into(), v.into());
    }
    if let Some(v) = entity_id {
        entity.insert("id".into(), v.into());
    }
    let mut detail = Map::new();
    detail.insert("entity".into(), entity.into_iter().collect());
    let mut result = summary(url, js(&data, "title"));
    result.description = js(&data, "description");
    result.icon = Some("https://open.spotifycdn.com/cdn/images/favicon32.b64ecc03.png".into());
    result.thumbnail = js(&data, "thumbnail_url");
    result.thumbnail_style = result
        .thumbnail
        .as_ref()
        .map(|_| "summary_large_image".into());
    result.sitename = Some("Spotify".into());
    result.player = player;
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

async fn fetch_json(fetcher: &Summarizer, url: &Url, user_agent: &str) -> anyhow::Result<Value> {
    let fetched = fetcher
        .fetch_text(url, None, "application/json", user_agent, true)
        .await?;
    Ok(serde_json::from_str(&fetched.body)?)
}

async fn iwara(fetcher: &Summarizer, url: &Url) -> anyhow::Result<Summary> {
    let id = path_regex(url, r"^/videos?/([A-Za-z0-9]+)").context("not an Iwara video")?;
    let api = Url::parse(&format!("https://api.iwara.tv/video/{id}"))?;
    let data = fetch_json(fetcher, &api, "Discordbot").await?;
    if let Some(message) = js(&data, "message") {
        bail!("Iwara API error: {message}");
    }
    let file = data.get("file").cloned().unwrap_or(Value::Null);
    let file_id = data
        .get("customThumbnail")
        .and_then(|v| js(v, "id"))
        .or_else(|| js(&file, "id"));
    let thumbnail_number = data
        .get("thumbnail")
        .and_then(Value::as_u64)
        .unwrap_or_default();
    let thumbnail = file_id.map(|id| {
        format!("https://files.iwara.tv/image/thumbnail/{id}/thumbnail-{thumbnail_number:02}.jpg")
    });
    let user = data.get("user").cloned().unwrap_or(Value::Null);
    let mut author = Map::new();
    put(&mut author, "name", user.get("name"));
    put(&mut author, "username", user.get("username"));
    if let Some(name) = js(&user, "username") {
        author.insert(
            "url".into(),
            format!("https://www.iwara.tv/profile/{name}").into(),
        );
    }
    let mut video = Map::new();
    for key in [
        "id",
        "slug",
        "rating",
        "private",
        "unlisted",
        "createdAt",
        "updatedAt",
    ] {
        put(&mut video, key, data.get(key));
    }
    put(&mut video, "width", file.get("width"));
    put(&mut video, "height", file.get("height"));
    put(&mut video, "durationSeconds", file.get("duration"));
    let mut stats = Map::new();
    put(&mut stats, "likes", data.get("numLikes"));
    put(&mut stats, "views", data.get("numViews"));
    put(&mut stats, "comments", data.get("numComments"));
    let mut detail = Map::new();
    detail.insert("author".into(), author.into_iter().collect());
    detail.insert("video".into(), video.into_iter().collect());
    detail.insert("stats".into(), stats.into_iter().collect());
    detail.insert(
        "tags".into(),
        data.get("tags").cloned().unwrap_or(Value::Array(vec![])),
    );
    let embed = js(&data, "embedUrl");
    let mut result = summary(url, js(&data, "title"));
    result.icon = Some("https://www.iwara.tv/favicon.ico".into());
    result.description = js(&data, "body").map(|v| clip(&normalize_spaces(&v), 300));
    result.thumbnail = thumbnail.clone();
    result.thumbnail_style = thumbnail.clone().map(|_| "summary_large_image".into());
    result.sitename = Some("Iwara".into());
    result.player = Player {
        url: embed,
        width: None,
        height: None,
        allow: vec![
            "autoplay".into(),
            "encrypted-media".into(),
            "fullscreen".into(),
        ],
    };
    result.sensitive = js(&data, "rating").as_deref() == Some("ecchi");
    result.medias = thumbnail.map(|v| vec![v]);
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

fn komiflo_id(url: &Url) -> Option<String> {
    path_regex(url, r"^/(?:#!/)?comics/(\d+)").or_else(|| {
        let fragment = url.fragment()?.trim_start_matches("!/");
        Regex::new(r"^/?comics/(\d+)")
            .ok()?
            .captures(fragment)?
            .get(1)
            .map(|m| m.as_str().into())
    })
}
async fn komiflo(fetcher: &Summarizer, url: &Url) -> anyhow::Result<Summary> {
    let id = komiflo_id(url).context("not a Komiflo comic")?;
    let api = Url::parse(&format!("https://api.komiflo.com/content/id/{id}"))?;
    let data = fetch_json(fetcher, &api, "Mozilla/5.0").await?;
    let content = data.get("content").cloned().unwrap_or(Value::Null);
    let child = content
        .get("children")
        .and_then(Value::as_array)
        .and_then(|v| v.first())
        .cloned()
        .unwrap_or(Value::Null);
    let named = content
        .get("named_imgs")
        .or(child.get("named_imgs"))
        .cloned()
        .unwrap_or(Value::Null);
    let cover = named.get("cover").cloned().unwrap_or(Value::Null);
    let cdn = js(&content, "cdn_thumbs")
        .or_else(|| js(&child, "cdn_thumbs"))
        .unwrap_or_else(|| "https://t.komiflo.com".into());
    let thumbnail = js(&cover, "filename").map(|name| format!("{cdn}/346_mobile/{name}"));
    let title = content
        .get("data")
        .and_then(|v| js(v, "title"))
        .or_else(|| js(&content, "title"))
        .or_else(|| child.get("data").and_then(|v| js(v, "title")))
        .or_else(|| js(&child, "title"));
    let mut comic = Map::new();
    for key in [
        "id",
        "type",
        "slug",
        "page_count",
        "published",
        "likes_count",
        "comments_count",
    ] {
        put(&mut comic, key, content.get(key));
    }
    if let Some(count) = content
        .get("children")
        .and_then(Value::as_array)
        .map(Vec::len)
    {
        comic.insert("childCount".into(), count.into());
    }
    let mut detail = Map::new();
    detail.insert("comic".into(), comic.into_iter().collect());
    detail.insert("cover".into(), cover);
    let mut result = summary(url, title);
    result.icon = Some("https://komiflo.com/favicon.ico".into());
    result.thumbnail = thumbnail.clone();
    result.thumbnail_style = thumbnail.clone().map(|_| "summary_large_image".into());
    result.sitename = Some("Komiflo".into());
    result.sensitive = true;
    result.medias = thumbnail.map(|v| vec![v]);
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

async fn nijie(fetcher: &Summarizer, url: &Url) -> anyhow::Result<Summary> {
    let fetched = fetcher
        .fetch_text(url, None, "text/html", "Mozilla/5.0", true)
        .await?;
    let image = json_ld(&fetched.body, "ImageObject").context("Nijie ImageObject was not found")?;
    let author = image.get("author").cloned().unwrap_or(Value::Null);
    let thumbnail = js(&image, "thumbnailUrl").or_else(|| js(&image, "contentUrl"));
    let content_url = js(&image, "contentUrl").or_else(|| thumbnail.clone());
    let mut detail = Map::new();
    detail.insert("author".into(), author);
    detail.insert("image".into(), image.clone());
    let mut result = summary(&fetched.final_url, js(&image, "name"));
    result.icon = Some("https://nijie.info/favicon.ico".into());
    result.description = js(&image, "description").map(|v| clip(&normalize_spaces(&v), 300));
    result.thumbnail = thumbnail.clone();
    result.thumbnail_style = thumbnail.map(|_| "summary_large_image".into());
    result.sitename = Some("ニジエ".into());
    result.sensitive = true;
    result.medias = content_url.map(|v| vec![v]);
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

async fn wikipedia(fetcher: &Summarizer, url: &Url) -> anyhow::Result<Summary> {
    let host = url.host_str().context("host is required")?;
    let lang = host
        .split('.')
        .next()
        .filter(|v| !v.is_empty() && *v != "www")
        .context("language subdomain is missing")?;
    let title = url
        .path()
        .strip_prefix("/wiki/")
        .filter(|v| !v.is_empty())
        .context("not an article")?;
    let mut api = Url::parse(&format!("https://{lang}.wikipedia.org/w/api.php"))?;
    api.query_pairs_mut().extend_pairs([
        ("format", "json"),
        ("formatversion", "2"),
        ("action", "query"),
        ("prop", "extracts|pageimages|info"),
        ("inprop", "url"),
        ("exintro", "1"),
        ("explaintext", "1"),
        ("redirects", "1"),
        ("piprop", "thumbnail"),
        ("pithumbsize", "640"),
        ("titles", title),
    ]);
    let data = fetch_json(fetcher, &api, "Mozilla/5.0").await?;
    let page = data
        .get("query")
        .and_then(|v| v.get("pages"))
        .and_then(Value::as_array)
        .and_then(|v| v.first())
        .cloned()
        .unwrap_or(Value::Null);
    if page.get("missing").is_some() {
        bail!("Wikipedia page was not found");
    }
    let thumbnail = page
        .get("thumbnail")
        .and_then(|v| js(v, "source"))
        .or_else(|| {
            Some(format!(
                "https://wikipedia.org/static/images/project-logos/{lang}wiki.png"
            ))
        });
    let mut page_extra = Map::new();
    put(&mut page_extra, "id", page.get("pageid"));
    put(&mut page_extra, "canonicalUrl", page.get("canonicalurl"));
    page_extra.insert("language".into(), lang.into());
    let mut detail = Map::new();
    detail.insert("page".into(), page_extra.into_iter().collect());
    let mut result = summary(url, js(&page, "title"));
    result.icon = Some("https://wikipedia.org/static/favicon/wikipedia.ico".into());
    result.description = js(&page, "extract").map(|v| clip(&normalize_spaces(&v), 300));
    result.thumbnail = thumbnail;
    result.thumbnail_style = Some("summary".into());
    result.sitename = Some("Wikipedia".into());
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

async fn dlsite(fetcher: &Summarizer, url: &Url, lang: Option<&str>) -> anyhow::Result<Summary> {
    let product_id =
        path_regex(url, r"/product_id/([A-Z]{2}\d+)").context("not a DLsite product")?;
    let language = Some(lang.unwrap_or("ja-JP"));
    let fetched = match fetcher
        .fetch_text(url, language, "text/html", "Mozilla/5.0", true)
        .await
    {
        Ok(page) => page,
        Err(original_error) => {
            let alternate = if url.path().contains("/announce/") {
                url.as_str().replace("/announce/", "/work/")
            } else if url.path().contains("/work/") {
                url.as_str().replace("/work/", "/announce/")
            } else {
                return Err(original_error);
            };
            fetcher
                .fetch_text(
                    &Url::parse(&alternate)?,
                    language,
                    "text/html",
                    "Mozilla/5.0",
                    true,
                )
                .await?
        }
    };
    let document = Html::parse_document(&fetched.body);
    let product = json_ld(&fetched.body, "Product").unwrap_or(Value::Null);
    let images = match product.get("image") {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect::<Vec<_>>(),
        Some(Value::String(item)) => vec![item.clone()],
        _ => vec![],
    };
    let mut title = js(&product, "name").or_else(|| meta_content(&document, "og:title"));
    if let Some(value) = title {
        title = Some(value.split('|').next().unwrap_or(&value).trim().to_string());
    }
    let canonical = attr_content(&document, r#"link[rel="canonical"]"#, "href")
        .and_then(|v| resolve_url(&fetched.final_url, &v))
        .unwrap_or_else(|| fetched.final_url.to_string());
    let icon = attr_content(&document, r#"link[rel="icon"]"#, "href")
        .and_then(|v| resolve_url(&fetched.final_url, &v))
        .or_else(|| Some("https://www.dlsite.com/favicon.ico".into()));
    let service = fetched
        .final_url
        .path_segments()
        .and_then(|mut s| s.nth(1))
        .unwrap_or_default()
        .to_string();
    let thumbnail = meta_content(&document, "og:image").or_else(|| images.first().cloned());
    let mut detail = Map::new();
    detail.insert("product".into(), product.clone());
    detail.entry("product").and_modify(|v| {
        if let Some(obj) = v.as_object_mut() {
            obj.insert("id".into(), product_id.clone().into());
            obj.insert("service".into(), service.clone().into());
        }
    });
    let mut result = summary(
        &Url::parse(&canonical)?,
        title.map(|v| normalize_spaces(&v)),
    );
    result.icon = icon;
    result.description = js(&product, "description")
        .or_else(|| meta_content(&document, "og:description"))
        .or_else(|| meta_content(&document, "description"))
        .map(|v| clip(&normalize_spaces(&v), 300));
    result.thumbnail = thumbnail.clone();
    result.thumbnail_style = thumbnail.map(|_| "summary_large_image".into());
    result.sitename = Some("DLsite".into());
    result.sensitive = !matches!(service.as_str(), "home" | "comic" | "soft" | "app" | "ai");
    result.medias = (!images.is_empty()).then_some(images);
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

fn is_amazon(url: &Url) -> bool {
    [
        "amazon.com",
        "amazon.co.jp",
        "amazon.ca",
        "amazon.com.br",
        "amazon.com.mx",
        "amazon.co.uk",
        "amazon.de",
        "amazon.fr",
        "amazon.it",
        "amazon.es",
        "amazon.nl",
        "amazon.in",
        "amazon.com.au",
    ]
    .iter()
    .any(|domain| host_matches(url, domain))
}
async fn amazon(fetcher: &Summarizer, url: &Url) -> anyhow::Result<Summary> {
    let asin = path_regex(url, r"/(?:dp|gp/product)/([A-Z0-9]{10})")
        .context("not an Amazon product")?
        .to_uppercase();
    let ua = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Safari/537.36";
    let fetched = fetcher
        .fetch_text(url, Some("ja-JP"), "text/html", ua, true)
        .await?;
    let document = Html::parse_document(&fetched.body);
    if fetched.body[..fetched.body.len().min(20000)]
        .to_ascii_lowercase()
        .contains("captcha")
        && !fetched.body.contains("landingImage")
    {
        bail!("Amazon returned a captcha page");
    }
    let title = element_text(&document, "#productTitle")
        .or_else(|| meta_content(&document, "og:title"))
        .map(|v| normalize_spaces(&v));
    let description = element_text(&document, "#productDescription")
        .or_else(|| meta_content(&document, "description"))
        .map(|v| clip(&normalize_spaces(&v), 300));
    let image_element = Selector::parse("#landingImage")
        .ok()
        .and_then(|sel| document.select(&sel).next());
    let attrs = image_element.map(|e| e.value().clone());
    let dynamic = attrs
        .and_then(|a| a.attr("data-a-dynamic-image").map(str::to_string))
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok());
    let mut variants: Vec<Value> = dynamic
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(url, size)| {
            let width = size.get(0).and_then(Value::as_u64)?;
            let height = size.get(1).and_then(Value::as_u64)?;
            Some(json!({"url":url,"width":width,"height":height,"area":width*height}))
        })
        .collect();
    variants.sort_by_key(|v| v.get("area").and_then(Value::as_u64).unwrap_or_default());
    variants.reverse();
    for v in &mut variants {
        if let Some(obj) = v.as_object_mut() {
            obj.remove("area");
        }
    }
    let image_attrs = image_element.map(|e| e.value().clone());
    let thumbnail = image_attrs
        .and_then(|attrs| {
            attrs
                .attr("data-old-hires")
                .or_else(|| attrs.attr("src"))
                .map(str::to_string)
        })
        .or_else(|| variants.first().and_then(|v| js(v, "url")))
        .or_else(|| meta_content(&document, "og:image"));
    let player_url = meta_content(&document, "twitter:player");
    let mut product = Map::new();
    product.insert("asin".into(), asin.into());
    product.insert(
        "marketplace".into(),
        url.host_str().unwrap_or_default().into(),
    );
    product.insert(
        "imageVariants".into(),
        variants.into_iter().take(8).collect::<Vec<_>>().into(),
    );
    let mut detail = Map::new();
    detail.insert("product".into(), product.into_iter().collect());
    let mut result = summary(url, title);
    result.icon = Some("https://www.amazon.com/favicon.ico".into());
    result.description = description;
    result.thumbnail = thumbnail.clone();
    result.thumbnail_style = match meta_content(&document, "twitter:card").as_deref() {
        Some("summary") => Some("summary".into()),
        Some("summary_large_image") => Some("summary_large_image".into()),
        _ if result.thumbnail.is_some() => Some("summary_large_image".into()),
        _ => None,
    };
    result.sitename = Some("Amazon".into());
    result.player = Player {
        url: player_url.clone(),
        width: meta_content(&document, "twitter:player:width").and_then(|v| v.parse().ok()),
        height: meta_content(&document, "twitter:player:height").and_then(|v| v.parse().ok()),
        allow: if player_url.is_some() {
            vec!["fullscreen".into(), "encrypted-media".into()]
        } else {
            vec![]
        },
    };
    result.medias = thumbnail.map(|v| vec![v]);
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}
