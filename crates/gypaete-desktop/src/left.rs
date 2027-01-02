//! How the window was left: its size, what it showed, its pages and what was
//! read. The next window opens the same.
//!
//! It is written a moment after something changed, and when the window
//! closes. The sessions are those of the daemon: one that is gone meanwhile
//! is left out by whoever takes this in. The width of the list and the theme
//! have files of their own.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use gpui::{App, Bounds, Global, Pixels, Size, WindowBounds, size};
use gypaete_client::SessionId;
use serde_json::{Value, json};

use crate::comments::Comment;
use crate::drafts::{self, Drafts};
use crate::pages::Pages;
use crate::places::Place;
use crate::replies::{self, Replies};
use crate::split::{Axis, Layout, Part, Split};
use crate::tried::{self, Tried};

/// The least a window that is opened has, whatever was kept.
const LEAST: Size<Pixels> = size(gpui::px(480.), gpui::px(160.));
/// How deep a layout that is read can be: far more than a screen has room
/// for.
const DEEPEST: usize = 16;

/// How a window is on the screen. Where it is belongs to the desktop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Extent {
    #[default]
    Window,
    Maximized,
    Fullscreen,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Left {
    extent: Extent,
    /// The size it has when it is neither maximized nor full screen.
    size: Option<Size<Pixels>>,
    pub(crate) place: Place,
    /// The page of its project was shown, rather than the place.
    pub(crate) project: bool,
    /// The page of all projects was shown, over either of them.
    pub(crate) home: bool,
    /// The topics of a project are shown as a board.
    pub(crate) board: bool,
    /// The tab that was shown. None in a place without one.
    pub(crate) session: Option<SessionId>,
    /// The tabs that were looked at, the last one at the end.
    pub(crate) looked_at: Vec<SessionId>,
    /// The turns of agents that were read, by when they ended.
    pub(crate) read: HashMap<SessionId, u64>,
    /// The pages of each place, which are its tabs.
    pub(crate) pages: Pages,
    /// The commit whose changes were opened last, by worktree.
    pub(crate) reviewed: HashMap<Place, String>,
    /// The comments that no agent was handed yet.
    pub(crate) comments: HashMap<Place, Vec<Comment>>,
    /// What the review in words of a worktree was when it was seen last.
    pub(crate) in_words: HashMap<Place, String>,
    /// The points of reviews that the user said do not matter.
    pub(crate) waved: HashMap<Place, Vec<String>>,
    /// What was chosen and written for the questions of agents, and was not
    /// sent.
    pub(crate) answers: Drafts,
    /// What was answered to what is written in the files of a project, and
    /// was not written down there yet.
    pub(crate) replies: Replies,
    /// What was found by trying what the topics of a project have one try,
    /// and was not given to an agent.
    pub(crate) tried: Tried,
    /// What the changes, or the questions, were given of the room, beside the
    /// terminals.
    pub(crate) side_share: Option<f32>,
    /// The conversation with the agent of the main working tree was put away
    /// from the page of its project, and what it was given of the room there.
    pub(crate) talk_away: bool,
    pub(crate) talk_share: Option<f32>,
}

impl Left {
    /// Notes how the window is on the screen.
    pub(crate) fn note_bounds(&mut self, bounds: WindowBounds) {
        self.extent = match bounds {
            WindowBounds::Windowed(_) => Extent::Window,
            WindowBounds::Maximized(_) => Extent::Maximized,
            WindowBounds::Fullscreen(_) => Extent::Fullscreen,
        };
        self.size = Some(bounds.get_bounds().size.map(|length| length.round()));
    }

    /// How to open a window that is like this one, or that has the size of
    /// `standard` when nothing was kept.
    pub(crate) fn bounds(&self, standard: Size<Pixels>, cx: &App) -> WindowBounds {
        let size = self.size.map_or(standard, |size| size.max(&LEAST));
        let bounds = Bounds::centered(None, size, cx);
        match self.extent {
            Extent::Window => WindowBounds::Windowed(bounds),
            Extent::Maximized => WindowBounds::Maximized(bounds),
            Extent::Fullscreen => WindowBounds::Fullscreen(bounds),
        }
    }

