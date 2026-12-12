//! Custom help text for `primatha --help` (plain text, not TUI).

pub const BANNER: &str = "◆ primatha — agentic coding in your terminal";

pub const AFTER_HELP: &str = "\
Run `primatha` with no arguments to open the interactive TUI.
Use `--help` (long form) for details on each flag and key bindings.";

pub const AFTER_LONG_HELP: &str = "\
INSIDE THE TUI
  Ctrl-P          Command palette (switch model/session, settings, skills, git, …)
  Enter           Send message            Shift+Enter / Alt+Enter / Ctrl-J   New line
  @name           Use a skill for this message   (Tab to autocomplete)
  /command        Slash command (/model, /session, /settings, /skills, /git, /clear, /help, …)
  Esc             Interrupt streaming / close overlay
  Ctrl-O          Expand / collapse thinking blocks in the transcript
  Ctrl-T          Cycle thinking level (low → medium → high)
  Ctrl-B          Focus left sidebar (switch / new / rename / delete sessions)
  Alt+[ / Alt+]   Resize left/right split (default 30% / 70%)
  PgUp/PgDn       Scroll output        Ctrl-C  Interrupt / clear input / quit

FILES
  ~/.primatha/config.toml     providers, API keys, defaults, per-model settings
  ~/.primatha/skills/         installed skills (<name>.md)
  ~/.primatha/memory.json     builtin memory (supermemory)
  ~/.primatha/sessions/       session snapshots (<uuid>.json)
  ~/.primatha/primatha.db     SQLite: sessions, messages, token usage, skill registry
  Set PRIMATHA_HOME to use a different directory.

ENVIRONMENT
  ANTHROPIC_API_KEY, OPENAI_API_KEY, GEMINI_API_KEY (or GOOGLE_API_KEY), MISTRAL_API_KEY

EXAMPLES
  primatha
  primatha --provider openai --model gpt-5 --thinking high
  primatha --model anthropic/claude-sonnet-4-5 --session new
  primatha -p \"explain src/main.rs\"";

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
