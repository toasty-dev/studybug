use crate::llm::ToolDef;
use anyhow::{Context, Result, bail};
use serde_json::json;
use std::net::IpAddr;
use std::time::Duration;

const MAX_BYTES: usize = 400_000;
const MAX_CHARS: usize = 20_000;

pub fn fetch_url_tool() -> ToolDef {
    ToolDef {
        name: "fetch_url".to_owned(),
        description: "Fetch a public web page and return its readable text. Use it only for URLs you already have reason to trust.".to_owned(),
        parameters: json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "An absolute http or https URL"
                }
            },
            "required": ["url"]
        }),
    }
}

pub async fn fetch_url(url: &str) -> Result<String> {
    let parsed = reqwest::Url::parse(url).with_context(|| format!("invalid URL: {url}"))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        bail!("only http and https URLs can be fetched");
    }
    if let Some(host) = parsed.host_str()
        && is_private_host(host)
    {
        bail!("refusing to fetch a local or private address");
    }
    // shortcut: hostnames that resolve to a private IP are not rechecked, upgrade with a pinned resolver if this tool is ever exposed remotely.
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(25))
        .user_agent("studybug/0.1 (+research reader)")
        .build()?;
    let response = client
        .get(parsed)
        .send()
        .await
        .with_context(|| format!("fetching {url}"))?;
    let status = response.status();
    if !status.is_success() {
        bail!("fetching {url} returned HTTP {}", status.as_u16());
    }
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_lowercase();
    if !content_type.contains("text")
        && !content_type.contains("html")
        && !content_type.contains("json")
        && !content_type.contains("xml")
    {
        bail!("fetching {url} returned unsupported content: {content_type}");
    }
    let bytes = response
        .bytes()
        .await
        .with_context(|| format!("reading {url}"))?;
    let slice = &bytes[..bytes.len().min(MAX_BYTES)];
    let text = String::from_utf8_lossy(slice);
    let readable = if content_type.contains("html") || content_type.contains("xml") {
        strip_html(&text)
    } else {
        text.to_string()
    };
    let readable = readable.trim();
    if readable.is_empty() {
        bail!("fetching {url} returned no readable text");
    }
    Ok(format!(
        "Source: {url}\n\n{}",
        truncate(readable, MAX_CHARS)
    ))
}

fn is_private_host(host: &str) -> bool {
    let host = host.trim_matches(['[', ']']).to_lowercase();
    let has_extension = |suffix: &str| {
        std::path::Path::new(&host)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case(suffix))
    };
    if host == "localhost" || has_extension("local") || has_extension("internal") {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(address)) => {
            address.is_private()
                || address.is_loopback()
                || address.is_link_local()
                || address.is_unspecified()
                || address.is_broadcast()
        }
        Ok(IpAddr::V6(address)) => {
            address.is_loopback()
                || address.is_unspecified()
                || address.is_unique_local()
                || address.is_unicast_link_local()
        }
        Err(_) => false,
    }
}

pub fn strip_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len() / 2);
    let mut in_tag = false;
    let mut lower = String::new();
    let mut tag_name = String::new();
    let mut skipping: Option<&'static str> = None;
    for character in input.chars() {
        if skipping.is_some() {
            lower.push(character.to_ascii_lowercase());
            if lower.ends_with("</script>") || lower.ends_with("</style>") {
                skipping = None;
                lower.clear();
            } else if lower.len() > 32 {
                let keep = lower.len() - 16;
                lower.drain(..keep);
            }
            continue;
        }
        match character {
            '<' => {
                in_tag = true;
                tag_name.clear();
            }
            '>' if in_tag => {
                in_tag = false;
                let name = tag_name.trim().to_lowercase();
                if name.starts_with("script") || name.starts_with("style") {
                    skipping = Some(if name.starts_with("script") {
                        "script"
                    } else {
                        "style"
                    });
                    lower.clear();
                }
                out.push(' ');
            }
            _ if in_tag => {
                if tag_name.len() < 32 {
                    tag_name.push(character);
                }
            }
            _ => out.push(character),
        }
    }
    let decoded = decode_entities(&out);
    collapse_whitespace(&decoded)
}

fn decode_entities(input: &str) -> String {
    input
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&mdash;", "-")
        .replace("&ndash;", "-")
}

fn collapse_whitespace(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut wrote_line = false;
    for line in input.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        if wrote_line {
            out.push('\n');
        }
        out.push_str(&words.join(" "));
        wrote_line = true;
    }
    out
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
    fn strips_tags_scripts_and_entities() {
        let html = "<html><head><style>body{color:red}</style></head><body><h1>Limits &amp; continuity</h1><script>alert('x')</script><p>Read <b>this</b>.</p></body></html>";
        let text = strip_html(html);
        assert!(text.contains("Limits & continuity"));
        assert!(text.contains("Read this"));
        assert!(!text.contains("alert"));
        assert!(!text.contains("color:red"));
    }

    #[test]
    fn blocks_private_hosts() {
        assert!(is_private_host("localhost"));
        assert!(is_private_host("127.0.0.1"));
        assert!(is_private_host("192.168.1.2"));
        assert!(is_private_host("::1"));
        assert!(!is_private_host("example.com"));
    }
}
