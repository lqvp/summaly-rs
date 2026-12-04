use serde::Deserialize;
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
    pub plugins: Vec<PluginConfig>,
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
            plugins: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PluginConfig {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub hosts: Vec<String>,
    pub path_pattern: Option<String>,
    pub phase: PluginPhase,
    pub timeout_ms: u64,
}

impl Default for PluginConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            command: String::new(),
            args: Vec::new(),
            hosts: Vec::new(),
            path_pattern: None,
            phase: PluginPhase::Both,
            timeout_ms: 10_000,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PluginPhase {
    Pre,
    Post,
    #[default]
    Both,
}

impl PluginPhase {
    pub fn matches_pre(self) -> bool {
        matches!(self, Self::Pre | Self::Both)
    }

    pub fn matches_post(self) -> bool {
        matches!(self, Self::Post | Self::Both)
    }
}

impl Config {
    pub fn load(path: Option<&Path>) -> anyhow::Result<Self> {
        let explicit_path = path.map(Path::to_path_buf);
        let env_path = std::env::var("SUMMALY_CONFIG").ok().map(PathBuf::from);
        let config_path = explicit_path.or(env_path);
        let mut config = if let Some(path) = &config_path {
            let text = fs::read_to_string(path)?;
            let mut config: Self = serde_yaml::from_str(&text)?;
            if let Some(parent) = path.parent() {
                for plugin in &mut config.plugins {
                    let command_path = Path::new(&plugin.command);
                    if command_path.is_relative()
                        && (plugin.command.contains('/') || plugin.command.contains('\\'))
                    {
                        plugin.command = parent.join(command_path).to_string_lossy().into_owned();
                    }
                }
            }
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

        Ok(config)
    }
}

fn parse_bool(value: &str) -> anyhow::Result<bool> {
    match value {
        "true" | "1" => Ok(true),
        "false" | "0" => Ok(false),
        _ => Err(anyhow::anyhow!("invalid boolean value: {value}")),
    }
}
