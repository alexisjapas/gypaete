//! Reading what git prints for programs.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt as _;
use std::path::PathBuf;

use crate::{Change, ChangeKind, Extent, Version, Worktree};

/// Reads the answer of `git --version`, such as `git version 2.45.1` or
/// `git version 2.39.3 (Apple Git-146)`.
pub(crate) fn version(answer: &[u8]) -> Option<Version> {
    let answer = String::from_utf8_lossy(answer);
    let numbers = answer.trim().strip_prefix("git version ")?;
    let mut numbers = numbers.split(|ch: char| !ch.is_ascii_digit());
    Some(Version {
        major: numbers.next()?.parse().ok()?,
        minor: numbers.next()?.parse().ok()?,
    })
}

/// Reads the answer of `git worktree list --porcelain -z`: one record per
/// worktree, each a series of attributes that end with a zero byte, the
/// record itself ending with an empty attribute. `None` for an answer that
/// is not of that form.
pub(crate) fn worktrees(answer: &[u8]) -> Option<Vec<Worktree>> {
    // An answer that was cut short must not pass for a shorter list.
    if !answer.ends_with(b"\0\0") {
        return None;
    }
    let mut worktrees = Vec::new();
    let mut current: Option<Worktree> = None;
    for attribute in answer.split(|byte| *byte == 0) {
        if attribute.is_empty() {
            worktrees.extend(current.take());
            continue;
        }
        let (label, value) = match attribute.iter().position(|byte| *byte == b' ') {
            Some(space) => (&attribute[..space], &attribute[space + 1..]),
            None => (attribute, &[][..]),
        };
        if label == b"worktree" {
            // A record that starts before the previous one ended.
            if current.is_some() || value.is_empty() {
                return None;
            }
            current = Some(Worktree {
                path: PathBuf::from(OsStr::from_bytes(value)),
                head: String::new(),
                branch: None,
                bare: false,
                locked: false,
                prunable: false,
            });
            continue;
        }
        // An attribute outside a record.
        let worktree = current.as_mut()?;
        match label {
            b"HEAD" => worktree.head = String::from_utf8_lossy(value).into_owned(),
            b"branch" => {
                let name = String::from_utf8_lossy(value);
                let short = name.strip_prefix("refs/heads/").unwrap_or(&name);
                worktree.branch = Some(short.to_owned());
            }
            b"bare" => worktree.bare = true,
            b"locked" => worktree.locked = true,
            b"prunable" => worktree.prunable = true,
            // `detached` says what the absence of a branch already says, and
            // a later git may say more.
            _ => {}
        }
    }
    // The last record must have ended, and there is always one: the main
    // worktree.
    if current.is_some() || worktrees.is_empty() {
        return None;
    }
    Some(worktrees)
}

