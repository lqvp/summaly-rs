use super::common::*;

static TIKTOK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/@[^/]+/(?:video|photo)/(\d+)").unwrap());

pub(super) fn content_id(url: &Url) -> Option<String> {
    TIKTOK_RE
        .captures(url.path())?
        .get(1)
        .map(|m| m.as_str().into())
}

fn universal_item(html: &str) -> Option<Value> {
    let document = Html::parse_document(html);
    let text = element_text(&document, r#"script#__UNIVERSAL_DATA_FOR_REHYDRATION__"#)?;
    let data: Value = serde_json::from_str(&text).ok()?;
    data.get("__DEFAULT_SCOPE__")?
        .get("webapp.video-detail")?
        .get("itemInfo")?
        .get("itemStruct")
        .cloned()
}

pub(super) async fn summarize(fetcher: &Summarizer, url: &Url) -> anyhow::Result<Summary> {
    let id = content_id(url).context("not a TikTok video")?;
    let mut oembed_url = Url::parse("https://www.tiktok.com/oembed")?;
    oembed_url
        .query_pairs_mut()
        .append_pair("url", url.as_str());
    let oembed = fetch_json(fetcher, &oembed_url, "Mozilla/5.0").await?;
    let page = fetcher
        .fetch_text(url, None, "text/html", "Mozilla/5.0", true)
        .await
        .map(|page| page.body)
        .unwrap_or_default();
    let item = universal_item(&page).unwrap_or(Value::Null);
    let author = item.get("author").cloned().unwrap_or(Value::Null);
    let video = item.get("video").cloned().unwrap_or(Value::Null);
    let stats = item.get("stats").cloned().unwrap_or(Value::Null);
    let music = item.get("music").cloned().unwrap_or(Value::Null);
    let player = js(&oembed, "html")
        .and_then(|html| parse_oembed_iframe(&html, oembed.get("width"), oembed.get("height")))
        .unwrap_or_default();
    let thumbnail = js(&video, "originCover")
        .or_else(|| js(&video, "cover"))
        .or_else(|| js(&author, "avatarLarger"));
    let nickname = js(&author, "nickname").unwrap_or_else(|| "Post".into());
    let mut video_extra = Map::new();
    video_extra.insert("id".into(), id.into());
    put(&mut video_extra, "width", video.get("width"));
    put(&mut video_extra, "height", video.get("height"));
    put(&mut video_extra, "durationSeconds", video.get("duration"));
    put(&mut video_extra, "createdAt", item.get("createTime"));
    let mut detail = Map::new();
    detail.insert("author".into(), author);
    detail.insert("video".into(), video_extra.into_iter().collect());
    detail.insert("stats".into(), stats);
    detail.insert("music".into(), music);
    detail.insert(
        "hashtags".into(),
        item.get("challenges")
            .cloned()
            .unwrap_or(Value::Array(vec![])),
    );
    let mut result = summary(url, Some(format!("{nickname} on TikTok")));
    result.description = js(&item, "desc").map(|v| clip(&normalize_spaces(&v), 300));
    result.icon = Some("https://www.tiktok.com/favicon.ico".into());
    result.thumbnail = thumbnail.clone();
    result.thumbnail_style = thumbnail.clone().map(|_| "summary_large_image".into());
    result.sitename = Some("TikTok".into());
    result.player = player;
    result.medias = thumbnail.map(|v| vec![v]);
    result.cache_max_age = Some(86400);
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_video_and_photo_ids() {
        assert_eq!(
            content_id(
                &Url::parse("https://www.tiktok.com/@scout2015/video/6718335390845095173").unwrap()
            )
            .as_deref(),
            Some("6718335390845095173")
        );
        assert_eq!(
            content_id(&Url::parse("https://www.tiktok.com/@user/photo/1234567890").unwrap())
                .as_deref(),
            Some("1234567890")
        );
    }

    #[test]
    fn rejects_profile_urls() {
        assert!(content_id(&Url::parse("https://www.tiktok.com/@user").unwrap()).is_none());
    }
}
