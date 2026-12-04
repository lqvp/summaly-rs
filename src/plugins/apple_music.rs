use super::common::*;

pub(super) fn content_parts(url: &Url) -> Option<(String, String, String)> {
    let segments: Vec<_> = url
        .path_segments()?
        .filter(|segment| !segment.is_empty())
        .collect();
    let country = segments.first()?.to_string();
    let kind = segments.get(1)?.to_string();
    let id = segments.last()?.to_string();
    (country.len() == 2
        && matches!(
            kind.as_str(),
            "album" | "song" | "playlist" | "music-video" | "artist"
        )
        && segments.len() >= 3
        && !id.is_empty())
    .then_some((country, kind, id))
}

pub(super) async fn summarize(
    fetcher: &Summarizer,
    url: &Url,
    lang: Option<&str>,
) -> anyhow::Result<Summary> {
    let (country, kind, id) = content_parts(url).context("not an Apple Music content URL")?;
    let page_result = fetcher
        .fetch_text(url, lang, "text/html", "Mozilla/5.0", true)
        .await;
    let mut oembed_url = Url::parse("https://music.apple.com/api/oembed")?;
    oembed_url
        .query_pairs_mut()
        .append_pair("url", url.as_str());
    let oembed_result = fetch_json(fetcher, &oembed_url, "Mozilla/5.0").await;
    if page_result.is_err() && oembed_result.is_err() {
        return Err(oembed_result
            .err()
            .unwrap_or_else(|| anyhow::anyhow!("fetch failed")));
    }
    let page = page_result.map(|page| page.body).unwrap_or_default();
    let document = Html::parse_document(&page);
    let data = oembed_result.unwrap_or(Value::Null);
    let player = js(&data, "html")
        .and_then(|html| parse_oembed_iframe(&html, data.get("width"), data.get("height")))
        .unwrap_or_default();
    let mut entity = Map::new();
    entity.insert("country".into(), country.into());
    entity.insert("type".into(), kind.clone().into());
    entity.insert("id".into(), id.into());
    if let Some(song_id) = query(url, "i") {
        entity.insert("songId".into(), song_id.into());
    }
    if let Some(content_id) = meta_content(&document, "apple:content_id") {
        entity.insert("contentId".into(), content_id.into());
    }
    let mut author = Map::new();
    put(&mut author, "name", data.get("author_name"));
    put(&mut author, "url", data.get("author_url"));
    if kind == "artist" {
        if let Some(name) = meta_content(&document, "apple:title") {
            author.insert("name".into(), name.into());
        }
        if let Some(artist_url) = meta_content(&document, "og:url") {
            author.insert("url".into(), artist_url.into());
        }
    }
    let mut detail = Map::new();
    detail.insert("entity".into(), entity.into_iter().collect());
    detail.insert("author".into(), author.into_iter().collect());
    let title = meta_content(&document, "apple:title").or_else(|| js(&data, "title"));
    let mut result = summary(url, title);
    result.description = meta_content(&document, "og:description")
        .or_else(|| meta_content(&document, "twitter:description"));
    result.icon = Some("https://music.apple.com/favicon.ico".into());
    result.thumbnail = js(&data, "thumbnail_url").or_else(|| meta_content(&document, "og:image"));
    result.medias = result.thumbnail.clone().map(|v| vec![v]);
    result.thumbnail_style = result
        .thumbnail
        .as_ref()
        .map(|_| "summary_large_image".into());
    result.sitename = Some("Apple Music".into());
    result.player = player;
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_album_parts() {
        let url = Url::parse("https://music.apple.com/us/album/thriller/269572838").unwrap();
        assert_eq!(
            content_parts(&url),
            Some(("us".into(), "album".into(), "269572838".into()))
        );
    }

    #[test]
    fn extracts_playlist_parts() {
        let url = Url::parse("https://music.apple.com/jp/playlist/example/pl.u-abc123").unwrap();
        assert_eq!(
            content_parts(&url),
            Some(("jp".into(), "playlist".into(), "pl.u-abc123".into()))
        );
    }

    #[test]
    fn rejects_browse_pages() {
        assert!(content_parts(&Url::parse("https://music.apple.com/us/browse").unwrap()).is_none());
    }
}
