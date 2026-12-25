//! The pictures of the window for the review in words of a worktree that is
//! ready (ADR 0059): Gypaete draws them itself, before and after the change,
//! and compares them to the pixel.
//!
//! A repository says how it draws with the executable `.gypaete/pictures`,
//! given a directory to write one PNG for each scene in, and which of its
//! files the window is drawn from with `.gypaete/pictures-from`, a path a
//! line. What is drawn is kept by the fingerprint of those files, as git
//! has them at the commit, not by the commit: a commit that changes none of
//! them draws nothing, and a worktree whose fingerprint is that of main
//! cannot look otherwise.
//!
//! "Before" is drawn at the commit of main the worktree starts from, in a
//! folder of the data directory that is a clone of the repository sharing
//! its objects, on no branch, so that its builds are kept from one commit to
//! the next. "After" is drawn in the worktree, whose build is there, and
//! counts only if git finds it as it was. One drawing at a time, on a thread
//! of its own and at the lowest priority: the agents go first. A listing
//! says only what is known, and asks for the rest, as `in_the_way.rs` does;
//! whoever is told says that the worktrees changed once more is known.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use gypaete_git::{Git, GitError};
use gypaete_proto::{
    ChangedScene, ErrorCode, ErrorReply, Pictures, PicturesStep, ReadPicture, WorktreeInfo,
};
use serde_json::{Value, json};

use crate::launcher::Report;
use crate::repositories::Repositories;

/// What draws the window of a repository.
pub(crate) const PICTURES_SCRIPT: &str = ".gypaete/pictures";
/// What the window of a repository is drawn from, a path a line.
pub(crate) const DRAWN_FROM: &str = ".gypaete/pictures-from";
/// How many versions of main keep their pictures (the owner chose it on
/// 2026-12-25).
const KEPT_MAINS: usize = 5;
/// How long a drawing may take before it is given up.
const LONGEST: &str = "45m";
/// The name of the file of what was compared, in the folder of a repository.
const COMPARED: &str = "compared.json";

/// What is drawn, and what waits to be.
#[derive(Debug, Default)]
pub(crate) struct Drawing {
    state: Mutex<State>,
    news: OnceLock<News>,
}

#[derive(Debug, Default)]
struct State {
    /// The fingerprint of each commit that was asked, by repository and
    /// commit: what a commit has does not change.
    prints: HashMap<(PathBuf, String), Result<String, String>>,
    queue: VecDeque<Job>,
    /// What is being drawn, and since when.
    running: Option<(Job, u64)>,
    /// What could not be drawn or compared, and why: it is not asked again
    /// until the daemon starts again.
    failed: HashMap<(PathBuf, String), String>,
    /// A thread takes the jobs.
    working: bool,
    /// The fingerprints the worktrees that are ready need, by repository:
    /// what is not among them, nor among the versions of main kept, goes.
    wanted: HashMap<PathBuf, HashSet<String>>,
}

/// Something to draw or to compare, in the folder of a repository.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Job {
    /// Where the pictures of the repository are kept.
    store: PathBuf,
    /// Its main working tree.
    main: PathBuf,
    work: Work,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Work {
    /// The pictures of a commit of main, in the folder kept for that.
    Main { commit: String, print: String },
    /// Those of a worktree, in it, at its commit.
    Worktree {
        path: PathBuf,
        commit: String,
        print: String,
    },
    /// Two that were drawn, compared.
    Compare { before: String, after: String },
}

/// What came of a job that did not fail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Done {
    Drawn,
    /// There was nothing to do, or nothing that could be done yet.
    Nothing,
}

/// What is done when more is known.
struct News(Box<dyn Fn() + Send + Sync>);

impl fmt::Debug for News {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("News")
    }
}

/// What two sets of pictures have that differs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Compared {
    pub(crate) scenes: u32,
    pub(crate) changed: Vec<ChangedScene>,
    pub(crate) added: Vec<String>,
    pub(crate) gone: Vec<String>,
}

