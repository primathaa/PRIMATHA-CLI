//! Anthropic Messages API (streaming), including extended thinking.

use std::collections::BTreeMap;

use anyhow::Result;
use futures::StreamExt;
use serde_json::{Value, json};

use crate::agent::provider::*;
use crate::agent::providers::openai::parse_args;
use crate::config::ProviderKind;

pub struct AnthropicProvider {
    name: String,
    base_url: String,
    key: String,
    client: reqwest::Client,
}

impl AnthropicProvider {
    pub fn new(name: &str, base_url: String, key: String, client: reqwest::Client) -> Self {
        Self { name: name.to_string(), base_url, key, client }
    }
}

/// Index of the first message of the current turn (the last plain user message).
fn current_turn_start(msgs: &[Message]) -> usize {
    msgs.iter().rposition(|m| m.role == Role::User).unwrap_or(0)
}

pub fn build_body(req: &CompletionRequest) -> Value {
    let turn_start = current_turn_start(&req.messages);
    let mut out: Vec<Value> = vec![];
    for (i, m) in req.messages.iter().enumerate() {
        let (role, blocks): (&str, Vec<Value>) = match m.role {
            Role::User => ("user", vec![json!({"type": "text", "text": non_empty(&m.content)})]),
            Role::Assistant => {
                let mut blocks = vec![];
                // Thinking blocks must be echoed back (with signature) during a tool-use turn.
                if req.reasoning
                    && i >= turn_start
                    && let (Some(t), Some(sig)) = (&m.thinking, &m.thinking_signature)
                {
                    blocks.push(json!({"type": "thinking", "thinking": t, "signature": sig}));
                }
                if !m.content.is_empty() {
                    blocks.push(json!({"type": "text", "text": m.content}));
                }
                for c in &m.tool_calls {
                    let input = if c.arguments.is_object() { c.arguments.clone() } else { json!({}) };
                    blocks.push(json!({"type": "tool_use", "id": c.id, "name": c.name, "input": input}));
                }
                if blocks.is_empty() {
                    blocks.push(json!({"type": "text", "text": "(no content)"}));
                }
                ("assistant", blocks)
            }
            Role::Tool => (
                "user",
                vec![json!({
                    "type": "tool_result",
                    "tool_use_id": m.tool_call_id.clone().unwrap_or_default(),
                    "content": non_empty(&m.content),
                    "is_error": m.is_error,
                })],
            ),
        };
        // Merge consecutive same-role messages (e.g. several tool results).
        if let Some(last) = out.last_mut()
            && last["role"] == role
        {
            let arr = last["content"].as_array_mut().unwrap();
            // tool_result blocks must come first in a user message
            if role == "user" && blocks.iter().any(|b| b["type"] == "tool_result") {
                let pos = arr.iter().take_while(|b| b["type"] == "tool_result").count();
                for (k, b) in blocks.into_iter().enumerate() {
                    arr.insert(pos + k, b);
                }
            } else {
                arr.extend(blocks);
            }
            continue;
        }
        out.push(json!({"role": role, "content": blocks}));
    }

    let mut body = json!({
        "model": req.model,
        "max_tokens": req.max_tokens,
        "messages": out,
        "stream": true,
    });
    if !req.system.is_empty() {
        body["system"] = json!(req.system);
    }
    if !req.tools.is_empty() {
        body["tools"] = req
            .tools
            .iter()
            .map(|t| json!({"name": t.name, "description": t.description, "input_schema": t.parameters}))
            .collect();
    }
    if req.reasoning
        && let Some(budget) = req.thinking.reasoning_budget()
    {
        // budget must be >= 1024 and < max_tokens
        let budget = budget.min(req.max_tokens.saturating_sub(1024)).max(1024);
        if budget < req.max_tokens {
            body["thinking"] = json!({"type": "enabled", "budget_tokens": budget});
        }
    }
    body
}

