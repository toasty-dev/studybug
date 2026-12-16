use crate::agents::{
    FeedbackRequest, FollowupRequest, LearnerContext, MeasureRequest, PlanRequest, PracticeRequest,
    ProbeRequest, ReasoningRequest, RepairRequest, ResearchRequest, Tutor,
};
use crate::model::{
    AnswerStats, ConceptStatus, MeasureState, Phase, PracticeFeedback, PracticeState,
    QuestionRecord, QuestionSpec, ResearchBrief, Stage, Subphase, TeachState,
};
use crate::store::Store;
use crate::text::PushFormat;
use anyhow::{Context, Result, bail};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;

#[derive(Clone, Debug)]
pub struct SessionView {
    pub revision: u64,
    pub lab: Option<(usize, crate::model::Lab)>,
    pub phase: Phase,
    pub title: String,
    pub subject: String,
    pub label: String,
    pub body: String,
    pub question: Option<QuestionSpec>,
    pub progress: f32,
    pub hint_available: bool,
    pub can_finish: bool,
    pub done: bool,
    pub has_plan: bool,
    pub lesson_path: PathBuf,
    pub history: Vec<QuestionRecord>,
    pub next_lesson_title: Option<String>,
    pub next_lesson_path: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub enum SessionEvent {
    Status(String),
    View(Box<SessionView>),
    Hint { text: String, remaining: usize },
    Error(String),
}

#[derive(Clone, Debug)]
pub enum Command {
    Prepare,
    Answer {
        chosen: usize,
        confidence: u8,
        thinking: String,
    },
    Continue,
    Hint,
    Finish,
    MorePractice,
}

/// Start a session actor. All model calls happen on this task, so the UI never blocks.
pub fn spawn_session(
    store: Store,
    tutor: Arc<dyn Tutor>,
    lesson: crate::model::LessonState,
    events: mpsc::Sender<SessionEvent>,
) -> mpsc::Sender<Command> {
    let (commands_tx, mut commands_rx) = mpsc::channel::<Command>(8);
    tokio::spawn(async move {
        let mut controller = SessionController::new(store, tutor, lesson, events);
        if let Err(error) = controller.prepare().await {
            controller.send_error(error).await;
        }
        while let Some(command) = commands_rx.recv().await {
            let is_prepare = matches!(command, Command::Prepare);
            let snapshot = (!is_prepare).then(|| controller.lesson.clone());
            if let Err(error) = controller.handle(command).await {
                if let Some(snapshot) = snapshot {
                    controller.lesson = snapshot;
                    let _ = controller.store.save_lesson(&controller.lesson);
                }
                controller.send_error(error).await;
            }
        }
    });
    commands_tx
}

struct SessionController {
    store: Store,
    tutor: Arc<dyn Tutor>,
    lesson: crate::model::LessonState,
    events: mpsc::Sender<SessionEvent>,
    revision: u64,
    carry: String,
    reasoning: String,
    imported: Option<String>,
}

impl SessionController {
    fn new(
        store: Store,
        tutor: Arc<dyn Tutor>,
        lesson: crate::model::LessonState,
        events: mpsc::Sender<SessionEvent>,
    ) -> Self {
        let reasoning = store.load_reasoning().unwrap_or_default();
        let imported = store.load_import(&lesson).unwrap_or(None);
        Self {
            store,
            tutor,
            lesson,
            events,
            revision: 0,
            carry: String::new(),
            reasoning,
            imported,
        }
    }

    async fn handle(&mut self, command: Command) -> Result<()> {
        match command {
            Command::Prepare => self.prepare().await,
            Command::Answer {
                chosen,
                confidence,
                thinking,
            } => self.answer(chosen, confidence, thinking).await,
            Command::Continue => self.continue_reading().await,
            Command::Hint => self.reveal_hint().await,
            Command::Finish => {
                let carry = std::mem::take(&mut self.carry);
                self.finish_with(carry, true).await
            }
            Command::MorePractice => self.more_practice().await,
        }
    }

    async fn prepare(&mut self) -> Result<()> {
        match self.lesson.phase {
            Phase::Measure => self.prepare_measure().await,
            Phase::Plan => self.build_plan().await,
            Phase::Teach => self.send_teach_view().await,
            Phase::Practice => self.prepare_practice().await,
            Phase::Done => self.send_done_view().await,
        }
    }

    async fn prepare_measure(&mut self) -> Result<()> {
        if self.lesson.measure.is_none() {
            self.status("Mapping what this lesson depends on...").await;
            let request = MeasureRequest {
                context: self.context(),
            };
            let plan = self.tutor.measure(request).await?;
            let count = plan.questions.len();
            self.lesson.measure = Some(MeasureState {
                concepts: plan.concepts,
                queue: plan.questions,
                ..MeasureState::default()
            });
            self.lesson
                .notes
                .push(format!("Mapped {count} prerequisite concepts."));
            self.save()?;
        }
        let has_current = self
            .lesson
            .measure
            .as_ref()
            .is_some_and(|measure| measure.current.is_some());
        if !has_current {
            let next = self.take_next_measure_question();
            if !next {
                self.lesson.phase = Phase::Plan;
                self.lesson.teach = TeachState::default();
                self.save()?;
                return self.build_plan().await;
            }
            self.save()?;
        }
        self.send_measure_view().await
    }

    fn take_next_measure_question(&mut self) -> bool {
        let Some(measure) = self.lesson.measure.as_mut() else {
            return false;
        };
        if measure.current.is_some() {
            return true;
        }
        if measure.queue.is_empty() {
            return false;
        }
        measure.current = Some(measure.queue.remove(0));
        measure.is_probe = false;
        true
    }

    async fn build_plan(&mut self) -> Result<()> {
        self.lesson.phase = Phase::Plan;
        self.save()?;
        let measure_summary = self.measure_summary();
        if self.lesson.research.is_none() {
            self.status("Researching the lesson...").await;
            let request = ResearchRequest {
                context: self.context(),
                measure_summary: measure_summary.clone(),
            };
            let research = match self.tutor.research(request).await {
                Ok(research) => research,
                Err(error) => {
                    self.lesson
                        .notes
                        .push(format!("Research could not run: {error:#}"));
                    ResearchBrief {
                        summary: "Research tools could not run, so this lesson was planned from the model's existing knowledge.".to_owned(),
                        notes: vec![format!("Research failed: {error:#}")],
                        ..ResearchBrief::default()
                    }
                }
            };
            if let Err(error) = self
                .store
                .update_subject_links(&self.lesson.subject_slug, &research.linked_subjects)
            {
                self.lesson
                    .notes
                    .push(format!("Could not save subject links: {error:#}"));
            }
            self.lesson.research = Some(research);
            self.save()?;
        }
        self.status("Planning the lesson...").await;
        let research = self
            .lesson
            .research
            .clone()
            .context("research brief is missing")?;
        let request = PlanRequest {
            context: self.context(),
            measure_summary,
            research,
            allow_split: self.lesson.split_allowed,
        };
        let mut plan = self.tutor.plan(request).await?;
        let title = crate::model::lesson_title_from_plan(&plan);
        plan.title.clone_from(&title);
        self.lesson.title = title;
        self.lesson.next_goals.clone_from(&plan.next_goals);
        let outlines = if self.lesson.split_allowed && self.lesson.followups.is_empty() {
            plan.followups.clone()
        } else {
            Vec::new()
        };
        if !outlines.is_empty() {
            self.lesson.followups = self.create_followups(&outlines)?;
        }
        self.lesson.plan = Some(plan);
        self.lesson.teach = TeachState::default();
        self.lesson.phase = Phase::Teach;
        self.lesson.notes.push("Lesson plan created.".to_owned());
        self.save()?;
        self.send_teach_view().await
    }

