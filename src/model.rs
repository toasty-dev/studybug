use anyhow::{Context, Result, bail};
use chrono::{Local, SecondsFormat};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::str::FromStr;

pub fn now_iso() -> String {
    Local::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub fn lesson_folder_name() -> String {
    Local::now().format("%Y-%m-%d-%H%M").to_string()
}

fn ensure(condition: bool, message: &str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        bail!(message.to_owned());
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    Measure,
    Plan,
    Teach,
    Practice,
    Done,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConceptStatus {
    #[default]
    Unknown,
    Gap,
    Shaky,
    Secure,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    #[default]
    Pending,
    Done,
    Shaky,
    Blocked,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Subphase {
    #[default]
    Overview,
    Predict,
    Explain,
    Check,
    RepairExplain,
    RepairCheck,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    #[default]
    Measure,
    Teach,
    Practice,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Importance {
    #[default]
    Critical,
    Supporting,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LinkSource {
    #[default]
    Manual,
    Planner,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VisualKind {
    #[default]
    FunctionPlot,
    NumberLine,
    Vectors,
    Bars,
    Flowchart,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct VisualSeries {
    #[serde(default)]
    pub expression: String,
    #[serde(default)]
    pub label: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct VisualMarker {
    pub x: f64,
    #[serde(default)]
    pub y: Option<f64>,
    #[serde(default)]
    pub label: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct VisualVector {
    pub dx: f64,
    pub dy: f64,
    #[serde(default)]
    pub label: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct VisualBar {
    #[serde(default)]
    pub label: String,
    pub value: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FlowchartNode {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub detail: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FlowchartEdge {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub label: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct QuestionVisual {
    pub kind: VisualKind,
    #[serde(default)]
    pub alt: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub x_label: String,
    #[serde(default)]
    pub y_label: String,
    #[serde(default)]
    pub x_range: Option<[f64; 2]>,
    #[serde(default)]
    pub y_range: Option<[f64; 2]>,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub series: Vec<VisualSeries>,
    #[serde(default)]
    pub markers: Vec<VisualMarker>,
    #[serde(default)]
    pub vectors: Vec<VisualVector>,
    #[serde(default)]
    pub bars: Vec<VisualBar>,
    #[serde(default)]
    pub nodes: Vec<FlowchartNode>,
    #[serde(default)]
    pub edges: Vec<FlowchartEdge>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct QuestionFormula {
    #[serde(default)]
    pub name: String,
    pub expression: String,
    #[serde(default)]
    pub why: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct QuestionSpec {
    pub prompt: String,
    pub options: Vec<String>,
    pub correct_index: usize,
    #[serde(default)]
    pub explanation: String,
    #[serde(default)]
    pub concept: String,
    #[serde(default)]
    pub hints: Vec<String>,
    #[serde(default)]
    pub formulas: Vec<QuestionFormula>,
    #[serde(default = "default_difficulty")]
    pub difficulty: u8,
    #[serde(default)]
    pub visual: Option<QuestionVisual>,
    #[serde(default)]
    pub visual_svg: String,
    #[serde(default)]
    pub visual_alt: String,
}

fn default_difficulty() -> u8 {
    1
}

impl QuestionVisual {
    pub fn normalize(&mut self) {
        self.alt = self.alt.trim().to_owned();
        self.title = self.title.trim().to_owned();
        for series in &mut self.series {
            series.expression = series.expression.trim().to_owned();
            series.label = series.label.trim().to_owned();
        }
        for marker in &mut self.markers {
            marker.label = marker.label.trim().to_owned();
        }
        for vector in &mut self.vectors {
            vector.label = vector.label.trim().to_owned();
        }
        for bar in &mut self.bars {
            bar.label = bar.label.trim().to_owned();
        }
        for node in &mut self.nodes {
            node.id = node.id.trim().to_owned();
            node.label = node.label.trim().to_owned();
            node.detail = node.detail.trim().to_owned();
        }
        for edge in &mut self.edges {
            edge.from = edge.from.trim().to_owned();
            edge.to = edge.to.trim().to_owned();
            edge.label = edge.label.trim().to_owned();
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure(
            self.alt.chars().count() <= 300,
            "visual description is too long",
        )?;
        ensure(
            self.markers.len() <= 12,
            "a visual can have at most twelve markers",
        )?;
        ensure(
            self.vectors.len() <= 12,
            "a visual can have at most twelve vectors",
        )?;
        ensure(
            self.bars.len() <= 12,
            "a visual can have at most twelve bars",
        )?;
        for marker in &self.markers {
            ensure(marker.x.is_finite(), "visual marker x must be finite")?;
            ensure(
                marker.y.is_none_or(f64::is_finite),
                "visual marker y must be finite",
            )?;
        }
        for vector in &self.vectors {
            ensure(
                vector.dx.is_finite() && vector.dy.is_finite(),
                "visual vector components must be finite",
            )?;
        }
        for bar in &self.bars {
            ensure(bar.value.is_finite(), "visual bar values must be finite")?;
            ensure(!bar.label.trim().is_empty(), "visual bars need labels")?;
        }
        match self.kind {
            VisualKind::FunctionPlot => {
                let [x0, x1] = self.x_range.context("function plots need x_range")?;
                let [y0, y1] = self.y_range.context("function plots need y_range")?;
                ensure(
                    x0.is_finite() && x1.is_finite() && x0 < x1,
                    "x_range is invalid",
                )?;
                ensure(
                    y0.is_finite() && y1.is_finite() && y0 < y1,
                    "y_range is invalid",
                )?;
                ensure(
                    !self.series.is_empty()
                        || (!self.markers.is_empty()
                            && self.markers.iter().all(|m| {
                                (x0..=x1).contains(&m.x)
                                    && m.y.is_some_and(|y| (y0..=y1).contains(&y))
                            })),
                    "plots need a series or visible data points",
                )?;
                ensure(self.series.len() <= 6, "a plot can have at most six series")?;
                for series in &self.series {
                    ensure(
                        !series.expression.trim().is_empty(),
                        "series expression is empty",
                    )?;
                    let expression = meval::Expr::from_str(&series.expression)
                        .context("series expression is invalid")?;
                    let _function = expression.bind("x").context("series must use only x")?;
                }
            }
            VisualKind::NumberLine => {
                let min = self.min.context("number lines need min")?;
                let max = self.max.context("number lines need max")?;
                ensure(
                    min.is_finite() && max.is_finite() && min < max,
                    "number line range is invalid",
                )?;
            }
            VisualKind::Vectors => {
                ensure(!self.vectors.is_empty(), "vector diagrams need vectors")?;
            }
            VisualKind::Bars => {
                ensure(!self.bars.is_empty(), "bar charts need bars")?;
            }
            VisualKind::Flowchart => {
                ensure(
                    (2..=12).contains(&self.nodes.len()),
                    "flowcharts need between two and twelve nodes",
                )?;
                ensure(
                    self.edges.len() <= 40,
                    "a flowchart can have at most forty edges",
                )?;
                let mut ids = std::collections::BTreeSet::new();
                for node in &self.nodes {
                    ensure(!node.id.trim().is_empty(), "flowchart nodes need ids")?;
                    ensure(
                        ids.insert(node.id.clone()),
                        "flowchart node ids must be unique",
                    )?;
                    ensure(!node.label.trim().is_empty(), "flowchart nodes need labels")?;
                }
                for edge in &self.edges {
                    ensure(
                        ids.contains(&edge.from) && ids.contains(&edge.to),
                        "flowchart edges must point at listed nodes",
                    )?;
                }
            }
        }
        Ok(())
    }
}

impl QuestionSpec {
    pub fn has_visual(&self) -> bool {
        self.visual.is_some() || !self.visual_svg.trim().is_empty()
    }

    pub fn visual_alt(&self) -> &str {
        self.visual
            .as_ref()
            .map(|visual| visual.alt.as_str())
            .filter(|alt| !alt.trim().is_empty())
            .unwrap_or(self.visual_alt.as_str())
    }
}

fn normalize_numeric_options(options: &mut [String]) {
    let decimals = options.iter().any(|option| {
        split_numeric(option).is_some_and(|(value, _)| value.fract() != 0.0 || option.contains('.'))
    });
    if !decimals {
        return;
    }
    for option in options {
        if let Some((value, suffix)) = split_numeric(option) {
            let rounded = if value == 0.0 {
                "0.000".to_owned()
            } else {
                format!("{value:.3}")
            };
            *option = format!("{rounded}{suffix}");
        }
    }
}

fn split_numeric(value: &str) -> Option<(f64, String)> {
    let trimmed = value.trim();
    let mut end = 0;
    for (index, character) in trimmed.char_indices() {
        if character.is_ascii_digit() || matches!(character, '+' | '-' | '.' | 'e' | 'E') {
            end = index + character.len_utf8();
        } else {
            break;
        }
    }
    let number = trimmed[..end].parse::<f64>().ok()?;
    let suffix = &trimmed[end..];
    if let Some(first) = suffix.chars().next()
        && !(first.is_whitespace() || first.is_alphabetic() || matches!(first, '%' | '°'))
    {
        return None;
    }
    Some((number, suffix.to_owned()))
}

fn validate_visual(svg: &str, alt: &str) -> Result<()> {
    let svg = svg.trim();
    if svg.is_empty() {
        return Ok(());
    }
    ensure(
        svg.chars().count() <= 30_000,
        "the question visual is too large",
    )?;
    ensure(
        svg.starts_with("<svg") && svg.ends_with("</svg>"),
        "the question visual must be a bare SVG element",
    )?;
    let lower = svg.to_ascii_lowercase();
    for forbidden in [
        "<script",
        "<foreignobject",
        "<iframe",
        "<image",
        "javascript:",
        "onload=",
        "onerror=",
        "href=",
        "url(",
        "@import",
    ] {
        ensure(
            !lower.contains(forbidden),
            "the question visual contains unsupported active content",
        )?;
    }
    ensure(
        alt.chars().count() <= 300,
        "the question visual description is too long",
    )?;
    Ok(())
}

impl QuestionSpec {
    pub fn normalize(&mut self, concept: &str) {
        self.prompt = self.prompt.trim().to_owned();
        self.explanation = self.explanation.trim().to_owned();
        for option in &mut self.options {
            *option = option.trim().to_owned();
        }
        normalize_numeric_options(&mut self.options);
        if self.concept.trim().is_empty() {
            concept.clone_into(&mut self.concept);
        }
        self.concept = self.concept.trim().to_owned();
        if let Some(visual) = &mut self.visual {
            visual.normalize();
        }
        for formula in &mut self.formulas {
            formula.name = formula.name.trim().to_owned();
            formula.expression = formula.expression.trim().to_owned();
            formula.why = formula.why.trim().to_owned();
        }
        self.visual_svg = self.visual_svg.trim().to_owned();
        self.visual_alt = self.visual_alt.trim().to_owned();
        self.difficulty = self.difficulty.clamp(1, 3);
    }

    pub fn validate(&self) -> Result<()> {
        ensure(
            self.prompt.trim().len() >= 5,
            "question prompt is too short",
        )?;
        ensure(
            self.options.len() == 4,
            "a question must have exactly four options",
        )?;
        ensure(
            self.correct_index < 4,
            "correct_index must point at one of four options",
        )?;
        ensure(
            self.options.iter().all(|option| !option.trim().is_empty()),
            "question options cannot be empty",
        )?;
        let mut seen = std::collections::BTreeSet::new();
        for option in &self.options {
            let key = option.trim().to_lowercase();
            ensure(seen.insert(key), "question options must be distinct")?;
        }
        ensure(
            self.hints.len() <= 3,
            "a question can have at most three graduated hints",
        )?;
        ensure(
            self.formulas.len() <= 4,
            "a question can have at most four formulas",
        )?;
        for formula in &self.formulas {
            ensure(
                !formula.expression.trim().is_empty(),
                "a formula needs an expression",
            )?;
            ensure(
                formula.expression.chars().count() <= 240,
                "a formula expression is too long",
            )?;
            ensure(
                formula.why.chars().count() <= 600,
                "a formula explanation is too long",
            )?;
        }
        validate_visual(&self.visual_svg, &self.visual_alt)?;
        if let Some(visual) = &self.visual {
            visual.validate()?;
        }
        Ok(())
    }

    pub fn chosen_text(&self, index: usize) -> &str {
        self.options.get(index).map_or("", String::as_str)
    }

    pub fn correct_text(&self) -> &str {
        self.chosen_text(self.correct_index)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Resource {
    pub title: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub note: String,
    /// True only when the URL came back from a research tool this session.
    #[serde(default)]
    pub verified: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LinkSuggestion {
    pub subject: String,
    pub relation: String,
    #[serde(default)]
    pub concept: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ResearchBrief {
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub key_ideas: Vec<String>,
    #[serde(default)]
    pub misconceptions: Vec<String>,
    #[serde(default)]
    pub resources: Vec<Resource>,
    #[serde(default)]
    pub linked_subjects: Vec<LinkSuggestion>,
    #[serde(default)]
    pub notes: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Concept {
    pub name: String,
    #[serde(default)]
    pub why: String,
    #[serde(default)]
    pub importance: Importance,
    #[serde(default)]
    pub status: ConceptStatus,
    #[serde(default)]
    pub evidence: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct MeasurePlan {
    #[serde(default)]
    pub concepts: Vec<Concept>,
    #[serde(default)]
    pub questions: Vec<QuestionSpec>,
}

impl MeasurePlan {
    pub fn normalize(&mut self) {
        for concept in &mut self.concepts {
            concept.name = concept.name.trim().to_owned();
            concept.why = concept.why.trim().to_owned();
        }
        let names: Vec<String> = self.concepts.iter().map(|c| c.name.clone()).collect();
        for question in &mut self.questions {
            let matching = names
                .iter()
                .find(|name| name.eq_ignore_ascii_case(question.concept.trim()))
                .cloned()
                .unwrap_or_default();
            question.normalize(&matching);
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure(!self.concepts.is_empty(), "no prerequisite concepts listed")?;
        ensure(
            self.concepts.len() <= 8,
            "diagnostics are limited to eight prerequisite concepts",
        )?;
        ensure(!self.questions.is_empty(), "no diagnostic questions listed")?;
        ensure(
            self.questions.len() <= 16,
            "diagnostics are limited to sixteen questions",
        )?;
        let mut names = std::collections::BTreeSet::new();
        for concept in &self.concepts {
            ensure(
                concept.name.trim().len() >= 2,
                "concept names must be meaningful",
            )?;
            ensure(
                names.insert(concept.name.to_lowercase()),
                "concept names must be unique",
            )?;
        }
        for question in &self.questions {
            question.validate()?;
            let key = question.concept.to_lowercase();
            ensure(
                names.contains(&key),
                &format!("question names unknown concept: {}", question.concept),
            )?;
        }
        for concept in &self.concepts {
            let count = self
                .questions
                .iter()
                .filter(|question| question.concept.eq_ignore_ascii_case(&concept.name))
                .count();
            ensure(
                count == 1,
                &format!("exactly one question must cover concept: {}", concept.name),
            )?;
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Lab {
    pub language: String,
    pub task: String,
    pub starter: String,
    #[serde(default)]
    pub expected: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PlanStep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lab: Option<Lab>,
    pub concept: String,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub objective: String,
    pub prediction: QuestionSpec,
    pub explanation: String,
    pub check: QuestionSpec,
    #[serde(default)]
    pub misconceptions: Vec<String>,
    #[serde(default)]
    pub status: StepStatus,
    #[serde(default)]
    pub repairs: u8,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct LessonOutline {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub goal: String,
    #[serde(default)]
    pub scope: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct LessonPlan {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub starting_point: String,
    #[serde(default)]
    pub steps: Vec<PlanStep>,
    #[serde(default)]
    pub practice_focus: Vec<String>,
    #[serde(default)]
    pub next_goals: Vec<String>,
    #[serde(default)]
    pub followups: Vec<LessonOutline>,
}

impl LessonPlan {
    pub fn normalize(&mut self) {
        self.title = self.title.trim().to_owned();
        for step in &mut self.steps {
            step.concept = step.concept.trim().to_owned();
            step.prediction.normalize(&step.concept);
            step.check.normalize(&step.concept);
        }
        for followup in &mut self.followups {
            followup.title = followup.title.trim().to_owned();
            followup.goal = followup.goal.trim().to_owned();
            followup.scope = followup.scope.trim().to_owned();
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure(!self.title.trim().is_empty(), "lesson title is empty")?;
        ensure(
            self.followups.len() <= 8,
            "a lesson can lead to at most eight follow-up lessons",
        )?;
        let mut titles = std::collections::BTreeSet::new();
        for followup in &self.followups {
            ensure(
                !followup.title.trim().is_empty(),
                "a follow-up lesson needs a title",
            )?;
            ensure(
                !followup.goal.trim().is_empty(),
                "a follow-up lesson needs a goal",
            )?;
            ensure(
                titles.insert(followup.title.to_lowercase()),
                "follow-up lesson titles must be unique",
            )?;
        }
        ensure(
            !self.steps.is_empty() && self.steps.len() <= 10,
            "a lesson needs between one and ten teaching steps",
        )?;
        for (index, step) in self.steps.iter().enumerate() {
            ensure(
                step.concept.trim().len() >= 2,
                &format!("step {} has no concept", index + 1),
            )?;
            ensure(
                step.explanation.trim().len() >= 40,
                &format!("step {} explanation is too thin", index + 1),
            )?;
            if let Some(lab) = &step.lab {
                ensure(
                    !lab.task.trim().is_empty()
                        && !lab.language.is_empty()
                        && lab.language.len() <= 32
                        && lab
                            .language
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'+'),
                    "lab needs a task and lowercase language ID",
                )?;
                ensure(
                    lab.starter.len() <= 65536 && lab.expected.len() <= 4096,
                    "lab is too large",
                )?;
            }
            step.prediction.validate()?;
            step.check.validate()?;
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RepairResponse {
    pub diagnosis: String,
    pub explanation: String,
    pub check: QuestionSpec,
}

impl RepairResponse {
    pub fn validate(&self, step_concept: &str) -> Result<()> {
        ensure(
            !self.diagnosis.trim().is_empty(),
            "repair diagnosis is empty",
        )?;
        ensure(
            self.explanation.trim().len() >= 40,
            "repair explanation is too thin",
        )?;
        self.check.validate()?;
        ensure(
            self.check.concept.is_empty() || self.check.concept.eq_ignore_ascii_case(step_concept),
            "repair check must test the same concept as the step",
        )
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct PracticePool {
    #[serde(default)]
    pub problems: Vec<QuestionSpec>,
}

impl PracticePool {
    pub fn validate(&self) -> Result<()> {
        ensure(
            !self.problems.is_empty() && self.problems.len() <= 8,
            "practice needs between one and eight problems",
        )?;
        for problem in &self.problems {
            problem.validate()?;
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct PracticeFeedback {
    #[serde(default)]
    pub feedback: String,
    #[serde(default)]
    pub hint: String,
    #[serde(default)]
    pub next_focus: String,
}

impl PracticeFeedback {
    pub fn validate(&self) -> Result<()> {
        ensure(
            !self.feedback.trim().is_empty(),
            "practice feedback is empty",
        )
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ReasoningReport {
    #[serde(default)]
    pub observations: Vec<String>,
    #[serde(default)]
    pub strengths: Vec<String>,
    #[serde(default)]
    pub watchouts: Vec<String>,
    #[serde(default)]
    pub reasoning_style: String,
    #[serde(default)]
    pub updated_notes_markdown: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct QuestionRecord {
    pub id: String,
    pub stage: Stage,
    #[serde(default)]
    pub concept: String,
    pub prompt: String,
    pub options: Vec<String>,
    pub correct_index: usize,
    pub chosen_index: usize,
    pub correct: bool,
    pub confidence: u8,
    #[serde(default)]
    pub thinking: String,
    #[serde(default)]
    pub formulas: Vec<QuestionFormula>,
    #[serde(default)]
    pub explanation: String,
    #[serde(default)]
    pub feedback: String,
    #[serde(default)]
    pub hints_used: u8,
    #[serde(default)]
    pub created: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct MeasureState {
    #[serde(default)]
    pub concepts: Vec<Concept>,
    #[serde(default)]
    pub queue: Vec<QuestionSpec>,
    #[serde(default)]
    pub current: Option<QuestionSpec>,
    #[serde(default)]
    pub probe_counts: BTreeMap<String, u8>,
    #[serde(default)]
    pub is_probe: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct TeachState {
    #[serde(default)]
    pub subphase: Subphase,
    #[serde(default)]
    pub current_repair: Option<RepairResponse>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct PracticeState {
    #[serde(default)]
    pub problems: Vec<QuestionSpec>,
    #[serde(default)]
    pub current: Option<QuestionSpec>,
    #[serde(default)]
    pub answered: u32,
    #[serde(default)]
    pub total: u32,
    #[serde(default)]
    pub hints_shown: u8,
    #[serde(default)]
    pub followup_active: bool,
    #[serde(default)]
    pub results: Vec<bool>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SubjectChoice {
    pub subject: String,
    #[serde(default)]
    pub reason: String,
}

impl SubjectChoice {
    pub fn validate(&self) -> Result<()> {
        let length = self.subject.trim().chars().count();
        ensure(
            (2..=80).contains(&length),
            "the chosen subject must be between 2 and 80 characters",
        )?;
        ensure(
            !self.subject.contains('\n'),
            "the chosen subject must be a single line",
        )?;
        Ok(())
    }
}

/// A lesson title should name the content, not repeat the learner's situation.
pub fn lesson_title_from_plan(plan: &LessonPlan) -> String {
    let title = plan.title.trim();
    if !title.is_empty() && !looks_like_personal_goal(title) {
        return title.to_owned();
    }
    plan.steps
        .iter()
        .map(|step| step.concept.trim())
        .find(|concept| !concept.is_empty())
        .unwrap_or(title)
        .to_owned()
}

fn looks_like_personal_goal(title: &str) -> bool {
    let lower = title.to_lowercase();
    let first = lower.split_whitespace().next().unwrap_or("");
    matches!(
        first,
        "i" | "i'm" | "im" | "i’ve" | "ive" | "my" | "me" | "help" | "struggling" | "behind"
    ) || lower.contains(" help me")
        || lower.contains(" i am ")
        || lower.contains(" i'm ")
        || lower.contains(" my ")
        || lower.contains("need to")
        || lower.contains("want to")
        || lower.starts_with("ap ")
        || lower.starts_with("ib ")
        || lower.starts_with("honors ")
        || matches!(lower.as_str(), "new lesson" | "lesson" | "untitled")
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct LessonState {
    pub version: u32,
    pub id: String,
    pub subject_slug: String,
    pub subject_title: String,
    pub title: String,
    pub goal: String,
    pub phase: Phase,
    pub created: String,
    pub updated: String,
    pub measure: Option<MeasureState>,
    pub research: Option<ResearchBrief>,
    pub plan: Option<LessonPlan>,
    pub teach: TeachState,
    pub practice: PracticeState,
    pub answers: Vec<QuestionRecord>,
    pub blocked_concepts: Vec<String>,
    pub imported_file: String,
    pub imported_files: Vec<String>,
    pub notes: Vec<String>,
    pub next_goals: Vec<String>,
    #[serde(default)]
    pub followups: Vec<String>,
    #[serde(default = "default_true")]
    pub split_allowed: bool,
}

fn default_true() -> bool {
    true
}

impl LessonState {
    pub fn next_question_number(&self) -> usize {
        self.answers.len() + 1
    }

    pub fn current_step_index(&self) -> Option<usize> {
        self.plan
            .as_ref()?
            .steps
            .iter()
            .position(|step| step.status == StepStatus::Pending)
    }

    pub fn student_state(&self) -> &'static str {
        if self.phase == Phase::Done {
            "finished"
        } else {
            "in progress"
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct SubjectLink {
    pub subject: String,
    pub relation: String,
    #[serde(default)]
    pub concept: String,
    #[serde(default)]
    pub source: LinkSource,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Subject {
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub links: Vec<SubjectLink>,
    #[serde(default)]
    pub created: String,
    #[serde(default)]
    pub updated: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct LearnerProfile {
    #[serde(default)]
    pub updated: String,
    #[serde(default)]
    pub total_answers: u32,
    #[serde(default)]
    pub correct: u32,
    #[serde(default)]
    pub avg_confidence: f32,
    #[serde(default)]
    pub calibration_gap: f32,
    #[serde(default)]
    pub subjects: BTreeMap<String, u32>,
    #[serde(default)]
    pub recent_patterns: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct AnswerStats {
    pub total: u32,
    pub correct: u32,
    pub avg_confidence: f32,
    pub confidence_when_correct: f32,
    pub confidence_when_wrong: f32,
    pub calibration_gap: f32,
}

impl AnswerStats {
    pub fn from_records(records: &[QuestionRecord]) -> Self {
        if records.is_empty() {
            return Self::default();
        }
        let total = records.len() as u32;
        let correct = records.iter().filter(|record| record.correct).count() as u32;
        let avg_confidence = records
            .iter()
            .map(|record| f32::from(record.confidence))
            .sum::<f32>()
            / total as f32;
        let correct_records: Vec<&QuestionRecord> =
            records.iter().filter(|record| record.correct).collect();
        let wrong_records: Vec<&QuestionRecord> =
            records.iter().filter(|record| !record.correct).collect();
        let confidence_when_correct = if correct_records.is_empty() {
            0.0
        } else {
            correct_records
                .iter()
                .map(|record| f32::from(record.confidence))
                .sum::<f32>()
                / correct_records.len() as f32
        };
        let confidence_when_wrong = if wrong_records.is_empty() {
            0.0
        } else {
            wrong_records
                .iter()
                .map(|record| f32::from(record.confidence))
                .sum::<f32>()
                / wrong_records.len() as f32
        };
        let accuracy = correct as f32 / total as f32;
        Self {
            total,
            correct,
            avg_confidence,
            confidence_when_correct,
            confidence_when_wrong,
            calibration_gap: avg_confidence - accuracy * 100.0,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SubjectProgress {
    pub lessons: usize,
    pub completed: usize,
    pub total_answers: usize,
    pub correct: usize,
    pub avg_confidence: f32,
    pub secure: usize,
    pub shaky: usize,
    pub gap: usize,
    pub mastery: u8,
}

#[derive(Clone, Debug)]
pub struct LessonSummary {
    pub lab_languages: Vec<String>,
    pub id: String,
    pub subject_slug: String,
    pub subject_title: String,
    pub title: String,
    pub goal: String,
    pub phase: Phase,
    pub updated: String,
    pub answers: usize,
    pub correct: usize,
    pub path: std::path::PathBuf,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question() -> QuestionSpec {
        QuestionSpec {
            prompt: "Which statement is true?".to_owned(),
            options: vec![
                "first".to_owned(),
                "second".to_owned(),
                "third".to_owned(),
                "fourth".to_owned(),
            ],
            correct_index: 1,
            explanation: String::new(),
            concept: "vectors".to_owned(),
            hints: vec![],
            formulas: vec![],
            difficulty: 1,
            visual: None,
            visual_svg: String::new(),
            visual_alt: String::new(),
        }
    }

    #[test]
    fn formulas_are_validated() {
        let mut spec = question();
        spec.formulas = vec![QuestionFormula {
            name: "Newton".to_owned(),
            expression: "F = m a".to_owned(),
            why: "Force is mass times acceleration.".to_owned(),
        }];
        assert!(spec.validate().is_ok());
        spec.formulas[0].expression.clear();
        assert!(spec.validate().is_err());
    }

    #[test]
    fn flowchart_visuals_validate_edges() {
        let visual = QuestionVisual {
            kind: VisualKind::Flowchart,
            nodes: vec![
                FlowchartNode {
                    id: "start".to_owned(),
                    label: "Start".to_owned(),
                    detail: String::new(),
                },
                FlowchartNode {
                    id: "end".to_owned(),
                    label: "End".to_owned(),
                    detail: String::new(),
                },
            ],
            edges: vec![FlowchartEdge {
                from: "start".to_owned(),
                to: "end".to_owned(),
                label: "then".to_owned(),
            }],
            ..QuestionVisual::default()
        };
        assert!(visual.validate().is_ok());
        let mut broken = visual.clone();
        broken.edges[0].to = "missing".to_owned();
        assert!(broken.validate().is_err());
    }

    #[test]
    fn followup_lessons_need_goals() {
        let mut plan = LessonPlan {
            title: "Physics".to_owned(),
            steps: vec![PlanStep {
                lab: None,
                concept: "vectors".to_owned(),
                depends_on: Vec::new(),
                objective: "Use vectors.".to_owned(),
                prediction: question(),
                explanation: "A sufficiently detailed explanation of the idea.".to_owned(),
                check: question(),
                misconceptions: Vec::new(),
                status: StepStatus::Pending,
                repairs: 0,
            }],
            ..LessonPlan::default()
        };
        plan.followups = vec![LessonOutline {
            title: "Kinematics".to_owned(),
            goal: String::new(),
            scope: String::new(),
        }];
        assert!(plan.validate().is_err());
        plan.followups[0].goal = "Solve motion problems.".to_owned();
        assert!(plan.validate().is_ok());
    }

    #[test]
    fn question_visual_must_be_safe_svg() {
        let mut spec = question();
        spec.visual_svg = "<svg viewBox=\"0 0 600 360\"><text>graph</text></svg>".to_owned();
        assert!(spec.validate().is_ok());
        spec.visual_svg = "<svg viewBox=\"0 0 600 360\"><script>alert(1)</script></svg>".to_owned();
        assert!(spec.validate().is_err());
        spec.visual_svg.clear();
        spec.visual = Some(QuestionVisual {
            kind: VisualKind::FunctionPlot,
            alt: "A rising line.".to_owned(),
            x_range: Some([0.0, 5.0]),
            y_range: Some([0.0, 10.0]),
            series: vec![VisualSeries {
                expression: "2*x".to_owned(),
                label: "y = 2x".to_owned(),
            }],
            ..QuestionVisual::default()
        });
        assert!(spec.validate().is_ok());
        if let Some(visual) = &mut spec.visual {
            visual.series[0].expression = "2*x^".to_owned();
        }
        assert!(spec.validate().is_err());
    }

    #[test]
    fn personal_goal_titles_fall_back_to_the_first_concept() {
        let plan = LessonPlan {
            title: "I am severly behind in my AP".to_owned(),
            steps: vec![PlanStep {
                lab: None,
                concept: "1-D Kinematics".to_owned(),
                depends_on: Vec::new(),
                objective: "Describe motion".to_owned(),
                prediction: question(),
                explanation: "Motion has a direction and a rate.".to_owned(),
                check: question(),
                misconceptions: Vec::new(),
                status: StepStatus::Pending,
                repairs: 0,
            }],
            ..LessonPlan::default()
        };
        assert_eq!(lesson_title_from_plan(&plan), "1-D Kinematics");
        let plan = LessonPlan {
            title: "1-D Kinematics".to_owned(),
            ..plan
        };
        assert_eq!(lesson_title_from_plan(&plan), "1-D Kinematics");
        let plan = LessonPlan {
            title: "AP Physics C: Kinematics".to_owned(),
            ..plan
        };
        assert_eq!(lesson_title_from_plan(&plan), "1-D Kinematics");
    }

    #[test]
    fn numeric_options_use_thousandths_when_decimals_are_present() {
        let mut spec = question();
        spec.options = vec![
            "0.33 m".to_owned(),
            "0.5".to_owned(),
            "1".to_owned(),
            "1/3".to_owned(),
        ];
        spec.normalize("vectors");
        assert_eq!(spec.options, ["0.330 m", "0.500", "1.000", "1/3"]);
        let mut integers = question();
        integers.options = vec![
            "1".to_owned(),
            "2".to_owned(),
            "3".to_owned(),
            "4".to_owned(),
        ];
        integers.normalize("vectors");
        assert_eq!(integers.options, ["1", "2", "3", "4"]);
    }

    #[test]
    fn question_validation_rejects_duplicates() {
        let mut spec = question();
        spec.options[2] = " first ".to_owned();
        assert!(spec.validate().is_err());
    }

    #[test]
    fn stats_track_calibration() {
        let records = vec![
            QuestionRecord {
                id: "1".to_owned(),
                stage: Stage::Measure,
                concept: "a".to_owned(),
                prompt: "p".to_owned(),
                options: vec![],
                correct_index: 0,
                chosen_index: 0,
                correct: true,
                confidence: 80,
                thinking: String::new(),
                formulas: Vec::new(),
                explanation: String::new(),
                feedback: String::new(),
                hints_used: 0,
                created: now_iso(),
            },
            QuestionRecord {
                id: "2".to_owned(),
                stage: Stage::Teach,
                concept: "b".to_owned(),
                prompt: "p".to_owned(),
                options: vec![],
                correct_index: 0,
                chosen_index: 1,
                correct: false,
                confidence: 60,
                thinking: String::new(),
                formulas: Vec::new(),
                explanation: String::new(),
                feedback: String::new(),
                hints_used: 0,
                created: now_iso(),
            },
        ];
        let stats = AnswerStats::from_records(&records);
        assert_eq!(stats.total, 2);
        assert!((stats.avg_confidence - 70.0).abs() < f32::EPSILON);
        assert!((stats.calibration_gap - 20.0).abs() < f32::EPSILON);
    }
}
