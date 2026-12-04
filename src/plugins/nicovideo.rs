use super::common::*;

pub(super) fn watch_id(url: &Url) -> Option<String> {
    path_regex(url, r"^/watch/([a-z]{2}\d+)")
}

fn first_text_or_array(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::Array(items)) => items.first().and_then(Value::as_str).map(Into::into),
        Some(Value::String(value)) => Some(value.clone()),
        _ => None,
    }
}

pub(super) async fn summarize(fetcher: &Summarizer, url: &Url) -> anyhow::Result<Summary> {
    let id = watch_id(url).context("not a Niconico video")?;
    let fetched = fetcher
        .fetch_text(url, None, "text/html", "Mozilla/5.0", true)
        .await?;
    let document = Html::parse_document(&fetched.body);
    let video = json_ld(&fetched.body, "VideoObject").unwrap_or(Value::Null);
    let thumbnail = first_text_or_array(video.get("thumbnailUrl"))
        .or_else(|| meta_content(&document, "og:image"));
    let embed = js(&video, "embedUrl")
        .or_else(|| Some(format!("https://embed.nicovideo.jp/watch/{id}?autoplay=1")));
    let author = video.get("author").cloned().unwrap_or(Value::Null);
    let mut stats = Map::new();
    put(&mut stats, "comments", video.get("commentCount"));
    if let Some(interactions) = video.get("interactionStatistic").and_then(Value::as_array) {
        for interaction in interactions {
            let action = js(interaction, "interactionType").unwrap_or_default();
            if action.ends_with("WatchAction") {
                put(&mut stats, "views", interaction.get("userInteractionCount"));
            } else if action.ends_with("WantAction") {
                put(
                    &mut stats,
                    "mylist",
                    interaction.get("userInteractionCount"),
                );
            }
        }
    }
    let mut video_extra = Map::new();
    video_extra.insert("id".into(), id.into());
    put(&mut video_extra, "duration", video.get("duration"));
    put(&mut video_extra, "uploadDate", video.get("uploadDate"));
    let mut detail = Map::new();
    detail.insert("author".into(), author);
    detail.insert("video".into(), video_extra.into_iter().collect());
    detail.insert("stats".into(), stats.into_iter().collect());
    let mut result = summary(
        url,
        js(&video, "name").or_else(|| meta_content(&document, "og:title")),
    );
    result.description = js(&video, "description")
        .or_else(|| meta_content(&document, "og:description"))
        .map(|v| clip(&normalize_spaces(&v), 300));
    result.icon = Some("https://resource.video.nimg.jp/web/images/favicon/favicon.ico".into());
    result.thumbnail = thumbnail.clone();
    result.medias = thumbnail.clone().map(|v| vec![v]);
    result.thumbnail_style = thumbnail.map(|_| "summary_large_image".into());
    result.sitename = Some("ニコニコ動画".into());
    result.player = Player {
        url: embed,
        width: Some(640),
        height: Some(360),
        allow: vec![
            "autoplay".into(),
            "encrypted-media".into(),
            "fullscreen".into(),
            "picture-in-picture".into(),
        ],
    };
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_watch_id() {
        assert_eq!(
            watch_id(&Url::parse("https://www.nicovideo.jp/watch/sm9").unwrap()).as_deref(),
            Some("sm9")
        );
    }

    #[test]
    fn rejects_non_watch_pages() {
        assert!(watch_id(&Url::parse("https://www.nicovideo.jp/").unwrap()).is_none());
    }
}
