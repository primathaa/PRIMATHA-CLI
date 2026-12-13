//! `~/.primatha/config.toml` — providers, keys, defaults, per-model settings.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// Thinking level: affects token budget and extended reasoning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThinkingLevel {
    Low,
    #[default]
    Medium,
    High,
}

impl ThinkingLevel {
    #[allow(dead_code)]
    pub const ALL: [ThinkingLevel; 3] = [ThinkingLevel::Low, ThinkingLevel::Medium, ThinkingLevel::High];

    /// Max output tokens for this level (low 8k, medium 32k, high 64k).
    pub fn max_tokens(self) -> u32 {
        match self {
            ThinkingLevel::Low => 8_192,
            ThinkingLevel::Medium => 32_768,
            ThinkingLevel::High => 65_536,
        }
    }

    /// Reasoning budget (tokens) for providers with explicit thinking budgets.
    /// `None` means extended reasoning stays off.
    pub fn reasoning_budget(self) -> Option<u32> {
        match self {
            ThinkingLevel::Low => None,
            ThinkingLevel::Medium => Some(8_192),
            ThinkingLevel::High => Some(24_576),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ThinkingLevel::Low => "low",
            ThinkingLevel::Medium => "medium",
            ThinkingLevel::High => "high",
        }
    }
}

impl fmt::Display for ThinkingLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ThinkingLevel {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "low" | "l" => Ok(ThinkingLevel::Low),
            "medium" | "med" | "m" => Ok(ThinkingLevel::Medium),
            "high" | "h" => Ok(ThinkingLevel::High),
            other => Err(format!("invalid thinking level '{other}' (expected low|medium|high)")),
        }
    }
}

/// Wire protocol spoken by a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderKind {
    Openai,
    Anthropic,
    Google,
    Mistral,
    Ollama,
    OpenaiCompatible,
}

impl ProviderKind {
    pub fn default_base_url(self) -> &'static str {
        match self {
            ProviderKind::Openai => "https://api.openai.com/v1",
            ProviderKind::Anthropic => "https://api.anthropic.com",
            ProviderKind::Google => "https://generativelanguage.googleapis.com",
            ProviderKind::Mistral => "https://api.mistral.ai/v1",
            ProviderKind::Ollama => "http://localhost:11434",
            ProviderKind::OpenaiCompatible => "http://localhost:8000/v1",
        }
    }

    pub fn key_env_var(self) -> Option<&'static str> {
        match self {
            ProviderKind::Openai => Some("OPENAI_API_KEY"),
            ProviderKind::Anthropic => Some("ANTHROPIC_API_KEY"),
            ProviderKind::Google => Some("GEMINI_API_KEY"),
            ProviderKind::Mistral => Some("MISTRAL_API_KEY"),
            ProviderKind::Ollama | ProviderKind::OpenaiCompatible => None,
        }
    }

    pub fn needs_key(self) -> bool {
        !matches!(self, ProviderKind::Ollama | ProviderKind::OpenaiCompatible)
    }

    pub fn label(self) -> &'static str {
        match self {
            ProviderKind::Openai => "OpenAI",
            ProviderKind::Anthropic => "Anthropic",
            ProviderKind::Google => "Google",
            ProviderKind::Mistral => "Mistral",
            ProviderKind::Ollama => "Ollama (local)",
            ProviderKind::OpenaiCompatible => "OpenAI-compatible",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub kind: ProviderKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    /// Optional env var to read the key from (overrides built-in default env).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_env: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default)]
    pub models: Vec<String>,
}

impl ProviderConfig {
    pub fn new(kind: ProviderKind, models: &[&str]) -> Self {
        Self {
            kind,
            api_key: None,
            api_key_env: None,
            base_url: None,
            models: models.iter().map(|s| s.to_string()).collect(),
        }
    }

