//! Dictating, with `gypaete-voice` (ADR 0069): the models there are, those
//! that are downloaded, and what is said, which that program hears and
//! writes on the computer of the client. Nothing of it goes to a daemon.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use serde_json::{Value, json};

/// A model that writes what is said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceModel {
    /// What it is called in commands.
    pub name: String,
    pub title: String,
    /// What it is the best at, and the computer it needs, in a sentence each.
    pub best_for: String,
    pub needs: String,
    /// What there is to download, and the memory it takes.
    pub bytes: u64,
    pub memory: u64,
    /// It is on this computer.
    pub here: bool,
}

/// The models `program` knows, the first to consider first.
pub fn voice_models(program: &Path) -> Result<Vec<VoiceModel>, String> {
    let said = ask(program, &["list"])?;
    let list: Value = serde_json::from_str(&said).map_err(|error| error.to_string())?;
    let models = list["models"].as_array().into_iter().flatten();
    Ok(models.filter_map(model).collect())
}

fn model(said: &Value) -> Option<VoiceModel> {
    let text = |name: &str| said[name].as_str().map(str::to_owned);
    Some(VoiceModel {
        name: text("name")?,
        title: text("title")?,
        best_for: text("best_for")?,
        needs: text("needs")?,
        bytes: said["bytes"].as_u64()?,
        memory: said["memory_mb"].as_u64()? * 1_000_000,
        here: said["here"].as_bool()?,
    })
}

/// Takes a model away from this computer.
pub fn remove_voice_model(program: &Path, name: &str) -> Result<(), String> {
    ask(program, &["remove", name]).map(|_| ())
}

/// Words that are often heard wrong, and what is written in their place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceCorrection {
    pub wrong: String,
    pub right: String,
}

/// What was learned from what the user corrected, the first one first.
pub fn voice_corrections(program: &Path) -> Result<Vec<VoiceCorrection>, String> {
    let said = ask(program, &["corrections", "--json"])?;
    let list: Value = serde_json::from_str(&said).map_err(|error| error.to_string())?;
    let pairs = list["corrections"].as_array().into_iter().flatten();
    Ok(pairs
        .filter_map(|pair| {
            Some(VoiceCorrection {
                wrong: pair[0].as_str()?.to_owned(),
                right: pair[1].as_str()?.to_owned(),
            })
        })
        .collect())
}

/// Has the program learn from what was dictated and what the user made of it
/// before they sent it. It keeps pairs of words of code, those of the project
/// in `directory` included, and nothing of the rest.
pub fn learn_voice_corrections(
    program: &Path,
    wrote: &str,
    sent: &str,
    directory: Option<&str>,
) -> Result<(), String> {
    let told = json!({ "wrote": wrote, "sent": sent, "directory": directory });
    ask_with(program, &["learn"], &told.to_string()).map(|_| ())
}

/// Forgets a correction, by what was heard wrong, or all of them.
pub fn forget_voice_corrections(program: &Path, wrong: Option<&str>) -> Result<(), String> {
    ask(program, &["forget", wrong.unwrap_or("--all")]).map(|_| ())
}

fn ask(program: &Path, args: &[&str]) -> Result<String, String> {
    ask_with(program, args, "")
}

/// Runs it with something on its input: what was said is not in its
/// arguments, which every program of the computer can read.
fn ask_with(program: &Path, args: &[&str], told: &str) -> Result<String, String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| not_run(program, &error))?;
    if let Some(mut input) = child.stdin.take() {
        // One that ends without reading it says why by itself.
        let _ = input.write_all(told.as_bytes());
    }
    let output = child
        .wait_with_output()
        .map_err(|error| not_run(program, &error))?;
    if !output.status.success() {
        return Err(reason(&String::from_utf8_lossy(&output.stderr)));
    }
    String::from_utf8(output.stdout).map_err(|error| error.to_string())
}

fn not_run(program: &Path, error: &std::io::Error) -> String {
    format!("cannot run {}: {error}", program.display())
}

