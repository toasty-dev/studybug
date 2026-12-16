use crate::agents::{LlmTutor, SubjectRequest, Tutor};
use crate::config::{Config, Paths, ProviderConfig, ResolvedProvider, Secrets};
use crate::graph::{self, SubjectGraph};
use crate::import::read_lesson_file;
use crate::lab::{Environment, Operation};
use crate::llm::LlmClient;
use crate::model::{AnswerStats, LessonState, LessonSummary, Phase, QuestionRecord, SubjectChoice};
use crate::session::{Command, SessionEvent, SessionView, spawn_session};
use crate::store::{Store, short_time};
use crate::text::PushFormat;
use crate::tui::widgets::{FilePicker, TextInput, supported_lesson_file};
use anyhow::{Context, Result, bail};
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use ratatui_image::picker::Picker;
use ratatui_image::protocol::StatefulProtocol;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tab {
    Study,
    Library,
    Review,
    Map,
    Settings,
}

impl Tab {
    pub(super) const ALL: [Tab; 5] = [
        Tab::Study,
        Tab::Library,
        Tab::Review,
        Tab::Map,
        Tab::Settings,
    ];

    pub(super) fn title(self) -> &'static str {
        match self {
            Tab::Study => "Study",
            Tab::Library => "Library",
            Tab::Review => "Review",
            Tab::Map => "Map",
            Tab::Settings => "Settings",
        }
    }
}

pub(super) const EFFORT_LEVELS: [&str; 6] = ["auto", "low", "medium", "high", "xhigh", "max"];

