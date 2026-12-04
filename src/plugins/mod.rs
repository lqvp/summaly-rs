mod amazon;
mod dlsite;
mod iwara;
mod komiflo;
mod nijie;
mod spotify;
mod wikipedia;
mod x;
mod youtube;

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
    if (host_matches(url, "x.com") || host_matches(url, "twitter.com"))
        && x::tweet_id(url).is_some()
    {
        return Some(x::x_tweet(fetcher, url, lang).await);
    }
    if (host_matches(url, "youtube.com") || host_matches(url, "youtu.be"))
        && youtube::youtube_id(url).is_some()
    {
        return Some(youtube::youtube(fetcher, url, lang).await);
    }
    if host_matches(url, "open.spotify.com") {
        return Some(spotify::spotify(fetcher, url).await);
    }
    if host_matches(url, "iwara.tv") && path_regex(url, r"^/videos?/([A-Za-z0-9]+)").is_some() {
        return Some(iwara::iwara(fetcher, url).await);
    }
    if host_matches(url, "komiflo.com") && komiflo::komiflo_id(url).is_some() {
        return Some(komiflo::komiflo(fetcher, url).await);
    }
    if host_matches(url, "dlsite.com") && path_regex(url, r"/product_id/([A-Z]{2}\d+)").is_some() {
        return Some(dlsite::dlsite(fetcher, url, lang).await);
    }
    if host_matches(url, "nijie.info") && url.path() == "/view.php" && query(url, "id").is_some() {
        return Some(nijie::nijie(fetcher, url).await);
    }
    if host_matches(url, "wikipedia.org") && url.path().starts_with("/wiki/") {
        return Some(wikipedia::wikipedia(fetcher, url).await);
    }
    if amazon::is_amazon(url) && path_regex(url, r"/(?:dp|gp/product)/([A-Z0-9]{10})").is_some() {
        return Some(amazon::amazon(fetcher, url).await);
    }
    None
}

pub(super) fn host_matches(url: &Url, domain: &str) -> bool {
    let host = url
        .host_str()
        .unwrap_or_default()
        .trim_start_matches("www.");
    host == domain || host.ends_with(&format!(".{domain}"))
}
pub(super) fn path_regex(url: &Url, pattern: &str) -> Option<String> {
    Regex::new(pattern)
        .ok()?
        .captures(url.path())?
        .get(1)
        .map(|m| m.as_str().into())
}
pub(super) fn query(url: &Url, key: &str) -> Option<String> {
    url.query_pairs()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}
pub(super) fn js(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(|v| v.as_str())
        .filter(|v| !v.is_empty())
        .map(Into::into)
}
pub(super) fn put(target: &mut Map<String, Value>, key: &str, value: Option<&Value>) {
    if let Some(value) = value.filter(|v| !v.is_null()) {
        target.insert(key.into(), value.clone());
    }
}
pub(super) fn extra(value: Value) -> Map<String, Value> {
    let mut flattened = Map::new();
    flattened.insert("extra".into(), value);
    flattened
}
pub(super) fn summary(url: &Url, title: Option<String>) -> Summary {
    Summary {
        title,
        url: url.to_string(),
        ..Summary::default()
    }
}
pub(super) fn json_ld(html: &str, kind: &str) -> Option<Value> {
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
pub(super) fn escape_json_controls(input: &str) -> String {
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
pub(super) fn balanced_json(text: &str, start: usize) -> Option<String> {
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

pub(super) async fn fetch_json(
    fetcher: &Summarizer,
    url: &Url,
    user_agent: &str,
) -> anyhow::Result<Value> {
    let fetched = fetcher
        .fetch_text(url, None, "application/json", user_agent, true)
        .await?;
    Ok(serde_json::from_str(&fetched.body)?)
}
