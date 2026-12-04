use super::common::*;

pub(super) fn komiflo_id(url: &Url) -> Option<String> {
    path_regex(url, r"^/(?:#!/)?comics/(\d+)").or_else(|| {
        let fragment = url.fragment()?.trim_start_matches("!/");
        Regex::new(r"^/?comics/(\d+)")
            .ok()?
            .captures(fragment)?
            .get(1)
            .map(|m| m.as_str().into())
    })
}
pub(super) async fn summarize(fetcher: &Summarizer, url: &Url) -> anyhow::Result<Summary> {
    let id = komiflo_id(url).context("not a Komiflo comic")?;
    let api = Url::parse(&format!("https://api.komiflo.com/content/id/{id}"))?;
    let data = fetch_json(fetcher, &api, "Mozilla/5.0").await?;
    let content = data.get("content").cloned().unwrap_or(Value::Null);
    let child = content
        .get("children")
        .and_then(Value::as_array)
        .and_then(|v| v.first())
        .cloned()
        .unwrap_or(Value::Null);
    let named = content
        .get("named_imgs")
        .or(child.get("named_imgs"))
        .cloned()
        .unwrap_or(Value::Null);
    let cover = named.get("cover").cloned().unwrap_or(Value::Null);
    let cdn = js(&content, "cdn_thumbs")
        .or_else(|| js(&child, "cdn_thumbs"))
        .unwrap_or_else(|| "https://t.komiflo.com".into());
    let thumbnail = js(&cover, "filename").map(|name| format!("{cdn}/346_mobile/{name}"));
    let title = content
        .get("data")
        .and_then(|v| js(v, "title"))
        .or_else(|| js(&content, "title"))
        .or_else(|| child.get("data").and_then(|v| js(v, "title")))
        .or_else(|| js(&child, "title"));
    let mut comic = Map::new();
    for key in [
        "id",
        "type",
        "slug",
        "page_count",
        "published",
        "likes_count",
        "comments_count",
    ] {
        put(&mut comic, key, content.get(key));
    }
    if let Some(count) = content
        .get("children")
        .and_then(Value::as_array)
        .map(Vec::len)
    {
        comic.insert("childCount".into(), count.into());
    }
    let mut detail = Map::new();
    detail.insert("comic".into(), comic.into_iter().collect());
    detail.insert("cover".into(), cover);
    let mut result = summary(url, title);
    result.icon = Some("https://komiflo.com/favicon.ico".into());
    result.thumbnail = thumbnail.clone();
    result.thumbnail_style = thumbnail.clone().map(|_| "summary_large_image".into());
    result.sitename = Some("Komiflo".into());
    result.sensitive = true;
    result.medias = thumbnail.map(|v| vec![v]);
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_comic_id_from_hash_router_urls() {
        let url = Url::parse("https://komiflo.com/#!/comics/1").unwrap();
        assert_eq!(komiflo_id(&url).as_deref(), Some("1"));
    }

    #[test]
    fn extracts_comic_id_from_plain_paths() {
        let url = Url::parse("https://komiflo.com/comics/123").unwrap();
        assert_eq!(komiflo_id(&url).as_deref(), Some("123"));
    }

    #[test]
    fn rejects_non_comic_urls() {
        assert!(komiflo_id(&Url::parse("https://komiflo.com/").unwrap()).is_none());
    }
}
