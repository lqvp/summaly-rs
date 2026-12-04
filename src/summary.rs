use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Player {
    pub url: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub allow: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Summary {
    pub title: Option<String>,
    pub icon: Option<String>,
    pub description: Option<String>,
    pub thumbnail: Option<String>,
    pub thumbnail_style: Option<String>,
    pub sitename: Option<String>,
    pub player: Player,
    pub sensitive: bool,
    pub activity_pub: Option<String>,
    pub fediverse_creator: Option<String>,
    pub url: String,
    #[serde(skip)]
    pub cache_max_age: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub medias: Option<Vec<String>>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Summary {
    pub fn sanitize_urls(&mut self) {
        self.icon = sanitize_url_option(self.icon.take());
        self.thumbnail = sanitize_url_option(self.thumbnail.take());
        self.activity_pub = sanitize_url_option(self.activity_pub.take());
        self.player.url = sanitize_url_option(self.player.url.take());
        if let Some(medias) = &mut self.medias {
            medias.retain(|media| is_safe_http_url(media));
        }
    }
}

pub fn is_safe_http_url(raw: &str) -> bool {
    url::Url::parse(raw)
        .map(|url| matches!(url.scheme(), "http" | "https"))
        .unwrap_or(false)
}

pub fn sanitize_url_option(value: Option<String>) -> Option<String> {
    value.filter(|url| is_safe_http_url(url))
}
