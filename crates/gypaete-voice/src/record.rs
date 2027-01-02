//! What the microphone of this computer hears, from a program that comes
//! with its sound system: `pw-record` of PipeWire, else `arecord` of ALSA.
//! They open the microphone the user chose in their desktop, which shows
//! that it is open, as for any program.

use std::ffi::OsStr;
use std::io::Read as _;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

/// Samples a second, which is what the models take.
pub(crate) const RATE: usize = 16_000;

/// The longest recording: what is said after is not kept.
pub(crate) const LONGEST: usize = 5 * 60 * RATE;

/// Quieter than this, all along, and nothing was heard.
const SILENCE: f32 = 0.005;

/// How long the program is given to close the microphone by itself, before it
/// is ended: a microphone does not stay open because something hangs.
const PATIENCE: Duration = Duration::from_secs(1);

const PROGRAMS: [(&str, &[&str]); 2] = [
    (
        "pw-record",
        &[
            "--raw",
            "--rate=16000",
            "--channels=1",
            "--format=s16",
            "--media-role=Communication",
            "-",
        ],
    ),
    (
        "arecord",
        &[
            "--quiet",
            "--file-type=raw",
            "--rate=16000",
            "--channels=1",
            "--format=S16_LE",
        ],
    ),
];

/// A microphone that is open, until it is stopped or dropped.
#[derive(Debug)]
pub(crate) struct Recording {
    child: Child,
    heard: Arc<Mutex<Vec<f32>>>,
    /// Hung up on once the program has nothing more to say.
    ended: Receiver<()>,
}

impl Recording {
    /// Opens the microphone, with the first of the programs that `path`, a
    /// list as `PATH` is, has.
    pub(crate) fn start(path: &OsStr) -> Result<Recording, String> {
        Recording::start_told(path, |_| {})
    }