    fn create_followups(&self, outlines: &[crate::model::LessonOutline]) -> Result<Vec<String>> {
        if outlines.is_empty() {
            return Ok(Vec::new());
        }
        let (subject, _) = self
            .store
            .find_or_create_subject(&self.lesson.subject_title, "")?;
        let mut ids = Vec::with_capacity(outlines.len());
        for outline in outlines {
            let mut next = self
                .store
                .create_lesson(&subject, &outline.goal, &outline.title)?;
            next.split_allowed = false;
            next.notes.push(format!(
                "Follow-up to {}: {}",
                self.lesson.title,
                outline.scope.trim()
            ));
            if let Some(imported) = &self.imported {
                self.store
                    .attach_import(&mut next, "Series source", imported)?;
            }
            self.store.save_lesson(&next)?;
            ids.push(next.id);
        }
        Ok(ids)
    }

    async fn send_measure_view(&mut self) -> Result<()> {
        let (question, measured, total, is_probe, why) = {
            let measure = self
                .lesson
                .measure
                .as_ref()
                .context("measurement has not started")?;
            let question = measure
                .current
                .clone()
                .context("there is no measurement question ready")?;
            let measured = measure
                .concepts
                .iter()
                .filter(|concept| concept.status != ConceptStatus::Unknown)
                .count();
            let why = measure
                .concepts
                .iter()
                .find(|concept| concept.name.eq_ignore_ascii_case(&question.concept))
                .map_or_else(String::new, |concept| concept.why.clone());
            (
                question,
                measured,
                measure.concepts.len(),
                measure.is_probe,
                why,
            )
        };
        let mut body = self.take_carry();
        if !why.trim().is_empty() && !is_probe {
            if !body.is_empty() {
                body.push_str("\n\n");
            }
            body.push_format(format_args!("**Why this matters:** {}", why.trim()));
        }
        let label = format!(
            "Pretest · {} of {} prerequisites",
            (measured + 1).min(total),
            total
        );
        let mut view = self.shell(
            label,
            body,
            Some(question),
            measured as f32 / total.max(1) as f32,
        );
        view.hint_available = false;
        self.send_view(view).await;
        Ok(())
    }

    async fn send_teach_view(&mut self) -> Result<()> {
        let Some(plan) = self.lesson.plan.clone() else {
            bail!("the lesson plan is missing");
        };
        let Some(step_index) = self.lesson.current_step_index() else {
            let carry = std::mem::take(&mut self.carry);
            return self.enter_practice(carry).await;
        };
        let step = plan.steps[step_index].clone();
        let total_steps = plan.steps.len();
        let done_steps = plan
            .steps
            .iter()
            .filter(|step| step.status != crate::model::StepStatus::Pending)
            .count();

        let mut subphase = self.lesson.teach.subphase;
        let has_repair = self.lesson.teach.current_repair.is_some();
        if matches!(subphase, Subphase::RepairExplain | Subphase::RepairCheck) && !has_repair {
            subphase = Subphase::Check;
            self.lesson.teach.subphase = Subphase::Check;
        }

        let mut body = self.take_carry();

        let (label, question) = match subphase {
            Subphase::Overview => {
                if !body.is_empty() {
                    body.push_str("\n\n");
                }
                body.push_str("## Lesson map\n\n");
                if !plan.summary.trim().is_empty() {
                    body.push_str(plan.summary.trim());
                    body.push_str("\n\n");
                }
                if !plan.starting_point.trim().is_empty() {
                    body.push_format(format_args!(
                        "**Starting point:** {}\n\n",
                        plan.starting_point.trim()
                    ));
                }
                for (index, step) in plan.steps.iter().enumerate() {
                    body.push_format(format_args!(
                        "- **{}. {}** · {}\n",
                        index + 1,
                        step.concept,
                        step_status_label(step.status)
                    ));
                    if !step.objective.trim().is_empty() {
                        body.push_format(format_args!("  {}\n", step.objective.trim()));
                    }
                }
                ("Plan · lesson map".to_owned(), None)
            }
            Subphase::Predict => {
                if !step.objective.trim().is_empty() {
                    if !body.is_empty() {
                        body.push_str("\n\n");
                    }
                    body.push_format(format_args!("**Objective:** {}", step.objective.trim()));
                }
                (
                    format!("Teach · {} of {} · Prediction", step_index + 1, total_steps),
                    Some(step.prediction.clone()),
                )
            }
            Subphase::Explain => {
                if let Some(record) = self.last_answer_for_prompt(&step.prediction.prompt) {
                    let feedback = answer_feedback(&step.prediction, &record);
                    if !body.is_empty() {
                        body.push_str("\n\n");
                    }
                    body.push_str(&feedback);
                }
                if !body.is_empty() {
                    body.push_str("\n\n");
                }
                body.push_str(&step.explanation);
                (
                    format!(
                        "Teach · {} of {} · Explanation",
                        step_index + 1,
                        total_steps
                    ),
                    None,
                )
            }
            Subphase::Check => (
                format!("Teach · {} of {} · Check", step_index + 1, total_steps),
                Some(step.check.clone()),
            ),
            Subphase::RepairExplain => {
                let repair = self
                    .lesson
                    .teach
                    .current_repair
                    .clone()
                    .context("the repair explanation is missing")?;
                if !body.is_empty() {
                    body.push_str("\n\n");
                }
                body.push_format(format_args!(
                    "**Diagnosis:** {}\n\n",
                    repair.diagnosis.trim()
                ));
                body.push_str(&repair.explanation);
                (
                    format!("Teach · {} of {} · Repair", step_index + 1, total_steps),
                    None,
                )
            }
            Subphase::RepairCheck => {
                let repair = self
                    .lesson
                    .teach
                    .current_repair
                    .clone()
                    .context("the repair check is missing")?;
                (
                    format!(
                        "Teach · {} of {} · Repair check",
                        step_index + 1,
                        total_steps
                    ),
                    Some(repair.check.clone()),
                )
            }
        };
        let progress = done_steps as f32 / total_steps.max(1) as f32;
        let mut view = self.shell(label, body, question, progress);
        if subphase == Subphase::Explain
            && let Some(lab) = step.lab
        {
            view.body = format!("## {} lab\n{}\n\n{}", lab.language, lab.task, view.body);
            view.lab = Some((step_index, lab));
        }
        self.send_view(view).await;
        Ok(())
    }

