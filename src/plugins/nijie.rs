use super::common::*;

pub(super) fn view_id(url: &Url) -> Option<String> {
    (url.path() == "/view.php")
        .then(|| query(url, "id"))
        .flatten()
}

pub(super) async fn summarize(fetcher: &Summarizer, url: &Url) -> anyhow::Result<Summary> {
    let _id = view_id(url).context("not a Nijie image")?;
    let fetched = fetcher
        .fetch_text(url, None, "text/html", "Mozilla/5.0", true)
        .await?;
    let image = json_ld(&fetched.body, "ImageObject").context("Nijie ImageObject was not found")?;
    let author = image.get("author").cloned().unwrap_or(Value::Null);
    let thumbnail = js(&image, "thumbnailUrl").or_else(|| js(&image, "contentUrl"));
    let content_url = js(&image, "contentUrl").or_else(|| thumbnail.clone());
    let mut detail = Map::new();
    detail.insert("author".into(), author);
    detail.insert("image".into(), image.clone());
    let mut result = summary(&fetched.final_url, js(&image, "name"));
    result.icon = Some("https://nijie.info/favicon.ico".into());
    result.description = js(&image, "description").map(|v| clip(&normalize_spaces(&v), 300));
    result.thumbnail = thumbnail.clone();
    result.thumbnail_style = thumbnail.map(|_| "summary_large_image".into());
    result.sitename = Some("ニジエ".into());
    result.sensitive = true;
    result.medias = content_url.map(|v| vec![v]);
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_view_id() {
        let url = Url::parse("https://nijie.info/view.php?id=366215").unwrap();
        assert_eq!(view_id(&url).as_deref(), Some("366215"));
    }

    #[test]
    fn rejects_other_pages() {
        assert!(view_id(&Url::parse("https://nijie.info/index.php").unwrap()).is_none());
        assert!(view_id(&Url::parse("https://nijie.info/view.php").unwrap()).is_none());
    }
}
