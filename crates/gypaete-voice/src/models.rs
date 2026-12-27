//! The models that can be downloaded: a list that comes with the program
//! (`models.json`), so that what is downloaded is what was looked at, to the
//! byte. `scripts/voice-models` says when it is late.

use std::sync::LazyLock;

use serde_json::Value;

/// What the list says of a model. Its figures are those of the catalogue of
/// transcribe.cpp, but for the memory.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Model {
    /// What it is called in commands.
    pub(crate) name: String,
    pub(crate) title: String,
    /// What it is the best at, in a sentence.
    pub(crate) best_for: String,
    /// The computer it needs, in a sentence.
    pub(crate) needs: String,
    pub(crate) file: String,
    pub(crate) url: String,
    pub(crate) bytes: u64,
    pub(crate) sha256: String,
    pub(crate) licence: String,
    pub(crate) languages: u64,
    /// Wrong words in a hundred, of sentences read aloud.
    pub(crate) wrong_french: f64,
    pub(crate) wrong_english: f64,
    /// How many seconds of voice the processor of a laptop of 2020 writes in
    /// one.
    pub(crate) speed_processor: f64,
    /// The memory the program took with it, measured with `try`.
    pub(crate) memory_mb: u64,
    /// It can be given words beforehand.
    pub(crate) takes_words: bool,
    /// One of those to compare when none is named.
    pub(crate) compared: bool,
}

static MODELS: LazyLock<Vec<Model>> = LazyLock::new(|| {
    // The list is part of the program: a test reads all of it.
    read(include_str!("../models.json")).unwrap_or_default()
});

/// All of them, the first to consider first.
pub(crate) fn all() -> &'static [Model] {
    &MODELS
}

/// The model of that name.
pub(crate) fn find(name: &str) -> Result<&'static Model, String> {
    all()
        .iter()
        .find(|model| model.name == name)
        .ok_or_else(|| {
            let names: Vec<&str> = all().iter().map(|model| model.name.as_str()).collect();
            format!("no model is called {name}: there are {}", names.join(", "))
        })
}

fn read(text: &str) -> Option<Vec<Model>> {
    let list: Value = serde_json::from_str(text).ok()?;
    list["models"].as_array()?.iter().map(model).collect()
}

fn model(said: &Value) -> Option<Model> {
    let text = |name: &str| said[name].as_str().map(str::to_owned);
    let number = |name: &str| said[name].as_f64();
    let file = text("file")?;
    Some(Model {
        name: text("name")?,
        title: text("title")?,
        best_for: text("best_for")?,
        needs: text("needs")?,
        // At a revision: what is there does not change.
        url: format!(
            "https://huggingface.co/{}/resolve/{}/{file}",
            text("from")?,
            text("revision")?
        ),
        file,
        bytes: said["bytes"].as_u64()?,
        sha256: text("sha256")?,
        licence: text("licence")?,
        languages: said["languages"].as_u64()?,
        wrong_french: number("wrong_french")?,
        wrong_english: number("wrong_english")?,
        speed_processor: number("speed_processor")?,
        memory_mb: said["memory_mb"].as_u64()?,
        takes_words: said["takes_words"].as_bool()?,
        compared: said["compared"].as_bool()?,
    })
}

/// A size as one reads it: 335 MB, 1.4 GB.
pub(crate) fn size(bytes: u64) -> String {
    let megabytes = bytes as f64 / 1e6;
    if megabytes < 1000.0 {
        format!("{megabytes:.0} MB")
    } else {
        format!("{:.1} GB", megabytes / 1000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_of_the_list_is_read_and_can_be_checked() {
        let written = include_str!("../models.json").matches("\"name\"").count();
        assert!(written > 0);
        assert_eq!(all().len(), written, "one of them lacks something");
        for model in all() {
            assert_eq!(model.sha256.len(), 64, "{}", model.name);
            assert!(model.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()));
            assert!(model.url.ends_with(&model.file));
            assert!(!model.file.contains('/'), "{}", model.file);
            assert_eq!(find(&model.name), Ok(model), "names are not shared");
        }
        let compared = all().iter().filter(|model| model.compared).count();
        assert!((2..=3).contains(&compared), "few enough to be compared");
    }

    #[test]
    fn a_name_that_is_not_there_is_answered_with_those_that_are() {
        let error = find("nothing").expect_err("not there");
        assert!(error.contains(&all()[0].name), "{error}");
    }

    #[test]
    fn sizes_are_rounded_as_one_reads_them() {
        assert_eq!(size(334_728_224), "335 MB");
        assert_eq!(size(1_404_711_296), "1.4 GB");
    }
}