    async fn continue_reading(&mut self) -> Result<()> {
        match self.lesson.phase {
            Phase::Teach => match self.lesson.teach.subphase {
                Subphase::Overview => {
                    self.lesson.teach.subphase = Subphase::Predict;
                    self.save()?;
                    self.send_teach_view().await
                }
                Subphase::Explain => {
                    self.lesson.teach.subphase = Subphase::Check;
                    self.lesson.teach.current_repair = None;
                    self.save()?;
                    self.send_teach_view().await
                }
                Subphase::RepairExplain => {
                    self.lesson.teach.subphase = Subphase::RepairCheck;
                    self.save()?;
                    self.send_teach_view().await
                }
                _ => self.send_teach_view().await,
            },
            _ => self.prepare().await,
        }
    }

    async fn reveal_hint(&mut self) -> Result<()> {
        if self.lesson.phase != Phase::Practice {
            return Ok(());
        }
        let Some(question) = self.lesson.practice.current.clone() else {
            return Ok(());
        };
        if question.hints.is_empty() {
            self.events
                .send(SessionEvent::Hint {
                    text: "This problem does not have a hint.".to_owned(),
                    remaining: 0,
                })
                .await
                .ok();
            return Ok(());
        }
        let index = self.lesson.practice.hints_shown as usize;
        if index >= question.hints.len() {
            self.events
                .send(SessionEvent::Hint {
                    text: "That is the last hint for this problem.".to_owned(),
                    remaining: 0,
                })
                .await
                .ok();
            return Ok(());
        }
        let text = question.hints[index].clone();
        self.lesson.practice.hints_shown = self.lesson.practice.hints_shown.saturating_add(1);
        self.save()?;
        self.events
            .send(SessionEvent::Hint {
                text,
                remaining: question.hints.len() - index - 1,
            })
            .await
            .ok();
        Ok(())
    }

    async fn answer(&mut self, chosen: usize, confidence: u8, thinking: String) -> Result<()> {
        let thinking = truncate(thinking.trim(), 4000);
        match self.lesson.phase {
            Phase::Measure => self.answer_measure(chosen, confidence, thinking).await,
            Phase::Teach => self.answer_teach(chosen, confidence, thinking).await,
            Phase::Practice => self.answer_practice(chosen, confidence, thinking).await,
            Phase::Plan | Phase::Done => bail!("this screen is not asking a question"),
        }
    }

    async fn answer_measure(
        &mut self,
        chosen: usize,
        confidence: u8,
        thinking: String,
    ) -> Result<()> {
        let (question, is_probe) = {
            let measure = self
                .lesson
                .measure
                .as_ref()
                .context("measurement has not started")?;
            (
                measure
                    .current
                    .clone()
                    .context("there is no measurement question ready")?,
                measure.is_probe,
            )
        };
        if chosen >= question.options.len() {
            bail!("that answer is not one of the four options");
        }
        let record =
            self.record_answer(Stage::Measure, &question, chosen, confidence, &thinking, 0)?;
        let feedback = answer_feedback(&question, &record);
        let concept = question.concept.clone();
        let probe_key = concept.to_lowercase();

        if is_probe {
            let any_correct = self
                .lesson
                .answers
                .iter()
                .filter(|answer| {
                    answer.stage == Stage::Measure && answer.concept.eq_ignore_ascii_case(&concept)
                })
                .any(|answer| answer.correct);
            let status = if any_correct {
                ConceptStatus::Shaky
            } else {
                ConceptStatus::Gap
            };
            self.set_concept_status(&concept, status, &record.id);
            if let Some(measure) = self.lesson.measure.as_mut() {
                measure.is_probe = false;
                measure.current = None;
            }
            self.save()?;
            self.carry = feedback;
            return self.after_measure_concept().await;
        }

        let probe_count = self
            .lesson
            .measure
            .as_ref()
            .and_then(|measure| measure.probe_counts.get(&probe_key).copied())
            .unwrap_or(0);
        if (!record.correct || confidence < 40) && probe_count == 0 {
            if let Some(measure) = self.lesson.measure.as_mut() {
                measure.probe_counts.insert(probe_key, 1);
            }
            self.status("Writing one follow-up probe...").await;
            let probe = self
                .tutor
                .probe(ProbeRequest {
                    context: self.context(),
                    concept: concept.clone(),
                    prompt: question.prompt.clone(),
                    options: question.options.clone(),
                    correct_index: question.correct_index,
                    chosen_index: chosen,
                    confidence,
                    thinking: thinking.clone(),
                })
                .await?;
            if let Some(measure) = self.lesson.measure.as_mut() {
                measure.current = Some(probe);
                measure.is_probe = true;
            }
            self.save()?;
            self.carry = format!(
                "{feedback}\n\nOne follow-up will show whether this is a gap or just uncertainty."
            );
            return self.send_measure_view().await;
        }

        let status = if record.correct {
            if confidence >= 55 {
                ConceptStatus::Secure
            } else {
                ConceptStatus::Shaky
            }
        } else {
            ConceptStatus::Gap
        };
        self.set_concept_status(&concept, status, &record.id);
        if let Some(measure) = self.lesson.measure.as_mut() {
            measure.current = None;
            measure.is_probe = false;
        }
        self.save()?;
        self.carry = feedback;
        self.after_measure_concept().await
    }

    async fn after_measure_concept(&mut self) -> Result<()> {
        let next = self.take_next_measure_question();
        self.save()?;
        if next {
            return self.send_measure_view().await;
        }
        self.lesson.phase = Phase::Plan;
        self.lesson.teach = TeachState::default();
        self.lesson
            .notes
            .push("Starting point measured.".to_owned());
        self.save()?;
        self.build_plan().await
    }

    fn set_concept_status(&mut self, name: &str, status: ConceptStatus, evidence: &str) {
        if let Some(measure) = self.lesson.measure.as_mut()
            && let Some(concept) = measure
                .concepts
                .iter_mut()
                .find(|concept| concept.name.eq_ignore_ascii_case(name))
        {
            concept.status = status;
            if !evidence.is_empty() {
                concept.evidence.push(evidence.to_owned());
            }
        }
    }

