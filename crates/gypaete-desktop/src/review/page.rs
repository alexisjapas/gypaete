//! The review in words of a worktree that is ready (ADR 0059): what it says,
//! in its order, and who stands behind each thing it says. Nothing here
//! draws: `workspace/review/words.rs` does.
//!
//! Gypaete checked what comes from git; a second agent, which did not write
//! the change, gave its opinion; its author claims the rest. The marks do
//! not depend on whether the news is good.

use gypaete_client::{
    Asked, ChangedScene, Outcome, Pictures, PicturesStep, Readiness, ReviewStep, WorktreeChanges,
};

/// Who stands behind what is said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Who {
    /// Gypaete found it out itself, from git and from the check.
    Checked,
    /// The reviewer of ADR 0058: an opinion of an agent that did not write
    /// the change.
    Reviewer,
    /// The agent that wrote the change: its word only.
    Author,
}

/// Something said, with who says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Said {
    pub(crate) who: Who,
    pub(crate) words: String,
}

impl Said {
    fn new(who: Who, words: impl Into<String>) -> Self {
        Self {
            who,
            words: words.into(),
        }
    }
}

/// One of the marks in the row under the title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Chip {
    pub(crate) said: Said,
    /// It is for the user to look at before merging.
    pub(crate) gold: bool,
}

/// What the user should look at before merging, in gold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ToLookAt {
    /// What it is kept by, when the user says that it does not matter:
    /// `point:3`, `test:<name>`, `asked`.
    pub(crate) key: String,
    /// What the reviewer found, in a sentence.
    pub(crate) what: String,
    /// What its author answered, when it did.
    pub(crate) answer: Option<String>,
    /// What its author is asked, with "Have it fixed".
    pub(crate) to_fix: String,
    /// The user said that it does not matter: it is folded.
    pub(crate) waved: bool,
}

/// The page, in its order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Page {
    /// The line of `gypaete ready`.
    pub(crate) title: String,
    /// Under it: the worktree, how many commits, and which commit was read.
    pub(crate) under: String,
    pub(crate) chips: Vec<Chip>,
    /// Where the review is, when something is missing or under way.
    pub(crate) state: Option<Said>,
    /// What changes for the user.
    pub(crate) for_you: Vec<Said>,
    /// What the pictures show, or why there are none.
    pub(crate) pictures: String,
    /// The same, in a few words, for the question of a merge.
    pub(crate) pictures_short: String,
    /// The scenes that changed, to be shown before and after.
    pub(crate) drawn: Option<Drawn>,
    pub(crate) to_look_at: Vec<ToLookAt>,
    /// The notes of the reviewer and the risks its author gave.
    pub(crate) good_to_know: Vec<Said>,
    /// What Gypaete checked besides the marks.
    pub(crate) checked: Vec<String>,
}

impl Page {
    /// The first sentence of what changes for the user, with who says it:
    /// else the line of `gypaete ready`, which is the word of its author.
    pub(crate) fn first(&self) -> Said {
        match self.for_you.first() {
            Some(said) => Said::new(said.who, sentences(&said.words, 1)),
            None => Said::new(Who::Author, end_sentence(&self.title)),
        }
    }

    /// How many points are to be looked at, and were not waved away.
    pub(crate) fn points(&self) -> usize {
        self.to_look_at.iter().filter(|point| !point.waved).count()
    }
}

/// The pictures that were drawn and differ, to be read from the daemon.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Drawn {
    /// What the pictures of main, and those of the worktree, are kept by.
    pub(crate) before: String,
    pub(crate) after: String,
    /// The scenes on both sides that differ, the first shown.
    pub(crate) changed: Vec<ChangedScene>,
}

/// What the page is made of.
pub(crate) struct Facts<'a> {
    /// The name of the worktree.
    pub(crate) worktree: &'a str,
    /// The commit that is ready.
    pub(crate) head: &'a str,
    pub(crate) readiness: &'a Readiness,
    /// What git says of its files, once it said it.
    pub(crate) changes: Option<&'a WorktreeChanges>,
    /// The repository has its review off (ADR 0058).
    pub(crate) review_off: bool,
    pub(crate) now_unix_ms: u64,
    /// The keys of the points the user said do not matter.
    pub(crate) waved: &'a [String],
}

