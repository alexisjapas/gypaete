//! `gypaete project`: a repository at a glance, as its page in the window
//! shows it (ADR 0065), in a few lines.

use std::collections::HashMap;
use std::fmt::Write as _;

use gypaete_agents::shorten;
use gypaete_client::{Apart, Overview, SessionInfo, TopicFiles};
use gypaete_topics::{Live, Roadmap, State, roadmap};

use crate::{columns, table};

/// How long it is since `then`, as short as it can be said.
fn ago(then: i64, now: i64) -> String {
    let minutes = now.saturating_sub(then).max(0) / 60;
    match (minutes, minutes / 60, minutes / 60 / 24) {
        (0, ..) => "just now".to_owned(),
        (minutes, 0, _) => format!("{minutes} min ago"),
        (_, hours, 0) => format!("{hours} h ago"),
        (_, _, 1) => "yesterday".to_owned(),
        (_, _, days) => format!("{days} days ago"),
    }
}

fn commits(count: u64) -> String {
    match count {
        1 => "1 commit".to_owned(),
        count => format!("{count} commits"),
    }
}

/// A bar for each week, the last one ending today. A week with a commit is
/// told from one without.
fn weeks(days: &[u32]) -> String {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let weeks: Vec<u32> = days
        .rchunks(7)
        .rev()
        .map(|week| week.iter().sum())
        .collect();
    let most = weeks.iter().copied().max().unwrap_or(0).max(1);
    let bar = |count: &u32| match *count {
        0 => '·',
        count => BARS[(count * 7).div_ceil(most) as usize],
    };
    weeks.iter().map(bar).collect()
}

/// How many topics it has open, and what can be done with them. `None` when
/// it has none.
fn topics(files: &TopicFiles) -> Option<String> {
    let files = files.files.iter();
    let known = roadmap::gather(files.map(|file| (&*file.name, &*file.branch, &*file.text)));
    let roadmap = Roadmap::new(&known, &HashMap::<String, Live>::new());
    let open = roadmap.topics.iter().filter(|topic| !topic.is_finished());
    let states: Vec<State> = open.map(|topic| topic.state).collect();
    let count = |is: fn(&State) -> bool| states.iter().filter(|state| is(state)).count();
    let said = [
        (count(|state| *state == State::Trial), "being tried"),
        (
            count(|state| *state == State::Ready),
            "with nothing missing",
        ),
        (
            count(|state| matches!(state, State::Missing(_))),
            "waiting for others",
        ),
        (count(|state| *state == State::Paused), "paused"),
    ];
    let said = said.iter().filter(|(count, _)| *count > 0);
    let said: Vec<String> = said
        .map(|(count, what)| format!("{count} {what}"))
        .collect();
    match states.len() {
        0 => None,
        1 => Some(format!("1 topic is open: {}", said.join(", "))),
        open => Some(format!("{open} topics are open: {}", said.join(", "))),
    }
}

/// What `gypaete project` prints. `sessions` are those of every repository.
pub(crate) fn in_words(
    overview: &Overview,
    sessions: &[SessionInfo],
    home: &str,
    now: i64,
) -> String {
    let mut words = overview.repository.clone();
    if !overview.branch.is_empty() {
        let _ = write!(words, ", on {}", overview.branch);
    }
    let _ = writeln!(words, ": {}", commits(overview.commits));
    if let Some(last) = overview.branches.first() {
        let _ = writeln!(
            words,
            "Last commit {}, on {}: {}",
            ago(last.committed_at, now),
            last.name,
            shorten(&last.subject, 72)
        );
    }
    let lately: u32 = overview.days.iter().sum();
    if lately > 0 {
        let _ = writeln!(
            words,
            "{} in {} weeks  {}",
            commits(lately.into()),
            overview.days.len().div_ceil(7),
            weeks(&overview.days)
        );
    }
    if let Some(topics) = overview.topics.as_ref().and_then(topics) {
        let _ = writeln!(words, "{topics}");
    }
    if let Some(readme) = &overview.readme {
        let _ = writeln!(words, "It has a {}", readme.name);
    }
    if !overview.branches.is_empty() {
        let mut rows =
            vec![["BRANCH", "WORKTREE", "AHEAD", "BEHIND", "LAST COMMIT", ""].map(str::to_owned)];
        rows.extend(overview.branches.iter().map(|branch| {
            let is_main = branch.worktree.as_deref() == Some("");
            [
                branch.name.clone(),
                match branch.worktree.as_deref() {
                    None => "-".to_owned(),
                    Some("") => "(main)".to_owned(),
                    Some(worktree) => worktree.to_owned(),
                },
                match branch.apart {
                    _ if is_main => "-".to_owned(),
                    None => "?".to_owned(),
                    Some(Apart { ahead: 0, .. }) => "merged".to_owned(),
                    Some(apart) => apart.ahead.to_string(),
                },
                match branch.apart {
                    _ if is_main => "-".to_owned(),
                    None => "?".to_owned(),
                    Some(apart) => apart.behind.to_string(),
                },
                ago(branch.committed_at, now),
                shorten(&branch.subject, 60),
            ]
        }));
        words.push('\n');
        words.push_str(&columns(&rows));
        if overview.left_out > 0 {
            let _ = writeln!(words, "and {} older", overview.left_out);
        }
    }
    let here: Vec<SessionInfo> = sessions
        .iter()
        .filter(|session| session.repository == overview.repository)
        .cloned()
        .collect();
    if !here.is_empty() {
        words.push('\n');
        words.push_str(&table(&here, home));
    }
    words
}

