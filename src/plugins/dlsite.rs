use super::common::*;

pub(super) fn product_id(url: &Url) -> Option<String> {
    path_regex(url, r"/product_id/([A-Z]{2}\d+)")
}

pub(super) async fn summarize(
    fetcher: &Summarizer,
    url: &Url,
    lang: Option<&str>,
) -> anyhow::Result<Summary> {
    let product_id = product_id(url).context("not a DLsite product")?;
    let language = Some(lang.unwrap_or("ja-JP"));
    let fetched = match fetcher
        .fetch_text(url, language, "text/html", "Mozilla/5.0", true)
        .await
    {
        Ok(page) => page,
        Err(original_error) => {
            let alternate = if url.path().contains("/announce/") {
                url.as_str().replace("/announce/", "/work/")
            } else if url.path().contains("/work/") {
                url.as_str().replace("/work/", "/announce/")
            } else {
                return Err(original_error);
            };
            fetcher
                .fetch_text(
                    &Url::parse(&alternate)?,
                    language,
                    "text/html",
                    "Mozilla/5.0",
                    true,
                )
                .await?
        }
    };
    let document = Html::parse_document(&fetched.body);
    let product = json_ld(&fetched.body, "Product").unwrap_or(Value::Null);
    let images = match product.get("image") {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect::<Vec<_>>(),
        Some(Value::String(item)) => vec![item.clone()],
        _ => vec![],
    };
    let mut title = js(&product, "name").or_else(|| meta_content(&document, "og:title"));
    if let Some(value) = title {
        title = Some(value.split('|').next().unwrap_or(&value).trim().to_string());
    }
    let canonical = attr_content(&document, r#"link[rel="canonical"]"#, "href")
        .and_then(|v| resolve_url(&fetched.final_url, &v))
        .unwrap_or_else(|| fetched.final_url.to_string());
    let icon = attr_content(&document, r#"link[rel="icon"]"#, "href")
        .and_then(|v| resolve_url(&fetched.final_url, &v))
        .or_else(|| Some("https://www.dlsite.com/favicon.ico".into()));
    let service = fetched
        .final_url
        .path_segments()
        .and_then(|mut s| s.nth(1))
        .unwrap_or_default()
        .to_string();
    let thumbnail = meta_content(&document, "og:image").or_else(|| images.first().cloned());
    let mut detail = Map::new();
    detail.insert("product".into(), product.clone());
    detail.entry("product").and_modify(|v| {
        if let Some(obj) = v.as_object_mut() {
            obj.insert("id".into(), product_id.clone().into());
            obj.insert("service".into(), service.clone().into());
        }
    });
    let mut result = summary(
        &Url::parse(&canonical)?,
        title.map(|v| normalize_spaces(&v)),
    );
    result.icon = icon;
    result.description = js(&product, "description")
        .or_else(|| meta_content(&document, "og:description"))
        .or_else(|| meta_content(&document, "description"))
        .map(|v| clip(&normalize_spaces(&v), 300));
    result.thumbnail = thumbnail.clone();
    result.thumbnail_style = thumbnail.map(|_| "summary_large_image".into());
    result.sitename = Some("DLsite".into());
    result.sensitive = !matches!(service.as_str(), "home" | "comic" | "soft" | "app" | "ai");
    result.medias = (!images.is_empty()).then_some(images);
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_product_id() {
        let url =
            Url::parse("https://www.dlsite.com/home/work/=/product_id/RJ01760999.html").unwrap();
        assert_eq!(product_id(&url).as_deref(), Some("RJ01760999"));
    }

    #[test]
    fn rejects_non_product_pages() {
        let url = Url::parse("https://www.dlsite.com/home/").unwrap();
        assert!(product_id(&url).is_none());
    }
}