    fn to_json(&self) -> Value {
        let ids =
            |ids: &[SessionId]| -> Vec<String> { ids.iter().map(|id| id.to_string()).collect() };
        let read: serde_json::Map<String, Value> = self
            .read
            .iter()
            .map(|(id, at)| (id.to_string(), json!(at)))
            .collect();
        let pages: Vec<Value> = self
            .pages
            .kept()
            .iter()
            .map(|(place, pages)| {
                let pages: Vec<Value> = pages.iter().map(layout_to_json).collect();
                json!({ "place": place_to_json(place), "pages": pages })
            })
            .collect();
        let reviewed: Vec<Value> = self
            .reviewed
            .iter()
            .map(|(place, head)| json!({ "place": place_to_json(place), "head": head }))
            .collect();
        let in_words: Vec<Value> = self
            .in_words
            .iter()
            .map(|(place, seen)| json!({ "place": place_to_json(place), "seen": seen }))
            .collect();
        let waved: Vec<Value> = self
            .waved
            .iter()
            .map(|(place, keys)| json!({ "place": place_to_json(place), "keys": keys }))
            .collect();
        let comments: Vec<Value> = self
            .comments
            .iter()
            .map(|(place, comments)| {
                let comments: Vec<Value> = comments.iter().map(Comment::to_json).collect();
                json!({ "place": place_to_json(place), "comments": comments })
            })
            .collect();
        json!({
            "extent": match self.extent {
                Extent::Window => "window",
                Extent::Maximized => "maximized",
                Extent::Fullscreen => "fullscreen",
            },
            "size": self.size.map(|size| [size.width.as_f32(), size.height.as_f32()]),
            "place": place_to_json(&self.place),
            "project": self.project,
            "home": self.home,
            "board": self.board,
            "session": self.session.as_ref().map(ToString::to_string),
            "looked_at": ids(&self.looked_at),
            "read": read,
            "pages": pages,
            "reviewed": reviewed,
            "comments": comments,
            "in_words": in_words,
            "waved": waved,
            "answers": drafts::to_json(&self.answers),
            "decisions": replies::to_json(&self.replies),
            "tried": tried::to_json(&self.tried),
            "review_share": self.side_share,
            "talk_away": self.talk_away,
            "talk_share": self.talk_share,
        })
    }

    /// What is understood of what was kept. The rest is as if it was not:
    /// none of it is worth not opening a window.
    fn from_json(kept: &Value) -> Self {
        let id = |value: &Value| value.as_str().map(SessionId::new);
        let length = |at: usize| {
            let length = kept["size"][at].as_f64()?;
            (length.is_finite() && length > 0.).then(|| gpui::px(length as f32))
        };
        let pages = |kept: &Value| {
            let pages = list(&kept["pages"]).iter();
            let pages: Vec<Layout> = pages.filter_map(|page| layout_from_json(page, 0)).collect();
            (!pages.is_empty()).then(|| (place_from_json(&kept["place"]), pages))
        };
        // A window of before pages kept one arrangement in a place: it is one
        // page, and each other tab one of its own.
        let before = |kept: &Value| {
            let layout = layout_from_json(&kept["layout"], 0)?;
            Some((place_from_json(&kept["place"]), vec![layout]))
        };
        let pages = match kept["pages"].as_array() {
            Some(kept) => Pages::new(kept.iter().filter_map(pages).collect(), HashSet::new()),
            None => {
                let arranged: HashMap<Place, Vec<Layout>> =
                    list(&kept["layouts"]).iter().filter_map(before).collect();
                let from_before = arranged.keys().cloned().collect();
                Pages::new(arranged, from_before)
            }
        };
        let reviewed = |kept: &Value| {
            let head = kept["head"].as_str()?.to_owned();
            Some((place_from_json(&kept["place"]), head))
        };
        let comments = |kept: &Value| {
            let comments = list(&kept["comments"]).iter();
            let comments: Vec<Comment> = comments.filter_map(Comment::from_json).collect();
            (!comments.is_empty()).then(|| (place_from_json(&kept["place"]), comments))
        };
        let in_words = |kept: &Value| {
            let seen = kept["seen"].as_str()?.to_owned();
            Some((place_from_json(&kept["place"]), seen))
        };
        let waved = |kept: &Value| {
            let keys = list(&kept["keys"]).iter();
            let keys: Vec<String> = keys
                .filter_map(|key| Some(key.as_str()?.to_owned()))
                .collect();
            (!keys.is_empty()).then(|| (place_from_json(&kept["place"]), keys))
        };
        Self {
            extent: match kept["extent"].as_str() {
                Some("maximized") => Extent::Maximized,
                Some("fullscreen") => Extent::Fullscreen,
                _ => Extent::Window,
            },
            size: length(0)
                .zip(length(1))
                .map(|(width, height)| size(width, height)),
            place: place_from_json(&kept["place"]),
            project: kept["project"].as_bool().unwrap_or_default(),
            home: kept["home"].as_bool().unwrap_or_default(),
            board: kept["board"].as_bool().unwrap_or_default(),
            session: id(&kept["session"]),
            looked_at: list(&kept["looked_at"]).iter().filter_map(id).collect(),
            read: kept["read"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(id, at)| Some((SessionId::new(id), at.as_u64()?)))
                .collect(),
            pages,
            reviewed: list(&kept["reviewed"])
                .iter()
                .filter_map(reviewed)
                .collect(),
            comments: list(&kept["comments"])
                .iter()
                .filter_map(comments)
                .collect(),
            in_words: list(&kept["in_words"])
                .iter()
                .filter_map(in_words)
                .collect(),
            waved: list(&kept["waved"]).iter().filter_map(waved).collect(),
            answers: drafts::from_json(&kept["answers"]),
            replies: replies::from_json(&kept["decisions"]),
            tried: tried::from_json(&kept["tried"]),
            side_share: kept["review_share"].as_f64().map(|share| share as f32),
            talk_away: kept["talk_away"].as_bool().unwrap_or_default(),
            talk_share: kept["talk_share"].as_f64().map(|share| share as f32),
        }
    }

