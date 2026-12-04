use super::common::*;

static TWEET_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/[^/]+/status(?:es)?/(\d+)").unwrap());
pub(super) fn tweet_id(url: &Url) -> Option<String> {
    TWEET_RE
        .captures(url.path())?
        .get(1)
        .map(|m| m.as_str().into())
}
pub(super) async fn summarize(
    fetcher: &Summarizer,
    url: &Url,
    lang: Option<&str>,
) -> anyhow::Result<Summary> {
    let id = tweet_id(url).context("not a tweet")?;
    let mut api = Url::parse("https://cdn.syndication.twimg.com/tweet-result")?;
    api.query_pairs_mut()
        .append_pair("id", &id)
        .append_pair("token", "x");
    if let Some(lang) = lang {
        api.query_pairs_mut().append_pair("lang", lang);
    }
    let fetched = fetcher
        .fetch_text(&api, None, "application/json", "Mozilla/5.0", true)
        .await?;
    let tweet: Value = serde_json::from_str(&fetched.body)?;
    if js(&tweet, "id_str").is_none() {
        bail!("tweet payload was empty");
    }
    let user = tweet.get("user").cloned().unwrap_or(Value::Null);
    let mut text = js(&tweet, "text").unwrap_or_default();
    let media = tweet
        .get("mediaDetails")
        .or_else(|| tweet.get("media_details"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !media.is_empty() {
        let mut parts: Vec<_> = text.split_whitespace().collect();
        if parts.last().is_some_and(|part| part.starts_with("http")) {
            parts.pop();
        }
        text = parts.join(" ");
    }
    let photos: Vec<String> = media
        .iter()
        .filter_map(|m| js(m, "media_url_https"))
        .collect();
    let thumbnail = photos
        .first()
        .cloned()
        .or_else(|| js(&user, "profile_image_url_https"));
    let mut author = Map::new();
    put(&mut author, "name", user.get("name"));
    put(&mut author, "username", user.get("screen_name"));
    put(&mut author, "avatar", user.get("profile_image_url_https"));
    let mut stats = Map::new();
    put(&mut stats, "likes", tweet.get("favorite_count"));
    put(&mut stats, "replies", tweet.get("conversation_count"));
    put(&mut stats, "retweets", tweet.get("retweet_count"));
    let mut detail = Map::new();
    detail.insert("author".into(), author.into());
    detail.insert("stats".into(), stats.into());
    detail.insert("media".into(), Value::Array(media.clone()));
    let mut result = summary(
        url,
        Some(format!(
            "{} on X",
            js(&user, "name").unwrap_or_else(|| "Post".into())
        )),
    );
    result.description = (!text.is_empty()).then(|| clip(&normalize_spaces(&text), 300));
    result.icon = Some("https://abs.twimg.com/favicons/twitter.3.ico".into());
    result.thumbnail = thumbnail.clone();
    result.thumbnail_style = thumbnail.as_ref().map(|_| "summary_large_image".into());
    result.sitename = Some("X".into());
    result.sensitive = tweet
        .get("possibly_sensitive")
        .and_then(Value::as_bool)
        .unwrap_or_default();
    result.medias = (!photos.is_empty()).then_some(photos);
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_status_id() {
        let url = Url::parse("https://x.com/jack/status/20").unwrap();
        assert_eq!(tweet_id(&url).as_deref(), Some("20"));
        let legacy = Url::parse("https://twitter.com/jack/statuses/20").unwrap();
        assert_eq!(tweet_id(&legacy).as_deref(), Some("20"));
    }

    #[test]
    fn rejects_profile_urls() {
        assert!(tweet_id(&Url::parse("https://x.com/jack").unwrap()).is_none());
    }
}
