//! What the window runs (ADR 0069): the list of the models, a download, and
//! a program that stays with a model in memory, and that opens the
//! microphone when it is told to. It says what comes of it on its output,
//! one object of JSON on each line; `gypaete_client::voice` reads them.
//!
//! The microphone is closed as soon as the window goes away: what it is told
//! comes on its input, which ends with the window.

use std::ffi::{OsStr, OsString};
use std::io::{BufRead, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use crate::corrections::{Corrections, Pair, put_right};
use crate::engine::{Writes, Written};
use crate::models::{self, Model};
use crate::record::{LONGEST, RATE, Recording, is_silent, seconds};
use crate::store::Store;

/// How long a model stays in memory once nothing is said any more: it takes
/// from half a gigabyte to two.
const KEPT: Duration = Duration::from_secs(10 * 60);

/// How often how loud the voice is is said: enough for it to be seen.
const LOUDNESS: usize = RATE / 10;

/// The list, with what is on this computer.
pub(crate) fn list(store: &Store) -> Value {
    let models = models::all().iter().map(|model| {
        json!({
            "name": model.name,
            "title": model.title,
            "best_for": model.best_for,
            "needs": model.needs,
            "bytes": model.bytes,
            "memory_mb": model.memory_mb,
            "here": store.path(model).is_some(),
        })
    });
    json!({ "models": models.collect::<Vec<_>>() })
}

/// Pairs of words, under a name.
pub(crate) fn pairs(name: &str, pairs: &[Pair]) -> Value {
    let pairs = pairs.iter().map(|pair| json!([pair.wrong, pair.right]));
    json!({ name: pairs.collect::<Vec<_>>() })
}

/// Downloads a model, and says how far it is at each hundredth.
pub(crate) fn fetch(store: &Store, model: &Model, out: &mut dyn Write) -> Result<(), String> {
    let mut last = None;
    store.download(model, &mut |there| {
        let percent = there * 100 / model.bytes;
        if last != Some(percent) {
            last = Some(percent);
            // Whoever asked for it is gone when it cannot be told. What is
            // there is kept.
            if say(out, &json!({ "there": there })).is_err() {
                std::process::exit(1);
            }
        }
    })
}

/// What a recording is called by whoever asked for it.
type Number = u64;

/// What happens to the program.
enum Event {
    /// What it is told, `None` once the window is gone.
    Told(Option<String>),
    /// The model is in memory, or why it is not.
    Ready(Result<(), String>),
    /// How loud the voice is, from 0 to 1.
    Loud(Number, f32),
    /// The microphone was open for as long as it can be.
    Full(Number),
    Wrote(Number, Result<Written, String>),
}

/// What is given to the thread the model is in.
type ToWrite = (Number, Vec<f32>);

pub(crate) struct Serves {
    /// Where the programs that record are looked for.
    pub(crate) path: OsString,
    pub(crate) language: Option<String>,
    pub(crate) words: Vec<String>,
    /// What is put right once it is written.
    pub(crate) corrections: Corrections,
}

impl Serves {
    /// Does what it is told until the window is gone, or nothing was asked
    /// for a while. The model is loaded meanwhile: one can speak at once.
    pub(crate) fn run<W: Writes>(
        self,
        load: impl FnOnce() -> Result<W, String> + Send + 'static,
        told: impl BufRead + Send + 'static,
        out: &mut dyn Write,
    ) -> Result<(), String> {
        let (events, happens) = mpsc::channel();
        let (voices, to_write) = mpsc::channel();
        let hears = events.clone();
        thread::spawn(move || {
            for line in told.lines().map_while(Result::ok) {
                if hears.send(Event::Told(Some(line))).is_err() {
                    return;
                }
            }
            let _ = hears.send(Event::Told(None));
        });
        let writes = events.clone();
        let (language, words) = (self.language, self.words);
        let corrections = self.corrections;
        let model = thread::spawn(move || {
            write_all(
                load,
                &to_write,
                &writes,
                language.as_deref(),
                &words,
                &corrections,
            );
        });
        let ended = serve(&self.path, &events, &happens, &voices, out);
        // The model is let go of before the program ends: what a graphics
        // card runs under it does not bear to be left there.
        drop(voices);
        let _ = model.join();
        ended
    }
}

/// Loads the model and writes one voice after the other.
fn write_all<W: Writes>(
    load: impl FnOnce() -> Result<W, String>,
    voices: &Receiver<ToWrite>,
    events: &Sender<Event>,
    language: Option<&str>,
    words: &[String],
    corrections: &Corrections,
) {
    let mut model = match load() {
        Ok(model) => model,
        Err(error) => {
            let _ = events.send(Event::Ready(Err(error)));
            return;
        }
    };
    if events.send(Event::Ready(Ok(()))).is_err() {
        return;
    }
    for (number, voice) in voices {
        // Read each time: the user may have corrected something since.
        let written = model.write(&voice, language, words).map(|mut written| {
            written.text = put_right(&written.text, &corrections.all());
            written
        });
        if events.send(Event::Wrote(number, written)).is_err() {
            return;
        }
    }
}

fn serve(
    path: &OsStr,
    events: &Sender<Event>,
    happens: &Receiver<Event>,
    voices: &Sender<ToWrite>,
    out: &mut dyn Write,
) -> Result<(), String> {
    let mut open: Option<(Number, Recording)> = None;
    let mut being_written = 0;
    let mut ready = false;
    loop {
        let busy = open.is_some() || being_written > 0 || !ready;
        let event = if busy {
            happens.recv().map_err(|error| error.to_string())?
        } else {
            match happens.recv_timeout(KEPT) {
                Ok(event) => event,
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return Ok(()),
            }
        };
        match event {
            Event::Told(None) => return Ok(()),
            Event::Told(Some(line)) => match read(&line) {
                Some(Asked::Listen(number)) => {
                    // The one before is closed first.
                    drop(open.take());
                    match listen(path, number, events) {
                        Ok(recording) => {
                            open = Some((number, recording));
                            say(out, &json!({ "listening": number }))?;
                        }
                        Err(error) => failed(out, number, &error)?,
                    }
                }
                Some(Asked::Write(number)) => {
                    if let Some((_, recording)) = open.take_if(|(open, _)| *open == number) {
                        being_written += hand_over(number, recording, voices, out)?;
                    }
                }
                Some(Asked::Forget(number)) => {
                    drop(open.take_if(|(open, _)| *open == number));
                }
                None => return Err(format!("it was told something it does not know: {line}")),
            },
            Event::Ready(Ok(())) => {
                ready = true;
                say(out, &json!({ "ready": true }))?;
            }
            // Nothing can be written: the program is of no use.
            Event::Ready(Err(error)) => return Err(error),
            Event::Loud(number, loud) => {
                if open.as_ref().is_some_and(|(open, _)| *open == number) {
                    say(out, &json!({ "loud": loud, "of": number }))?;
                }
            }
            Event::Full(number) => {
                if let Some((_, recording)) = open.take_if(|(open, _)| *open == number) {
                    say(out, &json!({ "full": number }))?;
                    being_written += hand_over(number, recording, voices, out)?;
                }
            }
            Event::Wrote(number, written) => {
                being_written -= 1;
                match written {
                    Ok(written) => say(out, &json!({ "wrote": written.text, "of": number }))?,
                    Err(error) => failed(out, number, &error)?,
                }
            }
        }
    }
}

/// What it can be told.
#[derive(Debug, PartialEq, Eq)]
enum Asked {
    /// Open the microphone.
    Listen(Number),
    /// Close it, and write what it heard.
    Write(Number),
    /// Close it, and forget what it heard.
    Forget(Number),
}

fn read(line: &str) -> Option<Asked> {
    let (word, number) = line.split_once(' ')?;
    let number = number.parse().ok()?;
    match word {
        "listen" => Some(Asked::Listen(number)),
        "write" => Some(Asked::Write(number)),
        "forget" => Some(Asked::Forget(number)),
        _ => None,
    }
}

fn listen(path: &OsStr, number: Number, events: &Sender<Event>) -> Result<Recording, String> {
    let events = events.clone();
    let (mut heard, mut since, mut loudest) = (0, 0, 0_f32);
    Recording::start_told(path, move |samples| {
        heard += samples.len();
        since += samples.len();
        loudest = samples
            .iter()
            .fold(loudest, |loudest, one| loudest.max(one.abs()));
        if since >= LOUDNESS {
            let _ = events.send(Event::Loud(number, loudest.min(1.0)));
            (since, loudest) = (0, 0.0);
        }
        if heard >= LONGEST {
            let _ = events.send(Event::Full(number));
        }
    })
}

/// Closes the microphone and has what it heard written. Gives how many
/// voices were handed over: none when nothing was heard.
fn hand_over(
    number: Number,
    recording: Recording,
    voices: &Sender<ToWrite>,
    out: &mut dyn Write,
) -> Result<usize, String> {
    let voice = match recording.stop() {
        Ok(voice) => voice,
        Err(error) => {
            failed(out, number, &error)?;
            return Ok(0);
        }
    };
    if voice.is_empty() || is_silent(&voice) {
        say(out, &json!({ "nothing": number }))?;
        return Ok(0);
    }
    say(
        out,
        &json!({ "writing": number, "seconds": seconds(&voice) }),
    )?;
    // The thread of the model only ends after it said why.
    Ok(usize::from(voices.send((number, voice)).is_ok()))
}

fn failed(out: &mut dyn Write, number: Number, error: &str) -> Result<(), String> {
    say(out, &json!({ "failed": error, "of": number }))
}

fn say(out: &mut dyn Write, said: &Value) -> Result<(), String> {
    writeln!(out, "{said}")
        .and_then(|()| out.flush())
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{BufReader, Read as _};
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;

    use super::*;
    use crate::record::tests::{ALONE, with};

    /// Writes how long the voice was, and what it was told.
    struct Counts;

    impl Writes for Counts {
        fn write(
            &mut self,
            voice: &[f32],
            language: Option<&str>,
            words: &[String],
        ) -> Result<Written, String> {
            assert!(!voice.is_empty());
            Ok(Written {
                text: format!("{} {}", language.unwrap_or("any"), words.join(" ")),
                took: Duration::ZERO,
            })
        }
    }

    /// The program, with the window at the other end.
    struct Window {
        to: UnixStream,
        from: BufReader<UnixStream>,
        ends: thread::JoinHandle<Result<(), String>>,
    }

    impl Window {
        fn open(
            path: PathBuf,
            load: impl FnOnce() -> Result<Counts, String> + Send + 'static,
        ) -> Window {
            let (to, told) = UnixStream::pair().expect("a pair");
            let (mut out, from) = UnixStream::pair().expect("a pair");
            let patience = Some(Duration::from_secs(20));
            from.set_read_timeout(patience).expect("a limit");
            let corrections = Corrections::new(&path);
            let serves = Serves {
                path: path.into(),
                language: Some("fr".to_owned()),
                words: vec!["crate".to_owned()],
                corrections,
            };
            Window {
                to,
                from: BufReader::new(from),
                ends: thread::spawn(move || serves.run(load, BufReader::new(told), &mut out)),
            }
        }

        fn tell(&mut self, words: &str) {
            writeln!(self.to, "{words}").expect("told");
        }

        /// The next thing it says that has `name`.
        fn hears(&mut self, name: &str) -> Value {
            loop {
                let mut line = String::new();
                let read = self.from.read_line(&mut line).expect("a line");
                assert!(read > 0, "it ended before it said {name}");
                let said: Value = serde_json::from_str(&line).expect("JSON");
                if said.get(name).is_some() {
                    return said;
                }
            }
        }

        fn close(mut self) -> (Result<(), String>, String) {
            self.to.shutdown(std::net::Shutdown::Both).expect("closed");
            let ended = self.ends.join().expect("it ends");
            let mut rest = String::new();
            self.from.read_to_string(&mut rest).expect("the rest");
            (ended, rest)
        }
    }

    /// Speaks for as long as it is not asked to end.
    const SPEAKS: &str = r"trap 'exit 0' TERM
while :; do printf '\000\100%.0s' 1 2 3 4 5 6 7 8; head -c 3200 /dev/zero; sleep 0.01; done";

    #[test]
    fn what_is_said_is_written_when_it_is_asked() {
        let _alone = ALONE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let path = with("serve", "pw-record", SPEAKS);
        let mut window = Window::open(path.clone(), || Ok(Counts));
        window.tell("listen 1");
        assert_eq!(window.hears("listening")["listening"], 1);
        assert_eq!(window.hears("loud")["loud"], 0.5);
        window.tell("write 1");
        assert_eq!(window.hears("writing")["writing"], 1);
        let wrote = window.hears("wrote");
        assert_eq!(wrote["wrote"], "fr crate");
        assert_eq!(wrote["of"], 1);

        // What is forgotten is never written, and the next one is.
        window.tell("listen 2");
        window.hears("listening");
        window.tell("forget 2");
        window.tell("write 2");
        window.tell("listen 3");
        window.hears("loud");
        window.tell("write 3");
        assert_eq!(window.hears("wrote")["of"], 3);
        let (ended, _) = window.close();
        assert_eq!(ended, Ok(()));
        let _ = fs::remove_dir_all(path);
    }

    #[test]
    fn the_microphone_is_closed_when_the_window_goes_away() {
        let _alone = ALONE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let script = format!("echo $$ > \"${{0%/*}}/pid\"\n{SPEAKS}");
        let path = with("gone", "pw-record", &script);
        let mut window = Window::open(path.clone(), || Ok(Counts));
        window.tell("listen 1");
        window.hears("loud");
        let pid = fs::read_to_string(path.join("pid")).expect("it runs");
        assert_eq!(window.close().0, Ok(()));
        let left = PathBuf::from(format!("/proc/{}", pid.trim()));
        assert!(!left.exists(), "it still records");
        let _ = fs::remove_dir_all(path);
    }

    #[test]
    fn what_cannot_be_done_is_said() {
        let _alone = ALONE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let path = with("silent", "pw-record", "head -c 64000 /dev/zero; sleep 5");
        let mut window = Window::open(path.clone(), || Ok(Counts));
        window.tell("listen 1");
        window.hears("loud");
        window.tell("write 1");
        assert_eq!(window.hears("nothing")["nothing"], 1);
        assert_eq!(window.close().0, Ok(()));
        let _ = fs::remove_dir_all(path);

        let mut window = Window::open("/nowhere".into(), || Ok(Counts));
        window.tell("listen 4");
        let failed = window.hears("failed");
        assert_eq!(failed["of"], 4);
        assert!(
            failed["failed"]
                .as_str()
                .is_some_and(|why| why.contains("pw-record"))
        );
        assert_eq!(window.close().0, Ok(()));

        // A model that cannot be loaded ends it, and it says why.
        let window = Window::open("/nowhere".into(), || Err("no memory".to_owned()));
        assert_eq!(
            window.ends.join().expect("it ends"),
            Err("no memory".to_owned())
        );
    }

    #[test]
    fn what_it_is_told_is_read() {
        assert_eq!(read("listen 12"), Some(Asked::Listen(12)));
        assert_eq!(read("write 1"), Some(Asked::Write(1)));
        assert_eq!(read("forget 1"), Some(Asked::Forget(1)));
        for other in ["", "listen", "listen x", "open 1"] {
            assert_eq!(read(other), None, "{other}");
        }
    }
}
