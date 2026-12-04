use super::common::*;

pub(super) fn video_id(url: &Url) -> Option<String> {
    path_regex(url, r"^/videos?/([A-Za-z0-9]+)")
}

pub(super) async fn summarize(fetcher: &Summarizer, url: &Url) -> anyhow::Result<Summary> {
    let id = video_id(url).context("not an Iwara video")?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_video_id() {
        assert_eq!(
            video_id(&Url::parse("https://www.iwara.tv/videos/tO9eIw87DEhL7Z").unwrap()).as_deref(),
            Some("tO9eIw87DEhL7Z")
        );
        assert_eq!(
            video_id(&Url::parse("https://www.iwara.tv/video/abc123").unwrap()).as_deref(),
            Some("abc123")
        );
    }

    #[test]
    fn rejects_profile_urls() {
        assert!(video_id(&Url::parse("https://www.iwara.tv/profile/user").unwrap()).is_none());
    }
}
