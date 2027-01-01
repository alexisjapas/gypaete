//! The review of the work of a worktree by an agent that did not write it
//! (ADR 0058): what it is started with, what it is told, how its verdict is
//! written and read, and what its author is told of it.
//!
//! The reviewer is Claude Code, whatever the author is.

use std::fmt::Write as _;

use gypaete_proto::{Asked, NamedTest, Outcome, Point, ReviewedTests, Verdict};

use crate::{Combined, shell_word};

/// The model and the effort a review runs with.
pub const MODEL: &str = "opus";
pub const EFFORT: &str = "high";

/// What the tab of a reviewer is called.
pub const TAB_NAME: &str = "Reviewer";

/// A task has three reviews at most: the first, and two after its author
/// changed something.
pub const MOST_ROUNDS: u32 = 3;

/// The longest first request a reviewer is given, in bytes. It is one
/// argument of its command line, and the system takes 128 KiB for one.
const LONGEST_REQUEST: usize = 96 << 10;

/// The longest that one request of the user is given in, in characters:
/// more is cut, with a mark.
const LONGEST_PROMPT: usize = 8000;

/// The tools of Claude Code that write, which a reviewer is refused.
const WRITING_TOOLS: &[&str] = &["Edit", "Write", "NotebookEdit"];

/// What a reviewer runs without being asked: tools that read, git that
/// reads, searches, and the tests of the usual tools, by name. Everything
/// else is refused without a question: nobody is there to answer one.
const READING_TOOLS: &[&str] = &["Read", "Grep", "Glob"];
const READING_COMMANDS: &[&str] = &[
    "git log",
    "git show",
    "git diff",
    "git status",
    "git blame",
    "git grep",
    "git ls-files",
    "git ls-tree",
    "git rev-parse",
    "git rev-list",
    "git merge-base",
    "git cat-file",
    "git range-diff",
    "git branch --show-current",
    "grep",
    "rg",
    "ls",
    "cat",
    "head",
    "tail",
    "wc",
    "cargo test",
    "cargo nextest run",
    "go test",
    "pytest",
    "python -m pytest",
    "npm test",
    "npx vitest run",
];

/// What the user typed in the session of the author, or what a handover
/// carried there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub text: String,
    /// It is the request that the agent of another session passed on.
    pub handover: bool,
}

/// A question the author asked the user with `gypaete ask`, and their
/// answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionAsked {
    /// What was asked, as the user read it.
    pub asked: String,
    /// What they answered; empty when they did not.
    pub answer: String,
}

/// What a reviewer is to know of the change it reviews.
#[derive(Clone, Copy, Debug)]
pub struct ToReview<'a> {
    /// The `gypaete` program, which it ends with.
    pub program: &'a str,
    pub repository: &'a str,
    pub worktree: &'a str,
    pub branch: &'a str,
    /// The branch of the main working tree; empty when it is on none.
    pub base_branch: &'a str,
    /// The commit that is ready.
    pub head: &'a str,
    /// Where its branch left the main working tree.
    pub base: &'a str,
    /// What the main working tree has checked out.
    pub main_head: &'a str,
    /// What the user asked, the oldest first.
    pub said: &'a [Said],
    pub questions: &'a [QuestionAsked],
    /// What the author says it did, with `gypaete ready`.
    pub summary: &'a str,
    /// The messages of its commits, the newest first.
    pub commits: &'a [String],
    /// The rules of the repository for its reviews, `.gypaete/review`.
    pub rules: Option<&'a str>,
    /// Which review of the task this is, from 1.
    pub round: u32,
    /// From the second: the commit that the last review read.
    pub since: &'a str,
    /// From the second: every point raised in the task before, with what
    /// the author answered.
    pub earlier: &'a [Point],
    /// When it is only how conflicts were resolved that is reviewed.
    pub resolution: Option<Resolution<'a>>,
    /// When it is what an agent repaired, in the folder where these branches
    /// were put together, that is reviewed.
    pub repair: Option<&'a [Combined<'a>]>,
    /// The topic of the project it is for, when auto-mode merges it without
    /// its user (ADR 0070).
    pub topic: Option<&'a str>,
}

/// How the conflicts of a change with the main branch were resolved, which
/// is reviewed apart from the change.
#[derive(Clone, Copy, Debug)]
pub struct Resolution<'a> {
    /// The commit that the last review of the change itself read.
    pub reviewed: &'a str,
    /// The merge commits that resolved something by hand.
    pub merges: &'a [String],
    /// The files that are not as git merges them by itself.
    pub files: &'a [String],
    /// Its author corrected it, or answered, after a first review of it.
    pub again: bool,
}

