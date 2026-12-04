use crate::{
    config::{PluginConfig, PluginPhase},
    summary::Summary,
};
use anyhow::{Context, anyhow};
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::process::Stdio;
use tokio::{io::AsyncWriteExt, process::Command, time::timeout};
use tracing::warn;
use url::Url;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PluginRequest<'a> {
    url: &'a str,
    lang: Option<&'a str>,
    phase: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<&'a Summary>,
}

#[derive(Clone)]
pub struct PluginRunner {
    plugins: Vec<RuntimePlugin>,
}

#[derive(Clone)]
struct RuntimePlugin {
    config: PluginConfig,
    path_pattern: Option<Regex>,
}

impl PluginRunner {
    pub fn new(configs: Vec<PluginConfig>) -> anyhow::Result<Self> {
        let mut plugins = Vec::new();
        for config in configs {
            if config.command.is_empty() || config.name.is_empty() {
                return Err(anyhow!("plugin name and command are required"));
            }
            let path_pattern = config
                .path_pattern
                .as_deref()
                .map(Regex::new)
                .transpose()
                .with_context(|| format!("invalid pathPattern for plugin {}", config.name))?;
            plugins.push(RuntimePlugin {
                config,
                path_pattern,
            });
        }
        Ok(Self { plugins })
    }

    pub async fn run_pre(&self, url: &Url, lang: Option<&str>) -> Option<Summary> {
        let plugin = self.find(url, PluginPhase::Pre)?;
        match execute(plugin, url, lang, "pre", None).await {
            Ok(value) => match serde_json::from_value::<Summary>(value) {
                Ok(mut summary) => {
                    if summary.url.is_empty() {
                        summary.url = url.to_string();
                    }
                    summary.sanitize_urls();
                    Some(summary)
                }
                Err(error) => {
                    warn!(plugin = %plugin.config.name, %error, "pre plugin returned invalid summary");
                    None
                }
            },
            Err(error) => {
                warn!(plugin = %plugin.config.name, %error, "pre plugin failed; falling back to general scraping");
                None
            }
        }
    }

    pub async fn run_post(&self, url: &Url, lang: Option<&str>, summary: Summary) -> Summary {
        let Some(plugin) = self.find(url, PluginPhase::Post) else {
            return summary;
        };
        match execute(plugin, url, lang, "post", Some(&summary)).await {
            Ok(patch) => merge_summary(summary.clone(), patch).map_or_else(
                |error| {
                    warn!(plugin = %plugin.config.name, %error, "post plugin returned invalid summary");
                    summary
                },
                |mut merged| {
                    merged.sanitize_urls();
                    merged
                },
            ),
            Err(error) => {
                warn!(plugin = %plugin.config.name, %error, "post plugin failed; keeping general summary");
                summary
            }
        }
    }

    fn find(&self, url: &Url, phase: PluginPhase) -> Option<&RuntimePlugin> {
        self.plugins.iter().find(|plugin| {
            let enabled_phase = match phase {
                PluginPhase::Pre => plugin.config.phase.matches_pre(),
                PluginPhase::Post => plugin.config.phase.matches_post(),
                PluginPhase::Both => true,
            };
            enabled_phase && plugin.matches(url)
        })
    }
}

impl RuntimePlugin {
    fn matches(&self, url: &Url) -> bool {
        let host = url
            .host_str()
            .unwrap_or_default()
            .trim_start_matches("www.");
        let host_matches = self.config.hosts.iter().any(|candidate| {
            let candidate = candidate.trim_start_matches("www.");
            host == candidate || host.ends_with(&format!(".{candidate}"))
        });
        if !host_matches {
            return false;
        }
        self.path_pattern
            .as_ref()
            .map(|pattern| pattern.is_match(url.path()))
            .unwrap_or(true)
    }
}

