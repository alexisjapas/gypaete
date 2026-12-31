//! What the files of a repository say its owner has to decide: the lines
//! `- Decide: ...` of its topics (ADR 0066) and the decision records that
//! are still proposed.

use crate::wire;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DecisionList {
    /// Those of the topics first, in the order of their names, then the
    /// records, the last one first.
    pub decisions: Vec<Decision>,
    /// How many files were not looked at: too many, or it took too long.
    pub left_out: u64,
}

/// One decision that is written, and that nobody has to have asked about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Decision {
    /// The name of the topic that has it. Empty for a record that no topic
    /// names, as the title, the purpose and the question.
    pub topic: String,
    pub topic_title: String,
    /// What the topic is for.
    pub purpose: String,
    /// In one line.
    pub question: String,
    /// What there is to read, from the top of the working tree; empty for
    /// none.
    pub document: String,
    /// When that is a record that is still proposed, its title.
    pub record_title: String,
    /// What that record says in short.
    pub short: String,
    /// What it changes for the owner, what is recommended and what happens if
    /// they refuse, in the words of whoever asked. Empty when nobody said.
    pub changes: String,
    pub recommended: String,
    pub refused: String,
    /// The worktree it was read in, by its name; empty for the main one.
    pub worktree: String,
}

/// Asks for the document of one of them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReadDecisionDocument {
    pub repository: String,
    pub worktree: String,
    pub document: String,
}

pub(crate) fn list_to_wire(list: &DecisionList) -> wire::DecisionList {
    let decision = |decision: &Decision| wire::Decision {
        topic: decision.topic.clone(),
        topic_title: decision.topic_title.clone(),
        purpose: decision.purpose.clone(),
        question: decision.question.clone(),
        document: decision.document.clone(),
        record_title: decision.record_title.clone(),
        short: decision.short.clone(),
        changes: decision.changes.clone(),
        recommended: decision.recommended.clone(),
        refused: decision.refused.clone(),
        worktree: decision.worktree.clone(),
    };
    wire::DecisionList {
        decisions: list.decisions.iter().map(decision).collect(),
        left_out: list.left_out,
    }
}

pub(crate) fn list_from_wire(list: wire::DecisionList) -> DecisionList {
    let decision = |decision: wire::Decision| Decision {
        topic: decision.topic,
        topic_title: decision.topic_title,
        purpose: decision.purpose,
        question: decision.question,
        document: decision.document,
        record_title: decision.record_title,
        short: decision.short,
        changes: decision.changes,
        recommended: decision.recommended,
        refused: decision.refused,
        worktree: decision.worktree,
    };
    DecisionList {
        decisions: list.decisions.into_iter().map(decision).collect(),
        left_out: list.left_out,
    }
}

pub(crate) fn read_to_wire(read: &ReadDecisionDocument) -> wire::ReadDecisionDocument {
    wire::ReadDecisionDocument {
        repository: read.repository.clone(),
        worktree: read.worktree.clone(),
        document: read.document.clone(),
    }
}

pub(crate) fn read_from_wire(read: wire::ReadDecisionDocument) -> ReadDecisionDocument {
    ReadDecisionDocument {
        repository: read.repository,
        worktree: read.worktree,
        document: read.document,
    }
}
