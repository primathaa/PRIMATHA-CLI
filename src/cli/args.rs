use clap::Parser;

use super::help;
use crate::config::ThinkingLevel;

/// Command-line flags. `primatha` with no flags opens the TUI.
#[derive(Debug, Parser, Clone)]
#[command(
    name = "primatha",
    version,
    about = "Agentic coding CLI — a minimalist terminal UI for AI pair-programming",
    long_about = None,
    before_help = help::BANNER,
    after_help = help::AFTER_HELP,
    after_long_help = help::AFTER_LONG_HELP,
)]
pub struct Args {
    /// Model to use (e.g. claude-sonnet-4-5, gpt-5, gemini-2.5-pro). Accepts `provider/model`.
    #[arg(short, long, value_name = "MODEL", long_help = help::MODEL_HELP)]
    pub model: Option<String>,

    /// Provider: openai | anthropic | google | mistral | ollama | custom (or any name from config.toml).
    #[arg(short = 'P', long, value_name = "PROVIDER", long_help = help::PROVIDER_HELP)]
    pub provider: Option<String>,

    /// Thinking level: low | medium | high.
    #[arg(short, long, value_name = "LEVEL", value_parser = parse_thinking, long_help = help::THINKING_HELP)]
    pub thinking: Option<ThinkingLevel>,

    /// Resume a session by id (prefix ok) or title; `new` starts a fresh one.
    #[arg(short, long, value_name = "ID|TITLE|new", long_help = help::SESSION_HELP)]
    pub session: Option<String>,

    /// Color theme: dark | light.
    #[arg(long, value_name = "THEME", value_parser = ["dark", "light"])]
    pub theme: Option<String>,

    /// Run a single prompt headlessly (no TUI), print the answer, then exit.
    #[arg(short = 'p', long = "prompt", value_name = "TEXT", long_help = help::PROMPT_HELP)]
    pub prompt: Option<String>,

    /// With --prompt: auto-approve shell commands and file writes.
    #[arg(short = 'y', long = "yes", requires = "prompt")]
    pub yes: bool,

    /// Hide AI reasoning ("thinking") output.
    #[arg(long)]
    pub hide_thinking: bool,

    /// List saved sessions and exit.
    #[arg(long)]
    pub list_sessions: bool,

    /// Check GitHub for a newer version of prmth and install it.
    #[arg(long)]
    pub update: bool,
}

fn parse_thinking(s: &str) -> Result<ThinkingLevel, String> {
    s.parse()
}

impl Args {
    /// Split `provider/model` given via --model when --provider is absent.
    pub fn provider_and_model(&self) -> (Option<String>, Option<String>) {
        match (&self.provider, &self.model) {
            (None, Some(m)) if m.contains('/') && !m.starts_with('/') => {
                let (p, rest) = m.split_once('/').unwrap();
                // Ollama models may contain '/', e.g. "library/qwen3" — only split known-looking providers.
                if p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                    (Some(p.to_string()), Some(rest.to_string()))
                } else {
                    (None, Some(m.clone()))
                }
            }
            (p, m) => (p.clone(), m.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_is_valid() {
        Args::command().debug_assert();
    }

    #[test]
    fn provider_model_split() {
        let a = Args::parse_from(["primatha", "--model", "openai/gpt-5"]);
        assert_eq!(a.provider_and_model(), (Some("openai".into()), Some("gpt-5".into())));
        let a = Args::parse_from(["primatha", "-P", "ollama", "-m", "qwen3", "-t", "high"]);
        assert_eq!(a.thinking, Some(ThinkingLevel::High));
        assert_eq!(a.provider_and_model(), (Some("ollama".into()), Some("qwen3".into())));
    }
}
