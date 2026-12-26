//! [`Forge`] by running the `gh` program: GitHub, as whoever the user signed
//! in with it. Gypaete handles no token.
//!
//! What was read here is what `gh` 2.108.0 answers.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::Value;

use crate::cli::{REPOSITORY_VARIABLES, said};
use crate::forge::{
    Audience, Check, CheckOutcome, Discussion, Forge, ForgeError, ForgeRepository, NewPullRequest,
    PullRequest, PullRequestReview, PullRequestState, Words,
};
use crate::run::{NotRun, Ran, within};

/// Variables that would have `gh` look at another repository than the one it
/// is run in, or write for a terminal.
const MISLEADING_VARIABLES: [&str; 3] = ["GH_REPO", "GH_FORCE_TTY", "CLICOLOR_FORCE"];

/// How long GitHub is given to answer. A log is the longest to come.
const ANSWER: Duration = Duration::from_secs(60);

/// The most that is read of an answer, and of a log, whose end is kept.
const MOST_ANSWER: usize = 16 << 20;
const MOST_LOG: usize = 1 << 20;

/// How many pull requests of one branch are looked at: a name can have been
/// used before, here or in a fork.
const MOST_OF_A_BRANCH: &str = "10";

const PULL_REQUEST_FIELDS: &str = "number,url,title,state,isDraft,headRefOid,baseRefName,\
     isCrossRepository,reviewDecision,mergeable,mergeStateStatus,statusCheckRollup";

/// `gh` signals that somebody has to sign in.
const NEEDS_TO_SIGN_IN: i32 = 4;

/// What is said of a pull request. `gh pr view` does not tell which
/// discussions are settled.
const DISCUSSIONS: &str = "query($owner:String!,$name:String!,$number:Int!){\
    repository(owner:$owner,name:$name){pullRequest(number:$number){\
    reviews(last:50){nodes{id url body createdAt authorAssociation author{login}}}\
    comments(last:50){nodes{id url body createdAt authorAssociation author{login}}}\
    reviewThreads(last:50){nodes{id isResolved path line \
    comments(first:20){nodes{url body authorAssociation author{login}}}}}\
    }}}";

/// The user's `gh` program.
#[derive(Debug)]
pub struct GhCli {
    program: PathBuf,
    env: Vec<(OsString, OsString)>,
}

impl Default for GhCli {
    fn default() -> Self {
        Self::new("gh")
    }
}

impl GhCli {
    /// `program` is looked for on the `PATH` unless it is a path.
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            env: Vec::new(),
        }
    }

    /// Sets a variable for every `gh` this runs.
    #[must_use]
    pub fn env(mut self, name: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((name.into(), value.into()));
        self
    }

    /// Runs `gh` in `directory`, and answers with what it printed.
    fn gh(
        &self,
        directory: &Path,
        args: &[&str],
        input: &[u8],
        most: usize,
    ) -> Result<Vec<u8>, ForgeError> {
        // A directory that is gone would read as a program that is.
        if !directory.is_dir() {
            return Err(ForgeError::Refused(format!(
                "{} is no longer there",
                directory.display()
            )));
        }
        let mut command = Command::new(&self.program);
        for variable in REPOSITORY_VARIABLES.iter().chain(&MISLEADING_VARIABLES) {
            command.env_remove(variable);
        }
        command
            .args(args)
            .current_dir(directory)
            // Nobody is there to answer a question, and the git it runs is
            // not to ask one either.
            .env("GH_PROMPT_DISABLED", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("NO_COLOR", "1")
            .envs(self.env.iter().map(|(name, value)| (name, value)));
        let ran = within(ANSWER, command, input, most).map_err(|error| match error {
            NotRun::Missing => ForgeError::Missing,
            NotRun::Io(error) => ForgeError::Run(error),
            NotRun::NoAnswer { after } => ForgeError::NoAnswer { after },
        })?;
        if ran.status.success() {
            Ok(ran.out)
        } else {
            Err(refusal(directory, &ran))
        }
    }

    /// The same, for what it answers in JSON.
    fn json(&self, directory: &Path, args: &[&str]) -> Result<Value, ForgeError> {
        let answer = self.gh(directory, args, b"", MOST_ANSWER)?;
        serde_json::from_slice(&answer).map_err(|_| unexpected(args, &answer))
    }
}

