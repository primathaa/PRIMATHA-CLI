//! Agentic loop: think → stream → tool call (with Y/N confirmation) → observe → repeat.
//! Supports `Esc` interruption while preserving partial output.

use std::path::PathBuf;
use std::sync::Arc;

use futures::StreamExt;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::agent::provider::{LlmProvider, Message, ModelChoice, StreamEvent, Usage};
use crate::agent::skills::{LoadedSkill, SkillManager};
use crate::agent::tools::{self, ActionBadgeKind};
use crate::config::Config;
use crate::git::ops as git_ops;
use crate::integrations::connectors;

/// Events streamed from the running agent task back to the TUI (or headless runner).
#[derive(Debug)]
pub enum AgentEvent {
    ThinkingDelta(String),
    TextDelta(String),
    ActionBadge {
        kind: ActionBadgeKind,
        summary: String,
        output_preview: Option<String>,
        is_error: bool,
    },
    ConfirmRequest {
        badge_kind: ActionBadgeKind,
        summary: String,
        detail: String,
        reply: oneshot::Sender<bool>,
    },
    FileRead(String),
    Usage(Usage),
    MessageCommitted(Message),
    TurnFinished {
        final_text: String,
        interrupted: bool,
    },
    Error {
        message: String,
        is_auth: bool,
    },
}

pub struct TurnContext {
    pub provider: Arc<dyn LlmProvider>,
    pub choice: ModelChoice,
    pub config: Config,
    pub workdir: PathBuf,
    pub history: Vec<Message>,
    pub memory_prompt: String,
    pub active_skills: Vec<LoadedSkill>,
    pub previous_session_summary: Option<String>,
    /// If true, auto-approve confirmations (headless `--yes`).
    pub auto_approve: bool,
}

/// Compose the system prompt for a turn.
pub fn build_system_prompt(ctx: &TurnContext) -> String {
    let branch = git_ops::current_branch(&ctx.workdir)
        .map(|b| format!(" (git branch: {b})"))
        .unwrap_or_default();
    let mut sys = format!(
        "You are Primatha, a focused, pragmatic agentic coding assistant running in the user's terminal.\n\
         Workspace directory: {}{branch}\n\n\
         Guidelines:\n\
         - Inspect files before editing them. Prefer small, surgical `apply_patch` edits over rewriting whole files.\n\
         - Explain your plan briefly, execute tools cleanly, and summarize what changed.\n\
         - Keep answers concise and well-structured in Markdown.\n",
        ctx.workdir.display()
    );

    let connected = connectors::connected_summary(&ctx.config);
    if !connected.is_empty() {
        sys.push_str(&format!(
            "\nConnected integrations (usable via `query_integration`): {}\n",
            connected.join(", ")
        ));
    }

    if !ctx.memory_prompt.is_empty() {
        sys.push('\n');
        sys.push_str(&ctx.memory_prompt);
    }

    if let Some(prev) = &ctx.previous_session_summary
        && !prev.trim().is_empty()
    {
        sys.push_str("\n# Previous Session Recap\n");
        sys.push_str(prev);
        sys.push('\n');
    }

    if !ctx.active_skills.is_empty() {
        sys.push_str(&SkillManager::render_for_prompt(&ctx.active_skills));
    }

    sys
}

