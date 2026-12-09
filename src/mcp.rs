use crate::config::{McpServerConfig, expand_env};
use crate::llm::ToolDef;
use crate::text::PushFormat;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::time::timeout;

const INIT_TIMEOUT: Duration = Duration::from_secs(25);
const CALL_TIMEOUT: Duration = Duration::from_secs(75);
const MAX_TOOL_OUTPUT: usize = 12_000;

struct McpSession {
    server_name: String,
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    tools: Vec<McpTool>,
}

#[derive(Clone, Debug)]
struct McpTool {
    original_name: String,
    exposed_name: String,
    description: String,
    parameters: Value,
}

impl Drop for McpSession {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

impl McpSession {
    async fn connect(config: &McpServerConfig) -> Result<Self> {
        let mut command = Command::new(&config.command);
        command
            .args(&config.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (key, value) in &config.env {
            command.env(key, expand_env(value));
        }
        let mut child = command
            .spawn()
            .with_context(|| format!("starting MCP server {}", config.name))?;
        let stdin = child.stdin.take().context("MCP server has no stdin")?;
        let stdout = child.stdout.take().context("MCP server has no stdout")?;
        let mut session = Self {
            server_name: config.name.clone(),
            child,
            stdin,
            stdout: BufReader::new(stdout),
            next_id: 1,
            tools: Vec::new(),
        };
        session.initialize().await?;
        session.discover_tools().await?;
        Ok(session)
    }

    async fn initialize(&mut self) -> Result<()> {
        let params = json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": {"name": "studybug", "version": env!("CARGO_PKG_VERSION")}
        });
        let result = self.request("initialize", params, INIT_TIMEOUT).await?;
        if result.get("protocolVersion").is_none() && result.get("serverInfo").is_none() {
            bail!(
                "MCP server {} returned an unexpected initialize result",
                self.server_name
            );
        }
        self.notify("notifications/initialized", json!({})).await?;
        Ok(())
    }

    async fn discover_tools(&mut self) -> Result<()> {
        let result = self.request("tools/list", json!({}), INIT_TIMEOUT).await?;
        let tools = result
            .get("tools")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for tool in tools {
            let Some(original_name) = tool.get("name").and_then(Value::as_str) else {
                continue;
            };
            let description = tool
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let parameters = tool
                .get("inputSchema")
                .cloned()
                .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
            let exposed_name = format!(
                "mcp_{}_{}",
                sanitize_name(&self.server_name),
                sanitize_name(original_name)
            );
            self.tools.push(McpTool {
                original_name: original_name.to_owned(),
                exposed_name,
                description: format!("[{}] {description}", self.server_name),
                parameters,
            });
        }
        Ok(())
    }

    async fn call(&mut self, original_name: &str, arguments: Value) -> Result<String> {
        let result = self
            .request(
                "tools/call",
                json!({"name": original_name, "arguments": arguments}),
                CALL_TIMEOUT,
            )
            .await?;
        let is_error = result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let text = content_to_text(result.get("content"));
        if is_error {
            bail!("MCP tool {original_name} failed: {text}");
        }
        Ok(truncate(&text, MAX_TOOL_OUTPUT))
    }

    async fn notify(&mut self, method: &str, params: Value) -> Result<()> {
        self.write(&json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        }))
        .await
    }

    async fn request(&mut self, method: &str, params: Value, wait: Duration) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        self.write(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))
        .await?;
        let target = json!(id);
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                bail!("MCP server {} timed out during {method}", self.server_name);
            }
            let mut line = String::new();
            let read = timeout(remaining, self.stdout.read_line(&mut line))
                .await
                .with_context(|| {
                    format!("MCP server {} timed out during {method}", self.server_name)
                })?;
            let bytes = read.context("reading from the MCP server")?;
            if bytes == 0 {
                bail!("MCP server {} closed its output", self.server_name);
            }
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let message: Value = match serde_json::from_str(line) {
                Ok(message) => message,
                Err(_) => continue,
            };
            if message.get("method").is_some() {
                if let Some(request_id) = message.get("id") {
                    let _ = self
                        .write(&json!({
                            "jsonrpc": "2.0",
                            "id": request_id,
                            "error": {"code": -32601, "message": "StudyBug does not serve MCP requests"}
                        }))
                        .await;
                }
                continue;
            }
            if message.get("id") == Some(&target) {
                if let Some(error) = message.get("error") {
                    bail!(
                        "MCP server {} rejected {method}: {}",
                        self.server_name,
                        error
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown error")
                    );
                }
                return Ok(message.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }

    async fn write(&mut self, message: &Value) -> Result<()> {
        let mut encoded = serde_json::to_vec(message)?;
        encoded.push(b'\n');
        self.stdin
            .write_all(&encoded)
            .await
            .with_context(|| format!("writing to MCP server {}", self.server_name))?;
        self.stdin.flush().await?;
        Ok(())
    }
}

