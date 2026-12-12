//! OpenAI chat/completions (streaming SSE). Also used for Mistral and any
//! OpenAI-compatible endpoint (vLLM, LM Studio, OpenRouter, Groq, …).

use std::collections::BTreeMap;

use anyhow::Result;
use futures::StreamExt;
use serde_json::{Value, json};

use crate::agent::provider::*;
use crate::config::ProviderKind;

pub struct OpenAIProvider {
    name: String,
    kind: ProviderKind,
    base_url: String,
    key: Option<String>,
    client: reqwest::Client,
}

impl OpenAIProvider {
    pub fn new(name: &str, kind: ProviderKind, base_url: String, key: Option<String>, client: reqwest::Client) -> Self {
        Self { name: name.to_string(), kind, base_url, key, client }
    }
}

pub fn build_body(kind: ProviderKind, req: &CompletionRequest) -> Value {
    let mut messages = vec![];
    if !req.system.is_empty() {
        messages.push(json!({"role": "system", "content": req.system}));
    }
    for m in &req.messages {
        match m.role {
            Role::User => messages.push(json!({"role": "user", "content": m.content})),
            Role::Assistant => {
                let mut msg = json!({"role": "assistant"});
                msg["content"] = if m.content.is_empty() && !m.tool_calls.is_empty() { Value::Null } else { json!(m.content) };
                if !m.tool_calls.is_empty() {
                    msg["tool_calls"] = m
                        .tool_calls
                        .iter()
                        .map(|c| {
                            json!({"id": c.id, "type": "function",
                                   "function": {"name": c.name, "arguments": c.arguments.to_string()}})
                        })
                        .collect();
                }
                messages.push(msg);
            }
            Role::Tool => messages.push(json!({
                "role": "tool",
                "tool_call_id": m.tool_call_id.clone().unwrap_or_default(),
                "content": m.content,
            })),
        }
    }
    let mut body = json!({"model": req.model, "messages": messages, "stream": true});
    if !req.tools.is_empty() {
        body["tools"] = req
            .tools
            .iter()
            .map(|t| json!({"type": "function", "function": {"name": t.name, "description": t.description, "parameters": t.parameters}}))
            .collect();
    }
    match kind {
        ProviderKind::Openai => {
            body["max_completion_tokens"] = json!(req.max_tokens);
            body["stream_options"] = json!({"include_usage": true});
            if req.reasoning {
                body["reasoning_effort"] = json!(req.thinking.as_str());
            }
        }
        _ => {
            body["max_tokens"] = json!(req.max_tokens);
        }
    }
    body
}

/// Accumulates streamed tool-call fragments keyed by index.
#[derive(Default)]
pub struct ToolCallAccumulator {
    calls: BTreeMap<u64, (String, String, String)>,
}

impl ToolCallAccumulator {
    pub fn push(&mut self, delta: &Value) {
        let idx = delta.get("index").and_then(Value::as_u64).unwrap_or(0);
        let entry = self.calls.entry(idx).or_default();
        if let Some(id) = delta.get("id").and_then(Value::as_str) {
            entry.0 = id.to_string();
        }
        if let Some(f) = delta.get("function") {
            if let Some(n) = f.get("name").and_then(Value::as_str) {
                entry.1.push_str(n);
            }
            if let Some(a) = f.get("arguments") {
                match a {
                    Value::String(s) => entry.2.push_str(s),
                    other if !other.is_null() => entry.2.push_str(&other.to_string()),
                    _ => {}
                }
            }
        }
    }
    pub fn finish(&mut self) -> Vec<ToolCall> {
        std::mem::take(&mut self.calls)
            .into_iter()
            .map(|(i, (id, name, args))| ToolCall {
                id: if id.is_empty() { format!("call_{i}_{}", crate::util::short_id()) } else { id },
                name,
                arguments: parse_args(&args),
                signature: None,
            })
            .collect()
    }
}

pub fn parse_args(s: &str) -> Value {
    if s.trim().is_empty() {
        return json!({});
    }
    serde_json::from_str(s).unwrap_or_else(|_| json!({"_raw": s}))
}

/// Parse one SSE data payload into events.
pub fn handle_chunk(data: &str, acc: &mut ToolCallAccumulator, out: &mut Vec<StreamEvent>) -> Result<()> {
    let v: Value = serde_json::from_str(data)?;
    if let Some(err) = v.get("error") {
        anyhow::bail!("stream error: {}", err.get("message").and_then(Value::as_str).unwrap_or(&err.to_string()));
    }
    if let Some(choice) = v.get("choices").and_then(|c| c.get(0)) {
        let delta = choice.get("delta").cloned().unwrap_or(Value::Null);
        for key in ["reasoning_content", "reasoning"] {
            if let Some(t) = delta.get(key).and_then(Value::as_str)
                && !t.is_empty()
            {
                out.push(StreamEvent::Thinking(t.to_string()));
            }
        }
        if let Some(t) = delta.get("content").and_then(Value::as_str)
            && !t.is_empty()
        {
            out.push(StreamEvent::Text(t.to_string()));
        }
        if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
            for c in calls {
                acc.push(c);
            }
        }
    }
    if let Some(u) = v.get("usage").filter(|u| !u.is_null()) {
        out.push(StreamEvent::Usage(Usage {
            input_tokens: u.get("prompt_tokens").and_then(Value::as_u64).unwrap_or(0),
            output_tokens: u.get("completion_tokens").and_then(Value::as_u64).unwrap_or(0),
        }));
    }
    Ok(())
}

