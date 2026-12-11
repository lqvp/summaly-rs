use serde::Deserialize;
#[cfg(not(target_arch = "wasm32"))]
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub user_agent: String,
    pub follow_redirects: bool,
    pub response_timeout_ms: u64,
    pub operation_timeout_ms: u64,
    pub content_length_limit: usize,
    pub content_length_required: bool,
    pub allow_private_networks: bool,
    pub twitch_player_parent: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: 3000,
            user_agent: format!(
                "SummalyBot/{} (+https://github.com/lqvp/summaly-rs)",
                env!("CARGO_PKG_VERSION")
            ),
            follow_redirects: false,
            response_timeout_ms: 20_000,
            operation_timeout_ms: 60_000,
            content_length_limit: 10 * 1024 * 1024,
            content_length_required: false,
            allow_private_networks: false,
            twitch_player_parent: None,
        }
    }
}

impl Config {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load(path: Option<&Path>) -> anyhow::Result<Self> {
        let explicit_path = path.map(Path::to_path_buf);
        let env_path = std::env::var("SUMMALY_CONFIG").ok().map(PathBuf::from);
        let config_path = explicit_path.or(env_path);
        let mut config = if let Some(path) = &config_path {
            let text = fs::read_to_string(path)?;
            let config: Self = serde_yaml::from_str(&text)?;
            config
        } else {
            Self::default()
        };

        if let Ok(host) = std::env::var("SUMMALY_HOST")
            && !host.is_empty()
        {
            config.host = host;
        }
        if let Ok(port) = std::env::var("SUMMALY_PORT")
            && !port.is_empty()
        {
            config.port = port.parse()?;
        }
        if let Ok(user_agent) = std::env::var("SUMMALY_USER_AGENT")
            && !user_agent.is_empty()
        {
            config.user_agent = user_agent;
        }
        if let Ok(value) = std::env::var("SUMMALY_FOLLOW_REDIRECTS") {
            config.follow_redirects = parse_bool(&value)?;
        }
        if let Ok(value) = std::env::var("SUMMALY_RESPONSE_TIMEOUT") {
            config.response_timeout_ms = value.parse()?;
        }
        if let Ok(value) = std::env::var("SUMMALY_OPERATION_TIMEOUT") {
            config.operation_timeout_ms = value.parse()?;
        }
        if let Ok(value) = std::env::var("SUMMALY_CONTENT_LENGTH_LIMIT") {
            config.content_length_limit = value.parse()?;
        }
        if let Ok(value) = std::env::var("SUMMALY_CONTENT_LENGTH_REQUIRED") {
            config.content_length_required = parse_bool(&value)?;
        }
        if let Ok(value) = std::env::var("SUMMALY_ALLOW_PRIVATE_NETWORKS") {
            config.allow_private_networks = parse_bool(&value)?;
        }
        if let Ok(value) = std::env::var("SUMMALY_TWITCH_PLAYER_PARENT")
            && !value.is_empty()
        {
            config.twitch_player_parent = Some(value);
        }

        Ok(config)
    }
}

pub(crate) fn parse_bool(value: &str) -> anyhow::Result<bool> {
    match value {
        "true" | "1" => Ok(true),
        "false" | "0" => Ok(false),
        _ => Err(anyhow::anyhow!("invalid boolean value: {value}")),
    }
}