#[derive(Default)]
pub struct McpToolbox {
    sessions: Vec<McpSession>,
    name_map: BTreeMap<String, (usize, String)>,
    tool_defs: Vec<ToolDef>,
    pub warnings: Vec<String>,
}

impl McpToolbox {
    pub async fn connect(configs: &[McpServerConfig]) -> Self {
        let mut toolbox = Self::default();
        for config in configs {
            match McpSession::connect(config).await {
                Ok(session) => toolbox.sessions.push(session),
                Err(error) => toolbox.warnings.push(format!("{error:#}")),
            }
        }
        toolbox.refresh_tools();
        toolbox
    }

    fn refresh_tools(&mut self) {
        let mut names = BTreeMap::new();
        let mut defs = Vec::new();
        let mut used = std::collections::BTreeSet::new();
        for (index, session) in self.sessions.iter().enumerate() {
            for tool in &session.tools {
                let mut name = tool.exposed_name.clone();
                let mut suffix = 2;
                while used.contains(&name) {
                    name = format!("{}_{suffix}", tool.exposed_name);
                    suffix += 1;
                }
                used.insert(name.clone());
                defs.push(ToolDef {
                    name: name.clone(),
                    description: tool.description.clone(),
                    parameters: tool.parameters.clone(),
                });
                names.insert(name, (index, tool.original_name.clone()));
            }
        }
        self.name_map = names;
        self.tool_defs = defs;
    }

    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }

    pub fn tools(&self) -> Vec<ToolDef> {
        self.tool_defs.clone()
    }

    pub async fn call(&mut self, exposed_name: &str, arguments: Value) -> Result<String> {
        let (index, original) = self
            .name_map
            .get(exposed_name)
            .cloned()
            .with_context(|| format!("unknown MCP tool {exposed_name}"))?;
        let session = self
            .sessions
            .get_mut(index)
            .context("MCP server is no longer available")?;
        session.call(&original, arguments).await
    }
}

fn sanitize_name(value: &str) -> String {
    let mut out: String = value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' || character == '-' {
                character
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() {
        "server".clone_into(&mut out);
    }
    out.truncate(64);
    out
}

fn content_to_text(content: Option<&Value>) -> String {
    let Some(parts) = content.and_then(Value::as_array) else {
        return String::new();
    };
    let mut out = String::new();
    for part in parts {
        if let Some(text) = part.get("text").and_then(Value::as_str) {
            out.push_str(text);
            out.push('\n');
        } else if let Some(uri) = part.get("uri").and_then(Value::as_str) {
            out.push_format(format_args!("[resource {uri}]\n"));
        } else if let Some(blob) = part.get("data").and_then(Value::as_str) {
            out.push_format(format_args!("[binary data, {} chars]\n", blob.len()));
        }
    }
    out.trim().to_owned()
}

fn truncate(value: &str, limit: usize) -> String {
    if value.chars().count() <= limit {
        return value.to_owned();
    }
    let mut out: String = value.chars().take(limit).collect();
    out.push_str("\n[truncated]");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_tool_names() {
        assert_eq!(sanitize_name("tinyfish/web.search"), "tinyfish_web_search");
        assert_eq!(sanitize_name(""), "server");
    }

    #[tokio::test]
    async fn speaks_mcp_over_stdio_with_a_mock_server() {
        let fixture =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mock_mcp.py");
        if !fixture.exists() {
            return;
        }
        if std::process::Command::new("python3")
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_err()
        {
            return;
        }
        let config = McpServerConfig {
            name: "mock".to_owned(),
            command: "python3".to_owned(),
            args: vec![fixture.display().to_string()],
            ..McpServerConfig::default()
        };
        let mut toolbox = McpToolbox::connect(&[config]).await;
        assert!(
            toolbox.warnings.is_empty(),
            "warnings: {:?}",
            toolbox.warnings
        );
        let tools = toolbox.tools();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "mcp_mock_echo");
        let result = toolbox
            .call("mcp_mock_echo", json!({"text": "hello"}))
            .await
            .unwrap();
        assert!(result.contains("echo: hello"));
    }
}