fn non_empty(s: &str) -> &str {
    if s.trim().is_empty() { "(empty)" } else { s }
}

#[derive(Default)]
pub struct AnthropicState {
    blocks: BTreeMap<u64, Block>,
    usage: Usage,
}

#[derive(Default)]
struct Block {
    kind: String,
    id: String,
    name: String,
    json: String,
}

impl AnthropicState {
    pub fn handle(&mut self, event: Option<&str>, data: &str, out: &mut Vec<StreamEvent>) -> Result<bool> {
        let v: Value = serde_json::from_str(data)?;
        let ty = v.get("type").and_then(Value::as_str).or(event).unwrap_or("");
        match ty {
            "message_start" => {
                if let Some(u) = v.pointer("/message/usage") {
                    self.usage.input_tokens = u.get("input_tokens").and_then(Value::as_u64).unwrap_or(0)
                        + u.get("cache_read_input_tokens").and_then(Value::as_u64).unwrap_or(0)
                        + u.get("cache_creation_input_tokens").and_then(Value::as_u64).unwrap_or(0);
                    self.usage.output_tokens = u.get("output_tokens").and_then(Value::as_u64).unwrap_or(0);
                }
            }
            "content_block_start" => {
                let idx = v.get("index").and_then(Value::as_u64).unwrap_or(0);
                let cb = v.get("content_block").cloned().unwrap_or(Value::Null);
                let block = Block {
                    kind: cb.get("type").and_then(Value::as_str).unwrap_or("").to_string(),
                    id: cb.get("id").and_then(Value::as_str).unwrap_or("").to_string(),
                    name: cb.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                    json: String::new(),
                };
                if block.kind == "text"
                    && let Some(t) = cb.get("text").and_then(Value::as_str)
                    && !t.is_empty()
                {
                    out.push(StreamEvent::Text(t.to_string()));
                }
                self.blocks.insert(idx, block);
            }
            "content_block_delta" => {
                let idx = v.get("index").and_then(Value::as_u64).unwrap_or(0);
                let d = v.get("delta").cloned().unwrap_or(Value::Null);
                match d.get("type").and_then(Value::as_str).unwrap_or("") {
                    "text_delta" => {
                        if let Some(t) = d.get("text").and_then(Value::as_str) {
                            out.push(StreamEvent::Text(t.to_string()));
                        }
                    }
                    "thinking_delta" => {
                        if let Some(t) = d.get("thinking").and_then(Value::as_str) {
                            out.push(StreamEvent::Thinking(t.to_string()));
                        }
                    }
                    "signature_delta" => {
                        if let Some(s) = d.get("signature").and_then(Value::as_str) {
                            out.push(StreamEvent::ThinkingSignature(s.to_string()));
                        }
                    }
                    "input_json_delta" => {
                        if let (Some(b), Some(p)) = (self.blocks.get_mut(&idx), d.get("partial_json").and_then(Value::as_str)) {
                            b.json.push_str(p);
                        }
                    }
                    _ => {}
                }
            }
            "content_block_stop" => {
                let idx = v.get("index").and_then(Value::as_u64).unwrap_or(0);
                if let Some(b) = self.blocks.remove(&idx)
                    && b.kind == "tool_use"
                {
                    out.push(StreamEvent::ToolCall(ToolCall {
                        id: b.id,
                        name: b.name,
                        arguments: parse_args(&b.json),
                        signature: None,
                    }));
                }
            }
            "message_delta" => {
                if let Some(o) = v.pointer("/usage/output_tokens").and_then(Value::as_u64) {
                    self.usage.output_tokens = o;
                }
            }
            "message_stop" => {
                out.push(StreamEvent::Usage(self.usage));
                return Ok(true);
            }
            "error" => {
                let msg = v.pointer("/error/message").and_then(Value::as_str).unwrap_or("unknown error");
                let kind = v.pointer("/error/type").and_then(Value::as_str).unwrap_or("error");
                anyhow::bail!("Anthropic {kind}: {msg}");
            }
            _ => {}
        }
        Ok(false)
    }
}

