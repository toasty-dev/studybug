mod app;
mod mascot;
mod render;
mod widgets;

pub use app::{StartOptions, expand_tilde};

use anyhow::{Context, Result};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui_image::picker::{Picker, ProtocolType, cap_parser::QueryStdioOptions};
use std::io::{self, Stdout};
use std::time::Duration;
use tokio::sync::mpsc;

type Tui = Terminal<CrosstermBackend<Stdout>>;

pub async fn run(start: StartOptions) -> Result<()> {
    let paths = crate::config::paths()?;
    let (config, secrets) = crate::config::load_all(&paths)?;
    let mut terminal = init_terminal()?;
    let image_picker = detect_image_picker();
    let result = run_app(&mut terminal, paths, config, secrets, start, image_picker).await;
    let restore = restore_terminal(&mut terminal);
    result.and(restore)
}

async fn run_app(
    terminal: &mut Tui,
    paths: crate::config::Paths,
    config: crate::config::Config,
    secrets: crate::config::Secrets,
    start: StartOptions,
    image_picker: Option<Picker>,
) -> Result<()> {
    let (ui_tx, mut ui_rx) = mpsc::channel::<app::UiEvent>(256);
    let mut application =
        app::App::new(paths, config, secrets, ui_tx.clone(), start, image_picker)?;
    let input_tx = ui_tx.clone();
    std::thread::spawn(move || {
        while let Ok(event) = event::read() {
            if input_tx.blocking_send(app::UiEvent::Input(event)).is_err() {
                break;
            }
        }
    });
    let mut ticker = tokio::time::interval(Duration::from_millis(120));
    loop {
        terminal.draw(|frame| application.render(frame))?;
        if application.quit {
            break;
        }
        tokio::select! {
            event = ui_rx.recv() => {
                if let Some(event) = event {
                    application.handle_ui_event(event);
                } else {
                    break;
                }
            }
            _ = ticker.tick() => application.on_tick(),
        }
    }
    Ok(())
}

fn detect_image_picker() -> Option<Picker> {
    if std::env::var("STUDYBUG_NO_IMAGES").is_ok_and(|value| value == "1") {
        return None;
    }
    let mut options = QueryStdioOptions {
        timeout_ms: 500,
        ..QueryStdioOptions::default()
    };
    options.timeout_ms = 500;
    let mut picker =
        Picker::from_query_stdio_with_options(options).unwrap_or_else(|_| Picker::halfblocks());
    let kitty = std::env::var("KITTY_PID").is_ok()
        || std::env::var("KITTY_WINDOW_ID").is_ok()
        || std::env::var("KITTY_INSTALLATION_DIR").is_ok()
        || std::env::var("TERM_PROGRAM").is_ok_and(|value| value.eq_ignore_ascii_case("ghostty"));
    if kitty && picker.protocol_type() == ProtocolType::Halfblocks {
        picker.set_protocol_type(ProtocolType::Kitty);
    }
    if picker.protocol_type() == ProtocolType::Halfblocks {
        None
    } else {
        Some(picker)
    }
}

fn init_terminal() -> Result<Tui> {
    install_panic_hook();
    enable_raw_mode().context("enabling raw mode")?;
    let mut stdout = io::stdout();
    execute!(
        stdout,
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableBracketedPaste
    )
    .context("entering the alternate screen")?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend).context("creating the terminal")?;
    execute!(terminal.backend_mut(), Clear(ClearType::All)).context("clearing the terminal")?;
    Ok(terminal)
}

fn restore_terminal(terminal: &mut Tui) -> Result<()> {
    disable_raw_mode().context("disabling raw mode")?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture,
        DisableBracketedPaste
    )
    .context("leaving the alternate screen")?;
    terminal.show_cursor().context("showing the cursor")?;
    Ok(())
}

