//! `gypaete-voice`: writes what is said, on the computer it is said on (ADR
//! 0069).
//!
//! The only program of Gypaete with an engine that recognizes speech, and
//! the only one that opens a microphone: when its user presses Enter in its
//! terminal, or dictates in the window, and until they say that they are
//! done. What it hears stays in memory, for as long as it takes to write it.
//! It is what `gypaete voice` runs, and what the window does.

mod engine;
mod models;
mod record;
mod serve;
mod store;
mod trial;

use std::ffi::OsString;
use std::io::{self, BufRead as _, IsTerminal as _, Write as _};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use gypaete_proto::local::data_dir_from_env;

use crate::engine::Recognizer;
use crate::models::{Model, size};
use crate::record::Recording;
use crate::serve::Serves;
use crate::store::Store;
use crate::trial::{Contender, Heard, Trial};

const USAGE: &str = "\
Usage: gypaete voice <command>

Writes what is said, on this computer: the voice is not kept, and is sent
nowhere.

  models                    List the models that can be downloaded, what each
                            is the best at and the computer it needs
  download <model>...       Download models, from huggingface.co
  remove <model>...         Take models away from this computer
  try [options] [<model>...]
                            Speak, and compare what models write: those
                            named, else those that are on this computer

Options of try:
  --language <code>         The language you speak, such as fr; the one of
                            your desktop by default, any for `any`
  --words <word,word...>    Words to expect, for the models that take some
  --processor               Leave the graphics card alone";

/// The words of code to expect when none are given.
const WORDS: &str = "Gypaete,Claude Code,Codex,worktree,commit,merge,crate,daemon,branch,diff,\
                     pull request,refactor,Rust,Nix";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let store = Store::new(&data_dir_from_env());
    let result = match words.as_slice() {
        ["models"] => {
            // Whoever reads the start only, as `head` does, closes it.
            let _ = io::stdout().write_all(list(&store).as_bytes());
            Ok(())
        }
        ["download", names @ ..] if !names.is_empty() => {
            named(names).and_then(|models| download(&store, &models))
        }
        ["remove", names @ ..] if !names.is_empty() => {
            named(names).and_then(|models| remove(&store, &models))
        }
        // What the window asks: it is not for a terminal, nor in the usage.
        ["list"] => {
            println!("{}", serve::list(&store));
            Ok(())
        }
        ["fetch", name] => {
            models::find(name).and_then(|model| serve::fetch(&store, model, &mut io::stdout()))
        }
        ["serve", rest @ ..] => Asked::read(rest, std::env::var("LANG").ok().as_deref())
            .and_then(|asked| serve_the_window(&store, asked)),
        ["try", rest @ ..] => Asked::read(rest, std::env::var("LANG").ok().as_deref())
            .and_then(|asked| try_models(&store, &asked)),
        [] | ["help" | "-h" | "--help"] => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(format!("unknown command\n\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("gypaete voice: {error}");
            ExitCode::FAILURE
        }
    }
}

fn named(names: &[&str]) -> Result<Vec<&'static Model>, String> {
    names.iter().map(|name| models::find(name)).collect()
}

/// The list, as it is read.
fn list(store: &Store) -> String {
    let mut list = "The models that write what you say. All run on this computer.\n\n".to_owned();
    for model in models::all() {
        let here = if store.path(model).is_some() {
            "  [on this computer]"
        } else {
            ""
        };
        list.push_str(&format!(
            "{name}  ({title}){here}\n    \
             {best_for}\n    \
             {needs}\n    \
             {size} to download, {memory} of memory. {languages} languages. {licence}.\n    \
             Wrong words in 100: {french} in French, {english} in English.\n    \
             Speed: {processor} times the voice, without a graphics card.\n\n",
            name = model.name,
            title = model.title,
            best_for = model.best_for,
            needs = model.needs,
            size = size(model.bytes),
            memory = size(model.memory_mb * 1_000_000),
            languages = model.languages,
            licence = model.licence,
            french = model.wrong_french,
            english = model.wrong_english,
            processor = model.speed_processor,
        ));
    }
    list.push_str(
        "The wrong words are those of sentences read aloud: words of code in the\n\
         middle of French are harder for all. The speeds are those of a laptop of\n\
         2020 (Ryzen 7 PRO 4750U). Both were measured by the authors of\n\
         transcribe.cpp. `gypaete voice try` tells what they do with your voice.\n",
    );
    list
}

