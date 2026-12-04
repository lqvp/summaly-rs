use super::common::*;

pub(super) fn video_id(url: &Url) -> Option<String> {
    let segments: Vec<_> = url
        .path_segments()?
        .filter(|segment| !segment.is_empty())
        .collect();
    if let Some(position) = segments.iter().position(|segment| *segment == "video")
        && let Some(id) = segments.get(position + 1)
        && id.chars().all(|ch| ch.is_ascii_digit())
    {
        return Some(id.to_string());
    }
    let numeric = |segment: &&&str| segment.chars().all(|ch| ch.is_ascii_digit());
    if matches!(
        segments.first().copied(),
        Some("album" | "channels" | "groups" | "showcase")
    ) {
        return segments.iter().rev().find(numeric).map(|s| s.to_string());
    }
    segments.iter().find(numeric).map(|s| s.to_string())
}

pub(super) async fn summarize(fetcher: &Summarizer, url: &Url) -> anyhow::Result<Summary> {
    let id = video_id(url).context("not a Vimeo video")?;
    let mut oembed_url = Url::parse("https://vimeo.com/api/oembed.json")?;
    oembed_url
        .query_pairs_mut()
        .append_pair("url", url.as_str());
    let data = fetch_json(fetcher, &oembed_url, "Mozilla/5.0").await?;
    let player = js(&data, "html")
        .and_then(|html| parse_oembed_iframe(&html, data.get("width"), data.get("height")))
        .unwrap_or_default();
    let mut author = Map::new();
    put(&mut author, "name", data.get("author_name"));
    put(&mut author, "url", data.get("author_url"));
    put(&mut author, "accountType", data.get("account_type"));
    let mut video = Map::new();
    video.insert("id".into(), id.into());
    put(&mut video, "durationSeconds", data.get("duration"));
    put(&mut video, "width", data.get("width"));
    put(&mut video, "height", data.get("height"));
    let mut detail = Map::new();
    detail.insert("author".into(), author.into_iter().collect());
    detail.insert("video".into(), video.into_iter().collect());
    let mut result = summary(url, js(&data, "title"));
    result.description = js(&data, "description").map(|v| clip(&normalize_spaces(&v), 300));
    result.icon = Some("https://vimeo.com/favicon.ico".into());
    result.thumbnail = js(&data, "thumbnail_url");
    result.medias = result.thumbnail.clone().map(|v| vec![v]);
    result.thumbnail_style = result
        .thumbnail
        .as_ref()
        .map(|_| "summary_large_image".into());
    result.sitename = Some("Vimeo".into());
    result.player = player;
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_numeric_video_id() {
        assert_eq!(
            video_id(&Url::parse("https://vimeo.com/76979871").unwrap()).as_deref(),
            Some("76979871")
        );
        assert_eq!(
            video_id(&Url::parse("https://vimeo.com/channels/staffpicks/76979871").unwrap())
                .as_deref(),
            Some("76979871")
        );
    }

    #[test]
    fn uses_video_id_inside_album_urls() {
        assert_eq!(
            video_id(&Url::parse("https://vimeo.com/album/123456/video/76979871").unwrap())
                .as_deref(),
            Some("76979871")
        );
    }

    #[test]
    fn ignores_numeric_unlisted_hash() {
        assert_eq!(
            video_id(&Url::parse("https://vimeo.com/76979871/123456789").unwrap()).as_deref(),
            Some("76979871")
        );
    }

    #[test]
    fn uses_video_id_after_numeric_channel_name() {
        assert_eq!(
            video_id(&Url::parse("https://vimeo.com/channels/123456/76979871").unwrap()).as_deref(),
            Some("76979871")
        );
    }

    #[test]
    fn rejects_non_video_paths() {
        assert!(video_id(&Url::parse("https://vimeo.com/staff").unwrap()).is_none());
    }
}
