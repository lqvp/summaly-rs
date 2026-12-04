use super::common::*;

pub(super) fn youtube_id(url: &Url) -> Option<String> {
    if host_matches(url, "youtu.be") {
        return url
            .path_segments()?
            .next()
            .filter(|v| !v.is_empty())
            .map(Into::into);
    }
    if url.path() == "/watch" {
        return query(url, "v");
    }
    path_regex(url, r"^/(?:shorts|embed|live)/([\w-]+)")
}
pub(super) async fn summarize(
    fetcher: &Summarizer,
    url: &Url,
    lang: Option<&str>,
) -> anyhow::Result<Summary> {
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
        .await
        .map(|page| page.body)
        .unwrap_or_default();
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
    result.medias = thumbnail.clone().map(|v| vec![v]);
    result.thumbnail_style = thumbnail.map(|_| "summary_large_image".into());
    result.sitename = Some("YouTube".into());
    result.player = player;
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_watch_and_short_url_ids() {
        assert_eq!(
            youtube_id(&Url::parse("https://www.youtube.com/watch?v=dQw4w9WgXcQ").unwrap())
                .as_deref(),
            Some("dQw4w9WgXcQ")
        );
        assert_eq!(
            youtube_id(&Url::parse("https://youtu.be/dQw4w9WgXcQ").unwrap()).as_deref(),
            Some("dQw4w9WgXcQ")
        );
    }

    #[test]
    fn extracts_shorts_embed_and_live_ids() {
        for path in ["shorts", "embed", "live"] {
            let url = Url::parse(&format!("https://www.youtube.com/{path}/abc-def_123")).unwrap();
            assert_eq!(youtube_id(&url).as_deref(), Some("abc-def_123"));
        }
    }

    #[test]
    fn rejects_channel_urls() {
        assert!(youtube_id(&Url::parse("https://www.youtube.com/@YouTube").unwrap()).is_none());
    }
}