fn download(store: &Store, models: &[&Model]) -> Result<(), String> {
    for model in models {
        if store.path(model).is_some() {
            println!("{} is on this computer already.", model.title);
            continue;
        }
        let shown = io::stdout().is_terminal();
        let mut last = None;
        store.download(model, &mut |there| {
            let percent = there * 100 / model.bytes;
            if shown && last != Some(percent) {
                last = Some(percent);
                print!("\r{}: {percent}% of {}  ", model.title, size(model.bytes));
                let _ = io::stdout().flush();
            }
        })?;
        if shown {
            println!();
        }
        println!(
            "{} is on this computer, and is the one of the list.",
            model.title
        );
    }
    Ok(())
}

fn remove(store: &Store, models: &[&Model]) -> Result<(), String> {
    for model in models {
        let was = store
            .remove(model)
            .map_err(|error| format!("{}: {error}", model.title))?;
        let what = if was { "was removed" } else { "was not there" };
        println!("{} {what}.", model.title);
    }
    Ok(())
}

/// What `try` was asked.
#[derive(Debug, PartialEq, Eq)]
struct Asked {
    models: Vec<String>,
    language: Option<String>,
    words: Vec<String>,
    processor: bool,
}

impl Asked {
    /// `lang` is the variable `LANG` of the user.
    fn read(args: &[&str], lang: Option<&str>) -> Result<Asked, String> {
        let list = |words: &str| {
            let words = words.split(',').map(str::trim);
            words
                .filter(|word| !word.is_empty())
                .map(str::to_owned)
                .collect()
        };
        let mut asked = Asked {
            models: Vec::new(),
            // fr_FR.UTF-8 is French, and C or POSIX says nothing.
            language: lang
                .and_then(|lang| lang.split(['_', '.', '@']).next())
                .filter(|code| code.len() == 2)
                .map(str::to_owned),
            words: list(WORDS),
            processor: false,
        };
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let mut value = || {
                args.next()
                    .ok_or_else(|| format!("{arg} expects something after it"))
            };
            match *arg {
                "--language" => {
                    let code = value()?;
                    asked.language = (*code != "any").then(|| (*code).to_owned());
                }
                "--words" => asked.words = list(value()?),
                "--processor" => asked.processor = true,
                option if option.starts_with('-') => {
                    return Err(format!("unknown option {option}\n\n{USAGE}"));
                }
                name => asked.models.push(name.to_owned()),
            }
        }
        Ok(asked)
    }
}

/// Writes what the window has it listen to, with the model it names.
fn serve_the_window(store: &Store, asked: Asked) -> Result<(), String> {
    let [name] = asked.models.as_slice() else {
        return Err("`serve` takes the name of a model".to_owned());
    };
    let model = models::find(name)?;
    let path = store
        .path(model)
        .ok_or_else(|| format!("{} is not on this computer", model.title))?;
    let serves = Serves {
        path: std::env::var_os("PATH").unwrap_or_default(),
        language: asked.language,
        words: asked.words,
    };
    serves.run(
        move || Recognizer::load(&path, asked.processor),
        io::BufReader::new(io::stdin()),
        &mut io::stdout(),
    )
}

