//! The measure: sentences that were recorded, each with what should have been
//! written, given to the models again whenever something changes. A trial says
//! which model one prefers today; this says whether a change is better, in
//! wrong words.
//!
//! A sentence is two files of a directory, `<name>.wav` and `<name>.txt`. They
//! are made by `gypaete voice keep`, and stay where they are.

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::json;

use crate::engine::Writes;
use crate::record::{RATE, seconds};
use crate::times;

/// A sentence that was recorded.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Sentence {
    pub(crate) name: String,
    pub(crate) voice: Vec<f32>,
    /// What should be written.
    pub(crate) said: String,
}

/// How a model did on all the sentences.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Score {
    /// The words that were said, and those that are wrong, missing or too
    /// many.
    pub(crate) words: usize,
    pub(crate) wrong: usize,
    /// The same for the words to expect: how often they were said, and how
    /// often they were written.
    pub(crate) expected: usize,
    pub(crate) found: usize,
    pub(crate) spoke: f64,
    pub(crate) took: Duration,
}

impl Score {
    pub(crate) fn line(&self, title: &str) -> String {
        let expected = if self.expected == 0 {
            String::new()
        } else {
            format!(
                ", words to expect written {} times of {}",
                self.found, self.expected
            )
        };
        format!(
            "  {title}: {:.1} wrong words in 100{expected}, {:.1} times faster than you\n",
            self.wrong as f64 * 100.0 / self.words.max(1) as f64,
            times(self.spoke, self.took),
        )
    }
}

/// The sentences of a directory, by name.
pub(crate) fn read(directory: &Path) -> Result<Vec<Sentence>, String> {
    let failed =
        |path: &Path, error: &dyn std::fmt::Display| format!("{}: {error}", path.display());
    let mut recorded: Vec<PathBuf> = fs::read_dir(directory)
        .map_err(|error| failed(directory, &error))?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|extension| extension == "wav"))
        .collect();
    recorded.sort();
    let mut sentences = Vec::new();
    for path in recorded {
        let said = path.with_extension("txt");
        let said = fs::read_to_string(&said).map_err(|error| failed(&said, &error))?;
        let bytes = fs::read(&path).map_err(|error| failed(&path, &error))?;
        sentences.push(Sentence {
            name: path
                .file_stem()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            voice: from_wav(&bytes).map_err(|error| failed(&path, &error))?,
            said: said.trim().to_owned(),
        });
    }
    if sentences.is_empty() {
        return Err(format!(
            "{}: no sentence is there. `gypaete voice keep` records some",
            directory.display()
        ));
    }
    Ok(sentences)
}

/// Keeps a sentence in the directory, readable by its user only.
pub(crate) fn keep(directory: &Path, sentence: &Sentence) -> Result<(), String> {
    let write = |extension: &str, bytes: &[u8]| {
        let path = directory.join(format!("{}.{extension}", sentence.name));
        crate::store::write_private(&path, bytes)
            .map_err(|error| format!("{}: {error}", path.display()))
    };
    write("txt", format!("{}\n", sentence.said).as_bytes())?;
    write("wav", &to_wav(&sentence.voice))
}

/// Gives every sentence to a model, and tells what it got wrong. With `json`
/// it writes a line for each, for a script to read, and nothing else.
pub(crate) fn run(
    title: &str,
    writes: &mut dyn Writes,
    sentences: &[Sentence],
    language: Option<&str>,
    expected: &[String],
    json: bool,
    out: &mut dyn Write,
) -> Result<Score, String> {
    let mut score = Score::default();
    for sentence in sentences {
        let written = writes.write(&sentence.voice, language, expected)?;
        let (said, wrote) = (words(&sentence.said), words(&written.text));
        let wrong = distance(&said, &wrote);
        score.words += said.len();
        score.wrong += wrong;
        for word in expected.iter().map(|word| words(word)) {
            let times = count(&said, &word);
            score.expected += times;
            score.found += times.min(count(&wrote, &word));
        }
        score.spoke += seconds(&sentence.voice);
        score.took += written.took;
        let line = if json {
            json!({
                "model": title,
                "name": sentence.name,
                "said": sentence.said,
                "wrote": written.text,
                "words": said.len(),
                "wrong": wrong,
                "spoke_s": seconds(&sentence.voice),
                "took_s": written.took.as_secs_f64(),
            })
            .to_string()
                + "\n"
        } else if wrong > 0 {
            format!(
                "  {}, {wrong} wrong of {}\n     said  {}\n     wrote {}\n\n",
                sentence.name,
                said.len(),
                sentence.said,
                written.text
            )
        } else {
            continue;
        };
        out.write_all(line.as_bytes())
            .map_err(|error| error.to_string())?;
    }
    Ok(score)
}

/// The words of a text as they are compared: without case nor punctuation.
/// An apostrophe and a hyphen part words, so that "l'agent" is two and
/// "pull-request" is "pull request".
pub(crate) fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

/// How many words are to be changed, added or taken out of `wrote` for it to
/// be `said`.
pub(crate) fn distance<T: PartialEq>(said: &[T], wrote: &[T]) -> usize {
    let mut row: Vec<usize> = (0..=wrote.len()).collect();
    for (i, word) in said.iter().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, other) in wrote.iter().enumerate() {
            let changed = corner + usize::from(word != other);
            corner = row[j + 1];
            row[j + 1] = changed.min(row[j] + 1).min(corner + 1);
        }
    }
    row[wrote.len()]
}