#[cfg(test)]
mod tests {
    use gypaete_client::{BranchOverview, TopicFile};

    use super::*;
    use crate::tests::session;

    fn branch(name: &str, hours: i64, apart: (u64, u64), worktree: Option<&str>) -> BranchOverview {
        BranchOverview {
            name: name.to_owned(),
            committed_at: 1_000_000 - hours * 3600,
            subject: format!("what {name} does"),
            apart: Some(Apart {
                ahead: apart.0,
                behind: apart.1,
            }),
            worktree: worktree.map(str::to_owned),
        }
    }

    #[test]
    fn a_project_is_told_in_a_few_lines() {
        let mut days = vec![0; 14];
        days[2] = 1;
        days[13] = 8;
        let overview = Overview {
            repository: "app".to_owned(),
            branch: "main".to_owned(),
            commits: 41,
            days,
            branches: vec![
                branch("fix/scroll", 2, (3, 1), Some("scroll")),
                branch("main", 30, (0, 0), Some("")),
                branch("old", 24 * 9, (0, 12), None),
            ],
            left_out: 4,
            readme: None,
            topics: Some(TopicFiles {
                files: [
                    ("link", "trial\n"),
                    ("old", "shipped\n"),
                    ("page", "design\n- Needs: link, old\n"),
                    ("phone", "idea\n- Needs: page\n"),
                ]
                .map(|(name, stage)| TopicFile {
                    name: name.to_owned(),
                    branch: String::new(),
                    text: format!("# T\n\n- Stage: {stage}"),
                })
                .into(),
                left_out: 0,
            }),
        };
        let mut works = session("7", "claude", "/home/me/app");
        works.repository = "app".to_owned();
        works.worktree = "scroll".to_owned();
        let elsewhere = session("8", "cat", "/");
        let told = in_words(&overview, &[works, elsewhere], "/home/me", 1_000_000);
        assert_eq!(
            told,
            "\
app, on main: 41 commits
Last commit 2 h ago, on fix/scroll: what fix/scroll does
9 commits in 2 weeks  ▂█
3 topics are open: 1 being tried, 1 with nothing missing, 1 waiting for others

BRANCH      WORKTREE  AHEAD   BEHIND  LAST COMMIT
fix/scroll  scroll    3       1       2 h ago      what fix/scroll does
main        (main)    -       -       yesterday    what main does
old         -         merged  12      9 days ago   what old does
and 4 older

ID  STATE    NAME  COMMAND  WHERE
7   running  -     claude   app/scroll
"
        );
    }

    #[test]
    fn a_project_without_a_commit_is_told_too() {
        let overview = Overview {
            repository: "new".to_owned(),
            branch: "main".to_owned(),
            ..Overview::default()
        };
        assert_eq!(in_words(&overview, &[], "", 0), "new, on main: 0 commits\n");
    }

    #[test]
    fn how_long_ago_is_said_shortly() {
        let told = [-5, 59, 60, 3600, 86_400, 3 * 86_400].map(|since| ago(0, since));
        assert_eq!(
            told,
            [
                "just now",
                "just now",
                "1 min ago",
                "1 h ago",
                "yesterday",
                "3 days ago"
            ]
        );
    }
}