/// Why it ended, by the last thing it said of it.
fn reason(said: &str) -> String {
    let last = said.lines().rev().find(|line| !line.trim().is_empty());
    let last = last.unwrap_or("it ended without a word");
    last.trim_start_matches("gypaete voice: ").to_owned()
}

/// A program that runs until it is dropped, or ends by itself.
#[derive(Debug)]
struct Runs {
    child: Arc<Mutex<Child>>,
}

impl Runs {
    /// Runs it, and has `heard` take each line it says, from a thread of its
    /// own. `ended` is called last, with why when it failed.
    fn start(
        program: &Path,
        args: &[&str],
        mut heard: impl FnMut(&Value) + Send + 'static,
        ended: impl FnOnce(Result<(), String>) + Send + 'static,
    ) -> Result<(Runs, Option<ChildStdin>), String> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| not_run(program, &error))?;
        let (told, out, errors) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let child = Arc::new(Mutex::new(child));
        let runs = Runs {
            child: Arc::clone(&child),
        };
        // Read apart, so that it is never held up by what nobody reads.
        let why = thread::spawn(move || {
            let mut why = String::new();
            if let Some(mut errors) = errors {
                let _ = errors.read_to_string(&mut why);
            }
            why
        });
        thread::Builder::new()
            .name("gypaete-dictation".to_owned())
            .spawn(move || {
                for line in out.into_iter().flat_map(|out| BufReader::new(out).lines()) {
                    let Ok(line) = line else { break };
                    if let Ok(said) = serde_json::from_str(&line) {
                        heard(&said);
                    }
                }
                let why = why.join().unwrap_or_default();
                // It said all it had to: it is ending, if it did not.
                let status = child.lock().unwrap_or_else(PoisonError::into_inner).wait();
                ended(match status {
                    Ok(status) if status.success() => Ok(()),
                    _ => Err(reason(&why)),
                });
            })
            .map_err(|error| error.to_string())?;
        Ok((runs, told))
    }

    fn end(&self) {
        // Held only by whoever waits for it once its output is closed.
        if let Ok(mut child) = self.child.try_lock() {
            let _ = child.kill();
        }
    }
}

/// A model that is being downloaded. Dropped before the end, the download
/// stops, and what is there is kept for the next one.
#[derive(Debug)]
pub struct VoiceDownload(Runs);

/// What becomes of a download.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadNews {
    /// How many bytes are there.
    There(u64),
    /// It is over, with why if it failed.
    Over(Result<(), String>),
}

impl VoiceDownload {
    /// Downloads the model called `name`. `told` hears what becomes of it,
    /// from a thread of its own.
    pub fn start(
        program: &Path,
        name: &str,
        told: impl Fn(DownloadNews) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let told = Arc::new(told);
        let over = Arc::clone(&told);
        let heard = move |said: &Value| {
            if let Some(there) = said["there"].as_u64() {
                told(DownloadNews::There(there));
            }
        };
        let ended = move |ended| over(DownloadNews::Over(ended));
        let (runs, _) = Runs::start(program, &["fetch", name], heard, ended)?;
        Ok(Self(runs))
    }
}

impl Drop for VoiceDownload {
    fn drop(&mut self) {
        self.0.end();
    }
}

/// What one says is written by a model that stays in memory for a while.
/// Dropped, the microphone is closed.
#[derive(Debug)]
pub struct Dictation {
    /// It closes the microphone and ends once this is closed.
    told: ChildStdin,
    _runs: Runs,
}

/// What comes of what is said. Each time one speaks has a number, given to
/// [`Dictation::listen`].
#[derive(Clone, Debug, PartialEq)]
pub enum DictationNews {
    /// The microphone is open.
    Listening(u64),
    /// How loud the voice is, from 0 to 1.
    Loud(u64, f32),
    /// The microphone is closed, by itself when it was open for too long:
    /// what it heard is being written.
    Writing(u64),
    /// What was said.
    Wrote(u64, String),
    /// Nothing was heard.
    Nothing(u64),
    /// It could not be done, and why.
    Failed(u64, String),
    /// The program is gone, with why if it failed. It ends by itself when
    /// nothing was said for a while.
    Over(Result<(), String>),
}

