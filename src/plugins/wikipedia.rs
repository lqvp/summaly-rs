use super::common::*;

pub(super) fn article_title(url: &Url) -> anyhow::Result<String> {
    let title = url
        .path()
        .strip_prefix("/wiki/")
        .filter(|v| !v.is_empty())
        .context("not an article")?;
    Ok(percent_encoding::percent_decode_str(title)
        .decode_utf8()
        .context("invalid article title encoding")?
        .into_owned())
}

pub(super) async fn summarize(fetcher: &Summarizer, url: &Url) -> anyhow::Result<Summary> {
    let host = url.host_str().context("host is required")?;
    let lang = host
        .split('.')
        .next()
        .filter(|v| !v.is_empty() && *v != "www")
        .context("language subdomain is missing")?;
    let title = article_title(url)?;
    let mut api = Url::parse(&format!("https://{lang}.wikipedia.org/w/api.php"))?;
    api.query_pairs_mut().extend_pairs([
        ("format", "json"),
        ("formatversion", "2"),
        ("action", "query"),
        ("prop", "extracts|pageimages|info"),
        ("inprop", "url"),
        ("exintro", "1"),
        ("explaintext", "1"),
        ("redirects", "1"),
        ("piprop", "thumbnail"),
        ("pithumbsize", "640"),
        ("titles", title.as_str()),
    ]);
    let data = fetch_json(fetcher, &api, "Mozilla/5.0").await?;
    let page = data
        .get("query")
        .and_then(|v| v.get("pages"))
        .and_then(Value::as_array)
        .and_then(|v| v.first())
        .cloned()
        .unwrap_or(Value::Null);
    if page.get("missing").is_some() {
        bail!("Wikipedia page was not found");
    }
    let thumbnail = page
        .get("thumbnail")
        .and_then(|v| js(v, "source"))
        .or_else(|| {
            Some(format!(
                "https://wikipedia.org/static/images/project-logos/{lang}wiki.png"
            ))
        });
    let mut page_extra = Map::new();
    put(&mut page_extra, "id", page.get("pageid"));
    put(&mut page_extra, "canonicalUrl", page.get("canonicalurl"));
    page_extra.insert("language".into(), lang.into());
    let mut detail = Map::new();
    detail.insert("page".into(), page_extra.into_iter().collect());
    let mut result = summary(url, js(&page, "title"));
    result.icon = Some("https://wikipedia.org/static/favicon/wikipedia.ico".into());
    result.description = js(&page, "extract").map(|v| clip(&normalize_spaces(&v), 300));
    result.thumbnail = thumbnail;
    result.thumbnail_style = Some("summary".into());
    result.sitename = Some("Wikipedia".into());
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_percent_encoded_article_title() {
        let url = Url::parse("https://ja.wikipedia.org/wiki/Rust_(%E3%83%97%E3%83%AD%E3%82%B0%E3%83%A9%E3%83%9F%E3%83%B3%E3%82%B0%E8%A8%80%E8%AA%9E)").unwrap();
        assert_eq!(article_title(&url).unwrap(), "Rust_(プログラミング言語)");
    }

    #[test]
    fn rejects_non_article_pages() {
        assert!(article_title(&Url::parse("https://ja.wikipedia.org/wiki/").unwrap()).is_err());
    }
}