/// The most sentences of what changes, from each.
const SENTENCES: usize = 3;
/// The most of what is good to know that is shown before the rest is folded.
pub(crate) const GOOD_TO_KNOW: usize = 3;
/// The most areas that are named as not touched.
const UNTOUCHED: usize = 6;

/// The page of a worktree that is ready.
pub(crate) fn page(facts: &Facts) -> Page {
    let readiness = facts.readiness;
    let card = &readiness.card;
    let review = readiness.review.as_ref();
    // What the reviewer said counts, unless it counts for nothing.
    let verdict = review.and_then(|review| {
        let verdict = review.verdict.as_ref()?;
        let counts =
            !matches!(review.step, ReviewStep::Void(_)) && verdict.outcome != Outcome::Unable;
        counts.then_some(verdict)
    });
    let since = facts.changes.map_or(0, |changes| changes.since_reviewed);

    let mut page = Page {
        title: match readiness.summary.trim() {
            "" => "Ready to merge".to_owned(),
            summary => upper_first(summary),
        },
        ..Page::default()
    };

    // Under the title.
    let mut under = vec![facts.worktree.to_owned(), commits(readiness.ahead)];
    under.push(match review {
        None => "not reviewed".to_owned(),
        Some(review) => match &review.step {
            ReviewStep::Running if review.verdict.is_none() => "being reviewed".to_owned(),
            ReviewStep::Running | ReviewStep::Returned => "being reviewed again".to_owned(),
            ReviewStep::Void(_) => "not reviewed".to_owned(),
            ReviewStep::Over if verdict.is_none() => "not reviewed".to_owned(),
            ReviewStep::Over if review.head == facts.head || since == 0 => {
                "reviewed at the commit that is ready".to_owned()
            }
            ReviewStep::Over => format!("reviewed {} before", commits(since)),
        },
    });
    page.under = under.join(" · ");

    // What changes for the user.
    if let Some(verdict) = verdict {
        let does = sentences(&verdict.does, SENTENCES);
        if !does.is_empty() {
            page.for_you.push(Said::new(Who::Reviewer, does));
        }
    }
    let for_you = sentences(&card.for_you, SENTENCES);
    if !for_you.is_empty() {
        page.for_you.push(Said::new(Who::Author, for_you));
    }
    if !card.how_to_see.trim().is_empty() {
        let how = one_paragraph(&card.how_to_see);
        page.for_you
            .push(Said::new(Who::Author, format!("To see it: {how}")));
    }

    // What to look at.
    if let Some(verdict) = verdict {
        let missing = verdict.missing.trim();
        let asked = match verdict.asked {
            Asked::Partly => Some("It does only part of what was asked"),
            Asked::No => Some("It does not do what was asked"),
            Asked::Yes | Asked::Unknown => None,
        };
        if let Some(asked) = asked {
            let what = if missing.is_empty() {
                format!("{asked}.")
            } else {
                format!("{asked}: {}", end_sentence(missing))
            };
            page.to_look_at.push(ToLookAt {
                key: "asked".to_owned(),
                to_fix: format!(
                    "Do what was asked and is missing: {}",
                    end_sentence(missing)
                ),
                what,
                answer: None,
                waved: false,
            });
        }
        for point in verdict.blocking() {
            let details = point.details.trim();
            page.to_look_at.push(ToLookAt {
                key: format!("point:{}", point.number),
                what: end_sentence(point.what.trim()),
                answer: Some(point.answer.trim())
                    .filter(|answer| !answer.is_empty())
                    .map(end_sentence),
                to_fix: if details.is_empty() {
                    end_sentence(point.what.trim())
                } else {
                    format!(
                        "{} {}",
                        end_sentence(point.what.trim()),
                        end_sentence(details)
                    )
                },
                waved: false,
            });
        }
        for test in &verdict.tests.named {
            let done = if test.removed {
                "was removed"
            } else {
                "was turned off"
            };
            let why = test.why.trim();
            let what = if why.is_empty() {
                format!("The test {} {done}.", test.name)
            } else {
                format!("The test {} {done}: {}", test.name, end_sentence(why))
            };
            page.to_look_at.push(ToLookAt {
                key: format!("test:{}", test.name),
                to_fix: format!("Put the test {} back, as it was before.", test.name),
                what,
                answer: None,
                waved: false,
            });
        }
    }
    for point in &mut page.to_look_at {
        point.waved = facts.waved.contains(&point.key);
    }

    // What is good to know.
    if let Some(verdict) = verdict {
        let notes = verdict.points.iter().filter(|point| !point.blocking);
        page.good_to_know
            .extend(notes.map(|point| Said::new(Who::Reviewer, end_sentence(point.what.trim()))));
    }
    page.good_to_know.extend(
        items(&card.could_go_wrong)
            .into_iter()
            .map(|risk| Said::new(Who::Author, risk)),
    );
    if !card.not_done.trim().is_empty() {
        let not_done = one_paragraph(&card.not_done);
        page.good_to_know
            .push(Said::new(Who::Author, format!("Not done: {not_done}")));
    }

    // The marks.
    let goes = if readiness.behind == 0 {
        "Goes with main"
    } else {
        "Goes with main, which moved on"
    };
    page.chips.push(Chip {
        said: Said::new(Who::Checked, goes),
        gold: false,
    });
    if let Some(changes) = facts.changes {
        let touches = match &changes.touches[..] {
            [] => "Touches nothing".to_owned(),
            [one] => format!("Touches {one} only"),
            [one, two] => format!("Touches {one} and {two}"),
            [one, rest @ ..] => format!("Touches {one} and {} more", rest.len()),
        };
        page.chips.push(Chip {
            said: Said::new(Who::Checked, touches),
            gold: false,
        });
    }
    let documentation = facts.changes.is_some_and(is_documentation);
    let shown = pictures(
        facts.readiness.pictures.as_ref(),
        documentation,
        facts.now_unix_ms,
    );
    if let Some(chip) = shown.chip {
        page.chips.push(Chip {
            said: Said::new(Who::Checked, chip),
            gold: false,
        });
    }
    (page.pictures, page.pictures_short, page.drawn) = (shown.line, shown.short, shown.drawn);
    let points = page.points();
    let reviewed = verdict.is_some();
    let (said, gold) = match (review, points) {
        (_, 1..) => (
            Said::new(Who::Reviewer, look_at(points)),
            // From an earlier review, while another runs, it is still gold.
            true,
        ),
        (None, _) => (Said::new(Who::Author, "Its author only"), false),
        (Some(review), 0) => match &review.step {
            ReviewStep::Running | ReviewStep::Returned => {
                (Said::new(Who::Reviewer, "Being reviewed"), false)
            }
            ReviewStep::Over if reviewed => (Said::new(Who::Reviewer, "Nothing to watch"), false),
            ReviewStep::Over | ReviewStep::Void(_) => {
                (Said::new(Who::Author, "Its author only"), false)
            }
        },
    };
    page.chips.push(Chip { said, gold });

    // Where the review is.
    let minutes = |since: u64| {
        let minutes = facts.now_unix_ms.saturating_sub(since) / 60_000;
        match minutes {
            0 => "less than a minute".to_owned(),
            1 => "a minute".to_owned(),
            _ => format!("{minutes} minutes"),
        }
    };
    let author_only = "What is in italics is the word of its author only.";
    page.state = match review {
        None if facts.review_off => Some(Said::new(
            Who::Reviewer,
            format!("No second agent read it: the review is off in this repository. {author_only}"),
        )),
        None => Some(Said::new(
            Who::Reviewer,
            format!("No second agent read it. {author_only}"),
        )),
        Some(review) => match &review.step {
            ReviewStep::Running if review.verdict.is_none() => Some(Said::new(
                Who::Reviewer,
                format!(
                    "A second agent is reading it, for {}. You are told when it is done. \
                     Merging now stops it, and what it found so far is lost.",
                    minutes(review.since_unix_ms)
                ),
            )),
            ReviewStep::Running => Some(Said::new(
                Who::Reviewer,
                format!(
                    "A second agent reads what changed since its last review, for {}. What it \
                     found then is below. Merging now stops it.",
                    minutes(review.since_unix_ms)
                ),
            )),
            ReviewStep::Returned => Some(Said::new(
                Who::Reviewer,
                "Its points went back to its author, which corrects them or says why not. What \
                 the second agent found is below.",
            )),
            ReviewStep::Void(why) => Some(Said::new(
                Who::Reviewer,
                format!(
                    "The review of the second agent counts for nothing: {}. The rest of this \
                     page is from git and from its author.",
                    why.trim_end_matches('.')
                ),
            )),
            ReviewStep::Over => match review.verdict.as_ref() {
                Some(verdict) if verdict.outcome == Outcome::Unable => Some(Said::new(
                    Who::Reviewer,
                    format!(
                        "The second agent could not review it: {} The rest of this page is from \
                         git and from its author.",
                        end_sentence(verdict.unable.trim())
                    ),
                )),
                None => Some(Said::new(
                    Who::Reviewer,
                    format!("The second agent said nothing. {author_only}"),
                )),
                Some(_) => None,
            },
        },
    };

    // What Gypaete checked besides.
    if let Some(changes) = facts.changes {
        if !changes.touches.is_empty() {
            let mut touches = format!("It touches {}", in_a_list(&changes.touches));
            if !changes.untouched.is_empty() {
                let shown = &changes.untouched[..changes.untouched.len().min(UNTOUCHED)];
                let more = changes.untouched.len() > shown.len();
                touches.push_str(&format!(
                    "; not {}{}",
                    in_a_list(shown),
                    if more { ", or the rest" } else { "" }
                ));
            }
            touches.push('.');
            page.checked.push(touches);
        }
        page.checked.push(if !changes.checked {
            "This repository has no .gypaete/check: nothing is run before main moves.".to_owned()
        } else if readiness.behind > 0 {
            "Main moved on since: the check runs on the two together before main moves.".to_owned()
        } else {
            "Merged with others, the check runs on all of them before main moves.".to_owned()
        });
    }
    if let Some(names) = &readiness.in_the_way_of
        && !names.is_empty()
    {
        page.checked.push(format!(
            "Merged now, it would make {} conflict with main, in a file where {} does not now.",
            in_a_list(names),
            if names.len() == 1 { "it" } else { "each" }
        ));
    }
    if reviewed && since > 0 {
        page.checked.push(format!(
            "{} came after the one the second agent read.",
            upper_first(&commits(since))
        ));
    }

    page
}