impl Drawing {
    /// Says who is told when more is known: once.
    pub(crate) fn tell_with(&self, news: impl Fn() + Send + Sync + 'static) {
        let _ = self.news.set(News(Box::new(news)));
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn told(&self) {
        if let Some(news) = self.news.get() {
            (news.0)();
        }
    }
}

impl Repositories {
    /// Where the pictures of a repository are kept.
    fn pictures_of(&self, name: &str) -> PathBuf {
        self.data_dir()
            .join("pictures")
            .join(name.replace('%', "%25").replace('/', "%2F"))
    }

    /// Asks for what is to be drawn of the worktrees of the repository
    /// `directory` is in, once one of them was said to be ready.
    pub(crate) fn draw_when_ready(&self, directory: &str) {
        if let Err(error) = self.worktrees(directory) {
            log::warn!("cannot tell what to draw: {}", error.message);
        }
    }

    /// Says, of each worktree of one repository that is ready, what was
    /// drawn of it, and asks for what was not. The main working tree is the
    /// first of `worktrees`.
    pub(crate) fn tell_pictures(&self, name: &str, worktrees: &mut [WorktreeInfo]) {
        let Some((main, rest)) = worktrees.split_first_mut() else {
            return;
        };
        let main_path = PathBuf::from(&main.path);
        if !main.name.is_empty() || main.head.is_empty() || !draws(&main_path) {
            return;
        }
        let store = self.pictures_of(name);
        let mut wanted = HashSet::new();
        for worktree in rest.iter_mut() {
            let Some(readiness) = worktree.readiness.as_mut() else {
                continue;
            };
            if !readiness.is_ready() {
                continue;
            }
            let path = PathBuf::from(&worktree.path);
            let pictures = self.pictures_for(&store, &main_path, &main.head, &path, &worktree.head);
            for print in [&pictures.before, &pictures.after] {
                if !print.is_empty() {
                    wanted.insert(print.clone());
                }
            }
            readiness.pictures = Some(pictures);
        }
        self.drawing.state().wanted.insert(store, wanted);
        self.draw_away();
    }

    /// What is known of the pictures of a worktree at `commit`, compared
    /// with those of where it starts from on main, and what is to be done
    /// for the rest.
    fn pictures_for(
        &self,
        store: &Path,
        main: &Path,
        main_head: &str,
        path: &Path,
        commit: &str,
    ) -> Pictures {
        let failed = |why: String| Pictures {
            step: PicturesStep::Failed(why),
            ..Pictures::default()
        };
        let base = match self.git.common_ancestor(main, main_head, commit) {
            Ok(Some(base)) => base,
            Ok(None) => return failed("it has nothing in common with main".to_owned()),
            Err(error) => return failed(Report(&error).to_string()),
        };
        let (before, after) = match (self.print(main, &base), self.print(main, commit)) {
            (Ok(before), Ok(after)) => (before, after),
            (Err(why), _) | (_, Err(why)) => return failed(why),
        };
        if before == after {
            return Pictures {
                step: PicturesStep::SameCode,
                ..Pictures::default()
            };
        }
        let mut pictures = Pictures {
            before: before.clone(),
            after: after.clone(),
            ..Pictures::default()
        };
        let drawn = |print: &str| store.join(print).join("drawn").exists();
        if drawn(&before)
            && drawn(&after)
            && let Some(compared) = read_compared(store, &before, &after)
        {
            pictures.step = PicturesStep::Compared;
            pictures.scenes = compared.scenes;
            pictures.changed = compared.changed;
            pictures.added = compared.added;
            pictures.gone = compared.gone;
            return pictures;
        }
        let mut state = self.drawing.state();
        let compared_key = format!("{before}:{after}");
        for key in [&before, &after, &compared_key] {
            if let Some(why) = state.failed.get(&(store.to_owned(), key.clone())) {
                pictures.step = PicturesStep::Failed(why.clone());
                return pictures;
            }
        }
        let jobs = [
            (!drawn(&before)).then(|| Work::Main {
                commit: base.clone(),
                print: before.clone(),
            }),
            (!drawn(&after)).then(|| Work::Worktree {
                path: path.to_owned(),
                commit: commit.to_owned(),
                print: after.clone(),
            }),
            Some(Work::Compare {
                before: before.clone(),
                after: after.clone(),
            }),
        ];
        for work in jobs.into_iter().flatten() {
            let job = Job {
                store: store.to_owned(),
                main: main.to_owned(),
                work,
            };
            let is_running = state
                .running
                .as_ref()
                .is_some_and(|(running, _)| *running == job);
            if !is_running && !state.queue.contains(&job) {
                state.queue.push_back(job);
            }
        }
        pictures.step = match &state.running {
            Some((job, since)) if job.store == store && job.is_for(&before, &after) => {
                pictures.since_unix_ms = *since;
                PicturesStep::Drawing
            }
            _ => PicturesStep::Waiting,
        };
        pictures
    }

