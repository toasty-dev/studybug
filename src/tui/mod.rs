mod app;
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
use std::io::{self, Stdout};
use std::time::Duration;
use tokio::sync::mpsc;

type Tui = Terminal<CrosstermBackend<Stdout>>;

pub async fn run(start: StartOptions) -> Result<()> {
    let paths = crate::config::paths()?;
    let (config, secrets) = crate::config::load_all(&paths)?;
    let mut terminal = init_terminal()?;
    let result = run_app(&mut terminal, paths, config, secrets, start).await;
    let restore = restore_terminal(&mut terminal);
    result.and(restore)
}

async fn run_app(
    terminal: &mut Tui,
    paths: crate::config::Paths,
    config: crate::config::Config,
    secrets: crate::config::Secrets,
    start: StartOptions,
) -> Result<()> {
    let (ui_tx, mut ui_rx) = mpsc::channel::<app::UiEvent>(256);
    let mut application = app::App::new(paths, config, secrets, ui_tx.clone(), start)?;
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
    use super::app::{Action, App, Focus, SettingsField, StartOptions, Tab, TreeRow, UiEvent};
    use crate::config::{Config, Paths, ProviderConfig, Secrets};
    use crate::model::{LessonSummary, Phase, QuestionSpec};
    use crate::session::SessionView;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{
        Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use std::path::PathBuf;

    fn fixture() -> (App, tempfile::TempDir) {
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
        let (ui_tx, _ui_rx) = tokio::sync::mpsc::channel(16);
        let app = App::new(
            paths,
            config,
            Secrets::default(),
            ui_tx,
            StartOptions::default(),
        )
        .unwrap();
        (app, dir)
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
        let text = screen(&mut app, 120, 40);
        assert!(text.contains("studybug"));
        assert!(text.contains("Settings"));
        assert!(text.contains("Workspace"));
        assert!(text.contains("Provider"));
        assert!(text.contains("MCP servers"));
    }

    #[tokio::test]
    async fn study_intake_and_question_are_rendered_and_clickable() {
        let (mut app, _dir) = fixture();
        app.tab = Tab::Study;
        let text = screen(&mut app, 120, 40);
        assert!(text.contains("Start a lesson"));
        assert!(text.contains("Subject"));
        assert!(text.contains("Goal"));
        assert!(text.contains("Start lesson"));
        assert!(text.contains("Browse"));

        app.view = Some(SessionView {
            revision: 1,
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
                difficulty: 1,
            }),
            progress: 0.5,
            hint_available: true,
            can_finish: true,
            done: false,
            has_plan: true,
            lesson_path: PathBuf::from("/tmp/lesson"),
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
    async fn settings_fields_accept_typing() {
        let (mut app, _dir) = fixture();
        app.focus = Focus::Setting(SettingsField::Model);
        key(&mut app, KeyCode::Char('a'));
        key(&mut app, KeyCode::Char('b'));
        key(&mut app, KeyCode::Char('c'));
        assert_eq!(app.settings.model.text(), "abc");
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