async fn execute(
    plugin: &RuntimePlugin,
    url: &Url,
    lang: Option<&str>,
    phase: &'static str,
    summary: Option<&Summary>,
) -> anyhow::Result<Value> {
    let input = serde_json::to_vec(&PluginRequest {
        url: url.as_str(),
        lang,
        phase,
        summary,
    })?;

    let mut command = Command::new(&plugin.config.command);
    command
        .args(&plugin.config.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = command.spawn().with_context(|| {
        format!(
            "failed to spawn plugin {} ({})",
            plugin.config.name, plugin.config.command
        )
    })?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(&input).await?;
    }

    let wait = child.wait_with_output();
    let output = timeout(
        std::time::Duration::from_millis(plugin.config.timeout_ms),
        wait,
    )
    .await
    .with_context(|| format!("plugin {} timed out", plugin.config.name))??;

    if !output.status.success() {
        return Err(anyhow!(
            "plugin {} exited with {}: {}",
            plugin.config.name,
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }

    serde_json::from_slice(&output.stdout).with_context(|| {
        format!(
            "plugin {} returned invalid JSON: {}",
            plugin.config.name,
            String::from_utf8_lossy(&output.stderr).trim()
        )
    })
}

fn merge_summary(base: Summary, patch: Value) -> anyhow::Result<Summary> {
    let mut base_value = serde_json::to_value(base)?;
    merge_objects(&mut base_value, patch);
    let mut merged: Summary = serde_json::from_value(base_value)?;
    merged.sanitize_urls();
    Ok(merged)
}

fn merge_objects(base: &mut Value, patch: Value) {
    if let (Value::Object(base), Value::Object(patch)) = (&mut *base, patch) {
        for (key, patch_value) in patch {
            match (base.get_mut(&key), patch_value) {
                (Some(base_child), patch_child @ Value::Object(_)) if base_child.is_object() => {
                    merge_objects(base_child, patch_child);
                }
                (_, patch_child) => {
                    base.insert(key, patch_child);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_merge_keeps_unmentioned_general_fields() {
        let base = Summary {
            title: Some("title".into()),
            description: Some("description".into()),
            url: "https://example.com".into(),
            ..Summary::default()
        };
        let patch = serde_json::json!({
            "thumbnail": "https://example.com/image.jpg",
            "extra": {"score": 10}
        });
        let merged = merge_summary(base, patch).unwrap();
        assert_eq!(merged.title.as_deref(), Some("title"));
        assert_eq!(merged.description.as_deref(), Some("description"));
        assert_eq!(
            merged.thumbnail.as_deref(),
            Some("https://example.com/image.jpg")
        );
        assert_eq!(merged.extra["extra"]["score"], serde_json::json!(10));
    }
    #[tokio::test]
    async fn executes_external_post_plugin() {
        let script_path =
            std::env::temp_dir().join(format!("summaly-rs-test-plugin-{}.py", std::process::id()));
        std::fs::write(
            &script_path,
            r#"import json, sys
request = json.load(sys.stdin)
json.dump({
    "thumbnail": "https://example.com/plugin.jpg",
    "extra": {"phase": request["phase"], "hadSummary": "summary" in request},
}, sys.stdout)
"#,
        )
        .unwrap();
        let runner = PluginRunner::new(vec![PluginConfig {
            name: "test".into(),
            command: "python3".into(),
            args: vec![script_path.to_string_lossy().into_owned()],
            hosts: vec!["example.com".into()],
            phase: PluginPhase::Post,
            ..PluginConfig::default()
        }])
        .unwrap();
        let base = Summary {
            title: Some("title".into()),
            description: Some("description".into()),
            url: "https://example.com/".into(),
            ..Summary::default()
        };
        let merged = runner
            .run_post(&Url::parse("https://example.com/").unwrap(), None, base)
            .await;
        let _ = std::fs::remove_file(script_path);
        assert_eq!(merged.title.as_deref(), Some("title"));
        assert_eq!(
            merged.thumbnail.as_deref(),
            Some("https://example.com/plugin.jpg")
        );
        assert_eq!(merged.extra["extra"]["phase"], "post");
        assert_eq!(merged.extra["extra"]["hadSummary"], true);
    }
}