/// What is said of the pictures.
struct Shown {
    /// On the page, in one line.
    line: String,
    /// In the question of a merge.
    short: String,
    /// In the row of marks, once they were compared.
    chip: Option<String>,
    drawn: Option<Drawn>,
}

/// What the page says of the pictures the daemon drew, or of why there are
/// none (ADR 0059).
fn pictures(pictures: Option<&Pictures>, documentation: bool, now_unix_ms: u64) -> Shown {
    let none = |line: String, short: &str| Shown {
        line,
        short: short.to_owned(),
        chip: None,
        drawn: None,
    };
    let Some(pictures) = pictures else {
        return if documentation {
            none(
                "No pictures: it changes the documentation only.".to_owned(),
                "nothing to draw: the documentation only",
            )
        } else {
            none(
                "No pictures: this repository does not draw its window for a review.".to_owned(),
                "no pictures",
            )
        };
    };
    match &pictures.step {
        PicturesStep::None(why) if why.is_empty() => none("No pictures.".to_owned(), "no pictures"),
        PicturesStep::None(why) => {
            none(format!("No pictures: {}", end_sentence(why)), "no pictures")
        }
        PicturesStep::Failed(why) => none(
            format!(
                "No pictures: Gypaete could not draw the window. {}",
                upper_first(&end_sentence(why))
            ),
            "no pictures: the window could not be drawn",
        ),
        PicturesStep::SameCode => none(
            "No pictures: it changes nothing the window is drawn from, so it looks as in main."
                .to_owned(),
            "the window looks as in main",
        ),
        PicturesStep::Waiting => none(
            "Gypaete draws the window before and after, once it has drawn what came first."
                .to_owned(),
            "pictures waiting",
        ),
        PicturesStep::Drawing => {
            let minutes = now_unix_ms.saturating_sub(pictures.since_unix_ms) / 60_000;
            let since = match minutes {
                0 => "less than a minute".to_owned(),
                1 => "1 minute".to_owned(),
                minutes => format!("{minutes} minutes"),
            };
            none(
                format!("Gypaete is drawing the window before and after, for {since}."),
                "pictures being drawn",
            )
        }
        PicturesStep::Compared => compared(pictures),
    }
}