    async fn answer_teach(
        &mut self,
        chosen: usize,
        confidence: u8,
        thinking: String,
    ) -> Result<()> {
        let (step_index, subphase) = {
            let index = self
                .lesson
                .current_step_index()
                .context("there is no teaching step ready")?;
            (index, self.lesson.teach.subphase)
        };
        let step = self
            .lesson
            .plan
            .as_ref()
            .context("lesson plan missing")?
            .steps[step_index]
            .clone();
        let question = match subphase {
            Subphase::Predict => step.prediction.clone(),
            Subphase::Check => step.check.clone(),
            Subphase::RepairCheck => self
                .lesson
                .teach
                .current_repair
                .as_ref()
                .context("repair check missing")?
                .check
                .clone(),
            Subphase::Overview | Subphase::Explain | Subphase::RepairExplain => {
                bail!("this screen is not asking a question")
            }
        };
        if chosen >= question.options.len() {
            bail!("that answer is not one of the four options");
        }
        let record =
            self.record_answer(Stage::Teach, &question, chosen, confidence, &thinking, 0)?;
        let feedback = answer_feedback(&question, &record);

        if subphase == Subphase::Predict {
            self.lesson.teach.subphase = Subphase::Explain;
            self.save()?;
            return self.send_teach_view().await;
        }

        if record.correct {
            let provisional = if confidence >= 55 {
                crate::model::StepStatus::Done
            } else {
                crate::model::StepStatus::Shaky
            };
            if let Some(plan) = self.lesson.plan.as_mut()
                && let Some(step) = plan.steps.get_mut(step_index)
            {
                step.status = provisional;
                step.repairs = 0;
            }
            self.lesson.teach.subphase = Subphase::Predict;
            self.lesson.teach.current_repair = None;
            self.lesson
                .blocked_concepts
                .retain(|concept| !concept.eq_ignore_ascii_case(&step.concept));
            self.save()?;
            self.carry = feedback;
            return self.advance_teach().await;
        }

        let repairs = self
            .lesson
            .plan
            .as_ref()
            .context("lesson plan missing")?
            .steps[step_index]
            .repairs;
        if repairs < 2 {
            let attempt = repairs + 1;
            self.status("Repairing the idea behind that answer...")
                .await;
            let repair = self
                .tutor
                .repair(RepairRequest {
                    context: self.context(),
                    concept: step.concept.clone(),
                    objective: step.objective.clone(),
                    explanation: step.explanation.clone(),
                    prompt: question.prompt.clone(),
                    options: question.options.clone(),
                    correct_index: question.correct_index,
                    chosen_index: chosen,
                    confidence,
                    thinking: thinking.clone(),
                    attempt,
                })
                .await?;
            if let Some(plan) = self.lesson.plan.as_mut()
                && let Some(step) = plan.steps.get_mut(step_index)
            {
                step.repairs = attempt;
            }
            self.lesson.teach.current_repair = Some(repair);
            self.lesson.teach.subphase = Subphase::RepairExplain;
            self.lesson
                .notes
                .push(format!("Repair {} for {}.", attempt, step.concept));
            self.save()?;
            self.carry = format!(
                "{feedback}\n\nThat check did not pass, so we are repairing the idea before anything else builds on it."
            );
            return self.send_teach_view().await;
        }

        if let Some(plan) = self.lesson.plan.as_mut()
            && let Some(step) = plan.steps.get_mut(step_index)
        {
            step.status = crate::model::StepStatus::Blocked;
        }
        if !self
            .lesson
            .blocked_concepts
            .iter()
            .any(|concept| concept.eq_ignore_ascii_case(&step.concept))
        {
            self.lesson.blocked_concepts.push(step.concept.clone());
        }
        self.lesson.teach.subphase = Subphase::Predict;
        self.lesson.teach.current_repair = None;
        self.lesson
            .notes
            .push(format!("Set aside {} for another pass.", step.concept));
        self.save()?;
        self.carry = format!(
            "{feedback}\n\nThis idea is not secure yet, so the lesson stops here rather than building on it. Practice will target it directly."
        );
        let carry = std::mem::take(&mut self.carry);
        self.enter_practice(carry).await
    }

    async fn advance_teach(&mut self) -> Result<()> {
        if self.lesson.current_step_index().is_some() {
            self.lesson.teach.subphase = Subphase::Predict;
            self.save()?;
            self.send_teach_view().await
        } else {
            let carry = std::mem::take(&mut self.carry);
            self.enter_practice(carry).await
        }
    }

    async fn enter_practice(&mut self, carry: String) -> Result<()> {
        self.lesson.phase = Phase::Practice;
        if self.lesson.practice.total == 0 {
            self.lesson.practice = PracticeState::default();
        }
        self.carry = carry;
        self.save()?;
        self.prepare_practice().await
    }

    async fn prepare_practice(&mut self) -> Result<()> {
        self.lesson.phase = Phase::Practice;
        self.save()?;
        let practice = self.lesson.practice.clone();
        if practice.total == 0 {
            self.status("Building practice problems...").await;
            let request = PracticeRequest {
                context: self.context(),
                plan_summary: self.plan_summary(),
                focus: self.practice_focus(),
            };
            let pool = self.tutor.practice_pool(request).await?;
            let mut problems = pool.problems;
            let total = u32::try_from(problems.len()).unwrap_or(u32::MAX);
            let current = if problems.is_empty() {
                None
            } else {
                Some(problems.remove(0))
            };
            self.lesson.practice = PracticeState {
                problems,
                current,
                total,
                ..PracticeState::default()
            };
            self.lesson
                .notes
                .push(format!("Practice set with {total} problems."));
            self.save()?;
        } else if practice.current.is_none() && practice.problems.is_empty() {
            if practice.answered >= practice.total {
                let carry = std::mem::take(&mut self.carry);
                return self.finish_with(carry, false).await;
            }
            bail!("practice state is inconsistent; no current problem");
        } else if practice.current.is_none()
            && let Some(practice) = self.lesson.practice.problems.first().cloned()
        {
            self.lesson.practice.problems.remove(0);
            self.lesson.practice.current = Some(practice);
            self.save()?;
        }
        self.send_practice_view().await
    }

    async fn send_practice_view(&mut self) -> Result<()> {
        let (question, answered, total, followup) = {
            let practice = &self.lesson.practice;
            let question = practice
                .current
                .clone()
                .context("there is no practice problem ready")?;
            (
                question,
                practice.answered,
                practice.total,
                practice.followup_active,
            )
        };
        let label = if followup {
            format!("Practice · {answered} of {total} · retry")
        } else {
            format!("Practice · {} of {total}", (answered + 1).min(total))
        };
        let hint_available = self
            .lesson
            .practice
            .current
            .as_ref()
            .is_some_and(|question| {
                (self.lesson.practice.hints_shown as usize) < question.hints.len()
            });
        let body = self.take_carry();
        let mut view = self.shell(
            label,
            body,
            Some(question),
            answered as f32 / total.max(1) as f32,
        );
        view.hint_available = hint_available;
        self.send_view(view).await;
        Ok(())
    }

