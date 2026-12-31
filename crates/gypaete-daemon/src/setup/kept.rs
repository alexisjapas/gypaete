//! What the user said is not for a project. It is theirs and not of the
//! project: it is kept on this computer, in `projects/<name>/setup.json` of
//! the data directory.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use gypaete_proto::ErrorReply;
use serde_json::{Value, json};

use crate::files;
use crate::repositories::failed;

const FILE_NAME: &str = "setup.json";
pub(super) const LOCK_NAME: &str = "setup.lock";

/// The version of the file this program writes. One of a later version is
/// left alone.
const FILE_VERSION: u64 = 1;

/// Where what is kept of the projects is, in the data directory.
const PROJECTS: &str = "projects";

/// Where what was kept of those that were forgotten goes.
const FORGOTTEN: &str = "projects-forgotten";

/// Where what is kept of a project on this computer is.
pub(crate) fn directory(data_dir: &Path, repository: &str) -> PathBuf {
    data_dir.join(PROJECTS).join(repository)
}

/// Puts what is kept of a repository aside, as it is forgotten: another one
/// can take its name, and is not to be given what was for this one. Nothing
/// is deleted but what was put aside under that name before.
pub(crate) fn put_aside(data_dir: &Path, repository: &str) -> Result<(), ErrorReply> {
    let from = directory(data_dir, repository);
    if !from.exists() {
        return Ok(());
    }
    let forgotten = data_dir.join(FORGOTTEN);
    files::create_dir(&forgotten)?;
    let to = forgotten.join(repository);
    let gone = if to.exists() {
        std::fs::remove_dir_all(&to)
    } else {
        Ok(())
    };
    gone.and_then(|()| std::fs::rename(&from, &to))
        .map_err(|error| {
            failed(format!(
                "{} cannot be put aside, and would be used for another repository of that name: \
                 {error}",
                from.display()
            ))
        })
}

/// The keys of the lines that are not for a project.
pub(super) fn skipped(data_dir: &Path, repository: &str) -> Result<BTreeSet<String>, ErrorReply> {
    let path = directory(data_dir, repository).join(FILE_NAME);
    let Some(text) = files::read(&path)? else {
        return Ok(BTreeSet::new());
    };
    parse(&text).map_err(|why| failed(format!("{} cannot be used: {why}", path.display())))
}

/// Says that a line is not for a project, or takes it back.
pub(super) fn skip(
    data_dir: &Path,
    repository: &str,
    key: &str,
    skip: bool,
) -> Result<(), ErrorReply> {
    let directory = directory(data_dir, repository);
    let _lock = files::lock(&directory, LOCK_NAME)?;
    let mut keys = skipped(data_dir, repository)?;
    let changed = if skip {
        keys.insert(key.to_owned())
    } else {
        keys.remove(key)
    };
    if changed {
        files::replace(&directory, FILE_NAME, &render(&keys))?;
    }
    Ok(())
}

fn render(keys: &BTreeSet<String>) -> String {
    let value = json!({ "version": FILE_VERSION, "not_for_this_project": keys });
    format!("{value:#}\n")
}

fn parse(text: &str) -> Result<BTreeSet<String>, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    match value.get("version").and_then(Value::as_u64) {
        Some(FILE_VERSION) => {}
        Some(other) => {
            return Err(format!(
                "it is of version {other}, and this Gypaete reads version {FILE_VERSION}"
            ));
        }
        None => return Err("it does not say which version it is".to_owned()),
    }
    let keys = value.get("not_for_this_project").and_then(Value::as_array);
    let keys = keys.ok_or("it holds no list")?.iter();
    Ok(keys.filter_map(Value::as_str).map(str::to_owned).collect())
}

#[cfg(test)]
mod tests {
    use super::super::look::tests::Folder;
    use super::*;

    #[test]
    fn what_is_not_for_a_project_is_kept_and_can_be_taken_back() {
        let data = Folder::new("kept");
        let of = |repository: &str| -> Vec<String> {
            let keys = skipped(data.path(), repository).expect("read");
            keys.into_iter().collect()
        };
        assert_eq!(of("app"), [""; 0]);
        for key in ["pictures", "licence", "pictures"] {
            skip(data.path(), "app", key, true).expect("kept");
        }
        assert_eq!(of("app"), ["licence", "pictures"]);
        // It is that project's.
        assert_eq!(of("site"), [""; 0]);
        skip(data.path(), "app", "licence", false).expect("taken back");
        assert_eq!(of("app"), ["pictures"]);

        // Another repository that takes its name starts anew.
        put_aside(data.path(), "app").expect("put aside");
        assert_eq!(of("app"), [""; 0]);
        put_aside(data.path(), "app").expect("there is nothing to put aside");
        skip(data.path(), "app", "check", true).expect("kept");
        put_aside(data.path(), "app").expect("in the place of the one before");
        let aside = data.path().join(FORGOTTEN).join("app").join(FILE_NAME);
        let aside = std::fs::read_to_string(aside).expect("it is there");
        assert!(aside.contains("check") && !aside.contains("pictures"));
    }

    #[test]
    fn a_file_of_a_later_version_is_left_alone() {
        let data = Folder::new("later");
        let directory = directory(data.path(), "app");
        std::fs::create_dir_all(&directory).expect("a directory");
        let later = r#"{"version": 2}"#;
        std::fs::write(directory.join(FILE_NAME), later).expect("written");
        assert!(skip(data.path(), "app", "check", true).is_err());
        let kept = std::fs::read_to_string(directory.join(FILE_NAME)).expect("read");
        assert_eq!(kept, later);
    }
}
