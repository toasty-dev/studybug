use crate::model::Phase;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pose {
    Idle,
    Thinking,
    Asking,
    Explaining,
    Cheering,
    Confused,
}

pub(crate) struct Mascot {
    pub art: [&'static str; 4],
    pub prompt: &'static str,
}

pub(crate) fn for_view(
    busy: bool,
    error: bool,
    done: bool,
    phase: Option<Phase>,
    has_question: bool,
) -> Pose {
    if error {
        Pose::Confused
    } else if busy {
        Pose::Thinking
    } else if done {
        Pose::Cheering
    } else if has_question {
        Pose::Asking
    } else if phase.is_some() {
        Pose::Explaining
    } else {
        Pose::Idle
    }
}

impl Pose {
    pub(crate) fn mascot(self) -> Mascot {
        match self {
            Self::Idle => Mascot {
                art: [r"   \ /   ", r"  (o.o)  ", r"  /|_|\  ", r"   / \   "],
                prompt: "What are we learning?",
            },
            Self::Thinking => Mascot {
                art: [r"   \ / ? ", r"  (o.o)  ", r"  /|_|\  ", r"   / \   "],
                prompt: "Let me think...",
            },
            Self::Asking => Mascot {
                art: [r"   \_/   ", r"  (o.o)  ", r"  /|_|\ ?", r"   / \   "],
                prompt: "What do you notice?",
            },
            Self::Explaining => Mascot {
                art: [r"   \ /   ", r"  (o.o)  ", r"  /|_|\  ", r"   / \   "],
                prompt: "Does this click?",
            },
            Self::Cheering => Mascot {
                art: [r"   \o/   ", r"  (^_^)  ", r"  /|_|\  ", r"   / \   "],
                prompt: "You got this.",
            },
            Self::Confused => Mascot {
                art: [r"   \ /   ", r"  (o_o)  ", r"  /|_|\  ", r"   / \   "],
                prompt: "Let's try that again.",
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poses_have_art_and_prompts() {
        for pose in [
            Pose::Idle,
            Pose::Thinking,
            Pose::Asking,
            Pose::Explaining,
            Pose::Cheering,
            Pose::Confused,
        ] {
            let mascot = pose.mascot();
            assert!(mascot.art.iter().all(|line| !line.is_empty()));
            assert_ne!(mascot.prompt, "");
        }
    }
}
