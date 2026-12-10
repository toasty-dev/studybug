use std::sync::Arc;
use studybug::agents::{
    FeedbackRequest, FollowupRequest, LearnerContext, LlmTutor, MeasureRequest, PlanRequest,
    PracticeRequest, ReasoningRequest, RepairRequest, ResearchRequest, SubjectRequest, Tutor,
};
use studybug::config::{ApiKind, McpServerConfig, ResolvedProvider};
use studybug::llm::LlmClient;
use studybug::model::{AnswerStats, QuestionRecord, Stage, now_iso};

/// Run with a real key:
/// `STUDYBUG_LIVE=1 STUDYBUG_API_KEY="$(head -n1 ~/opencode-go-key)" \
///  cargo test --test live_agents -- --ignored --nocapture`
#[tokio::test]
#[ignore = "requires a live provider key and a running PrismSearch server"]
async fn live_measure_and_research_use_the_model_and_mcp() {
    if std::env::var("STUDYBUG_LIVE").ok().as_deref() != Some("1") {
        return;
    }
    let key = std::env::var("STUDYBUG_API_KEY").expect("set STUDYBUG_API_KEY");
    let base_url = std::env::var("STUDYBUG_BASE_URL")
        .unwrap_or_else(|_| "https://opencode.ai/inference/go/anthropic".to_owned());
    let model =
        std::env::var("STUDYBUG_MODEL").unwrap_or_else(|_| "deepseek-v4.1-flash".to_owned());
    let mcp_command = std::env::var("STUDYBUG_MCP_COMMAND")
        .unwrap_or_else(|_| "/home/haze/.local/bin/prismsearch-mcp".to_owned());
    let provider = ResolvedProvider {
        name: "opencode".to_owned(),
        kind: ApiKind::Anthropic,
        base_url,
        model,
        api_key: Some(key),
        thinking: false,
        effort: String::new(),
        headers: std::collections::BTreeMap::default(),
    };
    let client = Arc::new(LlmClient::new(provider).unwrap());
    let tutor = LlmTutor::new(
        client,
        vec![McpServerConfig {
            name: "prismsearch".to_owned(),
            command: mcp_command,
            env: std::collections::BTreeMap::from([(
                "PRISMSEARCH_PORT".to_owned(),
                "8080".to_owned(),
            )]),
            ..McpServerConfig::default()
        }],
    );
    let context = LearnerContext {
        subject: "Rust terminal interfaces".to_owned(),
        goal: "Understand how ratatui renders a frame and where layout constraints apply"
            .to_owned(),
        reasoning: String::new(),
        imported: None,
    };

    let choice = tutor
        .choose_subject(SubjectRequest {
            goal: context.goal.clone(),
            imported: None,
            existing_subjects: vec!["Physics".to_owned(), "Rust Programming".to_owned()],
        })
        .await
        .expect("live subject choice");
    println!("subject choice: {} ({})", choice.subject, choice.reason);
    assert_ne!(choice.subject.trim(), "");

    let measure = tutor
        .measure(MeasureRequest {
            context: context.clone(),
        })
        .await
        .expect("live measure");
    println!("concepts: {:?}", measure.concepts);
    println!(
        "questions: {:?}",
        measure
            .questions
            .iter()
            .map(|question| question.prompt.as_str())
            .collect::<Vec<_>>()
    );
    assert_ne!(measure.concepts.len(), 0);
    assert!(
        measure
            .questions
            .iter()
            .all(|question| question.options.len() == 4)
    );

    let summary = measure
        .concepts
        .iter()
        .map(|concept| format!("- {}: {}", concept.name, concept.why))
        .collect::<Vec<_>>()
        .join("\n");
    let research = tutor
        .research(ResearchRequest {
            context,
            measure_summary: summary.clone(),
        })
        .await
        .expect("live research");
    println!("summary: {}", research.summary);
    println!("notes: {:?}", research.notes);
    println!("resources: {:?}", research.resources);
    assert_ne!(research.summary.trim(), "");
    assert!(
        research
            .notes
            .iter()
            .any(|note| note.contains("web_search")),
        "the model did not use the PrismSearch MCP tool: {:?}",
        research.notes
    );

    let plan = tutor
        .plan(PlanRequest {
            context: LearnerContext {
                subject: "Rust terminal interfaces".to_owned(),
                goal: "Understand how ratatui renders a frame and where layout constraints apply"
                    .to_owned(),
                reasoning: String::new(),
                imported: None,
            },
            measure_summary: summary.clone(),
            research: research.clone(),
        })
        .await
        .expect("live plan");
    println!("plan title: {}", plan.title);
    println!(
        "steps: {:?}",
        plan.steps
            .iter()
            .map(|step| step.concept.as_str())
            .collect::<Vec<_>>()
    );
    assert_ne!(plan.steps.len(), 0);
    assert!(plan.steps.iter().all(|step| step.check.options.len() == 4));

    let practice = tutor
        .practice_pool(PracticeRequest {
            context: LearnerContext {
                subject: "Rust terminal interfaces".to_owned(),
                goal: "Understand how ratatui renders a frame and where layout constraints apply"
                    .to_owned(),
                reasoning: String::new(),
                imported: None,
            },
            plan_summary: format!("{}: {}", plan.title, plan.summary),
            focus: plan.practice_focus.clone(),
        })
        .await
        .expect("live practice");
    println!(
        "practice problems: {:?}",
        practice
            .problems
            .iter()
            .map(|problem| problem.prompt.as_str())
            .collect::<Vec<_>>()
    );
    assert_ne!(practice.problems.len(), 0);
    assert!(
        practice
            .problems
            .iter()
            .all(|problem| problem.options.len() == 4)
    );

    let step = &plan.steps[0];
    let repair = tutor
        .repair(RepairRequest {
            context: LearnerContext {
                subject: "Rust terminal interfaces".to_owned(),
                goal: "Understand how ratatui renders a frame and where layout constraints apply"
                    .to_owned(),
                reasoning: String::new(),
                imported: None,
            },
            concept: step.concept.clone(),
            objective: step.objective.clone(),
            explanation: step.explanation.clone(),
            prompt: step.check.prompt.clone(),
            options: step.check.options.clone(),
            correct_index: step.check.correct_index,
            chosen_index: (step.check.correct_index + 1) % 4,
            confidence: 55,
            thinking: "I treated the area as if it were chosen by the widget.".to_owned(),
            attempt: 1,
        })
        .await
        .expect("live repair");
    println!("repair diagnosis: {}", repair.diagnosis);
    assert_eq!(repair.check.options.len(), 4);
    assert_ne!(repair.explanation.trim(), "");

    let problem = &practice.problems[0];
    let feedback = tutor
        .practice_feedback(FeedbackRequest {
            context: LearnerContext {
                subject: "Rust terminal interfaces".to_owned(),
                goal: "Understand how ratatui renders a frame and where layout constraints apply"
                    .to_owned(),
                reasoning: String::new(),
                imported: None,
            },
            concept: problem.concept.clone(),
            prompt: problem.prompt.clone(),
            options: problem.options.clone(),
            correct_index: problem.correct_index,
            chosen_index: (problem.correct_index + 1) % 4,
            explanation: problem.explanation.clone(),
            confidence: 45,
            thinking: "I guessed the parent rect.".to_owned(),
            hints_used: 1,
        })
        .await
        .expect("live practice feedback");
    println!("feedback: {}", feedback.feedback);
    assert_ne!(feedback.feedback.trim(), "");

    let followup = tutor
        .practice_followup(FollowupRequest {
            context: LearnerContext {
                subject: "Rust terminal interfaces".to_owned(),
                goal: "Understand how ratatui renders a frame and where layout constraints apply"
                    .to_owned(),
                reasoning: String::new(),
                imported: None,
            },
            concept: problem.concept.clone(),
            prompt: problem.prompt.clone(),
            chosen_text: problem
                .chosen_text((problem.correct_index + 1) % 4)
                .to_owned(),
            correct_text: problem.correct_text().to_owned(),
            feedback: feedback.feedback.clone(),
            thinking: "I guessed the parent rect.".to_owned(),
        })
        .await
        .expect("live practice follow-up");
    assert_eq!(followup.options.len(), 4);

    let record = QuestionRecord {
        id: "001".to_owned(),
        stage: Stage::Measure,
        concept: measure.concepts[0].name.clone(),
        prompt: measure.questions[0].prompt.clone(),
        options: measure.questions[0].options.clone(),
        correct_index: measure.questions[0].correct_index,
        chosen_index: measure.questions[0].correct_index,
        correct: true,
        confidence: 70,
        thinking: "I checked the buffer bounds first.".to_owned(),
        explanation: measure.questions[0].explanation.clone(),
        feedback: String::new(),
        hints_used: 0,
        created: now_iso(),
    };
    let stats = AnswerStats::from_records(std::slice::from_ref(&record));
    let reasoning = tutor
        .reason(ReasoningRequest {
            answers: vec![record],
            prior_notes: String::new(),
            subject: "Rust terminal interfaces".to_owned(),
            goal: "Understand how ratatui renders a frame and where layout constraints apply"
                .to_owned(),
            stats,
        })
        .await
        .expect("live reasoning");
    println!("learner notes: {}", reasoning.updated_notes_markdown);
    assert_ne!(reasoning.updated_notes_markdown.trim(), "");
}
