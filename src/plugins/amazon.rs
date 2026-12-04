use super::common::*;

pub(super) fn is_amazon(url: &Url) -> bool {
    [
        "amazon.com",
        "amazon.co.jp",
        "amazon.ca",
        "amazon.com.br",
        "amazon.com.mx",
        "amazon.co.uk",
        "amazon.de",
        "amazon.fr",
        "amazon.it",
        "amazon.es",
        "amazon.nl",
        "amazon.in",
        "amazon.com.au",
    ]
    .iter()
    .any(|domain| host_matches(url, domain))
}
pub(super) fn product_id(url: &Url) -> Option<String> {
    path_regex(url, r"/(?:dp|gp/product)/([A-Z0-9]{10})").map(|id| id.to_uppercase())
}

pub(super) async fn summarize(fetcher: &Summarizer, url: &Url) -> anyhow::Result<Summary> {
    let asin = product_id(url).context("not an Amazon product")?;
    let ua = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Safari/537.36";
    let fetched = fetcher
        .fetch_text(url, Some("ja-JP"), "text/html", ua, true)
        .await?;
    let document = Html::parse_document(&fetched.body);
    if fetched
        .body
        .get(..fetched.body.len().min(20000))
        .unwrap_or(&fetched.body)
        .to_ascii_lowercase()
        .contains("captcha")
        && !fetched.body.contains("landingImage")
    {
        bail!("Amazon returned a captcha page");
    }
    let title = element_text(&document, "#productTitle")
        .or_else(|| meta_content(&document, "og:title"))
        .map(|v| normalize_spaces(&v));
    let description = element_text(&document, "#productDescription")
        .or_else(|| meta_content(&document, "description"))
        .map(|v| clip(&normalize_spaces(&v), 300));
    let image_element = Selector::parse("#landingImage")
        .ok()
        .and_then(|sel| document.select(&sel).next());
    let attrs = image_element.map(|e| e.value().clone());
    let dynamic = attrs
        .and_then(|a| a.attr("data-a-dynamic-image").map(str::to_string))
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok());
    let mut variants: Vec<Value> = dynamic
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(url, size)| {
            let width = size.get(0).and_then(Value::as_u64)?;
            let height = size.get(1).and_then(Value::as_u64)?;
            Some(json!({"url":url,"width":width,"height":height,"area":width*height}))
        })
        .collect();
    variants.sort_by_key(|v| v.get("area").and_then(Value::as_u64).unwrap_or_default());
    variants.reverse();
    for v in &mut variants {
        if let Some(obj) = v.as_object_mut() {
            obj.remove("area");
        }
    }
    let image_attrs = image_element.map(|e| e.value().clone());
    let thumbnail = image_attrs
        .and_then(|attrs| {
            attrs
                .attr("data-old-hires")
                .filter(|value| !value.is_empty())
                .or_else(|| attrs.attr("src"))
                .map(str::to_string)
        })
        .or_else(|| variants.first().and_then(|v| js(v, "url")))
        .or_else(|| meta_content(&document, "og:image"));
    let player_url = meta_content(&document, "twitter:player");
    let mut product = Map::new();
    product.insert("asin".into(), asin.into());
    product.insert(
        "marketplace".into(),
        url.host_str().unwrap_or_default().into(),
    );
    product.insert(
        "imageVariants".into(),
        variants.into_iter().take(8).collect::<Vec<_>>().into(),
    );
    let mut detail = Map::new();
    detail.insert("product".into(), product.into_iter().collect());
    let mut result = summary(url, title);
    result.icon = Some("https://www.amazon.com/favicon.ico".into());
    result.description = description;
    result.thumbnail = thumbnail.clone();
    result.thumbnail_style = match meta_content(&document, "twitter:card").as_deref() {
        Some("summary") => Some("summary".into()),
        Some("summary_large_image") => Some("summary_large_image".into()),
        _ if result.thumbnail.is_some() => Some("summary_large_image".into()),
        _ => None,
    };
    result.sitename = Some("Amazon".into());
    result.player = Player {
        url: player_url.clone(),
        width: meta_content(&document, "twitter:player:width").and_then(|v| v.parse().ok()),
        height: meta_content(&document, "twitter:player:height").and_then(|v| v.parse().ok()),
        allow: if player_url.is_some() {
            vec!["fullscreen".into(), "encrypted-media".into()]
        } else {
            vec![]
        },
    };
    result.medias = thumbnail.map(|v| vec![v]);
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_amazon_product_urls() {
        let url = Url::parse("https://www.amazon.co.jp/dp/4297138581").unwrap();
        assert!(is_amazon(&url));
        assert_eq!(product_id(&url).as_deref(), Some("4297138581"));

        let url = Url::parse("https://amazon.com/gp/product/B0ABCDEF12").unwrap();
        assert_eq!(product_id(&url).as_deref(), Some("B0ABCDEF12"));
    }

    #[test]
    fn rejects_non_amazon_or_non_product_urls() {
        assert!(!is_amazon(
            &Url::parse("https://example.com/dp/4297138581").unwrap()
        ));
        assert!(product_id(&Url::parse("https://www.amazon.co.jp/").unwrap()).is_none());
    }
}
