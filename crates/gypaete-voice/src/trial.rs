//! The trial: the user speaks, reads what each model wrote, and says which
//! was right. At the end, which one to keep is theirs to say, with that
//! before their eyes.

use std::io::Write;
use std::time::Duration;

use crate::engine::Writes;
use crate::models::Model;
use crate::record::{is_silent, seconds};
use crate::times;

/// A model that is compared, and how it did.
#[derive(Debug)]
pub(crate) struct Contender<W> {
    pub(crate) model: &'static Model,
    writes: W,
    preferred: usize,
    took: Duration,
}

impl<W> Contender<W> {
    pub(crate) fn new(model: &'static Model, writes: W) -> Self {
        Contender {
            model,
            writes,
            preferred: 0,
            took: Duration::ZERO,
        }
    }
}

/// What the microphone gave.
#[derive(Clone, Debug)]
pub(crate) enum Heard {
    Voice(Vec<f32>),
    /// The terminal was closed meanwhile.
    Nothing,
}

/// Reads a line of the user, `None` once there are no more.
type Line<'a> = &'a mut dyn FnMut() -> Option<String>;

#[derive(Debug)]
pub(crate) struct Trial<W> {
    contenders: Vec<Contender<W>>,
    language: Option<String>,
    words: Vec<String>,
    /// How many times the user spoke, and for how long.
    spoken: usize,
    seconds: f64,
}

impl<W: Writes> Trial<W> {
    pub(crate) fn new(
        contenders: Vec<Contender<W>>,
        language: Option<String>,
        words: Vec<String>,
    ) -> Self {
        Trial {
            contenders,
            language,
            words,
            spoken: 0,
            seconds: 0.0,
        }
    }

    /// Goes on until the user has enough. `listen` opens the microphone, and
    /// closes it when they say so.
    pub(crate) fn run(
        &mut self,
        line: Line<'_>,
        listen: &mut dyn FnMut(Line<'_>) -> Result<Heard, String>,
        out: &mut dyn Write,
    ) -> Result<(), String> {
        loop {
            say(out, "Press Enter to speak, or type q to end: ")?;
            match line() {
                Some(answer) if answer.trim().is_empty() => {}
                _ => break,
            }
            let voice = match listen(line)? {
                Heard::Voice(voice) => voice,
                Heard::Nothing => break,
            };
            if voice.is_empty() || is_silent(&voice) {
                say(
                    out,
                    "  Nothing was heard. Is it the right microphone, and is it on? The\n  \
                     sound settings of your desktop say which one is used.\n\n",
                )?;
                continue;
            }
            self.write(&voice, out)?;
            if self.contenders.len() > 1 && !self.ask(line, out)? {
                break;
            }
        }
        self.sum_up(out)
    }

    fn write(&mut self, voice: &[f32], out: &mut dyn Write) -> Result<(), String> {
        let spoke = seconds(voice);
        self.spoken += 1;
        self.seconds += spoke;
        say(out, &format!("  You spoke for {spoke:.1} s.\n\n"))?;
        for (number, contender) in (1..).zip(&mut self.contenders) {
            let title = &contender.model.title;
            let written = contender
                .writes
                .write(voice, self.language.as_deref(), &self.words);
            let line = match written {
                Ok(written) => {
                    contender.took += written.took;
                    let took = short(written.took);
                    let text = if written.text.is_empty() {
                        "(nothing)"
                    } else {
                        &written.text
                    };
                    format!("  {number}. {title}, in {took}\n     {text}\n\n")
                }
                Err(error) => format!("  {number}. {title} failed: {error}\n\n"),
            };
            say(out, &line)?;
        }
        Ok(())
    }

    /// Asks which was right. `false` once there is nobody to answer.
    fn ask(&mut self, line: Line<'_>, out: &mut dyn Write) -> Result<bool, String> {
        let count = self.contenders.len();
        loop {
            say(
                out,
                &format!(
                    "Which is the best? 1 to {count}, several if they are equal, Enter for none: "
                ),
            )?;
            let Some(answer) = line() else {
                return Ok(false);
            };
            let Some(chosen) = chosen(&answer, count) else {
                continue;
            };
            for number in chosen {
                self.contenders[number].preferred += 1;
            }
            say(out, "\n")?;
            return Ok(true);
        }
    }

    fn sum_up(&self, out: &mut dyn Write) -> Result<(), String> {
        if self.spoken == 0 {
            return say(out, "\nNothing was said.\n");
        }
        let times_spoken = match self.spoken {
            1 => "once".to_owned(),
            many => format!("{many} times"),
        };
        say(
            out,
            &format!(
                "\nYou spoke {times_spoken}, {:.0} s in all.\n",
                self.seconds
            ),
        )?;
        for contender in &self.contenders {
            let speed = times(self.seconds, contender.took);
            let best = if self.contenders.len() > 1 {
                format!("the best {} of {}, ", contender.preferred, self.spoken)
            } else {
                String::new()
            };
            let title = &contender.model.title;
            say(
                out,
                &format!("  {title}: {best}{speed:.0} times faster than you\n"),
            )?;
        }
        Ok(())
    }
}

/// Which of `count` the answer names, from zero; `None` when it names
/// something else.
fn chosen(answer: &str, count: usize) -> Option<Vec<usize>> {
    let mut chosen: Vec<usize> = answer
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|word| !word.is_empty())
        .map(|word| {
            let number: usize = word.parse().ok()?;
            (1..=count).contains(&number).then(|| number - 1)
        })
        .collect::<Option<_>>()?;
    chosen.sort_unstable();
    chosen.dedup();
    Some(chosen)
}