    pub fn base_url(&self) -> String {
        self.base_url
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| self.kind.default_base_url().to_string())
            .trim_end_matches('/')
            .to_string()
    }

    /// Key from config, falling back to the environment.
    pub fn resolved_key(&self) -> Option<String> {
        if let Some(k) = self.api_key.as_ref().filter(|k| !k.trim().is_empty()) {
            return Some(k.trim().to_string());
        }
        let env = self.api_key_env.as_deref().or(self.kind.key_env_var())?;
        let v = std::env::var(env).ok().filter(|v| !v.trim().is_empty());
        if v.is_none() && self.kind == ProviderKind::Google {
            return std::env::var("GOOGLE_API_KEY").ok().filter(|v| !v.trim().is_empty());
        }
        v
    }

    pub fn key_source(&self) -> &'static str {
        if self.api_key.as_ref().is_some_and(|k| !k.trim().is_empty()) {
            "config"
        } else if self.resolved_key().is_some() {
            "env"
        } else {
            "none"
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ModelSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<ThinkingLevel>,
    /// Override max output tokens (otherwise derived from thinking level).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    /// Force extended reasoning on/off (otherwise auto-detected from the model name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extended_thinking: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Defaults {
    pub provider: String,
    pub model: String,
    pub thinking: ThinkingLevel,
    pub show_thinking: bool,
    pub theme: String,
}