    async fn answer_practice(
        &mut self,
        chosen: usize,
        confidence: u8,
        thinking: String,
    ) -> Result<()> {
        let (question, followup_active, hints_used) = {
            let practice = &self.lesson.practice;
            (
                practice
                    .current
                    .clone()
                    .context("there is no practice problem ready")?,
                practice.followup_active,
                practice.hints_shown,
            )
        };
        if chosen >= question.options.len() {
            bail!("that answer is not one of the four options");
        }
        let record = self.record_answer(
            Stage::Practice,
            &question,
            chosen,
            confidence,
            &thinking,
            hints_used,
        )?;
        self.status("Coaching this attempt...").await;
        let feedback_error;
        let feedback = match self
            .tutor
            .practice_feedback(FeedbackRequest {
                context: self.context(),
                concept: question.concept.clone(),
                prompt: question.prompt.clone(),
                options: question.options.clone(),
                correct_index: question.correct_index,
                chosen_index: chosen,
                explanation: question.explanation.clone(),
                confidence,
                thinking: thinking.clone(),
                hints_used,
            })
            .await
        {
            Ok(feedback) => {
                feedback_error = None;
                feedback
            }
            Err(error) => {
                feedback_error = Some(format!("{error:#}"));
                PracticeFeedback {
                    feedback: if record.correct {
                        "Correct. The decisive move is in the explanation above.".to_owned()
                    } else {
                        "Not yet. Compare your move with the explanation above.".to_owned()
                    },
                    hint: String::new(),
                    next_focus: String::new(),
                }
            }
        };
        if let Some(error) = &feedback_error {
            self.lesson
                .notes
                .push(format!("Practice feedback could not be generated: {error}"));
        }
        if let Some(saved) = self
            .lesson
            .answers
            .iter_mut()
            .rev()
            .find(|answer| answer.id == record.id)
        {
            saved.feedback.clone_from(&feedback.feedback);
        }
        let mut carry = answer_feedback(&question, &record);
        if !feedback.feedback.trim().is_empty() {
            carry.push_format(format_args!("\n\n**Coach:** {}", feedback.feedback.trim()));
        }
        if !record.correct && !feedback.hint.trim().is_empty() {
            carry.push_format(format_args!(
                "\n\n**A next hint:** {}",
                feedback.hint.trim()
            ));
        }

        if !followup_active {
            self.lesson.practice.answered = self.lesson.practice.answered.saturating_add(1);
            self.lesson.practice.results.push(record.correct);
        }

        if !record.correct && !followup_active {
            self.status("Building one problem aimed at that reasoning...")
                .await;
            let followup = self
                .tutor
                .practice_followup(FollowupRequest {
                    context: self.context(),
                    concept: question.concept.clone(),
                    prompt: question.prompt.clone(),
                    chosen_text: question.chosen_text(chosen).to_owned(),
                    correct_text: question.correct_text().to_owned(),
                    feedback: feedback.feedback.clone(),
                    thinking,
                })
                .await;
            match followup {
                Ok(followup) => {
                    self.lesson.practice.current = Some(followup);
                    self.lesson.practice.hints_shown = 0;
                    self.lesson.practice.followup_active = true;
                    self.save()?;
                    self.carry = carry;
                    return self.send_practice_view().await;
                }
                Err(error) => {
                    self.lesson
                        .notes
                        .push(format!("Could not build a follow-up problem: {error:#}"));
                }
            }
        }

        self.lesson.practice.followup_active = false;
        if let Some(next) = self.lesson.practice.problems.first().cloned() {
            self.lesson.practice.problems.remove(0);
            self.lesson.practice.current = Some(next);
            self.lesson.practice.hints_shown = 0;
            self.save()?;
            self.carry = carry;
            return self.send_practice_view().await;
        }
        self.lesson.practice.current = None;
        self.save()?;
        self.finish_with(carry, false).await
    }

    async fn finish_with(&mut self, carry: String, early: bool) -> Result<()> {
        if self.lesson.phase == Phase::Done {
            self.carry = carry;
            return self.send_done_view().await;
        }
        self.status("Updating your learner profile...").await;
        let all_answers = self
            .store
            .all_answers()
            .unwrap_or_else(|_| self.lesson.answers.clone());
        let stats = AnswerStats::from_records(&all_answers);
        let request = ReasoningRequest {
            answers: all_answers,
            prior_notes: self.reasoning.clone(),
            subject: self.lesson.subject_title.clone(),
            goal: self.lesson.goal.clone(),
            stats: stats.clone(),
        };
        match self.tutor.reason(request).await {
            Ok(report) => {
                if !report.updated_notes_markdown.trim().is_empty() {
                    self.reasoning = report.updated_notes_markdown;
                }
                let mut profile = self.store.build_profile().unwrap_or_default();
                profile.recent_patterns = report
                    .watchouts
                    .iter()
                    .chain(report.observations.iter())
                    .take(6)
                    .cloned()
                    .collect();
                profile.updated = crate::model::now_iso();
                if let Err(error) = self.store.save_reasoning(&self.reasoning, &profile) {
                    self.lesson
                        .notes
                        .push(format!("Could not save the learner profile: {error:#}"));
                }
            }
            Err(error) => {
                self.lesson
                    .notes
                    .push(format!("Learner profile update failed: {error:#}"));
            }
        }
        if let Some(plan) = &self.lesson.plan {
            self.lesson.next_goals.clone_from(&plan.next_goals);
        }
        if early {
            self.lesson
                .notes
                .push("Session ended before practice finished.".to_owned());
        }
        self.lesson.phase = Phase::Done;
        self.lesson.notes.push("Session finished.".to_owned());
        self.save()?;
        self.carry = carry;
        self.send_done_view().await
    }

    async fn more_practice(&mut self) -> Result<()> {
        if self.lesson.plan.is_none() {
            bail!("there is no lesson plan to practise");
        }
        if self.lesson.phase != Phase::Done {
            bail!("practice can be renewed after the lesson is finished");
        }
        self.lesson.phase = Phase::Practice;
        self.lesson.practice = PracticeState::default();
        "A fresh set of problems from the same lesson. The coach will adapt to this session."
            .clone_into(&mut self.carry);
        self.save()?;
        self.prepare_practice().await
    }

    async fn send_done_view(&mut self) -> Result<()> {
        let stats = AnswerStats::from_records(&self.lesson.answers);
        let mut body = self.take_carry();
        if !body.is_empty() {
            body.push_str("\n\n");
        }
        body.push_str("## Session complete\n\n");
        body.push_format(format_args!(
            "**Score:** {} of {} correct · **Average confidence:** {:.0}%\n\n",
            stats.correct, stats.total, stats.avg_confidence
        ));
        if stats.total > 0 {
            let alignment = if stats.calibration_gap.abs() < 12.0 {
                "Confidence and accuracy are well aligned.".to_owned()
            } else if stats.calibration_gap > 0.0 {
                format!(
                    "Confidence runs {:.0} points above accuracy. The checks are seeing more than the feeling does.",
                    stats.calibration_gap
                )
            } else {
                format!(
                    "You are underestimating yourself by {:.0} points.",
                    stats.calibration_gap.abs()
                )
            };
            body.push_format(format_args!("**Calibration:** {alignment}\n\n"));
        }
        if let Some(measure) = &self.lesson.measure {
            let solid: Vec<&str> = measure
                .concepts
                .iter()
                .filter(|concept| concept.status == ConceptStatus::Secure)
                .map(|concept| concept.name.as_str())
                .collect();
            let forming: Vec<&str> = measure
                .concepts
                .iter()
                .filter(|concept| {
                    matches!(concept.status, ConceptStatus::Shaky | ConceptStatus::Gap)
                })
                .map(|concept| concept.name.as_str())
                .collect();
            if !solid.is_empty() {
                body.push_str("### Solid now\n\n");
                for concept in solid {
                    body.push_format(format_args!("- {concept}\n"));
                }
                body.push('\n');
            }
            if !forming.is_empty() {
                body.push_str("### Still forming\n\n");
                for concept in forming {
                    body.push_format(format_args!("- {concept}\n"));
                }
                body.push('\n');
            }
        }
        if let Some(plan) = &self.lesson.plan {
            body.push_str("### Taught this session\n\n");
            for step in &plan.steps {
                body.push_format(format_args!(
                    "- {} · {}\n",
                    step.concept,
                    step_status_label(step.status)
                ));
            }
            body.push('\n');
            if !plan.next_goals.is_empty() {
                body.push_str("### Carry forward\n\n");
                for goal in &plan.next_goals {
                    body.push_format(format_args!("- {goal}\n"));
                }
                body.push('\n');
            }
        }
        let mut next_lessons = Vec::new();
        for id in &self.lesson.followups {
            if let Ok(next) = self.store.load_lesson(id) {
                next_lessons.push(next);
            }
        }
        if !next_lessons.is_empty() {
            body.push_str("### Up next\n\n");
            for next in &next_lessons {
                body.push_format(format_args!("- {}\n", next.title));
            }
            body.push('\n');
        }
        let path = self.store.lesson_dir(&self.lesson);
        body.push_format(format_args!(
            "### Files\n\n`{}`\n\nYour transcript, lesson plan, questions, and resources are saved there.",
            path.display()
        ));
        let mut view = self.shell("Session complete", body, None, 1.0);
        view.done = true;
        view.can_finish = false;
        view.hint_available = false;
        if let Some(next) = next_lessons.first() {
            view.next_lesson_title = Some(next.title.clone());
            view.next_lesson_path = Some(self.store.lesson_dir(next));
        }
        self.send_view(view).await;
        Ok(())
    }