    /// The fingerprint of what the window is drawn from at `commit`.
    fn print(&self, main: &Path, commit: &str) -> Result<String, String> {
        let asked = (main.to_owned(), commit.to_owned());
        if let Some(known) = self.drawing.state().prints.get(&asked) {
            return known.clone();
        }
        let print = fingerprint(&*self.git, main, commit);
        self.drawing.state().prints.insert(asked, print.clone());
        print
    }

    /// Starts the thread that draws, unless it runs.
    fn draw_away(&self) {
        {
            let mut state = self.drawing.state();
            if state.working || state.queue.is_empty() {
                return;
            }
            state.working = true;
        }
        let git = Arc::clone(&self.git);
        let drawing = Arc::clone(&self.drawing);
        let spawned = thread::Builder::new()
            .name("gypaete-pictures".to_owned())
            .spawn(move || {
                loop {
                    let job = {
                        let mut state = drawing.state();
                        let Some(job) = state.queue.pop_front() else {
                            state.working = false;
                            break;
                        };
                        state.running = Some((job.clone(), now_unix_ms()));
                        job
                    };
                    // Those that ask are told once it is being drawn.
                    let done = job.run(&*git, &|| drawing.told());
                    let mut state = drawing.state();
                    state.running = None;
                    match done {
                        // What was to be done is asked again by whoever
                        // lists next: nothing is known that was not.
                        Ok(Done::Nothing) => continue,
                        Ok(Done::Drawn) => {}
                        Err(why) => {
                            log::warn!("cannot draw the window: {why}");
                            state.failed.insert((job.store.clone(), job.key()), why);
                            // What was to be compared with it cannot be.
                            state.queue.retain(|other| !other.needs(&job));
                        }
                    }
                    let wanted = state.wanted.get(&job.store).cloned().unwrap_or_default();
                    drop(state);
                    keep_only(&job.store, &wanted);
                    drawing.told();
                }
            });
        if let Err(error) = spawned {
            log::warn!("failed to start a thread to draw the window: {error}");
            self.drawing.state().working = false;
        }
    }