impl DictationNews {
    fn read(said: &Value) -> Option<Self> {
        let number = |name: &str| said[name].as_u64();
        let of = number("of");
        if let Some(loud) = said["loud"].as_f64() {
            return Some(Self::Loud(of?, loud as f32));
        }
        if let Some(text) = said["wrote"].as_str() {
            return Some(Self::Wrote(of?, text.to_owned()));
        }
        if let Some(why) = said["failed"].as_str() {
            return Some(Self::Failed(of?, why.to_owned()));
        }
        let listening = number("listening").map(Self::Listening);
        listening
            .or_else(|| number("writing").map(Self::Writing))
            .or_else(|| number("nothing").map(Self::Nothing))
    }
}

impl Dictation {
    /// Starts the program with a model, which it loads, and the language one
    /// speaks: `any` for it to be found. `told` hears what comes of what is
    /// said, from a thread of its own.
    pub fn start(
        program: &Path,
        model: &str,
        language: &str,
        told: impl Fn(DictationNews) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let told = Arc::new(told);
        let over = Arc::clone(&told);
        let (runs, input) = Runs::start(
            program,
            &["serve", model, "--language", language],
            move |said| {
                if let Some(news) = DictationNews::read(said) {
                    told(news);
                }
            },
            move |ended| over(DictationNews::Over(ended)),
        )?;
        let input = input.ok_or("the program that writes cannot be told anything")?;
        Ok(Self {
            told: input,
            _runs: runs,
        })
    }

    /// Opens the microphone.
    pub fn listen(&mut self, number: u64) -> Result<(), String> {
        self.tell("listen", number)
    }

    /// Closes it, and has what was said written.
    pub fn write(&mut self, number: u64) -> Result<(), String> {
        self.tell("write", number)
    }

    /// Closes it, and forgets what was said.
    pub fn forget(&mut self, number: u64) -> Result<(), String> {
        self.tell("forget", number)
    }

    fn tell(&mut self, what: &str, number: u64) -> Result<(), String> {
        writeln!(self.told, "{what} {number}")
            .and_then(|()| self.told.flush())
            .map_err(|error| format!("the program that writes is gone: {error}"))
    }
}

/// The language of a desktop, as a model is told it, from its variable
/// `LANG`: fr_FR.UTF-8 is `fr`, and C says nothing.
pub fn language_of(lang: &str) -> Option<&str> {
    lang.split(['_', '.', '@'])
        .next()
        .filter(|code| code.len() == 2)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::PathBuf;
    use std::sync::mpsc::{self, Receiver};
    use std::time::Duration;

    use super::*;

    /// Held while a program is written and run: one that is started while
    /// another is being written keeps that one from running.
    static ALONE: Mutex<()> = Mutex::new(());

    /// A program that stands for `gypaete-voice`, in a directory of its own.
    fn program(test: &str, script: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("gypaete-dictation-{}-{test}", std::process::id()));
        fs::create_dir_all(&directory).expect("create");
        let program = directory.join("gypaete-voice");
        fs::write(&program, format!("#!/bin/sh\n{script}\n")).expect("write");
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).expect("run it");
        program
    }

    fn clean(program: &Path) {
        let _ = program.parent().map(fs::remove_dir_all);
    }

    fn next<T>(news: &Receiver<T>) -> T {
        news.recv_timeout(Duration::from_secs(20)).expect("news")
    }

    #[test]
    fn the_models_are_listed_and_a_refusal_is_said() {
        let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        let script = r#"case $1 in
list) echo '{"models": [{"name": "small", "title": "Small", "best_for": "Speed.",
  "needs": "Little.", "bytes": 12, "memory_mb": 3, "here": true}, {"name": "odd"}]}';;