fn try_models(store: &Store, asked: &Asked) -> Result<(), String> {
    if !io::stdin().is_terminal() {
        return Err("`try` is for a terminal: it waits for you to speak".to_owned());
    }
    let mut lines = io::stdin().lock().lines();
    let mut line = move || lines.next().and_then(Result::ok);

    let models = to_compare(store, asked, &mut line)?;
    if models.is_empty() {
        return Ok(());
    }
    println!(
        "Getting ready. On a graphics card this takes a while, and so can the first\n\
         sentences: it is faster than the processor once it is warm.\n"
    );
    let mut contenders = Vec::new();
    for (model, path) in models {
        let began = Instant::now();
        let recognizer = Recognizer::load(&path, asked.processor)?;
        println!(
            "{} is ready, in {}, on {}.",
            model.title,
            trial::short(began.elapsed()),
            recognizer.on
        );
        contenders.push(Contender::new(model, recognizer));
    }
    println!();
    if let Some(language) = &asked.language {
        println!("Language: {language}.");
    }
    if contenders
        .iter()
        .any(|contender| contender.model.takes_words)
    {
        println!(
            "Words to expect, for the models that take some: {}.",
            asked.words.join(", ")
        );
    }
    println!(
        "Speak as you do to an agent, words of code included. Nothing is kept, and\n\
         nothing leaves this computer.\n"
    );

    let path: OsString = std::env::var_os("PATH").unwrap_or_default();
    let mut trial = Trial::new(contenders, asked.language.clone(), asked.words.clone());
    trial.run(
        &mut line,
        &mut |line| {
            let recording = Recording::start(&path)?;
            println!("  The microphone is open. Press Enter when you are done.");
            let stopped = line();
            let voice = recording.stop()?;
            println!("  The microphone is closed.");
            Ok(match stopped {
                Some(_) => Heard::Voice(voice),
                None => Heard::Nothing,
            })
        },
        &mut io::stdout(),
    )
}

/// The models to compare, which are downloaded first if the user wants.
fn to_compare(
    store: &Store,
    asked: &Asked,
    line: &mut dyn FnMut() -> Option<String>,
) -> Result<Vec<(&'static Model, PathBuf)>, String> {
    let names: Vec<&str> = asked.models.iter().map(String::as_str).collect();
    let mut models = named(&names)?;
    if models.is_empty() {
        models = models::all()
            .iter()
            .filter(|model| store.path(model).is_some())
            .collect();
    }
    if models.is_empty() {
        models = models::all()
            .iter()
            .filter(|model| model.compared)
            .collect();
    }
    let missing: Vec<&Model> = models
        .iter()
        .copied()
        .filter(|model| store.path(model).is_none())
        .collect();
    if !missing.is_empty() {
        println!("To be downloaded first, from huggingface.co:");
        for model in &missing {
            println!("  {}, {}", model.title, size(model.bytes));
        }
        let all = missing.iter().map(|model| model.bytes).sum();
        print!(
            "That is {} in {}. Download? [y/N] ",
            size(all),
            store.directory().display()
        );
        let _ = io::stdout().flush();
        if !line().is_some_and(|answer| trial::is_yes(&answer)) {
            println!("Nothing was downloaded.");
            return Ok(Vec::new());
        }
        download(store, &missing)?;
    }
    Ok(models
        .into_iter()
        .filter_map(|model| Some((model, store.path(model)?)))
        .collect())
}

/// How long a model took, against how long one spoke.
fn times(spoke: f64, took: Duration) -> f64 {
    spoke / took.as_secs_f64().max(0.001)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_is_the_one_of_the_desktop_unless_one_is_given() {
        let language = |args: &[&str], lang| Asked::read(args, lang).expect("read").language;
        assert_eq!(language(&[], Some("fr_FR.UTF-8")).as_deref(), Some("fr"));
        assert_eq!(language(&[], Some("C.UTF-8")), None);
        assert_eq!(language(&[], None), None);
        let given = ["--language", "de"];
        assert_eq!(language(&given, Some("fr_FR.UTF-8")).as_deref(), Some("de"));
        assert_eq!(language(&["--language", "any"], Some("fr_FR.UTF-8")), None);
    }

    #[test]
    fn words_and_models_are_read() {
        let asked = Asked::read(&["qwen3", "--words", "crate, commit,", "--processor"], None);
        let asked = asked.expect("read");
        assert_eq!(asked.models, ["qwen3"]);
        assert_eq!(asked.words, ["crate", "commit"]);
        assert!(asked.processor);
        assert!(Asked::read(&["--words"], None).is_err());
        assert!(Asked::read(&["--loud"], None).is_err());
        let usual = Asked::read(&[], None).expect("read").words;
        assert!(usual.contains(&"worktree".to_owned()));
        assert!(usual.contains(&"pull request".to_owned()), "{usual:?}");
    }
}
