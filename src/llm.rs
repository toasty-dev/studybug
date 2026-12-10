use crate::config::{ApiKind, ResolvedProvider};
use anyhow::{Context, Result, bail};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

#[derive(Clone, Debug)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

#[derive(Clone, Debug, Default)]
pub struct ChatOutcome {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
}

pub trait Validate {
    fn validate(&self) -> Result<()>;
}

#[derive(Clone)]
pub struct LlmClient {
    http: reqwest::Client,
    provider: ResolvedProvider,
    endpoint: String,
    session_id: String,
}

impl std::fmt::Debug for LlmClient {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LlmClient")
            .field("provider", &self.provider.name)
            .field("model", &self.provider.model)
            .field("kind", &self.provider.kind)
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

impl LlmClient {
    pub fn new(provider: ResolvedProvider) -> Result<Self> {
        if provider.base_url.trim().is_empty() || provider.model.trim().is_empty() {
            bail!("the model provider is not configured");
        }
        let endpoint = match provider.kind {
            ApiKind::Openai => chat_endpoint(&provider.base_url),
            ApiKind::Anthropic => anthropic_endpoint(&provider.base_url),
        };
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(180))
            .connect_timeout(Duration::from_secs(20))
            .user_agent("studybug/0.1")
            .build()
            .context("building the HTTP client")?;
        Ok(Self {
            http,
            provider,
            endpoint,
            session_id: new_session_id(),
        })
    }

    pub fn provider_name(&self) -> &str {
        &self.provider.name
    }

    pub fn model(&self) -> &str {
        &self.provider.model
    }

    pub async fn chat(
        &self,
        messages: &[Value],
        tools: &[ToolDef],
        max_tokens: u32,
        temperature: f64,
    ) -> Result<ChatOutcome> {
        match self.provider.kind {
            ApiKind::Openai => {
                self.chat_openai(messages, tools, max_tokens, temperature)
                    .await
            }
            ApiKind::Anthropic => {
                self.chat_anthropic(messages, tools, max_tokens, temperature)
                    .await
            }
        }
    }