impl LlmProvider for OpenAIProvider {
    fn name(&self) -> &str {
        &self.name
    }
    fn kind(&self) -> ProviderKind {
        self.kind
    }
    fn complete(&self, req: CompletionRequest) -> EventStream {
        let url = format!("{}/chat/completions", self.base_url);
        let body = build_body(self.kind, &req);
        let mut rb = self.client.post(&url).json(&body);
        if let Some(k) = &self.key {
            rb = rb.bearer_auth(k);
        }
        let name = self.name.clone();
        channel_stream(move |tx| async move {
            let resp = send_checked(&name, &url, rb).await?;
            let mut bytes = resp.bytes_stream();
            let mut sse = SseDecoder::default();
            let mut acc = ToolCallAccumulator::default();
            let mut events = Vec::new();
            let mut done = false;
            while !done {
                let frames = match bytes.next().await {
                    Some(chunk) => sse.push(&chunk?),
                    None => {
                        done = true;
                        sse.finish()
                    }
                };
                for (_, data) in frames {
                    if data.trim() == "[DONE]" {
                        done = true;
                        break;
                    }
                    handle_chunk(&data, &mut acc, &mut events)?;
                }
                for ev in events.drain(..) {
                    if tx.send(Ok(ev)).await.is_err() {
                        return Ok(());
                    }
                }
            }
            for call in acc.finish() {
                let _ = tx.send(Ok(StreamEvent::ToolCall(call))).await;
            }
            Ok(())
        })
    }
}

/// Result of testing an OpenAI-compatible endpoint during Custom API setup.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ApiTestResult {
    pub ok: bool,
    pub status: Option<u16>,
    pub latency_ms: u128,
    pub message: String,
    pub discovered_models: Vec<String>,
}

/// Extract model IDs from a `/models` JSON payload (`{"data":[{"id":"..."}]}` or `{"models":[...]}`).
pub fn parse_models_list(body: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<Value>(body) else {
        return vec![];
    };
    let mut ids = Vec::new();
    if let Some(arr) = v.get("data").and_then(Value::as_array) {
        for item in arr {
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                ids.push(id.to_string());
            }
        }
    } else if let Some(arr) = v.get("models").and_then(Value::as_array) {
        for item in arr {
            if let Some(id) = item.get("id").or_else(|| item.get("name")).and_then(Value::as_str) {
                ids.push(id.to_string());
            }
        }
    }
    ids.truncate(25);
    ids
}