    fn shell(
        &self,
        label: impl Into<String>,
        body: String,
        question: Option<QuestionSpec>,
        progress: f32,
    ) -> SessionView {
        SessionView {
            revision: 0,
            lab: None,
            phase: self.lesson.phase,
            title: self.lesson.title.clone(),
            subject: self.lesson.subject_title.clone(),
            label: label.into(),
            body,
            question,
            progress: progress.clamp(0.0, 1.0),
            hint_available: false,
            can_finish: self.lesson.phase != Phase::Done,
            done: false,
            has_plan: self.lesson.plan.is_some(),
            lesson_path: self.store.lesson_dir(&self.lesson),
            history: self.lesson.answers.iter().rev().take(30).cloned().collect(),
            next_lesson_title: None,
            next_lesson_path: None,
        }
    }

    async fn send_view(&mut self, mut view: SessionView) {
        self.revision = self.revision.saturating_add(1);
        view.revision = self.revision;
        let _ = self.events.send(SessionEvent::View(Box::new(view))).await;
    }

    async fn status(&self, text: impl Into<String>) {
        let _ = self.events.send(SessionEvent::Status(text.into())).await;
    }

    async fn send_error(&self, error: anyhow::Error) {
        let message = truncate(&format!("{error:#}"), 1600);
        let _ = self.events.send(SessionEvent::Error(message)).await;
    }

    fn save(&self) -> Result<()> {
        self.store.save_lesson(&self.lesson)
    }

    fn record_answer(
        &mut self,
        stage: Stage,
        question: &QuestionSpec,
        chosen: usize,
        confidence: u8,
        thinking: &str,
        hints_used: u8,
    ) -> Result<QuestionRecord> {
        let record = QuestionRecord {
            id: format!("{:03}", self.lesson.next_question_number()),
            stage,
            concept: question.concept.clone(),
            prompt: question.prompt.clone(),
            options: question.options.clone(),
            correct_index: question.correct_index,
            chosen_index: chosen,
            correct: question.correct_index == chosen,
            confidence,
            thinking: thinking.to_owned(),
            formulas: question.formulas.clone(),
            explanation: question.explanation.clone(),
            feedback: String::new(),
            hints_used,
            created: crate::model::now_iso(),
        };
        self.store.append_answer(&mut self.lesson, record.clone())?;
        Ok(record)
    }

    fn last_answer_for_prompt(&self, prompt: &str) -> Option<QuestionRecord> {
        self.lesson
            .answers
            .iter()
            .rev()
            .find(|answer| answer.prompt == prompt)
            .cloned()
    }

    fn take_carry(&mut self) -> String {
        std::mem::take(&mut self.carry)
    }

    fn context(&self) -> LearnerContext {
        LearnerContext {
            subject: self.lesson.subject_title.clone(),
            goal: self.lesson.goal.clone(),
            reasoning: self.reasoning.clone(),
            imported: self.imported.clone(),
        }
    }

    fn measure_summary(&self) -> String {
        let Some(measure) = &self.lesson.measure else {
            return "No diagnostic was completed.".to_owned();
        };
        let mut out = String::new();
        for concept in &measure.concepts {
            out.push_format(format_args!(
                "- {} · {} · {}\n",
                concept.name,
                concept_status_label(concept.status),
                concept.why
            ));
        }
        out
    }