    async fn chat_openai(
        &self,
        messages: &[Value],
        tools: &[ToolDef],
        max_tokens: u32,
        temperature: f64,
    ) -> Result<ChatOutcome> {
        let mut body = json!({
            "model": self.provider.model,
            "messages": messages,
            "temperature": temperature,
            "max_tokens": max_tokens,
            "stream": false,
        });
        if !self.provider.effort.trim().is_empty() && self.provider.effort != "auto" {
            body["reasoning_effort"] = json!(self.provider.effort);
        }
        if !tools.is_empty() {
            let tool_values: Vec<Value> = tools
                .iter()
                .map(|tool| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": tool.name,
                            "description": tool.description,
                            "parameters": tool.parameters,
                        }
                    })
                })
                .collect();
            body["tools"] = Value::Array(tool_values);
            body["tool_choice"] = json!("auto");
        }
        let mut request = self.http.post(&self.endpoint).json(&body);
        if let Some(key) = self
            .provider
            .api_key
            .as_deref()
            .filter(|key| !key.is_empty())
        {
            request = request.bearer_auth(key);
        }
        for (name, value) in &self.provider.headers {
            request = request.header(name, value);
        }
        self.send(request, parse_api_response).await
    }

    async fn chat_anthropic(
        &self,
        messages: &[Value],
        tools: &[ToolDef],
        max_tokens: u32,
        temperature: f64,
    ) -> Result<ChatOutcome> {
        let mut body = anthropic_body(
            &self.provider.model,
            messages,
            tools,
            max_tokens,
            temperature,
        );
        if !self.provider.thinking {
            body["thinking"] = json!({"type": "disabled"});
        }
        if !self.provider.effort.trim().is_empty() && self.provider.effort != "auto" {
            body["output_config"] = json!({"effort": self.provider.effort});
        }
        let mut request = self.http.post(&self.endpoint).json(&body);
        if let Some(key) = self
            .provider
            .api_key
            .as_deref()
            .filter(|key| !key.is_empty())
        {
            request = request
                .bearer_auth(key)
                .header("x-api-key", key)
                .header("anthropic-version", "2023-06-01")
                .header("x-opencode-session", &self.session_id);
        } else {
            request = request.header("anthropic-version", "2023-06-01");
        }
        for (name, value) in &self.provider.headers {
            request = request.header(name, value);
        }
        self.send(request, parse_anthropic_response).await
    }

    async fn send(
        &self,
        request: reqwest::RequestBuilder,
        parse: fn(&str) -> Result<ChatOutcome>,
    ) -> Result<ChatOutcome> {
        let response = request
            .send()
            .await
            .with_context(|| format!("contacting provider {}", self.provider.name))?;
        let status = response.status();
        let text = response
            .text()
            .await
            .context("reading the provider response")?;
        if !status.is_success() {
            let excerpt = text.chars().take(500).collect::<String>();
            bail!(
                "provider {} returned HTTP {}{}",
                self.provider.name,
                status.as_u16(),
                if excerpt.trim().is_empty() {
                    String::new()
                } else {
                    format!(": {excerpt}")
                }
            );
        }
        let outcome = parse(&text);
        if outcome.is_err() && std::env::var("STUDYBUG_DEBUG_HTTP").is_ok() {
            eprintln!(
                "raw provider response: {}",
                text.chars().take(4000).collect::<String>()
            );
        }
        outcome
    }

    pub async fn ping(&self) -> Result<String> {
        let messages = vec![
            json!({"role": "system", "content": "Reply with the single word OK."}),
            json!({"role": "user", "content": "ping"}),
        ];
        let outcome = self.chat(&messages, &[], 256, 0.0).await?;
        if outcome.text.trim().is_empty() {
            bail!("the provider returned an empty reply");
        }
        Ok(outcome.text.trim().to_owned())
    }

    pub async fn ask_json<T: DeserializeOwned>(
        &self,
        system: &str,
        user: &str,
        max_tokens: u32,
        temperature: f64,
        validate: impl Fn(&T) -> Result<()>,
    ) -> Result<T> {
        let mut messages = vec![
            json!({"role": "system", "content": system}),
            json!({"role": "user", "content": user}),
        ];
        let mut last_error = String::new();
        for attempt in 0..2 {
            let outcome = self.chat(&messages, &[], max_tokens, temperature).await?;
            let error = if !outcome.tool_calls.is_empty() {
                Some("the model requested tools when none were available".to_owned())
            } else if outcome.text.trim().is_empty() {
                Some("the model returned an empty reply".to_owned())
            } else {
                match parse_json_response::<T>(&outcome.text) {
                    Ok(value) => match validate(&value) {
                        Ok(()) => return Ok(value),
                        Err(error) => Some(format!("{error:#}")),
                    },
                    Err(error) => Some(format!("{error:#}")),
                }
            };
            let Some(error) = error else {
                continue;
            };
            last_error = error;
            if attempt == 0 {
                if !outcome.text.trim().is_empty() {
                    messages.push(json!({"role": "assistant", "content": outcome.text}));
                }
                messages.push(json!({
                    "role": "user",
                    "content": format!(
                        "That reply could not be used: {last_error}\nReturn only a corrected JSON value that matches the requested schema. No prose, no markdown fences."
                    )
                }));
            }
        }
        bail!("the model did not return valid structured data: {last_error}")
    }

    pub async fn ask_json_checked<T: DeserializeOwned + Validate>(
        &self,
        system: &str,
        user: &str,
        max_tokens: u32,
        temperature: f64,
    ) -> Result<T> {
        self.ask_json(system, user, max_tokens, temperature, |value: &T| {
            value.validate()
        })
        .await
    }
}

