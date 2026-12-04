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

fn canonical_content_url(url: &Url) -> Url {
    let mut canonical = url.clone();
    if canonical.host_str() == Some("embed.music.apple.com") {
        let _ = canonical.set_host(Some("music.apple.com"));
    }
    canonical
}

pub(super) async fn summarize(
    fetcher: &Summarizer,
    url: &Url,
    lang: Option<&str>,
) -> anyhow::Result<Summary> {
    let (country, kind, id) = content_parts(url).context("not an Apple Music content URL")?;
    let content_url = canonical_content_url(url);
    let page_result = fetcher
        .fetch_text(&content_url, lang, "text/html", "Mozilla/5.0", true)
        .await;
    let page = page_result.map(|page| page.body).unwrap_or_default();
    let (
        page_title,
        page_description,
        page_thumbnail,
        apple_content_id,
        artist_name,
        artist_url,
        discovered_oembed,
    ) = {
        let document = Html::parse_document(&page);
        (
            meta_content(&document, "apple:title"),
            meta_content(&document, "og:description")
                .or_else(|| meta_content(&document, "twitter:description")),
            meta_content(&document, "og:image"),
            meta_content(&document, "apple:content_id"),
            meta_content(&document, "apple:title"),
            meta_content(&document, "og:url"),
            attr_content(&document, r#"link[type="application/json+oembed"]"#, "href")
                .and_then(|href| content_url.join(&href).ok()),
        )
    };
    let oembed_url = discovered_oembed.or_else(|| {
        let mut api = Url::parse("https://music.apple.com/api/oembed").ok()?;
        api.query_pairs_mut()
            .append_pair("url", content_url.as_str());
        Some(api)
    });
    let oembed_result = match oembed_url {
        Some(api) => fetch_json(fetcher, &api, "Mozilla/5.0").await,
        None => Err(anyhow::anyhow!("oEmbed URL was not found")),
    };
    if page.is_empty() && oembed_result.is_err() {
        return Err(oembed_result
            .err()
            .unwrap_or_else(|| anyhow::anyhow!("fetch failed")));
    }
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
    if let Some(content_id) = apple_content_id {
        entity.insert("contentId".into(), content_id.into());
    }
    let mut author = Map::new();
    put(&mut author, "name", data.get("author_name"));
    put(&mut author, "url", data.get("author_url"));
    if kind == "artist" {
        if let Some(name) = artist_name {
            author.insert("name".into(), name.into());
        }
        if let Some(artist_url) = artist_url {
            author.insert("url".into(), artist_url.into());
        }
    }
    let mut detail = Map::new();
    detail.insert("entity".into(), entity.into_iter().collect());
    detail.insert("author".into(), author.into_iter().collect());
    let title = page_title.or_else(|| js(&data, "title"));
    let mut result = summary(url, title);
    result.description = page_description;
    result.icon = Some("https://music.apple.com/favicon.ico".into());
    result.thumbnail = js(&data, "thumbnail_url").or(page_thumbnail);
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
    fn converts_embed_urls_to_content_urls() {
        let url = Url::parse("https://embed.music.apple.com/us/album/thriller/269572838").unwrap();
        assert_eq!(
            canonical_content_url(&url).as_str(),
            "https://music.apple.com/us/album/thriller/269572838"
        );
    }

    #[test]
    fn rejects_browse_pages() {
        assert!(content_parts(&Url::parse("https://music.apple.com/us/browse").unwrap()).is_none());
    }
}