*) echo "gypaete voice: no model is called $2" >&2; exit 1;;
esac"#;
        let program = program("list", script);
        let models = voice_models(&program).expect("a list");
        assert_eq!(models.len(), 1, "one that is not understood is left out");
        assert_eq!(
            (models[0].name.as_str(), models[0].memory),
            ("small", 3_000_000)
        );
        assert!(models[0].here);
        let refused = remove_voice_model(&program, "large");
        assert_eq!(refused, Err("no model is called large".to_owned()));
        clean(&program);
        assert!(voice_models(&program).is_err_and(|why| why.contains("cannot run")));
    }

    #[test]
    fn corrections_are_learned_listed_and_forgotten() {
        let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        let script = r#"here=${0%/*}
case $1 in
learn) cat > "$here/learned";;
corrections) echo '{"corrections": [["or tri", "worktree"], ["odd"]]}';;
forget) echo "$2" >> "$here/forgotten";;
esac"#;
        let program = program("corrections", script);
        let of = |name: &str| fs::read_to_string(program.with_file_name(name)).expect("told");
        learn_voice_corrections(&program, "un or tri", "un worktree", Some("/p")).expect("told");
        let told: Value = serde_json::from_str(&of("learned")).expect("an object");
        let expected = json!({"wrote": "un or tri", "sent": "un worktree", "directory": "/p"});
        assert_eq!(told, expected);
        let pair = VoiceCorrection {
            wrong: "or tri".to_owned(),
            right: "worktree".to_owned(),
        };
        assert_eq!(voice_corrections(&program), Ok(vec![pair]));
        forget_voice_corrections(&program, Some("or tri")).expect("forgotten");
        forget_voice_corrections(&program, None).expect("forgotten");
        assert_eq!(of("forgotten"), "or tri\n--all\n");
        clean(&program);
    }

    #[test]
    fn what_is_dictated_is_heard_of_until_the_program_ends() {
        let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        let script = r#"while read -r what number; do case $what in
listen) echo "{\"listening\":$number}"; echo "{\"loud\":0.5,\"of\":$number}";;
write) echo "{\"writing\":$number}"; echo "{\"wrote\":\"$2 $4\",\"of\":$number}";;
forget) echo "no memory" >&2; exit 1;;
esac; done"#;
        let program = program("dictation", script);
        let (say, news) = mpsc::channel();
        let told = move |said| {
            let _ = say.send(said);
        };
        let mut dictation = Dictation::start(&program, "small", "fr", told).expect("it starts");
        dictation.listen(7).expect("told");
        assert_eq!(next(&news), DictationNews::Listening(7));
        assert_eq!(next(&news), DictationNews::Loud(7, 0.5));
        dictation.write(7).expect("told");
        assert_eq!(next(&news), DictationNews::Writing(7));
        assert_eq!(next(&news), DictationNews::Wrote(7, "small fr".to_owned()));
        dictation.forget(8).expect("told");
        assert_eq!(
            next(&news),
            DictationNews::Over(Err("no memory".to_owned()))
        );
        assert!(dictation.listen(9).is_err(), "nobody is there");

        // It ends with whoever started it.
        let (say, news) = mpsc::channel();
        let told = move |said| {
            let _ = say.send(said);
        };
        drop(Dictation::start(&program, "small", "any", told).expect("it starts"));
        assert_eq!(next(&news), DictationNews::Over(Ok(())));
        clean(&program);
    }

    #[test]
    fn a_download_is_followed_and_stopped() {
        let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        let script = r#"echo '{"there":5}'; [ "$2" = long ] && exec sleep 60; exit 0"#;
        let program = program("download", script);
        for (name, ends_well) in [("short", true), ("long", false)] {
            let (say, news) = mpsc::channel();
            let told = move |said| {
                let _ = say.send(said);
            };
            let download = VoiceDownload::start(&program, name, told).expect("it starts");
            assert_eq!(next(&news), DownloadNews::There(5));
            if !ends_well {
                drop(download);
            }
            let DownloadNews::Over(over) = next(&news) else {
                panic!("it is over");
            };
            assert_eq!(over.is_ok(), ends_well);
        }
        clean(&program);
    }

    #[test]
    fn the_language_of_a_desktop_is_read() {
        assert_eq!(language_of("fr_FR.UTF-8"), Some("fr"));
        assert_eq!(language_of("de@euro"), Some("de"));
        for none in ["", "C", "C.UTF-8", "POSIX"] {
            assert_eq!(language_of(none), None, "{none}");
        }
    }
}