fn install_panic_hook() {
    let original = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableMouseCapture);
        original(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::app::{
        Action, App, Focus, SettingsField, StartOptions, Tab, TreeRow, UiEvent, VisualMode,
    };
    use crate::agents::{
        FeedbackRequest, FollowupRequest, MeasureRequest, PlanRequest, PracticeRequest,
        ProbeRequest, ReasoningRequest, RepairRequest, ResearchRequest, SubjectRequest, Tutor,
    };
    use crate::config::{Config, Paths, ProviderConfig, Secrets};
    use crate::graph::{SubjectGraph, SubjectNode};
    use crate::model::{
        Concept, Importance, LessonPlan, LessonState, LessonSummary, MeasurePlan, Phase,
        QuestionRecord, QuestionSpec, QuestionVisual, ResearchBrief, Stage, SubjectProgress,
        VisualKind, VisualSeries,
    };
    use crate::session::SessionView;
    use async_trait::async_trait;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{
        Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::time::timeout;

    fn fixture_with_events() -> (App, tempfile::TempDir, tokio::sync::mpsc::Receiver<UiEvent>) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            config_dir: dir.path().join("config"),
            config_file: dir.path().join("config/config.toml"),
            secrets_file: dir.path().join("config/secrets.toml"),
        };
        let config = Config {
            workspace: dir.path().join("workspace"),
            ..Config::default()
        };
        let (ui_tx, ui_rx) = tokio::sync::mpsc::channel(64);
        let app = App::new(
            paths,
            config,
            Secrets::default(),
            ui_tx,
            StartOptions::default(),
            None,
        )
        .unwrap();
        (app, dir, ui_rx)
    }

    fn fixture() -> (App, tempfile::TempDir) {
        let (app, dir, _events) = fixture_with_events();
        (app, dir)
    }

    struct MeasureOnlyTutor;

    fn sample_question(prompt: &str) -> QuestionSpec {
        QuestionSpec {
            prompt: prompt.to_owned(),
            options: vec![
                "one".to_owned(),
                "two".to_owned(),
                "three".to_owned(),
                "four".to_owned(),
            ],
            correct_index: 0,
            explanation: "one is correct".to_owned(),
            concept: "vectors".to_owned(),
            hints: Vec::new(),
            formulas: Vec::new(),
            difficulty: 1,
            visual: None,
            visual_svg: String::new(),
            visual_alt: String::new(),
        }
    }

    #[async_trait]
    impl Tutor for MeasureOnlyTutor {
        async fn choose_subject(
            &self,
            _request: SubjectRequest,
        ) -> anyhow::Result<crate::model::SubjectChoice> {
            Ok(crate::model::SubjectChoice {
                subject: "Geometry".to_owned(),
                reason: "test subject".to_owned(),
            })
        }

        async fn measure(&self, _request: MeasureRequest) -> anyhow::Result<MeasurePlan> {
            Ok(MeasurePlan {
                concepts: vec![Concept {
                    name: "vectors".to_owned(),
                    why: "the lesson needs them".to_owned(),
                    importance: Importance::Critical,
                    status: crate::model::ConceptStatus::Unknown,
                    evidence: Vec::new(),
                }],
                questions: vec![sample_question("wired diagnostic question")],
            })
        }

        async fn probe(&self, _request: ProbeRequest) -> anyhow::Result<QuestionSpec> {
            anyhow::bail!("probe is not used in this test")
        }

        async fn research(&self, _request: ResearchRequest) -> anyhow::Result<ResearchBrief> {
            anyhow::bail!("research is not used in this test")
        }

        async fn plan(&self, _request: PlanRequest) -> anyhow::Result<LessonPlan> {
            anyhow::bail!("plan is not used in this test")
        }

        async fn repair(
            &self,
            _request: RepairRequest,
        ) -> anyhow::Result<crate::model::RepairResponse> {
            anyhow::bail!("repair is not used in this test")
        }

        async fn practice_pool(
            &self,
            _request: PracticeRequest,
        ) -> anyhow::Result<crate::model::PracticePool> {
            anyhow::bail!("practice is not used in this test")
        }

        async fn practice_feedback(
            &self,
            _request: FeedbackRequest,
        ) -> anyhow::Result<crate::model::PracticeFeedback> {
            anyhow::bail!("feedback is not used in this test")
        }

        async fn practice_followup(
            &self,
            _request: FollowupRequest,
        ) -> anyhow::Result<QuestionSpec> {
            anyhow::bail!("follow-up is not used in this test")
        }

        async fn reason(
            &self,
            _request: ReasoningRequest,
        ) -> anyhow::Result<crate::model::ReasoningReport> {
            anyhow::bail!("reasoning is not used in this test")
        }
    }

    #[tokio::test]
    async fn starting_a_lesson_wires_the_ui_to_the_session_actor() {
        let (mut app, dir, mut events) = fixture_with_events();
        app.tab = Tab::Study;
        app.tutor = Some(Arc::new(MeasureOnlyTutor));
        app.goal.set_text("Understand vectors");
        let attachment = dir.path().join("notes.md");
        std::fs::write(&attachment, "A source note about vectors.").unwrap();
        app.attachments.push(attachment);
        let _ = screen(&mut app, 120, 40);
        let hit = app
            .hitboxes
            .iter()
            .find(|hit| matches!(hit.action, Action::StartLesson))
            .cloned()
            .expect("start button");
        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: hit.rect.x + 2,
            row: hit.rect.y + 1,
            modifiers: KeyModifiers::NONE,
        };
        app.handle_ui_event(UiEvent::Input(Event::Mouse(mouse)));
        assert!(app.busy);
        loop {
            let event = timeout(Duration::from_secs(5), events.recv())
                .await
                .expect("timed out waiting for the session view")
                .expect("event channel closed");
            app.handle_ui_event(event);
            if app.view.is_some() {
                break;
            }
        }
        let view = app.view.as_ref().unwrap();
        assert_eq!(view.phase, Phase::Measure);
        assert_eq!(
            view.question
                .as_ref()
                .map(|question| question.prompt.as_str()),
            Some("wired diagnostic question")
        );
        assert!(!app.busy);
        let lessons = app.store.list_lessons().unwrap();
        assert_eq!(lessons.len(), 1);
        assert_eq!(lessons[0].subject_title, "Geometry");
        let lesson = app.store.load_lesson_at(&lessons[0].path).unwrap();
        assert_eq!(lesson.imported_files.len(), 1);
        assert!(lessons[0].path.join("source-1.md").exists());
    }

    fn screen(app: &mut App, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| app.render(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        buffer
            .content()
            .chunks(width as usize)
            .map(|row| {
                row.iter()
                    .map(ratatui::buffer::Cell::symbol)
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn key(app: &mut App, code: KeyCode) {
        app.handle_ui_event(UiEvent::Input(Event::Key(KeyEvent::new(
            code,
            KeyModifiers::NONE,
        ))));
    }

    #[tokio::test]
    async fn boots_to_settings_without_a_provider() {
        let (mut app, _dir) = fixture();
        assert_eq!(app.tab, Tab::Settings);
        let text = screen(&mut app, 120, 48);
        assert!(text.contains("studybug"));
        assert!(text.contains("Settings"));
        assert!(text.contains("Workspace"));
        assert!(text.contains("Provider"));
        assert!(text.contains("API style"));
        assert!(text.contains("API key file"));
    }

    fn visual_question() -> QuestionSpec {
        let mut question = sample_question("Which graph shows constant velocity?");
        question.visual_svg = "<svg viewBox=\"0 0 600 360\"><text>graph</text></svg>".to_owned();
        question.visual_alt = "A velocity against time graph with a rising line.".to_owned();
        question
    }

    fn question_view(question: QuestionSpec) -> SessionView {
        SessionView {
            revision: 1,
            lab: None,
            phase: Phase::Practice,
            title: "1-D Kinematics".to_owned(),
            subject: "Physics".to_owned(),
            label: "Practice · 1 of 2".to_owned(),
            body: "A short explanation of the idea.".to_owned(),
            question: Some(question),
            progress: 0.5,
            hint_available: true,
            can_finish: true,
            done: false,
            has_plan: true,
            lesson_path: PathBuf::from("/tmp/lesson"),
            history: Vec::new(),
            next_lesson_title: None,
            next_lesson_path: None,
        }
    }

    #[tokio::test]
    async fn question_visual_renders_alt_without_image_protocol() {
        let (mut app, _dir) = fixture();
        app.tab = Tab::Study;
        app.view = Some(question_view(visual_question()));
        let text = screen(&mut app, 120, 40);
        assert!(text.contains("Diagram"));
        assert!(text.contains("velocity against time graph"));
        let hit = app
            .hitboxes
            .iter()
            .find(|hit| matches!(hit.action, Action::OpenQuestionDiagram))
            .cloned()
            .expect("diagram preview hitbox");
        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: hit.rect.x + 2,
            row: hit.rect.y + 1,
            modifiers: KeyModifiers::NONE,
        };
        app.handle_ui_event(UiEvent::Input(Event::Mouse(mouse)));
        assert!(app.diagram_preview.is_some());
        let text = screen(&mut app, 120, 40);
        assert!(text.contains("Question diagram"));
        assert!(text.contains("Close"));
        key(&mut app, KeyCode::Esc);
        assert!(app.diagram_preview.is_none());
    }

    #[tokio::test]
    async fn structured_visual_questions_use_the_local_renderer() {
        let (mut app, _dir) = fixture();
        app.tab = Tab::Study;
        let mut question = sample_question("Which graph shows the motion?");
        question.visual = Some(QuestionVisual {
            kind: VisualKind::FunctionPlot,
            alt: "A straight line rising from the origin.".to_owned(),
            x_range: Some([0.0, 5.0]),
            y_range: Some([0.0, 20.0]),
            series: vec![VisualSeries {
                expression: "4*x".to_owned(),
                label: "v = 4t".to_owned(),
            }],
            ..QuestionVisual::default()
        });
        app.view = Some(question_view(question));
        let text = screen(&mut app, 120, 40);
        assert!(text.contains("Diagram"));
        assert!(text.contains("straight line rising"));
        let rect = app
            .hitboxes
            .iter()
            .find(|h| matches!(h.action, Action::OpenQuestionDiagram))
            .unwrap()
            .rect;
        app.handle_ui_event(UiEvent::Input(Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        })));
        key(&mut app, KeyCode::Right);
        assert!(screen(&mut app, 120, 40).contains("▶ v = 4t  ·  x = 0.25  ·  y = 1"));
    }

    #[tokio::test]
    #[ignore = "requires local Docker with eclipse-temurin:17-jdk"]
    async fn lab_tree_smoke() {
        let (mut app, _dir, mut events) = fixture_with_events();
        let (subject, _) = app.store.find_or_create_subject("Coding", "").unwrap();
        let mut lesson = app
            .store
            .create_lesson(&subject, "Practice Java", "Methods")
            .unwrap();
        let lab = crate::model::Lab {
            language: "java".into(),
            task: "Return a number".into(),
            starter: "unfinished".into(),
            expected: "42".into(),
        };
        let question = sample_question("Predict the return value");
        let step = serde_json::json!({"concept":"Methods","explanation":"Return a number", "lab":lab, "prediction":question,"check":question});
        lesson.plan =
            Some(serde_json::from_value(serde_json::json!({"steps":[step,step]})).unwrap());
        app.store.save_lesson(&lesson).unwrap();
        let mut view = question_view(question);
        view.question = None;
        view.phase = Phase::Teach;
        view.lesson_path = app.store.lesson_dir(&lesson);
        view.lab = Some((0, lab));
        app.tab = Tab::Study;
        app.session_tx = Some(tokio::sync::mpsc::channel(1).0);
        app.handle_ui_event(UiEvent::Session(crate::session::SessionEvent::View(
            Box::new(view),
        )));
        let mut receive = async |app: &mut App| {
            let event = timeout(Duration::from_secs(20), events.recv())
                .await
                .unwrap()
                .unwrap();
            app.handle_ui_event(event);
        };
        receive(&mut app).await;
        assert_eq!(
            app.tree_rows
                .iter()
                .filter(|r| matches!(r, TreeRow::Docker(_)))
                .count(),
            1
        );
        let _ = screen(&mut app, 120, 40);
        let rect = app
            .hitboxes
            .iter()
            .find(|h| matches!(h.action, Action::OpenDocker))
            .unwrap()
            .rect;
        app.handle_ui_event(UiEvent::Input(Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        })));
        receive(&mut app).await;
        let text = screen(&mut app, 120, 40);
        assert!(
            text.contains("Docker · java") && text.contains("running") && text.contains("Stop"),
            "{text}"
        );
        key(&mut app, KeyCode::Delete);
        assert!(screen(&mut app, 120, 40).contains("Delete this container?"));
        key(&mut app, KeyCode::Enter);
        receive(&mut app).await;
        assert!(screen(&mut app, 120, 40).contains("Deleted"));
        assert!(app.store.lesson_dir(&lesson).join("lesson.json").exists());
    }

    #[tokio::test]
    async fn lab_edits_are_saved_and_restored_without_running() {
        let (mut app, dir) = fixture();
        app.tab = Tab::Study;
        let mut view = question_view(sample_question("Checkpoint"));
        view.question = None;
        view.phase = Phase::Teach;
        view.lesson_path = dir.path().to_owned();
        view.lab = Some((
            0,
            crate::model::Lab {
                language: "python".into(),
                task: "Finish the function".into(),
                starter: "def answer():".into(),
                expected: "42".into(),
            },
        ));
        let event = || UiEvent::Session(crate::session::SessionEvent::View(Box::new(view.clone())));
        app.handle_ui_event(event());
        let text = screen(&mut app, 120, 40);
        assert!(text.contains("Run · F5") && text.contains("Target: 42"));
        key(&mut app, KeyCode::Enter);
        app.handle_ui_event(UiEvent::Input(Event::Paste("return 42".into())));
        app.handle_ui_event(UiEvent::Input(Event::Key(KeyEvent::new(
            KeyCode::Char('s'),
            KeyModifiers::CONTROL,
        ))));
        app.handle_ui_event(event());
        assert_eq!(app.thinking.text(), "def answer():\n    return 42");
        assert!(!app.lab_running);
    }

    #[tokio::test]
    async fn presets_work_from_keyboard_and_clear_pending_keys() {
        let (mut app, _dir) = fixture();
        app.settings.api_key.set_text("unsaved");
        app.focus = Focus::Setting(SettingsField::Provider);
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Down);
        assert_eq!(app.settings.kind.text(), "anthropic");
        assert_eq!(app.settings.api_key.text(), "");
        let text = screen(&mut app, 72, 22);
        assert!(text.contains("lmstudio") && text.contains("custom"));
    }

    #[tokio::test]
    async fn thinking_box_grows_with_its_text() {
        let (mut app, _dir) = fixture();
        app.tab = Tab::Study;
        app.view = Some(question_view(sample_question("Which statement is true?")));
        app.thinking
            .set_text("first line\nsecond line\nthird line\nfourth line");
        let _ = screen(&mut app, 120, 40);
        let height = app
            .hitboxes
            .iter()
            .find(|hit| matches!(hit.action, Action::Focus(Focus::Thinking)))
            .map_or(3, |hit| hit.rect.height);
        assert!(height > 3, "thinking box should grow, got {height}");
    }

    #[tokio::test]
    async fn delete_selected_lesson_from_study_tree() {
        let (mut app, _dir) = fixture();
        let (subject, _) = app.store.find_or_create_subject("Physics", "").unwrap();
        let lesson = app
            .store
            .create_lesson(&subject, "Learn motion", "1-D Kinematics")
            .unwrap();
        let path = app.store.lesson_dir(&lesson);
        let summary = app.store.list_lessons().unwrap().remove(0);
        app.tab = Tab::Study;
        app.tree_rows = vec![TreeRow::Lesson { summary }];
        app.study_tree_selected = 0;
        assert!(screen(&mut app, 120, 40).contains("Delete"));
        key(&mut app, KeyCode::Delete);
        assert!(app.confirm_delete.is_some());
        assert!(screen(&mut app, 120, 40).contains("Delete this lesson?"));
        key(&mut app, KeyCode::Enter);
        assert!(!path.exists());
        assert!(app.confirm_delete.is_none());
    }

    #[tokio::test]
    async fn slash_commands_change_model_and_effort() {
        let (mut app, _dir) = fixture();
        app.tab = Tab::Study;
        app.config.providers.insert(
            "default".to_owned(),
            ProviderConfig {
                base_url: "https://example.com/v1".to_owned(),
                model: "old-model".to_owned(),
                ..ProviderConfig::default()
            },
        );
        app.focus = Focus::Goal;
        app.goal.set_text("/model new-model");
        key(&mut app, KeyCode::Enter);
        assert_eq!(
            app.config.active().map(|provider| provider.model.as_str()),
            Some("new-model")
        );
        let saved = crate::config::Config::load(&app.paths).unwrap();
        assert_eq!(
            saved.active().map(|provider| provider.model.as_str()),
            Some("new-model")
        );

        app.focus = Focus::Goal;
        app.goal.set_text("/effort high");
        key(&mut app, KeyCode::Enter);
        assert_eq!(
            app.config.active().map(|provider| provider.effort.as_str()),
            Some("high")
        );

        app.focus = Focus::Goal;
        app.goal.set_text("/dictation on");
        key(&mut app, KeyCode::Enter);
        assert!(app.config.dictation.enabled);

        app.focus = Focus::Goal;
        app.goal.set_text("/mo");
        app.toast = None;
        let text = screen(&mut app, 120, 48);
        assert!(text.contains("/model"));
        key(&mut app, KeyCode::Tab);
        assert_eq!(app.goal.text(), "/model ");

        app.focus = Focus::Goal;
        app.goal.set_text("/help");
        key(&mut app, KeyCode::Enter);
        assert!(app.command_help.is_some());
    }

    #[tokio::test]
    async fn study_intake_and_question_are_rendered_and_clickable() {
        let (mut app, _dir) = fixture();
        app.tab = Tab::Study;
        let text = screen(&mut app, 120, 40);
        assert!(text.contains("Start a lesson"));
        assert!(text.contains("Goal"));
        assert!(text.contains("Attachments"));
        assert!(text.contains("Subject: chosen from your goal"));
        assert!(text.contains("Start lesson"));
        assert!(text.contains("Attach files"));
        assert!(text.contains("What are we learning?"));

        app.view = Some(SessionView {
            revision: 1,
            lab: None,
            phase: Phase::Practice,
            title: "Vectors".to_owned(),
            subject: "Geometry".to_owned(),
            label: "Practice · 1 of 2".to_owned(),
            body: "A short explanation of the idea.".to_owned(),
            question: Some(QuestionSpec {
                prompt: "Which statement is true?".to_owned(),
                options: vec![
                    "alpha".to_owned(),
                    "beta".to_owned(),
                    "gamma".to_owned(),
                    "delta".to_owned(),
                ],
                correct_index: 0,
                explanation: "alpha is right".to_owned(),
                concept: "foundations".to_owned(),
                hints: vec!["hint one".to_owned()],
                formulas: Vec::new(),
                difficulty: 1,
                visual: None,
                visual_svg: String::new(),
                visual_alt: String::new(),
            }),
            progress: 0.5,
            hint_available: true,
            can_finish: true,
            done: false,
            has_plan: true,
            lesson_path: PathBuf::from("/tmp/lesson"),
            history: Vec::new(),
            next_lesson_title: None,
            next_lesson_path: None,
        });
        let text = screen(&mut app, 120, 40);
        assert!(text.contains("Which statement is true?"));
        assert!(text.contains("Confidence"));
        assert!(text.contains("Submit"));
        assert!(text.contains("Hint"));

        let hit = app
            .hitboxes
            .iter()
            .find(|hit| matches!(hit.action, Action::Option(1)))
            .cloned()
            .expect("option hitbox");
        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: hit.rect.x + 2,
            row: hit.rect.y,
            modifiers: KeyModifiers::NONE,
        };
        app.handle_ui_event(UiEvent::Input(Event::Mouse(mouse)));
        assert_eq!(app.selected_option, Some(1));
    }

    #[tokio::test]
    async fn question_formulas_are_rendered() {
        let (mut app, _dir) = fixture();
        let mut question = sample_question("Which force applies?");
        question.formulas = vec![crate::model::QuestionFormula {
            name: "Newton".to_owned(),
            expression: "F = m a".to_owned(),
            why: "Force follows mass and acceleration.".to_owned(),
        }];
        app.view = Some(question_view(question));
        app.tab = Tab::Study;
        let text = screen(&mut app, 140, 50);
        assert!(text.contains("Formulas"));
        assert!(text.contains("F = m a"));
        assert!(text.contains("Force follows mass and acceleration."));
    }

    #[tokio::test]
    async fn session_history_opens_a_question_preview() {
        let (mut app, _dir) = fixture();
        let mut view = question_view(sample_question("Which statement is true?"));
        view.history = vec![QuestionRecord {
            id: "001".to_owned(),
            stage: Stage::Practice,
            concept: "foundations".to_owned(),
            prompt: "Which statement is true?".to_owned(),
            options: vec![
                "alpha".to_owned(),
                "beta".to_owned(),
                "gamma".to_owned(),
                "delta".to_owned(),
            ],
            correct_index: 0,
            chosen_index: 1,
            correct: false,
            confidence: 40,
            thinking: "I guessed beta.".to_owned(),
            formulas: Vec::new(),
            explanation: "Alpha follows from the invariant.".to_owned(),
            feedback: String::new(),
            hints_used: 0,
            created: "now".to_owned(),
        }];
        app.view = Some(view);
        app.tab = Tab::Study;
        let _ = screen(&mut app, 140, 50);
        let hit = app
            .hitboxes
            .iter()
            .find(|hit| matches!(hit.action, Action::HistoryQuestion(0)))
            .cloned()
            .expect("history hitbox");
        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: hit.rect.x,
            row: hit.rect.y,
            modifiers: KeyModifiers::NONE,
        };
        app.handle_ui_event(UiEvent::Input(Event::Mouse(mouse)));
        assert!(app.history_preview.is_some());
        let text = screen(&mut app, 140, 50);
        assert!(text.contains("Past question"));
        assert!(text.contains("Alpha follows from the invariant."));
    }

    #[tokio::test]
    async fn settings_fields_accept_typing() {
        let (mut app, _dir) = fixture();
        app.focus = Focus::Setting(SettingsField::Model);
        key(&mut app, KeyCode::Char('a'));
        key(&mut app, KeyCode::Char('b'));
        key(&mut app, KeyCode::Char('c'));
        assert_eq!(app.settings.model.text(), "abc");
    }

    #[tokio::test]
    async fn effort_slider_and_dictation_toggle_are_controls() {
        let (mut app, _dir) = fixture();
        app.focus = Focus::Setting(SettingsField::Effort);
        key(&mut app, KeyCode::Right);
        key(&mut app, KeyCode::Right);
        assert_eq!(app.settings.effort_index, 2);
        let _ = screen(&mut app, 120, 48);
        let hit = app
            .hitboxes
            .iter()
            .find(|hit| matches!(hit.action, Action::EffortSet(5)))
            .cloned()
            .expect("max effort segment");
        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: hit.rect.x + 1,
            row: hit.rect.y,
            modifiers: KeyModifiers::NONE,
        };
        app.handle_ui_event(UiEvent::Input(Event::Mouse(mouse)));
        assert_eq!(app.settings.effort_index, 5);

        app.focus = Focus::Setting(SettingsField::Dictation);
        key(&mut app, KeyCode::Enter);
        assert!(app.settings.dictation_enabled);
    }

    #[tokio::test]
    async fn settings_loads_a_configured_provider_from_a_chip() {
        let (mut app, _dir) = fixture();
        app.config.providers.insert(
            "second".to_owned(),
            ProviderConfig {
                base_url: "https://second.example/v1".to_owned(),
                model: "second-model".to_owned(),
                api_key_env: "SECOND_KEY".to_owned(),
                headers: std::collections::BTreeMap::default(),
                ..ProviderConfig::default()
            },
        );
        let _ = screen(&mut app, 120, 40);
        let hit = app
            .hitboxes
            .iter()
            .find(|hit| matches!(&hit.action, Action::LoadProvider(name) if name == "second"))
            .cloned()
            .expect("provider chip");
        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: hit.rect.x,
            row: hit.rect.y,
            modifiers: KeyModifiers::NONE,
        };
        app.handle_ui_event(UiEvent::Input(Event::Mouse(mouse)));
        assert_eq!(app.settings.provider.text(), "second");
        assert_eq!(app.settings.base_url.text(), "https://second.example/v1");
        assert_eq!(app.settings.model.text(), "second-model");
    }

    #[tokio::test]
    async fn settings_save_writes_the_config() {
        let (mut app, _dir) = fixture();
        app.settings.provider.set_text("default");
        app.settings.base_url.set_text("https://api.example.com/v1");
        app.settings.model.set_text("example-model");
        let _ = screen(&mut app, 120, 40);
        let hit = app
            .hitboxes
            .iter()
            .find(|hit| matches!(hit.action, Action::SettingsSave))
            .cloned()
            .expect("save button");
        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: hit.rect.x + 2,
            row: hit.rect.y + 1,
            modifiers: KeyModifiers::NONE,
        };
        app.handle_ui_event(UiEvent::Input(Event::Mouse(mouse)));
        assert!(app.paths.config_file.exists());
        assert_eq!(
            app.config.active().map(|provider| provider.model.as_str()),
            Some("example-model")
        );
        assert!(app.tutor.is_some());
        app.settings.base_url.set_text("https://another.example/v1");
        app.handle_ui_event(UiEvent::Input(Event::Key(KeyEvent::new(
            KeyCode::Char('s'),
            KeyModifiers::CONTROL,
        ))));
        assert!(!app.settings_ok);
        assert_eq!(
            app.config.active().unwrap().base_url,
            "https://api.example.com/v1"
        );
    }

    #[tokio::test]
    async fn map_renders_visual_modes_and_text_fallback() {
        let (mut app, _dir) = fixture();
        app.tab = Tab::Map;
        app.graph = SubjectGraph {
            nodes: vec![SubjectNode {
                slug: "geometry".to_owned(),
                title: "Geometry".to_owned(),
                progress: SubjectProgress {
                    lessons: 1,
                    mastery: 64,
                    secure: 1,
                    total_answers: 2,
                    ..SubjectProgress::default()
                },
            }],
            edges: Vec::new(),
        };
        app.map_selected = 0;
        app.map_detail = "# Geometry".to_owned();
        let text = screen(&mut app, 120, 40);
        assert!(text.contains("Lesson flow"));
        assert!(text.contains("Subject graph"));
        assert!(text.contains("No lessons yet"));

        let hit = app
            .hitboxes
            .iter()
            .find(|hit| matches!(hit.action, Action::VisualMode(VisualMode::Subjects)))
            .cloned()
            .expect("subject graph chip");
        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: hit.rect.x,
            row: hit.rect.y,
            modifiers: KeyModifiers::NONE,
        };
        app.handle_ui_event(UiEvent::Input(Event::Mouse(mouse)));
        let text = screen(&mut app, 120, 40);
        assert!(text.contains("Geometry"));
    }

    #[tokio::test]
    async fn map_canvas_selects_lessons_and_subjects() {
        let (mut app, _dir) = fixture();
        app.tab = Tab::Map;
        app.visual_mode = VisualMode::Lesson;
        app.graph = SubjectGraph {
            nodes: vec![SubjectNode {
                slug: "geometry".to_owned(),
                title: "Geometry".to_owned(),
                progress: SubjectProgress::default(),
            }],
            edges: Vec::new(),
        };
        app.map_selected = 0;
        app.map_lessons = vec![LessonState {
            id: "lesson-1".to_owned(),
            title: "Vectors".to_owned(),
            subject_title: "Geometry".to_owned(),
            phase: Phase::Teach,
            ..LessonState::default()
        }];
        let text = screen(&mut app, 140, 50);
        assert!(text.contains("Vectors"));
        let hit = app
            .hitboxes
            .iter()
            .find(|hit| matches!(&hit.action, Action::MapLesson(id) if id == "lesson-1"))
            .cloned()
            .expect("lesson node");
        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: hit.rect.x + 1,
            row: hit.rect.y + 1,
            modifiers: KeyModifiers::NONE,
        };
        app.handle_ui_event(UiEvent::Input(Event::Mouse(mouse)));
        assert_eq!(app.map_focus_lesson.as_deref(), Some("lesson-1"));
        assert!(app.map_detail.contains("# Vectors"));

        app.visual_mode = VisualMode::Subjects;
        let _ = screen(&mut app, 140, 50);
        let hit = app
            .hitboxes
            .iter()
            .find(|hit| matches!(hit.action, Action::MapSubject(0)))
            .cloned()
            .expect("subject node");
        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: hit.rect.x + 1,
            row: hit.rect.y + 1,
            modifiers: KeyModifiers::NONE,
        };
        app.handle_ui_event(UiEvent::Input(Event::Mouse(mouse)));
        assert_eq!(app.visual_mode, VisualMode::Lesson);
    }

    #[tokio::test]
    async fn library_renders_a_subject_and_lesson() {
        let (mut app, _dir) = fixture();
        app.tab = Tab::Library;
        app.tree_rows = vec![
            TreeRow::Subject {
                slug: "geometry".to_owned(),
                title: "Geometry".to_owned(),
                expanded: true,
                mastery: 64,
            },
            TreeRow::Lesson {
                summary: LessonSummary {
                    lab_languages: Vec::new(),
                    id: "lesson-1".to_owned(),
                    subject_slug: "geometry".to_owned(),
                    subject_title: "Geometry".to_owned(),
                    title: "Vectors".to_owned(),
                    goal: "Understand vectors".to_owned(),
                    phase: Phase::Teach,
                    updated: "2026-12-09T10:00:00+00:00".to_owned(),
                    answers: 4,
                    correct: 3,
                    path: PathBuf::from("/tmp/lesson"),
                },
            },
        ];
        app.library_preview_title = "Subject · Geometry".to_owned();
        app.library_preview = "# Geometry\n\nVectors and shapes.".to_owned();
        let text = screen(&mut app, 120, 40);
        assert!(text.contains("Library"));
        assert!(text.contains("Geometry"));
        assert!(text.contains("Vectors"));
        assert!(text.contains("Vectors and shapes."));
    }
}