    /// The same, where `told` hears what comes in as it does, from a thread
    /// of its own.
    pub(crate) fn start_told(
        path: &OsStr,
        mut told: impl FnMut(&[f32]) + Send + 'static,
    ) -> Result<Recording, String> {
        let found = PROGRAMS.iter().find_map(|(name, args)| {
            let program = std::env::split_paths(path)
                .map(|directory| directory.join(name))
                .find(|program| program.is_file())?;
            Some((program, *args))
        });
        let (program, args): (PathBuf, _) = found.ok_or(
            "nothing here records: `pw-record`, of PipeWire, or `arecord`, of ALSA, is needed",
        )?;
        let failed = |error| format!("cannot run {}: {error}", program.display());
        let mut child = Command::new(&program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(failed)?;
        let heard = Arc::new(Mutex::new(Vec::new()));
        let (ending, ended) = mpsc::channel::<()>();
        if let Some(mut said) = child.stdout.take() {
            let heard = Arc::clone(&heard);
            thread::spawn(move || {
                let _ending = ending;
                let mut bytes = [0; 4096];
                // A sample is two bytes, and can come in two parts.
                let mut kept = 0;
                while let Ok(read) = said.read(&mut bytes[kept..]) {
                    if read == 0 {
                        break;
                    }
                    let there = kept + read;
                    let whole = there - there % 2;
                    let samples = bytes[..whole].as_chunks::<2>().0.iter();
                    let samples: Vec<f32> = samples
                        .map(|sample| f32::from(i16::from_le_bytes(*sample)) / 32_768.0)
                        .collect();
                    let mut heard = heard.lock().unwrap_or_else(PoisonError::into_inner);
                    let room = LONGEST.saturating_sub(heard.len());
                    heard.extend(samples.iter().take(room));
                    drop(heard);
                    told(&samples);
                    kept = there - whole;
                    bytes[0] = bytes[whole.min(bytes.len() - 1)];
                }
            });
        }
        Ok(Recording {
            child,
            heard,
            ended,
        })
    }

    /// Closes the microphone and gives what it heard.
    pub(crate) fn stop(mut self) -> Result<Vec<f32>, String> {
        let ended = self.child.try_wait().ok().flatten();
        self.close();
        let heard = std::mem::take(&mut *self.heard.lock().unwrap_or_else(PoisonError::into_inner));
        match ended {
            Some(status) if heard.is_empty() => Err(format!(
                "the microphone could not be opened: the program that records ended with {status}"
            )),
            _ => Ok(heard),
        }
    }

    fn close(&mut self) {
        // Asked to end first: it closes the microphone itself.
        if let Some(pid) = rustix::process::Pid::from_raw(self.child.id() as i32)
            && matches!(self.child.try_wait(), Ok(None))
        {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
            let _ = self.ended.recv_timeout(PATIENCE);
            let _ = self.child.kill();
        }
        // What it said last is read, unless something it started holds on.
        let _ = self.ended.recv_timeout(PATIENCE);
        let _ = self.child.wait();
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.close();
    }
}

/// How long that is, in seconds.
pub(crate) fn seconds(heard: &[f32]) -> f64 {
    heard.len() as f64 / RATE as f64
}

/// Whether nothing was said, or the microphone is off.
pub(crate) fn is_silent(heard: &[f32]) -> bool {
    heard.iter().all(|sample| sample.abs() < SILENCE)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;
    use std::time::Instant;

    use super::*;

    /// Held by the tests that write a program and run it: one that is
    /// started while another is being written keeps that one from running.
    pub(crate) static ALONE: Mutex<()> = Mutex::new(());

    /// A directory with a program that stands for one that records. No test
    /// opens a microphone.
    pub(crate) fn with(test: &str, name: &str, script: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("gypaete-voice-{}-{test}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).expect("create");
        let program = directory.join(name);
        fs::write(&program, format!("#!/bin/sh\n{script}\n")).expect("write");
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).expect("run it");
        directory
    }

    fn wait_for(recording: &Recording, samples: usize) {
        let until = Instant::now() + Duration::from_secs(10);
        while recording.heard.lock().expect("heard").len() < samples {
            assert!(Instant::now() < until, "nothing is heard");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn what_is_heard_is_given_when_the_microphone_is_closed() {
        let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        // Half, minus half and silence, cut in the middle of a sample.
        let script = r"trap 'exit 0' TERM
printf '\000\100\000'; sleep 0.1; printf '\300\000\000'
while :; do sleep 0.01; done";
        let path = with("heard", "pw-record", script);
        let recording = Recording::start(path.as_os_str()).expect("it records");
        wait_for(&recording, 3);
        assert_eq!(recording.stop(), Ok(vec![0.5, -0.5, 0.0]));
        let _ = fs::remove_dir_all(path);
    }

    #[test]
    fn a_program_that_does_not_end_when_asked_is_ended() {
        let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        let script = r"trap '' TERM
printf '\000\100'
while :; do sleep 0.01; done";
        let path = with("stubborn", "pw-record", script);
        let recording = Recording::start(path.as_os_str()).expect("it records");
        wait_for(&recording, 1);
        let pid = recording.child.id();
        assert_eq!(recording.stop(), Ok(vec![0.5]));
        let left = PathBuf::from(format!("/proc/{pid}"));
        assert!(!left.exists(), "it still records");
        let _ = fs::remove_dir_all(path);
    }

    #[test]
    fn a_microphone_that_cannot_be_opened_is_said() {
        let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        let path = with("refused", "arecord", "exit 3");
        let mut recording = Recording::start(path.as_os_str()).expect("it starts");
        let _ = recording.child.wait();
        let error = recording.stop().expect_err("nothing was recorded");
        assert!(error.contains("could not be opened"), "{error}");
        let _ = fs::remove_dir_all(path);

        let error = Recording::start(OsStr::new("/nowhere")).expect_err("no program");
        assert!(error.contains("pw-record"), "{error}");
    }

    #[test]
    fn a_microphone_that_is_off_is_told_from_a_voice() {
        assert!(is_silent(&[0.0, 0.001, -0.002]));
        assert!(!is_silent(&[0.0, 0.1, -0.002]));
        assert!((seconds(&vec![0.0; RATE * 2]) - 2.0).abs() < f64::EPSILON);
    }
}