/// The arguments that start Claude Code as the reviewer, on `message`: its
/// tools that write denied, and what it needs to read allowed beforehand,
/// so that it waits for no permission. `program` is how `gypaete` is run,
/// for it to say what it found.
pub fn reviewer_args(program: &str, message: &str) -> Vec<String> {
    let mut args = reading_args(program, "reviewed");
    args.extend(crate::Agent::Claude.first_request(MODEL, EFFORT, message));
    args
}

/// What lets Claude Code read, and give its answer with this command of
/// `gypaete`, and nothing else.
pub(crate) fn reading_args(program: &str, answers: &str) -> Vec<String> {
    let mut args = vec![
        "--permission-mode".to_owned(),
        "dontAsk".to_owned(),
        "--disallowedTools".to_owned(),
    ];
    args.extend(WRITING_TOOLS.iter().map(|tool| (*tool).to_owned()));
    args.push("--allowedTools".to_owned());
    args.extend(READING_TOOLS.iter().map(|tool| (*tool).to_owned()));
    for command in READING_COMMANDS {
        args.push(format!("Bash({command})"));
        args.push(format!("Bash({command} *)"));
    }
    for program in [shell_word(program), "gypaete".to_owned()] {
        args.push(format!("Bash({program} {answers})"));
        args.push(format!("Bash({program} {answers} *)"));
    }
    args
}

/// What `gypaete reviewed --help` prints, and what a reviewer is told of how
/// to write what it found.
pub const VERDICT_HELP: &str = "\
Usage: gypaete reviewed <<'END'
verdict: points block

What the change does, in two or three sentences for someone who does not
read code, in the language the user speaks.

asked: yes

! What would go wrong, and for whom, in one sentence.
For its author, on the lines after it: where, and why.
- A note: what would go wrong, and for whom, in one sentence.
Where, and why.

tests: 2 added, 1 changed, 1 removed, 0 turned off
removed: <the name of the test>, <why>

touches: what the user sees, tests
END

verdict: is one of `nothing blocks`, `points block`, or `could not review,
<why>`, and then nothing more is needed. asked: is `yes`, `partly, <what is
missing>` or `no, <what is missing>`. Each point starts with ! when the user
would refuse the merge for it, with - for a note; a point of an earlier
review keeps its number: `! 2. ...`. tests: counts what the change does to
the tests, and each one removed or turned off has a line of its own,
`removed:` or `turned off:`, even when you find it justified. touches: lists,
of documentation, tests, the inside of the program, what the user sees, the
build, its dependencies, data or files of the user, those the change touches.
";