/// What two sets of pictures that were compared say.
fn compared(pictures: &Pictures) -> Shown {
    let changed = pictures.changed.len();
    let (added, gone) = (pictures.added.len(), pictures.gone.len());
    let scenes = pictures.scenes as usize;
    if changed + added + gone == 0 {
        return Shown {
            line: format!("The window looks the same in all {scenes} scenes."),
            short: "the window looks the same".to_owned(),
            chip: Some("The window looks the same".to_owned()),
            drawn: None,
        };
    }
    let count = |count: usize, one: &str, more: &str| match count {
        1 => format!("1 {one}"),
        _ => format!("{count} {more}"),
    };
    let mut parts = Vec::new();
    if changed > 0 {
        parts.push(count(changed, "scene changes", "scenes change"));
    }
    if added > 0 {
        parts.push(count(added, "scene is new", "scenes are new"));
    }
    if gone > 0 {
        parts.push(count(gone, "scene is gone", "scenes are gone"));
    }
    let same = scenes.saturating_sub(changed + added + gone);
    parts.push(count(same, "looks the same", "look the same"));
    let short = parts[0].clone();
    Shown {
        chip: Some(upper_first(&short)),
        line: parts.join(" · "),
        short,
        drawn: (changed > 0).then(|| Drawn {
            before: pictures.before.clone(),
            after: pictures.after.clone(),
            changed: pictures.changed.clone(),
        }),
    }
}

