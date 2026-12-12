//! External integrations: GitHub, Linear, Notion.
//! Supports API key/token auth AND browser OAuth2 callback flow (when client_id/secret are set).
//! Connected services are exposed to the agentic tool loop via `query_integration`.

use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::agent::provider::http_client;
use crate::config::{Config, IntegrationConfig};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegrationKind {
    Github,
    Linear,
    Notion,
}

impl IntegrationKind {
    pub const ALL: [IntegrationKind; 3] = [IntegrationKind::Github, IntegrationKind::Linear, IntegrationKind::Notion];

    pub fn id(self) -> &'static str {
        match self {
            IntegrationKind::Github => "github",
            IntegrationKind::Linear => "linear",
            IntegrationKind::Notion => "notion",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            IntegrationKind::Github => "GitHub",
            IntegrationKind::Linear => "Linear",
            IntegrationKind::Notion => "Notion",
        }
    }

    pub fn token_hint(self) -> &'static str {
        match self {
            IntegrationKind::Github => "Personal Access Token (ghp_... / github_pat_...)",
            IntegrationKind::Linear => "Linear API Key (lin_api_...)",
            IntegrationKind::Notion => "Notion Integration Secret (ntn_... / secret_...)",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id.to_ascii_lowercase().as_str() {
            "github" => Some(Self::Github),
            "linear" => Some(Self::Linear),
            "notion" => Some(Self::Notion),
            _ => None,
        }
    }
}

/// Verify a token against the integration's API and return the account label.
pub async fn verify_token(kind: IntegrationKind, token: &str) -> Result<String> {
    let token = token.trim();
    if token.is_empty() {
        bail!("token cannot be empty");
    }
    let client = http_client();
    match kind {
        IntegrationKind::Github => {
            let resp = client
                .get("https://api.github.com/user")
                .bearer_auth(token)
                .header("Accept", "application/vnd.github+json")
                .send()
                .await?;
            if !resp.status().is_success() {
                bail!("GitHub auth failed (HTTP {})", resp.status().as_u16());
            }
            let v: Value = resp.json().await?;
            Ok(v.get("login").and_then(Value::as_str).unwrap_or("connected").to_string())
        }
        IntegrationKind::Linear => {
            let resp = client
                .post("https://api.linear.app/graphql")
                .header("Authorization", token)
                .json(&json!({"query": "{ viewer { name email } }"}))
                .send()
                .await?;
            if !resp.status().is_success() {
                bail!("Linear auth failed (HTTP {})", resp.status().as_u16());
            }
            let v: Value = resp.json().await?;
            if let Some(errs) = v.get("errors") {
                bail!("Linear error: {errs}");
            }
            let name = v
                .pointer("/data/viewer/name")
                .or_else(|| v.pointer("/data/viewer/email"))
                .and_then(Value::as_str)
                .unwrap_or("connected");
            Ok(name.to_string())
        }
        IntegrationKind::Notion => {
            let resp = client
                .get("https://api.notion.com/v1/users/me")
                .bearer_auth(token)
                .header("Notion-Version", "2022-06-28")
                .send()
                .await?;
            if !resp.status().is_success() {
                bail!("Notion auth failed (HTTP {})", resp.status().as_u16());
            }
            let v: Value = resp.json().await?;
            Ok(v.get("name").and_then(Value::as_str).unwrap_or("connected").to_string())
        }
    }
}

/// Start a local loopback OAuth2 flow (opens browser, waits for callback, exchanges code for token).
pub async fn run_oauth_flow(kind: IntegrationKind, cfg: &IntegrationConfig) -> Result<(String, String)> {
    let client_id = cfg
        .client_id
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("OAuth requires `client_id` and `client_secret` under [integrations.{}] in config.toml (or paste an API token instead)", kind.id()))?;
    let client_secret = cfg
        .client_secret
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("OAuth requires `client_secret` under [integrations.{}] in config.toml", kind.id()))?;

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let redirect = format!("http://127.0.0.1:{port}/callback");
    let state = crate::util::short_id();

    let auth_url = match kind {
        IntegrationKind::Github => format!(
            "https://github.com/login/oauth/authorize?client_id={client_id}&redirect_uri={redirect}&scope=repo,read:user&state={state}"
        ),
        IntegrationKind::Linear => format!(
            "https://linear.app/oauth/authorize?client_id={client_id}&redirect_uri={redirect}&response_type=code&scope=read,write&state={state}"
        ),
        IntegrationKind::Notion => format!(
            "https://api.notion.com/v1/oauth/authorize?client_id={client_id}&redirect_uri={redirect}&response_type=code&owner=user&state={state}"
        ),
    };

    if !crate::util::open_browser(&auth_url) {
        bail!("could not launch browser — open this URL manually or use a direct API token: {auth_url}");
    }

    let (mut stream, _) = tokio::time::timeout(Duration::from_secs(120), listener.accept())
        .await
        .map_err(|_| anyhow!("OAuth callback timed out after 120s"))??;
    let mut buf = [0u8; 4096];
    let n = stream.read(&mut buf).await?;
    let req_line = String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or("").to_string();
    let code = extract_query_param(&req_line, "code")
        .ok_or_else(|| anyhow!("OAuth callback did not contain a `code` parameter"))?;

    let html = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n\
                <html><body style='background:#1E1E1E;color:#C9A8E0;font-family:monospace;padding:2rem'>\
                <h2>Primatha connected</h2><p>You can close this tab and return to the terminal.</p></body></html>";
    let _ = stream.write_all(html.as_bytes()).await;

    let client = http_client();
    let token = match kind {
        IntegrationKind::Github => {
            let resp = client
                .post("https://github.com/login/oauth/access_token")
                .header("Accept", "application/json")
                .form(&[("client_id", client_id), ("client_secret", client_secret), ("code", &code), ("redirect_uri", &redirect)])
                .send()
                .await?;
            let v: Value = resp.json().await?;
            v.get("access_token")
                .and_then(Value::as_str)
                .map(String::from)
                .ok_or_else(|| anyhow!("GitHub token exchange failed: {v}"))?
        }
        IntegrationKind::Linear => {
            let resp = client
                .post("https://api.linear.app/oauth/token")
                .form(&[
                    ("grant_type", "authorization_code"),
                    ("client_id", client_id),
                    ("client_secret", client_secret),
                    ("code", &code),
                    ("redirect_uri", &redirect),
                ])
                .send()
                .await?;
            let v: Value = resp.json().await?;
            v.get("access_token")
                .and_then(Value::as_str)
                .map(String::from)
                .ok_or_else(|| anyhow!("Linear token exchange failed: {v}"))?
        }
        IntegrationKind::Notion => {
            let resp = client
                .post("https://api.notion.com/v1/oauth/token")
                .basic_auth(client_id, Some(client_secret))
                .json(&json!({"grant_type": "authorization_code", "code": code, "redirect_uri": redirect}))
                .send()
                .await?;
            let v: Value = resp.json().await?;
            v.get("access_token")
                .and_then(Value::as_str)
                .map(String::from)
                .ok_or_else(|| anyhow!("Notion token exchange failed: {v}"))?
        }
    };

    let account = verify_token(kind, &token).await.unwrap_or_else(|_| "connected".into());
    Ok((token, account))
}

