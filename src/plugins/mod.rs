mod amazon;
mod common;
mod dlsite;
mod iwara;
mod komiflo;
mod nijie;
mod spotify;
mod wikipedia;
mod x;
mod youtube;

use crate::{scrape::Summarizer, summary::Summary};
use common::{host_matches, path_regex, query};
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
    if host_matches(url, "iwara.tv") && path_regex(url, r"^/videos?/([A-Za-z0-9]+)").is_some() {
        return Some(iwara::summarize(fetcher, url).await);
    }
    if host_matches(url, "komiflo.com") && komiflo::komiflo_id(url).is_some() {
        return Some(komiflo::summarize(fetcher, url).await);
    }
    if host_matches(url, "dlsite.com") && path_regex(url, r"/product_id/([A-Z]{2}\d+)").is_some() {
        return Some(dlsite::summarize(fetcher, url, lang).await);
    }
    if host_matches(url, "nijie.info") && url.path() == "/view.php" && query(url, "id").is_some() {
        return Some(nijie::summarize(fetcher, url).await);
    }
    if host_matches(url, "wikipedia.org") && url.path().starts_with("/wiki/") {
        return Some(wikipedia::summarize(fetcher, url).await);
    }
    if amazon::is_amazon(url) && path_regex(url, r"/(?:dp|gp/product)/([A-Z0-9]{10})").is_some() {
        return Some(amazon::summarize(fetcher, url).await);
    }
    None
}