/// What a reviewer is asked: everything it is to know, in its first
/// request.
pub fn asked_to_review(review: &ToReview<'_>) -> String {
    let reviewed = format!("{} reviewed", shell_word(review.program));
    let base_branch = if review.base_branch.is_empty() {
        "the main working tree".to_owned()
    } else {
        review.base_branch.to_owned()
    };
    let mut text = format!(
        "You review a change before it is merged, for the user of Gypaete, who does not read \
         the code. You did not write it, and you have not seen the conversation of the agent \
         that did: judge the change on what it is, never on what its author says of it. It is \
         {place} of the repository {repository}, where you are.\n",
        place = if review.repair.is_some() {
            "what an agent repaired in a folder apart".to_owned()
        } else {
            format!(
                "the branch {}, in the worktree {},",
                review.branch, review.worktree
            )
        },
        repository = review.repository,
    );

    text.push_str("\n# What was asked\n\n");
    let said = asked_in_full(review.said);
    if let Some(branches) = review.repair {
        let _ = writeln!(
            text,
            "Gypaete put these branches together in this folder, to merge them into {base_branch} \
             at once, and the tests failed. It asked the author to find out why and to repair \
             that, and nothing else. The branches are not what you review: the user agreed to \
             them. They have to keep doing what they are for.\n"
        );
        for branch in branches {
            let _ = writeln!(text, "- {}: {}", branch.branch, branch.summary);
        }
    } else if said.is_empty() && review.questions.is_empty() {
        text.push_str(
            "Gypaete kept nothing of what the user asked in the session of the author: judge \
             what was asked from the commits and from the summary, and say so.\n",
        );
    }
    if !said.is_empty() {
        text.push_str(
            "What the user typed in the session of the author, the oldest first. What another \
             agent passed on from them is marked so.\n\n",
        );
        text.push_str(&said);
    }
    if !review.questions.is_empty() {
        text.push_str("\nWhat the author asked the user, and what they answered:\n\n");
        for question in review.questions {
            let answer = if question.answer.is_empty() {
                "not answered"
            } else {
                question.answer.as_str()
            };
            let _ = writeln!(
                text,
                "<question>\n{}\n</question>\n<answer>\n{answer}\n</answer>\n",
                question.asked.trim()
            );
        }
    }

    text.push_str("\n# What its author claims\n\n");
    if review.summary.is_empty() {
        text.push_str("It said that it is ready without a summary.\n");
    } else {
        let _ = writeln!(text, "It said that it is ready: \"{}\"", review.summary);
    }
    if !review.commits.is_empty() {
        text.push_str("\nThe messages of its commits, the newest first:\n\n");
        for message in review.commits {
            let _ = writeln!(text, "<commit>\n{}\n</commit>", message.trim());
        }
    }

    text.push_str("\n# The change\n\n");
    let _ = writeln!(
        text,
        "The commit that is ready is {head}, which the worktree has checked out. {left} at \
         {base}: `git diff {base} {head}` is the whole change, `git log \
         {base}..{head}` its commits. You can read everything around it.",
        left = if review.repair.is_some() {
            "What was put together, before anything was repaired, is".to_owned()
        } else {
            format!("Its branch left {base_branch}")
        },
        head = review.head,
        base = review.base,
    );
    if let Some(resolution) = &review.resolution {
        text.push_str(&asked_of_a_resolution(review, resolution, &base_branch));
    } else if review.round > 1 {
        let _ = writeln!(
            text,
            "\nThis is review {round} of at most {MOST_ROUNDS}. The last one read {since}. What \
             its author changed since, without what came from {base_branch}: `git log -p \
             --no-merges {head} ^{since} ^{main}`. If it took {base_branch} in since, `git \
             show --remerge-diff <the merge commit>` is what it resolved by hand there, which is \
             part of what changed. Look at your earlier points and at what changed: raise nothing new in what did not change, and never raise a point twice. \
             Keep the number of each earlier point you keep. A point that its author answered \
             and that you keep goes to the user as it is, with its answer.\n\nThe earlier \
             points, and what the author answered to those it did not correct:\n",
            round = review.round,
            since = review.since,
            head = review.head,
            main = review.main_head,
        );
        text.push_str(&points_and_answers(review.earlier));
    }

    text.push_str(
        "\n# What to verify, in this order, which is that of what the user would refuse\n\n\
         1. That the change does what was asked, all of it, and nothing that was not asked.\n\
         2. The tests: a test removed, a test that ran before and is now ignored or skipped, an \
         assertion made weaker, a test that would pass whatever the code does, a new behavior \
         without a test. Name every test removed or turned off, even when you find it \
         justified. A new test that the repository runs apart by its own convention is not a \
         warning.\n\
         3. The rules of the repository, as its AGENTS.md or CLAUDE.md says them.\n\
         4. Mistakes you can see: a bug, data that can be lost, a command that destroys, a \
         secret, something made worse for security.\n\
         5. What the documentation states, when the change says that something exists or was \
         measured.\n\n\
         Style, names and taste are not your business: a point blocks only if the user would \
         refuse the merge for it. Say each point for them first, in one sentence on what would \
         go wrong and for whom, then for the author, where and why.\n",
    );
    if let Some(topic) = review.topic {
        let _ = write!(
            text,
            "\nThis work is for the topic in .gypaete/topics/{topic}.md, and it is merged without \
             its user once you find nothing that blocks. So check this too, and make a point that \
             blocks of each that fails: every step that is ticked is really done, and every step \
             that is done is ticked; the stage of the topic is the one the work has reached; the \
             roadmap, the guide and what else the repository says of its features follow what \
             changed.\n"
        );
    }
    if let Some(rules) = review.rules.filter(|rules| !rules.trim().is_empty()) {
        let _ = writeln!(
            text,
            "\nThe repository says this of its reviews, in .gypaete/review:\n\n<rules>\n{}\n</rules>",
            rules.trim()
        );
    }

    let _ = write!(
        text,
        "\n# What you can do\n\n\
         Read, search, and run commands that read: git, and the tests that the change touches, \
         by their names. Never the whole check of the repository: it runs on the result before \
         it is merged. Write nothing and correct nothing: your tools that write are refused, and \
         so is any command that was not allowed beforehand, without a question, since nobody is \
         there to answer one. When you end, the worktree must be at the same commit with \
         nothing changed, or your review counts for nothing: no commit, no checkout, no stash, \
         no file written or removed.\n\n\
         # How you end\n\n\
         End with `{reviewed}`, what you found on its standard input, then end your turn: \
         nobody reads what you say after it. It refuses what is not written as below, and says \
         why: write it again then.\n\n{VERDICT_HELP}",
    );
    text
}