fn new_session_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    format!(
        "studybug-{now}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

pub fn anthropic_endpoint(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.ends_with("/v1/messages") || trimmed.ends_with("/messages") {
        trimmed.to_owned()
    } else if trimmed.ends_with("/v1") {
        format!("{trimmed}/messages")
    } else {
        format!("{trimmed}/v1/messages")
    }
}

fn anthropic_body(
    model: &str,
    messages: &[Value],
    tools: &[ToolDef],
    max_tokens: u32,
    temperature: f64,
) -> Value {
    let mut system = String::new();
    let mut converted: Vec<Value> = Vec::new();
    let mut pending_tool_results: Vec<Value> = Vec::new();

    let flush_tools = |converted: &mut Vec<Value>, pending: &mut Vec<Value>| {
        if !pending.is_empty() {
            push_anthropic_message(converted, "user", Value::Array(std::mem::take(pending)));
        }
    };

    for message in messages {
        let role = message.get("role").and_then(Value::as_str).unwrap_or("");
        match role {
            "system" => {
                let text = content_to_text(message.get("content").unwrap_or(&Value::Null));
                if !text.trim().is_empty() {
                    if !system.is_empty() {
                        system.push_str("\n\n");
                    }
                    system.push_str(text.trim());
                }
            }
            "user" | "assistant" => {
                flush_tools(&mut converted, &mut pending_tool_results);
                let mut blocks = Vec::new();
                let content = message.get("content").unwrap_or(&Value::Null);
                let text = content_to_text(content);
                if !text.trim().is_empty() {
                    blocks.push(json!({"type": "text", "text": text}));
                }
                if role == "assistant"
                    && let Some(calls) = message.get("tool_calls").and_then(Value::as_array)
                {
                    for call in calls {
                        let id = call.get("id").and_then(Value::as_str).unwrap_or_default();
                        let function = call.get("function").unwrap_or(&Value::Null);
                        let name = function
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        if id.is_empty() || name.is_empty() {
                            continue;
                        }
                        let input = function
                            .get("arguments")
                            .and_then(Value::as_str)
                            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                            .filter(Value::is_object)
                            .unwrap_or_else(|| json!({}));
                        blocks.push(json!({
                            "type": "tool_use",
                            "id": id,
                            "name": name,
                            "input": input,
                        }));
                    }
                }
                if !blocks.is_empty() {
                    push_anthropic_message(converted.as_mut(), role, Value::Array(blocks));
                }
            }
            "tool" => {
                let id = message
                    .get("tool_call_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if id.is_empty() {
                    continue;
                }
                let text = content_to_text(message.get("content").unwrap_or(&Value::Null));
                pending_tool_results.push(json!({
                    "type": "tool_result",
                    "tool_use_id": id,
                    "content": text,
                }));
            }
            _ => {}
        }
    }
    flush_tools(&mut converted, &mut pending_tool_results);

    let mut body = json!({
        "model": model,
        "max_tokens": max_tokens,
        "temperature": temperature,
        "messages": converted,
    });
    if !system.is_empty() {
        body["system"] = Value::String(system);
    }
    if !tools.is_empty() {
        let tool_values: Vec<Value> = tools
            .iter()
            .map(|tool| {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "input_schema": tool.parameters,
                })
            })
            .collect();
        body["tools"] = Value::Array(tool_values);
    }
    body
}

fn push_anthropic_message(converted: &mut Vec<Value>, role: &str, content: Value) {
    let blocks = match content {
        Value::Array(blocks) => blocks,
        Value::String(text) => vec![json!({"type": "text", "text": text})],
        other => vec![other],
    };
    if let Some(last) = converted.last_mut()
        && last.get("role").and_then(Value::as_str) == Some(role)
    {
        let existing = last.get_mut("content").and_then(Value::as_array_mut);
        if let Some(existing) = existing {
            existing.extend(blocks);
            return;
        }
    }
    converted.push(json!({"role": role, "content": blocks}));
}

pub fn chat_endpoint(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.ends_with("/chat/completions") {
        trimmed.to_owned()
    } else {
        format!("{trimmed}/chat/completions")
    }
}

pub fn parse_json_response<T: DeserializeOwned>(text: &str) -> Result<T> {
    let json_text = extract_json(text)?;
    serde_json::from_str(&json_text).context("parsing the JSON returned by the model")
}

pub fn extract_json(text: &str) -> Result<String> {
    let trimmed = text.trim();
    let stripped = strip_code_fence(trimmed);
    if serde_json::from_str::<Value>(stripped).is_ok() {
        return Ok(stripped.to_owned());
    }
    for (start, character) in stripped.char_indices() {
        if character != '{' && character != '[' {
            continue;
        }
        if let Some(end) = balanced_end(stripped, start)
            && let Some(candidate) = stripped.get(start..=end)
            && serde_json::from_str::<Value>(candidate).is_ok()
        {
            return Ok(candidate.to_owned());
        }
    }
    bail!("no valid JSON object or array found in the reply")
}

