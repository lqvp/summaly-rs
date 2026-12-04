use super::common::*;

pub(super) fn content_parts(url: &Url) -> Option<(String, String)> {
    let host = url.host_str()?.trim_start_matches("www.");
    let host = if host == "m.twitch.tv" {
        "twitch.tv"
    } else {
        host
    };
    let segments: Vec<_> = url
        .path_segments()?
        .filter(|segment| !segment.is_empty())
        .collect();
    if host == "clips.twitch.tv" {
        return segments
            .first()
            .map(|slug| ("clip".into(), slug.to_string()));
    }
    if host != "twitch.tv" {
        return None;
    }
    if segments.get(1).is_some_and(|segment| *segment == "clip")
        && let Some(slug) = segments.get(2)
    {
        return Some(("clip".into(), slug.to_string()));
    }
    if segments.first().is_some_and(|segment| *segment == "videos")
        && let Some(id) = segments.get(1)
    {
        return Some(("video".into(), id.to_string()));
    }
    let channel = segments.first()?;
    if matches!(
        *channel,
        "directory" | "settings" | "videos" | "clips" | "search" | "p"
    ) {
        return None;
    }
    Some(("channel".into(), channel.to_string()))
}

fn clean_title(title: Option<String>) -> Option<String> {
    title.map(|title| {
        title
            .strip_suffix(" - Twitch")
            .unwrap_or(&title)
            .trim()
            .to_string()
    })
}

pub(super) async fn summarize(fetcher: &Summarizer, url: &Url) -> anyhow::Result<Summary> {
    let (kind, id) = content_parts(url).context("not Twitch content")?;
    let fetched = fetcher
        .fetch_text(url, None, "text/html", "Mozilla/5.0", true)
        .await?;
    let document = Html::parse_document(&fetched.body);
    let player = fetcher
        .twitch_player_parent()
        .and_then(|parent| {
            let embed = match kind.as_str() {
                "clip" => {
                    let mut embed = Url::parse("https://clips.twitch.tv/embed").ok()?;
                    embed.query_pairs_mut().append_pair("clip", &id);
                    embed
                }
                "video" => {
                    let mut embed = Url::parse("https://player.twitch.tv/").ok()?;
                    embed
                        .query_pairs_mut()
                        .append_pair("video", &format!("v{id}"));
                    embed
                }
                _ => {
                    let mut embed = Url::parse("https://player.twitch.tv/").ok()?;
                    embed.query_pairs_mut().append_pair("channel", &id);
                    embed
                }
            };
            let mut embed = embed;
            embed.query_pairs_mut().append_pair("parent", parent);
            embed.query_pairs_mut().append_pair("autoplay", "false");
            Some(Player {
                url: Some(embed.to_string()),
                width: Some(480),
                height: Some(270),
                allow: vec![
                    "autoplay".into(),
                    "encrypted-media".into(),
                    "fullscreen".into(),
                    "picture-in-picture".into(),
                ],
            })
        })
        .unwrap_or_default();
    let mut entity = Map::new();
    entity.insert("type".into(), kind.into());
    entity.insert("id".into(), id.into());
    let mut detail = Map::new();
    detail.insert("entity".into(), entity.into_iter().collect());
    let mut result = summary(
        url,
        clean_title(
            meta_content(&document, "og:title")
                .or_else(|| meta_content(&document, "twitter:title")),
        ),
    );
    result.description = meta_content(&document, "og:description")
        .or_else(|| meta_content(&document, "twitter:description"))
        .map(|v| clip(&normalize_spaces(&v), 300));
    result.icon =
        Some("https://assets.twitch.tv/assets/favicon-32-5c61aa63605bca4f740d.png".into());
    result.thumbnail =
        meta_content(&document, "og:image").or_else(|| meta_content(&document, "twitter:image"));
    result.medias = result.thumbnail.clone().map(|v| vec![v]);
    result.thumbnail_style = result
        .thumbnail
        .as_ref()
        .map(|_| "summary_large_image".into());
    result.sitename = Some("Twitch".into());
    result.player = player;
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_channel_video_and_clip() {
        assert_eq!(
            content_parts(&Url::parse("https://www.twitch.tv/shroud").unwrap()),
            Some(("channel".into(), "shroud".into()))
        );
        assert_eq!(
            content_parts(&Url::parse("https://www.twitch.tv/videos/123456789").unwrap()),
            Some(("video".into(), "123456789".into()))
        );
        assert_eq!(
            content_parts(&Url::parse("https://clips.twitch.tv/SomeClipSlug").unwrap()),
            Some(("clip".into(), "SomeClipSlug".into()))
        );
    }

    #[test]
    fn extracts_channel_clip_and_mobile_channel() {
        assert_eq!(
            content_parts(&Url::parse("https://www.twitch.tv/shroud/clip/SomeClipSlug").unwrap()),
            Some(("clip".into(), "SomeClipSlug".into()))
        );
        assert_eq!(
            content_parts(&Url::parse("https://m.twitch.tv/shroud").unwrap()),
            Some(("channel".into(), "shroud".into()))
        );
    }

    #[test]
    fn rejects_twitch_directories() {
        assert!(content_parts(&Url::parse("https://www.twitch.tv/directory").unwrap()).is_none());
    }
}
