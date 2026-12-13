mod agent;
mod cli;
mod clipboard;
mod config;
mod git;
mod integrations;
mod session;
mod tui;
mod updater;
mod util;

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use clap::Parser;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::agent::r#loop::{AgentEvent, TurnContext, run_agent_turn};
use crate::agent::memory::MemoryStore;
use crate::agent::provider::{Message, ModelChoice, build_provider};
use crate::agent::skills::SkillManager;
use crate::cli::args::Args;
use crate::config::{Config, Paths};
use crate::session::{SessionManager, Store};

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let paths = Paths::discover()?;
    paths.ensure()?;

    if args.update {
        println!("◆ Memeriksa pembaruan prmth di GitHub…");
        let msg = updater::perform_update(&paths).await?;
        println!("{msg}");
        return Ok(());
    }

    if args.list_sessions {
        let store = Store::open(&paths.db_file())?;
        let sessions = store.list_sessions()?;
        if sessions.is_empty() {
            println!("No saved sessions yet.");
        } else {
            for s in sessions {
                println!(
                    "{}  {:32}  {:>3} msgs  {:>6} tok  {}",
                    &s.id[..8.min(s.id.len())],
                    util::truncate(&s.title, 32),
                    s.message_count,
                    util::human_tokens(s.input_tokens + s.output_tokens),
                    util::pretty_time(&s.updated_at),
                );
            }
        }
        return Ok(());
    }

    let workdir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));

    if let Some(prompt) = args.prompt.clone() {
        return run_headless(paths, workdir, &args, prompt).await;
    }

    tui::run(paths, workdir, &args).await
}

/// Non-interactive single-prompt runner (`primatha -p "..."`).
async fn run_headless(paths: Paths, workdir: PathBuf, args: &Args, prompt: String) -> Result<()> {
    let (config, warn) = Config::load(&paths)?;
    if let Some(w) = warn {
        eprintln!("[primatha] warning: {w}");
    }
    let store = Arc::new(Store::open(&paths.db_file())?);
    let skills = SkillManager::new(store.clone(), paths.clone());
    let (mut memory, mem_warn) = MemoryStore::load(&paths.memory_file());
    if let Some(w) = mem_warn {
        eprintln!("[primatha] warning: {w}");
    }

    let (arg_p, arg_m) = args.provider_and_model();
    let provider_name = arg_p.unwrap_or_else(|| config.defaults.provider.clone());
    let model_name = arg_m.unwrap_or_else(|| config.defaults.model.clone());
    let level = args.thinking.unwrap_or_else(|| config.thinking_for(&provider_name, &model_name));
    let show_thinking = !args.hide_thinking && config.defaults.show_thinking;

    let provider = build_provider(&config, &provider_name)?;
    let mut session = SessionManager::open(store, paths.clone(), args.session.as_deref(), &provider_name, &model_name)?;
    let (active_skills, _) = skills.resolve_mentions(&prompt);

    session.push_message(Message::user(&prompt))?;

    let (tx, mut rx) = mpsc::unbounded_channel();
    let cancel = CancellationToken::new();
    let ctx = TurnContext {
        provider: provider.clone(),
        choice: ModelChoice { provider: provider_name.clone(), model: model_name.clone(), thinking: level },
        config: config.clone(),
        workdir,
        history: session.messages.clone(),
        memory_prompt: memory.render_for_prompt(&config.memory),
        active_skills,
        previous_session_summary: session.previous_summary.clone(),
        auto_approve: args.yes,
    };

    tokio::spawn(async move {
        run_agent_turn(ctx, tx, cancel).await;
    });

    let mut final_text = String::new();
    let mut stderr = std::io::stderr();
    let mut stdout = std::io::stdout();

    while let Some(ev) = rx.recv().await {
        match ev {
            AgentEvent::ThinkingDelta(t) if show_thinking => {
                let _ = write!(stderr, "\x1b[2m{t}\x1b[0m");
                let _ = stderr.flush();
            }
            AgentEvent::TextDelta(t) => {
                let _ = write!(stdout, "{t}");
                let _ = stdout.flush();
            }
            AgentEvent::ActionBadge { kind, summary, is_error, .. } => {
                let _ = writeln!(stderr, "\n[{}] {summary}{}", kind.label(), if is_error { " (error)" } else { "" });
            }
            AgentEvent::ConfirmRequest { summary, reply, .. } => {
                let _ = writeln!(stderr, "\n[denied] {summary} (pass --yes to auto-approve)");
                let _ = reply.send(false);
            }
            AgentEvent::FileRead(p) => session.note_file_read(&p),
            AgentEvent::Usage(u) => {
                let _ = session.record_usage(&provider_name, &model_name, u.input_tokens, u.output_tokens);
            }
            AgentEvent::MessageCommitted(m) => {
                let _ = session.push_message(m);
            }
            AgentEvent::TurnFinished { final_text: ft, .. } => {
                final_text = ft;
                println!();
                break;
            }
            AgentEvent::Error { message, .. } => {
                anyhow::bail!("{message}");
            }
            _ => {}
        }
    }

    if config.memory.enabled && config.memory.auto_extract && !final_text.is_empty() {
        let src = format!("session:{}", &session.meta.id[..8.min(session.meta.id.len())]);
        let _ = memory.extract_from_turn(provider.as_ref(), &model_name, &prompt, &final_text, &src).await;
        let _ = memory.maybe_summarize(provider.as_ref(), &model_name, config.memory.summarize_threshold_bytes).await;
    }

    Ok(())
}
