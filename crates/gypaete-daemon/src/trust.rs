//! The directories whose files the user trusts (ADR 0070).
//!
//! An agent that is started in its terminal asks its user whether they trust
//! a directory before it takes the settings and the hooks that are in it.
//! Started without its terminal it does not ask, and runs them. So Gypaete
//! asks instead, once for each repository: whoever wrote it can have its
//! agent run what they want.

use std::path::{Path, PathBuf};

use gypaete_proto::{ErrorCode, ErrorReply};
use serde_json::{Value, json};

use crate::files;
use crate::records::check_version;

const FILE_NAME: &str = "trusted.json";
const LOCK_NAME: &str = "trusted.lock";
const FILE_VERSION: u64 = 1;

#[derive(Debug)]
pub(crate) struct Trust {
    data_dir: PathBuf,
}

impl Trust {
    pub(crate) fn new(data_dir: &Path) -> Self {
        Self {
            data_dir: data_dir.to_owned(),
        }
    }

    /// Checks that the user trusts `directory`, which they say now when
    /// `said`. Otherwise the error is the one a client asks them on.
    pub(crate) fn check(&self, directory: &Path, said: bool) -> Result<(), ErrorReply> {
        let directory = directory
            .canonicalize()
            .unwrap_or_else(|_| directory.to_owned());
        let Some(name) = directory.to_str() else {
            return Err(ErrorReply::new(
                ErrorCode::Invalid,
                format!("{} is not valid text", directory.display()),
            ));
        };
        if self.load()?.iter().any(|known| known == name) {
            return Ok(());
        }
        if !said {
            return Err(ErrorReply::new(
                ErrorCode::NotTrusted,
                format!("nobody said that the files of {name} can be trusted"),
            ));
        }
        let _lock = files::lock(&self.data_dir, LOCK_NAME)?;
        let mut known = self.load()?;
        known.push(name.to_owned());
        known.sort_unstable();
        known.dedup();
        let text = format!(
            "{:#}\n",
            json!({"version": FILE_VERSION, "directories": known})
        );
        files::replace(&self.data_dir, FILE_NAME, &text)
    }

    /// A file that cannot be used is an error, and is not written over.
    fn load(&self) -> Result<Vec<String>, ErrorReply> {
        let path = self.data_dir.join(FILE_NAME);
        let Some(text) = files::read(&path)? else {
            return Ok(Vec::new());
        };
        parse(&text).map_err(|reason| {
            ErrorReply::new(
                ErrorCode::Failed,
                format!("{} cannot be used: {reason}", path.display()),
            )
        })
    }
}

fn parse(text: &str) -> Result<Vec<String>, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    check_version(&value, FILE_VERSION)?;
    let directories = value
        .get("directories")
        .and_then(Value::as_array)
        .ok_or("it holds no list of directories")?;
    Ok(directories
        .iter()
        .filter_map(|directory| Some(directory.as_str()?.to_owned()))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_is_trusted_once_the_user_said_so() {
        let data = std::env::temp_dir().join(format!("gypaete-trust-{}", std::process::id()));
        let trust = Trust::new(&data);
        let here = Path::new("/");
        let refused = trust.check(here, false).expect_err("not yet");
        assert_eq!(refused.code, ErrorCode::NotTrusted);
        trust.check(here, true).expect("they said so");
        trust.check(here, false).expect("once is enough");
        // By another name too, and not what is in it.
        trust.check(Path::new("/.."), false).expect("the same one");
        assert!(trust.check(&data, false).is_err());

        std::fs::write(data.join(FILE_NAME), "{}").expect("write");
        let refused = trust.check(here, true).expect_err("not written over");
        assert_eq!(refused.code, ErrorCode::Failed);
        let _ = std::fs::remove_dir_all(&data);
    }
}