impl LlmProvider for AnthropicProvider {
    fn name(&self) -> &str {
        &self.name
    }
    fn kind(&self) -> ProviderKind {
        ProviderKind::Anthropic
    }
    fn complete(&self, req: CompletionRequest) -> EventStream {
        let url = format!("{}/v1/messages", self.base_url);
        let body = build_body(&req);
        let rb = self
            .client
            .post(&url)
            .header("x-api-key", &self.key)
            .header("anthropic-version", "2023-06-01")
            .json(&body);
        let name = self.name.clone();
        channel_stream(move |tx| async move {
            let resp = send_checked(&name, &url, rb).await?;
            let mut bytes = resp.bytes_stream();
            let mut sse = SseDecoder::default();
            let mut st = AnthropicState::default();
            let mut events = vec![];
            let mut done = false;
            while !done {
                let frames = match bytes.next().await {
                    Some(chunk) => sse.push(&chunk?),
                    None => {
                        done = true;
                        sse.finish()
                    }
                };
                for (ev, data) in frames {
                    if st.handle(ev.as_deref(), &data, &mut events)? {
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
    use crate::config::ThinkingLevel;

    #[test]
    fn parses_events() {
        let mut st = AnthropicState::default();
        let mut out = vec![];
        let frames = [
            r#"{"type":"message_start","message":{"usage":{"input_tokens":12,"output_tokens":1}}}"#,
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}"#,
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"let me see"}}"#,
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"SIG"}}"#,
            r#"{"type":"content_block_stop","index":0}"#,
            r#"{"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}"#,
            r#"{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Hello"}}"#,
            r#"{"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"tu_1","name":"list_files","input":{}}}"#,
            r#"{"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"path\":"}}"#,
            r#"{"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"\".\"}"}}"#,
            r#"{"type":"content_block_stop","index":2}"#,
            r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":42}}"#,
            r#"{"type":"message_stop"}"#,
        ];
        let mut done = false;
        for f in frames {
            done = st.handle(None, f, &mut out).unwrap();
        }
        assert!(done);
        assert_eq!(out[0], StreamEvent::Thinking("let me see".into()));
        assert_eq!(out[1], StreamEvent::ThinkingSignature("SIG".into()));
        assert_eq!(out[2], StreamEvent::Text("Hello".into()));
        match &out[3] {
            StreamEvent::ToolCall(c) => assert_eq!(c.arguments["path"], "."),
            other => panic!("{other:?}"),
        }
        assert_eq!(out[4], StreamEvent::Usage(Usage { input_tokens: 12, output_tokens: 42 }));
    }

    #[test]
    fn body_merges_tool_results_and_thinking() {
        let mut a = Message::assistant("checking");
        a.thinking = Some("t".into());
        a.thinking_signature = Some("s".into());
        let c1 = ToolCall { id: "1".into(), name: "x".into(), arguments: json!({}), signature: None };
        let c2 = ToolCall { id: "2".into(), name: "y".into(), arguments: json!({}), signature: None };
        a.tool_calls = vec![c1.clone(), c2.clone()];
        let req = CompletionRequest {
            model: "claude-sonnet-4-5".into(),
            system: "s".into(),
            messages: vec![Message::user("go"), a, Message::tool_result(&c1, "a".into(), false), Message::tool_result(&c2, "b".into(), true)],
            tools: vec![],
            thinking: ThinkingLevel::High,
            max_tokens: 65_536,
            reasoning: true,
        };
        let b = build_body(&req);
        let msgs = b["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[1]["content"][0]["type"], "thinking");
        assert_eq!(msgs[2]["content"].as_array().unwrap().len(), 2);
        assert_eq!(b["thinking"]["budget_tokens"], 24_576);
    }
}