/// What a reviewer is told when only the resolution of conflicts is to be
/// read: the change itself was reviewed before.
fn asked_of_a_resolution(
    review: &ToReview<'_>,
    resolution: &Resolution<'_>,
    base_branch: &str,
) -> String {
    let mut text = format!(
        "\nThe change was reviewed already, at {since}. Since then its author took {base_branch} \
         in, and resolved by hand what conflicted. Review that resolution alone, not the change \
         again: whether it keeps what each side meant, the change and what came from \
         {base_branch}, and does nothing else. What was resolved, beyond what git merges by \
         itself:\n\n",
        since = resolution.reviewed,
    );
    for merge in resolution.merges {
        let _ = writeln!(text, "- `git show --remerge-diff {merge}`");
    }
    let _ = writeln!(text, "\nThe files: {}.", resolution.files.join(", "));
    text.push_str(
        "\nIn your verdict, `asked:` says whether both sides are kept, and `tests:` counts only \
         what the resolution did to the tests: one that either side had and that is gone is \
         removed.\n",
    );
    if resolution.again {
        let _ = writeln!(
            text,
            "\nThis is the second and last review of this resolution. The first one read {since}: \
             `git diff {since} {head}` is what changed since. Look at your earlier points and at \
             what changed: raise nothing new in what did not change. A point that its author \
             answered and that you keep goes to the user as it is, with its answer.",
            since = review.since,
            head = review.head,
        );
    }
    if !review.earlier.is_empty() {
        text.push_str(
            "\nThe points raised so far. Do not raise again those about the change itself: they \
             are with the user. Keep the number of a point about the resolution that you \
             keep.\n\n",
        );
        text.push_str(&points_and_answers(review.earlier));
    }
    text
}

/// Points raised before, as a reviewer reads them, with what the author
/// answered.
fn points_and_answers(points: &[Point]) -> String {
    let mut text = String::new();
    for point in points {
        let kind = if point.blocking { "blocking" } else { "a note" };
        let _ = writeln!(text, "{}. ({kind}) {}", point.number, point.what);
        if !point.details.is_empty() {
            let _ = writeln!(text, "   {}", point.details.replace('\n', "\n   "));
        }
        if !point.answer.is_empty() {
            let _ = writeln!(text, "   Its author answered: \"{}\"", point.answer);
        }
    }
    text
}

/// What the user typed, laid out for the reviewer, as much of it as fits:
/// what was asked last is kept first.
fn asked_in_full(said: &[Said]) -> String {
    let mut kept: Vec<String> = Vec::new();
    let mut length = 0;
    for one in said.iter().rev() {
        let text = cut(one.text.trim(), LONGEST_PROMPT);
        let block = if one.handover {
            format!("<request passed on by another agent>\n{text}\n</request>\n\n")
        } else {
            format!("<request>\n{text}\n</request>\n\n")
        };
        if length + block.len() > LONGEST_REQUEST / 2 {
            kept.push("(What was asked before this is left out: it is too long.)\n\n".to_owned());
            break;
        }
        length += block.len();
        kept.push(block);
    }
    kept.reverse();
    kept.concat()
}

/// At most `length` characters of `text`, with a mark when it was cut.
fn cut(text: &str, length: usize) -> String {
    if text.chars().count() <= length {
        return text.to_owned();
    }
    let kept: String = text.chars().take(length).collect();
    format!("{kept}\n(…the rest is left out)")
}

/// What the author is told of the blocking points of a review: the line
/// that asks, and the points. `program` is how `gypaete` is run.
pub fn told_of_points(points: &[&Point], round: u32, program: &str) -> (String, String) {
    let ready = format!("{} ready", shell_word(program));
    let words = format!(
        "Review {round} of at most {MOST_ROUNDS}: an agent that has not seen this conversation \
         read your change and found what would keep the user from merging it. For each point: \
         correct it, or say in one sentence why not. Then commit, run the tests, and say that it \
         is ready again, with an answer for each point you do not correct: {ready} \"<what was \
         done>\" --answer <number> \"<why not>\". Tell the user nothing of it unless you need \
         them: they hear of it once the review is over."
    );
    (words, listed(points))
}

/// The same for how it resolved the conflicts with `base_branch`. Its
/// correction goes in the merge commit itself: a set that goes by itself
/// takes nothing but a merge (ADR 0056).
pub fn told_of_resolution(points: &[&Point], base_branch: &str, program: &str) -> (String, String) {
    let ready = format!("{} ready", shell_word(program));
    let words = format!(
        "An agent that has not seen this conversation read how you resolved the conflicts with \
         {base_branch}, and found what would keep the user from merging it. For each point: \
         correct it, or say in one sentence why not. Put what you correct in the merge commit \
         itself, with git commit --amend --no-edit, and touch only the files that conflicted. \
         Then run the tests, and say that it is ready again, with an answer for each point you \
         do not correct: {ready} \"<what was done>\" --answer <number> \"<why not>\". It is read \
         once more, then goes to the user. Tell them nothing of it unless you need them."
    );
    (words, listed(points))
}

/// Points as their author reads them.
fn listed(points: &[&Point]) -> String {
    let mut besides = String::new();
    for point in points {
        let _ = writeln!(besides, "{}. {}", point.number, point.what);
        if !point.details.is_empty() {
            let _ = writeln!(besides, "   {}", point.details.replace('\n', "\n   "));
        }
    }
    besides.trim_end().to_owned()
}