fn strip_code_fence(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("```") else {
        return text;
    };
    let rest = rest.strip_prefix("json").unwrap_or(rest);
    let rest = rest.trim_start_matches(['\r', '\n']);
    rest.strip_suffix("```").map_or(rest, str::trim_end)
}

fn balanced_end(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let opening = *bytes.get(start)?;
    let closing = if opening == b'{' { b'}' } else { b']' };
    let mut depth = 0_usize;
    let mut in_string = false;
    let mut escaped = false;
    for (offset, byte) in bytes.iter().enumerate().skip(start) {
        if in_string {
            if escaped {
                escaped = false;
            } else if *byte == b'\\' {
                escaped = true;
            } else if *byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match *byte {
            b'"' => in_string = true,
            value if value == opening => depth += 1,
            value if value == closing => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(offset);
                }
            }
            _ => {}
        }
    }
    None
}

pub fn parse_anthropic_response(text: &str) -> Result<ChatOutcome> {
    let value: Value = serde_json::from_str(text).context("the provider returned invalid JSON")?;
    if let Some(error) = value.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown provider error");
        bail!("provider error: {message}");
    }
    let blocks = value
        .get("content")
        .and_then(Value::as_array)
        .context("the provider response has no content blocks")?;
    let mut text = String::new();
    let mut tool_calls = Vec::new();
    for block in blocks {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(part) = block.get("text").and_then(Value::as_str) {
                    text.push_str(part);
                }
            }
            Some("tool_use") => {
                let id = block
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let name = block
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let arguments = block.get("input").cloned().unwrap_or_else(|| json!({}));
                if !name.is_empty() {
                    tool_calls.push(ToolCall {
                        id,
                        name,
                        arguments,
                    });
                }
            }
            _ => {}
        }
    }
    if text.trim().is_empty() && tool_calls.is_empty() {
        if value.get("stop_reason").and_then(Value::as_str) == Some("max_tokens") {
            bail!(
                "the model used its entire output budget on reasoning before answering; raise max_tokens"
            );
        }
        bail!("the provider returned neither text nor tool calls");
    }
    Ok(ChatOutcome { text, tool_calls })
}

pub fn parse_api_response(text: &str) -> Result<ChatOutcome> {
    let value: Value = serde_json::from_str(text).context("the provider returned invalid JSON")?;
    if let Some(error) = value.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown provider error");
        bail!("provider error: {message}");
    }
    if let Some(models) = value.get("data").and_then(Value::as_array)
        && value.get("choices").is_none()
    {
        bail!(
            "the endpoint returned a model list, not a chat completion ({} models)",
            models.len()
        );
    }
    let message = value
        .pointer("/choices/0/message")
        .context("the provider response has no message")?;
    let content = message
        .get("content")
        .map_or_else(String::new, content_to_text);
    let mut tool_calls = Vec::new();
    if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
        for call in calls {
            let id = call
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let function = call.get("function").unwrap_or(&Value::Null);
            let name = function
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let arguments = function
                .get("arguments")
                .and_then(Value::as_str)
                .map_or_else(
                    || json!({}),
                    |raw| serde_json::from_str(raw).unwrap_or_else(|_| json!({"__raw": raw})),
                );
            if !name.is_empty() {
                tool_calls.push(ToolCall {
                    id,
                    name,
                    arguments,
                });
            }
        }
    }
    if content.trim().is_empty() && tool_calls.is_empty() {
        bail!("the provider returned neither text nor tool calls");
    }
    Ok(ChatOutcome {
        text: content,
        tool_calls,
    })
}