    /// One picture that was drawn, as it was written.
    pub(crate) fn read_picture(&self, read: &ReadPicture) -> Result<Vec<u8>, ErrorReply> {
        let known = self.resolve(&read.repository, None)?;
        let plain = |name: &str| {
            !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0'])
        };
        if !plain(&read.kept) || !plain(&read.scene) {
            return Err(ErrorReply::new(
                ErrorCode::Invalid,
                "a picture is named by what it is kept by and its scene, without a slash",
            ));
        }
        let file = self
            .pictures_of(&known.name)
            .join(&read.kept)
            .join(format!("{}.png", read.scene));
        fs::read(&file).map_err(|error| {
            ErrorReply::new(
                ErrorCode::Failed,
                format!("cannot read the picture {}: {error}", file.display()),
            )
        })
    }
}

/// Whether the main working tree at `main` has a script that draws.
fn draws(main: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    let about = main.join(PICTURES_SCRIPT).metadata();
    about.is_ok_and(|about| about.is_file() && about.permissions().mode() & 0o111 != 0)
}

/// The fingerprint of the files the window is drawn from at `commit`: the
/// objects git has at each path `.gypaete/pictures-from` names, with the
/// script itself.
pub(crate) fn fingerprint(git: &dyn Git, directory: &Path, commit: &str) -> Result<String, String> {
    let why = |error: GitError| Report(&error).to_string();
    let listed = git
        .entries(directory, commit, &[PICTURES_SCRIPT, DRAWN_FROM])
        .map_err(why)?;
    let object = |path: &str| {
        let mut entries = listed.iter();
        entries
            .find(|(at, _)| at == path)
            .map(|(_, object)| object.clone())
    };
    let Some(script) = object(PICTURES_SCRIPT) else {
        return Err(format!("{PICTURES_SCRIPT} is not committed at {commit}"));
    };
    let Some(from) = object(DRAWN_FROM) else {
        return Err(format!(
            "{DRAWN_FROM} is not committed at {commit}: it says what the window is drawn from"
        ));
    };
    let from = git.blob(directory, &from).map_err(why)?;
    let from = String::from_utf8_lossy(&from);
    let paths: Vec<&str> = from
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    let mut entries = git.entries(directory, commit, &paths).map_err(why)?;
    entries.push((PICTURES_SCRIPT.to_owned(), script));
    entries.sort();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for (path, object) in &entries {
        for byte in path.bytes().chain([0]).chain(object.bytes()).chain([0]) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    Ok(format!("{hash:016x}"))
}

impl Job {
    /// The fingerprint it draws, when it draws.
    fn print(&self) -> Option<&str> {
        match &self.work {
            Work::Main { print, .. } | Work::Worktree { print, .. } => Some(print),
            Work::Compare { .. } => None,
        }
    }

    /// What it is told apart by among those that failed.
    fn key(&self) -> String {
        match &self.work {
            Work::Main { print, .. } | Work::Worktree { print, .. } => print.clone(),
            Work::Compare { before, after } => format!("{before}:{after}"),
        }
    }

    /// Whether it is for the pictures of this comparison.
    fn is_for(&self, before: &str, after: &str) -> bool {
        match &self.work {
            Work::Main { print, .. } | Work::Worktree { print, .. } => {
                print == before || print == after
            }
            Work::Compare {
                before: one,
                after: other,
            } => one == before && other == after,
        }
    }

    /// Whether it needs what `other` draws.
    fn needs(&self, other: &Job) -> bool {
        match (&self.work, other.print()) {
            (Work::Compare { before, after }, Some(print)) => {
                self.store == other.store && (before == print || after == print)
            }
            _ => false,
        }
    }

    /// Does it. `started` is called once it is under way, when there is
    /// something to do.
    fn run(&self, git: &dyn Git, started: &dyn Fn()) -> Result<Done, String> {
        let why = |error: GitError| Report(&error).to_string();
        let drawn = |print: &str| self.store.join(print).join("drawn").exists();
        fs::create_dir_all(&self.store).map_err(|error| error.to_string())?;
        match &self.work {
            Work::Main { commit, print } => {
                if drawn(print) {
                    return Ok(Done::Nothing);
                }
                started();
                // With its git beside it, as a worktree has: the build
                // directory a repository gives its working trees is then
                // its own, and not that of the main working tree.
                let folder = self.store.join("main");
                let kept = self.store.join("main.git");
                if !folder.join(".git").is_file() || !kept.is_dir() {
                    let _ = fs::remove_dir_all(&folder);
                    let _ = fs::remove_dir_all(&kept);
                    git.clone_shared(&self.main, &folder, &kept).map_err(why)?;
                }
                git.move_to(&folder, commit).map_err(why)?;
                draw(&folder, &self.store, print)?;
                note_main(&self.store, print);
                Ok(Done::Drawn)
            }
            Work::Worktree {
                path,
                commit,
                print,
            } => {
                let as_it_was = || -> Result<bool, String> {
                    let worktrees = git.worktrees(path).map_err(why)?;
                    let at = worktrees.iter().find(|worktree| worktree.path == *path);
                    let head = at.map(|worktree| worktree.head.as_str());
                    Ok(head == Some(commit) && !git.has_changes(path).map_err(why)?)
                };
                if drawn(print) || !as_it_was()? {
                    // Drawn for another worktree with the same files, or
                    // moved: what is to be drawn is asked again.
                    return Ok(Done::Nothing);
                }
                started();
                draw(path, &self.store, print)?;
                if !as_it_was()? {
                    let _ = fs::remove_dir_all(self.store.join(print));
                    return Err("its worktree changed while it was drawn".to_owned());
                }
                Ok(Done::Drawn)
            }
            Work::Compare { before, after } => {
                if !drawn(before) || !drawn(after) {
                    return Ok(Done::Nothing);
                }
                let compared = compare(&self.store.join(before), &self.store.join(after))?;
                write_compared(&self.store, before, after, &compared)
                    .map_err(|error| error.to_string())?;
                Ok(Done::Drawn)
            }
        }
    }
}

/// Runs the script of the working tree at `at` into the folder of `print`,
/// at the lowest priority and for so long at most. What it printed is kept
/// beside, and its last line is why it failed.
fn draw(at: &Path, store: &Path, print: &str) -> Result<(), String> {
    let into = store.join(format!("{print}.drawing"));
    let _ = fs::remove_dir_all(&into);
    fs::create_dir_all(&into).map_err(|error| error.to_string())?;
    let log = store.join(format!("{print}.log"));
    let printed = fs::File::create(&log).map_err(|error| error.to_string())?;
    let errors = printed.try_clone().map_err(|error| error.to_string())?;
    let status = Command::new("timeout")
        .args(["--kill-after=1m", LONGEST, "nice", "-n", "19"])
        .arg(at.join(PICTURES_SCRIPT))
        .arg(&into)
        .current_dir(at)
        .stdin(Stdio::null())
        .stdout(printed)
        .stderr(errors)
        .status()
        .map_err(|error| format!("cannot run {PICTURES_SCRIPT}: {error}"))?;
    if !status.success() {
        let printed = fs::read_to_string(&log).unwrap_or_default();
        let last = printed.lines().rev().find(|line| !line.trim().is_empty());
        let why = match (status.code(), last) {
            (Some(124 | 137), _) => format!("{PICTURES_SCRIPT} took more than {LONGEST}"),
            (_, Some(last)) => format!("{PICTURES_SCRIPT} failed: {}", cut(last.trim())),
            (_, None) => format!("{PICTURES_SCRIPT} failed, and said nothing"),
        };
        let _ = fs::remove_dir_all(&into);
        return Err(why);
    }
    fs::write(into.join("drawn"), "").map_err(|error| error.to_string())?;
    let kept = store.join(print);
    let _ = fs::remove_dir_all(&kept);
    fs::rename(&into, &kept).map_err(|error| error.to_string())
}

fn cut(line: &str) -> String {
    const MOST: usize = 200;
    if line.chars().count() <= MOST {
        return line.to_owned();
    }
    let kept: String = line.chars().take(MOST - 1).collect();
    format!("{kept}…")
}

/// Notes that a version of main was drawn, the last first.
fn note_main(store: &Path, print: &str) {
    let file = store.join("mains");
    let known = fs::read_to_string(&file).unwrap_or_default();
    let mut mains: Vec<&str> = known.lines().filter(|line| *line != print).collect();
    mains.insert(0, print);
    mains.truncate(KEPT_MAINS);
    let _ = fs::write(&file, mains.join("\n") + "\n");
}

/// Removes the pictures that are neither of a version of main that is kept
/// nor `wanted`, with what was compared of them.
fn keep_only(store: &Path, wanted: &HashSet<String>) {
    let mains = fs::read_to_string(store.join("mains")).unwrap_or_default();
    let kept: HashSet<&str> = mains
        .lines()
        .chain(wanted.iter().map(String::as_str))
        .collect();
    let Ok(entries) = fs::read_dir(store) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        // What is being drawn, `.drawing`, is left alone.
        let print = name.strip_suffix(".log").unwrap_or(&name);
        let is_print = print.len() == 16 && print.bytes().all(|byte| byte.is_ascii_hexdigit());
        if is_print && !kept.contains(print) {
            let path = entry.path();
            let _ = if path.is_dir() {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
        }
    }
    let Ok(mut all) = read_all_compared(store) else {
        return;
    };
    let before = all.len();
    all.retain(|(one, other), _| kept.contains(one.as_str()) && kept.contains(other.as_str()));
    if all.len() != before {
        let _ = write_all_compared(store, &all);
    }
}

/// Compares the pictures of two folders, scene by scene: a scene is a PNG,
/// named by its file.
pub(crate) fn compare(before: &Path, after: &Path) -> Result<Compared, String> {
    let scenes = |folder: &Path| -> Result<Vec<String>, String> {
        let entries = fs::read_dir(folder).map_err(|error| error.to_string())?;
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                name.strip_suffix(".png").map(str::to_owned)
            })
            .collect();
        names.sort();
        Ok(names)
    };
    let (was, is) = (scenes(before)?, scenes(after)?);
    let mut compared = Compared {
        scenes: u32::try_from(was.len().max(is.len())).unwrap_or(u32::MAX),
        ..Compared::default()
    };
    compared.added = is
        .iter()
        .filter(|name| !was.contains(name))
        .cloned()
        .collect();
    compared.gone = was
        .iter()
        .filter(|name| !is.contains(name))
        .cloned()
        .collect();
    let open = |folder: &Path, name: &str| {
        let file = folder.join(format!("{name}.png"));
        image::open(&file)
            .map(|picture| picture.to_rgba8())
            .map_err(|error| format!("cannot read {}: {error}", file.display()))
    };
    for name in is.iter().filter(|name| was.contains(name)) {
        let (one, other) = (open(before, name)?, open(after, name)?);
        if one.dimensions() != other.dimensions() {
            let (width, height) = other.dimensions();
            compared.changed.push(ChangedScene {
                name: name.clone(),
                x: 0,
                y: 0,
                width,
                height,
            });
            continue;
        }
        let mut seen: Option<(u32, u32, u32, u32)> = None;
        for (x, y, pixel) in other.enumerate_pixels() {
            if one.get_pixel(x, y) != pixel {
                seen = Some(match seen {
                    None => (x, y, x, y),
                    Some((left, top, right, bottom)) => {
                        (left.min(x), top.min(y), right.max(x), bottom.max(y))
                    }
                });
            }
        }
        if let Some((left, top, right, bottom)) = seen {
            compared.changed.push(ChangedScene {
                name: name.clone(),
                x: left,
                y: top,
                width: right - left + 1,
                height: bottom - top + 1,
            });
        }
    }
    Ok(compared)
}