/// Run the think → act → observe loop until the model produces a final response,
/// `max_steps` is reached, an error occurs, or `cancel` is triggered.
pub async fn run_agent_turn(
    mut ctx: TurnContext,
    tx: mpsc::UnboundedSender<AgentEvent>,
    cancel: CancellationToken,
) {
    let system = build_system_prompt(&ctx);
    let specs = tools::tool_specs(&ctx.config);
    let max_steps = ctx.config.agent.max_steps.max(1);
    let mut last_final_text = String::new();

    for _step in 0..max_steps {
        if cancel.is_cancelled() {
            let _ = tx.send(AgentEvent::TurnFinished { final_text: last_final_text, interrupted: true });
            return;
        }

        let req = ctx.choice.request(&ctx.config, system.clone(), ctx.history.clone(), specs.clone());
        let mut stream = ctx.provider.complete(req);

        let mut text = String::new();
        let mut thinking = String::new();
        let mut thinking_sig = String::new();
        let mut tool_calls = Vec::new();
        let mut interrupted = false;

        loop {
            tokio::select! {
                _ = cancel.cancelled() => {
                    interrupted = true;
                    break;
                }
                item = stream.next() => {
                    match item {
                        Some(Ok(StreamEvent::Text(t))) => {
                            text.push_str(&t);
                            let _ = tx.send(AgentEvent::TextDelta(t));
                        }
                        Some(Ok(StreamEvent::Thinking(t))) => {
                            thinking.push_str(&t);
                            let _ = tx.send(AgentEvent::ThinkingDelta(t));
                        }
                        Some(Ok(StreamEvent::ThinkingSignature(s))) => {
                            thinking_sig.push_str(&s);
                        }
                        Some(Ok(StreamEvent::ToolCall(tc))) => {
                            tool_calls.push(tc);
                        }
                        Some(Ok(StreamEvent::Usage(u))) => {
                            let _ = tx.send(AgentEvent::Usage(u));
                        }
                        Some(Err(e)) => {
                            // Preserve any partial output that streamed before the error.
                            if !text.is_empty() || !thinking.is_empty() {
                                let mut partial = Message::assistant(&text);
                                if !thinking.is_empty() {
                                    partial.thinking = Some(thinking);
                                }
                                let _ = tx.send(AgentEvent::MessageCommitted(partial));
                            }
                            let is_auth = crate::agent::provider::ProviderError::is_auth(&e);
                            let _ = tx.send(AgentEvent::Error { message: e.to_string(), is_auth });
                            return;
                        }
                        None => break,
                    }
                }
            }
        }

        let mut assistant_msg = Message::assistant(&text);
        if !thinking.is_empty() {
            assistant_msg.thinking = Some(thinking);
        }
        if !thinking_sig.is_empty() {
            assistant_msg.thinking_signature = Some(thinking_sig);
        }
        if !interrupted {
            assistant_msg.tool_calls = tool_calls.clone();
        }

        if !assistant_msg.content.is_empty() || !assistant_msg.tool_calls.is_empty() || assistant_msg.thinking.is_some() {
            ctx.history.push(assistant_msg.clone());
            let _ = tx.send(AgentEvent::MessageCommitted(assistant_msg));
        }

        if !text.is_empty() {
            last_final_text = text;
        }

        if interrupted {
            let _ = tx.send(AgentEvent::TurnFinished { final_text: last_final_text, interrupted: true });
            return;
        }

        if tool_calls.is_empty() {
            let _ = tx.send(AgentEvent::TurnFinished { final_text: last_final_text, interrupted: false });
            return;
        }

        // Execute requested tools sequentially, requesting Y/N confirmation when needed.
        for call in tool_calls {
            if cancel.is_cancelled() {
                let _ = tx.send(AgentEvent::TurnFinished { final_text: last_final_text, interrupted: true });
                return;
            }

            let (badge_kind, summary, detail) = tools::describe_call(&call);
            let approved = if !tools::needs_confirmation(&call, &ctx.config) || ctx.auto_approve {
                true
            } else {
                let (reply_tx, reply_rx) = oneshot::channel();
                if tx
                    .send(AgentEvent::ConfirmRequest {
                        badge_kind,
                        summary: summary.clone(),
                        detail,
                        reply: reply_tx,
                    })
                    .is_err()
                {
                    return;
                }
                tokio::select! {
                    _ = cancel.cancelled() => {
                        let _ = tx.send(AgentEvent::TurnFinished { final_text: last_final_text, interrupted: true });
                        return;
                    }
                    ans = reply_rx => ans.unwrap_or(false),
                }
            };

            let (result_msg, badge_summary, preview, is_error) = if !approved {
                let denied = "Action declined by user.".to_string();
                (
                    Message::tool_result(&call, denied.clone(), true),
                    format!("{summary} (declined)"),
                    Some(denied),
                    true,
                )
            } else {
                let exec = tools::execute_tool(&call, &ctx.workdir, &ctx.config, &cancel).await;
                if let Some(f) = exec.file_read {
                    let _ = tx.send(AgentEvent::FileRead(f));
                }
                let preview = crate::util::truncate(exec.output.trim(), 220);
                (
                    Message::tool_result(&call, exec.output, exec.is_error),
                    exec.badge_summary,
                    if preview.is_empty() { None } else { Some(preview) },
                    exec.is_error,
                )
            };

            let _ = tx.send(AgentEvent::ActionBadge {
                kind: badge_kind,
                summary: badge_summary,
                output_preview: preview,
                is_error,
            });
            ctx.history.push(result_msg.clone());
            let _ = tx.send(AgentEvent::MessageCommitted(result_msg));
        }
    }

    let _ = tx.send(AgentEvent::TurnFinished {
        final_text: format!("{last_final_text}\n\n_(Reached max agent steps limit)_"),
        interrupted: false,
    });
}