/// Reads what a reviewer found, as [`VERDICT_HELP`] says it is written. The
/// points are numbered as the reviewer wrote them, 0 for a new one. The
/// error says what is wrong with it.
pub fn parse_verdict(text: &str) -> Result<Verdict, String> {
    let mut verdict = Verdict::default();
    let mut said_verdict = false;
    let mut said_asked = false;
    let mut said_tests = false;
    let mut said_touches = false;
    let mut does: Vec<&str> = Vec::new();
    // The point whose lines are being read.
    let mut point: Option<Point> = None;
    for (line, number) in text.lines().zip(1..) {
        let at = |why: String| format!("line {number}: {why}");
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if let Some(done) = point.take() {
                verdict.points.push(done);
            }
            continue;
        }
        if let Some(rest) = key(trimmed, "verdict") {
            said_verdict = true;
            (verdict.outcome, verdict.unable) = outcome(rest).map_err(at)?;
            continue;
        }
        if let Some(rest) = key(trimmed, "asked") {
            said_asked = true;
            (verdict.asked, verdict.missing) = asked(rest).map_err(at)?;
            continue;
        }
        if let Some(rest) = key(trimmed, "tests") {
            said_tests = true;
            let named = std::mem::take(&mut verdict.tests.named);
            verdict.tests = ReviewedTests {
                named,
                ..counts(rest).map_err(at)?
            };
            continue;
        }
        if let Some(rest) = key(trimmed, "removed") {
            verdict.tests.named.push(named_test(true, rest));
            continue;
        }
        if let Some(rest) = key(trimmed, "turned off") {
            verdict.tests.named.push(named_test(false, rest));
            continue;
        }
        if let Some(rest) = key(trimmed, "touches") {
            said_touches = true;
            verdict.touches = rest
                .split(',')
                .map(str::trim)
                .filter(|what| !what.is_empty())
                .map(str::to_owned)
                .collect();
            continue;
        }
        let mark = [('!', true), ('-', false)]
            .into_iter()
            .find_map(|(mark, blocking)| Some((marked(trimmed, mark)?, blocking)));
        if let Some((rest, blocking)) = mark {
            if let Some(done) = point.take() {
                verdict.points.push(done);
            }
            let (number, what) = numbered(rest);
            if what.is_empty() {
                return Err(at(
                    "a point says what would go wrong after its mark".to_owned()
                ));
            }
            point = Some(Point {
                number,
                blocking,
                what: what.to_owned(),
                ..Point::default()
            });
            continue;
        }
        match &mut point {
            Some(point) if point.details.is_empty() => trimmed.clone_into(&mut point.details),
            Some(point) => {
                point.details.push('\n');
                point.details.push_str(trimmed);
            }
            None => does.push(trimmed),
        }
    }
    if let Some(done) = point.take() {
        verdict.points.push(done);
    }
    verdict.does = does.join(" ");
    if !said_verdict {
        return Err(
            "it does not say what blocks: write `verdict: nothing blocks`, `verdict: points \
             block`, or `verdict: could not review, <why>`"
                .to_owned(),
        );
    }
    if verdict.outcome == Outcome::Unable {
        return Ok(verdict);
    }
    let missing: Vec<&str> = [
        (verdict.does.is_empty(), "what the change does"),
        (!said_asked, "asked:"),
        (!said_tests, "tests:"),
        (!said_touches, "touches:"),
    ]
    .into_iter()
    .filter_map(|(is_missing, what)| is_missing.then_some(what))
    .collect();
    if !missing.is_empty() {
        return Err(format!("it lacks {}", missing.join(", ")));
    }
    let blocks = verdict.blocking().count() > 0;
    match verdict.outcome {
        Outcome::Clear if blocks => {
            return Err(
                "it says that nothing blocks, and has points that block, with !: write \
                 `verdict: points block`, or make them notes, with -"
                    .to_owned(),
            );
        }
        Outcome::Blocking if !blocks => {
            return Err(
                "it says that points block, and none starts with !: mark those the user would \
                 refuse the merge for"
                    .to_owned(),
            );
        }
        _ => {}
    }
    let tests = &verdict.tests;
    let named = |removed: bool| {
        let count = tests.named.iter().filter(|test| test.removed == removed);
        u32::try_from(count.count()).unwrap_or(u32::MAX)
    };
    if named(true) < tests.removed || named(false) < tests.turned_off {
        return Err(
            "name each test that is removed or turned off, on a line of its own: `removed: \
             <name>, <why>` or `turned off: <name>, <why>`"
                .to_owned(),
        );
    }
    Ok(verdict)
}

