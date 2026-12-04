pub(super) use crate::{
    scrape::{
        Summarizer, attr_content, clip, element_text, meta_content, normalize_spaces,
        parse_oembed_iframe, resolve_url,
    },
    summary::{Player, Summary},
};
pub(super) use anyhow::{Context, bail};
pub(super) use regex::Regex;
pub(super) use scraper::{Html, Selector};
pub(super) use serde_json::{Map, Value, json};
pub(super) use std::sync::LazyLock;
pub(super) use url::Url;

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
pub(super) fn html_text(html: &str) -> String {
    Html::parse_fragment(html)
        .root_element()
        .text()
        .collect::<String>()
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
