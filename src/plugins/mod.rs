mod amazon;
mod apple_music;
mod common;
mod dlsite;
mod nicovideo;
mod pixiv;
mod soundcloud;
mod spotify;
mod tiktok;
mod twitch;
mod vimeo;
mod wikipedia;
mod x;
mod youtube;

use crate::{scrape::Summarizer, summary::Summary};
use common::host_matches;
use url::Url;

pub(crate) async fn summarize(
    fetcher: &Summarizer,
    url: &Url,
    lang: Option<&str>,
) -> Option<anyhow::Result<Summary>> {
    if (host_matches(url, "x.com") || host_matches(url, "twitter.com"))
        && x::tweet_id(url).is_some()
    {
        return Some(x::summarize(fetcher, url, lang).await);
    }
    if (host_matches(url, "youtube.com") || host_matches(url, "youtu.be"))
        && youtube::youtube_id(url).is_some()
    {
        return Some(youtube::summarize(fetcher, url, lang).await);
    }
    if host_matches(url, "open.spotify.com") {
        return Some(spotify::summarize(fetcher, url).await);
    }
    if host_matches(url, "soundcloud.com") && soundcloud::is_content(url) {
        return Some(soundcloud::summarize(fetcher, url).await);
    }
    if host_matches(url, "music.apple.com") && apple_music::content_parts(url).is_some() {
        return Some(apple_music::summarize(fetcher, url, lang).await);
    }
    if host_matches(url, "tiktok.com") && tiktok::content_id(url).is_some() {
        return Some(tiktok::summarize(fetcher, url).await);
    }
    if host_matches(url, "vimeo.com") && vimeo::video_id(url).is_some() {
        return Some(vimeo::summarize(fetcher, url).await);
    }
    if host_matches(url, "nicovideo.jp") && nicovideo::watch_id(url).is_some() {
        return Some(nicovideo::summarize(fetcher, url).await);
    }
    if host_matches(url, "pixiv.net") && pixiv::content_parts(url).is_some() {
        return Some(pixiv::summarize(fetcher, url).await);
    }
    if (host_matches(url, "twitch.tv") || host_matches(url, "clips.twitch.tv"))
        && twitch::content_parts(url).is_some()
    {
        return Some(twitch::summarize(fetcher, url).await);
    }
    if host_matches(url, "dlsite.com") && dlsite::product_id(url).is_some() {
        return Some(dlsite::summarize(fetcher, url, lang).await);
    }
    if host_matches(url, "wikipedia.org") && url.path().starts_with("/wiki/") {
        return Some(wikipedia::summarize(fetcher, url).await);
    }
    if amazon::is_amazon(url) && amazon::product_id(url).is_some() {
        return Some(amazon::summarize(fetcher, url).await);
    }
    None
}