fn extract_query_param(http_line: &str, key: &str) -> Option<String> {
    let target = http_line.split_whitespace().nth(1)?;
    let query = target.split_once('?')?.1;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == key
        {
            return Some(v.to_string());
        }
    }
    None
}

/// Execute a read/search query against a connected integration (used by agentic tools).
pub async fn query_integration(config: &Config, provider_id: &str, action: &str, query: &str) -> Result<String> {
    let kind = IntegrationKind::from_id(provider_id)
        .ok_or_else(|| anyhow!("unknown integration '{provider_id}' (expected github|linear|notion)"))?;
    let token = config
        .integration_token(kind.id())
        .ok_or_else(|| anyhow!("{} is not connected — connect it via Ctrl-P → Connect Integration", kind.label()))?;

    let client = http_client();
    match kind {
        IntegrationKind::Github => {
            let url = match action {
                "issues" if !query.trim().is_empty() => {
                    format!("https://api.github.com/repos/{}/issues?per_page=15", query.trim())
                }
                "pulls" if !query.trim().is_empty() => {
                    format!("https://api.github.com/repos/{}/pulls?per_page=15", query.trim())
                }
                "repos" => "https://api.github.com/user/repos?sort=updated&per_page=15".to_string(),
                _ => {
                    if query.trim().is_empty() {
                        "https://api.github.com/user/repos?sort=updated&per_page=15".to_string()
                    } else {
                        format!("https://api.github.com/search/issues?q={}&per_page=15", query.trim().replace(' ', "+"))
                    }
                }
            };
            let resp = client
                .get(&url)
                .bearer_auth(&token)
                .header("Accept", "application/vnd.github+json")
                .send()
                .await?;
            let status = resp.status();
            let text = resp.text().await?;
            if !status.is_success() {
                bail!("GitHub HTTP {}: {}", status.as_u16(), crate::util::truncate(&text, 300));
            }
            Ok(crate::util::truncate(&text, 12_000))
        }
        IntegrationKind::Linear => {
            let gql = if query.trim().is_empty() {
                json!({"query": "{ issues(first: 15, orderBy: updatedAt) { nodes { identifier title state { name } priority url } } }"})
            } else {
                json!({
                    "query": "query($q: String!) { issueSearch(query: $q, first: 15) { nodes { identifier title state { name } url } } }",
                    "variables": {"q": query.trim()}
                })
            };
            let resp = client
                .post("https://api.linear.app/graphql")
                .header("Authorization", &token)
                .json(&gql)
                .send()
                .await?;
            let status = resp.status();
            let text = resp.text().await?;
            if !status.is_success() {
                bail!("Linear HTTP {}: {}", status.as_u16(), crate::util::truncate(&text, 300));
            }
            Ok(crate::util::truncate(&text, 12_000))
        }
        IntegrationKind::Notion => {
            let body = if query.trim().is_empty() {
                json!({"page_size": 15})
            } else {
                json!({"query": query.trim(), "page_size": 15})
            };
            let resp = client
                .post("https://api.notion.com/v1/search")
                .bearer_auth(&token)
                .header("Notion-Version", "2022-06-28")
                .json(&body)
                .send()
                .await?;
            let status = resp.status();
            let text = resp.text().await?;
            if !status.is_success() {
                bail!("Notion HTTP {}: {}", status.as_u16(), crate::util::truncate(&text, 300));
            }
            Ok(crate::util::truncate(&text, 12_000))
        }
    }
}

/// Summary of connected integrations for the system prompt.
pub fn connected_summary(config: &Config) -> Vec<String> {
    IntegrationKind::ALL
        .iter()
        .filter_map(|k| {
            let ic = config.integrations.get(k.id())?;
            ic.token.as_ref().filter(|t| !t.is_empty())?;
            let acct = ic.account.as_deref().unwrap_or("connected");
            Some(format!("{} ({acct})", k.id()))
        })
        .collect()
}
