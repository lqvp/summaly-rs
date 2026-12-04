use super::common::*;

pub(super) async fn summarize(fetcher: &Summarizer, url: &Url) -> anyhow::Result<Summary> {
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
    result.medias = result.thumbnail.clone().map(|v| vec![v]);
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