impl Default for Defaults {
    fn default() -> Self {
        Self {
            provider: "anthropic".into(),
            model: "claude-sonnet-4-5".into(),
            thinking: ThinkingLevel::Medium,
            show_thinking: true,
            theme: "dark".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentConfig {
    /// Ask before running shell commands (Y/N).
    pub confirm_shell: bool,
    /// Ask before writing/patching files.
    pub confirm_writes: bool,
    /// Max tool-call iterations per turn.
    pub max_steps: u32,
    pub shell_timeout_secs: u64,
    /// Context size (tokens) after which the session is auto-summarized.
    pub context_limit: u64,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            confirm_shell: true,
            confirm_writes: false,
            max_steps: 40,
            shell_timeout_secs: 120,
            context_limit: 200_000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryConfig {
    pub enabled: bool,
    /// Extract key points after every AI response.
    pub auto_extract: bool,
    /// Max characters of memory injected into the system prompt.
    pub max_inject_chars: usize,
    /// When memory.json exceeds this many bytes it is summarized by the LLM.
    pub summarize_threshold_bytes: u64,
}

impl Default for MemoryConfig {
    fn default() -> Self {
        Self { enabled: true, auto_extract: true, max_inject_chars: 6000, summarize_threshold_bytes: 50 * 1024 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    /// Capture the mouse (wheel scrolling, in-pane chat drag-copy & divider drag).
    pub mouse: bool,
    /// Left sidebar width percentage (default 30%, chat gets the remaining 70%).
    pub sidebar_percent: u16,
    /// Show the left session/info sidebar (toggleable via `/sidebar` or Settings).
    pub sidebar_visible: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self { mouse: true, sidebar_percent: 30, sidebar_visible: true }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct IntegrationConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// OAuth app credentials (optional). When set, "Connect" uses the browser OAuth flow.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connected_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GitConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author_email: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub defaults: Defaults,
    pub agent: AgentConfig,
    pub memory: MemoryConfig,
    pub ui: UiConfig,
    pub git: GitConfig,
    pub providers: BTreeMap<String, ProviderConfig>,
    /// Per-model settings keyed by `provider/model`.
    pub models: BTreeMap<String, ModelSettings>,
    pub integrations: BTreeMap<String, IntegrationConfig>,
}

impl Default for Config {
    fn default() -> Self {
        let mut providers = BTreeMap::new();
        providers.insert(
            "anthropic".into(),
            ProviderConfig::new(ProviderKind::Anthropic, &["claude-sonnet-4-5", "claude-opus-4-5", "claude-haiku-4-5"]),
        );
        providers.insert(
            "openai".into(),
            ProviderConfig::new(ProviderKind::Openai, &["gpt-5", "gpt-5-mini", "gpt-4.1", "o4-mini"]),
        );
        providers.insert(
            "google".into(),
            ProviderConfig::new(ProviderKind::Google, &["gemini-2.5-pro", "gemini-2.5-flash", "gemini-3-pro-preview"]),
        );
        providers.insert(
            "mistral".into(),
            ProviderConfig::new(ProviderKind::Mistral, &["mistral-large-latest", "codestral-latest", "mistral-small-latest"]),
        );
        providers.insert("ollama".into(), ProviderConfig::new(ProviderKind::Ollama, &["qwen3", "llama3.1", "gpt-oss:20b"]));
        providers.insert("custom".into(), ProviderConfig::new(ProviderKind::OpenaiCompatible, &[]));

        let mut integrations = BTreeMap::new();
        for name in ["github", "linear", "notion"] {
            integrations.insert(name.to_string(), IntegrationConfig::default());
        }

        Self {
            defaults: Defaults::default(),
            agent: AgentConfig::default(),
            memory: MemoryConfig::default(),
            ui: UiConfig::default(),
            git: GitConfig::default(),
            providers,
            models: BTreeMap::new(),
            integrations,
        }
    }
}

impl Config {
    pub fn load(paths: &Paths) -> Result<(Config, Option<String>)> {
        let file = paths.config_file();
        if !file.exists() {
            return Ok((Config::default(), None));
        }
        let raw = std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
        match toml::from_str::<Config>(&raw) {
            Ok(mut cfg) => {
                // Make sure the built-in providers always exist.
                for (name, p) in Config::default().providers {
                    cfg.providers.entry(name).or_insert(p);
                }
                for name in ["github", "linear", "notion"] {
                    cfg.integrations.entry(name.to_string()).or_default();
                }
                Ok((cfg, None))
            }
            Err(e) => Ok((
                Config::default(),
                Some(format!("config.toml is invalid ({}); using defaults", e.message())),
            )),
        }
    }

    pub fn save(&self, paths: &Paths) -> Result<()> {
        let body = toml::to_string_pretty(self)?;
        let header = "# Primatha configuration — edited by `primatha` (Ctrl-P → Open Settings).\n\
                      # API keys may also come from env vars: ANTHROPIC_API_KEY, OPENAI_API_KEY, GEMINI_API_KEY, MISTRAL_API_KEY.\n\n";
        write_private(&paths.config_file(), &format!("{header}{body}"))
    }

    pub fn model_key(provider: &str, model: &str) -> String {
        format!("{provider}/{model}")
    }

    pub fn model_settings(&self, provider: &str, model: &str) -> ModelSettings {
        self.models.get(&Self::model_key(provider, model)).cloned().unwrap_or_default()
    }

    /// Thinking level for a model: per-model setting, else global default.
    pub fn thinking_for(&self, provider: &str, model: &str) -> ThinkingLevel {
        self.model_settings(provider, model).thinking.unwrap_or(self.defaults.thinking)
    }

    pub fn set_thinking_for(&mut self, provider: &str, model: &str, level: ThinkingLevel) {
        self.models.entry(Self::model_key(provider, model)).or_default().thinking = Some(level);
    }

    pub fn integration_token(&self, name: &str) -> Option<String> {
        self.integrations.get(name).and_then(|i| i.token.clone()).filter(|t| !t.is_empty())
    }
}

/// All on-disk locations used by Primatha.
#[derive(Debug, Clone)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    /// `$PRIMATHA_HOME` or `~/.primatha`.
    pub fn discover() -> Result<Paths> {
        if let Ok(p) = std::env::var("PRIMATHA_HOME")
            && !p.trim().is_empty()
        {
            return Ok(Paths { root: PathBuf::from(p) });
        }
        let home = dirs::home_dir().context("cannot determine home directory")?;
        Ok(Paths { root: home.join(".primatha") })
    }

    pub fn config_file(&self) -> PathBuf {
        self.root.join("config.toml")
    }
    pub fn skills_dir(&self) -> PathBuf {
        self.root.join("skills")
    }
    pub fn memory_file(&self) -> PathBuf {
        self.root.join("memory.json")
    }
    pub fn sessions_dir(&self) -> PathBuf {
        self.root.join("sessions")
    }
    pub fn db_file(&self) -> PathBuf {
        self.root.join("primatha.db")
    }

    /// Create the directory structure and templates on first run.
    /// Returns true when this was the first run.
    pub fn ensure(&self) -> Result<bool> {
        let first = !self.config_file().exists();
        std::fs::create_dir_all(&self.root).with_context(|| format!("creating {}", self.root.display()))?;
        std::fs::create_dir_all(self.skills_dir())?;
        std::fs::create_dir_all(self.sessions_dir())?;
        if first {
            write_private(&self.config_file(), CONFIG_TEMPLATE)?;
        }
        if !self.memory_file().exists() {
            std::fs::write(self.memory_file(), "{\n  \"version\": 1,\n  \"entries\": []\n}\n")?;
        }
        Ok(first)
    }
}

/// Write a file readable only by the current user (it may contain API keys).
pub fn write_private(path: &Path, contents: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, contents)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

pub const CONFIG_TEMPLATE: &str = r#"# Primatha configuration
# Edit here or inside the TUI: Ctrl-P → Open Settings.
# API keys may also come from env vars: ANTHROPIC_API_KEY, OPENAI_API_KEY, GEMINI_API_KEY, MISTRAL_API_KEY.

[defaults]
provider = "anthropic"
model = "claude-sonnet-4-5"
thinking = "medium"        # low | medium | high
show_thinking = true
theme = "dark"             # dark | light

[agent]
confirm_shell = true       # ask Y/N before running shell commands
confirm_writes = false     # ask before writing / patching files
max_steps = 40
shell_timeout_secs = 120
context_limit = 200000     # auto-summarize the session above this many tokens

[memory]
enabled = true
auto_extract = true
max_inject_chars = 6000
summarize_threshold_bytes = 51200

[ui]
mouse = true               # mouse-wheel scrolling, chat drag-copy & divider drag
sidebar_percent = 30       # left info/session pane width % (right chat = 70%)
sidebar_visible = true     # show/hide left sidebar (/sidebar)

[providers.anthropic]
kind = "anthropic"
# api_key = "sk-ant-..."
models = ["claude-sonnet-4-5", "claude-opus-4-5", "claude-haiku-4-5"]

[providers.openai]
kind = "openai"
# api_key = "sk-..."
models = ["gpt-5", "gpt-5-mini", "gpt-4.1", "o4-mini"]

[providers.google]
kind = "google"
# api_key = "..."
models = ["gemini-2.5-pro", "gemini-2.5-flash", "gemini-3-pro-preview"]

[providers.mistral]
kind = "mistral"
# api_key = "..."
models = ["mistral-large-latest", "codestral-latest", "mistral-small-latest"]

[providers.ollama]
kind = "ollama"
base_url = "http://localhost:11434"
models = ["qwen3", "llama3.1", "gpt-oss:20b"]

[providers.custom]
kind = "openai-compatible"
base_url = "http://localhost:8000/v1"
# api_key = "..."
models = []

# Per-model overrides, keyed by "provider/model":
# [models."anthropic/claude-sonnet-4-5"]
# thinking = "high"
# max_tokens = 16384
# extended_thinking = true
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_parses() {
        let cfg: Config = toml::from_str(CONFIG_TEMPLATE).expect("template must parse");
        assert_eq!(cfg.defaults.thinking, ThinkingLevel::Medium);
        assert_eq!(cfg.providers["custom"].kind, ProviderKind::OpenaiCompatible);
    }

    #[test]
    fn roundtrip() {
        let mut cfg = Config::default();
        cfg.set_thinking_for("openai", "gpt-5", ThinkingLevel::High);
        let s = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&s).unwrap();
        assert_eq!(back.thinking_for("openai", "gpt-5"), ThinkingLevel::High);
        assert_eq!(back.thinking_for("openai", "gpt-4.1"), ThinkingLevel::Medium);
    }

    #[test]
    fn thinking_budgets() {
        assert_eq!(ThinkingLevel::Low.max_tokens(), 8_192);
        assert_eq!(ThinkingLevel::Medium.max_tokens(), 32_768);
        assert_eq!(ThinkingLevel::High.max_tokens(), 65_536);
        assert!(ThinkingLevel::Low.reasoning_budget().is_none());
        assert_eq!("HIGH".parse::<ThinkingLevel>().unwrap(), ThinkingLevel::High);
    }
}
