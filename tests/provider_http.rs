use std::collections::BTreeMap;
use std::sync::Arc;
use studybug::agents::{LearnerContext, LlmTutor, MeasureRequest, Tutor};
use studybug::config::{ApiKind, ResolvedProvider};
use studybug::llm::LlmClient;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn mock_server(body: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let body = body.clone();
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut chunk = [0_u8; 4096];
                loop {
                    let Ok(read) = socket.read(&mut chunk).await else {
                        return;
                    };
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&chunk[..read]);
                    if request.windows(4).any(|window| window == b"\r\n\r\n") {
                        let text = String::from_utf8_lossy(&request);
                        let content_length = text
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .and_then(|value| value.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if let Some(index) = text.find("\r\n\r\n")
                            && request.len() >= index + 4 + content_length
                        {
                            break;
                        }
                    }
                }
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    format!("http://{address}/v1")
}

#[tokio::test]
async fn anthropic_measure_round_trips_over_http() {
    let plan = serde_json::json!({
        "concepts": [
            {"name": "rectangles", "why": "layout splits rects", "importance": "critical"}
        ],
        "questions": [
            {
                "concept": "rectangles",
                "prompt": "Which columns does a rect at x=2 with width=3 cover?",
                "options": ["2, 3, 4", "2, 3", "3, 4, 5", "2, 3, 4, 5"],
                "correct_index": 0,
                "explanation": "The right edge is exclusive."
            }
        ]
    });
    let body = serde_json::json!({
        "type": "message",
        "content": [{"type": "text", "text": plan.to_string()}],
        "stop_reason": "end_turn"
    })
    .to_string();
    let base_url = mock_server(body).await;
    let provider = ResolvedProvider {
        name: "mock-anthropic".to_owned(),
        kind: ApiKind::Anthropic,
        base_url,
        model: "test-model".to_owned(),
        api_key: Some("test-key".to_owned()),
        thinking: false,
        effort: String::new(),
        headers: BTreeMap::new(),
    };
    let client = Arc::new(LlmClient::new(provider).unwrap());
    let tutor = LlmTutor::new(client, Vec::new());
    let plan = tutor
        .measure(MeasureRequest {
            context: LearnerContext {
                subject: "Terminal UIs".to_owned(),
                goal: "Understand rects".to_owned(),
                reasoning: String::new(),
                imported: None,
            },
        })
        .await
        .unwrap();
    assert_eq!(plan.concepts[0].name, "rectangles");
    assert_eq!(plan.questions[0].options.len(), 4);
}

#[tokio::test]
async fn llm_tutor_measure_round_trips_over_http() {
    let plan = serde_json::json!({
        "concepts": [
            {"name": "vectors", "why": "the lesson needs them", "importance": "critical"}
        ],
        "questions": [
            {
                "concept": "vectors",
                "prompt": "Which quantity behaves like a vector?",
                "options": ["a force", "a temperature", "a mass", "a duration"],
                "correct_index": 0,
                "explanation": "Force has direction and magnitude."
            }
        ]
    });
    let body = serde_json::json!({
        "choices": [{"message": {"content": plan.to_string()}}]
    })
    .to_string();
    let base_url = mock_server(body).await;
    let provider = ResolvedProvider {
        name: "mock".to_owned(),
        kind: ApiKind::Openai,
        base_url,
        model: "test-model".to_owned(),
        api_key: Some("test-key".to_owned()),
        thinking: false,
        effort: String::new(),
        headers: BTreeMap::new(),
    };
    let client = Arc::new(LlmClient::new(provider).unwrap());
    let tutor = LlmTutor::new(client, Vec::new());
    let plan = tutor
        .measure(MeasureRequest {
            context: LearnerContext {
                subject: "Physics".to_owned(),
                goal: "Understand force".to_owned(),
                reasoning: String::new(),
                imported: None,
            },
        })
        .await
        .unwrap();
    assert_eq!(plan.concepts.len(), 1);
    assert_eq!(plan.questions[0].concept, "vectors");
    assert_eq!(plan.questions[0].options.len(), 4);
}
