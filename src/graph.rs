use crate::model::{Subject, SubjectProgress};
use crate::store::{Store, normalize_title};
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub struct SubjectNode {
    pub slug: String,
    pub title: String,
    pub progress: SubjectProgress,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct GraphEdge {
    pub from: String,
    pub to: String,
    pub relation: String,
    pub concept: String,
}

#[derive(Clone, Debug, Default)]
pub struct SubjectGraph {
    pub nodes: Vec<SubjectNode>,
    pub edges: Vec<GraphEdge>,
}

impl SubjectGraph {
    pub fn node(&self, slug: &str) -> Option<&SubjectNode> {
        self.nodes.iter().find(|node| node.slug == slug)
    }

    pub fn edges_for(&self, slug: &str) -> Vec<&GraphEdge> {
        let Some(node) = self.node(slug) else {
            return Vec::new();
        };
        self.edges
            .iter()
            .filter(|edge| edge.from == node.title || edge.to == node.title)
            .collect()
    }
}

pub fn build(store: &Store) -> Result<SubjectGraph> {
    let subjects = store.list_subjects()?;
    let mut nodes = Vec::new();
    for subject in &subjects {
        nodes.push(SubjectNode {
            slug: subject.slug.clone(),
            title: subject.title.clone(),
            progress: store.subject_progress(&subject.slug)?,
        });
    }
    nodes.sort_by_key(|a| a.title.to_lowercase());

    let mut edges: BTreeSet<GraphEdge> = BTreeSet::new();
    for subject in &subjects {
        for link in &subject.links {
            let target_title = resolve_subject_title(&subjects, &link.subject)
                .unwrap_or_else(|| link.subject.clone());
            if target_title.eq_ignore_ascii_case(&subject.title) {
                continue;
            }
            edges.insert(GraphEdge {
                from: subject.title.clone(),
                to: target_title,
                relation: link.relation.clone(),
                concept: link.concept.clone(),
            });
        }
    }

    let concepts_by_subject = concepts_by_subject(store, &subjects)?;
    let mut concept_owners: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (subject, concepts) in &concepts_by_subject {
        for concept in concepts {
            concept_owners
                .entry(concept.to_lowercase())
                .or_default()
                .push(subject.clone());
        }
    }
    for (concept, owners) in concept_owners {
        let owners: Vec<String> = owners
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if owners.len() < 2 {
            continue;
        }
        for left in 0..owners.len() {
            for right in (left + 1)..owners.len() {
                edges.insert(GraphEdge {
                    from: owners[left].clone(),
                    to: owners[right].clone(),
                    relation: "shares".to_owned(),
                    concept: concept.clone(),
                });
            }
        }
    }

    Ok(SubjectGraph {
        nodes,
        edges: edges.into_iter().collect(),
    })
}

fn resolve_subject_title(subjects: &[Subject], value: &str) -> Option<String> {
    let normalized = normalize_title(value);
    subjects
        .iter()
        .find(|subject| {
            normalize_title(&subject.title) == normalized
                || subject
                    .aliases
                    .iter()
                    .any(|alias| normalize_title(alias) == normalized)
                || subject.slug == crate::store::slugify(value)
        })
        .map(|subject| subject.title.clone())
}

fn concepts_by_subject(
    store: &Store,
    subjects: &[Subject],
) -> Result<BTreeMap<String, BTreeSet<String>>> {
    let mut result: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for subject in subjects {
        let mut concepts = BTreeSet::new();
        for summary in store
            .list_lessons()?
            .into_iter()
            .filter(|lesson| lesson.subject_slug == subject.slug)
        {
            let Ok(lesson) = store.load_lesson_at(&summary.path) else {
                continue;
            };
            if let Some(measure) = &lesson.measure {
                for concept in &measure.concepts {
                    insert_concept(&mut concepts, &concept.name);
                }
            }
            if let Some(plan) = &lesson.plan {
                for step in &plan.steps {
                    insert_concept(&mut concepts, &step.concept);
                }
            }
        }
        result.insert(subject.title.clone(), concepts);
    }
    Ok(result)
}

fn insert_concept(concepts: &mut BTreeSet<String>, value: &str) {
    let normalized = normalize_title(value);
    if normalized.len() >= 3 {
        concepts.insert(normalized);
    }
}

pub fn mastery_bar(percent: u8, width: usize) -> String {
    let filled = (usize::from(percent) * width + 50) / 100;
    format!(
        "{}{}",
        "█".repeat(filled),
        "░".repeat(width.saturating_sub(filled))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_explicit_and_shared_concept_edges() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("workspace")).unwrap();
        let (physics, _) = store.find_or_create_subject("Physics", "").unwrap();
        let (maths, _) = store.find_or_create_subject("Linear Algebra", "").unwrap();
        let mut subject = store.load_subject(&maths.slug).unwrap();
        subject.links.push(crate::model::SubjectLink {
            subject: "Physics".to_owned(),
            relation: "feeds into".to_owned(),
            concept: "vectors".to_owned(),
            source: crate::model::LinkSource::Planner,
        });
        store.save_subject(&subject).unwrap();

        for (subject, concept) in [(&physics, "vectors"), (&maths, "vectors")] {
            let mut lesson = store.create_lesson(subject, "goal", "lesson").unwrap();
            lesson.measure = Some(crate::model::MeasureState {
                concepts: vec![crate::model::Concept {
                    name: concept.to_owned(),
                    why: String::new(),
                    importance: crate::model::Importance::Critical,
                    status: crate::model::ConceptStatus::Secure,
                    evidence: vec![],
                }],
                ..crate::model::MeasureState::default()
            });
            store.save_lesson(&lesson).unwrap();
        }
        let graph = build(&store).unwrap();
        assert_eq!(graph.nodes.len(), 2);
        assert!(graph.edges.iter().any(|edge| edge.relation == "feeds into"));
        assert!(
            graph
                .edges
                .iter()
                .any(|edge| edge.relation == "shares" && edge.concept == "vectors")
        );
    }

    #[test]
    fn mastery_bar_is_fixed_width() {
        assert_eq!(mastery_bar(50, 10).chars().count(), 10);
        assert_eq!(mastery_bar(0, 4), "░░░░");
        assert_eq!(mastery_bar(100, 4), "████");
    }
}