/// Why `gh` did not do what it was asked.
fn refusal(directory: &Path, ran: &Ran) -> ForgeError {
    let words = String::from_utf8_lossy(&ran.words);
    // What it says is not translated.
    let has = |what: &str| words.contains(what);
    if ran.status.code() == Some(NEEDS_TO_SIGN_IN) || has("HTTP 401") {
        ForgeError::NotSignedIn
    } else if has("no git remotes found") || has("none of the git remotes configured") {
        ForgeError::NotOnForge {
            directory: directory.to_owned(),
        }
    } else {
        ForgeError::Refused(said(&ran.words))
    }
}

fn unexpected(args: &[&str], answer: &[u8]) -> ForgeError {
    ForgeError::Unexpected {
        command: args[..args.len().min(2)].join(" "),
        answer: said(answer),
    }
}

impl Forge for GhCli {
    fn repository(&self, directory: &Path) -> Result<ForgeRepository, ForgeError> {
        let args = [
            "repo",
            "view",
            "--json",
            "nameWithOwner,visibility,mergeCommitAllowed",
        ];
        let answer = self.json(directory, &args)?;
        Ok(ForgeRepository {
            name: text(&answer, "nameWithOwner"),
            audience: match answer["visibility"].as_str() {
                Some("PUBLIC") => Audience::Everyone,
                Some("INTERNAL") => Audience::Company,
                Some("PRIVATE") => Audience::Members,
                _ => Audience::Unknown,
            },
            merge_commits: answer["mergeCommitAllowed"].as_bool() == Some(true),
        })
    }

    fn pull_requests(
        &self,
        directory: &Path,
        branch: &str,
    ) -> Result<Vec<PullRequest>, ForgeError> {
        let head = format!("--head={branch}");
        let args = [
            "pr",
            "list",
            &head,
            "--state=all",
            "--limit",
            MOST_OF_A_BRANCH,
            "--json",
            PULL_REQUEST_FIELDS,
        ];
        let answer = self.json(directory, &args)?;
        list(&answer)
            .map(pull_request)
            .collect::<Option<_>>()
            .ok_or_else(|| unexpected(&args, answer.to_string().as_bytes()))
    }

    fn checks(&self, directory: &Path, number: u64) -> Result<Vec<Check>, ForgeError> {
        let number = number.to_string();
        let args = [
            "pr",
            "checks",
            &number,
            "--json",
            "name,workflow,bucket,link",
        ];
        let answer = self.json(directory, &args)?;
        Ok(list(&answer).map(check).collect())
    }

    fn open(&self, directory: &Path, new: NewPullRequest<'_>) -> Result<u64, ForgeError> {
        let base = format!("--base={}", new.base);
        let title = format!("--title={}", new.title);
        // Named, so that it neither looks for it nor asks where to push it: a
        // branch can follow another one than its own.
        let head = format!("--head={}", new.head);
        let mut args = vec!["pr", "create", &base, &head, &title, "--body-file=-"];
        if new.draft {
            args.push("--draft");
        }
        // An empty input is none at all, which would read as no text either.
        let text = format!("{}\n", new.text);
        let answer = self.gh(directory, &args, text.as_bytes(), MOST_ANSWER)?;
        // It prints the address of what it made.
        String::from_utf8_lossy(&answer)
            .lines()
            .rev()
            .find_map(|line| line.trim().rsplit_once("/pull/")?.1.parse().ok())
            .ok_or_else(|| unexpected(&args, &answer))
    }

    fn merge(&self, directory: &Path, number: u64, head: &str) -> Result<(), ForgeError> {
        let number = number.to_string();
        let head = format!("--match-head-commit={head}");
        // Never past what the repository asks for: neither `--admin` nor
        // `--auto`.
        let args = ["pr", "merge", &number, "--merge", &head];
        self.gh(directory, &args, b"", MOST_ANSWER).map(drop)
    }