/// What a line says after `name:`, or nothing when it is not that.
fn key<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let rest = line.get(..name.len())?;
    if !rest.eq_ignore_ascii_case(name) {
        return None;
    }
    line[name.len()..]
        .trim_start()
        .strip_prefix(':')
        .map(str::trim)
}

/// What a line says after its mark, or nothing when it has another.
fn marked(line: &str, mark: char) -> Option<&str> {
    let rest = line.strip_prefix(mark)?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

/// The number a point starts with, `2.`, and the rest. 0 without one.
fn numbered(text: &str) -> (u32, &str) {
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    match text[digits..].strip_prefix('.') {
        Some(rest) if digits > 0 => (text[..digits].parse().unwrap_or(0), rest.trim()),
        _ => (0, text),
    }
}

fn outcome(text: &str) -> Result<(Outcome, String), String> {
    let lower = text.to_lowercase();
    if lower.starts_with("nothing blocks") {
        return Ok((Outcome::Clear, String::new()));
    }
    if lower.starts_with("points block") || lower.starts_with("a point blocks") {
        return Ok((Outcome::Blocking, String::new()));
    }
    if lower.starts_with("could not review") {
        let why = text["could not review".len()..]
            .trim_start_matches([',', ':', ' '])
            .trim();
        if why.is_empty() {
            return Err(
                "say why it could not review: `verdict: could not review, <why>`".to_owned(),
            );
        }
        return Ok((Outcome::Unable, why.to_owned()));
    }
    Err(format!(
        "{text:?} is not a verdict: `nothing blocks`, `points block`, or `could not review, \
         <why>`"
    ))
}

fn asked(text: &str) -> Result<(Asked, String), String> {
    let word = text
        .split(|character: char| !character.is_alphabetic())
        .next()
        .unwrap_or("");
    let missing = text[word.len()..]
        .trim_start_matches([',', ':', ' '])
        .trim()
        .to_owned();
    let asked = match word.to_lowercase().as_str() {
        "yes" => Asked::Yes,
        "partly" => Asked::Partly,
        "no" => Asked::No,
        _ => {
            return Err(format!(
                "{text:?} does not say whether it does what was asked: `yes`, `partly, <what is \
                 missing>` or `no, <what is missing>`"
            ));
        }
    };
    if asked != Asked::Yes && missing.is_empty() {
        return Err("say what is missing: `asked: partly, <what is missing>`".to_owned());
    }
    Ok((asked, missing))
}

fn counts(text: &str) -> Result<ReviewedTests, String> {
    let mut tests = ReviewedTests::default();
    for part in text
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        let digits = part.chars().take_while(char::is_ascii_digit).count();
        let count: u32 = part[..digits]
            .parse()
            .map_err(|_| format!("{part:?} is not a number of tests and what was done to them"))?;
        let what = part[digits..].trim().to_lowercase();
        let field = match what.as_str() {
            "added" => &mut tests.added,
            "changed" => &mut tests.changed,
            "removed" => &mut tests.removed,
            "turned off" => &mut tests.turned_off,
            _ => {
                return Err(format!(
                    "{part:?}: tests are added, changed, removed or turned off"
                ));
            }
        };
        *field = count;
    }
    Ok(tests)
}