/// Probe a custom OpenAI-compatible API: tries `GET {base_url}/models` first (which also
/// discovers available models), falling back to a lightweight `/chat/completions` check if
/// `/models` is unsupported (404/405).
pub async fn test_custom_api(base_url: &str, api_key: Option<&str>) -> ApiTestResult {
    let start = std::time::Instant::now();
    let base = base_url.trim().trim_end_matches('/');
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(15))
        .user_agent(concat!("primatha/", env!("CARGO_PKG_VERSION")))
        .build()
        .unwrap_or_else(|_| http_client());

    let models_url = format!("{base}/models");
    let mut rb = client.get(&models_url);
    if let Some(k) = api_key.filter(|k| !k.trim().is_empty()) {
        rb = rb.bearer_auth(k.trim());
    }

    let resp = match rb.send().await {
        Ok(r) => r,
        Err(e) => {
            return ApiTestResult {
                ok: false,
                status: None,
                latency_ms: start.elapsed().as_millis(),
                message: format!("Gagal terhubung ke {models_url}: {e}"),
                discovered_models: vec![],
            };
        }
    };

    let code = resp.status().as_u16();
    let body = resp.text().await.unwrap_or_default();
    let latency_ms = start.elapsed().as_millis();

    if (200..300).contains(&code) {
        let models = parse_models_list(&body);
        let msg = if models.is_empty() {
            format!("HTTP {code} OK ({latency_ms}ms) — endpoint merespons")
        } else {
            format!("HTTP {code} OK ({latency_ms}ms) — ditemukan {} model", models.len())
        };
        return ApiTestResult { ok: true, status: Some(code), latency_ms, message: msg, discovered_models: models };
    }

    if code == 401 || code == 403 {
        let detail = extract_error_message(&body);
        return ApiTestResult {
            ok: false,
            status: Some(code),
            latency_ms,
            message: format!("Autentikasi gagal (HTTP {code}): {detail}"),
            discovered_models: vec![],
        };
    }

    // Some OpenAI-compatible gateways don't implement GET /models (404/405). Probe /chat/completions.
    if code == 404 || code == 405 {
        let chat_url = format!("{base}/chat/completions");
        let mut rb2 = client.post(&chat_url).json(&json!({
            "model": "test",
            "messages": [{"role": "user", "content": "ping"}],
            "max_tokens": 1
        }));
        if let Some(k) = api_key.filter(|k| !k.trim().is_empty()) {
            rb2 = rb2.bearer_auth(k.trim());
        }
        if let Ok(r2) = rb2.send().await {
            let c2 = r2.status().as_u16();
            let b2 = r2.text().await.unwrap_or_default();
            let lat2 = start.elapsed().as_millis();
            if (200..300).contains(&c2) {
                return ApiTestResult {
                    ok: true,
                    status: Some(c2),
                    latency_ms: lat2,
                    message: format!("HTTP {c2} OK ({lat2}ms) via /chat/completions"),
                    discovered_models: vec![],
                };
            }
            if c2 == 401 || c2 == 403 {
                return ApiTestResult {
                    ok: false,
                    status: Some(c2),
                    latency_ms: lat2,
                    message: format!("Autentikasi gagal (HTTP {c2}): {}", extract_error_message(&b2)),
                    discovered_models: vec![],
                };
            }
            // HTTP 400/422 with a JSON error from /chat/completions usually means auth passed & only model name "test" was rejected.
            if (c2 == 400 || c2 == 422) && serde_json::from_str::<Value>(&b2).is_ok() {
                return ApiTestResult {
                    ok: true,
                    status: Some(c2),
                    latency_ms: lat2,
                    message: format!("Endpoint valid & terautentikasi ({lat2}ms; isi nama model di konfirmasi)"),
                    discovered_models: vec![],
                };
            }
            return ApiTestResult {
                ok: false,
                status: Some(c2),
                latency_ms: lat2,
                message: format!("HTTP {c2}: {}", extract_error_message(&b2)),
                discovered_models: vec![],
            };
        }
    }

    ApiTestResult {
        ok: false,
        status: Some(code),
        latency_ms,
        message: format!("HTTP {code}: {}", extract_error_message(&body)),
        discovered_models: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ThinkingLevel;

    #[test]
    fn parses_stream_with_tool_calls() {
        let mut acc = ToolCallAccumulator::default();
        let mut out = vec![];
        for d in [
            r#"{"choices":[{"delta":{"reasoning_content":"hmm"}}]}"#,
            r#"{"choices":[{"delta":{"content":"Hi"}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"read_file","arguments":"{\"pa"}}]}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"th\":\"a.rs\"}"}}]}}]}"#,
            r#"{"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":5}}"#,
        ] {
            handle_chunk(d, &mut acc, &mut out).unwrap();
        }
        assert_eq!(out[0], StreamEvent::Thinking("hmm".into()));
        assert_eq!(out[1], StreamEvent::Text("Hi".into()));
        assert_eq!(out[2], StreamEvent::Usage(Usage { input_tokens: 10, output_tokens: 5 }));
        let calls = acc.finish();
        assert_eq!(calls[0].name, "read_file");
        assert_eq!(calls[0].arguments["path"], "a.rs");
    }

    #[test]
    fn body_shapes() {
        let mut call_msg = Message::assistant("");
        call_msg.tool_calls.push(ToolCall { id: "c1".into(), name: "x".into(), arguments: json!({"a":1}), signature: None });
        let req = CompletionRequest {
            model: "gpt-5".into(),
            system: "sys".into(),
            messages: vec![Message::user("hi"), call_msg.clone(), Message::tool_result(&call_msg.tool_calls[0], "ok".into(), false)],
            tools: vec![],
            thinking: ThinkingLevel::High,
            max_tokens: 16384,
            reasoning: true,
        };
        let b = build_body(ProviderKind::Openai, &req);
        assert_eq!(b["reasoning_effort"], "high");
        assert_eq!(b["messages"][2]["content"], Value::Null);
        assert_eq!(b["messages"][3]["tool_call_id"], "c1");
        let b = build_body(ProviderKind::Mistral, &req);
        assert_eq!(b["max_tokens"], 16384);
        assert!(b.get("reasoning_effort").is_none());
    }

    #[test]
    fn parses_models_payload() {
        let m = parse_models_list(r#"{"object":"list","data":[{"id":"deepseek-chat"},{"id":"deepseek-reasoner"}]}"#);
        assert_eq!(m, vec!["deepseek-chat", "deepseek-reasoner"]);
        let m2 = parse_models_list(r#"{"models":[{"name":"llama3"}]}"#);
        assert_eq!(m2, vec!["llama3"]);
    }
}
