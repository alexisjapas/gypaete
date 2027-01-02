//! The engine that writes what was said, transcribe.cpp, behind the words of
//! this program. Nothing leaves the computer.

use std::path::Path;
use std::time::{Duration, Instant};

use transcribe_cpp::{
    Backend, BackendMask, DeviceType, Feature, Model, ModelOptions, RunOptions, Session,
};

use crate::record::RATE;

/// What a model wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Written {
    pub(crate) text: String,
    pub(crate) took: Duration,
}

/// Something that writes what was said.
pub(crate) trait Writes {
    /// `voice` is one channel of [`crate::record::RATE`] samples a second.
    /// `words` are those to expect, for the models that take some.
    fn write(
        &mut self,
        voice: &[f32],
        language: Option<&str>,
        words: &[String],
    ) -> Result<Written, String>;
}

/// A model in memory.
#[derive(Debug)]
pub(crate) struct Recognizer {
    session: Session,
    takes_words: bool,
    languages: Vec<String>,
    /// What computes: the processor, or a graphics card by its name.
    pub(crate) on: String,
}

impl Recognizer {
    /// Loads the model of that file and makes it ready: a graphics card
    /// prepares itself for several seconds the first time, which would
    /// otherwise be those of the first sentence.
    ///
    /// It runs on a graphics card if there is one with room for it, unless
    /// `processor` says not to. The graphics that are part of a processor
    /// are left alone: they were twice as slow as the rest of it on the one
    /// that was tried.
    pub(crate) fn load(path: &Path, processor: bool) -> Result<Recognizer, String> {
        // What it tells of its inner workings goes nowhere.
        transcribe_cpp::disable_logging();
        // The parts that compute are beside the engine: the ones this
        // computer can run are found once.
        let parts = if processor {
            BackendMask::CPU
        } else {
            BackendMask::ALL
        };
        transcribe_cpp::init_backends_with(None::<&Path>, parts)
            .map_err(|error| error.to_string())?;
        let card = transcribe_cpp::devices()
            .into_iter()
            .any(|device| device.device_type == DeviceType::Gpu);
        if card && !processor {
            // The first of the cards, before any graphics of a processor.
            // Another program can hold its memory, as a local model does:
            // the voice is then written by the processor, more slowly.
            if let Ok(recognizer) = Recognizer::load_on(path, Backend::Auto) {
                return Ok(recognizer);
            }
        }
        Recognizer::load_on(path, Backend::Cpu)
    }

    fn load_on(path: &Path, backend: Backend) -> Result<Recognizer, String> {
        let options = ModelOptions {
            backend,
            ..ModelOptions::default()
        };
        let failed = |error: transcribe_cpp::Error| format!("{}: {error}", path.display());
        let model = Model::load_with(path, &options).map_err(failed)?;
        let on = model
            .device()
            .map_or_else(|_| model.backend(), |device| device.description);
        let mut recognizer = Recognizer {
            takes_words: model.supports(Feature::Vocabulary),
            languages: model.capabilities().map_err(failed)?.languages,
            session: model.session().map_err(failed)?,
            on,
        };
        recognizer.write(&vec![0.0; 5 * RATE], None, &[])?;
        Ok(recognizer)
    }
}

impl Writes for Recognizer {
    fn write(
        &mut self,
        voice: &[f32],
        language: Option<&str>,
        words: &[String],
    ) -> Result<Written, String> {
        let options = RunOptions {
            // One it does not know would be refused: it is left to guess.
            language: language
                .filter(|language| self.languages.iter().any(|known| known == language))
                .map(str::to_owned),
            vocabulary: if self.takes_words {
                words.to_vec()
            } else {
                Vec::new()
            },
            ..RunOptions::default()
        };
        let began = Instant::now();
        let said = self
            .session
            .run(voice, &options)
            .map_err(|error| error.to_string())?;
        Ok(Written {
            text: said.text.trim().to_owned(),
            took: began.elapsed(),
        })
    }
}