pub(super) const SLASH_COMMANDS: &[(&str, &str)] = &[
    ("model", "change the active provider model"),
    ("provider", "switch configured provider"),
    ("effort", "set reasoning effort"),
    ("dictation", "enable or configure dictation"),
    ("status", "show provider and dictation status"),
    ("help", "show commands"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsField {
    Workspace,
    Provider,
    Kind,
    BaseUrl,
    Model,
    Effort,
    KeyEnv,
    KeyFile,
    ApiKey,
    Dictation,
    Mcp,
}

impl SettingsField {
    pub(super) const ALL: [SettingsField; 11] = [
        SettingsField::Provider,
        SettingsField::Model,
        SettingsField::ApiKey,
        SettingsField::Effort,
        SettingsField::BaseUrl,
        SettingsField::Kind,
        SettingsField::KeyEnv,
        SettingsField::KeyFile,
        SettingsField::Workspace,
        SettingsField::Dictation,
        SettingsField::Mcp,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Focus {
    None,
    Goal,
    Thinking,
    Setting(SettingsField),
}

#[derive(Clone, Debug)]
pub(super) struct Hitbox {
    pub rect: Rect,
    pub action: Action,
}

#[derive(Clone, Debug)]
pub(super) enum Action {
    Tab(Tab),
    Focus(Focus),
    Option(usize),
    Docker(Operation),
    OpenDocker,
    RunLab,
    Submit,
    Continue,
    Hint,
    Finish,
    ConfirmFinish,
    DeleteSelected,
    ConfirmDelete,
    MapLesson(String),
    MapSubject(usize),
    OpenQuestionDiagram,
    CloseDiagramPreview,
    HistoryQuestion(usize),
    CloseHistoryPreview,
    CloseCommandHelp,
    EffortSet(usize),
    ToggleDictation,
    CancelModal,
    NewLesson,
    NextLesson,
    MorePractice,
    StartLesson,
    AttachFiles,
    RemoveAttachment(usize),
    ClearSubjectOverride,
    OpenSettings,
    SettingsSave,
    SettingsTest,
    SettingsClearKey,
    LoadProvider(String),
    VisualMode(VisualMode),
    TreeRow(usize),
    StudyTreeRow(usize),
    ReviewRow(usize),
    MapRow(usize),
    ResumeLibrary,
    StudyLibrary,
    StudyMapSubject,
    ResumeReview,
    RefreshLibrary,
    RefreshReview,
    RefreshMap,
    PickerEntry(usize),
    PickerConfirm,
    PickerCancel,
    Retry,
    DismissError,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum VisualMode {
    #[default]
    Lesson,
    Subjects,
}

pub(super) struct VisualCache {
    pub key: u64,
    pub protocol: StatefulProtocol,
}

#[derive(Clone, Debug)]
pub(super) struct DiagramPreview {
    pub title: String,
    pub svg: String,
    pub alt: String,
    pub zoom: f32,
    pub rows: Vec<String>,
    pub selected: usize,
    pub table: bool,
}

#[derive(Clone, Debug)]
pub(super) enum DeleteTarget {
    Docker(Environment),
    Lesson { title: String, path: PathBuf },
    Subject { slug: String, title: String },
}

#[derive(Clone, Debug)]
pub(super) enum TreeRow {
    Docker(Environment),
    Subject {
        slug: String,
        title: String,
        expanded: bool,
        mastery: u8,
    },
    Lesson {
        summary: LessonSummary,
    },
}

#[derive(Clone, Debug)]
pub(super) struct SettingsForm {
    pub workspace: TextInput,
    pub provider: TextInput,
    pub kind: TextInput,
    pub base_url: TextInput,
    pub model: TextInput,
    pub effort_index: usize,
    pub key_env: TextInput,
    pub key_file: TextInput,
    pub api_key: TextInput,
    pub dictation_enabled: bool,
    pub mcp: TextInput,
}

impl SettingsForm {
    fn from_config(config: &Config) -> Self {
        let active = config.active().cloned().unwrap_or_default();
        let mut workspace = TextInput::single("workspace folder");
        workspace.set_text(&config.workspace.display().to_string());
        let mut provider = TextInput::single("provider name");
        provider.set_text(&config.provider);
        let mut kind = TextInput::single("openai or anthropic");
        kind.set_text(match active.kind {
            crate::config::ApiKind::Openai => "openai",
            crate::config::ApiKind::Anthropic => "anthropic",
        });
        let mut base_url = TextInput::single("https://api.example.com/v1");
        base_url.set_text(&active.base_url);
        let mut model = TextInput::single("model name");
        model.set_text(&active.model);
        let effort_index = EFFORT_LEVELS
            .iter()
            .position(|level| level.eq_ignore_ascii_case(active.effort.trim()))
            .unwrap_or(0);
        let mut key_env = TextInput::single("API_KEY_ENV");
        key_env.set_text(&active.api_key_env);
        let mut key_file = TextInput::single("path to a key file (optional)");
        key_file.set_text(&active.api_key_file);
        let dictation_enabled = config.dictation.enabled;
        let mut mcp = TextInput::multiline("[]");
        mcp.set_text(&config.mcp_json().unwrap_or_else(|_| "[]".to_owned()));
        Self {
            workspace,
            provider,
            kind,
            base_url,
            model,
            effort_index,
            key_env,
            key_file,
            api_key: TextInput::masked("stored locally"),
            dictation_enabled,
            mcp,
        }
    }

    pub(super) fn field(&self, field: SettingsField) -> Option<&TextInput> {
        match field {
            SettingsField::Workspace => Some(&self.workspace),
            SettingsField::Provider => Some(&self.provider),
            SettingsField::Kind => Some(&self.kind),
            SettingsField::BaseUrl => Some(&self.base_url),
            SettingsField::Model => Some(&self.model),
            SettingsField::KeyEnv => Some(&self.key_env),
            SettingsField::KeyFile => Some(&self.key_file),
            SettingsField::ApiKey => Some(&self.api_key),
            SettingsField::Mcp => Some(&self.mcp),
            SettingsField::Effort | SettingsField::Dictation => None,
        }
    }

    pub(super) fn field_mut(&mut self, field: SettingsField) -> Option<&mut TextInput> {
        match field {
            SettingsField::Workspace => Some(&mut self.workspace),
            SettingsField::Provider => Some(&mut self.provider),
            SettingsField::Kind => Some(&mut self.kind),
            SettingsField::BaseUrl => Some(&mut self.base_url),
            SettingsField::Model => Some(&mut self.model),
            SettingsField::KeyEnv => Some(&mut self.key_env),
            SettingsField::KeyFile => Some(&mut self.key_file),
            SettingsField::ApiKey => Some(&mut self.api_key),
            SettingsField::Mcp => Some(&mut self.mcp),
            SettingsField::Effort | SettingsField::Dictation => None,
        }
    }

    fn to_config(&self, old: &Config) -> Result<Config> {
        let provider_name = self.provider.text().trim().to_owned();
        if provider_name.is_empty() {
            bail!("the provider name cannot be empty");
        }
        if provider_name != old.provider
            && ["STUDYBUG_API_KEY", "STUDYBUG_BASE_URL"]
                .iter()
                .any(|k| std::env::var(k).is_ok_and(|v| !v.trim().is_empty()))
        {
            bail!("Unset STUDYBUG_API_KEY and STUDYBUG_BASE_URL before switching providers");
        }
        let workspace = self.workspace.text().trim().to_owned();
        if workspace.is_empty() {
            bail!("the workspace cannot be empty");
        }
        let headers = old
            .providers
            .get(&provider_name)
            .map_or_else(std::collections::BTreeMap::new, |provider| {
                provider.headers.clone()
            });
        let kind = match self.kind.text().trim().to_lowercase().as_str() {
            "openai" => crate::config::ApiKind::Openai,
            "anthropic" => crate::config::ApiKind::Anthropic,
            other => bail!("API style must be openai or anthropic, not {other:?}"),
        };
        let provider = ProviderConfig {
            kind,
            base_url: self.base_url.text().trim().to_owned(),
            model: self.model.text().trim().to_owned(),
            api_key_env: self.key_env.text().trim().to_owned(),
            api_key_file: self.key_file.text().trim().to_owned(),
            thinking: old
                .providers
                .get(&provider_name)
                .is_some_and(|provider| provider.thinking),
            effort: if self.effort_index == 0 {
                String::new()
            } else {
                EFFORT_LEVELS[self.effort_index.min(EFFORT_LEVELS.len() - 1)].to_owned()
            },
            headers,
        };
        if !provider.is_configured() {
            bail!("Enter the provider endpoint and model ID");
        }
        let url = reqwest::Url::parse(&provider.base_url).context("Invalid provider endpoint")?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            bail!("Use an HTTP(S) endpoint without credentials, query or fragment");
        }
        if let Some(previous) = old.providers.get(&provider_name)
            && let Ok(old_url) = reqwest::Url::parse(&previous.base_url)
            && old_url.origin() != url.origin()
        {
            bail!("Use a new provider name for a different server to keep credentials separate");
        }
        let mut config = old.clone();
        config.workspace = expand_tilde(&workspace);
        config.provider.clone_from(&provider_name);
        config.providers.insert(provider_name, provider);
        config.set_mcp_json(&self.mcp.text())?;
        config.dictation.enabled = self.dictation_enabled;
        config.validate()?;
        Ok(config)
    }

    fn resolved_provider(&self, old: &Config, secrets: &Secrets) -> Result<ResolvedProvider> {
        let config = self.to_config(old)?;
        let mut secrets = secrets.clone();
        let key = self.api_key.text();
        if !key.trim().is_empty() {
            secrets.set_key(config.provider.as_str(), Some(&key));
        }
        config.resolve_provider(&secrets)
    }
}

#[derive(Debug)]
pub(super) enum UiEvent {
    Input(ratatui::crossterm::event::Event),
    Docker(Environment, String),
    LabStopped(Environment, String),
    LabOutput(u64, String),
    Session(SessionEvent),
    SubjectChosen(std::result::Result<SubjectChoice, String>),
    TestResult(std::result::Result<String, String>),
    Dictation(Option<Focus>, std::result::Result<String, String>),
    DictationPartial(String),
}

pub(super) struct PendingStart {
    pub goal: String,
    pub attachments: Vec<(String, String)>,
}

struct DictationInsert {
    target: Focus,
    anchor: (usize, usize),
    length: usize,
    prefix_space: bool,
}

#[derive(Clone, Debug, Default)]
pub struct StartOptions {
    pub import_paths: Vec<PathBuf>,
    pub subject: Option<String>,
    pub goal: Option<String>,
}

pub(super) struct App {
    pub paths: Paths,
    pub config: Config,
    pub secrets: Secrets,
    pub store: Store,
    pub tutor: Option<Arc<dyn Tutor>>,
    pub ui_tx: mpsc::Sender<UiEvent>,
    pub session_events_tx: mpsc::Sender<SessionEvent>,
    pub tab: Tab,
    pub focus: Focus,
    pub goal: TextInput,
    pub attachments: Vec<PathBuf>,
    pub subject_override: Option<String>,
    pub pending_start: Option<PendingStart>,
    pub session_tx: Option<mpsc::Sender<Command>>,
    pub view: Option<SessionView>,
    pub busy: bool,
    pub busy_status: String,
    pub session_error: Option<String>,
    pub selected_option: Option<usize>,
    pub confidence: u8,
    pub docker_pending: BTreeSet<String>,
    pub docker_status: std::collections::BTreeMap<String, String>,
    pub lab_output: String,
    pub lab_scroll: u16,
    lab_run: u64,
    pub lab_running: bool,
    pub lab_load_failed: bool,
    pub thinking: TextInput,
    pub hint_text: Option<String>,
    pub hint_remaining: usize,
    pub body_scroll: usize,
    pub spinner: usize,
    pub tree_rows: Vec<TreeRow>,
    pub expanded: BTreeSet<String>,
    pub study_tree_selected: usize,
    pub study_tree_scroll: usize,
    pub study_history_scroll: usize,
    pub study_tree_rect: Option<Rect>,
    pub study_history_rect: Option<Rect>,
    pub known_subjects: BTreeSet<String>,
    pub library_selected: usize,
    pub library_list_scroll: usize,
    pub library_preview: String,
    pub library_preview_title: String,
    pub library_scroll: usize,
    pub reviews: Vec<LessonSummary>,
    pub review_selected: usize,
    pub review_list_scroll: usize,
    pub review_detail: String,
    pub review_confidences: Vec<u64>,
    pub review_scroll: usize,
    pub graph: SubjectGraph,
    pub map_selected: usize,
    pub map_detail: String,
    pub map_scroll: usize,
    pub map_lessons: Vec<LessonState>,
    pub map_focus_lesson: Option<String>,
    pub map_zoom: f32,
    pub map_pan: (f32, f32),
    pub dragging_map: bool,
    pub map_last_mouse: (u16, u16),
    pub visual_mode: VisualMode,
    pub question_visual_cache: Option<VisualCache>,
    pub question_visual_error: Option<String>,
    pub diagram_preview: Option<DiagramPreview>,
    pub diagram_preview_cache: Option<VisualCache>,
    pub diagram_preview_error: Option<String>,
    pub history_preview: Option<QuestionRecord>,
    pub history_preview_scroll: usize,
    pub command_help: Option<String>,
    pub dictation_target: Option<Focus>,
    pub dictation_recorder: Option<crate::dictation::Recorder>,
    pub dictation_stream: Option<crate::dictation::StreamHandle>,
    pub dictation_server: Option<std::process::Child>,
    pub dictation_busy: bool,
    pub dictation_live: Option<String>,
    dictation_insert: Option<DictationInsert>,
    pub map_visual_rect: Option<Rect>,
    pub image_picker: Option<Picker>,
    pub settings: SettingsForm,
    pub settings_status: String,
    pub settings_ok: bool,
    pub provider_rows: usize,
    pub settings_scroll: usize,
    pub settings_total_height: usize,
    pub reasoning_preview: String,
    pub picker: Option<FilePicker>,
    pub confirm_finish: bool,
    pub confirm_delete: Option<DeleteTarget>,
    pub hitboxes: Vec<Hitbox>,
    pub modal_hitboxes: Vec<Hitbox>,
    pub slider_rect: Option<Rect>,
    pub slider_bar_rect: Option<Rect>,
    pub dragging_slider: bool,
    pub dragging_text: bool,
    pub cursor: Option<(u16, u16)>,
    pub mouse_pos: (u16, u16),
    pub library_list_rect: Option<Rect>,
    pub review_list_rect: Option<Rect>,
    pub map_list_rect: Option<Rect>,
    pub toast: Option<(String, Instant)>,
    pub quit: bool,
}

impl App {
    pub fn new(
        paths: Paths,
        config: Config,
        secrets: Secrets,
        ui_tx: mpsc::Sender<UiEvent>,
        start: StartOptions,
        image_picker: Option<Picker>,
    ) -> Result<Self> {
        let store = Store::new(&config.workspace)?;
        let tutor_result = build_tutor(&config, &secrets);
        let (tutor, settings_status, settings_ok) = match tutor_result {
            Ok(tutor) => (
                Some(tutor),
                format!("Active provider · {}", config.provider),
                true,
            ),
            Err(_) if config.providers.is_empty() => (
                None,
                "Choose a provider or configure a custom endpoint.".to_owned(),
                true,
            ),
            Err(error) => (None, format!("{error:#}"), false),
        };
        let settings = SettingsForm::from_config(&config);
        let (session_events_tx, mut session_events_rx) = mpsc::channel::<SessionEvent>(64);
        let forward_tx = ui_tx.clone();
        tokio::spawn(async move {
            while let Some(event) = session_events_rx.recv().await {
                if forward_tx.send(UiEvent::Session(event)).await.is_err() {
                    break;
                }
            }
        });
        let mut goal =
            TextInput::multiline("What do you want to understand? Drop lesson files here.");
        goal.enable_slash_highlight();
        if let Some(value) = start.goal {
            goal.set_text(&value);
        }
        let tab = if tutor.is_some() {
            Tab::Study
        } else {
            Tab::Settings
        };
        let mut app = Self {
            paths,
            config,
            secrets,
            store,
            tutor,
            ui_tx,
            session_events_tx,
            tab,
            focus: Focus::None,
            goal,
            attachments: start.import_paths,
            subject_override: start.subject,
            pending_start: None,
            session_tx: None,
            view: None,
            busy: false,
            busy_status: String::new(),
            session_error: None,
            selected_option: None,
            confidence: 50,
            docker_pending: BTreeSet::new(),
            docker_status: std::collections::BTreeMap::new(),
            lab_output: String::new(),
            lab_scroll: 0,
            lab_run: 0,
            lab_running: false,
            lab_load_failed: false,
            thinking: TextInput::multiline("How did you get there? (optional)"),
            hint_text: None,
            hint_remaining: 0,
            body_scroll: 0,
            spinner: 0,
            tree_rows: Vec::new(),
            expanded: BTreeSet::new(),
            study_tree_selected: 0,
            study_tree_scroll: 0,
            study_history_scroll: 0,
            study_tree_rect: None,
            study_history_rect: None,
            known_subjects: BTreeSet::new(),
            library_selected: 0,
            library_list_scroll: 0,
            library_preview: String::new(),
            library_preview_title: String::new(),
            library_scroll: 0,
            reviews: Vec::new(),
            review_selected: 0,
            review_list_scroll: 0,
            review_detail: String::new(),
            review_confidences: Vec::new(),
            review_scroll: 0,
            graph: SubjectGraph::default(),
            map_selected: 0,
            map_detail: String::new(),
            map_scroll: 0,
            map_lessons: Vec::new(),
            map_focus_lesson: None,
            map_zoom: 1.0,
            map_pan: (0.0, 0.0),
            dragging_map: false,
            map_last_mouse: (0, 0),
            visual_mode: VisualMode::Lesson,
            question_visual_cache: None,
            question_visual_error: None,
            diagram_preview: None,
            diagram_preview_cache: None,
            diagram_preview_error: None,
            history_preview: None,
            history_preview_scroll: 0,
            command_help: None,
            dictation_target: None,
            dictation_recorder: None,
            dictation_stream: None,
            dictation_server: None,
            dictation_busy: false,
            dictation_live: None,
            dictation_insert: None,
            map_visual_rect: None,
            image_picker,
            settings,
            settings_status,
            settings_ok,
            provider_rows: 0,
            settings_scroll: 0,
            settings_total_height: 0,
            reasoning_preview: String::new(),
            picker: None,
            confirm_finish: false,
            confirm_delete: None,
            hitboxes: Vec::new(),
            modal_hitboxes: Vec::new(),
            slider_rect: None,
            slider_bar_rect: None,
            dragging_slider: false,
            dragging_text: false,
            cursor: None,
            mouse_pos: (0, 0),
            library_list_rect: None,
            review_list_rect: None,
            map_list_rect: None,
            toast: None,
            quit: false,
        };
        app.refresh_library().ok();
        app.refresh_review().ok();
        app.refresh_map().ok();
        app.refresh_reasoning_preview();
        if app.tutor.is_none() {
            app.toast("Set up a model provider to begin.");
        }
        Ok(app)
    }

    pub fn handle_ui_event(&mut self, event: UiEvent) {
        match event {
            UiEvent::Input(ratatui::crossterm::event::Event::Key(key)) => self.handle_key(key),
            UiEvent::Input(ratatui::crossterm::event::Event::Mouse(mouse)) => {
                self.handle_mouse(mouse);
            }
            UiEvent::Input(ratatui::crossterm::event::Event::Paste(text)) => {
                self.handle_paste(&text);
            }
            UiEvent::Input(_) => {}
            UiEvent::LabStopped(env, status) => {
                if !self.docker_pending.contains(&env.name) {
                    self.docker_status.insert(env.name, status);
                }
            }
            UiEvent::Docker(env, status) => {
                self.docker_pending.remove(&env.name);
                if status.starts_with("Error:") {
                    self.toast(format!("Docker · {} · {status}", env.language));
                }
                self.docker_status.insert(env.name, status);
            }
            UiEvent::LabOutput(run, result) => {
                if run == self.lab_run {
                    self.lab_running = false;
                    self.lab_output = result;
                    self.lab_scroll = 0;
                }
            }
            UiEvent::Session(event) => self.handle_session_event(event),
            UiEvent::SubjectChosen(result) => {
                self.busy = false;
                let Some(pending) = self.pending_start.take() else {
                    return;
                };
                match result {
                    Ok(choice) => {
                        if let Err(error) =
                            self.finish_start(&choice.subject, &choice.reason, &pending)
                        {
                            self.toast(format!("Could not start the lesson: {error:#}"));
                        }
                    }
                    Err(error) => {
                        let fallback = fallback_subject(&pending.goal);
                        self.toast(format!("Subject selection failed; using {fallback}."));
                        let _ = error;
                        if let Err(error) = self.finish_start(&fallback, "", &pending) {
                            self.toast(format!("Could not start the lesson: {error:#}"));
                        }
                    }
                }
            }
            UiEvent::TestResult(result) => {
                self.busy = false;
                match result {
                    Ok(reply) => {
                        self.settings_ok = true;
                        self.settings_status = format!("Connected. Provider replied: {reply}");
                        self.toast("Provider connected.");
                    }
                    Err(error) => {
                        self.settings_ok = false;
                        self.settings_status = format!("Connection failed: {error}");
                    }
                }
            }
            UiEvent::DictationPartial(text) => {
                if self.dictation_insert.is_some() || self.dictation_target.is_some() {
                    self.dictation_live = Some(text.clone());
                    self.apply_dictation_partial(&text);
                }
            }
            UiEvent::Dictation(target, result) => {
                self.dictation_busy = false;
                self.dictation_live = None;
                self.dictation_target = None;
                match result {
                    Ok(text) => {
                        if let Some(target) = target {
                            self.finish_dictation(target, &text);
                        }
                        self.toast("Dictation inserted.");
                    }
                    Err(error) => {
                        self.dictation_insert = None;
                        self.toast(format!("Dictation failed: {error}"));
                    }
                }
            }
        }
    }

    pub fn on_tick(&mut self) {
        self.spinner = self.spinner.wrapping_add(1);
        if self
            .toast
            .as_ref()
            .is_some_and(|(_, expires)| Instant::now() >= *expires)
        {
            self.toast = None;
        }
    }

    fn handle_dictation_space(&mut self) -> bool {
        if self.dictation_recorder.is_some() {
            self.stop_dictation();
            return true;
        }
        if self.dictation_busy {
            self.toast("Waiting for the previous dictation.");
            return true;
        }
        let focus = self.focus;
        if !matches!(focus, Focus::Goal | Focus::Thinking) {
            return false;
        }
        self.start_dictation(focus);
        true
    }

    fn start_dictation(&mut self, target: Focus) {
        let config = self.config.dictation.clone();
        let recorder = match crate::dictation::start() {
            Ok(recorder) => recorder,
            Err(error) => {
                self.toast(format!("Could not start dictation: {error:#}"));
                return;
            }
        };
        let (anchor, prefix_space) = if let Some(input) = self.input_mut(target) {
            input.clear_selection();
            let anchor = input.cursor();
            let prefix_space = input.is_cursor_at_end()
                && !input.text().trim().is_empty()
                && !input.text().ends_with(char::is_whitespace);
            (anchor, prefix_space)
        } else {
            return;
        };
        self.dictation_insert = Some(DictationInsert {
            target,
            anchor,
            length: 0,
            prefix_space,
        });
        match crate::dictation::ensure_server(&config) {
            Ok(child) => {
                if child.is_some() {
                    self.dictation_server = child;
                }
            }
            Err(error) => {
                self.toast(format!(
                    "Phonon server unavailable; using one-shot dictation: {error}"
                ));
            }
        }
        let ui = self.ui_tx.clone();
        let stream = crate::dictation::start_stream(
            &config,
            recorder.source(),
            recorder.sample_rate(),
            recorder.channels(),
            move |event| {
                let event = match event {
                    crate::dictation::StreamEvent::Partial(text) => UiEvent::DictationPartial(text),
                    crate::dictation::StreamEvent::Finished(result) => {
                        UiEvent::Dictation(Some(target), result)
                    }
                };
                let _ = ui.try_send(event);
            },
        );
        match stream {
            Ok(stream) => {
                self.dictation_stream = Some(stream);
                self.dictation_target = Some(target);
                self.dictation_recorder = Some(recorder);
                self.dictation_live = None;
                self.toast("Listening... press space to stop.");
            }
            Err(error) => {
                self.toast(format!(
                    "Live stream unavailable; recording until stop: {error}"
                ));
                self.dictation_target = Some(target);
                self.dictation_recorder = Some(recorder);
                self.dictation_live = None;
            }
        }
    }

    fn stop_dictation(&mut self) {
        let Some(recorder) = self.dictation_recorder.take() else {
            return;
        };
        let Some(target) = self.dictation_target else {
            return;
        };
        if let Some(stream) = self.dictation_stream.take() {
            drop(recorder);
            stream.stop();
            self.dictation_busy = true;
            self.toast("Finishing the live transcript...");
            return;
        }
        let samples = recorder.stop();
        self.dictation_busy = true;
        self.toast("Transcribing...");
        let config = self.config.dictation.clone();
        let ui = self.ui_tx.clone();
        std::thread::spawn(move || {
            let result = crate::dictation::transcribe(&samples, &config)
                .map_err(|error| format!("{error:#}"));
            let _ = ui.blocking_send(UiEvent::Dictation(Some(target), result));
        });
    }

    fn apply_dictation_partial(&mut self, text: &str) {
        let Some(insert) = self.dictation_insert.as_ref() else {
            return;
        };
        let target = insert.target;
        let anchor = insert.anchor;
        let length = insert.length;
        let payload = dictation_payload(text, insert.prefix_space);
        if let Some(input) = self.input_mut(target) {
            let length = input.replace_live(anchor, length, &payload);
            if let Some(insert) = self.dictation_insert.as_mut() {
                insert.length = length;
            }
        }
    }

    fn finish_dictation(&mut self, target: Focus, text: &str) {
        let Some(insert) = self.dictation_insert.take() else {
            self.insert_dictation(target, text);
            return;
        };
        let payload = dictation_payload(text, insert.prefix_space);
        if payload.is_empty() {
            return;
        }
        if let Some(input) = self.input_mut(insert.target) {
            input.replace_live(insert.anchor, insert.length, &payload);
        }
    }

    fn insert_dictation(&mut self, target: Focus, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let input = match target {
            Focus::Goal => &mut self.goal,
            Focus::Thinking => &mut self.thinking,
            Focus::Setting(_) | Focus::None => return,
        };
        if !input.text().trim().is_empty() && !input.text().ends_with(char::is_whitespace) {
            input.insert_str(" ");
        }
        input.insert_str(text);
    }

    fn handle_session_event(&mut self, event: SessionEvent) {
        match event {
            SessionEvent::Status(status) => {
                self.busy = true;
                self.busy_status = status;
            }
            SessionEvent::View(view) => {
                let view = *view;
                self.busy = false;
                self.busy_status.clear();
                self.session_error = None;
                let done = view.done;
                self.view = Some(view);
                self.selected_option = None;
                self.confidence = 50;
                self.thinking.clear();
                self.hint_text = None;
                self.hint_remaining = 0;
                self.body_scroll = 0;
                self.focus = Focus::None;
                self.lab_run = self.lab_run.wrapping_add(1);
                self.lab_running = false;
                self.lab_load_failed = false;
                self.thinking.code = self.lab_path().is_some();
                if let Some(path) = self.lab_path()
                    && let Some((_, lab)) = self.view.as_ref().and_then(|v| v.lab.as_ref())
                {
                    self.lab_output = if lab.expected.is_empty() {
                        "Ready".to_owned()
                    } else {
                        format!("Target: {}", lab.expected)
                    };
                    self.lab_scroll = 0;
                    match std::fs::read_to_string(&path) {
                        Ok(source) => self.thinking.set_text(&source),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                            self.thinking.set_text(&lab.starter);
                        }
                        Err(e) => {
                            self.lab_load_failed = true;
                            self.lab_output = format!("Cannot load draft: {e}");
                        }
                    }
                    if self.session_tx.is_some() {
                        let env = Environment::new(
                            path.parent().unwrap_or(Path::new(".")),
                            &lab.language,
                        );
                        self.manage_docker(env, Operation::Start);
                        self.refresh_library().ok();
                    }
                    self.focus = Focus::Thinking;
                }
                if done {
                    self.refresh_library().ok();
                    self.refresh_review().ok();
                    self.refresh_map().ok();
                    self.refresh_reasoning_preview();
                }
            }
            SessionEvent::Hint { text, remaining } => {
                self.busy = false;
                self.hint_text = Some(text);
                self.hint_remaining = remaining;
                if let Some(view) = self.view.as_mut() {
                    view.hint_available = remaining > 0;
                }
            }
            SessionEvent::Error(message) => {
                self.busy = false;
                self.busy_status.clear();
                self.session_error = Some(message);
            }
        }
    }

    fn lab_path(&self) -> Option<PathBuf> {
        let view = self.view.as_ref()?;
        let (index, _) = view.lab.as_ref()?;
        Some(view.lesson_path.join(format!("lab-{}.txt", index + 1)))
    }

    fn save_lab(&mut self) -> bool {
        let Some(path) = self.lab_path() else {
            return true;
        };
        if self.lab_load_failed {
            return true;
        }
        if let Err(e) = crate::fsutil::atomic_write(&path, self.thinking.text().as_bytes()) {
            self.toast(format!("Could not save code: {e}"));
            return false;
        }
        true
    }

    fn manage_docker(&mut self, env: Environment, op: Operation) {
        if !self.docker_pending.insert(env.name.clone()) {
            return;
        }
        self.docker_status.insert(
            env.name.clone(),
            match op {
                Operation::Pull => "Downloading image...",
                Operation::Status => "Checking...",
                Operation::Start => "Starting...",
                Operation::Stop => "Stopping...",
                Operation::Delete => "Deleting...",
            }
            .into(),
        );
        let ui = self.ui_tx.clone();
        tokio::spawn(async move {
            let status = env
                .manage(op)
                .await
                .unwrap_or_else(|e| format!("Error: {e:#}"));
            let _ = ui.send(UiEvent::Docker(env, status)).await;
        });
    }

    fn run_lab(&mut self) {
        if self.busy || self.lab_running || self.lab_load_failed || !self.save_lab() {
            return;
        }
        let Some(view) = &self.view else {
            return;
        };
        let Some((_, lab)) = view.lab.clone() else {
            return;
        };
        let env = Environment::new(&view.lesson_path, &lab.language);
        if self.docker_pending.contains(&env.name) {
            self.toast("Docker is busy. Wait for setup to finish.");
            return;
        }
        let source = self.thinking.text();
        self.lab_running = true;
        self.lab_scroll = 0;
        "Running in Docker...".clone_into(&mut self.lab_output);
        let ui = self.ui_tx.clone();
        let run = self.lab_run;
        tokio::spawn(async move {
            let result = env
                .run(&source, &lab.expected)
                .await
                .unwrap_or_else(|e| format!("{e:#}"));
            let _ = ui.send(UiEvent::LabOutput(run, result)).await;
            let status = env
                .manage(Operation::Status)
                .await
                .unwrap_or_else(|e| format!("Error: {e:#}"));
            let _ = ui.send(UiEvent::LabStopped(env, status)).await;
        });
    }

    fn handle_key(&mut self, key: KeyEvent) {
        if key.kind != KeyEventKind::Press {
            return;
        }
        if key.code == KeyCode::Char('q') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.quit = self.save_lab();
            return;
        }
        if self.picker.is_some() {
            self.handle_picker_key(key);
            return;
        }
        if self.confirm_finish {
            match key.code {
                KeyCode::Enter => self.handle_action(Action::ConfirmFinish),
                KeyCode::Esc => self.confirm_finish = false,
                _ => {}
            }
            return;
        }
        if self.confirm_delete.is_some() {
            match key.code {
                KeyCode::Enter => self.handle_action(Action::ConfirmDelete),
                KeyCode::Esc => self.confirm_delete = None,
                _ => {}
            }
            return;
        }
        if let Some(preview) = self.diagram_preview.as_mut() {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => self.diagram_preview = None,
                KeyCode::Left | KeyCode::Up => {
                    preview.selected = preview.selected.saturating_sub(1);
                }
                KeyCode::Right | KeyCode::Down => {
                    preview.selected =
                        (preview.selected + 1).min(preview.rows.len().saturating_sub(1));
                }
                KeyCode::Char('t') if self.image_picker.is_some() => preview.table = !preview.table,
                _ => {}
            }
            return;
        }
        if self.history_preview.is_some() {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => self.history_preview = None,
                KeyCode::Up => {
                    self.history_preview_scroll = self.history_preview_scroll.saturating_sub(1);
                }
                KeyCode::Down => {
                    self.history_preview_scroll = self.history_preview_scroll.saturating_add(1);
                }
                KeyCode::PageUp => {
                    self.history_preview_scroll = self.history_preview_scroll.saturating_sub(8);
                }
                KeyCode::PageDown => {
                    self.history_preview_scroll = self.history_preview_scroll.saturating_add(8);
                }
                KeyCode::Home => self.history_preview_scroll = 0,
                _ => {}
            }
            return;
        }
        if self.command_help.is_some() {
            if matches!(key.code, KeyCode::Esc | KeyCode::Enter) {
                self.command_help = None;
            }
            return;
        }
        if self.session_error.is_some() {
            match key.code {
                KeyCode::Enter => self.handle_action(Action::Retry),
                KeyCode::Esc => self.session_error = None,
                _ => {}
            }
            return;
        }
        if self.tab == Tab::Study && self.thinking.code && self.view.is_some() {
            if self.lab_load_failed && self.focus == Focus::Thinking && key.code != KeyCode::Esc {
                return;
            }
            match key.code {
                KeyCode::F(5) => {
                    self.run_lab();
                    return;
                }
                KeyCode::Char('s') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    if self.save_lab() && !self.lab_load_failed {
                        self.toast("Code saved.");
                    }
                    return;
                }
                KeyCode::PageDown => {
                    if self.focus == Focus::Thinking {
                        self.lab_scroll = self.lab_scroll.saturating_add(2);
                    } else {
                        self.body_scroll = self.body_scroll.saturating_add(4);
                    }
                    return;
                }
                KeyCode::PageUp => {
                    if self.focus == Focus::Thinking {
                        self.lab_scroll = self.lab_scroll.saturating_sub(2);
                    } else {
                        self.body_scroll = self.body_scroll.saturating_sub(4);
                    }
                    return;
                }
                KeyCode::Tab if self.focus == Focus::Thinking => {
                    self.thinking.insert_str("    ");
                    return;
                }
                KeyCode::Enter if self.focus == Focus::Thinking => {
                    self.thinking.new_code_line();
                    return;
                }
                _ => {}
            }
        }
        if key.code == KeyCode::Tab {
            if self.focus == Focus::Goal && self.goal.text().trim_start().starts_with('/') {
                self.complete_slash_command();
            } else {
                self.cycle_focus(!key.modifiers.contains(KeyModifiers::SHIFT));
            }
            return;
        }
        if key.code == KeyCode::Esc {
            self.focus = Focus::None;
            return;
        }
        if key.code == KeyCode::Char('s') && key.modifiers.contains(KeyModifiers::CONTROL) {
            if self.tab == Tab::Settings {
                self.handle_action(Action::SettingsSave);
            }
            return;
        }
        if self.dictation_recorder.is_some() {
            if key.code == KeyCode::Char(' ') {
                self.stop_dictation();
            }
            return;
        }
        if self.dictation_insert.is_some() || self.dictation_busy {
            return;
        }
        if key.code == KeyCode::Char(' ')
            && !self.thinking.code
            && self.config.dictation.enabled
            && self.handle_dictation_space()
        {
            return;
        }

        match self.focus {
            Focus::Goal => {
                if key.code == KeyCode::Enter && self.goal.text().trim_start().starts_with('/') {
                    self.submit_slash_command();
                    return;
                }
                self.goal.handle_key(key);
                return;
            }
            Focus::Thinking => {
                self.thinking.handle_key(key);
                return;
            }
            Focus::Setting(SettingsField::Provider)
                if matches!(key.code, KeyCode::Up | KeyCode::Down) =>
            {
                let names = self.provider_names();
                let current = self.settings.provider.text();
                let index = names.iter().position(|n| n == &current).map_or(0, |i| {
                    if key.code == KeyCode::Up {
                        (i + names.len() - 1) % names.len()
                    } else {
                        (i + 1) % names.len()
                    }
                });
                self.handle_action(Action::LoadProvider(names[index].clone()));
                return;
            }
            Focus::Setting(SettingsField::Effort) => {
                match key.code {
                    KeyCode::Left | KeyCode::Down => {
                        self.settings.effort_index = self.settings.effort_index.saturating_sub(1);
                    }
                    KeyCode::Right | KeyCode::Up => {
                        self.settings.effort_index =
                            (self.settings.effort_index + 1).min(EFFORT_LEVELS.len() - 1);
                    }
                    _ => {}
                }
                return;
            }
            Focus::Setting(SettingsField::Dictation) => {
                if matches!(
                    key.code,
                    KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Left | KeyCode::Right
                ) {
                    self.settings.dictation_enabled = !self.settings.dictation_enabled;
                }
                return;
            }
            Focus::Setting(field) => {
                if key.code == KeyCode::Enter && !matches!(field, SettingsField::Mcp) {
                    self.cycle_focus(true);
                    return;
                }
                if let Some(input) = self.settings.field_mut(field) {
                    input.handle_key(key);
                }
                return;
            }
            Focus::None => {}
        }

        if self.busy {
            return;
        }

        match self.tab {
            Tab::Study => {
                if key.code == KeyCode::Delete {
                    self.handle_action(Action::DeleteSelected);
                    return;
                }
                if self.view.is_none() {
                    match key.code {
                        KeyCode::Up => {
                            self.study_tree_selected = self.study_tree_selected.saturating_sub(1);
                        }
                        KeyCode::Down => {
                            if self.study_tree_selected + 1 < self.tree_rows.len() {
                                self.study_tree_selected += 1;
                            }
                        }
                        KeyCode::Enter => {
                            self.select_study_tree_row(self.study_tree_selected);
                        }
                        _ => {}
                    }
                    return;
                }
                if let Some(view) = &self.view {
                    let has_question = view.question.is_some();
                    if let KeyCode::Char(character) = key.code
                        && has_question
                        && let Some(digit) = character.to_digit(10)
                        && (1..=4).contains(&digit)
                    {
                        self.selected_option = Some(digit as usize - 1);
                        return;
                    }
                    match key.code {
                        KeyCode::Enter => {
                            if has_question {
                                if self.selected_option.is_some() {
                                    self.handle_action(Action::Submit);
                                } else {
                                    self.toast("Choose one of the four answers.");
                                }
                            } else if !view.done {
                                self.handle_action(Action::Continue);
                            }
                        }
                        KeyCode::Left if has_question => {
                            self.confidence = self.confidence.saturating_sub(5);
                        }
                        KeyCode::Right if has_question => {
                            self.confidence = (self.confidence + 5).min(100);
                        }
                        KeyCode::PageUp => self.body_scroll = self.body_scroll.saturating_sub(5),
                        KeyCode::PageDown => self.body_scroll = self.body_scroll.saturating_add(5),
                        KeyCode::Home => self.body_scroll = 0,
                        _ => {}
                    }
                }
            }
            Tab::Library => match key.code {
                KeyCode::Delete => self.handle_action(Action::DeleteSelected),
                KeyCode::Char('s') => self.handle_action(Action::Docker(Operation::Start)),
                KeyCode::Char('x') => self.handle_action(Action::Docker(Operation::Stop)),
                KeyCode::Char('r') => self.handle_action(Action::Docker(Operation::Status)),
                KeyCode::Up => self.move_library(-1),
                KeyCode::Down => self.move_library(1),
                KeyCode::Enter => {
                    if let Some(row) = self.tree_rows.get(self.library_selected) {
                        match row {
                            TreeRow::Docker(_) => {
                                self.handle_action(Action::Docker(Operation::Status));
                            }
                            TreeRow::Lesson { .. } => self.handle_action(Action::ResumeLibrary),
                            TreeRow::Subject { .. } => self.handle_action(Action::StudyLibrary),
                        }
                    }
                }
                KeyCode::PageUp => {
                    self.library_scroll = self.library_scroll.saturating_sub(6);
                }
                KeyCode::PageDown => self.library_scroll = self.library_scroll.saturating_add(6),
                _ => {}
            },
            Tab::Review => match key.code {
                KeyCode::Up => self.move_review(-1),
                KeyCode::Down => self.move_review(1),
                KeyCode::Enter => self.handle_action(Action::ResumeReview),
                KeyCode::PageUp => self.review_scroll = self.review_scroll.saturating_sub(6),
                KeyCode::PageDown => self.review_scroll = self.review_scroll.saturating_add(6),
                _ => {}
            },
            Tab::Map => match key.code {
                KeyCode::Up => self.move_map(-1),
                KeyCode::Down => self.move_map(1),
                KeyCode::Enter => self.handle_action(Action::StudyMapSubject),
                KeyCode::PageUp => self.map_scroll = self.map_scroll.saturating_sub(6),
                KeyCode::PageDown => self.map_scroll = self.map_scroll.saturating_add(6),
                _ => {}
            },
            Tab::Settings => match key.code {
                KeyCode::PageUp => self.settings_scroll = self.settings_scroll.saturating_sub(6),
                KeyCode::PageDown => self.settings_scroll = self.settings_scroll.saturating_add(6),
                _ => {}
            },
        }
    }

    fn handle_paste(&mut self, text: &str) {
        if self.tab == Tab::Study && self.session_tx.is_none() && self.attach_pasted_files(text) {
            return;
        }
        match self.focus {
            Focus::Goal => self.goal.insert_str(text),
            Focus::Thinking if self.lab_load_failed => {}
            Focus::Thinking => self.thinking.insert_str(text),
            Focus::Setting(field) => {
                if let Some(input) = self.settings.field_mut(field) {
                    input.insert_str(text);
                }
            }
            Focus::None => {}
        }
    }

    fn attach_pasted_files(&mut self, text: &str) -> bool {
        let paths = parse_dropped_paths(text);
        if paths.is_empty() {
            return false;
        }
        let mut added = 0;
        for path in paths {
            if self.add_attachment(&path) {
                added += 1;
            }
        }
        if added == 0 {
            return false;
        }
        self.toast(format!("Attached {added} file(s)."));
        true
    }

    fn add_attachment(&mut self, path: &Path) -> bool {
        let path = expand_tilde(&path.display().to_string());
        if !path.is_file() || !supported_lesson_file(&path) {
            self.toast(format!("Unsupported file: {}", path.display()));
            return false;
        }
        if self.attachments.iter().any(|existing| existing == &path) {
            return false;
        }
        if self.attachments.len() >= 12 {
            self.toast("At most 12 files can be attached.");
            return false;
        }
        self.attachments.push(path);
        true
    }

    fn handle_picker_key(&mut self, key: KeyEvent) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        match key.code {
            KeyCode::Esc => self.picker = None,
            KeyCode::Up => picker.move_up(),
            KeyCode::Down => picker.move_down(),
            KeyCode::PageUp => {
                for _ in 0..6 {
                    picker.move_up();
                }
            }
            KeyCode::PageDown => {
                for _ in 0..6 {
                    picker.move_down();
                }
            }
            KeyCode::Enter => {
                let selection = picker.enter_current();
                if let Some(path) = selection {
                    self.picker = None;
                    if self.add_attachment(&path) {
                        self.toast("File attached.");
                    }
                }
            }
            _ => {}
        }
    }

    fn text_input_at(&self, point: (u16, u16)) -> Option<Focus> {
        if self.tab == Tab::Study && self.view.is_none() && self.goal.contains(point) {
            return Some(Focus::Goal);
        }
        if self.tab == Tab::Study
            && self
                .view
                .as_ref()
                .is_some_and(|view| view.question.is_some() || view.lab.is_some())
            && self.thinking.contains(point)
        {
            return Some(Focus::Thinking);
        }
        if self.tab == Tab::Settings {
            for field in SettingsField::ALL {
                if self.hitboxes.iter().any(|h| {
                    matches!(h.action, Action::Focus(Focus::Setting(f)) if f == field)
                        && contains(h.rect, point)
                }) && self
                    .settings
                    .field(field)
                    .is_some_and(|input| input.contains(point))
                {
                    return Some(Focus::Setting(field));
                }
            }
        }
        None
    }

    fn input_mut(&mut self, focus: Focus) -> Option<&mut TextInput> {
        match focus {
            Focus::Goal => Some(&mut self.goal),
            Focus::Thinking => Some(&mut self.thinking),
            Focus::Setting(field) => self.settings.field_mut(field),
            Focus::None => None,
        }
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) {
        self.mouse_pos = (mouse.column, mouse.row);
        if matches!(
            mouse.kind,
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
        ) {
            if let Some(preview) = self.diagram_preview.as_mut() {
                if preview.table && !preview.rows.is_empty() {
                    preview.selected = move_index(
                        preview.selected,
                        preview.rows.len(),
                        if matches!(mouse.kind, MouseEventKind::ScrollUp) {
                            -1
                        } else {
                            1
                        },
                    );
                    return;
                }
                if matches!(mouse.kind, MouseEventKind::ScrollUp) {
                    preview.zoom = (preview.zoom * 1.15).min(4.0);
                } else {
                    preview.zoom = (preview.zoom / 1.15).max(0.5);
                }
                self.diagram_preview_cache = None;
                return;
            }
            if self.history_preview.is_some() {
                let step = if matches!(mouse.kind, MouseEventKind::ScrollUp) {
                    -2
                } else {
                    2
                };
                self.history_preview_scroll = scroll_by(self.history_preview_scroll, step);
                return;
            }
        }
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.dragging_slider = false;
                self.dragging_text = false;
                if self.picker.is_some()
                    || self.confirm_finish
                    || self.confirm_delete.is_some()
                    || self.diagram_preview.is_some()
                    || self.history_preview.is_some()
                    || self.command_help.is_some()
                    || self.session_error.is_some()
                {
                    let point = (mouse.column, mouse.row);
                    if let Some(hit) = self
                        .modal_hitboxes
                        .iter()
                        .rev()
                        .find(|hit| contains(hit.rect, point))
                    {
                        let action = hit.action.clone();
                        self.handle_action(action);
                    }
                    return;
                }
                let point = (mouse.column, mouse.row);
                if let Some(focus) = self.text_input_at(point) {
                    if self.focus != focus
                        && let Some(previous) = self.input_mut(self.focus)
                    {
                        previous.clear_selection();
                    }
                    self.focus = focus;
                    self.dragging_text = true;
                    if let Some(input) = self.input_mut(focus) {
                        input.set_cursor_from_point(mouse.column, mouse.row, false);
                    }
                    return;
                }
                if self.tab == Tab::Map
                    && self
                        .map_visual_rect
                        .is_some_and(|rect| contains(rect, point))
                {
                    if let Some(hit) = self.hitboxes.iter().rev().find(|hit| {
                        contains(hit.rect, point)
                            && matches!(hit.action, Action::MapLesson(_) | Action::MapSubject(_))
                    }) {
                        let action = hit.action.clone();
                        self.handle_action(action);
                        return;
                    }
                    self.dragging_map = true;
                    self.map_last_mouse = point;
                    return;
                }
                if let Some(rect) = self.slider_rect
                    && contains(rect, point)
                {
                    self.dragging_slider = true;
                    self.set_confidence_from_x(mouse.column);
                    return;
                }
                if let Some(hit) = self
                    .hitboxes
                    .iter()
                    .rev()
                    .find(|hit| contains(hit.rect, point))
                {
                    let action = hit.action.clone();
                    self.handle_action(action);
                } else {
                    if let Some(input) = self.input_mut(self.focus) {
                        input.clear_selection();
                    }
                    self.focus = Focus::None;
                }
            }
            MouseEventKind::Drag(MouseButton::Left) if self.dragging_text => {
                if let Some(input) = self.input_mut(self.focus) {
                    input.set_cursor_from_point(mouse.column, mouse.row, true);
                }
            }
            MouseEventKind::Drag(MouseButton::Left) if self.dragging_map => {
                let dx = f32::from(mouse.column) - f32::from(self.map_last_mouse.0);
                let dy = f32::from(mouse.row) - f32::from(self.map_last_mouse.1);
                self.map_pan.0 -= dx / self.map_zoom;
                self.map_pan.1 -= dy / self.map_zoom;
                self.map_last_mouse = (mouse.column, mouse.row);
            }
            MouseEventKind::Drag(MouseButton::Left) if self.dragging_slider => {
                self.set_confidence_from_x(mouse.column);
            }
            MouseEventKind::Up(MouseButton::Left) => {
                self.dragging_slider = false;
                self.dragging_text = false;
                self.dragging_map = false;
            }
            MouseEventKind::ScrollUp => self.scroll_active(-1),
            MouseEventKind::ScrollDown => self.scroll_active(1),
            _ => {}
        }
    }

    fn set_confidence_from_x(&mut self, x: u16) {
        let Some(bar) = self.slider_bar_rect else {
            return;
        };
        if bar.width == 0 {
            return;
        }
        let relative = x.saturating_sub(bar.x).min(bar.width.saturating_sub(1));
        let span = bar.width.saturating_sub(1);
        self.confidence = if span == 0 {
            if x >= bar.x { 100 } else { 0 }
        } else {
            ((u32::from(relative) * 100) / u32::from(span)).min(100) as u8
        };
    }

    fn scroll_active(&mut self, direction: i32) {
        if let Some(picker) = self.picker.as_mut() {
            if direction < 0 {
                picker.move_up();
            } else {
                picker.move_down();
            }
            return;
        }
        let step = if direction < 0 { -3 } else { 3 };
        match self.tab {
            Tab::Study if self.view.is_some() => {
                if self
                    .study_history_rect
                    .is_some_and(|rect| contains(rect, self.mouse_pos))
                {
                    self.study_history_scroll = scroll_by(self.study_history_scroll, step);
                } else if self
                    .study_tree_rect
                    .is_some_and(|rect| contains(rect, self.mouse_pos))
                {
                    self.study_tree_selected = move_index(
                        self.study_tree_selected,
                        self.tree_rows.len(),
                        if direction < 0 { -1 } else { 1 },
                    );
                } else {
                    self.body_scroll = scroll_by(self.body_scroll, step);
                }
            }
            Tab::Library => {
                if self
                    .library_list_rect
                    .is_some_and(|rect| contains(rect, self.mouse_pos))
                {
                    self.move_library(if direction < 0 { -1 } else { 1 });
                } else {
                    self.library_scroll = scroll_by(self.library_scroll, step);
                }
            }
            Tab::Review => {
                if self
                    .review_list_rect
                    .is_some_and(|rect| contains(rect, self.mouse_pos))
                {
                    self.move_review(if direction < 0 { -1 } else { 1 });
                } else {
                    self.review_scroll = scroll_by(self.review_scroll, step);
                }
            }
            Tab::Map => {
                if self
                    .map_list_rect
                    .is_some_and(|rect| contains(rect, self.mouse_pos))
                {
                    self.move_map(if direction < 0 { -1 } else { 1 });
                } else if self
                    .map_visual_rect
                    .is_some_and(|rect| contains(rect, self.mouse_pos))
                {
                    if direction < 0 {
                        self.map_zoom = (self.map_zoom * 1.12).min(2.5);
                    } else {
                        self.map_zoom = (self.map_zoom / 1.12).max(0.5);
                    }
                } else {
                    self.map_scroll = scroll_by(self.map_scroll, step);
                }
            }
            Tab::Settings => {
                self.settings_scroll = scroll_by(self.settings_scroll, step * 2);
            }
            Tab::Study => {
                if self
                    .study_tree_rect
                    .is_some_and(|rect| contains(rect, self.mouse_pos))
                {
                    self.study_tree_selected = move_index(
                        self.study_tree_selected,
                        self.tree_rows.len(),
                        if direction < 0 { -1 } else { 1 },
                    );
                }
            }
        }
    }

    fn handle_action(&mut self, action: Action) {
        match action {
            Action::Tab(tab) => {
                self.tab = tab;
                self.focus = Focus::None;
                match tab {
                    Tab::Library => {
                        self.refresh_library().ok();
                        self.load_library_preview(self.library_selected).ok();
                    }
                    Tab::Review => {
                        self.refresh_review().ok();
                    }
                    Tab::Map => {
                        self.refresh_map().ok();
                    }
                    Tab::Settings => {
                        self.refresh_reasoning_preview();
                        self.settings_scroll = 0;
                    }
                    Tab::Study => {}
                }
            }
            Action::Focus(focus) => self.focus = focus,
            Action::Option(index) => {
                if !self.busy
                    && self
                        .view
                        .as_ref()
                        .is_some_and(|view| view.question.is_some())
                {
                    self.selected_option = Some(index);
                }
            }
            Action::Docker(op) => {
                if let Some(TreeRow::Docker(env)) =
                    self.tree_rows.get(self.library_selected).cloned()
                {
                    if op == Operation::Delete {
                        self.confirm_delete = Some(DeleteTarget::Docker(env));
                    } else {
                        self.manage_docker(env, op);
                    }
                }
            }
            Action::OpenDocker => {
                if let Some(view) = &self.view
                    && let Some((_, lab)) = &view.lab
                {
                    let env = Environment::new(&view.lesson_path, &lab.language);
                    if let Ok(lesson) = self.store.load_lesson_at(&view.lesson_path) {
                        self.expanded.insert(lesson.subject_slug);
                    }
                    self.refresh_library().ok();
                    if let Some(index) = self
                        .tree_rows
                        .iter()
                        .position(|r| matches!(r,TreeRow::Docker(e) if e==&env))
                    {
                        self.select_study_tree_row(index);
                    } else {
                        self.toast("Lab not found in the library.");
                    }
                }
            }
            Action::RunLab => self.run_lab(),
            Action::Submit => {
                if let (Some(view), Some(chosen)) = (&self.view, self.selected_option)
                    && view.question.is_some()
                {
                    self.send_command(
                        Command::Answer {
                            chosen,
                            confidence: self.confidence,
                            thinking: self.thinking.text(),
                        },
                        "Checking your answer...",
                    );
                }
            }
            Action::Continue => {
                if !self.busy
                    && self.view.as_ref().is_some_and(|view| !view.done)
                    && self.save_lab()
                {
                    self.send_command(Command::Continue, "Continuing...");
                }
            }
            Action::Hint => {
                if !self.busy {
                    self.send_command(Command::Hint, "Choosing a hint...");
                }
            }
            Action::Finish => {
                self.confirm_finish = true;
            }
            Action::ConfirmFinish => {
                if !self.save_lab() {
                    return;
                }
                self.confirm_finish = false;
                self.send_command(Command::Finish, "Wrapping up...");
            }
            Action::DeleteSelected => self.request_delete_selected(),
            Action::ConfirmDelete => self.confirm_delete_selected(),
            Action::MapLesson(id) => self.select_map_lesson(&id),
            Action::MapSubject(index) => {
                self.visual_mode = VisualMode::Lesson;
                self.map_zoom = 1.0;
                self.map_pan = (0.0, 0.0);
                self.select_map(index);
            }
            Action::OpenQuestionDiagram => self.open_question_diagram(),
            Action::CloseDiagramPreview => self.diagram_preview = None,
            Action::HistoryQuestion(index) => {
                if let Some(record) = self
                    .view
                    .as_ref()
                    .and_then(|view| view.history.get(index))
                    .cloned()
                {
                    self.history_preview = Some(record);
                    self.history_preview_scroll = 0;
                }
            }
            Action::CloseHistoryPreview => self.history_preview = None,
            Action::CloseCommandHelp => self.command_help = None,
            Action::EffortSet(index) => {
                self.settings.effort_index = index.min(EFFORT_LEVELS.len() - 1);
            }
            Action::ToggleDictation => {
                self.settings.dictation_enabled = !self.settings.dictation_enabled;
            }
            Action::CancelModal => {
                self.confirm_finish = false;
                self.confirm_delete = None;
                self.diagram_preview = None;
                self.picker = None;
            }
            Action::NewLesson => {
                self.session_tx = None;
                self.thinking.code = false;
                self.view = None;
                self.busy = false;
                self.session_error = None;
                self.selected_option = None;
                self.thinking.clear();
                self.hint_text = None;
                self.goal.clear();
                self.attachments.clear();
                self.subject_override = None;
                self.pending_start = None;
                self.tab = Tab::Study;
                self.focus = Focus::Goal;
                self.refresh_library().ok();
            }
            Action::NextLesson => {
                if let Some(path) = self
                    .view
                    .as_ref()
                    .and_then(|view| view.next_lesson_path.clone())
                {
                    self.resume_lesson(&path);
                }
            }
            Action::MorePractice => {
                self.send_command(Command::MorePractice, "Building a fresh practice set...");
            }
            Action::StartLesson => self.start_new_lesson(),
            Action::AttachFiles => {
                let start = self
                    .attachments
                    .last()
                    .and_then(|path| path.parent())
                    .map_or_else(
                        || dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")),
                        Path::to_path_buf,
                    );
                self.picker = Some(FilePicker::new(&start));
            }
            Action::RemoveAttachment(index) => {
                if index < self.attachments.len() {
                    self.attachments.remove(index);
                }
            }
            Action::ClearSubjectOverride => {
                self.subject_override = None;
            }
            Action::OpenSettings => {
                self.tab = Tab::Settings;
                self.focus = Focus::None;
            }
            Action::SettingsSave => self.save_settings(),
            Action::SettingsTest => self.test_connection(),
            Action::SettingsClearKey => self.clear_stored_key(),
            Action::VisualMode(mode) => {
                self.visual_mode = mode;
                self.map_zoom = 1.0;
                self.map_pan = (0.0, 0.0);
            }
            Action::LoadProvider(name) => {
                if let Some(provider) = self
                    .config
                    .providers
                    .get(&name)
                    .cloned()
                    .or_else(|| crate::config::preset(&name))
                {
                    self.settings.provider.set_text(&name);
                    self.settings.kind.set_text(match provider.kind {
                        crate::config::ApiKind::Openai => "openai",
                        crate::config::ApiKind::Anthropic => "anthropic",
                    });
                    self.settings.base_url.set_text(&provider.base_url);
                    self.settings.model.set_text(&provider.model);
                    self.settings.effort_index = EFFORT_LEVELS
                        .iter()
                        .position(|level| level.eq_ignore_ascii_case(provider.effort.trim()))
                        .unwrap_or(0);
                    self.settings.key_env.set_text(&provider.api_key_env);
                    self.settings.key_file.set_text(&provider.api_key_file);
                    self.settings.api_key.clear();
                    self.settings_ok = true;
                    self.settings_status = if provider.model.is_empty() {
                        format!("{name} · Enter a model ID and verify the endpoint before saving.")
                    } else {
                        format!("{name} · {} · Unsaved", provider.base_url)
                    };
                    self.focus = Focus::Setting(SettingsField::Provider);
                }
            }
            Action::StudyTreeRow(index) => self.select_study_tree_row(index),
            Action::TreeRow(index) => {
                if let Err(error) = self.select_tree_row(index) {
                    self.toast(format!("Could not open that item: {error:#}"));
                }
            }
            Action::ReviewRow(index) => self.select_review(index),
            Action::MapRow(index) => self.select_map(index),
            Action::ResumeLibrary => {
                if let Some(TreeRow::Lesson { summary }) = self.tree_rows.get(self.library_selected)
                {
                    let path = summary.path.clone();
                    self.resume_lesson(&path);
                }
            }
            Action::StudyLibrary => {
                if let Some(row) = self.tree_rows.get(self.library_selected) {
                    let title = match row {
                        TreeRow::Docker(_) => None,
                        TreeRow::Subject { title, .. } => Some(title.clone()),
                        TreeRow::Lesson { summary } => Some(summary.subject_title.clone()),
                    };
                    if let Some(title) = title {
                        self.subject_override = Some(title);
                        self.tab = Tab::Study;
                        self.focus = Focus::Goal;
                    }
                }
            }
            Action::StudyMapSubject => {
                if let Some(node) = self.graph.nodes.get(self.map_selected) {
                    self.subject_override = Some(node.title.clone());
                    self.tab = Tab::Study;
                    self.focus = Focus::Goal;
                }
            }
            Action::ResumeReview => {
                if let Some(summary) = self.reviews.get(self.review_selected) {
                    let path = summary.path.clone();
                    self.resume_lesson(&path);
                }
            }
            Action::RefreshLibrary => {
                if let Err(error) = self.refresh_library() {
                    self.toast(format!("Could not refresh the library: {error:#}"));
                }
            }
            Action::RefreshReview => {
                if let Err(error) = self.refresh_review() {
                    self.toast(format!("Could not refresh sessions: {error:#}"));
                }
            }
            Action::RefreshMap => {
                if let Err(error) = self.refresh_map() {
                    self.toast(format!("Could not refresh the map: {error:#}"));
                }
            }
            Action::PickerEntry(index) => {
                if let Some(picker) = self.picker.as_mut() {
                    picker.index = index.min(picker.entries.len().saturating_sub(1));
                    if picker.current().is_some_and(|entry| entry.is_dir) {
                        picker.enter_current();
                    }
                }
            }
            Action::PickerConfirm => {
                if let Some(picker) = self.picker.as_ref()
                    && let Some(entry) = picker.current()
                    && !entry.is_dir
                {
                    let path = entry.path.clone();
                    self.picker = None;
                    if self.add_attachment(&path) {
                        self.toast("File attached.");
                    }
                }
            }
            Action::PickerCancel => self.picker = None,
            Action::Retry => {
                self.session_error = None;
                if self.session_tx.is_some() {
                    self.send_command(Command::Prepare, "Trying again...");
                }
            }
            Action::DismissError => self.session_error = None,
        }
    }

    fn send_command(&mut self, command: Command, status: &str) {
        if self.busy {
            return;
        }
        let Some(sender) = &self.session_tx else {
            self.toast("Open a lesson first.");
            return;
        };
        match sender.try_send(command) {
            Ok(()) => {
                self.busy = true;
                status.clone_into(&mut self.busy_status);
                self.session_error = None;
            }
            Err(_) => self.toast("The session is busy. Wait for it to finish."),
        }
    }

    fn complete_slash_command(&mut self) {
        let input = self.goal.text();
        let body = input.trim().trim_start_matches('/');
        if body.contains(char::is_whitespace) {
            return;
        }
        let command = body.to_lowercase();
        let Some((name, _)) = SLASH_COMMANDS
            .iter()
            .find(|(name, _)| name.starts_with(&command))
        else {
            return;
        };
        self.goal.set_text(&format!("/{name} "));
    }

    fn submit_slash_command(&mut self) -> bool {
        let input = self.goal.text();
        if !input.trim_start().starts_with('/') {
            return false;
        }
        self.goal.clear();
        if let Err(error) = self.run_slash_command(&input) {
            self.toast(format!("{error:#}"));
        }
        true
    }

    fn run_slash_command(&mut self, input: &str) -> Result<()> {
        let body = input.trim().trim_start_matches('/');
        let mut parts = body.splitn(2, char::is_whitespace);
        let command = parts.next().unwrap_or("").trim().to_lowercase();
        let argument = parts.next().unwrap_or("").trim().to_owned();
        match command.as_str() {
            "help" => {
                self.command_help = Some(command_help_text(&self.config));
            }
            "status" => {
                self.command_help = Some(format!(
                    "{}\n\n{}",
                    self.provider_status(),
                    self.dictation_status()
                ));
            }
            "model" | "models" => {
                if argument.is_empty() {
                    self.command_help = Some(format!(
                        "{}\n\nUsage: /model <model-id>\nOpenCode examples: deepseek-v4.1-flash, deepseek-v4-pro, hy4-flash-free",
                        self.provider_status()
                    ));
                } else {
                    self.set_model(&argument)?;
                }
            }
            "provider" => {
                if argument.is_empty() {
                    let names = self
                        .config
                        .providers
                        .keys()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.command_help = Some(format!(
                        "{}\n\nConfigured providers: {names}\nUsage: /provider <name>",
                        self.provider_status()
                    ));
                } else {
                    self.set_provider(&argument)?;
                }
            }
            "effort" => {
                if argument.is_empty() {
                    self.command_help = Some(format!(
                        "{}\n\nUsage: /effort auto|low|medium|high|xhigh|max",
                        self.provider_status()
                    ));
                } else {
                    self.set_effort(&argument)?;
                }
            }
            "dictation" => {
                self.run_dictation_command(&argument)?;
            }
            "" => bail!("type /help for commands"),
            other => bail!("unknown command /{other}; type /help"),
        }
        Ok(())
    }

    fn provider_status(&self) -> String {
        let provider = self.config.active();
        let model = provider.map_or("", |provider| provider.model.as_str());
        let effort = provider
            .map(|provider| provider.effort.trim())
            .filter(|effort| !effort.is_empty())
            .unwrap_or("auto");
        format!(
            "Provider: {}\nModel: {}\nEffort: {}",
            self.config.provider, model, effort
        )
    }

    fn set_model(&mut self, model: &str) -> Result<()> {
        let model = model.trim();
        if model.is_empty() {
            bail!("model id cannot be empty");
        }
        let mut config = self.config.clone();
        model.clone_into(&mut config.active_mut().model);
        self.apply_provider_config(config, &format!("Model set to {model}."))
    }

    fn set_effort(&mut self, effort: &str) -> Result<()> {
        let effort = effort.trim().to_lowercase();
        if !matches!(
            effort.as_str(),
            "auto" | "low" | "medium" | "high" | "xhigh" | "max"
        ) {
            bail!("effort must be auto, low, medium, high, xhigh, or max");
        }
        let mut config = self.config.clone();
        config.active_mut().effort = if effort == "auto" {
            String::new()
        } else {
            effort.clone()
        };
        self.apply_provider_config(config, &format!("Effort set to {effort}."))
    }

    fn set_provider(&mut self, name: &str) -> Result<()> {
        let name = name.trim();
        if !self.config.providers.contains_key(name) {
            bail!("provider {name} is not configured");
        }
        let mut config = self.config.clone();
        name.clone_into(&mut config.provider);
        self.apply_provider_config(config, &format!("Provider set to {name}."))
    }

    fn run_dictation_command(&mut self, argument: &str) -> Result<()> {
        let mut parts = argument.splitn(2, char::is_whitespace);
        let action = parts.next().unwrap_or("").trim().to_lowercase();
        let value = parts.next().unwrap_or("").trim().to_owned();
        match action.as_str() {
            "" => {
                self.command_help = Some(format!(
                    "{}\n\nUsage: /dictation on|off\n       /dictation model <id>\n       /dictation command <shell command with {{audio}} and optional {{model}}>",
                    self.dictation_status()
                ));
            }
            "on" | "off" => {
                let enabled = action == "on";
                self.set_dictation(enabled)?;
                self.toast(if enabled {
                    "Dictation enabled. Hold space for one second in the goal or thinking box."
                } else {
                    "Dictation disabled."
                });
            }
            "model" => {
                if value.is_empty() {
                    bail!("usage: /dictation model <id>");
                }
                let mut config = self.config.clone();
                config.dictation.model.clone_from(&value);
                config.save(&self.paths)?;
                self.config = config;
                self.toast(format!("Dictation model set to {value}."));
            }
            "command" => {
                if value.is_empty() {
                    bail!("usage: /dictation command <shell command>");
                }
                let mut config = self.config.clone();
                config.dictation.command.clone_from(&value);
                config.save(&self.paths)?;
                self.config = config;
                self.toast("Dictation command updated.");
            }
            other => bail!("unknown dictation action {other:?}; use on, off, model, or command"),
        }
        Ok(())
    }

    fn set_dictation(&mut self, enabled: bool) -> Result<()> {
        let mut config = self.config.clone();
        config.dictation.enabled = enabled;
        config.save(&self.paths)?;
        self.config = config;
        self.settings.dictation_enabled = enabled;
        if !enabled {
            self.dictation_target = None;
            self.dictation_insert = None;
            self.dictation_live = None;
            self.dictation_stream.take();
            self.dictation_recorder.take();
            if let Some(mut server) = self.dictation_server.take() {
                let _ = server.kill();
            }
        }
        Ok(())
    }

    fn dictation_status(&self) -> String {
        format!(
            "Dictation: {}\nModel: {}\nCommand: {}",
            if self.config.dictation.enabled {
                "on"
            } else {
                "off"
            },
            self.config.dictation.model,
            self.config.dictation.command
        )
    }

    fn apply_provider_config(&mut self, config: Config, message: &str) -> Result<()> {
        let tutor = build_tutor(&config, &self.secrets)?;
        config.save(&self.paths)?;
        self.config = config;
        self.tutor = Some(tutor);
        self.settings = SettingsForm::from_config(&self.config);
        self.toast(message.to_owned());
        Ok(())
    }

    fn start_new_lesson(&mut self) {
        if self.busy {
            return;
        }
        if self.submit_slash_command() {
            return;
        }
        let Some(tutor) = self.tutor.clone() else {
            self.toast("Set up a model provider in Settings first.");
            self.tab = Tab::Settings;
            return;
        };
        let goal = self.goal.text().trim().to_owned();
        if goal.is_empty() {
            self.toast("Add a goal first.");
            return;
        }
        self.busy = true;
        "Reading attachments...".clone_into(&mut self.busy_status);
        let mut attachments = Vec::new();
        for path in &self.attachments {
            match read_lesson_file(path) {
                Ok(text) => {
                    let name = path.file_name().map_or_else(
                        || path.display().to_string(),
                        |name| name.to_string_lossy().to_string(),
                    );
                    attachments.push((name, text));
                }
                Err(error) => {
                    self.busy = false;
                    self.toast(format!("Could not read {}: {error:#}", path.display()));
                    return;
                }
            }
        }
        let pending = PendingStart {
            goal: goal.clone(),
            attachments,
        };
        if let Some(subject) = self.subject_override.clone() {
            if let Err(error) = self.finish_start(&subject, "", &pending) {
                self.toast(format!("Could not start the lesson: {error:#}"));
            }
            return;
        }
        let existing_subjects = self
            .store
            .list_subjects()
            .unwrap_or_default()
            .into_iter()
            .map(|subject| subject.title)
            .collect();
        let imported = pending
            .attachments
            .iter()
            .map(|(_, text)| text.as_str())
            .collect::<Vec<_>>()
            .join("\n\n---\n\n")
            .chars()
            .take(6000)
            .collect::<String>();
        self.pending_start = Some(pending);
        self.busy = true;
        "Choosing a subject...".clone_into(&mut self.busy_status);
        self.session_error = None;
        let ui = self.ui_tx.clone();
        tokio::spawn(async move {
            let result = tutor
                .choose_subject(SubjectRequest {
                    goal,
                    imported: Some(imported),
                    existing_subjects,
                })
                .await
                .map_err(|error| format!("{error:#}"));
            let _ = ui.send(UiEvent::SubjectChosen(result)).await;
        });
    }

    fn finish_start(
        &mut self,
        subject_title: &str,
        reason: &str,
        pending: &PendingStart,
    ) -> Result<()> {
        let result = (|| -> Result<()> {
            let tutor = self
                .tutor
                .clone()
                .context("no model provider is configured")?;
            let (subject, _) = self.store.find_or_create_subject(subject_title, reason)?;
            let mut lesson = self.store.create_lesson(&subject, &pending.goal, "")?;
            if !pending.attachments.is_empty() {
                self.store
                    .attach_imports(&mut lesson, &pending.attachments)?;
            }
            let session = spawn_session(
                self.store.clone(),
                tutor,
                lesson,
                self.session_events_tx.clone(),
            );
            self.session_tx = Some(session);
            self.thinking.code = false;
            self.view = None;
            self.busy = true;
            "Preparing your diagnostic...".clone_into(&mut self.busy_status);
            self.session_error = None;
            self.selected_option = None;
            self.thinking.clear();
            self.hint_text = None;
            self.body_scroll = 0;
            self.attachments.clear();
            self.subject_override = None;
            self.pending_start = None;
            self.tab = Tab::Study;
            self.focus = Focus::None;
            if let Err(error) = self.refresh_library() {
                self.toast(format!("Could not refresh the lesson tree: {error:#}"));
            }
            Ok(())
        })();
        if result.is_err() {
            self.busy = false;
        }
        result
    }

    fn resume_lesson(&mut self, path: &Path) {
        if self.busy || !self.save_lab() {
            return;
        }
        let Some(tutor) = self.tutor.clone() else {
            self.toast("Set up a model provider in Settings first.");
            self.tab = Tab::Settings;
            return;
        };
        match self.store.load_lesson_at(path) {
            Ok(lesson) => {
                self.goal.set_text(&lesson.goal);
                self.subject_override = None;
                self.attachments.clear();
                let session = spawn_session(
                    self.store.clone(),
                    tutor,
                    lesson,
                    self.session_events_tx.clone(),
                );
                self.session_tx = Some(session);
                self.thinking.code = false;
                self.view = None;
                self.busy = true;
                "Restoring the session...".clone_into(&mut self.busy_status);
                self.session_error = None;
                self.selected_option = None;
                self.thinking.clear();
                self.hint_text = None;
                self.body_scroll = 0;
                self.tab = Tab::Study;
                self.focus = Focus::None;
            }
            Err(error) => self.toast(format!("Could not load the lesson: {error:#}")),
        }
    }

    fn select_map_lesson(&mut self, id: &str) {
        let Some(lesson) = self
            .map_lessons
            .iter()
            .find(|lesson| lesson.id == id)
            .cloned()
        else {
            return;
        };
        self.map_focus_lesson = Some(id.to_owned());
        self.map_scroll = 0;
        let mut out = format!(
            "# {}\n\n**{}** · {}\n\n",
            lesson.title,
            lesson.subject_title,
            lesson.student_state()
        );
        if !lesson.goal.trim().is_empty() {
            out.push_format(format_args!("**Goal:** {}\n\n", lesson.goal));
        }
        if let Some(plan) = &lesson.plan {
            out.push_format(format_args!("{}\n\n", plan.summary));
            out.push_str("## Concepts\n\n");
            for step in &plan.steps {
                out.push_format(format_args!("- **{}**", step.concept));
                if !step.depends_on.is_empty() {
                    out.push_format(format_args!(" · needs {}", step.depends_on.join(", ")));
                }
                out.push('\n');
            }
            out.push('\n');
        }
        if !lesson.followups.is_empty() {
            out.push_str("## Leads to\n\n");
            for next in &lesson.followups {
                if let Some(title) = self
                    .map_lessons
                    .iter()
                    .find(|candidate| &candidate.id == next)
                    .map(|candidate| candidate.title.as_str())
                {
                    out.push_format(format_args!("- {title}\n"));
                }
            }
            out.push('\n');
        }
        out.push_format(format_args!(
            "{} questions answered · {} correct\n",
            lesson.answers.len(),
            lesson
                .answers
                .iter()
                .filter(|answer| answer.correct)
                .count()
        ));
        self.map_detail = out;
    }

    fn open_question_diagram(&mut self) {
        let Some(question) = self.view.as_ref().and_then(|view| view.question.as_ref()) else {
            return;
        };
        let svg = match crate::visuals::question_visual_svg(question) {
            Ok(Some(svg)) => svg,
            Ok(None) => return,
            Err(error) => {
                self.toast(format!("Could not build the diagram: {error:#}"));
                return;
            }
        };
        self.diagram_preview_cache = None;
        self.diagram_preview_error = None;
        self.diagram_preview = Some(DiagramPreview {
            title: "Question diagram".to_owned(),
            svg,
            alt: question.visual_alt().to_owned(),
            zoom: 1.0,
            rows: question
                .visual
                .as_ref()
                .map(crate::visuals::inspection_rows)
                .unwrap_or_default(),
            selected: 0,
            table: self.image_picker.is_none(),
        });
    }

    fn request_delete_selected(&mut self) {
        let index = if self.tab == Tab::Library {
            self.library_selected
        } else {
            self.study_tree_selected
        };
        let Some(row) = self.tree_rows.get(index).cloned() else {
            return;
        };
        if self.session_tx.is_some() && !matches!(row, TreeRow::Docker(_)) {
            self.toast("Finish or end the current session before deleting.");
            return;
        }
        self.confirm_delete = Some(match row {
            TreeRow::Docker(env) => DeleteTarget::Docker(env),
            TreeRow::Subject { slug, title, .. } => DeleteTarget::Subject { slug, title },
            TreeRow::Lesson { summary } => DeleteTarget::Lesson {
                title: summary.title,
                path: summary.path,
            },
        });
    }

    fn confirm_delete_selected(&mut self) {
        let Some(target) = self.confirm_delete.take() else {
            return;
        };
        if let DeleteTarget::Docker(env) = target {
            self.manage_docker(env, Operation::Delete);
            return;
        }
        let Ok(lessons) = self.store.list_lessons() else {
            self.toast("Cannot check lesson containers before deletion.");
            return;
        };
        let mut containers = Vec::new();
        for lesson in lessons {
            let removed = match &target {
                DeleteTarget::Lesson { path, .. } => *path == lesson.path,
                DeleteTarget::Subject { slug, .. } => *slug == lesson.subject_slug,
                DeleteTarget::Docker(_) => false,
            };
            if removed {
                for language in lesson.lab_languages {
                    containers.push(Environment::new(&lesson.path, &language));
                }
            }
        }
        if containers
            .iter()
            .any(|env| self.docker_pending.contains(&env.name))
        {
            self.toast("Wait for the Docker operation to finish before deleting.");
            return;
        }
        let result = match &target {
            DeleteTarget::Docker(_) => return,
            DeleteTarget::Lesson { path, .. } => self.store.delete_lesson(path),
            DeleteTarget::Subject { slug, .. } => self.store.delete_subject(slug),
        };
        match result {
            Ok(()) => {
                for env in containers {
                    self.manage_docker(env, Operation::Delete);
                }
                self.library_preview.clear();
                self.library_preview_title.clear();
                if let Err(error) = self.refresh_library() {
                    self.toast(format!(
                        "Deleted, but the tree could not refresh: {error:#}"
                    ));
                } else {
                    match target {
                        DeleteTarget::Docker(_) => {}
                        DeleteTarget::Lesson { title, .. } => {
                            self.toast(format!("Deleted lesson {title}."));
                        }
                        DeleteTarget::Subject { title, .. } => {
                            self.toast(format!("Deleted subject {title}."));
                        }
                    }
                }
            }
            Err(error) => self.toast(format!("Could not delete: {error:#}")),
        }
    }

    fn refresh_library(&mut self) -> Result<()> {
        let selected_key = self.tree_rows.get(self.library_selected).map(TreeRow::key);
        let study_key = self
            .tree_rows
            .get(self.study_tree_selected)
            .map(TreeRow::key);
        let subjects = self.store.list_subjects()?;
        let lessons = self.store.list_lessons()?;
        let mut rows = Vec::new();
        let mut seen_subjects = BTreeSet::new();
        for subject in subjects {
            seen_subjects.insert(subject.slug.clone());
            if !self.known_subjects.contains(&subject.slug) {
                self.expanded.insert(subject.slug.clone());
            }
            let progress = self
                .store
                .subject_progress(&subject.slug)
                .unwrap_or_default();
            let expanded = self.expanded.contains(&subject.slug);
            rows.push(TreeRow::Subject {
                slug: subject.slug.clone(),
                title: subject.title.clone(),
                expanded,
                mastery: progress.mastery,
            });
            if expanded {
                for lesson in lessons
                    .iter()
                    .filter(|lesson| lesson.subject_slug == subject.slug)
                {
                    rows.push(TreeRow::Lesson {
                        summary: lesson.clone(),
                    });
                    for language in &lesson.lab_languages {
                        rows.push(TreeRow::Docker(Environment::new(&lesson.path, language)));
                    }
                }
            }
        }
        self.known_subjects = seen_subjects;
        self.tree_rows = rows;
        if let Some(key) = selected_key
            && let Some(index) = self.tree_rows.iter().position(|row| row.key() == key)
        {
            self.library_selected = index;
        }
        if self.library_selected >= self.tree_rows.len() {
            self.library_selected = self.tree_rows.len().saturating_sub(1);
        }
        if let Some(key) = study_key
            && let Some(index) = self.tree_rows.iter().position(|row| row.key() == key)
        {
            self.study_tree_selected = index;
        }
        if self.study_tree_selected >= self.tree_rows.len() {
            self.study_tree_selected = self.tree_rows.len().saturating_sub(1);
        }
        if self.library_preview.is_empty() && !self.tree_rows.is_empty() {
            let index = self.library_selected;
            self.load_library_preview(index)?;
        }
        Ok(())
    }

    fn load_library_preview(&mut self, index: usize) -> Result<()> {
        let Some(row) = self.tree_rows.get(index) else {
            self.library_preview.clear();
            self.library_preview_title.clear();
            return Ok(());
        };
        match row {
            TreeRow::Docker(env) => {
                self.library_preview_title = format!("Docker · {}", env.language);
                self.library_preview = format!(
                    "**Image:** {}\n\n**Container:** {}\n\nLocal only · no network · 512 MiB\n\nIdle containers stop after 15 minutes. Each run stops the container to clear temporary files. Your code stays in the lesson.",
                    env.image().unwrap_or_default(),
                    env.name
                );
                self.manage_docker(env.clone(), Operation::Status);
            }
            TreeRow::Subject { slug, title, .. } => {
                let path = self.store.subject_dir(slug).join("subject.md");
                self.library_preview_title = format!("Subject · {title}");
                self.library_preview = std::fs::read_to_string(&path)
                    .with_context(|| format!("reading {}", path.display()))?;
            }
            TreeRow::Lesson { summary } => {
                let path = summary.path.join("lesson.md");
                self.library_preview_title =
                    format!("Lesson · {} · {}", summary.subject_title, summary.title);
                self.library_preview = std::fs::read_to_string(&path)
                    .with_context(|| format!("reading {}", path.display()))?;
            }
        }
        self.library_scroll = 0;
        Ok(())
    }

    fn select_study_tree_row(&mut self, index: usize) {
        if self.tree_rows.is_empty() {
            return;
        }
        self.study_tree_selected = index.min(self.tree_rows.len() - 1);
        let row = self.tree_rows.get(self.study_tree_selected).cloned();
        match row {
            Some(TreeRow::Subject {
                slug: subject_slug,
                title,
                ..
            }) => {
                if self.expanded.contains(&subject_slug) {
                    self.expanded.remove(&subject_slug);
                } else {
                    self.expanded.insert(subject_slug.clone());
                }
                if let Err(error) = self.refresh_library() {
                    self.toast(format!("Could not refresh subjects: {error:#}"));
                    return;
                }
                if let Some(index) = self.tree_rows.iter().position(
                    |row| matches!(row, TreeRow::Subject { slug, .. } if slug == &subject_slug),
                ) {
                    self.study_tree_selected = index;
                }
                if self.session_tx.is_none() {
                    self.subject_override = Some(title);
                    self.focus = Focus::Goal;
                }
            }
            Some(TreeRow::Docker(_)) => {
                self.tab = Tab::Library;
                self.focus = Focus::None;
                self.select_tree_row(index).ok();
            }
            Some(TreeRow::Lesson { summary }) => {
                if self.session_tx.is_some() {
                    self.toast("Finish or end the current session before opening another lesson.");
                    return;
                }
                self.resume_lesson(&summary.path);
            }
            None => {}
        }
    }

    fn select_tree_row(&mut self, index: usize) -> Result<()> {
        self.library_selected = index.min(self.tree_rows.len().saturating_sub(1));
        let row = self.tree_rows.get(self.library_selected).cloned();
        if let Some(TreeRow::Subject {
            slug: subject_slug, ..
        }) = row
        {
            if self.expanded.contains(&subject_slug) {
                self.expanded.remove(&subject_slug);
            } else {
                self.expanded.insert(subject_slug.clone());
            }
            self.refresh_library()?;
            if let Some(index) = self.tree_rows.iter().position(
                |row| matches!(row, TreeRow::Subject { slug, .. } if slug == &subject_slug),
            ) {
                self.library_selected = index;
            }
        }
        self.load_library_preview(self.library_selected)?;
        Ok(())
    }

    fn move_library(&mut self, delta: i32) {
        if self.tree_rows.is_empty() {
            return;
        }
        self.library_selected = move_index(self.library_selected, self.tree_rows.len(), delta);
        let next = self.library_selected;
        if let Err(error) = self.load_library_preview(next) {
            self.toast(format!("Could not preview that item: {error:#}"));
        }
    }

    fn refresh_review(&mut self) -> Result<()> {
        let selected_id = self
            .reviews
            .get(self.review_selected)
            .map(|summary| summary.id.clone());
        self.reviews = self.store.list_lessons()?;
        if let Some(id) = selected_id
            && let Some(index) = self.reviews.iter().position(|summary| summary.id == id)
        {
            self.review_selected = index;
        }
        if self.review_selected >= self.reviews.len() {
            self.review_selected = self.reviews.len().saturating_sub(1);
        }
        self.load_review_detail();
        Ok(())
    }

    fn select_review(&mut self, index: usize) {
        if self.reviews.is_empty() {
            return;
        }
        self.review_selected = index.min(self.reviews.len() - 1);
        self.load_review_detail();
    }

    fn load_review_detail(&mut self) {
        self.review_detail.clear();
        self.review_confidences.clear();
        self.review_scroll = 0;
        let Some(summary) = self.reviews.get(self.review_selected).cloned() else {
            return;
        };
        let Ok(lesson) = self.store.load_lesson_at(&summary.path) else {
            "The saved lesson could not be read.".clone_into(&mut self.review_detail);
            return;
        };
        let stats = AnswerStats::from_records(&lesson.answers);
        self.review_confidences = lesson
            .answers
            .iter()
            .map(|answer| u64::from(answer.confidence))
            .collect();
        let mut out = format!("# {}\n\n", lesson.title);
        out.push_format(format_args!(
            "**Subject:** {} · **Status:** {} · **Updated:** {}\n\n",
            lesson.subject_title,
            match lesson.phase {
                Phase::Measure => "pretesting",
                Phase::Plan => "planning",
                Phase::Teach => "teaching",
                Phase::Practice => "practice",
                Phase::Done => "finished",
            },
            short_time(&lesson.updated)
        ));
        out.push_format(format_args!(
            "**Score:** {} of {} · **Average confidence:** {:.0}%\n\n",
            stats.correct, stats.total, stats.avg_confidence
        ));
        out.push_format(format_args!("**Goal:** {}\n\n", lesson.goal));
        if let Some(measure) = &lesson.measure {
            out.push_str("## Starting point\n\n");
            for concept in &measure.concepts {
                out.push_format(format_args!(
                    "- **{}** · {}\n",
                    concept.name,
                    concept_status_label(concept.status)
                ));
            }
            out.push('\n');
        }
        if let Some(plan) = &lesson.plan {
            out.push_str("## Lesson plan\n\n");
            for step in &plan.steps {
                out.push_format(format_args!(
                    "- {} · {}\n",
                    step.concept,
                    step_status_label(step.status)
                ));
            }
            out.push('\n');
            if !plan.next_goals.is_empty() {
                out.push_str("## Next goals\n\n");
                for goal in &plan.next_goals {
                    out.push_format(format_args!("- {goal}\n"));
                }
                out.push('\n');
            }
        }
        if !lesson.answers.is_empty() {
            out.push_str("## Recent answers\n\n");
            for answer in lesson.answers.iter().rev().take(5) {
                out.push_format(format_args!(
                    "- {} {} · {}% · {}\n",
                    if answer.correct { "✓" } else { "✗" },
                    truncate_chars(&answer.prompt, 110),
                    answer.confidence,
                    answer.concept
                ));
            }
            out.push('\n');
        }
        out.push_format(format_args!("Saved in `{}`\n", summary.path.display()));
        self.review_detail = out;
    }

    fn move_review(&mut self, delta: i32) {
        if self.reviews.is_empty() {
            return;
        }
        self.select_review(move_index(self.review_selected, self.reviews.len(), delta));
    }

    fn refresh_map(&mut self) -> Result<()> {
        let selected_slug = self
            .graph
            .nodes
            .get(self.map_selected)
            .map(|node| node.slug.clone());
        self.graph = graph::build(&self.store)?;
        if let Some(slug) = selected_slug
            && let Some(index) = self.graph.nodes.iter().position(|node| node.slug == slug)
        {
            self.map_selected = index;
        }
        if self.map_selected >= self.graph.nodes.len() {
            self.map_selected = self.graph.nodes.len().saturating_sub(1);
        }
        self.load_map_detail();
        Ok(())
    }

    fn select_map(&mut self, index: usize) {
        if self.graph.nodes.is_empty() {
            return;
        }
        let index = index.min(self.graph.nodes.len() - 1);
        if self.map_selected != index {
            self.map_zoom = 1.0;
            self.map_pan = (0.0, 0.0);
        }
        self.map_selected = index;
        self.load_map_detail();
    }

    fn load_map_detail(&mut self) {
        self.map_detail.clear();
        self.map_scroll = 0;
        self.map_lessons.clear();
        self.map_focus_lesson = None;
        self.map_zoom = 1.0;
        self.map_pan = (0.0, 0.0);
        let Some(node) = self.graph.nodes.get(self.map_selected).cloned() else {
            return;
        };
        let mut out = format!("# {}\n\n", node.title);
        out.push_format(format_args!(
            "**Mastery:** {} {}%\n\n",
            graph::mastery_bar(node.progress.mastery, 14),
            node.progress.mastery
        ));
        out.push_format(format_args!(
            "{} secure · {} shaky · {} gaps · {} lessons · {} questions\n\n",
            node.progress.secure,
            node.progress.shaky,
            node.progress.gap,
            node.progress.lessons,
            node.progress.total_answers
        ));
        let edges = self.graph.edges_for(&node.slug);
        out.push_str("## Links\n\n");
        if edges.is_empty() {
            out.push_str("No subject links recorded yet.\n\n");
        } else {
            for edge in &edges {
                let arrow = if edge.from == node.title {
                    "→"
                } else {
                    "←"
                };
                let other = if edge.from == node.title {
                    &edge.to
                } else {
                    &edge.from
                };
                out.push_format(format_args!(
                    "- {arrow} **{}** · {}{}\n",
                    other,
                    edge.relation,
                    if edge.concept.is_empty() {
                        String::new()
                    } else {
                        format!(" · {}", edge.concept)
                    }
                ));
            }
            out.push('\n');
        }
        if !self.graph.edges.is_empty() {
            out.push_str("## All connections\n\n");
            for edge in &self.graph.edges {
                out.push_format(format_args!(
                    "- {} ── {} ──> {}\n",
                    edge.from,
                    if edge.concept.is_empty() {
                        edge.relation.clone()
                    } else {
                        edge.concept.clone()
                    },
                    edge.to
                ));
            }
            out.push('\n');
        }
        if let Ok(lessons) = self.store.list_lessons() {
            for summary in lessons
                .iter()
                .filter(|lesson| lesson.subject_slug == node.slug)
            {
                if let Ok(lesson) = self.store.load_lesson_at(&summary.path) {
                    self.map_lessons.push(lesson);
                }
            }
            self.map_lessons
                .sort_by(|left, right| left.created.cmp(&right.created));
            self.map_focus_lesson = self.map_lessons.last().map(|lesson| lesson.id.clone());
            if !self.map_lessons.is_empty() {
                out.push_str("## Lessons\n\n");
                for lesson in &self.map_lessons {
                    out.push_format(format_args!(
                        "- **{}** · {}\n",
                        lesson.title,
                        lesson.student_state()
                    ));
                }
                out.push('\n');
                out.push_str("## Concept map\n\n");
                for lesson in &self.map_lessons {
                    if let Some(plan) = &lesson.plan {
                        for step in &plan.steps {
                            out.push_format(format_args!("- **{}**", step.concept));
                            if !step.depends_on.is_empty() {
                                out.push_format(format_args!(
                                    " · depends on {}",
                                    step.depends_on.join(", ")
                                ));
                            }
                            out.push('\n');
                        }
                    } else if let Some(measure) = &lesson.measure {
                        for concept in &measure.concepts {
                            out.push_format(format_args!("- {}\n", concept.name));
                        }
                    }
                }
                out.push('\n');
            }
        }
        self.map_detail = out;
    }

    fn move_map(&mut self, delta: i32) {
        if self.graph.nodes.is_empty() {
            return;
        }
        self.select_map(move_index(self.map_selected, self.graph.nodes.len(), delta));
    }

    fn refresh_reasoning_preview(&mut self) {
        self.reasoning_preview = self.store.load_reasoning().unwrap_or_default();
        if self.reasoning_preview.trim().is_empty() {
            "No learner model yet. Finish a session to start building one."
                .clone_into(&mut self.reasoning_preview);
        }
    }

    pub(super) fn provider_names(&self) -> Vec<String> {
        self.config
            .providers
            .keys()
            .cloned()
            .chain(
                crate::config::PRESETS
                    .iter()
                    .filter(|p| !self.config.providers.contains_key(p.0))
                    .map(|p| p.0.to_owned()),
            )
            .collect()
    }

    fn save_settings(&mut self) {
        if self.session_tx.is_some() {
            let desired = expand_tilde(self.settings.workspace.text().trim());
            if desired != self.config.workspace {
                self.settings_ok = false;
                "Finish the current session before changing the workspace."
                    .clone_into(&mut self.settings_status);
                return;
            }
        }
        let result = (|| -> Result<()> {
            let config = self.settings.to_config(&self.config)?;
            let new_store = Store::new(&config.workspace)?;
            config.save(&self.paths)?;
            let key = self.settings.api_key.text();
            if !key.trim().is_empty() {
                self.secrets.set_key(&config.provider, Some(&key));
                self.secrets.save(&self.paths)?;
            }
            let tutor = build_tutor(&config, &self.secrets);
            self.config = config;
            self.store = new_store;
            self.settings.api_key.clear();
            self.tutor = match tutor {
                Ok(tutor) => Some(tutor),
                Err(error) => {
                    self.settings_ok = false;
                    self.settings_status =
                        format!("Saved, but the provider is not ready: {error:#}");
                    self.refresh_all();
                    return Ok(());
                }
            };
            self.settings_ok = true;
            "Saved. Provider ready.".clone_into(&mut self.settings_status);
            self.toast("Settings saved.");
            self.refresh_all();
            Ok(())
        })();
        if let Err(error) = result {
            self.settings_ok = false;
            self.settings_status = format!("Could not save: {error:#}");
        }
    }

    fn test_connection(&mut self) {
        let resolved = match self.settings.resolved_provider(&self.config, &self.secrets) {
            Ok(provider) => provider,
            Err(error) => {
                self.settings_ok = false;
                self.settings_status = format!("Could not test: {error:#}");
                return;
            }
        };
        self.settings_ok = true;
        "Testing the connection...".clone_into(&mut self.settings_status);
        let ui = self.ui_tx.clone();
        tokio::spawn(async move {
            let result = async {
                let client = LlmClient::new(resolved)?;
                client.ping().await
            }
            .await
            .map_err(|error| format!("{error:#}"));
            let _ = ui.send(UiEvent::TestResult(result)).await;
        });
    }

    fn clear_stored_key(&mut self) {
        let provider = self.settings.provider.text().trim().to_owned();
        if provider.is_empty() {
            self.settings_ok = false;
            "The provider name is empty.".clone_into(&mut self.settings_status);
            return;
        }
        self.secrets.set_key(&provider, None);
        match self.secrets.save(&self.paths) {
            Ok(()) => {
                self.settings.api_key.clear();
                self.settings_ok = true;
                "The stored key was cleared.".clone_into(&mut self.settings_status);
                self.toast("Stored key cleared.");
            }
            Err(error) => {
                self.settings_ok = false;
                self.settings_status = format!("Could not clear the key: {error:#}");
            }
        }
    }

    fn refresh_all(&mut self) {
        if let Err(error) = self.refresh_library() {
            self.toast(format!("Could not refresh the library: {error:#}"));
        }
        if let Err(error) = self.refresh_review() {
            self.toast(format!("Could not refresh sessions: {error:#}"));
        }
        if let Err(error) = self.refresh_map() {
            self.toast(format!("Could not refresh the map: {error:#}"));
        }
        self.refresh_reasoning_preview();
    }

    fn cycle_focus(&mut self, forward: bool) {
        let fields = self.focusable_fields();
        if fields.is_empty() {
            self.focus = Focus::None;
            return;
        }
        let current = fields.iter().position(|field| *field == self.focus);
        let next = match (current, forward) {
            (Some(index), true) => (index + 1) % fields.len(),
            (Some(index), false) => (index + fields.len() - 1) % fields.len(),
            (None, true) => 0,
            (None, false) => fields.len() - 1,
        };
        self.focus = fields[next];
        if let Focus::Setting(field) = self.focus {
            let position = SettingsField::ALL
                .iter()
                .position(|candidate| *candidate == field)
                .unwrap_or(0);
            let desired = if position < 2 {
                0
            } else {
                self.provider_rows + (position / 2) * 4
            };
            self.settings_scroll = desired;
        }
    }

    fn focusable_fields(&self) -> Vec<Focus> {
        match self.tab {
            Tab::Study if self.view.is_some() => {
                if self
                    .view
                    .as_ref()
                    .is_some_and(|view| view.question.is_some() || view.lab.is_some())
                {
                    vec![Focus::Thinking]
                } else {
                    Vec::new()
                }
            }
            Tab::Study => vec![Focus::Goal],
            Tab::Settings => SettingsField::ALL
                .iter()
                .map(|field| Focus::Setting(*field))
                .collect(),
            _ => Vec::new(),
        }
    }

    fn toast(&mut self, message: impl Into<String>) {
        self.toast = Some((message.into(), Instant::now() + Duration::from_secs(4)));
    }

    pub(super) fn provider_label(&self) -> String {
        if self.tutor.is_none() {
            return "no provider".to_owned();
        }
        let model = self
            .config
            .active()
            .map_or("", |provider| provider.model.as_str());
        if model.is_empty() {
            self.config.provider.clone()
        } else {
            format!("{} · {model}", self.config.provider)
        }
    }

    pub(super) fn selected_lesson_summary(&self) -> Option<&LessonSummary> {
        match self.tree_rows.get(self.library_selected) {
            Some(TreeRow::Lesson { summary }) => Some(summary),
            _ => None,
        }
    }

    pub(super) fn selected_subject_title(&self) -> Option<String> {
        match self.tree_rows.get(self.library_selected) {
            Some(TreeRow::Subject { title, .. }) => Some(title.clone()),
            Some(TreeRow::Lesson { summary }) => Some(summary.subject_title.clone()),
            _ => None,
        }
    }
}