/// Reads the answer of `git diff --raw --numstat -z`: what became of each
/// file, one record after the other, then how many lines of each changed.
/// `None` for an answer that is not of that form.
pub(crate) fn changes(answer: &[u8]) -> Option<Vec<Change>> {
    let path = |bytes: &[u8]| PathBuf::from(OsStr::from_bytes(bytes));
    let nothing = Extent::Lines {
        added: 0,
        removed: 0,
    };
    let mut files: Vec<Change> = Vec::new();
    let mut extents: HashMap<PathBuf, Extent> = HashMap::new();
    // Nothing follows the last zero byte.
    let answer = match answer {
        [] => return Some(files),
        answer => answer.strip_suffix(b"\0")?,
    };
    let mut fields = answer.split(|byte| *byte == 0);
    while let Some(field) = fields.next() {
        if let Some(record) = field.strip_prefix(b":") {
            // The modes, the names of what is in the file, then a letter.
            let record = std::str::from_utf8(record).ok()?;
            let mut record = record.split(' ');
            let mut mode = || u32::from_str_radix(record.next()?, 8).ok();
            let modes = (mode()?, mode()?);
            let status = record.nth(2)?;
            let first = path(fields.next()?);
            let (kind, old_path, path) = match status.chars().next()? {
                'A' => (ChangeKind::Added, None, first),
                'D' => (ChangeKind::Deleted, None, first),
                'R' => (ChangeKind::Renamed, Some(first), path(fields.next()?)),
                'U' => (ChangeKind::Conflicted, None, first),
                _ => (ChangeKind::Modified, None, first),
            };
            // One with a conflict is told of a second time, as modified.
            if let Some(last) = files.last_mut().filter(|last| last.path == path) {
                if last.kind == ChangeKind::Conflicted {
                    last.modes = modes;
                } else {
                    last.kind = kind;
                }
                continue;
            }
            files.push(Change {
                path,
                old_path,
                kind,
                extent: nothing,
                modes,
                untracked: false,
            });
            continue;
        }
        let mut counts = field.splitn(3, |byte| *byte == b'\t');
        let (came, went) = (counts.next()?, counts.next()?);
        let name = match counts.next()? {
            // The name it had, then the one it has.
            [] => {
                fields.next()?;
                path(fields.next()?)
            }
            name => path(name),
        };
        let count = |digits: &[u8]| std::str::from_utf8(digits).ok()?.parse::<u64>().ok();
        let extent = if came == b"-" && went == b"-" {
            Extent::Binary
        } else {
            Extent::Lines {
                added: count(came)?,
                removed: count(went)?,
            }
        };
        // Of one with a conflict, nothing is counted one of the two times.
        if extent != nothing {
            extents.insert(name, extent);
        }
    }
    for file in &mut files {
        if let Some(extent) = extents.get(&file.path) {
            file.extent = *extent;
        }
    }
    Some(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_became_of_each_file_is_read() {
        let answer = b":100644 100644 11 22 M\0a\tb\0:000000 100755 00 33 A\0new\0\
            :100644 100644 44 55 R087\0old name\0name\0:100644 000000 66 00 D\0gone\0\
            :100644 000000 77 00 U\0both\0:100644 100644 77 00 M\0both\0\
            3\t1\ta\tb\0-\t-\tnew\x002\t0\t\0old name\0name\x000\t9\tgone\x000\t0\tboth\x004\t4\tboth\0";
        let read = changes(answer).expect("a readable answer");
        let summary: Vec<_> = read
            .iter()
            .map(|change| {
                let path = change.path.to_str().expect("text");
                (path, change.kind, change.extent, change.modes)
            })
            .collect();
        let lines = |added, removed| Extent::Lines { added, removed };
        let file = 0o100_644;
        assert_eq!(
            summary,
            [
                ("a\tb", ChangeKind::Modified, lines(3, 1), (file, file)),
                ("new", ChangeKind::Added, Extent::Binary, (0, 0o100_755)),
                ("name", ChangeKind::Renamed, lines(2, 0), (file, file)),
                ("gone", ChangeKind::Deleted, lines(0, 9), (file, 0)),
                ("both", ChangeKind::Conflicted, lines(4, 4), (file, file)),
            ]
        );
        assert_eq!(read[2].old_path.as_deref(), Some("old name".as_ref()));
        assert_eq!(changes(b""), Some(Vec::new()));
        for answer in [
            &b":100644 100644 11 22 M\0a"[..],
            b":100644 100644 11 22 M\0",
            b":100644\0a\0",
            b"3\tone\ta\0",
            b"a file\0",
        ] {
            assert_eq!(changes(answer), None, "{:?}", answer.escape_ascii());
        }
    }

    #[test]
    fn versions_are_read() {
        let read = |answer: &str| version(answer.as_bytes());
        assert_eq!(
            read("git version 2.45.1\n"),
            Some(Version {
                major: 2,
                minor: 45
            })
        );
        assert_eq!(
            read("git version 2.39.3 (Apple Git-146)\n"),
            Some(Version {
                major: 2,
                minor: 39
            })
        );
        assert_eq!(
            read("git version 2.56.rc1.windows.1"),
            Some(Version {
                major: 2,
                minor: 56
            })
        );
        assert_eq!(read("git version two"), None);
        assert_eq!(read("hg 6.1"), None);
        assert_eq!(read(""), None);
    }

    #[test]
    fn versions_compare_as_numbers() {
        let old = Version { major: 2, minor: 9 };
        let new = Version {
            major: 2,
            minor: 36,
        };
        assert!(old < new);
        assert!(Version { major: 3, minor: 0 } > new);
    }

    #[test]
    fn worktrees_are_read() {
        let answer = b"worktree /code/app\0HEAD 1111\0branch refs/heads/main\0\0\
            worktree /trees/fix bug\0HEAD 2222\0branch refs/heads/feat/fix\0locked\0\0\
            worktree /trees/old\0HEAD 3333\0detached\0prunable gitdir file points to non-existent location\0\0\
            worktree /trees/kept\0HEAD 4444\0detached\0locked on a\nremovable disk\0\0";
        let read = worktrees(answer).expect("a readable answer");
        let summary: Vec<_> = read
            .iter()
            .map(|worktree| {
                (
                    worktree.path.to_str().expect("text"),
                    worktree.head.as_str(),
                    worktree.branch.as_deref(),
                    worktree.locked,
                    worktree.prunable,
                )
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("/code/app", "1111", Some("main"), false, false),
                ("/trees/fix bug", "2222", Some("feat/fix"), true, false),
                ("/trees/old", "3333", None, false, true),
                ("/trees/kept", "4444", None, true, false),
            ]
        );
        assert!(read.iter().all(|worktree| !worktree.bare));
    }

    #[test]
    fn a_bare_repository_is_told_apart() {
        let read = worktrees(b"worktree /srv/app.git\0bare\0\0").expect("a readable answer");
        assert_eq!(read.len(), 1);
        assert!(read[0].bare);
        assert_eq!(read[0].branch, None);
        assert_eq!(read[0].head, "");
    }

    #[test]
    fn a_path_may_hold_any_byte_but_zero() {
        let read = worktrees(b"worktree /trees/a\nb \xff\0HEAD 1\0\0").expect("a readable answer");
        assert_eq!(
            read[0].path.as_os_str().as_bytes(),
            b"/trees/a\nb \xff".as_slice()
        );
    }

    #[test]
    fn what_is_not_a_list_of_worktrees_is_refused() {
        // Nothing, lines that end with a newline, a record that never ends,
        // an attribute before any record, a record inside another.
        for answer in [
            &b""[..],
            b"worktree /code/app\nHEAD 1\n\n",
            b"worktree /code/app\0HEAD 1\0",
            b"HEAD 1\0\0",
            b"worktree /a\0worktree /b\0\0",
            b"worktree \0\0",
        ] {
            assert_eq!(worktrees(answer), None, "{:?}", answer.escape_ascii());
        }
    }
}