fn named_test(removed: bool, text: &str) -> NamedTest {
    let (name, why) = text.split_once(',').unwrap_or((text, ""));
    NamedTest {
        removed,
        name: name.trim().trim_matches('`').to_owned(),
        why: why.trim().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_verdict_is_read_as_the_help_writes_it() {
        let text = "\
verdict: points block

The wheel now scrolls the history
three lines at a time.

asked: partly, the touchpad still scrolls one line

! A user who scrolls fast loses their place.
view.rs:40: the lines are counted twice.
Both branches add them.
- 3. Nobody: a comment is out of date.

tests: 2 added, 1 changed, 1 removed, 0 turned off
removed: `scrolls_by_one`, it tested what was replaced

touches: what the user sees, tests
";
        let verdict = parse_verdict(text).expect("a verdict");
        assert_eq!(
            verdict,
            Verdict {
                outcome: Outcome::Blocking,
                unable: String::new(),
                does: "The wheel now scrolls the history three lines at a time.".to_owned(),
                asked: Asked::Partly,
                missing: "the touchpad still scrolls one line".to_owned(),
                points: vec![
                    Point {
                        number: 0,
                        blocking: true,
                        what: "A user who scrolls fast loses their place.".to_owned(),
                        details: "view.rs:40: the lines are counted twice.\nBoth branches add \
                                  them."
                            .to_owned(),
                        answer: String::new(),
                    },
                    Point {
                        number: 3,
                        blocking: false,
                        what: "Nobody: a comment is out of date.".to_owned(),
                        ..Point::default()
                    },
                ],
                tests: ReviewedTests {
                    added: 2,
                    changed: 1,
                    removed: 1,
                    turned_off: 0,
                    named: vec![NamedTest {
                        removed: true,
                        name: "scrolls_by_one".to_owned(),
                        why: "it tested what was replaced".to_owned(),
                    }],
                },
                touches: vec!["what the user sees".to_owned(), "tests".to_owned()],
            }
        );
        // The example of the help is one.
        let example = VERDICT_HELP
            .split_once("<<'END'\n")
            .and_then(|(_, rest)| rest.split_once("END\n"))
            .map(|(example, _)| example)
            .expect("an example");
        let example = parse_verdict(example).expect("a verdict");
        assert_eq!(example.outcome, Outcome::Blocking);
        assert_eq!(example.points.len(), 2);
    }

    #[test]
    fn a_reviewer_that_could_not_review_says_why_and_no_more() {
        assert_eq!(
            parse_verdict("verdict: could not review, the commit is not there\n"),
            Ok(Verdict {
                outcome: Outcome::Unable,
                unable: "the commit is not there".to_owned(),
                ..Verdict::default()
            })
        );
    }

    #[test]
    fn what_is_wrong_with_a_verdict_is_said() {
        let full = |verdict: &str, points: &str, tests: &str| {
            format!(
                "verdict: {verdict}\nIt does this.\nasked: yes\n{points}\ntests: {tests}\n\
                 touches: tests\n"
            )
        };
        for (text, why) in [
            ("It does this.\n".to_owned(), "it does not say what blocks"),
            (
                "verdict: maybe\n".to_owned(),
                "line 1: \"maybe\" is not a verdict",
            ),
            (
                "verdict: could not review\n".to_owned(),
                "line 1: say why it could not review",
            ),
            (
                "verdict: nothing blocks\nasked: yes\n".to_owned(),
                "it lacks what the change does, tests:, touches:",
            ),
            (
                full("nothing blocks", "! It breaks.", "1 added"),
                "it says that nothing blocks, and has points that block",
            ),
            (
                full("points block", "- A note.", "1 added"),
                "it says that points block, and none starts with !",
            ),
            (
                full("nothing blocks", "", "1 removed"),
                "name each test that is removed or turned off",
            ),
            (
                full("nothing blocks", "", "two added"),
                "line 5: \"two added\" is not a number",
            ),
            (
                full("nothing blocks", "!", "1 added"),
                "line 4: a point says what would go wrong",
            ),
            (
                "verdict: nothing blocks\nIt does.\nasked: partly\n".to_owned(),
                "line 3: say what is missing",
            ),
        ] {
            let error = parse_verdict(&text).expect_err("refused");
            assert!(error.starts_with(why), "{text:?}: {error}");
        }
    }

    #[test]
    fn the_reviewer_is_started_on_opus_with_what_writes_refused() {
        let args = reviewer_args("/bin/gypaete", "Review it.");
        let after = |option: &str| {
            let at = args.iter().position(|arg| arg == option).expect("given");
            args[at + 1].clone()
        };
        assert_eq!(after("--permission-mode"), "dontAsk");
        assert_eq!(after("--disallowedTools"), "Edit");
        assert_eq!(after("--model"), MODEL);
        assert_eq!(after("--effort"), EFFORT);
        assert!(args.contains(&"Bash(git diff *)".to_owned()));
        assert!(args.contains(&"Bash(/bin/gypaete reviewed *)".to_owned()));
        assert!(!args.iter().any(|arg| arg.starts_with("Bash(git commit")));
        assert_eq!(args[args.len() - 2..], ["--", "Review it."]);
    }

    fn to_review<'a>(said: &'a [Said], earlier: &'a [Point]) -> ToReview<'a> {
        ToReview {
            program: "/bin/gypaete",
            repository: "tideline",
            worktree: "wheel",
            branch: "wheel",
            base_branch: "main",
            head: "16e6af1",
            base: "1090fda",
            main_head: "2222222",
            said,
            questions: &[],
            summary: "the wheel scrolls",
            commits: &[],
            rules: Some("Name the tests by their module."),
            round: 1,
            since: "",
            earlier,
            resolution: None,
            repair: None,
            topic: None,
        }
    }

    #[test]
    fn a_resolution_is_reviewed_apart_from_the_change() {
        let earlier = [Point {
            number: 1,
            blocking: true,
            what: "A user loses their place.".to_owned(),
            ..Point::default()
        }];
        let merges = ["3333333".to_owned()];
        let files = ["view.rs".to_owned(), "wheel.rs".to_owned()];
        let mut resolution = Resolution {
            reviewed: "0aaaaaa",
            merges: &merges,
            files: &files,
            again: false,
        };
        let told = |resolution| {
            asked_to_review(&ToReview {
                round: 2,
                since: "0bbbbbb",
                resolution: Some(resolution),
                ..to_review(&[], &earlier)
            })
        };
        let text = told(resolution);
        assert!(text.contains("reviewed already, at 0aaaaaa"), "{text}");
        assert!(text.contains("`git show --remerge-diff 3333333`"), "{text}");
        assert!(text.contains("The files: view.rs, wheel.rs."), "{text}");
        assert!(text.contains("1. (blocking) A user loses their place."));
        assert!(!text.contains("This is review"));
        assert!(!text.contains("second and last review"));
        resolution.again = true;
        let text = told(resolution);
        assert!(text.contains("second and last review"));
        assert!(text.contains("`git diff 0bbbbbb 16e6af1`"));

        let (words, besides) = told_of_resolution(&[&earlier[0]], "main", "/bin/gypaete");
        assert!(words.contains("resolved the conflicts with main"));
        assert!(words.contains("git commit --amend"));
        assert!(words.contains("/bin/gypaete ready"));
        assert_eq!(besides, "1. A user loses their place.");
    }

    #[test]
    fn the_reviewer_is_told_what_was_asked_and_what_is_claimed() {
        let said = [
            Said {
                text: "Make the wheel scroll.".to_owned(),
                handover: false,
            },
            Said {
                text: "And the touchpad.".to_owned(),
                handover: true,
            },
        ];
        let text = asked_to_review(&to_review(&said, &[]));
        assert!(text.contains("<request>\nMake the wheel scroll.\n</request>"));
        assert!(text.contains("<request passed on by another agent>\nAnd the touchpad."));
        assert!(text.contains("It said that it is ready: \"the wheel scrolls\""));
        assert!(text.contains("`git diff 1090fda 16e6af1`"));
        assert!(text.contains("<rules>\nName the tests by their module.\n</rules>"));
        assert!(text.contains("End with `/bin/gypaete reviewed`"));
        assert!(!text.contains("This is review"));
        assert!(text.len() < LONGEST_REQUEST);
    }

    #[test]
    fn the_reviewer_of_a_repair_is_told_what_was_put_together() {
        let branches = [Combined {
            branch: "tarn",
            summary: "the menu says Hide",
        }];
        let text = asked_to_review(&ToReview {
            repair: Some(&branches),
            ..to_review(&[], &[])
        });
        assert!(text.contains("what an agent repaired in a folder apart"));
        assert!(text.contains("\n- tarn: the menu says Hide\n"), "{text}");
        assert!(text.contains("before anything was repaired, is at 1090fda"));
        assert!(!text.contains("Gypaete kept nothing"));
        assert!(!text.contains("Its branch left"));
    }

    #[test]
    fn a_later_review_is_told_its_earlier_points_and_the_answers() {
        let earlier = [Point {
            number: 1,
            blocking: true,
            what: "A user loses their place.".to_owned(),
            details: "view.rs:40".to_owned(),
            answer: "It is what terminals do.".to_owned(),
        }];
        let review = ToReview {
            round: 2,
            since: "0aaaaaa",
            ..to_review(&[], &earlier)
        };
        let text = asked_to_review(&review);
        assert!(text.contains("This is review 2 of at most 3"));
        assert!(text.contains("`git log -p --no-merges 16e6af1 ^0aaaaaa ^2222222`"));
        assert!(text.contains("1. (blocking) A user loses their place.\n   view.rs:40\n"));
        assert!(text.contains("Its author answered: \"It is what terminals do.\""));
        assert!(text.contains("Gypaete kept nothing of what the user asked"));
    }

    #[test]
    fn what_was_asked_long_ago_gives_way_to_what_was_asked_last() {
        let said: Vec<Said> = (0..40)
            .map(|index| Said {
                text: format!("{index} {}", "word ".repeat(1000)),
                handover: false,
            })
            .collect();
        let text = asked_to_review(&to_review(&said, &[]));
        assert!(text.len() < LONGEST_REQUEST);
        assert!(text.contains("<request>\n39 word"));
        assert!(!text.contains("<request>\n0 word"));
        assert!(text.contains("is left out: it is too long"));
        let one = asked_in_full(&[Said {
            text: "é".repeat(LONGEST_PROMPT + 1),
            handover: false,
        }]);
        assert!(one.contains("(…the rest is left out)"));
    }

    #[test]
    fn its_author_is_told_each_point_and_how_to_answer() {
        let point = Point {
            number: 2,
            blocking: true,
            what: "A user loses their place.".to_owned(),
            details: "view.rs:40\nboth add them".to_owned(),
            answer: String::new(),
        };
        let (words, besides) = told_of_points(&[&point], 1, "/bin/gypaete");
        assert!(words.starts_with("Review 1 of at most 3"));
        assert!(words.contains("/bin/gypaete ready \"<what was done>\" --answer <number>"));
        assert_eq!(
            besides,
            "2. A user loses their place.\n   view.rs:40\n   both add them"
        );
    }
}
