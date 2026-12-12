//! Provider abstraction: a unified chat model + streaming events, with one
//! implementation per wire protocol (OpenAI, Anthropic, Google, Ollama, and
//! OpenAI-compatible endpoints such as Mistral or custom servers).

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use futures::StreamExt;
use futures::stream::BoxStream;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::agent::providers::{anthropic::AnthropicProvider, google::GoogleProvider, ollama::OllamaProvider, openai::OpenAIProvider};
use crate::config::{Config, ProviderKind, ThinkingLevel};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: serde_json::Value,
    /// Opaque provider signature that must be echoed back (Gemini thought signatures).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    #[serde(default)]
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    /// For `Role::Tool`: the id of the call this result answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// For `Role::Tool`: tool name (needed by Gemini/Ollama).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_error: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_signature: Option<String>,
    /// Marks a synthetic user message holding a context summary.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub summary: bool,
}

impl Message {
    pub fn user(text: impl Into<String>) -> Self {
        Self::new(Role::User, text.into())
    }
    pub fn assistant(text: impl Into<String>) -> Self {
        Self::new(Role::Assistant, text.into())
    }
    pub fn tool_result(call: &ToolCall, output: String, is_error: bool) -> Self {
        let mut m = Self::new(Role::Tool, output);
        m.tool_call_id = Some(call.id.clone());
        m.name = Some(call.name.clone());
        m.is_error = is_error;
        m
    }
    fn new(role: Role, content: String) -> Self {
        Self {
            role,
            content,
            tool_calls: vec![],
            tool_call_id: None,
            name: None,
            is_error: false,
            thinking: None,
            thinking_signature: None,
            summary: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// JSON schema of the arguments object.
    pub parameters: serde_json::Value,
}

#[derive(Debug, Clone)]
pub struct CompletionRequest {
    pub model: String,
    pub system: String,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolSpec>,
    pub thinking: ThinkingLevel,
    pub max_tokens: u32,
    /// Whether extended reasoning should be requested (already resolved against model support).
    pub reasoning: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StreamEvent {
    Text(String),
    Thinking(String),
    ThinkingSignature(String),
    ToolCall(ToolCall),
    Usage(Usage),
}

pub type EventStream = BoxStream<'static, Result<StreamEvent>>;

/// The provider trait: one streaming completion call.
#[allow(dead_code)]
pub trait LlmProvider: Send + Sync {
    fn name(&self) -> &str;
    fn kind(&self) -> ProviderKind;
    fn complete(&self, req: CompletionRequest) -> EventStream;
}

/// Errors surfaced from provider HTTP calls, classified for nicer UI messages.
#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("invalid or missing API key for {provider}: {detail}")]
    Auth { provider: String, detail: String },
    #[error("{provider} API error {status}: {detail}")]
    Api { provider: String, status: u16, detail: String },
    #[error("cannot reach {provider} at {url}: {detail}")]
    Connect { provider: String, url: String, detail: String },
}

impl ProviderError {
    pub fn is_auth(err: &anyhow::Error) -> bool {
        matches!(err.downcast_ref::<ProviderError>(), Some(ProviderError::Auth { .. }))
    }
}

/// Build an `EventStream` from a producer that pushes into a channel.
/// The producer stops naturally when the receiver (stream) is dropped.
pub fn channel_stream<F, Fut>(producer: F) -> EventStream
where
    F: FnOnce(mpsc::Sender<Result<StreamEvent>>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<()>> + Send + 'static,
{
    let (tx, rx) = mpsc::channel::<Result<StreamEvent>>(256);
    tokio::spawn(async move {
        let err_tx = tx.clone();
        if let Err(e) = producer(tx).await {
            let _ = err_tx.send(Err(e)).await;
        }
    });
    futures::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|item| (item, rx)) }).boxed()
}

pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .user_agent(concat!("primatha/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("http client")
}

/// Send a request and turn non-2xx responses into classified errors.
pub async fn send_checked(provider: &str, url: &str, rb: reqwest::RequestBuilder) -> Result<reqwest::Response> {
    let resp = rb.send().await.map_err(|e| ProviderError::Connect {
        provider: provider.to_string(),
        url: url.split('?').next().unwrap_or(url).to_string(),
        detail: root_cause(&e),
    })?;
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let body = resp.text().await.unwrap_or_default();
    let detail = extract_error_message(&body);
    if status.as_u16() == 401 || status.as_u16() == 403 || looks_like_bad_key(&detail) {
        return Err(ProviderError::Auth { provider: provider.to_string(), detail }.into());
    }
    Err(ProviderError::Api { provider: provider.to_string(), status: status.as_u16(), detail }.into())
}

fn looks_like_bad_key(detail: &str) -> bool {
    let d = detail.to_ascii_lowercase();
    d.contains("api key not valid") || d.contains("invalid api key") || d.contains("invalid x-api-key") || d.contains("api_key_invalid")
}

fn root_cause(e: &(dyn std::error::Error + 'static)) -> String {
    let mut cur: &(dyn std::error::Error + 'static) = e;
    while let Some(next) = cur.source() {
        cur = next;
    }
    cur.to_string()
}

/// Pull a human-readable message out of a JSON error body.
pub fn extract_error_message(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(body) {
        let v = if v.is_array() { v.get(0).cloned().unwrap_or(v) } else { v };
        for ptr in ["/error/message", "/message", "/error", "/detail"] {
            if let Some(s) = v.pointer(ptr).and_then(|x| x.as_str()) {
                return s.to_string();
            }
        }
    }
    let t = body.trim();
    if t.is_empty() { "(empty response)".into() } else { crate::util::truncate(t, 400) }
}

/// Incremental line splitter for SSE / NDJSON byte streams.
#[derive(Default)]
pub struct LineBuffer {
    buf: Vec<u8>,
}

impl LineBuffer {
    pub fn push(&mut self, chunk: &[u8]) -> Vec<String> {
        self.buf.extend_from_slice(chunk);
        let mut lines = Vec::new();
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let mut line: Vec<u8> = self.buf.drain(..=pos).collect();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            lines.push(String::from_utf8_lossy(&line).into_owned());
        }
        lines
    }
    pub fn finish(&mut self) -> Option<String> {
        if self.buf.is_empty() {
            None
        } else {
            let s = String::from_utf8_lossy(&self.buf).trim_end_matches('\r').to_string();
            self.buf.clear();
            Some(s)
        }
    }
}

/// Minimal SSE decoder: feeds lines, yields `(event, data)` when a blank line terminates an event.
#[derive(Default)]
pub struct SseDecoder {
    lines: LineBuffer,
    event: Option<String>,
    data: Vec<String>,
}

impl SseDecoder {
    pub fn push(&mut self, chunk: &[u8]) -> Vec<(Option<String>, String)> {
        let mut out = Vec::new();
        for line in self.lines.push(chunk) {
            self.feed_line(line, &mut out);
        }
        out
    }
    pub fn finish(&mut self) -> Vec<(Option<String>, String)> {
        let mut out = Vec::new();
        if let Some(line) = self.lines.finish() {
            self.feed_line(line, &mut out);
        }
        self.feed_line(String::new(), &mut out);
        out
    }
    fn feed_line(&mut self, line: String, out: &mut Vec<(Option<String>, String)>) {
        if line.is_empty() {
            if !self.data.is_empty() {
                out.push((self.event.take(), self.data.join("\n")));
                self.data.clear();
            }
            self.event = None;
        } else if let Some(rest) = line.strip_prefix("data:") {
            self.data.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
        } else if let Some(rest) = line.strip_prefix("event:") {
            self.event = Some(rest.trim().to_string());
        }
        // comments (":") and other fields are ignored
    }
}

/// Does this model support extended reasoning? (heuristic, overridable per model)
pub fn model_supports_reasoning(kind: ProviderKind, model: &str) -> bool {
    let m = model.to_ascii_lowercase();
    match kind {
        ProviderKind::Anthropic => {
            !(m.starts_with("claude-2") || m.starts_with("claude-instant") || (m.starts_with("claude-3") && !m.starts_with("claude-3-7")))
        }
        ProviderKind::Openai => {
            m.starts_with("o1") || m.starts_with("o3") || m.starts_with("o4") || m.starts_with("gpt-5") || m.contains("gpt-oss")
        }
        ProviderKind::Google => m.contains("2.5") || m.contains("gemini-3") || m.contains("thinking"),
        ProviderKind::Ollama => {
            ["qwen3", "deepseek-r1", "gpt-oss", "magistral", "phi4-reasoning", "qwq"].iter().any(|k| m.contains(k))
        }
        ProviderKind::Mistral => m.contains("magistral"),
        ProviderKind::OpenaiCompatible => false,
    }
}

/// Construct the provider named `name` from config.
pub fn build_provider(config: &Config, name: &str) -> Result<Arc<dyn LlmProvider>> {
    let pc = config
        .providers
        .get(name)
        .ok_or_else(|| anyhow!("unknown provider '{name}' — add it under [providers.{name}] in config.toml"))?;
    let key = pc.resolved_key();
    if pc.kind.needs_key() && key.is_none() {
        return Err(ProviderError::Auth {
            provider: name.to_string(),
            detail: format!(
                "no API key configured (Ctrl-P → Open Settings → API Keys, or set {})",
                pc.kind.key_env_var().unwrap_or("an env var")
            ),
        }
        .into());
    }
    let base = pc.base_url();
    let client = http_client();
    let p: Arc<dyn LlmProvider> = match pc.kind {
        ProviderKind::Openai | ProviderKind::Mistral | ProviderKind::OpenaiCompatible => {
            Arc::new(OpenAIProvider::new(name, pc.kind, base, key, client))
        }
        ProviderKind::Anthropic => Arc::new(AnthropicProvider::new(name, base, key.unwrap_or_default(), client)),
        ProviderKind::Google => Arc::new(GoogleProvider::new(name, base, key.unwrap_or_default(), client)),
        ProviderKind::Ollama => Arc::new(OllamaProvider::new(name, base, client)),
    };
    Ok(p)
}

/// Resolved model selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelChoice {
    pub provider: String,
    pub model: String,
    pub thinking: ThinkingLevel,
}

impl ModelChoice {
    #[allow(dead_code)]
    pub fn label(&self) -> String {
        format!("{}/{}", self.provider, self.model)
    }

    /// Build a completion request honoring per-model overrides.
    pub fn request(&self, config: &Config, system: String, messages: Vec<Message>, tools: Vec<ToolSpec>) -> CompletionRequest {
        let settings = config.model_settings(&self.provider, &self.model);
        let kind = config.providers.get(&self.provider).map(|p| p.kind).unwrap_or(ProviderKind::OpenaiCompatible);
        let supports = settings.extended_thinking.unwrap_or_else(|| model_supports_reasoning(kind, &self.model));
        let reasoning = supports && self.thinking.reasoning_budget().is_some()
            || (supports && kind == ProviderKind::Openai); // OpenAI reasoning models always reason; effort maps the level
        CompletionRequest {
            model: self.model.clone(),
            system,
            messages,
            tools,
            thinking: self.thinking,
            max_tokens: settings.max_tokens.unwrap_or(self.thinking.max_tokens()),
            reasoning,
        }
    }
}

/// Run a completion to the end and return only the text (used for memory
/// extraction, summaries and commit messages).
pub async fn complete_text(provider: &dyn LlmProvider, req: CompletionRequest) -> Result<String> {
    let mut stream = provider.complete(req);
    let mut out = String::new();
    while let Some(ev) = stream.next().await {
        if let StreamEvent::Text(t) = ev? {
            out.push_str(&t);
        }
    }
    if out.trim().is_empty() {
        bail!("model returned an empty response");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_decoding_across_chunks() {
        let mut d = SseDecoder::default();
        let mut got = d.push(b"event: a\ndata: {\"x\"");
        assert!(got.is_empty());
        got.extend(d.push(b":1}\n\ndata: second\r\n\r\n: comment\n"));
        got.extend(d.finish());
        assert_eq!(got, vec![(Some("a".into()), "{\"x\":1}".into()), (None, "second".into())]);
    }

    #[test]
    fn reasoning_support() {
        assert!(model_supports_reasoning(ProviderKind::Anthropic, "claude-sonnet-4-5"));
        assert!(model_supports_reasoning(ProviderKind::Anthropic, "claude-3-7-sonnet-latest"));
        assert!(!model_supports_reasoning(ProviderKind::Anthropic, "claude-3-5-haiku-latest"));
        assert!(model_supports_reasoning(ProviderKind::Openai, "o4-mini"));
        assert!(!model_supports_reasoning(ProviderKind::Openai, "gpt-4.1"));
    }

    #[test]
    fn error_extraction() {
        assert_eq!(extract_error_message(r#"{"error":{"message":"bad key"}}"#), "bad key");
        assert_eq!(extract_error_message(r#"[{"error":{"message":"gem"}}]"#), "gem");
        assert_eq!(extract_error_message(r#"{"error":"plain"}"#), "plain");
    }
}
