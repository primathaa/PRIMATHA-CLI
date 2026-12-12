//! Google Gemini `streamGenerateContent` (SSE), with thought summaries.

use anyhow::Result;
use futures::StreamExt;
use serde_json::{Value, json};

use crate::agent::provider::*;
use crate::config::ProviderKind;

pub struct GoogleProvider {
    name: String,
    base_url: String,
    key: String,
    client: reqwest::Client,
}

impl GoogleProvider {
    pub fn new(name: &str, base_url: String, key: String, client: reqwest::Client) -> Self {
        Self { name: name.to_string(), base_url, key, client }
    }
}

/// Gemini accepts an OpenAPI subset; strip keys it rejects.
fn sanitize_schema(v: &Value) -> Value {
    match v {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, val) in map {
                if matches!(k.as_str(), "additionalProperties" | "$schema" | "default") {
                    continue;
                }
                out.insert(k.clone(), sanitize_schema(val));
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(sanitize_schema).collect()),
        other => other.clone(),
    }
}

pub fn build_body(req: &CompletionRequest) -> Value {
    let mut contents: Vec<Value> = vec![];
    for m in &req.messages {
        let (role, parts): (&str, Vec<Value>) = match m.role {
            Role::User => ("user", vec![json!({"text": if m.content.is_empty() { " " } else { &m.content }})]),
            Role::Assistant => {
                let mut parts = vec![];
                if !m.content.is_empty() {
                    parts.push(json!({"text": m.content}));
                }
                for c in &m.tool_calls {
                    let mut p = json!({"functionCall": {"name": c.name, "args": c.arguments}});
                    if let Some(sig) = &c.signature {
                        p["thoughtSignature"] = json!(sig);
                    }
                    parts.push(p);
                }
                if parts.is_empty() {
                    parts.push(json!({"text": " "}));
                }
                ("model", parts)
            }
            Role::Tool => (
                "user",
                vec![json!({"functionResponse": {
                    "name": m.name.clone().unwrap_or_default(),
                    "response": if m.is_error { json!({"error": m.content}) } else { json!({"content": m.content}) },
                }})],
            ),
        };
        if let Some(last) = contents.last_mut()
            && last["role"] == role
        {
            last["parts"].as_array_mut().unwrap().extend(parts);
            continue;
        }
        contents.push(json!({"role": role, "parts": parts}));
    }
    let mut gen_cfg = json!({"maxOutputTokens": req.max_tokens});
    if req.reasoning {
        let budget = match req.thinking.reasoning_budget() {
            Some(b) => b,
            None => 1024, // low: small budget (2.5 Pro cannot fully disable thinking)
        };
        gen_cfg["thinkingConfig"] = json!({"thinkingBudget": budget, "includeThoughts": true});
    }
    let mut body = json!({"contents": contents, "generationConfig": gen_cfg});
    if !req.system.is_empty() {
        body["systemInstruction"] = json!({"parts": [{"text": req.system}]});
    }
    if !req.tools.is_empty() {
        let decls: Vec<Value> = req
            .tools
            .iter()
            .map(|t| json!({"name": t.name, "description": t.description, "parameters": sanitize_schema(&t.parameters)}))
            .collect();
        body["tools"] = json!([{"functionDeclarations": decls}]);
    }
    body
}

pub fn handle_chunk(data: &str, n_calls: &mut usize, out: &mut Vec<StreamEvent>) -> Result<()> {
    let v: Value = serde_json::from_str(data)?;
    if let Some(err) = v.get("error") {
        anyhow::bail!("Gemini error: {}", err.get("message").and_then(Value::as_str).unwrap_or(&err.to_string()));
    }
    if let Some(parts) = v.pointer("/candidates/0/content/parts").and_then(Value::as_array) {
        for p in parts {
            if let Some(fc) = p.get("functionCall") {
                *n_calls += 1;
                out.push(StreamEvent::ToolCall(ToolCall {
                    id: fc
                        .get("id")
                        .and_then(Value::as_str)
                        .map(String::from)
                        .unwrap_or_else(|| format!("gcall_{}_{}", n_calls, crate::util::short_id())),
                    name: fc.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                    arguments: fc.get("args").cloned().unwrap_or(json!({})),
                    signature: p.get("thoughtSignature").and_then(Value::as_str).map(String::from),
                }));
            } else if let Some(t) = p.get("text").and_then(Value::as_str) {
                if p.get("thought").and_then(Value::as_bool).unwrap_or(false) {
                    out.push(StreamEvent::Thinking(t.to_string()));
                } else if !t.is_empty() {
                    out.push(StreamEvent::Text(t.to_string()));
                }
            }
        }
    }
    if let Some(reason) = v.pointer("/promptFeedback/blockReason").and_then(Value::as_str) {
        anyhow::bail!("Gemini blocked the prompt: {reason}");
    }
    if let Some(u) = v.get("usageMetadata") {
        out.push(StreamEvent::Usage(Usage {
            input_tokens: u.get("promptTokenCount").and_then(Value::as_u64).unwrap_or(0),
            output_tokens: u.get("candidatesTokenCount").and_then(Value::as_u64).unwrap_or(0)
                + u.get("thoughtsTokenCount").and_then(Value::as_u64).unwrap_or(0),
        }));
    }
    Ok(())
}

impl LlmProvider for GoogleProvider {
    fn name(&self) -> &str {
        &self.name
    }
    fn kind(&self) -> ProviderKind {
        ProviderKind::Google
    }
    fn complete(&self, req: CompletionRequest) -> EventStream {
        let model = req.model.trim_start_matches("models/").to_string();
        let url = format!("{}/v1beta/models/{}:streamGenerateContent?alt=sse", self.base_url, model);
        let body = build_body(&req);
        let rb = self.client.post(&url).header("x-goog-api-key", &self.key).json(&body);
        let name = self.name.clone();
        channel_stream(move |tx| async move {
            let resp = send_checked(&name, &url, rb).await?;
            let mut bytes = resp.bytes_stream();
            let mut sse = SseDecoder::default();
            let mut n_calls = 0usize;
            let mut events = vec![];
            let mut last_usage = None;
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
                    handle_chunk(&data, &mut n_calls, &mut events)?;
                }
                for e in events.drain(..) {
                    // usage is cumulative per chunk; only forward the last one
                    if let StreamEvent::Usage(u) = e {
                        last_usage = Some(u);
                        continue;
                    }
                    if tx.send(Ok(e)).await.is_err() {
                        return Ok(());
                    }
                }
            }
            if let Some(u) = last_usage {
                let _ = tx.send(Ok(StreamEvent::Usage(u))).await;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_parts() {
        let mut n = 0;
        let mut out = vec![];
        handle_chunk(
            r#"{"candidates":[{"content":{"parts":[{"text":"plan","thought":true},{"text":"Hi"},{"functionCall":{"name":"read_file","args":{"path":"x"}},"thoughtSignature":"abc"}]}}],"usageMetadata":{"promptTokenCount":3,"candidatesTokenCount":4}}"#,
            &mut n,
            &mut out,
        )
        .unwrap();
        assert_eq!(out[0], StreamEvent::Thinking("plan".into()));
        assert_eq!(out[1], StreamEvent::Text("Hi".into()));
        match &out[2] {
            StreamEvent::ToolCall(c) => {
                assert_eq!(c.signature.as_deref(), Some("abc"));
                assert_eq!(c.arguments["path"], "x");
            }
            o => panic!("{o:?}"),
        }
    }
}