    fn practice_focus(&self) -> Vec<String> {
        let mut focus = Vec::new();
        if let Some(plan) = &self.lesson.plan {
            focus.extend(plan.practice_focus.iter().cloned());
        }
        focus.extend(self.lesson.blocked_concepts.iter().cloned());
        if let Some(measure) = &self.lesson.measure {
            for concept in &measure.concepts {
                if matches!(concept.status, ConceptStatus::Shaky | ConceptStatus::Gap) {
                    focus.push(concept.name.clone());
                }
            }
        }
        if let Some(plan) = &self.lesson.plan {
            for step in &plan.steps {
                if matches!(
                    step.status,
                    crate::model::StepStatus::Shaky | crate::model::StepStatus::Blocked
                ) {
                    focus.push(step.concept.clone());
                }
            }
            if focus.is_empty() {
                focus.extend(plan.steps.iter().map(|step| step.concept.clone()));
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        focus
            .into_iter()
            .filter(|concept| seen.insert(concept.to_lowercase()))
            .collect()
    }

    fn plan_summary(&self) -> String {
        let Some(plan) = &self.lesson.plan else {
            return "No plan.".to_owned();
        };
        let mut out = format!("# {}\n\n{}\n\n", plan.title, plan.summary);
        if !plan.starting_point.is_empty() {
            out.push_format(format_args!("Starting point: {}\n\n", plan.starting_point));
        }
        for step in &plan.steps {
            out.push_format(format_args!("## {}\n\n", step.concept));
            if !step.objective.is_empty() {
                out.push_format(format_args!("Objective: {}\n\n", step.objective));
            }
            out.push_format(format_args!("{}\n\n", truncate(&step.explanation, 1200)));
            if !step.misconceptions.is_empty() {
                out.push_format(format_args!(
                    "Misconceptions: {}\n\n",
                    step.misconceptions.join("; ")
                ));
            }
        }
        out
    }
}

fn answer_feedback(question: &QuestionSpec, record: &QuestionRecord) -> String {
    let chosen = question.chosen_text(record.chosen_index);
    let mut out = format!(
        "**Your answer:** {chosen} · {}\n\n",
        if record.correct {
            "correct"
        } else {
            "not correct"
        }
    );
    if !record.correct {
        out.push_format(format_args!(
            "**Correct answer:** {}\n\n",
            question.correct_text()
        ));
    }
    if !question.explanation.trim().is_empty() {
        out.push_str(question.explanation.trim());
        out.push('\n');
    }
    if record.correct && record.confidence < 35 {
        out.push_str("\nYou were right but unsure. The next check is whether it holds when the wording changes.");
    }
    out
}

fn concept_status_label(status: ConceptStatus) -> &'static str {
    match status {
        ConceptStatus::Unknown => "not pretested",
        ConceptStatus::Gap => "gap",
        ConceptStatus::Shaky => "shaky",
        ConceptStatus::Secure => "secure",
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

fn truncate(value: &str, limit: usize) -> String {
    if value.chars().count() <= limit {
        return value.to_owned();
    }
    let mut out: String = value.chars().take(limit).collect();
    out.push_str("...");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{
        FeedbackRequest, FollowupRequest, MeasureRequest, PlanRequest, PracticeRequest,
        ProbeRequest, ReasoningRequest, RepairRequest, ResearchRequest, SubjectRequest,
    };
    use crate::model::{
        Concept, Importance, LessonPlan, MeasurePlan, PlanStep, PracticePool, QuestionSpec,
        ReasoningReport, RepairResponse, ResearchBrief, Resource, SubjectChoice,
    };
    use async_trait::async_trait;
    use std::time::Duration;
    use tokio::time::timeout;

    #[derive(Default)]
    struct FakeTutor {
        fail_checks: bool,
    }

    fn question(prompt: &str, concept: &str, correct: usize) -> QuestionSpec {
        QuestionSpec {
            prompt: prompt.to_owned(),
            options: vec![
                "alpha".to_owned(),
                "beta".to_owned(),
                "gamma".to_owned(),
                "delta".to_owned(),
            ],
            correct_index: correct,
            explanation: "Because alpha is the invariant.".to_owned(),
            concept: concept.to_owned(),
            hints: vec!["Look at the invariant.".to_owned()],
            formulas: Vec::new(),
            difficulty: 1,
            visual: None,
            visual_svg: String::new(),
            visual_alt: String::new(),
        }
    }

    #[async_trait]
    impl Tutor for FakeTutor {
        async fn choose_subject(&self, _request: SubjectRequest) -> Result<SubjectChoice> {
            Ok(SubjectChoice {
                subject: "Geometry".to_owned(),
                reason: "test subject".to_owned(),
            })
        }

        async fn measure(&self, _request: MeasureRequest) -> Result<MeasurePlan> {
            Ok(MeasurePlan {
                concepts: vec![
                    Concept {
                        name: "foundations".to_owned(),
                        why: "everything depends on it".to_owned(),
                        importance: Importance::Critical,
                        status: crate::model::ConceptStatus::Unknown,
                        evidence: Vec::new(),
                    },
                    Concept {
                        name: "notation".to_owned(),
                        why: "you must read it".to_owned(),
                        importance: Importance::Critical,
                        status: crate::model::ConceptStatus::Unknown,
                        evidence: Vec::new(),
                    },
                ],
                questions: vec![
                    question("first diagnostic question", "foundations", 0),
                    question("second diagnostic question", "notation", 0),
                ],
            })
        }

        async fn probe(&self, request: ProbeRequest) -> Result<QuestionSpec> {
            Ok(question("follow-up probe", &request.concept, 0))
        }

        async fn research(&self, _request: ResearchRequest) -> Result<ResearchBrief> {
            Ok(ResearchBrief {
                summary: "A compact research brief.".to_owned(),
                resources: vec![Resource {
                    title: "Example".to_owned(),
                    url: String::new(),
                    note: String::new(),
                    verified: false,
                }],
                ..ResearchBrief::default()
            })
        }

        async fn plan(&self, _request: PlanRequest) -> Result<LessonPlan> {
            Ok(LessonPlan {
                title: "Vectors".to_owned(),
                summary: "Build from the invariant.".to_owned(),
                starting_point: "One gap.".to_owned(),
                steps: vec![PlanStep {
                    lab: Some(crate::model::Lab {
                        language: "python".into(),
                        task: "Print the invariant".into(),
                        starter: "print(1)".into(),
                        expected: "1".into(),
                    }),
                    concept: "foundations".to_owned(),
                    depends_on: Vec::new(),
                    objective: "Use the invariant.".to_owned(),
                    prediction: question("predict the outcome", "foundations", 0),
                    explanation: "Start from what a vector is and derive the rule, so the result feels forced rather than memorised.".to_owned(),
                    check: question(
                        "check the idea",
                        "foundations",
                        usize::from(self.fail_checks),
                    ),
                    misconceptions: Vec::new(),
                    status: crate::model::StepStatus::Pending,
                    repairs: 0,
                }],
                practice_focus: vec!["foundations".to_owned()],
                next_goals: vec!["Practise transfer.".to_owned()],
                followups: vec![crate::model::LessonOutline {
                    title: "Eigenvectors".to_owned(),
                    goal: "Understand eigenvectors".to_owned(),
                    scope: "The next topic in the series.".to_owned(),
                }],
            })
        }

        async fn repair(&self, request: RepairRequest) -> Result<RepairResponse> {
            Ok(RepairResponse {
                diagnosis: "You treated the invariant as optional.".to_owned(),
                explanation:
                    "Use the smallest case: apply the invariant and compare the two predictions."
                        .to_owned(),
                check: question(
                    "repair check",
                    &request.concept,
                    usize::from(self.fail_checks),
                ),
            })
        }

        async fn practice_pool(&self, _request: PracticeRequest) -> Result<PracticePool> {
            Ok(PracticePool {
                problems: vec![
                    question("practice one", "foundations", 0),
                    question("practice two", "foundations", 0),
                ],
            })
        }

        async fn practice_feedback(&self, _request: FeedbackRequest) -> Result<PracticeFeedback> {
            Ok(PracticeFeedback {
                feedback: "The decisive move is the invariant.".to_owned(),
                hint: "Try naming the invariant first.".to_owned(),
                next_focus: "Invariants.".to_owned(),
            })
        }

        async fn practice_followup(&self, request: FollowupRequest) -> Result<QuestionSpec> {
            Ok(question("follow-up practice", &request.concept, 0))
        }

        async fn reason(&self, _request: ReasoningRequest) -> Result<ReasoningReport> {
            Ok(ReasoningReport {
                observations: vec!["Builds from examples.".to_owned()],
                strengths: vec!["Good transfer.".to_owned()],
                watchouts: vec!["Confidence can outrun accuracy.".to_owned()],
                reasoning_style: "Concrete first.".to_owned(),
                updated_notes_markdown: "# Learner\n\nBuilds from examples.".to_owned(),
            })
        }
    }

    async fn next_view(receiver: &mut mpsc::Receiver<SessionEvent>) -> SessionView {
        loop {
            let event = timeout(Duration::from_secs(5), receiver.recv())
                .await
                .expect("timed out waiting for the session")
                .expect("session channel closed");
            match event {
                SessionEvent::View(view) => return *view,
                SessionEvent::Status(_) | SessionEvent::Hint { .. } => {}
                SessionEvent::Error(error) => panic!("session error: {error}"),
            }
        }
    }

    #[tokio::test]
    async fn full_session_moves_through_all_four_stages() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("workspace")).unwrap();
        let (subject, _) = store.find_or_create_subject("Geometry", "").unwrap();
        let lesson = store
            .create_lesson(&subject, "Understand vectors", "")
            .unwrap();
        let tutor: Arc<dyn Tutor> = Arc::new(FakeTutor::default());
        let (events_tx, mut events_rx) = mpsc::channel(64);
        let commands = spawn_session(store.clone(), tutor, lesson.clone(), events_tx);

        let view = next_view(&mut events_rx).await;
        assert_eq!(view.phase, Phase::Measure);
        assert_eq!(
            view.question
                .as_ref()
                .map(|question| question.prompt.as_str()),
            Some("first diagnostic question")
        );

        commands
            .send(Command::Answer {
                chosen: 1,
                confidence: 20,
                thinking: "guessing".to_owned(),
            })
            .await
            .unwrap();
        let view = next_view(&mut events_rx).await;
        assert_eq!(
            view.question
                .as_ref()
                .map(|question| question.prompt.as_str()),
            Some("follow-up probe")
        );

        commands
            .send(Command::Answer {
                chosen: 1,
                confidence: 30,
                thinking: "still unsure".to_owned(),
            })
            .await
            .unwrap();
        let view = next_view(&mut events_rx).await;
        assert_eq!(
            view.question
                .as_ref()
                .map(|question| question.prompt.as_str()),
            Some("second diagnostic question")
        );

        commands
            .send(Command::Answer {
                chosen: 0,
                confidence: 80,
                thinking: "because alpha".to_owned(),
            })
            .await
            .unwrap();
        let view = next_view(&mut events_rx).await;
        assert_eq!(view.phase, Phase::Teach);
        assert!(view.label.contains("lesson map"));
        assert!(view.question.is_none());

        commands.send(Command::Continue).await.unwrap();
        let view = next_view(&mut events_rx).await;
        assert!(view.label.contains("Prediction"));
        assert!(view.question.is_some());

        commands
            .send(Command::Answer {
                chosen: 0,
                confidence: 70,
                thinking: "prediction".to_owned(),
            })
            .await
            .unwrap();
        let view = next_view(&mut events_rx).await;
        assert!(view.label.contains("Explanation"));
        assert!(view.body.contains("Print the invariant"));
        assert!(view.lab.is_some());
        assert!(view.question.is_none());

        commands.send(Command::Continue).await.unwrap();
        let view = next_view(&mut events_rx).await;
        assert!(view.label.contains("Check"));
        assert!(view.lab.is_none());
        assert!(view.question.is_some());

        commands
            .send(Command::Answer {
                chosen: 1,
                confidence: 60,
                thinking: "wrong model".to_owned(),
            })
            .await
            .unwrap();
        let view = next_view(&mut events_rx).await;
        assert!(view.label.contains("Repair"));
        assert!(view.question.is_none());
        assert!(view.body.contains("Diagnosis"));

        commands.send(Command::Continue).await.unwrap();
        let view = next_view(&mut events_rx).await;
        assert!(view.label.contains("Repair check"));

        commands
            .send(Command::Answer {
                chosen: 0,
                confidence: 80,
                thinking: "invariant".to_owned(),
            })
            .await
            .unwrap();
        let view = next_view(&mut events_rx).await;
        assert_eq!(view.phase, Phase::Practice);
        assert!(view.label.starts_with("Practice"));

        commands
            .send(Command::Answer {
                chosen: 0,
                confidence: 75,
                thinking: "invariant again".to_owned(),
            })
            .await
            .unwrap();
        let view = next_view(&mut events_rx).await;
        assert!(view.label.starts_with("Practice"));

        commands
            .send(Command::Answer {
                chosen: 0,
                confidence: 80,
                thinking: "same".to_owned(),
            })
            .await
            .unwrap();
        let view = next_view(&mut events_rx).await;
        assert!(view.done);
        assert_eq!(view.phase, Phase::Done);
        assert_eq!(view.next_lesson_title.as_deref(), Some("Eigenvectors"));
        assert!(view.next_lesson_path.is_some());

        let saved = store.load_lesson(&lesson.id).unwrap();
        assert_eq!(saved.phase, Phase::Done);
        assert!(saved.answers.len() >= 8);
        let dir = store.lesson_dir(&saved);
        assert!(dir.join("transcript.md").exists());
        assert!(dir.join("resources.md").exists());
        assert!(
            store
                .load_reasoning()
                .unwrap()
                .contains("Builds from examples")
        );

        let (resume_tx, mut resume_rx) = mpsc::channel(16);
        let _resume_commands = spawn_session(
            store.clone(),
            Arc::new(FakeTutor::default()),
            saved.clone(),
            resume_tx,
        );
        let resumed = next_view(&mut resume_rx).await;
        assert!(resumed.done);
        assert_eq!(resumed.phase, Phase::Done);
    }

    #[tokio::test]
    async fn repeated_failed_repairs_stop_the_teaching_thread() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("workspace")).unwrap();
        let (subject, _) = store.find_or_create_subject("Geometry", "").unwrap();
        let lesson = store
            .create_lesson(&subject, "Understand vectors", "")
            .unwrap();
        let tutor: Arc<dyn Tutor> = Arc::new(FakeTutor { fail_checks: true });
        let (events_tx, mut events_rx) = mpsc::channel(64);
        let commands = spawn_session(store.clone(), tutor, lesson.clone(), events_tx);

