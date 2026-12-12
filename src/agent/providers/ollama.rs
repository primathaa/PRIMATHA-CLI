//! Ollama local `/api/chat` (NDJSON streaming).

use anyhow::Result;
use futures::StreamExt;
use serde_json::{Value, json};

use crate::agent::provider::*;
use crate::config::ProviderKind;

pub struct OllamaProvider {
    name: String,
    base_url: String,
    client: reqwest::Client,
}

impl OllamaProvider {
    pub fn new(name: &str, base_url: String, client: reqwest::Client) -> Self {
        // tolerate base URLs configured with an OpenAI-style /v1 suffix
        let base_url = base_url.trim_end_matches("/v1").to_string();
        Self { name: name.to_string(), base_url, client }
    }
}

pub fn build_body(req: &CompletionRequest) -> Value {
    let mut messages = vec![];
    if !req.system.is_empty() {
        messages.push(json!({"role": "system", "content": req.system}));
    }
    for m in &req.messages {
        match m.role {
            Role::User => messages.push(json!({"role": "user", "content": m.content})),
            Role::Assistant => {
                let mut msg = json!({"role": "assistant", "content": m.content});
                if !m.tool_calls.is_empty() {
                    msg["tool_calls"] =
                        m.tool_calls.iter().map(|c| json!({"function": {"name": c.name, "arguments": c.arguments}})).collect();
                }
                messages.push(msg);
            }
            Role::Tool => messages.push(json!({
                "role": "tool",
                "content": m.content,
                "tool_name": m.name.clone().unwrap_or_default(),
            })),
        }
    }
    let mut body = json!({
        "model": req.model,
        "messages": messages,
        "stream": true,
        "options": {"num_predict": req.max_tokens},
    });
    if !req.tools.is_empty() {
        body["tools"] = req
            .tools
            .iter()
            .map(|t| json!({"type": "function", "function": {"name": t.name, "description": t.description, "parameters": t.parameters}}))
            .collect();
    }
    if req.reasoning {
        body["think"] = json!(true);
    }
    body
}

pub fn handle_line(line: &str, n_calls: &mut usize, out: &mut Vec<StreamEvent>) -> Result<bool> {
    if line.trim().is_empty() {
        return Ok(false);
    }
    let v: Value = serde_json::from_str(line)?;
    if let Some(e) = v.get("error").and_then(Value::as_str) {
        anyhow::bail!("Ollama: {e}");
    }
    if let Some(msg) = v.get("message") {
        if let Some(t) = msg.get("thinking").and_then(Value::as_str)
            && !t.is_empty()
        {
            out.push(StreamEvent::Thinking(t.to_string()));
        }
        if let Some(t) = msg.get("content").and_then(Value::as_str)
            && !t.is_empty()
        {
            out.push(StreamEvent::Text(t.to_string()));
        }
        if let Some(calls) = msg.get("tool_calls").and_then(Value::as_array) {
            for c in calls {
                *n_calls += 1;
                let f = c.get("function").cloned().unwrap_or(Value::Null);
                let args = match f.get("arguments") {
                    Some(Value::String(s)) => crate::agent::providers::openai::parse_args(s),
                    Some(v) => v.clone(),
                    None => json!({}),
                };
                out.push(StreamEvent::ToolCall(ToolCall {
                    id: format!("ocall_{}_{}", n_calls, crate::util::short_id()),
                    name: f.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                    arguments: args,
                    signature: None,
                }));
            }
        }
    }
    if v.get("done").and_then(Value::as_bool).unwrap_or(false) {
        out.push(StreamEvent::Usage(Usage {
            input_tokens: v.get("prompt_eval_count").and_then(Value::as_u64).unwrap_or(0),
            output_tokens: v.get("eval_count").and_then(Value::as_u64).unwrap_or(0),
        }));
        return Ok(true);
    }
    Ok(false)
}

impl LlmProvider for OllamaProvider {
    fn name(&self) -> &str {
        &self.name
    }
    fn kind(&self) -> ProviderKind {
        ProviderKind::Ollama
    }
    fn complete(&self, req: CompletionRequest) -> EventStream {
        let url = format!("{}/api/chat", self.base_url);
        let body = build_body(&req);
        let rb = self.client.post(&url).json(&body);
        let name = self.name.clone();
        channel_stream(move |tx| async move {
            let resp = send_checked(&name, &url, rb).await?;
            let mut bytes = resp.bytes_stream();
            let mut lines = LineBuffer::default();
            let mut n = 0usize;
            let mut events = vec![];
            let mut done = false;
            while !done {
                let batch = match bytes.next().await {
                    Some(chunk) => lines.push(&chunk?),
                    None => {
                        done = true;
                        lines.finish().into_iter().collect()
                    }
                };
                for line in batch {
                    if handle_line(&line, &mut n, &mut events)? {
                        done = true;
                    }
                }
                for e in events.drain(..) {
                    if tx.send(Ok(e)).await.is_err() {
                        return Ok(());
                    }
                }
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ndjson() {
        let mut n = 0;
        let mut out = vec![];
        assert!(!handle_line(r#"{"message":{"role":"assistant","content":"","thinking":"hm"},"done":false}"#, &mut n, &mut out).unwrap());
        assert!(!handle_line(r#"{"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"list_files","arguments":{"path":"."}}}]},"done":false}"#, &mut n, &mut out).unwrap());
        assert!(handle_line(r#"{"message":{"role":"assistant","content":"ok"},"done":true,"prompt_eval_count":5,"eval_count":7}"#, &mut n, &mut out).unwrap());
        assert_eq!(out[0], StreamEvent::Thinking("hm".into()));
        assert!(matches!(&out[1], StreamEvent::ToolCall(c) if c.name == "list_files"));
        assert_eq!(out[3], StreamEvent::Usage(Usage { input_tokens: 5, output_tokens: 7 }));
    }
}