pub(crate) fn is_yes(answer: &str) -> bool {
    matches!(
        answer.trim().to_lowercase().as_str(),
        "y" | "yes" | "o" | "oui"
    )
}

/// A time as one reads it: 0.4 s.
pub(crate) fn short(took: Duration) -> String {
    format!("{:.1} s", took.as_secs_f64())
}

fn say(out: &mut dyn Write, words: &str) -> Result<(), String> {
    out.write_all(words.as_bytes())
        .and_then(|()| out.flush())
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Written;
    use crate::record::RATE;

    /// Writes the same words each time, or fails.
    struct Parrot(Result<&'static str, &'static str>);

    impl Writes for Parrot {
        fn write(
            &mut self,
            voice: &[f32],
            language: Option<&str>,
            words: &[String],
        ) -> Result<Written, String> {
            assert_eq!(voice.len(), RATE * 2);
            assert_eq!(language, Some("fr"));
            assert_eq!(words, ["crate"]);
            Ok(Written {
                text: self.0?.to_owned(),
                took: Duration::from_millis(500),
            })
        }
    }

    /// A trial of two models, in which the user types `lines` and says
    /// `voices`, and what they read.
    fn trial(lines: &[&str], voices: Vec<Vec<f32>>, second: Parrot) -> String {
        let models = crate::models::all();
        let contenders = vec![
            Contender::new(&models[0], Parrot(Ok("une crate"))),
            Contender::new(&models[1], second),
        ];
        let mut lines = lines.iter().map(|line| (*line).to_owned());
        let mut voices = voices.into_iter();
        let mut out = Vec::new();
        Trial::new(contenders, Some("fr".to_owned()), vec!["crate".to_owned()])
            .run(
                &mut || lines.next(),
                &mut |_| Ok(voices.next().map_or(Heard::Nothing, Heard::Voice)),
                &mut out,
            )
            .expect("a trial");
        String::from_utf8(out).expect("words")
    }

    fn voice() -> Vec<f32> {
        vec![0.2; RATE * 2]
    }

    #[test]
    fn what_each_wrote_is_shown_and_the_best_are_counted() {
        let read = trial(
            &["", "1", "", "1 2", "q"],
            vec![voice(), voice()],
            Parrot(Ok("une crête")),
        );
        assert!(
            read.contains("une crate") && read.contains("une crête"),
            "{read}"
        );
        assert!(read.contains("You spoke 2 times, 4 s in all"), "{read}");
        assert!(read.contains("the best 2 of 2, 4 times faster"), "{read}");
        assert!(read.contains("the best 1 of 2"), "{read}");
    }

    #[test]
    fn an_answer_that_names_no_model_is_asked_again() {
        let read = trial(&["", "3", "one", "2", "q"], vec![voice()], Parrot(Ok("x")));
        assert_eq!(read.matches("Which is the best?").count(), 3, "{read}");
        assert_eq!(chosen("2, 1 2", 2), Some(vec![0, 1]));
        assert_eq!(chosen("", 2), Some(Vec::new()), "none of them");
        assert_eq!(chosen("0", 2), None);
    }

    #[test]
    fn a_microphone_that_heard_nothing_is_said_and_not_given_to_the_models() {
        let read = trial(&["", "q"], vec![vec![0.0; RATE]], Parrot(Ok("x")));
        assert!(read.contains("Nothing was heard"), "{read}");
        assert!(read.contains("Nothing was said."), "{read}");
    }

    #[test]
    fn a_model_that_fails_does_not_end_the_trial() {
        let read = trial(&["", "1", "q"], vec![voice()], Parrot(Err("no memory")));
        assert!(read.contains("failed: no memory"), "{read}");
        assert!(read.contains("the best 1 of 1"), "{read}");
    }
}