        let _view = next_view(&mut events_rx).await;
        commands
            .send(Command::Answer {
                chosen: 0,
                confidence: 80,
                thinking: "first".to_owned(),
            })
            .await
            .unwrap();
        let _view = next_view(&mut events_rx).await;
        commands
            .send(Command::Answer {
                chosen: 0,
                confidence: 80,
                thinking: "second".to_owned(),
            })
            .await
            .unwrap();
        let plan_view = next_view(&mut events_rx).await;
        assert!(plan_view.label.contains("lesson map"));
        commands.send(Command::Continue).await.unwrap();
        let _view = next_view(&mut events_rx).await;
        commands
            .send(Command::Answer {
                chosen: 1,
                confidence: 60,
                thinking: "prediction".to_owned(),
            })
            .await
            .unwrap();
        let _view = next_view(&mut events_rx).await;
        commands.send(Command::Continue).await.unwrap();
        let _view = next_view(&mut events_rx).await;
        for _ in 0..3 {
            commands
                .send(Command::Answer {
                    chosen: 0,
                    confidence: 60,
                    thinking: "same wrong model".to_owned(),
                })
                .await
                .unwrap();
            let view = next_view(&mut events_rx).await;
            assert!(!view.done);
            if view.phase == Phase::Practice {
                assert!(view.question.is_some());
                let saved = store.load_lesson(&lesson.id).unwrap();
                assert!(
                    saved
                        .blocked_concepts
                        .iter()
                        .any(|concept| concept == "foundations")
                );
                assert_eq!(
                    saved.plan.as_ref().unwrap().steps.first().unwrap().status,
                    crate::model::StepStatus::Blocked
                );
                return;
            }
            commands.send(Command::Continue).await.unwrap();
            let _view = next_view(&mut events_rx).await;
        }
        panic!("the teaching thread never stopped after failed repairs");
    }
}