    fn failed_log(&self, directory: &Path, job: &str) -> Result<String, ForgeError> {
        let job = format!("--job={job}");
        let log = self.gh(
            directory,
            &["run", "view", &job, "--log-failed"],
            b"",
            MOST_LOG,
        )?;
        Ok(readable(&String::from_utf8_lossy(&log)))
    }

    fn discussions(&self, directory: &Path, number: u64) -> Result<Vec<Discussion>, ForgeError> {
        let number = format!("number={number}");
        let query = format!("query={DISCUSSIONS}");
        let args = [
            "api",
            "graphql",
            // Which `gh` fills in, from the remotes.
            "-F",
            "owner={owner}",
            "-F",
            "name={repo}",
            "-F",
            &number,
            "-f",
            &query,
        ];
        let answer = self.json(directory, &args)?;
        let said = &answer["data"]["repository"]["pullRequest"];
        if !said.is_object() {
            return Err(unexpected(&args, answer.to_string().as_bytes()));
        }
        Ok(discussions(said))
    }
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn text(value: &Value, name: &str) -> String {
    value[name].as_str().unwrap_or_default().to_owned()
}

fn pull_request(answer: &Value) -> Option<PullRequest> {
    let is = |name: &str| answer[name].as_bool() == Some(true);
    Some(PullRequest {
        number: answer["number"].as_u64()?,
        url: text(answer, "url"),
        title: text(answer, "title"),
        state: match answer["state"].as_str()? {
            "OPEN" if is("isDraft") => PullRequestState::Draft,
            "OPEN" => PullRequestState::Open,
            "MERGED" => PullRequestState::Merged,
            "CLOSED" => PullRequestState::Closed,
            _ => PullRequestState::Unknown,
        },
        head: text(answer, "headRefOid"),
        base: text(answer, "baseRefName"),
        from_elsewhere: is("isCrossRepository"),
        review: match answer["reviewDecision"].as_str() {
            Some("REVIEW_REQUIRED") => PullRequestReview::Awaited,
            Some("APPROVED") => PullRequestReview::Approved,
            Some("CHANGES_REQUESTED") => PullRequestReview::ChangesAsked,
            _ => PullRequestReview::None,
        },
        conflicts: answer["mergeable"] == "CONFLICTING",
        can_be_merged: matches!(
            answer["mergeStateStatus"].as_str(),
            Some("CLEAN" | "HAS_HOOKS")
        ),
        has_checks: list(&answer["statusCheckRollup"]).next().is_some(),
    })
}

fn check(answer: &Value) -> Check {
    let url = text(answer, "link");
    Check {
        name: text(answer, "name"),
        workflow: text(answer, "workflow"),
        outcome: match answer["bucket"].as_str() {
            Some("pending") => CheckOutcome::Running,
            Some("pass") => CheckOutcome::Passed,
            Some("fail") => CheckOutcome::Failed,
            Some("skipping") => CheckOutcome::Skipped,
            Some("cancel") => CheckOutcome::Cancelled,
            _ => CheckOutcome::Unknown,
        },
        job: job_of(&url).unwrap_or_default().to_owned(),
        url,
    }
}

/// The job of GitHub Actions that this address shows. What other services
/// run has another, and its log is theirs.
fn job_of(url: &str) -> Option<&str> {
    let (_, run) = url.split_once("/actions/runs/")?;
    let (_, job) = run.split_once("/job/")?;
    let job = job.split(['?', '#', '/']).next()?;
    (!job.is_empty() && job.bytes().all(|byte| byte.is_ascii_digit())).then_some(job)
}

/// A log without what `gh` and GitHub put before each line (the job, the
/// step and the time), without colors, and up to the last error: what comes
/// after is the job being cleaned up.
fn readable(log: &str) -> String {
    const ERROR: &str = "##[error]";
    let mut lines: Vec<String> = log
        .lines()
        .map(|line| {
            let line = line.splitn(3, '\t').nth(2).unwrap_or(line);
            let line = line.trim_start_matches('\u{feff}');
            let line = match line.split_once(' ') {
                Some((time, rest)) if is_time(time) => rest,
                None if is_time(line) => "",
                _ => line,
            };
            plain(line)
        })
        .collect();
    if let Some(last) = lines.iter().rposition(|line| line.starts_with(ERROR)) {
        lines.truncate(last + 1);
    }
    let mut readable = lines.join("\n");
    readable.truncate(readable.trim_end().len());
    readable
}

/// Such as `2026-12-10T15:46:59.1297473Z`.
fn is_time(word: &str) -> bool {
    word.len() >= 20
        && word.ends_with('Z')
        && word.as_bytes()[10] == b'T'
        && word.starts_with(|first: char| first.is_ascii_digit())
}

/// A line without the sequences that color it, nor any other control.
fn plain(line: &str) -> String {
    let mut plain = String::with_capacity(line.len());
    let mut characters = line.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\u{1b}' {
            if characters.next_if_eq(&'[').is_some() {
                // Up to the letter that ends it.
                for character in characters.by_ref() {
                    if ('@'..='~').contains(&character) {
                        break;
                    }
                }
            }
        } else if character == '\t' || !character.is_control() {
            plain.push(character);
        }
    }
    plain
}

