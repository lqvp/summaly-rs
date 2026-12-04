use super::common::*;

pub(super) fn is_content(url: &Url) -> bool {
    url.path_segments()
        .is_some_and(|mut segments| segments.next().is_some_and(|segment| !segment.is_empty()))
}

pub(super) async fn summarize(fetcher: &Summarizer, url: &Url) -> anyhow::Result<Summary> {
    let mut oembed_url = Url::parse("https://soundcloud.com/oembed")?;
    oembed_url
        .query_pairs_mut()
        .append_pair("format", "json")
        .append_pair("url", url.as_str());
    let data = fetch_json(fetcher, &oembed_url, "Mozilla/5.0").await?;
    let player = js(&data, "html")
        .and_then(|html| parse_oembed_iframe(&html, data.get("width"), data.get("height")))
        .unwrap_or_default();
    let mut author = Map::new();
    put(&mut author, "name", data.get("author_name"));
    put(&mut author, "url", data.get("author_url"));
    let mut detail = Map::new();
    detail.insert("author".into(), author.into_iter().collect());
    detail.insert(
        "type".into(),
        js(&data, "type").unwrap_or_else(|| "rich".into()).into(),
    );
    let mut description = js(&data, "description");
    if description.is_none() {
        description = fetcher
            .fetch_text(url, None, "text/html", "Mozilla/5.0", true)
            .await
            .ok()
            .and_then(|page| {
                let document = Html::parse_document(&page.body);
                meta_content(&document, "og:description")
                    .or_else(|| meta_content(&document, "twitter:description"))
            });
    }
    let mut result = summary(url, js(&data, "title"));
    result.description = description.map(|html| clip(&normalize_spaces(&html_text(&html)), 300));
    result.icon = Some("https://soundcloud.com/favicon.ico".into());
    result.thumbnail = js(&data, "thumbnail_url");
    result.medias = result.thumbnail.clone().map(|v| vec![v]);
    result.thumbnail_style = result
        .thumbnail
        .as_ref()
        .map(|_| "summary_large_image".into());
    result.sitename = Some("SoundCloud".into());
    result.player = player;
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_content_urls() {
        assert!(is_content(
            &Url::parse("https://soundcloud.com/forss/flickermood").unwrap()
        ));
    }

    #[test]
    fn rejects_root_url() {
        assert!(!is_content(&Url::parse("https://soundcloud.com/").unwrap()));
    }
}
