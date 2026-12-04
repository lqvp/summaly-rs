use super::common::*;

pub(super) fn content_parts(url: &Url) -> Option<(String, String)> {
    let mut segments: Vec<_> = url
        .path_segments()?
        .filter(|segment| !segment.is_empty())
        .collect();
    if segments.first().is_some_and(|segment| {
        segment.len() == 2 && segment.chars().all(|ch| ch.is_ascii_lowercase())
    }) {
        segments.remove(0);
    }
    if segments
        .first()
        .is_some_and(|segment| *segment == "artworks")
        && let Some(id) = segments.get(1)
        && id.chars().all(|ch| ch.is_ascii_digit())
    {
        return Some(("illust".into(), id.to_string()));
    }
    if segments.first().is_some_and(|segment| *segment == "novel")
        && segments
            .get(1)
            .is_some_and(|segment| *segment == "show.php")
    {
        return query(url, "id").map(|id| ("novel".into(), id));
    }
    None
}

fn pixiv_body(data: &Value) -> anyhow::Result<Value> {
    if data.get("error").and_then(Value::as_bool).unwrap_or(true) {
        bail!(
            "Pixiv API error: {}",
            js(data, "message").unwrap_or_else(|| "unknown".into())
        );
    }
    Ok(data.get("body").cloned().unwrap_or(Value::Null))
}

fn tag_names(body: &Value) -> Vec<String> {
    body.get("tags")
        .and_then(|tags| tags.get("tags"))
        .and_then(Value::as_array)
        .map(|tags| {
            tags.iter()
                .filter_map(|tag| js(tag, "tag"))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
}

pub(super) async fn summarize(fetcher: &Summarizer, url: &Url) -> anyhow::Result<Summary> {
    let (kind, id) = content_parts(url).context("not a Pixiv work")?;
    let api = Url::parse(&format!("https://www.pixiv.net/ajax/{kind}/{id}"))?;
    let body = pixiv_body(&fetch_json(fetcher, &api, "Mozilla/5.0").await?)?;
    let pages = if kind == "illust" {
        let pages_api = Url::parse(&format!("https://www.pixiv.net/ajax/illust/{id}/pages"))?;
        fetch_json(fetcher, &pages_api, "Mozilla/5.0")
            .await
            .ok()
            .and_then(|data| pixiv_body(&data).ok())
            .and_then(|body| body.as_array().cloned())
            .unwrap_or_default()
    } else {
        vec![]
    };
    let thumbnail = Some(if kind == "illust" {
        format!("https://embed.pixiv.net/artwork.php?illust_id={id}")
    } else {
        format!("https://embed.pixiv.net/novel.php?id={id}")
    });
    let source_images: Vec<_> = if pages.is_empty() {
        body.get("urls")
            .and_then(|urls| js(urls, "regular"))
            .or_else(|| js(&body, "coverUrl"))
            .into_iter()
            .collect()
    } else {
        pages
            .iter()
            .filter_map(|page| page.get("urls"))
            .filter_map(|urls| js(urls, "regular"))
            .collect()
    };
    let medias = thumbnail.clone().map(|url| vec![url]);
    let tags = tag_names(&body);
    let mut author = Map::new();
    put(&mut author, "name", body.get("userName"));
    put(&mut author, "id", body.get("userId"));
    if let Some(user_id) = js(&body, "userId") {
        author.insert(
            "url".into(),
            format!("https://www.pixiv.net/users/{user_id}").into(),
        );
    }
    let mut stats = Map::new();
    for key in [
        "bookmarkCount",
        "likeCount",
        "viewCount",
        "commentCount",
        "imageResponseCount",
    ] {
        put(&mut stats, key, body.get(key));
    }
    let mut work = Map::new();
    work.insert("id".into(), id.into());
    work.insert("type".into(), kind.into());
    for key in [
        "pageCount",
        "width",
        "height",
        "xRestrict",
        "aiType",
        "createDate",
        "uploadDate",
        "characterCount",
        "wordCount",
        "readingTime",
    ] {
        put(&mut work, key, body.get(key));
    }
    work.insert(
        "sourceImages".into(),
        source_images
            .into_iter()
            .map(Value::String)
            .collect::<Vec<_>>()
            .into(),
    );
    let mut detail = Map::new();
    detail.insert("author".into(), author.into_iter().collect());
    detail.insert("work".into(), work.into_iter().collect());
    detail.insert("stats".into(), stats.into_iter().collect());
    detail.insert(
        "tags".into(),
        tags.into_iter()
            .map(Value::String)
            .collect::<Vec<_>>()
            .into(),
    );
    let mut result = summary(url, js(&body, "title"));
    result.description = js(&body, "description")
        .or_else(|| js(&body, "illustComment"))
        .map(|html| clip(&normalize_spaces(&html_text(&html)), 300));
    result.icon = Some("https://www.pixiv.net/favicon.ico".into());
    result.thumbnail = thumbnail.clone();
    result.thumbnail_style = thumbnail.map(|_| "summary_large_image".into());
    result.sitename = Some("pixiv".into());
    result.sensitive = body
        .get("xRestrict")
        .and_then(Value::as_u64)
        .unwrap_or_default()
        > 0;
    result.medias = medias;
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_artwork_id() {
        assert_eq!(
            content_parts(&Url::parse("https://www.pixiv.net/artworks/109438301").unwrap()),
            Some(("illust".into(), "109438301".into()))
        );
    }

    #[test]
    fn extracts_language_prefixed_artwork_id() {
        assert_eq!(
            content_parts(&Url::parse("https://www.pixiv.net/en/artworks/109438301").unwrap()),
            Some(("illust".into(), "109438301".into()))
        );
    }

    #[test]
    fn extracts_novel_id() {
        assert_eq!(
            content_parts(&Url::parse("https://www.pixiv.net/novel/show.php?id=20000000").unwrap()),
            Some(("novel".into(), "20000000".into()))
        );
    }

    #[test]
    fn rejects_profile_urls() {
        assert!(
            content_parts(&Url::parse("https://www.pixiv.net/users/88413104").unwrap()).is_none()
        );
    }
}