    fn write(&self, file: &Path) -> io::Result<()> {
        if let Some(directory) = file.parent() {
            std::fs::create_dir_all(directory)?;
        }
        // Another window can be reading it: it is there whole or not at all.
        let whole = file.with_extension(format!("{}.new", std::process::id()));
        std::fs::write(&whole, format!("{:#}\n", self.to_json()))?;
        std::fs::rename(&whole, file)
    }
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn place_to_json(place: &Place) -> Value {
    json!({ "repository": place.repository, "worktree": place.worktree })
}

fn place_from_json(kept: &Value) -> Place {
    let word = |name: &str| kept[name].as_str().unwrap_or_default();
    Place::new(word("repository"), word("worktree"))
}

fn layout_to_json(layout: &Layout) -> Value {
    match layout {
        Layout::Tab(tab) => json!(tab.to_string()),
        Layout::Split(split) => {
            let parts: Vec<Value> = split
                .parts
                .iter()
                .map(|part| json!({ "share": part.share, "layout": layout_to_json(&part.layout) }))
                .collect();
            let axis = match split.axis {
                Axis::Across => "across",
                Axis::Down => "down",
            };
            json!({ "axis": axis, "parts": parts })
        }
    }
}

/// A layout that keeps what a [`Split`] promises of its parts, or nothing.
fn layout_from_json(kept: &Value, depth: usize) -> Option<Layout> {
    if let Some(tab) = kept.as_str() {
        return Some(Layout::Tab(SessionId::new(tab)));
    }
    if depth >= DEEPEST {
        return None;
    }
    let axis = match kept["axis"].as_str()? {
        "across" => Axis::Across,
        "down" => Axis::Down,
        _ => return None,
    };
    let mut parts = Vec::new();
    for part in kept["parts"].as_array()? {
        let share = part["share"].as_f64()? as f32;
        let layout = layout_from_json(&part["layout"], depth + 1)?;
        let same_axis = matches!(&layout, Layout::Split(inner) if inner.axis == axis);
        if !(share.is_finite() && share > 0.) || same_axis {
            return None;
        }
        parts.push(Part { share, layout });
    }
    if parts.len() < 2 {
        return None;
    }
    let whole: f32 = parts.iter().map(|part| part.share).sum();
    for part in &mut parts {
        part.share /= whole;
    }
    Some(Layout::Split(Split { axis, parts }))
}

/// Where it is kept. Nowhere until this is set.
struct Kept(PathBuf);

impl Global for Kept {}

pub(crate) fn install(file: PathBuf, cx: &mut App) {
    cx.set_global(Kept(file));
}

/// Whether windows are to be kept.
pub(crate) fn is_kept(cx: &App) -> bool {
    cx.has_global::<Kept>()
}

/// Keeps a window as it is for the next one.
pub(crate) fn keep(left: &Left, cx: &App) {
    if let Some(Kept(file)) = cx.try_global::<Kept>()
        && let Err(error) = left.write(file)
    {
        log::warn!(
            "how the window is cannot be kept in {}: {error}",
            file.display()
        );
    }
}

/// How the last window was left.
pub(crate) fn kept(cx: &App) -> Left {
    cx.try_global::<Kept>()
        .and_then(|kept| std::fs::read_to_string(&kept.0).ok())
        .and_then(|kept| serde_json::from_str(&kept).ok())
        .map(|kept| Left::from_json(&kept))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::comments::tests::{comment, quoted};
    use crate::zoom::px;
    use gypaete_client::{LineChange, QueryAnswer};

    fn id(name: &str) -> SessionId {
        SessionId::new(name)
    }

    #[test]
    fn a_window_is_read_as_it_was_written() {
        assert_eq!(Left::from_json(&Left::default().to_json()), Left::default());

        let part = |share: f32, layout: Layout| Part { share, layout };
        let down = Layout::Split(Split {
            axis: Axis::Down,
            parts: vec![
                part(0.5, Layout::Tab(id("2"))),
                part(0.5, Layout::Tab(id("3"))),
            ],
        });
        let across = Layout::Split(Split {
            axis: Axis::Across,
            parts: vec![part(0.25, Layout::Tab(id("1"))), part(0.75, down)],
        });
        let left = Left {
            extent: Extent::Maximized,
            size: Some(size(px(1240.), px(660.))),
            place: Place::new("app", "fix"),
            project: true,
            home: true,
            board: true,
            session: Some(id("2")),
            looked_at: vec![id("1"), id("2")],
            read: HashMap::from([(id("2"), 1_798_000_000_000)]),
            pages: Pages::new(
                HashMap::from([(
                    Place::new("app", "fix"),
                    vec![Layout::Tab(id("4")), across.clone()],
                )]),
                HashSet::new(),
            ),
            reviewed: HashMap::from([(Place::new("app", "fix"), "16e6af1".to_owned())]),
            comments: HashMap::from([(
                Place::new("app", "fix"),
                vec![comment(
                    3,
                    "a.rs",
                    vec![quoted(LineChange::Added, 0, 1, "x")],
                    "Why?",
                )],
            )]),
            in_words: HashMap::from([(
                Place::new("app", "fix"),
                "16e6af1 1798000000000".to_owned(),
            )]),
            waved: HashMap::from([(Place::new("app", "fix"), vec!["point:2".to_owned()])]),
            answers: Drafts::from([(
                12,
                vec![QueryAnswer {
                    choice: Some(1),
                    note: "Not yet.".to_owned(),
                }],
            )]),
            replies: Replies::from([(
                replies::About {
                    project: "app".to_owned(),
                    key: "docs/adr/0002-two.md".to_owned(),
                },
                "Not yet.".to_owned(),
            )]),
            tried: Tried::from([(
                tried::About::new("app", "fix", &gypaete_topics::Try::default()),
                tried::Found::Wrong("It is dark.".to_owned()),
            )]),
            side_share: Some(0.375),
            talk_away: true,
            talk_share: Some(0.25),
        };
        let written = left.to_json().to_string();
        let read = serde_json::from_str(&written).expect("it is JSON");
        assert_eq!(Left::from_json(&read), left);

        // A window of before pages kept one arrangement in a place: it is one
        // page, which is put among the others once their sessions are known.
        let before = json!({ "layouts": [{
            "place": { "repository": "app", "worktree": "fix" },
            "layout": layout_to_json(&across),
        }] });
        let fix = Place::new("app", "fix");
        assert_eq!(
            Left::from_json(&before).pages,
            Pages::new(
                HashMap::from([(fix.clone(), vec![across])]),
                HashSet::from([fix]),
            )
        );
    }

    #[test]
    fn what_makes_no_sense_is_left_out() {
        for nothing in [
            "null",
            "[]",
            "3",
            r#"{"size":[0,-3],"layouts":7,"reviewed":[{"place":{}}],"comments":[{"comments":[{}]}],"read":[1]}"#,
        ] {
            let kept = serde_json::from_str(nothing).expect("it is JSON");
            assert_eq!(Left::from_json(&kept), Left::default(), "{nothing}");
        }
        for broken in [
            r#"{"axis":"across","parts":[{"share":1,"layout":"1"}]}"#,
            r#"{"axis":"across","parts":[{"share":0,"layout":"1"},{"share":1,"layout":"2"}]}"#,
            r#"{"axis":"around","parts":[{"share":1,"layout":"1"},{"share":1,"layout":"2"}]}"#,
            r#"{"axis":"down","parts":[{"share":1,"layout":"1"},{"share":1,"layout":
                {"axis":"down","parts":[{"share":1,"layout":"2"},{"share":1,"layout":"3"}]}}]}"#,
        ] {
            let kept = serde_json::from_str(broken).expect("it is JSON");
            assert_eq!(layout_from_json(&kept, 0), None, "{broken}");
        }
        // Shares that do not make one are brought to it.
        let kept = json!({"axis": "down", "parts": [
            {"share": 1, "layout": "1"}, {"share": 3, "layout": "2"},
        ]});
        let Some(Layout::Split(split)) = layout_from_json(&kept, 0) else {
            panic!("it is a split");
        };
        assert_eq!(split.parts[1].share, 0.75);
    }
}