type AllCompared = HashMap<(String, String), Compared>;

fn read_all_compared(store: &Path) -> io::Result<AllCompared> {
    let text = match fs::read_to_string(store.join(COMPARED)) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(error) => return Err(error),
    };
    let value: Value = serde_json::from_str(&text).map_err(io::Error::other)?;
    let names = |value: &Value| -> Vec<String> {
        let names = value.as_array().into_iter().flatten();
        names
            .filter_map(|name| Some(name.as_str()?.to_owned()))
            .collect()
    };
    let number = |value: &Value| u32::try_from(value.as_u64().unwrap_or(0)).unwrap_or(0);
    let mut all = HashMap::new();
    for kept in value["compared"].as_array().into_iter().flatten() {
        let (Some(before), Some(after)) = (kept["before"].as_str(), kept["after"].as_str()) else {
            continue;
        };
        let changed = kept["changed"].as_array().into_iter().flatten();
        let compared = Compared {
            scenes: number(&kept["scenes"]),
            changed: changed
                .filter_map(|scene| {
                    Some(ChangedScene {
                        name: scene["name"].as_str()?.to_owned(),
                        x: number(&scene["x"]),
                        y: number(&scene["y"]),
                        width: number(&scene["width"]),
                        height: number(&scene["height"]),
                    })
                })
                .collect(),
            added: names(&kept["added"]),
            gone: names(&kept["gone"]),
        };
        all.insert((before.to_owned(), after.to_owned()), compared);
    }
    Ok(all)
}