/// How many times these words are there, one after the other.
fn count(text: &[String], words: &[String]) -> usize {
    if words.is_empty() {
        return 0;
    }
    text.windows(words.len())
        .filter(|there| *there == words)
        .count()
}

/// The names that are taken in a directory.
pub(crate) fn names(directory: &Path) -> BTreeSet<String> {
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            Some(path.file_stem()?.to_string_lossy().into_owned())
        })
        .collect()
}

fn to_wav(voice: &[f32]) -> Vec<u8> {
    let bytes = (voice.len() * 2) as u32;
    let rate = RATE as u32;
    let mut wav = Vec::with_capacity(44 + voice.len() * 2);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    // Samples as they are, one channel.
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 2).to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&bytes.to_le_bytes());
    for sample in voice {
        let sample = (sample * 32_768.0).clamp(-32_768.0, 32_767.0) as i16;
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    wav
}

/// The samples of a WAV file of 16 bits, one channel and 16 kHz: what
/// [`to_wav`] writes, and what `ffmpeg -ar 16000 -ac 1` makes of any other.
fn from_wav(bytes: &[u8]) -> Result<Vec<f32>, String> {
    const WANTED: &str = "not a WAV file of one channel, 16 kHz and 16 bits";
    let number = |at: usize, size: usize| {
        bytes.get(at..at + size).map(|bytes| {
            bytes
                .iter()
                .rev()
                .fold(0_usize, |number, byte| number << 8 | usize::from(*byte))
        })
    };
    if bytes.get(..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err(WANTED.to_owned());
    }
    let mut at = 12;
    let mut known = false;
    while let (Some(name), Some(size)) = (bytes.get(at..at + 4), number(at + 4, 4)) {
        let body = at + 8;
        if name == b"fmt " {
            let format = (number(body, 2), number(body + 2, 2), number(body + 4, 4));
            known = format == (Some(1), Some(1), Some(RATE)) && number(body + 14, 2) == Some(16);
        } else if name == b"data" {
            if !known {
                break;
            }
            let end = body.saturating_add(size).min(bytes.len());
            return Ok(bytes[body..end]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|sample| f32::from(i16::from_le_bytes(*sample)) / 32_768.0)
                .collect());
        }
        // A part of an odd size is followed by a byte of nothing.
        at = body.saturating_add(size).saturating_add(size % 2);
    }
    Err(WANTED.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Written;

    struct Parrot(&'static str);

    impl Writes for Parrot {
        fn write(&mut self, _: &[f32], _: Option<&str>, _: &[String]) -> Result<Written, String> {
            Ok(Written {
                text: self.0.to_owned(),
                took: Duration::from_millis(500),
            })
        }
    }

    fn sentence(said: &str) -> Sentence {
        Sentence {
            name: "one".to_owned(),
            voice: vec![0.5; RATE * 2],
            said: said.to_owned(),
        }
    }

    #[test]
    fn wrong_words_are_counted_without_case_nor_punctuation() {
        let of = |said, wrote| distance(&words(said), &words(wrote));
        assert_eq!(of("L'agent, lui, commit.", "l’agent lui commit"), 0);
        assert_eq!(of("une pull-request", "une Pull Request !"), 0);
        assert_eq!(of("merge la branche", "merci la branche"), 1);
        assert_eq!(of("merge la branche", "la branche voilà"), 2);
        assert_eq!(of("", "rien du tout"), 3);
    }

    #[test]
    fn a_score_tells_the_wrong_words_and_those_that_were_expected() {
        let expected = ["pull request".to_owned(), "crate".to_owned()];
        let mut out = Vec::new();
        let score = run(
            "x",
            &mut Parrot("ouvre une pull request pour la crête"),
            &[sentence("Ouvre une pull request pour la crate.")],
            Some("fr"),
            &expected,
            false,
            &mut out,
        )
        .expect("measured");
        assert_eq!((score.words, score.wrong), (7, 1));
        assert_eq!((score.expected, score.found), (2, 1));
        let line = score.line("x");
        assert!(line.contains("14.3 wrong words in 100"), "{line}");
        assert!(line.contains("1 times of 2"), "{line}");
        assert!(line.contains("4.0 times faster"), "{line}");
        let out = String::from_utf8(out).expect("words");
        assert!(out.contains("one, 1 wrong of 7"), "{out}");
    }

    #[test]
    fn what_is_kept_is_read_again_and_is_of_its_user_only() {
        use std::os::unix::fs::PermissionsExt as _;
        let directory =
            std::env::temp_dir().join(format!("gypaete-voice-{}-measure", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).expect("create");
        assert!(read(&directory).is_err(), "nothing is there");
        let kept = sentence("Regarde le diff.");
        keep(&directory, &kept).expect("kept");
        assert_eq!(read(&directory), Ok(vec![kept]));
        assert!(names(&directory).contains("one"));
        let mode = fs::metadata(directory.join("one.wav")).expect("there");
        assert_eq!(mode.permissions().mode() & 0o777, 0o600);
        fs::write(directory.join("one.wav"), b"RIFF....WAVEdata").expect("write");
        assert!(read(&directory).is_err(), "not a recording");
        let _ = fs::remove_dir_all(directory);
    }
}