fn parse_dropped_paths(text: &str) -> Vec<PathBuf> {
    let mut tokens = Vec::new();
    for line in text.lines() {
        tokens.extend(split_quoted_paths(line));
    }
    if tokens.is_empty() {
        return Vec::new();
    }
    let mut paths = Vec::new();
    for token in tokens {
        let token = token.trim_matches(['"', '\'']);
        let token = token
            .strip_prefix("file://")
            .map_or_else(|| token.to_owned(), decode_path_percent);
        let path = expand_tilde(&token);
        if !path.is_file() || !supported_lesson_file(&path) {
            return Vec::new();
        }
        paths.push(path);
    }
    paths
}

fn split_quoted_paths(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for character in line.chars() {
        if let Some(active) = quote {
            if character == active {
                quote = None;
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            } else {
                current.push(character);
            }
            continue;
        }
        match character {
            '"' | '\'' => quote = Some(character),
            value if value.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(character),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn decode_path_percent(value: &str) -> String {
    value
        .replace("%20", " ")
        .replace("%23", "#")
        .replace("%25", "%")
        .replace("%27", "'")
        .replace("%28", "(")
        .replace("%29", ")")
        .replace("%2B", "+")
}

fn fallback_subject(goal: &str) -> String {
    let words: Vec<&str> = goal
        .split_whitespace()
        .filter(|word| word.chars().any(char::is_alphabetic))
        .take(3)
        .collect();
    if words.is_empty() {
        return "General".to_owned();
    }
    let mut title = words.join(" ");
    if let Some(first) = title.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    title
}

impl TreeRow {
    fn key(&self) -> String {
        match self {
            TreeRow::Docker(env) => env.name.clone(),
            TreeRow::Subject { slug, .. } => format!("subject:{slug}"),
            TreeRow::Lesson { summary } => format!("lesson:{}", summary.id),
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.dictation_stream.take();
        self.dictation_recorder.take();
        if let Some(mut server) = self.dictation_server.take() {
            let _ = server.kill();
        }
    }
}

fn command_help_text(config: &Config) -> String {
    let provider = config.provider.as_str();
    format!(
        "Slash commands\n/model <id>       change the active provider model\n/provider <name>  switch configured provider\n/effort <level>   auto, low, medium, high, xhigh, max\n/dictation on|off enable space-toggle dictation\n/status            show provider, model, effort and dictation\n\nActive provider: {provider}"
    )
}

fn build_tutor(config: &Config, secrets: &Secrets) -> Result<Arc<dyn Tutor>> {
    let resolved = config.resolve_provider(secrets)?;
    let client = Arc::new(LlmClient::new(resolved)?);
    Ok(Arc::new(LlmTutor::new(client, config.enabled_mcp())))
}

pub fn expand_tilde(value: &str) -> PathBuf {
    if value == "~" {
        return dirs::home_dir().unwrap_or_else(|| PathBuf::from("~"));
    }
    if let Some(rest) = value.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(value)
}

fn dictation_payload(text: &str, prefix_space: bool) -> String {
    let text = text.trim();
    if text.is_empty() {
        return String::new();
    }
    if prefix_space && !text.starts_with(char::is_whitespace) {
        format!(" {text}")
    } else {
        text.to_owned()
    }
}

fn scroll_by(current: usize, delta: i32) -> usize {
    if delta < 0 {
        current.saturating_sub(delta.unsigned_abs() as usize)
    } else {
        current.saturating_add(delta as usize)
    }
}

fn move_index(current: usize, length: usize, delta: i32) -> usize {
    if length == 0 {
        return 0;
    }
    let next = if delta < 0 {
        current.saturating_sub(delta.unsigned_abs() as usize)
    } else {
        current.saturating_add(delta as usize)
    };
    next.min(length - 1)
}

pub(super) fn contains(rect: Rect, point: (u16, u16)) -> bool {
    point.0 >= rect.x
        && point.0 < rect.x.saturating_add(rect.width)
        && point.1 >= rect.y
        && point.1 < rect.y.saturating_add(rect.height)
}

fn truncate_chars(value: &str, limit: usize) -> String {
    if value.chars().count() <= limit {
        return value.to_owned();
    }
    let mut out: String = value.chars().take(limit).collect();
    out.push('…');
    out
}

fn concept_status_label(status: crate::model::ConceptStatus) -> &'static str {
    match status {
        crate::model::ConceptStatus::Unknown => "not pretested",
        crate::model::ConceptStatus::Gap => "gap",
        crate::model::ConceptStatus::Shaky => "shaky",
        crate::model::ConceptStatus::Secure => "secure",
    }
}

fn step_status_label(status: crate::model::StepStatus) -> &'static str {
    match status {
        crate::model::StepStatus::Pending => "not started",
        crate::model::StepStatus::Done => "understood",
        crate::model::StepStatus::Shaky => "shaky",
        crate::model::StepStatus::Blocked => "set aside",
    }
}

#[cfg(test)]
mod app_tests {
    use super::*;

    #[test]
    fn parses_quoted_and_unquoted_dropped_files() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first notes.md");
        let second = dir.path().join("second.pdf");
        std::fs::write(&first, "one").unwrap();
        std::fs::write(&second, "two").unwrap();
        let text = format!("'{}' \"{}\"", first.display(), second.display());
        let paths = parse_dropped_paths(&text);
        assert_eq!(paths, vec![first, second]);
        assert_eq!(parse_dropped_paths("not a file").len(), 0);
    }

    #[test]
    fn dictation_payload_keeps_one_separator() {
        assert_eq!(dictation_payload("hello", true), " hello");
        assert_eq!(dictation_payload("  hello", true), " hello");
        assert_eq!(dictation_payload("", true), "");
        assert_eq!(dictation_payload("hello", false), "hello");
    }

    #[tokio::test]
    async fn live_dictation_replaces_the_previous_partial() {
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
        let (ui_tx, _ui_rx) = mpsc::channel(8);
        let mut app = App::new(
            paths,
            config,
            Secrets::default(),
            ui_tx,
            StartOptions::default(),
            None,
        )
        .unwrap();
        app.goal.set_text("hello");
        let anchor = app.goal.cursor();
        app.dictation_insert = Some(DictationInsert {
            target: Focus::Goal,
            anchor,
            length: 0,
            prefix_space: true,
        });
        app.apply_dictation_partial("wor");
        assert_eq!(app.goal.text(), "hello wor");
        app.apply_dictation_partial("world");
        assert_eq!(app.goal.text(), "hello world");
        app.finish_dictation(Focus::Goal, "world!");
        assert_eq!(app.goal.text(), "hello world!");
    }
}