/// "1 point to look at".
fn look_at(points: usize) -> String {
    match points {
        1 => "1 point to look at".to_owned(),
        _ => format!("{points} points to look at"),
    }
}

fn commits(count: u64) -> String {
    match count {
        1 => "1 commit".to_owned(),
        _ => format!("{count} commits"),
    }
}

/// Whether the committed files of a change are all documentation.
fn is_documentation(changes: &WorktreeChanges) -> bool {
    let mut committed = changes.files.iter().filter(|file| !file.uncommitted);
    let is_text =
        |path: &str| path.is_empty() || path.ends_with(".md") || path.starts_with("docs/");
    !changes.files.is_empty()
        && changes.left_out == 0
        && committed.all(|file| is_text(&file.path) && is_text(&file.old_path))
}

/// "a, b and c".
fn in_a_list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What is written on several lines, on one, as a paragraph is read.
fn one_paragraph(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    end_sentence(&words.join(" "))
}

/// The first `most` sentences of a text, on one line.
fn sentences(text: &str, most: usize) -> String {
    let text = one_paragraph(text);
    let mut kept = String::new();
    let mut count = 0;
    let mut chars = text.char_indices().peekable();
    let mut start = 0;
    while let Some((at, ch)) = chars.next() {
        let ends = matches!(ch, '.' | '!' | '?')
            && chars.peek().is_none_or(|(_, next)| next.is_whitespace());
        if ends {
            kept.push_str(&text[start..=at]);
            start = at + ch.len_utf8();
            count += 1;
            if count == most {
                return kept.trim().to_owned();
            }
        }
    }
    kept.push_str(&text[start..]);
    kept.trim().to_owned()
}

