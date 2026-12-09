use crate::config::ResolvedProvider;
use anyhow::{Context, Result, bail};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::time::Duration;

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
}

impl std::fmt::Debug for LlmClient {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LlmClient")
            .field("provider", &self.provider.name)
            .field("model", &self.provider.model)
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

impl LlmClient {
    pub fn new(provider: ResolvedProvider) -> Result<Self> {
        if provider.base_url.trim().is_empty() || provider.model.trim().is_empty() {
            bail!("the model provider is not configured");
        }
        let endpoint = chat_endpoint(&provider.base_url);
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
        let mut body = json!({
            "model": self.provider.model,
            "messages": messages,
            "temperature": temperature,
            "max_tokens": max_tokens,
            "stream": false,
        });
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
        parse_api_response(&text)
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
    let content = message.get("content").map_or_default(content_to_text);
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