fn write_all_compared(store: &Path, all: &AllCompared) -> io::Result<()> {
    let mut kept: Vec<Value> = all
        .iter()
        .map(|((before, after), compared)| {
            let changed: Vec<Value> = compared
                .changed
                .iter()
                .map(|scene| {
                    json!({
                        "name": scene.name,
                        "x": scene.x,
                        "y": scene.y,
                        "width": scene.width,
                        "height": scene.height,
                    })
                })
                .collect();
            json!({
                "before": before,
                "after": after,
                "scenes": compared.scenes,
                "changed": changed,
                "added": compared.added,
                "gone": compared.gone,
            })
        })
        .collect();
    kept.sort_by_key(|value| (value["before"].to_string(), value["after"].to_string()));
    let whole = store.join(format!("{COMPARED}.{}.new", std::process::id()));
    fs::write(
        &whole,
        format!("{:#}\n", json!({ "version": 1, "compared": kept })),
    )?;
    fs::rename(&whole, store.join(COMPARED))
}

fn read_compared(store: &Path, before: &str, after: &str) -> Option<Compared> {
    let mut all = read_all_compared(store).ok()?;
    all.remove(&(before.to_owned(), after.to_owned()))
}

fn write_compared(store: &Path, before: &str, after: &str, compared: &Compared) -> io::Result<()> {
    let mut all = read_all_compared(store)?;
    all.insert((before.to_owned(), after.to_owned()), compared.clone());
    write_all_compared(store, &all)
}

