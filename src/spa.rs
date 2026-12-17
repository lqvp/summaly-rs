use scraper::{Html, Selector};
use serde_json::Value;
use std::collections::VecDeque;
use url::Url;

/// Metadata recovered from embedded structured data in (S)PA pages:
/// JSON-LD (`application/ld+json`) and framework hydration state such as
/// Next.js `__NEXT_DATA__`. Used only as a fallback when the HTML meta
/// tags are missing, which is common for SPA shells.
#[derive(Default, Debug, PartialEq)]
pub(crate) struct EmbeddedMetadata {
    pub(crate) title: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) image: Option<String>,
}

const MAX_SCRIPT_BYTES: usize = 2 * 1024 * 1024;
const MAX_BFS_NODES: usize = 2000;
const MAX_BFS_DEPTH: usize = 8;

pub(crate) fn extract_embedded_metadata(document: &Html, base_url: &Url) -> EmbeddedMetadata {
    let mut result = EmbeddedMetadata::default();
    merge(&mut result, extract_json_ld(document));
    merge(&mut result, extract_next_data(document));
    if let Some(image) = result.image.clone() {
        // Anything that does not resolve to a fetchable http(s) URL (data:
        // URIs, junk strings) must not shadow later fallback candidates
        // such as apple-touch-icon.
        result.image = base_url
            .join(&image)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"))
            .map(|url| url.to_string());
    }
    result
}

fn merge(target: &mut EmbeddedMetadata, source: EmbeddedMetadata) {
    if target.title.is_none() {
        target.title = source.title;
    }
    if target.description.is_none() {
        target.description = source.description;
    }
    if target.image.is_none() {
        target.image = source.image;
    }
}

fn script_bodies(document: &Html, selector: &str) -> Vec<String> {
    let Some(selector) = Selector::parse(selector).ok() else {
        return Vec::new();
    };
    document
        .select(&selector)
        .map(|element| element.text().collect::<String>())
        .filter(|body| !body.trim().is_empty() && body.len() <= MAX_SCRIPT_BYTES)
        .collect()
}

fn extract_json_ld(document: &Html) -> EmbeddedMetadata {
    let mut result = EmbeddedMetadata::default();
    for body in script_bodies(document, r#"script[type="application/ld+json"]"#) {
        let Ok(value) = serde_json::from_str::<Value>(body.trim()) else {
            continue;
        };
        // Entities describing the page content (Article etc.) win over
        // site-wide entities (WebSite/Organization); otherwise a
        // site-wide description/image listed first would be merged into
        // an article's preview.
        let mut entities = json_ld_entities(&value);
        entities.sort_by_key(|entity| is_generic_container_entity(entity));
        for entity in entities {
            merge(&mut result, metadata_from_json_ld_entity(entity));
        }
    }
    result
}

fn json_ld_entities(value: &Value) -> Vec<&Value> {
    let mut entities = Vec::new();
    match value {
        Value::Array(items) => {
            for item in items {
                entities.extend(json_ld_entities(item));
            }
        }
        Value::Object(map) => {
            if let Some(Value::Array(graph)) = map.get("@graph") {
                for item in graph {
                    entities.extend(json_ld_entities(item));
                }
            }
            entities.push(value);
        }
        _ => {}
    }
    entities
}

fn is_generic_container_entity(entity: &Value) -> bool {
    let Some(map) = entity.as_object() else {
        return false;
    };
    match map.get("@type") {
        Some(Value::String(kind)) => {
            matches!(kind.as_str(), "WebSite" | "Organization")
        }
        Some(Value::Array(kinds)) => kinds
            .as_slice()
            .iter()
            .all(|kind| matches!(kind.as_str(), Some("WebSite" | "Organization"))),
        _ => false,
    }
}

fn metadata_from_json_ld_entity(entity: &Value) -> EmbeddedMetadata {
    let Some(map) = entity.as_object() else {
        return EmbeddedMetadata::default();
    };
    let type_is_generic_container = is_generic_container_entity(entity);

    // `headline` is always page content; `name` on a WebSite/Organization
    // entity is just the site name, so it is a weak fallback.
    let title = json_string(map.get("headline")).or(if type_is_generic_container {
        None
    } else {
        json_string(map.get("name"))
    });
    let description = json_string(map.get("description"));
    let image = json_ld_image(map.get("image")).or_else(|| json_ld_image(map.get("thumbnailUrl")));
    EmbeddedMetadata {
        title,
        description,
        image,
    }
}

