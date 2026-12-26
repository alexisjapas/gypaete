//! A forge: where a repository is shared, and where its pull requests, their
//! checks and what people say of them are (ADR 0009).

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A pull request, but for its checks, which are asked for apart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PullRequest {
    pub number: u64,
    /// Where a browser shows it.
    pub url: String,
    pub title: String,
    pub state: PullRequestState,
    /// The commit it brings, as the forge has it.
    pub head: String,
    /// The branch it goes into.
    pub base: String,
    /// Its branch is that of another repository, as a fork: it can be of
    /// somebody else, with a branch of the same name.
    pub from_elsewhere: bool,
    pub review: PullRequestReview,
    /// It conflicts with the branch it goes into.
    pub conflicts: bool,
    /// The forge finds nothing in the way of its merge.
    pub can_be_merged: bool,
    /// There are checks to ask for.
    pub has_checks: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PullRequestState {
    /// In words this version does not know.
    #[default]
    Unknown,
    Draft,
    Open,
    Merged,
    /// Closed without having been merged.
    Closed,
}

/// What the people who review a pull request decided.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PullRequestReview {
    /// Nothing, and nobody has to.
    #[default]
    None,
    /// It has to be approved, and is not yet.
    Awaited,
    Approved,
    ChangesAsked,
}

/// Something that is run on what a pull request brings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    /// What it is a part of. Empty for one that is run by another service.
    pub workflow: String,
    pub outcome: CheckOutcome,
    /// Where a browser shows it.
    pub url: String,
    /// What to ask its log with ([`Forge::failed_log`]). Empty when the forge
    /// has none.
    pub job: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CheckOutcome {
    /// In words this version does not know.
    #[default]
    Unknown,
    /// It runs, or waits for its turn.
    Running,
    Passed,
    Failed,
    Skipped,
    Cancelled,
}

/// Something people say of a pull request, with the answers to it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Discussion {
    /// How the forge names it.
    pub id: String,
    /// Where a browser shows it.
    pub url: String,
    /// The file it is about, and the line there. Empty and `None` when it is
    /// about the whole.
    pub file: String,
    pub line: Option<u64>,
    /// Somebody said that it is settled.
    pub resolved: bool,
    /// The first words, then the answers.
    pub words: Vec<Words>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Words {
    /// The account of who wrote them; empty for one that is gone.
    pub author: String,
    /// The forge says that they have rights on the repository. Anyone can
    /// write on a public one, and a member who keeps that private is not told
    /// from them.
    pub has_rights: bool,
    pub text: String,
}

/// A pull request to open.
#[derive(Clone, Copy, Debug)]
pub struct NewPullRequest<'a> {
    /// The branch it brings, which the repository has already: nothing is
    /// pushed. One that is in a fork cannot be told so far.
    pub head: &'a str,
    /// The branch it goes into.
    pub base: &'a str,
    pub title: &'a str,
    /// What it says of itself, in Markdown. Can be empty.
    pub text: &'a str,
    /// Others see that it is not to be merged yet.
    pub draft: bool,
}

/// A repository as the forge has it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ForgeRepository {
    /// Such as `owner/name`.
    pub name: String,
    pub audience: Audience,
    /// Pull requests can be merged there with a merge commit.
    pub merge_commits: bool,
}

/// Who can read a repository.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Audience {
    /// In words this version does not know.
    #[default]
    Unknown,
    Everyone,
    /// Everyone in the company it belongs to.
    Company,
    /// Those who were given access.
    Members,
}

#[derive(Debug, thiserror::Error)]
pub enum ForgeError {
    /// The program that talks to the forge was not found.
    #[error(
        "gh, the program of GitHub, is needed and was not found: it must be installed \
         (https://cli.github.com), and on the PATH of the Gypaete daemon"
    )]
    Missing,
    /// It is there, and nobody signed in with it, or no longer is.
    #[error("gh is not signed in to GitHub: run `gh auth login` in a terminal, and try again")]
    NotSignedIn,
    #[error("no remote of {} is a repository of GitHub", directory.display())]
    NotOnForge { directory: PathBuf },
    #[error("GitHub did not answer in {} seconds", after.as_secs())]
    NoAnswer { after: Duration },
    #[error("failed to run gh")]
    Run(#[source] io::Error),
    /// It ran and refused. The message is what it said.
    #[error("GitHub refused: {0}")]
    Refused(String),
    #[error("gh answered something unexpected to `gh {command}`: {answer}")]
    Unexpected { command: String, answer: String },
}

/// What Gypaete asks of a forge. `directory` is a working tree of the
/// repository: its remotes tell which one it is there.
///
/// Every call goes to the network and waits for it.
pub trait Forge: Send + Sync + fmt::Debug + 'static {
    /// The repository that the pull requests go to.
    fn repository(&self, directory: &Path) -> Result<ForgeRepository, ForgeError>;

    /// The last pull requests of a branch that has this name, there or in a
    /// fork, whatever became of them: the newest first.
    fn pull_requests(&self, directory: &Path, branch: &str)
    -> Result<Vec<PullRequest>, ForgeError>;

    /// What is run on what a pull request brings, the last time each was.
    /// Only for one that [has some](PullRequest::has_checks).
    fn checks(&self, directory: &Path, number: u64) -> Result<Vec<Check>, ForgeError>;

    /// Opens a pull request, and answers with its number.
    fn open(&self, directory: &Path, new: NewPullRequest<'_>) -> Result<u64, ForgeError>;

    /// Merges a pull request with a merge commit, if it still brings the
    /// commit `head`. The forge can take it in without having merged it, as in
    /// a queue: its state tells.
    fn merge(&self, directory: &Path, number: u64, head: &str) -> Result<(), ForgeError>;

    /// What a [job](Check::job) that failed printed, up to its failure, and
    /// no more than about the end of it.
    fn failed_log(&self, directory: &Path, job: &str) -> Result<String, ForgeError>;

    /// What is said of a pull request: first of the whole, then of its lines.
    fn discussions(&self, directory: &Path, number: u64) -> Result<Vec<Discussion>, ForgeError>;
}