fn now_unix_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| {
        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
    })
}

#[cfg(test)]
mod tests {
    use image::{Rgba, RgbaImage};

    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("gypaete-pictures-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("a folder");
        folder
    }

    fn picture(folder: &Path, name: &str, dot: Option<(u32, u32)>) {
        let mut picture = RgbaImage::from_pixel(8, 6, Rgba([250, 250, 250, 255]));
        if let Some((x, y)) = dot {
            picture.put_pixel(x, y, Rgba([120, 20, 40, 255]));
        }
        picture
            .save(folder.join(format!("{name}.png")))
            .expect("save it");
    }

    #[test]
    fn two_sets_of_pictures_are_compared_scene_by_scene_to_the_pixel() {
        let (before, after) = (folder("before"), folder("after"));
        picture(&before, "list", None);
        picture(&after, "list", None);
        picture(&before, "merge", None);
        picture(&after, "merge", Some((5, 4)));
        picture(&before, "old", None);
        picture(&after, "new", None);
        let compared = compare(&before, &after).expect("compared");
        assert_eq!(compared.scenes, 3);
        assert_eq!(
            compared.changed,
            [ChangedScene {
                name: "merge".to_owned(),
                x: 5,
                y: 4,
                width: 1,
                height: 1,
            }]
        );
        assert_eq!(compared.added, ["new"]);
        assert_eq!(compared.gone, ["old"]);

        // It is kept, and read again as it was.
        let store = folder("store");
        write_compared(&store, "a", "b", &compared).expect("written");
        assert_eq!(read_compared(&store, "a", "b"), Some(compared));
        assert_eq!(read_compared(&store, "b", "a"), None);
        for folder in [before, after, store] {
            let _ = fs::remove_dir_all(folder);
        }
    }

    #[test]
    fn only_the_last_versions_of_main_and_what_is_wanted_are_kept() {
        let store = folder("kept");
        let print = |at: u32| format!("{at:016x}");
        for at in 0..7 {
            fs::create_dir_all(store.join(print(at))).expect("a folder");
            note_main(&store, &print(at));
        }
        fs::create_dir_all(store.join(print(99))).expect("a folder");
        fs::create_dir_all(store.join(print(98))).expect("a folder");
        keep_only(&store, &HashSet::from([print(99)]));
        let mut left: Vec<String> = fs::read_dir(&store)
            .expect("read it")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.len() == 16)
            .collect();
        left.sort();
        assert_eq!(
            left,
            [print(2), print(3), print(4), print(5), print(6), print(99)]
        );
        let _ = fs::remove_dir_all(store);
    }
}