fn json_ld_image(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(url) => non_empty_str(url),
        Value::Object(map) => json_string(map.get("url")),
        Value::Array(items) => items.iter().find_map(|item| json_ld_image(Some(item))),
        _ => None,
    }
}

fn extract_next_data(document: &Html) -> EmbeddedMetadata {
    let mut result = EmbeddedMetadata::default();
    for body in script_bodies(document, r#"script[id="__NEXT_DATA__"]"#) {
        let Ok(value) = serde_json::from_str::<Value>(body.trim()) else {
            continue;
        };
        merge(&mut result, search_state_keys(&value));
    }
    result
}

const TITLE_KEYS: &[&str] = &["title", "headline", "ogtitle", "pagetitle"];
const DESCRIPTION_KEYS: &[&str] = &["description", "ogdescription", "excerpt", "summary"];
const IMAGE_KEYS: &[&str] = &[
    "image",
    "ogimage",
    "thumbnail",
    "thumbnailurl",
    "coverimage",
    "coverimageurl",
    "heroimage",
    "eyecatch",
];

/// Breadth-first search for meta-like keys in framework hydration state.
/// Shallowest matches win; keys deeper in the tree increasingly describe
/// nested entities rather than the page itself.
fn search_state_keys(root: &Value) -> EmbeddedMetadata {
    let mut result = EmbeddedMetadata::default();
    let mut queue: VecDeque<(&Value, usize)> = VecDeque::new();
    queue.push_back((root, 0));
    let mut visited = 0;

    while let Some((value, depth)) = queue.pop_front() {
        if depth > MAX_BFS_DEPTH || visited >= MAX_BFS_NODES {
            break;
        }
        visited += 1;
        let Some(map) = value.as_object() else {
            continue;
        };
        for (key, item) in map {
            // The top-level `query`/`params` of Next.js state hold route
            // params (URL slugs), not page content; never descend into
            // them. Deeper `query` keys are application data (e.g.
            // `pageProps.query`) and must stay searchable.
            let normalized_key = key.to_ascii_lowercase();
            if depth == 0 && matches!(normalized_key.as_str(), "query" | "params") {
                continue;
            }
            if let Some(text) = item.as_str() {
                let normalized = normalized_key;
                if result.title.is_none() && TITLE_KEYS.contains(&normalized.as_str()) {
                    result.title = non_empty_str(text);
                }
                if result.description.is_none() && DESCRIPTION_KEYS.contains(&normalized.as_str()) {
                    // Keys like `description` are extremely common in nested
                    // entities; require some length to reduce noise.
                    if text.trim().chars().count() >= 8 {
                        result.description = non_empty_str(text);
                    }
                }
                if result.image.is_none() && IMAGE_KEYS.contains(&normalized.as_str()) {
                    let trimmed = text.trim();
                    if trimmed.starts_with("https://")
                        || trimmed.starts_with("http://")
                        || trimmed.starts_with('/')
                    {
                        result.image = non_empty_str(text);
                    }
                }
            }
            match item {
                Value::Object(_) | Value::Array(_) => {
                    if item.is_object() {
                        queue.push_back((item, depth + 1));
                    } else if let Value::Array(items) = item {
                        for element in items {
                            queue.push_back((element, depth + 1));
                        }
                    }
                }
                _ => {}
            }
        }
        if result.title.is_some() && result.description.is_some() && result.image.is_some() {
            break;
        }
    }
    result
}

fn json_string(value: Option<&Value>) -> Option<String> {
    value
        .and_then(|value| value.as_str())
        .and_then(non_empty_str)
}

