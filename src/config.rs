use crate::fsutil::{atomic_write, write_private};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

pub const APP_NAME: &str = "studybug";

#[derive(Clone, Debug)]
pub struct Paths {
    pub config_dir: PathBuf,
    pub config_file: PathBuf,
    pub secrets_file: PathBuf,
}

pub fn paths() -> Result<Paths> {
    let config_dir = if let Ok(dir) = env::var("STUDYBUG_CONFIG_DIR") {
        PathBuf::from(dir)
    } else if let Ok(dir) = env::var("XDG_CONFIG_HOME") {
        PathBuf::from(dir).join(APP_NAME)
    } else {
        dirs::home_dir()
            .context("cannot find a home directory")?
            .join(".config")
            .join(APP_NAME)
    };
    Ok(Paths {
        config_file: config_dir.join("config.toml"),
        secrets_file: config_dir.join("secrets.toml"),
        config_dir,
    })
}

fn default_workspace() -> PathBuf {
    dirs::document_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("StudyBug")
}

fn default_provider_name() -> String {
    "default".to_owned()
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ApiKind {
    #[default]
    Openai,
    Anthropic,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct ProviderConfig {
    pub kind: ApiKind,
    pub base_url: String,
    pub model: String,
    pub api_key_env: String,
    pub api_key_file: String,
    pub thinking: bool,
    pub effort: String,
    pub headers: BTreeMap<String, String>,
}

pub(crate) const PRESETS: &[(&str, &str, &str, &str)] = &[
    (
        "openai",
        "https://api.openai.com/v1",
        "gpt-4.1",
        "OPENAI_API_KEY",
    ),
    (
        "anthropic",
        "https://api.anthropic.com/v1",
        "claude-sonnet-5-5",
        "ANTHROPIC_API_KEY",
    ),
    (
        "opencode",
        "https://opencode.ai/inference/go/anthropic",
        "deepseek-v4.1-flash",
        "OPENCODE_API_KEY",
    ),
    (
        "deepseek",
        "https://api.deepseek.com/v1",
        "deepseek-chat",
        "DEEPSEEK_API_KEY",
    ),
    (
        "gemini",
        "https://generativelanguage.googleapis.com/v1beta/openai",
        "gemini-2.5-flash",
        "GEMINI_API_KEY",
    ),
    (
        "openrouter",
        "https://openrouter.ai/api/v1",
        "openai/gpt-4.1",
        "OPENROUTER_API_KEY",
    ),
    (
        "groq",
        "https://api.groq.com/openai/v1",
        "llama-3.3-70b-versatile",
        "GROQ_API_KEY",
    ),
    (
        "mistral",
        "https://api.mistral.ai/v1",
        "mistral-large-latest",
        "MISTRAL_API_KEY",
    ),
    ("xai", "https://api.x.ai/v1", "grok-4", "XAI_API_KEY"),
    (
        "together",
        "https://api.together.xyz/v1",
        "",
        "TOGETHER_API_KEY",
    ),
    (
        "fireworks",
        "https://api.fireworks.ai/inference/v1",
        "",
        "FIREWORKS_API_KEY",
    ),
    ("ollama", "http://localhost:11434/v1", "llama3.1", ""),
    ("lmstudio", "http://localhost:1234/v1", "", ""),
    ("custom", "", "", ""),
];

pub(crate) fn preset(name: &str) -> Option<ProviderConfig> {
    let &(_, url, model, env) = PRESETS.iter().find(|entry| entry.0 == name)?;
    Some(ProviderConfig {
        kind: if matches!(name, "opencode" | "anthropic") {
            ApiKind::Anthropic
        } else {
            ApiKind::Openai
        },
        base_url: url.to_owned(),
        model: model.to_owned(),
        api_key_env: env.to_owned(),
        ..ProviderConfig::default()
    })
}

impl ProviderConfig {
    pub fn is_configured(&self) -> bool {
        !self.base_url.trim().is_empty() && !self.model.trim().is_empty()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct McpServerConfig {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub enabled: bool,
}

impl Default for McpServerConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            enabled: true,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct DictationConfig {
    pub enabled: bool,
    pub command: String,
    pub serve_command: String,
    pub stream_url: String,
    pub model: String,
}

impl Default for DictationConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            command: "fermion transcribe {model} {audio}".to_owned(),
            serve_command: "fermion serve {model} --port 8010".to_owned(),
            stream_url: "ws://127.0.0.1:8010/v1/audio/stream".to_owned(),
            model: "phonon-2".to_owned(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Config {
    pub workspace: PathBuf,
    pub provider: String,
    pub providers: BTreeMap<String, ProviderConfig>,
    pub mcp: Vec<McpServerConfig>,
    pub dictation: DictationConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            workspace: default_workspace(),
            provider: default_provider_name(),
            providers: BTreeMap::new(),
            mcp: Vec::new(),
            dictation: DictationConfig::default(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Secrets {
    pub api_keys: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
pub struct ResolvedProvider {
    pub name: String,
    pub kind: ApiKind,
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
    pub thinking: bool,
    pub effort: String,
    pub headers: BTreeMap<String, String>,
}

impl Config {
    pub fn load(paths: &Paths) -> Result<Self> {
        if !paths.config_file.exists() {
            return Ok(Self::default());
        }
        let text = fs::read_to_string(&paths.config_file)
            .with_context(|| format!("reading {}", paths.config_file.display()))?;
        let config: Self = toml::from_str(&text)
            .with_context(|| format!("parsing {}", paths.config_file.display()))?;
        config.validate()?;
        Ok(config)
    }

    pub fn save(&self, paths: &Paths) -> Result<()> {
        self.validate()?;
        let text = toml::to_string_pretty(self).context("serializing configuration")?;
        atomic_write(&paths.config_file, text.as_bytes())
            .with_context(|| format!("saving {}", paths.config_file.display()))
    }

    pub fn validate(&self) -> Result<()> {
        if self.provider.trim().is_empty() {
            bail!("the active provider name cannot be empty");
        }
        for (name, provider) in &self.providers {
            if name.trim().is_empty() {
                bail!("provider names cannot be empty");
            }
            if !provider.base_url.trim().is_empty() && !provider.base_url.starts_with("http") {
                bail!("provider {name} base_url must start with http");
            }
            if !provider.effort.trim().is_empty()
                && !matches!(
                    provider.effort.trim(),
                    "auto" | "low" | "medium" | "high" | "xhigh" | "max"
                )
            {
                bail!("provider {name} effort must be auto, low, medium, high, xhigh, or max");
            }
        }
        if self.dictation.enabled && self.dictation.command.trim().is_empty() {
            bail!("dictation is enabled but its command is empty");
        }
        let mut seen = std::collections::BTreeSet::new();
        for server in &self.mcp {
            if server.enabled && server.command.trim().is_empty() {
                bail!("MCP server {} has no command", server.name);
            }
            if server.name.trim().is_empty() {
                bail!("every MCP server needs a name");
            }
            if !seen.insert(server.name.to_lowercase()) {
                bail!("MCP server names must be unique");
            }
        }
        Ok(())
    }

    pub fn active_mut(&mut self) -> &mut ProviderConfig {
        let name = self.provider.clone();
        self.providers.entry(name).or_default()
    }

    pub fn active(&self) -> Option<&ProviderConfig> {
        self.providers.get(&self.provider)
    }

    pub fn resolve_provider(&self, secrets: &Secrets) -> Result<ResolvedProvider> {
        self.resolve_provider_with(secrets, |name| env::var(name).ok())
    }

    fn resolve_provider_with<F>(&self, secrets: &Secrets, env_lookup: F) -> Result<ResolvedProvider>
    where
        F: Fn(&str) -> Option<String>,
    {
        let provider = self
            .providers
            .get(&self.provider)
            .with_context(|| format!("provider {} is not configured", self.provider))?;
        if !provider.is_configured() {
            bail!("set a base URL and model in Settings before starting a lesson");
        }
        let env_value = |name: &str| {
            env_lookup(name)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let base_url = env_value("STUDYBUG_BASE_URL").unwrap_or_else(|| provider.base_url.clone());
        let model = env_value("STUDYBUG_MODEL").unwrap_or_else(|| provider.model.clone());
        let mut api_key = env_value("STUDYBUG_API_KEY");
        if api_key.is_none() && !provider.api_key_env.trim().is_empty() {
            api_key = env_value(provider.api_key_env.trim());
        }
        if api_key.is_none() && !provider.api_key_file.trim().is_empty() {
            api_key = Some(read_api_key_file(provider.api_key_file.trim())?);
        }
        if api_key.is_none() {
            api_key = secrets.api_keys.get(&self.provider).cloned();
        }
        Ok(ResolvedProvider {
            name: self.provider.clone(),
            kind: provider.kind,
            base_url,
            model,
            api_key,
            thinking: provider.thinking,
            effort: provider.effort.clone(),
            headers: provider
                .headers
                .iter()
                .map(|(name, value)| (name.clone(), expand_env(value)))
                .collect(),
        })
    }

    pub fn mcp_json(&self) -> Result<String> {
        serde_json::to_string_pretty(&self.mcp).context("serializing MCP configuration")
    }

    pub fn set_mcp_json(&mut self, text: &str) -> Result<()> {
        let servers: Vec<McpServerConfig> =
            serde_json::from_str(text).context("MCP servers must be a JSON array")?;
        self.mcp = servers;
        self.validate()
    }

    pub fn enabled_mcp(&self) -> Vec<McpServerConfig> {
        self.mcp
            .iter()
            .filter(|server| server.enabled && !server.command.trim().is_empty())
            .cloned()
            .collect()
    }
}

impl Secrets {
    pub fn load(paths: &Paths) -> Result<Self> {
        if !paths.secrets_file.exists() {
            return Ok(Self::default());
        }
        let text = fs::read_to_string(&paths.secrets_file)
            .with_context(|| format!("reading {}", paths.secrets_file.display()))?;
        toml::from_str(&text).with_context(|| format!("parsing {}", paths.secrets_file.display()))
    }

    pub fn save(&self, paths: &Paths) -> Result<()> {
        let text = toml::to_string_pretty(self).context("serializing secrets")?;
        write_private(&paths.secrets_file, text.as_bytes())
            .with_context(|| format!("saving {}", paths.secrets_file.display()))
    }

    pub fn set_key(&mut self, provider: &str, key: Option<&str>) {
        match key.map(str::trim).filter(|value| !value.is_empty()) {
            Some(value) => {
                self.api_keys.insert(provider.to_owned(), value.to_owned());
            }
            None => {
                self.api_keys.remove(provider);
            }
        }
    }

    pub fn has_key(&self, provider: &str) -> bool {
        self.api_keys.contains_key(provider)
    }
}

pub fn load_all(paths: &Paths) -> Result<(Config, Secrets)> {
    Ok((Config::load(paths)?, Secrets::load(paths)?))
}

fn read_api_key_file(value: &str) -> Result<String> {
    let path = if let Some(rest) = value.strip_prefix("~/") {
        dirs::home_dir()
            .context("cannot find a home directory")?
            .join(rest)
    } else {
        PathBuf::from(value)
    };
    let text = fs::read_to_string(&path)
        .with_context(|| format!("reading API key file {}", path.display()))?;
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
        .with_context(|| format!("API key file {} is empty", path.display()))
}

pub fn expand_env(value: &str) -> String {
    if let Some(name) = value
        .strip_prefix("${")
        .and_then(|rest| rest.strip_suffix('}'))
    {
        return env::var(name).unwrap_or_default();
    }
    value.to_owned()
}

pub fn is_inside_workspace(path: &Path, workspace: &Path) -> bool {
    path.canonicalize()
        .is_ok_and(|resolved| resolved.starts_with(workspace))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trips_and_keeps_provider_tables() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            config_dir: dir.path().to_owned(),
            config_file: dir.path().join("config.toml"),
            secrets_file: dir.path().join("secrets.toml"),
        };
        let mut config = Config {
            workspace: dir.path().join("data"),
            ..Config::default()
        };
        config.providers.insert(
            "default".to_owned(),
            ProviderConfig {
                base_url: "https://api.example.com/v1".to_owned(),
                model: "example-model".to_owned(),
                api_key_env: "EXAMPLE_KEY".to_owned(),
                effort: "high".to_owned(),
                headers: BTreeMap::new(),
                ..ProviderConfig::default()
            },
        );
        config.mcp.push(McpServerConfig {
            name: "web".to_owned(),
            command: "npx".to_owned(),
            args: vec!["-y".to_owned(), "server".to_owned()],
            env: BTreeMap::from([("TOKEN".to_owned(), "${TOKEN}".to_owned())]),
            enabled: true,
        });
        config.save(&paths).unwrap();
        let loaded = Config::load(&paths).unwrap();
        assert_eq!(loaded, config);
    }

    #[test]
    fn secrets_are_written_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            config_dir: dir.path().to_owned(),
            config_file: dir.path().join("config.toml"),
            secrets_file: dir.path().join("secrets.toml"),
        };
        let mut secrets = Secrets::default();
        secrets.set_key("default", Some("secret"));
        secrets.save(&paths).unwrap();
        assert_eq!(Secrets::load(&paths).unwrap(), secrets);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&paths.secrets_file)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn resolving_prefers_environment_key() {
        let mut config = Config::default();
        config.providers.insert(
            "default".to_owned(),
            ProviderConfig {
                base_url: "https://api.example.com/v1".to_owned(),
                model: "model".to_owned(),
                api_key_env: "STUDYBUG_TEST_KEY_NEVER_SET".to_owned(),
                effort: "medium".to_owned(),
                headers: BTreeMap::new(),
                ..ProviderConfig::default()
            },
        );
        let mut secrets = Secrets::default();
        secrets.set_key("default", Some("stored"));
        let resolved = config
            .resolve_provider_with(&secrets, |name| {
                (name == "STUDYBUG_API_KEY").then(|| "from-env".to_owned())
            })
            .unwrap();
        assert_eq!(resolved.api_key.as_deref(), Some("from-env"));
        assert_eq!(resolved.effort, "medium");
        let stored = config.resolve_provider_with(&secrets, |_| None).unwrap();
        assert_eq!(stored.api_key.as_deref(), Some("stored"));
    }

    #[test]
    fn key_file_uses_the_first_non_empty_line() {
        let dir = tempfile::tempdir().unwrap();
        let key_file = dir.path().join("keys");
        fs::write(&key_file, "\nfirst-key\nsecond-key\n").unwrap();
        let mut config = Config::default();
        config.providers.insert(
            "default".to_owned(),
            ProviderConfig {
                base_url: "https://api.example.com/v1".to_owned(),
                model: "model".to_owned(),
                api_key_file: key_file.display().to_string(),
                ..ProviderConfig::default()
            },
        );
        let resolved = config
            .resolve_provider_with(&Secrets::default(), |_| None)
            .unwrap();
        assert_eq!(resolved.api_key.as_deref(), Some("first-key"));
    }

    #[test]
    fn mcp_json_round_trip_rejects_bad_shapes() {
        let mut config = Config::default();
        let json = r#"[{"name":"web","command":"server","args":[],"env":{},"enabled":true}]"#;
        config.set_mcp_json(json).unwrap();
        assert_eq!(config.mcp.len(), 1);
        assert!(config.set_mcp_json("{}").is_err());
    }
}
