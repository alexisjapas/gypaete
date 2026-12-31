//! What a repository was worked on lately: its branches with their last
//! commit, and how many commits were made each day (ADR 0065).

use std::path::Path;
use std::time::{Duration, Instant};

use crate::cli::{GitCli, refusal, said, unexpected};
use crate::{Branches, GitError, LocalBranch, Version};

const BRANCH_FORMAT: &str =
    "--format=%(refname:lstrip=2)%00%(objectname)%00%(committerdate:unix)%00%(contents:subject)";

/// The first git that tells how far branches are in one run.
const AHEAD_BEHIND: Version = Version {
    major: 2,
    minor: 41,
};

/// How long the branches are gone through one by one with an older one.
const ONE_BY_ONE: Duration = Duration::from_secs(2);

const DAY: i64 = 24 * 60 * 60;

/// The branches, as `git for-each-ref` told of them. `None` for an answer
/// that is not of that form.
fn branches(answer: &str) -> Option<Vec<LocalBranch>> {
    answer
        .lines()
        .map(|line| {
            let mut fields = line.splitn(4, '\0');
            Some(LocalBranch {
                name: fields.next()?.to_owned(),
                commit: fields.next()?.to_owned(),
                committed_at: fields.next()?.parse().ok()?,
                subject: fields.next()?.to_owned(),
                apart: None,
            })
        })
        .collect()
}

/// The day a moment is in, counted from 1970, where the clock is `offset`
/// from UTC. Both are as git writes them: `1767139200 +0100`.
fn day(moment: &str) -> Option<i64> {
    let (seconds, offset) = moment.trim().split_once(' ')?;
    let seconds: i64 = seconds.parse().ok()?;
    let (sign, digits) = match offset.split_at_checked(1)? {
        ("+", digits) => (1, digits),
        ("-", digits) => (-1, digits),
        _ => return None,
    };
    let digits: i64 = digits.parse().ok()?;
    let offset = sign * (digits / 100 * 60 + digits % 100) * 60;
    Some((seconds + offset).div_euclid(DAY))
}