fn content_to_text(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        return text.to_owned();
    }
    if let Some(parts) = content.as_array() {
        return parts
            .iter()
            .filter_map(|part| {
                part.get("text")
                    .and_then(Value::as_str)
                    .or_else(|| part.as_str())
            })
            .collect::<Vec<_>>()
            .join("");
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_json_from_fences_and_prose() {
        let fenced = "```json\n{\"answer\": 42}\n```";
        assert_eq!(extract_json(fenced).unwrap(), "{\"answer\": 42}");
        let prose = "Here is the plan:\n{\"steps\": [{\"text\": \"a } brace\"}]} done";
        assert_eq!(
            extract_json(prose).unwrap(),
            "{\"steps\": [{\"text\": \"a } brace\"}]}"
        );
    }

    #[test]
    fn rejects_text_without_json() {
        assert!(extract_json("no object here").is_err());
    }

    #[test]
    fn joins_chat_endpoint() {
        assert_eq!(
            chat_endpoint("https://api.example.com/v1/"),
            "https://api.example.com/v1/chat/completions"
        );
        assert_eq!(
            chat_endpoint("https://api.example.com/v1/chat/completions"),
            "https://api.example.com/v1/chat/completions"
        );
    }

    #[test]
    fn joins_anthropic_endpoint() {
        assert_eq!(
            anthropic_endpoint("https://opencode.ai/inference/go/anthropic"),
            "https://opencode.ai/inference/go/anthropic/v1/messages"
        );
        assert_eq!(
            anthropic_endpoint("https://api.anthropic.com/v1"),
            "https://api.anthropic.com/v1/messages"
        );
        assert_eq!(
            anthropic_endpoint("https://api.anthropic.com/v1/messages"),
            "https://api.anthropic.com/v1/messages"
        );
    }

    #[test]
    fn converts_tool_history_to_anthropic_blocks() {
        let messages = vec![
            json!({"role": "system", "content": "Be precise."}),
            json!({"role": "user", "content": "Search."}),
            json!({
                "role": "assistant",
                "content": Value::Null,
                "tool_calls": [{
                    "id": "call_1",
                    "type": "function",
                    "function": {"name": "web_search", "arguments": "{\"query\":\"ratatui\"}"}
                }]
            }),
            json!({"role": "tool", "tool_call_id": "call_1", "content": "result text"}),
        ];
        let tools = vec![ToolDef {
            name: "web_search".to_owned(),
            description: "Search.".to_owned(),
            parameters: json!({"type": "object", "properties": {"query": {"type": "string"}}}),
        }];
        let body = anthropic_body("model", &messages, &tools, 100, 0.2);
        assert_eq!(body["system"], "Be precise.");
        assert_eq!(body["tools"][0]["input_schema"]["type"], "object");
        let converted = body["messages"].as_array().unwrap();
        assert_eq!(converted[0]["role"], "user");
        assert_eq!(converted[1]["content"][0]["type"], "tool_use");
        assert_eq!(converted[1]["content"][0]["input"]["query"], "ratatui");
        assert_eq!(converted[2]["content"][0]["type"], "tool_result");
        assert_eq!(converted[2]["content"][0]["tool_use_id"], "call_1");
    }

    #[test]
    fn parses_anthropic_text_and_tool_use() {
        let response = json!({
            "type": "message",
            "content": [
                {"type": "thinking", "thinking": "internal", "signature": ""},
                {"type": "text", "text": "checking"},
                {"type": "tool_use", "id": "tool_1", "name": "web_search", "input": {"query": "limits"}}
            ]
        })
        .to_string();
        let outcome = parse_anthropic_response(&response).unwrap();
        assert_eq!(outcome.text, "checking");
        assert_eq!(outcome.tool_calls[0].name, "web_search");
        assert_eq!(outcome.tool_calls[0].arguments["query"], "limits");
    }

    #[test]
    fn parses_tool_calls_and_array_content() {
        let response = json!({
            "choices": [{
                "message": {
                    "content": [{"type": "text", "text": "checking"}],
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": {"name": "search", "arguments": "{\"query\":\"limits\"}"}
                    }]
                }
            }]
        })
        .to_string();
        let outcome = parse_api_response(&response).unwrap();
        assert_eq!(outcome.text, "checking");
        assert_eq!(outcome.tool_calls[0].name, "search");
        assert_eq!(outcome.tool_calls[0].arguments["query"], "limits");
    }
}