fn non_empty_str(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(html: &str) -> Html {
        Html::parse_document(html)
    }

    #[test]
    fn extracts_json_ld_article() {
        let document = parse(
            r#"
            <html><head>
            <script type="application/ld+json">
            {"@context":"https://schema.org","@type":"NewsArticle","headline":"Article Headline","description":"Article description here.","image":{"@type":"ImageObject","url":"/img/cover.jpg"}}
            </script>
            </head></html>
        "#,
        );
        let base = Url::parse("https://example.com/articles/1").unwrap();
        let metadata = extract_embedded_metadata(&document, &base);
        assert_eq!(metadata.title.as_deref(), Some("Article Headline"));
        assert_eq!(
            metadata.description.as_deref(),
            Some("Article description here.")
        );
        assert_eq!(
            metadata.image.as_deref(),
            Some("https://example.com/img/cover.jpg")
        );
    }

    #[test]
    fn json_ld_skips_website_name_and_handles_graph() {
        let document = parse(
            r#"
            <html><head>
            <script type="application/ld+json">
            {"@context":"https://schema.org","@graph":[
                {"@type":"WebSite","name":"Site Name"},
                {"@type":"BlogPosting","headline":"Post Title","image":["https://cdn.example.com/a.jpg"]}
            ]}
            </script>
            </head></html>
        "#,
        );
        let base = Url::parse("https://example.com/").unwrap();
        let metadata = extract_embedded_metadata(&document, &base);
        assert_eq!(metadata.title.as_deref(), Some("Post Title"));
        assert_eq!(
            metadata.image.as_deref(),
            Some("https://cdn.example.com/a.jpg")
        );
    }

    #[test]
    fn extracts_next_data_page_props() {
        let document = parse(
            r#"
            <html><head><title>My App</title>
            <script id="__NEXT_DATA__" type="application/json">
            {"props":{"pageProps":{"post":{"title":"Hello SPA","description":"A sufficiently long description.","ogImage":"https://cdn.example.com/og.png"}}}}
            </script>
            </head></html>
        "#,
        );
        let base = Url::parse("https://example.com/posts/1").unwrap();
        let metadata = extract_embedded_metadata(&document, &base);
        assert_eq!(metadata.title.as_deref(), Some("Hello SPA"));
        assert_eq!(
            metadata.description.as_deref(),
            Some("A sufficiently long description.")
        );
        assert_eq!(
            metadata.image.as_deref(),
            Some("https://cdn.example.com/og.png")
        );
    }

    #[test]
    fn next_data_skips_route_query_slugs() {
        let document = parse(
            r#"
            <html><head>
            <script id="__NEXT_DATA__" type="application/json">
            {"props":{"pageProps":{"post":{"title":"Real Article Title"}}},"query":{"title":"url-slug-title"}}
            </script>
            </head></html>
        "#,
        );
        let base = Url::parse("https://example.com/posts/url-slug-title").unwrap();
        let metadata = extract_embedded_metadata(&document, &base);
        assert_eq!(metadata.title.as_deref(), Some("Real Article Title"));
    }

    #[test]
    fn next_data_pageprops_query_stays_searchable() {
        let document = parse(
            r#"
            <html><head>
            <script id="__NEXT_DATA__" type="application/json">
            {"props":{"pageProps":{"query":{"title":"Title From Nested Query"}}},"query":{"title":"slug"}}
            </script>
            </head></html>
        "#,
        );
        let base = Url::parse("https://example.com/").unwrap();
        let metadata = extract_embedded_metadata(&document, &base);
        assert_eq!(metadata.title.as_deref(), Some("Title From Nested Query"));
    }

    #[test]
    fn embedded_image_must_resolve_to_http() {
        let document = parse(
            r#"
            <html><head>
            <script type="application/ld+json">
            {"@context":"https://schema.org","@type":"Article","headline":"T","image":"data:image/png;base64,xxxx"}
            </script>
            </head></html>
        "#,
        );
        let base = Url::parse("https://example.com/").unwrap();
        let metadata = extract_embedded_metadata(&document, &base);
        assert_eq!(metadata.image, None);
    }

    #[test]
    fn json_ld_article_wins_over_site_wide_entity() {
        let document = parse(
            r#"
            <html><head>
            <script type="application/ld+json">
            {"@context":"https://schema.org","@graph":[
                {"@type":"WebSite","name":"Site","description":"Site-wide description here.","image":"https://example.com/site-logo.png"},
                {"@type":"Article","headline":"Article Title","description":"Article-specific description.","image":"https://example.com/article.png"}
            ]}
            </script>
            </head></html>
        "#,
        );
        let base = Url::parse("https://example.com/").unwrap();
        let metadata = extract_embedded_metadata(&document, &base);
        assert_eq!(metadata.title.as_deref(), Some("Article Title"));
        assert_eq!(
            metadata.description.as_deref(),
            Some("Article-specific description.")
        );
        assert_eq!(
            metadata.image.as_deref(),
            Some("https://example.com/article.png")
        );
    }

    #[test]
    fn next_data_ignores_short_description_noise() {
        let document = parse(
            r#"
            <html><head>
            <script id="__NEXT_DATA__" type="application/json">
            {"props":{"pageProps":{"item":{"description":"n/a","title":"Real Title"}}}}
            </script>
            </head></html>
        "#,
        );
        let base = Url::parse("https://example.com/").unwrap();
        let metadata = extract_embedded_metadata(&document, &base);
        assert_eq!(metadata.title.as_deref(), Some("Real Title"));
        assert_eq!(metadata.description, None);
    }
}