impl GitCli {
    fn read_lossy(&self, directory: &Path, args: &[&str]) -> Result<String, GitError> {
        let output = self.git(Some(directory), args)?;
        refusal(&output)?;
        // The message of a commit can be in any encoding.
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    pub(crate) fn list_branches(
        &self,
        directory: &Path,
        base: &str,
        most: usize,
    ) -> Result<Branches, GitError> {
        let args = [
            "for-each-ref",
            "--sort=-committerdate",
            BRANCH_FORMAT,
            "refs/heads",
        ];
        let answer = self.read_lossy(directory, &args)?;
        let mut branches = branches(&answer).ok_or_else(|| GitError::Unexpected {
            command: args[0].to_owned(),
            answer: said(answer.as_bytes()),
        })?;
        let left_out = branches.len().saturating_sub(most) as u64;
        branches.truncate(most);
        if !base.is_empty() {
            self.tell_apart(directory, base, &mut branches)?;
        }
        Ok(Branches { branches, left_out })
    }

    /// Finds how far each branch is from `base`: at once with a git that can,
    /// which goes through the history once for all of them.
    fn tell_apart(
        &self,
        directory: &Path,
        base: &str,
        branches: &mut [LocalBranch],
    ) -> Result<(), GitError> {
        let mut others = Vec::new();
        for branch in branches {
            if branch.commit == base {
                branch.apart = Some((0, 0));
            } else {
                others.push(branch);
            }
        }
        if others.is_empty() {
            return Ok(());
        }
        if self.check_version()? >= AHEAD_BEHIND {
            let format = format!("--format=%(ahead-behind:{base}) %(refname:lstrip=2)");
            let refs = others.iter().map(|it| format!("refs/heads/{}", it.name));
            let mut args = vec!["for-each-ref".to_owned(), format];
            args.extend(refs);
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let answer = self.read_lossy(directory, &args)?;
            for line in answer.lines() {
                // "<ahead> <behind> <name>"
                let mut words = line.splitn(3, ' ');
                let mut count = || words.next()?.parse().ok();
                let apart = count().zip(count());
                let name = words.next();
                if let Some(branch) = others.iter_mut().find(|it| Some(&*it.name) == name) {
                    branch.apart = apart;
                }
            }
            return Ok(());
        }
        // Those committed to last matter the most: the others are not told
        // when the history is too long to go through for each.
        let started = Instant::now();
        for branch in others {
            if started.elapsed() > ONE_BY_ONE {
                break;
            }
            branch.apart = Some(self.apart(directory, base, &branch.commit)?);
        }
        Ok(())
    }

    /// How many commits `commit` has that `base` does not, and the other way
    /// round.
    fn apart(&self, directory: &Path, base: &str, commit: &str) -> Result<(u64, u64), GitError> {
        let range = format!("{base}...{commit}");
        let args = [
            "rev-list",
            "--left-right",
            "--count",
            "--end-of-options",
            &range,
            "--",
        ];
        let output = self.git(Some(directory), args)?;
        refusal(&output)?;
        std::str::from_utf8(&output.stdout)
            .ok()
            .and_then(|counts| counts.trim_end().split_once('\t'))
            .and_then(|(behind, ahead)| Some((ahead.parse().ok()?, behind.parse().ok()?)))
            .ok_or_else(|| unexpected("rev-list --left-right --count", &output))
    }

    pub(crate) fn count_commits_of(&self, directory: &Path, commit: &str) -> Result<u64, GitError> {
        let args = ["rev-list", "--count", "--end-of-options", commit, "--"];
        let output = self.git(Some(directory), args)?;
        refusal(&output)?;
        std::str::from_utf8(&output.stdout)
            .ok()
            .and_then(|count| count.trim_end().parse().ok())
            .ok_or_else(|| unexpected("rev-list --count", &output))
    }

    pub(crate) fn count_by_day(&self, directory: &Path, days: usize) -> Result<Vec<u32>, GitError> {
        let mut counts = vec![0; days];
        // Git knows what day it is where the user is, and this process does
        // not: it says so with who would commit now, whoever that is.
        let args = ["-c", "user.name=x", "-c", "user.email=x"];
        let args = args.into_iter().chain(["var", "GIT_COMMITTER_IDENT"]);
        let ident = self.read_lossy(directory, &args.collect::<Vec<_>>())?;
        let now = ident.rsplit_once('>').map_or("", |(_, now)| now);
        let today = day(now).ok_or_else(|| GitError::Unexpected {
            command: "var GIT_COMMITTER_IDENT".to_owned(),
            answer: said(ident.as_bytes()),
        })?;
        // A day more than is counted, wherever the clock is.
        let since = format!("--max-age={}", (today - days as i64) * DAY);
        let args = [
            "log",
            "--no-show-signature",
            "--branches",
            &since,
            "--date=raw-local",
            "--format=%cd",
        ];
        for moment in self.read_lossy(directory, &args)?.lines() {
            let Some(ago) = day(moment).map(|day| today - day) else {
                continue;
            };
            // The last one is today.
            let at = usize::try_from(ago + 1).ok();
            let at = at.and_then(|back| days.checked_sub(back));
            if let Some(count) = at.and_then(|at| counts.get_mut(at)) {
                *count += 1;
            }
        }
        Ok(counts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_is_the_one_of_the_clock_on_the_wall() {
        // 2026-12-31 23:30 UTC, which is already the next year in Paris.
        assert_eq!(day("1798759800 +0000"), Some(20_818));
        assert_eq!(day("1798759800 +0100"), Some(20_819));
        assert_eq!(day("1798759800 -0330"), Some(20_818));
        assert_eq!(day("0 -0100"), Some(-1));
        for wrong in ["", "12", "x +0100", "12 0100", "12 +"] {
            assert_eq!(day(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_subject_can_hold_anything_but_the_end_of_its_line() {
        let read = branches("fix\0a1\x0012\0one\0two\n").expect("read");
        assert_eq!(read[0].subject, "one\0two");
        assert_eq!(read[0].committed_at, 12);
        assert!(branches("fix\0a1\n").is_none());
    }
}
