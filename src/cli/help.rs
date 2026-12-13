//! Custom help text for `primatha --help` (plain text, not TUI).

pub const BANNER: &str = "◆ primatha — agentic coding in your terminal";

pub const AFTER_HELP: &str = "\
Run `primatha` with no arguments to open the interactive TUI.
Use `--help` (long form) for details on each flag and key bindings.";

pub const AFTER_LONG_HELP: &str = "\
INSIDE THE TUI
  /settings       Open Settings & full usage Guide (Panduan)
  /copy [all]     Copy latest AI response or entire chat (sidebar excluded)
  /sidebar        Show / hide left session sidebar
  /update         Check & install latest prmth update from GitHub
  @name           Invoke an installed skill (core UI/UX & engineering craft is built-in)
  Ctrl-P          Open Command Palette

FILES
  ~/.primatha/config.toml     providers, API keys, defaults, per-model settings
  ~/.primatha/skills/         installed skills (<name>/SKILL.md or <name>.md)
  ~/.primatha/memory.json     builtin memory (supermemory)
  ~/.primatha/sessions/       session snapshots (<uuid>.json)
  ~/.primatha/primatha.db     SQLite: sessions, messages, token usage, skill registry
  Set PRIMATHA_HOME to use a different directory.

ENVIRONMENT
  ANTHROPIC_API_KEY, OPENAI_API_KEY, GEMINI_API_KEY (or GOOGLE_API_KEY), MISTRAL_API_KEY

EXAMPLES
  prmth
  prmth --provider openai --model gpt-5 --thinking high
  prmth --update
  prmth -p \"explain src/main.rs\"";

pub const MODEL_HELP: &str = "\
Model to use for this run. Accepts a bare model id (resolved against --provider or the
configured default provider) or `provider/model`, e.g. `openai/gpt-5`.
Defaults to `defaults.model` in ~/.primatha/config.toml.";

pub const PROVIDER_HELP: &str = "\
Provider to use: openai, anthropic, google, mistral, ollama, custom — or any provider
name you defined under [providers.<name>] in config.toml (kind = \"openai-compatible\").";

pub const THINKING_HELP: &str = "\
Thinking level, controlling output token allocation and extended reasoning:
  low     max_tokens = 8192,  no extended reasoning
  medium  max_tokens = 32768, reasoning budget 8k (default)
  high    max_tokens = 65536, extended reasoning budget 24k when supported";

pub const SESSION_HELP: &str = "\
Resume a saved session by id (a unique prefix is enough) or by exact title.
Use `new` to start a fresh session. By default the most recent session is resumed.";

pub const PROMPT_HELP: &str = "\
Run one prompt without the TUI. Output streams to stdout; reasoning is printed dimmed to
stderr unless --hide-thinking is set. Shell commands are denied unless --yes is given.";