fn discussions(said: &Value) -> Vec<Discussion> {
    let words = |of: &Value| Words {
        author: text(&of["author"], "login"),
        has_rights: matches!(
            of["authorAssociation"].as_str(),
            Some("OWNER" | "MEMBER" | "COLLABORATOR")
        ),
        text: text(of, "body"),
    };
    // Reviews and comments are apart, and were written one after the other.
    let mut whole: Vec<&Value> = list(&said["reviews"]["nodes"])
        .chain(list(&said["comments"]["nodes"]))
        // A review that only has words on lines, or none.
        .filter(|one| !text(one, "body").trim().is_empty())
        .collect();
    whole.sort_by_key(|one| text(one, "createdAt"));
    let whole = whole.into_iter().map(|one| Discussion {
        id: text(one, "id"),
        url: text(one, "url"),
        words: vec![words(one)],
        ..Discussion::default()
    });
    let on_lines = list(&said["reviewThreads"]["nodes"]).map(|thread| {
        let answers = || list(&thread["comments"]["nodes"]);
        Discussion {
            id: text(thread, "id"),
            url: answers()
                .next()
                .map(|first| text(first, "url"))
                .unwrap_or_default(),
            file: text(thread, "path"),
            line: thread["line"].as_u64(),
            resolved: thread["isResolved"].as_bool() == Some(true),
            words: answers().map(words).collect(),
        }
    });
    whole.chain(on_lines).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_pull_request_is_read_as_gh_tells_it() {
        let mut answer = json!({
            "baseRefName": "trunk", "headRefOid": "b0c7", "isDraft": false,
            "isCrossRepository": false, "mergeStateStatus": "BLOCKED",
            "mergeable": "MERGEABLE", "number": 15293, "reviewDecision": "CHANGES_REQUESTED",
            "state": "OPEN", "statusCheckRollup": [{"name": "build"}],
            "title": "Record outcomes", "url": "https://github.com/cli/cli/pull/15293",
        });
        assert_eq!(
            pull_request(&answer),
            Some(PullRequest {
                number: 15293,
                url: "https://github.com/cli/cli/pull/15293".to_owned(),
                title: "Record outcomes".to_owned(),
                state: PullRequestState::Open,
                head: "b0c7".to_owned(),
                base: "trunk".to_owned(),
                from_elsewhere: false,
                review: PullRequestReview::ChangesAsked,
                conflicts: false,
                can_be_merged: false,
                has_checks: true,
            })
        );
        answer["isDraft"] = json!(true);
        answer["mergeable"] = json!("CONFLICTING");
        answer["reviewDecision"] = json!("");
        answer["statusCheckRollup"] = json!([]);
        let draft = pull_request(&answer).expect("read");
        assert_eq!(draft.state, PullRequestState::Draft);
        assert_eq!(draft.review, PullRequestReview::None);
        assert!(draft.conflicts && !draft.has_checks);
        answer["isDraft"] = json!(false);
        answer["mergeStateStatus"] = json!("CLEAN");
        assert!(pull_request(&answer).expect("read").can_be_merged);
        assert_eq!(pull_request(&json!({"state": "OPEN"})), None);
    }

    #[test]
    fn only_the_jobs_of_github_actions_have_a_log() {
        let of = |link: &str| check(&json!({"name": "a", "bucket": "fail", "link": link})).job;
        assert_eq!(
            of("https://github.com/cli/cli/actions/runs/48584637926/job/149287491794"),
            "149287491794"
        );
        assert_eq!(
            of("https://github.com/cli/cli/actions/runs/1/job/2?pr=3"),
            "2"
        );
        assert_eq!(of("https://github.com/cli/cli/runs/149288007408"), "");
        assert_eq!(of("https://prow.k8s.io/view/gs/logs"), "");
        assert_eq!(of("https://github.com/a/b/actions/runs/1/job/--web"), "");
    }

    #[test]
    fn a_log_is_read_without_what_comes_with_each_line() {
        let log = "tests\tUNKNOWN STEP\t\u{feff}2026-12-10T15:46:59.1297473Z Current runner\n\
            tests\tRun\t2026-12-10T15:46:59.1317675Z \u{1b}[31;1mFAIL\u{1b}[0m\ta.rs\n\
            tests\tRun\t2026-12-10T15:46:59.1317675Z\n\
            tests\tRun\t2026-12-10T15:48:47.7679455Z ##[error]Process completed with exit code 1.\n\
            tests\tPost\t2026-12-10T15:48:49.5654360Z Cleaning up orphan processes\n";
        assert_eq!(
            readable(log),
            "Current runner\nFAIL\ta.rs\n\n##[error]Process completed with exit code 1."
        );
        assert_eq!(
            readable("a plain line\nand another\n"),
            "a plain line\nand another"
        );
        assert_eq!(readable(""), "");
    }

    #[test]
    fn what_is_said_is_in_order_with_who_can_write_there() {
        let by = |login: &str, association: &str, body: &str, at: &str| {
            json!({
                "id": format!("id-{at}"), "url": format!("u-{at}"), "body": body,
                "createdAt": at, "authorAssociation": association, "author": {"login": login},
            })
        };
        let mut gone = by("", "NONE", "Do this instead.", "2026-12-03T00:00:00Z");
        gone["author"] = Value::Null;
        let said = json!({
            "reviews": {"nodes": [
                by("ada", "OWNER", "", "2026-12-01T00:00:00Z"),
                by("ada", "MEMBER", "Nearly.", "2026-12-04T00:00:00Z"),
            ]},
            "comments": {"nodes": [gone]},
            "reviewThreads": {"nodes": [{
                "id": "T1", "isResolved": true, "path": "src/a.rs", "line": 12,
                "comments": {"nodes": [
                    by("ada", "OWNER", "Why?", "2026-12-01T00:00:00Z"),
                    by("bob", "CONTRIBUTOR", "Because.", "2026-12-02T00:00:00Z"),
                ]},
            }]},
        });
        let found = discussions(&said);
        let brief: Vec<_> = found
            .iter()
            .map(|one| {
                let words: Vec<_> = one
                    .words
                    .iter()
                    .map(|words| (words.author.as_str(), words.has_rights, words.text.as_str()))
                    .collect();
                (
                    one.id.as_str(),
                    one.file.as_str(),
                    one.line,
                    one.resolved,
                    words,
                )
            })
            .collect();
        assert_eq!(
            brief,
            [
                (
                    "id-2026-12-03T00:00:00Z",
                    "",
                    None,
                    false,
                    vec![("", false, "Do this instead.")]
                ),
                (
                    "id-2026-12-04T00:00:00Z",
                    "",
                    None,
                    false,
                    vec![("ada", true, "Nearly.")]
                ),
                (
                    "T1",
                    "src/a.rs",
                    Some(12),
                    true,
                    vec![("ada", true, "Why?"), ("bob", false, "Because.")]
                ),
            ]
        );
        assert_eq!(found[2].url, "u-2026-12-01T00:00:00Z");
    }
}