/// The items of a list in Markdown, or its paragraphs, each on one line.
fn items(text: &str) -> Vec<String> {
    let mut items: Vec<String> = Vec::new();
    let mut current = String::new();
    let flush = |current: &mut String, items: &mut Vec<String>| {
        let item = one_paragraph(current);
        if !item.is_empty() {
            items.push(item);
        }
        current.clear();
    };
    for line in text.lines() {
        let trimmed = line.trim();
        let bullet = ["- ", "* ", "+ "]
            .iter()
            .find_map(|bullet| trimmed.strip_prefix(bullet));
        if let Some(item) = bullet {
            flush(&mut current, &mut items);
            current.push_str(item);
        } else if trimmed.is_empty() {
            flush(&mut current, &mut items);
        } else {
            current.push(' ');
            current.push_str(trimmed);
        }
    }
    flush(&mut current, &mut items);
    items
}

/// A sentence that ends as one.
fn end_sentence(text: &str) -> String {
    let text = text.trim();
    if text.is_empty() || text.ends_with(['.', '!', '?', '…', ':']) {
        text.to_owned()
    } else {
        format!("{text}.")
    }
}

fn upper_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use gypaete_client::{Card, ChangedFile, NamedTest, Point, Review, Verdict};

    use super::*;

    fn ready() -> Readiness {
        Readiness {
            summary: "a project folds to its name".to_owned(),
            ahead: 3,
            card: Card {
                for_you: "Fold a project with its arrow. Ctrl+click folds the others. It stays \
                          folded. The next window too."
                    .to_owned(),
                could_go_wrong: "- Not tried with more than six projects.\n- A long name\n  is \
                                 cut."
                    .to_owned(),
                ..Card::default()
            },
            ..Readiness::default()
        }
    }

    fn changes() -> WorktreeChanges {
        WorktreeChanges {
            files: vec![ChangedFile {
                path: "crates/app/src/list.rs".to_owned(),
                ..ChangedFile::default()
            }],
            touches: vec!["the window".to_owned()],
            untouched: vec!["the daemon".to_owned(), "the icon".to_owned()],
            areas_named: true,
            checked: true,
            ..WorktreeChanges::default()
        }
    }

    fn facts<'a>(
        readiness: &'a Readiness,
        changes: Option<&'a WorktreeChanges>,
        waved: &'a [String],
    ) -> Facts<'a> {
        Facts {
            worktree: "fold-projects",
            head: "c3",
            readiness,
            changes,
            review_off: false,
            now_unix_ms: 10 * 60_000,
            waved,
        }
    }

    fn reviewed(verdict: Verdict) -> Review {
        Review {
            step: ReviewStep::Over,
            head: "c3".to_owned(),
            verdict: Some(verdict),
            ..Review::default()
        }
    }

    #[test]
    fn without_a_reviewer_the_page_has_the_word_of_its_author_and_what_git_says() {
        let readiness = ready();
        let changes = changes();
        let page = page(&facts(&readiness, Some(&changes), &[]));
        assert_eq!(page.title, "A project folds to its name");
        assert_eq!(page.under, "fold-projects · 3 commits · not reviewed");
        let chips: Vec<_> = page.chips.iter().map(|chip| chip.said.clone()).collect();
        assert_eq!(
            chips,
            [
                Said::new(Who::Checked, "Goes with main"),
                Said::new(Who::Checked, "Touches the window only"),
                Said::new(Who::Author, "Its author only"),
            ]
        );
        assert_eq!(
            page.state,
            Some(Said::new(
                Who::Reviewer,
                "No second agent read it. What is in italics is the word of its author only."
            ))
        );
        // Three sentences at most.
        assert_eq!(
            page.for_you,
            [Said::new(
                Who::Author,
                "Fold a project with its arrow. Ctrl+click folds the others. It stays folded."
            )]
        );
        assert_eq!(
            page.good_to_know,
            [
                Said::new(Who::Author, "Not tried with more than six projects."),
                Said::new(Who::Author, "A long name is cut."),
            ]
        );
        assert_eq!(
            page.checked,
            [
                "It touches the window; not the daemon and the icon.",
                "Merged with others, the check runs on all of them before main moves.",
            ]
        );
        assert!(page.to_look_at.is_empty());
    }

    #[test]
    fn what_the_reviewer_found_is_its_own_and_what_to_look_at_is_gold() {
        let readiness = Readiness {
            review: Some(reviewed(Verdict {
                outcome: Outcome::Blocking,
                does: "The arrow beside a project folds it to one line.".to_owned(),
                asked: Asked::Partly,
                missing: "the other computer".to_owned(),
                points: vec![
                    Point {
                        number: 2,
                        blocking: true,
                        what: "A folded project hides that its agent waits".to_owned(),
                        details: "list.rs draws no gold when folded".to_owned(),
                        answer: "It is shown on the count".to_owned(),
                    },
                    Point {
                        number: 3,
                        what: "Folded is kept by each window.".to_owned(),
                        ..Point::default()
                    },
                ],
                tests: gypaete_client::ReviewedTests {
                    removed: 1,
                    named: vec![NamedTest {
                        removed: true,
                        name: "folds_stay".to_owned(),
                        why: String::new(),
                    }],
                    ..Default::default()
                },
                ..Verdict::default()
            })),
            ..ready()
        };
        let changes = changes();
        let waved = vec!["test:folds_stay".to_owned()];
        let page = page(&facts(&readiness, Some(&changes), &waved));
        assert_eq!(
            page.under,
            "fold-projects · 3 commits · reviewed at the commit that is ready"
        );
        assert_eq!(page.state, None);
        assert_eq!(page.for_you[0].who, Who::Reviewer);
        assert_eq!(page.for_you[1].who, Who::Author);
        let looked: Vec<_> = page
            .to_look_at
            .iter()
            .map(|point| (point.key.as_str(), point.what.as_str(), point.waved))
            .collect();
        assert_eq!(
            looked,
            [
                (
                    "asked",
                    "It does only part of what was asked: the other computer.",
                    false
                ),
                (
                    "point:2",
                    "A folded project hides that its agent waits.",
                    false
                ),
                ("test:folds_stay", "The test folds_stay was removed.", true),
            ]
        );
        assert_eq!(
            page.to_look_at[1].answer.as_deref(),
            Some("It is shown on the count.")
        );
        assert_eq!(
            page.to_look_at[1].to_fix,
            "A folded project hides that its agent waits. list.rs draws no gold when folded."
        );
        assert_eq!(page.points(), 2);
        let last = page.chips.last().expect("a chip");
        assert_eq!(
            (last.said.clone(), last.gold),
            (Said::new(Who::Reviewer, "2 points to look at"), true)
        );
        assert_eq!(
            page.good_to_know[0],
            Said::new(Who::Reviewer, "Folded is kept by each window.")
        );
    }

    #[test]
    fn what_is_missing_or_under_way_is_said_in_one_line() {
        let running = Readiness {
            review: Some(Review {
                since_unix_ms: 6 * 60_000,
                ..Review::default()
            }),
            ..ready()
        };
        let page_of = |readiness: &Readiness| page(&facts(readiness, None, &[]));
        let shown = page_of(&running);
        assert_eq!(shown.under, "fold-projects · 3 commits · being reviewed");
        assert_eq!(
            shown.state.map(|state| state.words),
            Some(
                "A second agent is reading it, for 4 minutes. You are told when it is done. \
                 Merging now stops it, and what it found so far is lost."
                    .to_owned()
            )
        );
        assert_eq!(
            shown.pictures,
            "No pictures: this repository does not draw its window for a review."
        );

        let unable = Readiness {
            review: Some(reviewed(Verdict {
                outcome: Outcome::Unable,
                unable: "the tests do not build".to_owned(),
                does: "Hidden.".to_owned(),
                ..Verdict::default()
            })),
            ..ready()
        };
        let shown = page_of(&unable);
        assert_eq!(
            shown.state.map(|state| state.words),
            Some(
                "The second agent could not review it: the tests do not build. The rest of this \
                 page is from git and from its author."
                    .to_owned()
            )
        );
        assert!(shown.for_you.iter().all(|said| said.who == Who::Author));

        let void = Readiness {
            review: Some(Review {
                step: ReviewStep::Void("its reviewer changed a file".to_owned()),
                ..Review::default()
            }),
            ..ready()
        };
        assert_eq!(
            page_of(&void).under,
            "fold-projects · 3 commits · not reviewed"
        );

        let off = ready();
        let shown = page(&Facts {
            review_off: true,
            ..facts(&off, None, &[])
        });
        assert!(
            shown
                .state
                .is_some_and(|state| state.words.contains("the review is off in this repository"))
        );
    }

    #[test]
    fn a_text_is_cut_to_its_first_sentences_and_its_items() {
        assert_eq!(sentences("One. Two? Three! Four.", 3), "One. Two? Three!");
        assert_eq!(sentences("v1.2 is out. Then", 3), "v1.2 is out. Then.");
        assert_eq!(sentences("", 3), "");
        assert_eq!(
            items("A first.\n\nA second\non two lines"),
            ["A first.", "A second on two lines."]
        );
        assert_eq!(
            in_a_list(&["a".to_owned(), "b".to_owned(), "c".to_owned()]),
            "a, b and c"
        );
        let docs = WorktreeChanges {
            files: vec![ChangedFile {
                path: "docs/guide.md".to_owned(),
                ..ChangedFile::default()
            }],
            ..WorktreeChanges::default()
        };
        assert!(is_documentation(&docs));
        assert!(!is_documentation(&changes()));
    }

    #[test]
    fn the_pictures_say_what_changed_or_why_there_are_none() {
        let with = |pictures: Pictures| {
            let readiness = Readiness {
                pictures: Some(pictures),
                ..ready()
            };
            page(&facts(&readiness, None, &[]))
        };
        let scene = |name: &str| ChangedScene {
            name: name.to_owned(),
            width: 4,
            height: 2,
            ..ChangedScene::default()
        };
        let shown = with(Pictures {
            step: PicturesStep::Compared,
            scenes: 249,
            changed: vec![scene("merge"), scene("list")],
            added: vec!["new".to_owned()],
            before: "b".to_owned(),
            after: "a".to_owned(),
            ..Pictures::default()
        });
        assert_eq!(
            shown.pictures,
            "2 scenes change · 1 scene is new · 246 look the same"
        );
        assert_eq!(shown.pictures_short, "2 scenes change");
        let chips: Vec<&str> = shown.chips.iter().map(|chip| &*chip.said.words).collect();
        assert!(chips.contains(&"2 scenes change"), "{chips:?}");
        let drawn = shown.drawn.expect("they are shown");
        assert_eq!((&*drawn.before, &*drawn.after), ("b", "a"));
        assert_eq!(drawn.changed[0].name, "merge");

        let same = with(Pictures {
            step: PicturesStep::Compared,
            scenes: 249,
            ..Pictures::default()
        });
        assert_eq!(
            same.pictures,
            "The window looks the same in all 249 scenes."
        );
        assert_eq!(same.drawn, None);

        let drawing = with(Pictures {
            step: PicturesStep::Drawing,
            since_unix_ms: 7 * 60_000,
            ..Pictures::default()
        });
        assert_eq!(
            drawing.pictures,
            "Gypaete is drawing the window before and after, for 3 minutes."
        );
        assert_eq!(
            with(Pictures {
                step: PicturesStep::SameCode,
                ..Pictures::default()
            })
            .pictures_short,
            "the window looks as in main"
        );
        let failed = with(Pictures {
            step: PicturesStep::Failed(".gypaete/pictures failed: no adapter".to_owned()),
            ..Pictures::default()
        });
        assert_eq!(
            failed.pictures,
            "No pictures: Gypaete could not draw the window. .gypaete/pictures failed: no \
             adapter."
        );
        // Nothing is said in the marks before they are compared.
        assert_eq!(
            failed.chips.len(),
            page(&facts(&ready(), None, &[])).chips.len()
        );
    }
}
