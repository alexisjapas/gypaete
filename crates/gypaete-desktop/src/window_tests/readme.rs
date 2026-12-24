//! The pictures and the films of the README. They are the real window, drawn
//! off screen as in the other tests, on a project that does not exist and
//! with programs that stand for the agents: nothing of whoever makes them is
//! in them, and they are made again with one command, `readme-images`.
//!
//! Each film writes its pictures where `GYPAETE_README_DIR` says, with a list
//! of them that `img2webp` reads. Without it the films are only played, as
//! any other test. The time is that of the test, not of the machine: a film
//! has the same pictures each time it is made on one machine. The font of
//! the terminals is one that is installed there.

use std::fmt::Write as _;
use std::path::PathBuf;

use super::gallery::{client, path_of};
use super::review::type_words;
use super::*;

/// How long a picture of a film lasts.
const STEP: Duration = Duration::from_millis(50);
/// Pixels of a picture for each one of the window.
const SCALE: f32 = 1.5;
const SIZE: (f32, f32) = (1040., 600.);
/// The marble, and a visit in which the bird does what is worth seeing.
const STONE: u32 = 7;
const VISIT: u16 = 11;

const PROJECT: &str = "tideline";

const TILES: &str = "\
const CACHE = \"tiles-v1\";

export async function tile(x: number, y: number, zoom: number) {
  const url = `/tiles/${zoom}/${x}/${y}.png`;
  const answer = await fetch(url);
  if (!answer.ok) throw new Error(`No tile at ${url}`);
  return answer.blob();
}
";

const TILES_OFFLINE: &str = "\
const CACHE = \"tiles-v2\";
const HOUR = 60 * 60 * 1000;

/** A tile of the map: the one we kept when there is no network. */
export async function tile(x: number, y: number, zoom: number) {
  const url = `/tiles/${zoom}/${x}/${y}.png`;
  const cache = await caches.open(CACHE);
  const kept = await cache.match(url);
  if (kept && age(kept) < HOUR) return kept.blob();
  try {
    const answer = await fetch(url);
    await cache.put(url, answer.clone());
    return answer.blob();
  } catch {
    if (kept) return kept.blob();
    throw new Error(`No tile at ${url}, and no network`);
  }
}
";

const TILES_TEST: &str = "\
import { tile } from \"../src/tiles\";

test(\"a tile we kept is there without a network\", async () => {
  await tile(4, 7, 9);
  goOffline();
  expect((await tile(4, 7, 9)).size).toBeGreaterThan(0);
});
";

/// How a line of an agent looks.
#[derive(Clone, Copy, PartialEq)]
enum Ink {
    /// What the user asked.
    User,
    Plain,
    /// What the agent runs, or changes.
    Tool,
    Dim,
    Good,
    /// What it asks.
    Ask,
}

/// The screen of a program that stands for an agent. The program only prints
/// what is added to a file: the film decides of all of it.
struct Screen {
    file: PathBuf,
    lines: Vec<(Ink, String)>,
    typed: String,
}

impl Screen {
    /// The rows of the screen: what is written there, and with its colors.
    fn rows(&self, cols: usize, rows: usize) -> Vec<(String, String)> {
        let mut drawn = Vec::new();
        for (ink, line) in &self.lines {
            let (first, next, before, after) = match ink {
                Ink::User => ("> ", "  ", "\x1b[1m", "\x1b[0m"),
                Ink::Plain => ("", "", "", ""),
                Ink::Tool => ("\u{25cf} ", "  ", "\x1b[36m", "\x1b[0m"),
                Ink::Dim => ("  ", "  ", "\x1b[90m", "\x1b[0m"),
                Ink::Good => ("  ", "  ", "\x1b[32m", "\x1b[0m"),
                Ink::Ask => ("", "", "\x1b[33m", "\x1b[0m"),
            };
            let mut row = first.to_owned();
            for word in line.split_inclusive(' ') {
                if row.chars().count() + word.trim_end().chars().count() > cols - 2 {
                    drawn.push((row.clone(), format!("{before}{row}{after}")));
                    next.clone_into(&mut row);
                }
                row.push_str(word);
            }
            drawn.push((row.clone(), format!("{before}{row}{after}")));
        }
        let rule = "\u{2500}".repeat(cols);
        let faint = format!("\x1b[90m{rule}\x1b[0m");
        let typed = format!("> {}", self.typed);
        // What was first is out of sight when there is too much.
        let room = rows.saturating_sub(4);
        if drawn.len() > room {
            drawn.drain(..drawn.len() - room);
        }
        drawn.push((String::new(), String::new()));
        drawn.push((rule.clone(), faint.clone()));
        drawn.push((typed.clone(), typed));
        drawn.push((rule, faint));
        drawn.resize(rows, (String::new(), String::new()));
        drawn
    }
}

/// An agent of the film.
struct Agent {
    session: SessionId,
    screen: Screen,
}

struct Film {
    harness: Harness,
    /// Where its pictures go, and what `img2webp` is told of them.
    pictures: Option<PathBuf>,
    list: String,
    taken: u32,
    /// The last picture, which one it is, and for how many steps it is seen.
    last: Option<(image::RgbaImage, u32)>,
    pointer: Option<Point<Pixels>>,
    pressed: bool,
    /// How much of the window is seen, from its top left corner.
    seen: (f32, f32),
}

impl Film {
    /// The window on the project, with nothing in it yet.
    fn start(name: &str, theme: Theme, (width, height): (f32, f32)) -> Self {
        let mut harness = Harness::start(r"printf '\033]0;~\007$ '; cat");
        harness.act(|window, _, cx| {
            window.leave_nothing_to_chance(STONE, VISIT);
            cx.notify();
        });
        harness
            .cx
            .simulate_window_scale_factor_change(harness.window.into(), SCALE);
        harness.resize(width, height);
        let theme_name = if theme == Theme::Dark {
            harness.act(|window, _, cx| window.switch_theme(cx));
            "dark"
        } else {
            "light"
        };
        harness.wait_for_window("the terminal has its title", |window| {
            window.sessions.len() == 1 && window.sessions[0].title == "~"
        });
        let pictures = std::env::var_os("GYPAETE_README_DIR").map(|directory| {
            let pictures = PathBuf::from(directory).join(format!("{name}-{theme_name}"));
            std::fs::create_dir_all(&pictures).expect("create a directory");
            pictures
        });
        Self {
            harness,
            pictures,
            list: String::new(),
            taken: 0,
            last: None,
            pointer: None,
            pressed: false,
            seen: (width, height),
        }
    }

    /// A repository with a few files, and programs that stand for the agents.
    fn add_the_project(&mut self) {
        let app = add_a_repository(&mut self.harness, PROJECT);
        for (name, content) in [
            ("src/tiles.ts", TILES),
            ("package.json", "{ \"name\": \"tideline\" }\n"),
        ] {
            write(&app.join(name), content);
        }
        git(&app, &["add", "."]);
        git(&app, &["commit", "--quiet", "--message", "Show the map"]);
        let screens = self.screens();
        std::fs::create_dir_all(&screens).expect("create a directory");
        for name in ["claude", "codex"] {
            let program = self.harness.connector.runtime_dir.path().join("agents");
            write_program(
                &program.join(name),
                &format!(
                    "#!/bin/sh\nstty -echo\nexec tail -n +1 -f '{}'/\"${{PWD##*/}}\"\n",
                    screens.display()
                ),
            );
        }
        self.harness.act(|window, w, cx| window.list_agents(w, cx));
        self.harness
            .wait_for_window("the agents are found", |window| {
                window.agents.iter().filter(|agent| agent.installed).count() == 2
            });
    }

    fn screens(&self) -> PathBuf {
        self.harness.connector.runtime_dir.path().join("screens")
    }

    /// Starts an agent in a worktree of its own, which has done `lines`.
    fn agent(&mut self, program: &str, branch: &str, title: &str, lines: &[(Ink, &str)]) -> Agent {
        let file = self.screens().join(branch);
        std::fs::write(&file, format!("\x1b]0;{title}\x07")).expect("write its title");
        let program = self
            .harness
            .connector
            .runtime_dir
            .path()
            .join("agents")
            .join(program);
        let program = [program.to_string_lossy().into_owned()];
        let branch = branch.to_owned();
        self.harness.act(move |window, w, cx| {
            let mut known = window.worktrees.iter();
            let main = known.find(|known| known.repository == PROJECT && known.name.is_empty());
            let create = CreateSession {
                cwd: main.expect("the repository is listed").path.clone(),
                worktree: Some(InWorktree {
                    repository: PROJECT.to_owned(),
                    branch,
                    base: String::new(),
                }),
                ..session_to_create(&program)
            };
            window.start(create, None, w, cx);
        });
        self.harness.wait_for_window("the tab is there", |window| {
            window.selected().is_some_and(|shown| {
                let tab = window.sessions.iter().find(|tab| tab.id == *shown);
                tab.is_some_and(|tab| tab.title == title)
            })
        });
        let session = self
            .harness
            .act_for(|window| window.selected().cloned().expect("a tab is shown"));
        let mut agent = Agent {
            session,
            screen: Screen {
                file,
                lines: Vec::new(),
                typed: String::new(),
            },
        };
        self.says(&mut agent, lines);
        agent
    }

    /// Adds lines to the screen of an agent. When it is shown, they are there
    /// in the next picture.
    fn says(&mut self, agent: &mut Agent, lines: &[(Ink, &str)]) {
        let lines = lines.iter().map(|(ink, line)| (*ink, (*line).to_owned()));
        agent.screen.lines.extend(lines);
        self.redraw(agent);
    }

    /// Has an agent draw its screen again, at the size it has now.
    fn redraw(&mut self, agent: &Agent) {
        let shown = agent.session.clone();
        let is_shown = self
            .harness
            .act_for(|window| window.selected() == Some(&shown));
        if !is_shown {
            return;
        }
        self.harness.draw();
        self.harness.draw();
        // The program is told of a size after the window has it.
        std::thread::sleep(Duration::from_millis(60));
        let size = self.harness.screen().size;
        let rows = agent
            .screen
            .rows(usize::from(size.cols), usize::from(size.rows));
        let mut printed = "\x1b[?25l".to_owned();
        for (index, (_, colored)) in rows.iter().enumerate() {
            let _ = write!(printed, "\x1b[{};1H{colored}\x1b[K", index + 1);
        }
        let prompt = rows.iter().rposition(|(row, _)| row.starts_with("> "));
        let (row, col) = (
            prompt.unwrap_or(0) + 1,
            agent.screen.typed.chars().count() + 3,
        );
        let _ = write!(printed, "\x1b[{row};{col}H\x1b[?25h");
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&agent.screen.file)
            .expect("open the screen");
        std::io::Write::write_all(&mut file, printed.as_bytes()).expect("write the screen");
        self.harness
            .wait_until("the agent has drawn its screen", |snapshot| {
                rows.iter().enumerate().all(|(index, (row, _))| {
                    snapshot.row_text(index as u16).trim_end() == row.trim_end()
                })
            });
    }

    /// An agent reports something, and its line in the list says it.
    fn reports(&mut self, agent: &Agent, kind: AgentEventKind, detail: &str, status: Status) {
        self.harness
            .report(&agent.session, AgentEvent::new(kind).detail(detail));
        let session = agent.session.clone();
        self.harness
            .wait_for_window("its status is known", move |window| {
                let mut sessions = window.sessions.iter();
                sessions.any(|known| known.id == session && known.status == status)
            });
    }

    /// The branch of a worktree is ready to be merged, its agent says so.
    fn is_ready(&mut self, agent: &Agent, branch: &str, summary: &str) {
        let path = path_of(&mut self.harness, &Place::new(PROJECT, branch));
        client(&self.harness)
            .mark_ready(
                &path.to_string_lossy(),
                summary,
                Some(agent.session.clone()),
            )
            .expect("it is ready");
        let branch = branch.to_owned();
        self.harness
            .wait_for_window("it is known to be ready", move |window| {
                let mut worktrees = window.worktrees.iter();
                worktrees.any(|known| known.name == branch && known.readiness.is_some())
            });
    }

    // --------------------------------------------------------------- Taking

    /// Lets some time go by, a picture after the other.
    fn run(&mut self, seconds: f32) {
        let steps = (Duration::from_secs_f32(seconds).as_millis() / STEP.as_millis()).max(1);
        for _ in 0..steps {
            self.harness.cx.advance_clock(STEP);
            self.take();
        }
    }

    /// Takes a picture of the window as it is.
    fn take(&mut self) {
        self.harness.draw();
        if self.pictures.is_none() {
            return;
        }
        let window = self.harness.window.into();
        let mut picture = self
            .harness
            .cx
            .capture_screenshot(window)
            .expect("the frame renders to an image");
        if let Some(at) = self.pointer {
            draw_pointer(&mut picture, at, self.pressed);
        }
        let (width, height) = ((self.seen.0 * SCALE) as u32, (self.seen.1 * SCALE) as u32);
        if (width, height) != picture.dimensions() {
            picture = image::imageops::crop_imm(&picture, 0, 0, width, height).to_image();
        }
        match &mut self.last {
            Some((last, steps)) if *last == picture => *steps += 1,
            _ => {
                self.keep_the_last();
                self.last = Some((picture, 1));
            }
        }
    }

    /// Writes the last picture, now that how long it lasts is known.
    fn keep_the_last(&mut self) {
        let (Some((picture, steps)), Some(directory)) = (self.last.take(), &self.pictures) else {
            return;
        };
        let path = directory.join(format!("{:04}.ppm", self.taken));
        self.taken += 1;
        write_picture(&path, &picture);
        let lasts = STEP.as_millis() * u128::from(steps);
        let _ = writeln!(self.list, "-d {lasts} {}", path.display());
    }

    /// Ends the film, and writes the list of its pictures.
    fn ends(mut self) {
        self.keep_the_last();
        if let Some(directory) = &self.pictures {
            std::fs::write(directory.join("list"), &self.list).expect("write the list");
        }
    }

    /// Moves the pointer to a part of the window, as a hand does.
    fn goes_to(&mut self, part: &str, seconds: f32) {
        let to = self.harness.middle_of_part(part);
        let from = self
            .pointer
            .unwrap_or(point(px(SIZE.0 * 0.62), px(SIZE.1 * 0.7)));
        let steps = (seconds / STEP.as_secs_f32()).round().max(1.);
        for step in 1..=steps as u32 {
            let part = step as f32 / steps;
            let eased = part * part * (3. - 2. * part);
            let at = from + point((to.x - from.x) * eased, (to.y - from.y) * eased);
            self.pointer = Some(at);
            self.harness
                .dispatch(PlatformInput::MouseMove(MouseMoveEvent {
                    position: at,
                    pressed_button: None,
                    modifiers: Modifiers::default(),
                }));
            self.run(STEP.as_secs_f32());
        }
    }

    /// Goes to a part of the window and clicks on it.
    fn clicks_on(&mut self, part: &str) {
        self.goes_to(part, 0.7);
        self.run(0.15);
        self.pressed = true;
        self.run(0.15);
        self.pressed = false;
        let at = self.pointer.expect("it was moved");
        self.harness.click_at(at);
    }

    /// Turns the wheel where the pointer is, line by line.
    fn turns_the_wheel(&mut self, lines: u32) {
        let position = self.pointer.expect("it was moved");
        for _ in 0..lines {
            self.harness.dispatch(PlatformInput::Scroll(ScrollEvent {
                position,
                delta: ScrollDelta::Lines(point(0., -1.)),
                ..ScrollEvent::default()
            }));
            self.run(STEP.as_secs_f32());
        }
    }

    /// Types something for an agent, a letter after the other.
    fn types(&mut self, agent: &mut Agent, words: &str) {
        for letter in words.chars() {
            agent.screen.typed.push(letter);
            self.redraw(agent);
            self.run(0.05);
        }
    }
}

fn write(path: &std::path::Path, content: &str) {
    std::fs::create_dir_all(path.parent().expect("a directory")).expect("create it");
    std::fs::write(path, content).expect("write a file");
}

/// Writes a picture in a format that costs nothing to write.
fn write_picture(path: &std::path::Path, picture: &image::RgbaImage) {
    let mut content = format!("P6\n{} {}\n255\n", picture.width(), picture.height()).into_bytes();
    for pixel in picture.as_raw().as_chunks::<4>().0 {
        content.extend_from_slice(&pixel[..3]);
    }
    std::fs::write(path, content).expect("write a picture");
}

/// Draws an arrow where the pointer is, which is no part of a window, and a
/// ring around it while its button is held.
fn draw_pointer(picture: &mut image::RgbaImage, at: Point<Pixels>, pressed: bool) {
    /// The outline of the arrow, from its tip.
    const ARROW: [(f32, f32); 7] = [
        (0., 0.),
        (0., 17.),
        (4.2, 13.2),
        (7., 19.4),
        (9.8, 18.1),
        (7., 12.1),
        (12.4, 11.6),
    ];
    let inside = |x: f32, y: f32| {
        let mut is_in = false;
        for (index, &(ax, ay)) in ARROW.iter().enumerate() {
            let (bx, by) = ARROW[(index + 1) % ARROW.len()];
            if (ay > y) != (by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax {
                is_in = !is_in;
            }
        }
        is_in
    };
    // How far it is from the outline: less than a pixel is the white edge.
    let near = |x: f32, y: f32| {
        ARROW.iter().enumerate().any(|(index, &(ax, ay))| {
            let (bx, by) = ARROW[(index + 1) % ARROW.len()];
            let (dx, dy) = (bx - ax, by - ay);
            let along = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0., 1.);
            (x - ax - along * dx).hypot(y - ay - along * dy) < 1.1
        })
    };
    let (left, top) = (at.x.as_f32(), at.y.as_f32());
    let reach = 18.;
    let first = |from: f32| ((from - reach) * SCALE).max(0.) as u32;
    let last = |from: f32, most: u32| (((from + reach + 6.) * SCALE) as u32).min(most);
    for y in first(top)..last(top, picture.height()) {
        for x in first(left)..last(left, picture.width()) {
            let (mut dark, mut pale, mut ring) = (0., 0., 0.);
            for sample in 0..16_u8 {
                let shift = |of: u8| (f32::from(of) + 0.5) / 4.;
                let px = (x as f32 + shift(sample % 4)) / SCALE - left;
                let py = (y as f32 + shift(sample / 4)) / SCALE - top;
                if near(px, py) {
                    pale += 1. / 16.;
                } else if inside(px, py) {
                    dark += 1. / 16.;
                } else if pressed && (11.0..14.0).contains(&px.hypot(py)) {
                    ring += 1. / 16.;
                }
            }
            let pixel = picture.get_pixel_mut(x, y);
            for (channel, accent) in pixel.0.iter_mut().zip([0xe0_u8, 0x18, 0x2d]) {
                let under = f32::from(*channel) * (1. - dark - pale - ring);
                *channel = (under + 24. * dark + 255. * pale + f32::from(accent) * ring) as u8;
            }
        }
    }
}

/// The agents of the project when a film starts.
struct Cast {
    alerts: Agent,
    zone: Agent,
    maps: Agent,
}

fn cast(film: &mut Film) -> Cast {
    film.add_the_project();
    let maps = film.agent(
        "claude",
        "offline-maps",
        "\u{2733} Offline maps",
        &[
            (Ink::User, "Keep the map usable without a network."),
            (Ink::Plain, ""),
            (Ink::Tool, "Edit src/tiles.ts"),
            (Ink::Tool, "Write test/tiles.test.ts"),
            (Ink::Tool, "npm test"),
            (Ink::Good, "42 passed"),
            (Ink::Plain, ""),
            (
                Ink::Plain,
                "Tiles are now kept for an hour, and used as they are when there is no \
                 network. The branch is ready to merge.",
            ),
        ],
    );
    let work = path_of(&mut film.harness, &Place::new(PROJECT, "offline-maps"));
    write(&work.join("src/tiles.ts"), TILES_OFFLINE);
    write(&work.join("test/tiles.test.ts"), TILES_TEST);
    git(&work, &["add", "."]);
    git(&work, &["commit", "--quiet", "--message", "Keep the tiles"]);
    let gpx = film.agent(
        "codex",
        "export-gpx",
        "Export to GPX",
        &[(Ink::User, "Let people export a route as GPX.")],
    );
    let zone = film.agent(
        "claude",
        "fix-timezone",
        "\u{2733} Fix the time zone",
        &[
            (Ink::User, "Tides are an hour off in Brest since Sunday."),
            (Ink::Plain, ""),
            (Ink::Tool, "Search \"getTimezoneOffset\""),
            (Ink::Dim, "3 files"),
            (Ink::Tool, "Read src/forecast.ts"),
            (Ink::Plain, ""),
            (
                Ink::Plain,
                "The offset is read once, when the server starts, so it is wrong after a \
                 clock change. The stored forecasts have to be converted too.",
            ),
        ],
    );
    let alerts = film.agent(
        "claude",
        "tide-alerts",
        "\u{2733} Tide alerts",
        &[
            (Ink::User, "Send an alert an hour before low tide."),
            (Ink::Plain, ""),
            (Ink::Tool, "Read src/forecast.ts"),
            (Ink::Tool, "Write src/alerts.ts"),
        ],
    );
    for agent in [&alerts, &zone, &gpx, &maps] {
        film.reports(agent, AgentEventKind::TurnStarted, "", Status::Working);
    }
    film.harness.wait_for_marble();
    Cast { alerts, zone, maps }
}

/// What one of them asks for, in the list and in its terminal.
const WANTS: &str = "Bash: npm run migrate";
const QUESTION: [(Ink, &str); 4] = [
    (Ink::Plain, ""),
    (Ink::Ask, "Run npm run migrate?"),
    (Ink::Plain, "  1. Yes"),
    (Ink::Plain, "  2. No, and say what to do instead"),
];

/// The agent of a worktree is done with it, and says so.
fn is_done(film: &mut Film, maps: &Agent) {
    let words = "Tiles are now kept for an hour.";
    film.is_ready(maps, "offline-maps", "the map works without a network");
    film.reports(maps, AgentEventKind::TurnEnded, words, Status::Done);
}

/// Waits for the changes of the worktree that is ready to be on the screen,
/// next to what its agent said.
fn wait_for_its_changes(film: &mut Film, maps: &Agent) {
    let there = Place::new(PROJECT, "offline-maps");
    film.harness
        .wait_for_window("its changes were opened", |window| {
            window.review().is_some() && !window.to_review(&there)
        });
    // Their lines are read once they are listed.
    let deadline = Instant::now() + TIMEOUT;
    while !film
        .harness
        .act_for(|window| window.drawn.at("change-line:0:9").is_some())
    {
        assert!(Instant::now() < deadline, "the lines are never read");
        film.harness.draw();
        std::thread::sleep(Duration::from_millis(10));
    }
    film.redraw(maps);
}

/// Agrees to the merge that is asked, and waits for the line to fall.
fn merges(film: &mut Film) {
    film.harness
        .wait_for_window("the merge is asked", |window| window.said.is_some());
    film.run(1.);
    film.clicks_on("agree");
    let left = film.harness.act_for(|window| window.worktrees.len()) - 1;
    film.harness.wait_for_window("its line falls", |window| {
        window.has_bones() && window.worktrees.len() == left
    });
}

/// One agent waits, and is answered; another is done: its work is read, and
/// merged. The bird comes while the others go on.
fn cockpit(theme: Theme) {
    let mut film = Film::start("cockpit", theme, SIZE);
    let Cast {
        mut alerts,
        mut zone,
        maps,
    } = cast(&mut film);

    film.run(0.7);
    film.says(&mut alerts, &[(Ink::Tool, "Edit src/server.ts")]);
    film.run(0.6);
    film.reports(&zone, AgentEventKind::Blocked, WANTS, Status::Waiting);
    film.run(1.);

    // The one that waits is answered.
    film.clicks_on(&place(PROJECT, "fix-timezone"));
    film.says(&mut zone, &QUESTION);
    film.run(1.6);
    film.types(&mut zone, "1");
    film.run(0.4);
    zone.screen.typed.clear();
    let asked = zone.screen.lines.len() - QUESTION.len();
    zone.screen.lines.truncate(asked);
    film.reports(&zone, AgentEventKind::Unblocked, "", Status::Working);
    film.says(
        &mut zone,
        &[(Ink::Plain, ""), (Ink::Tool, "npm run migrate")],
    );
    film.run(0.6);
    film.says(&mut zone, &[(Ink::Good, "1,204 forecasts converted")]);

    // Another one is done.
    is_done(&mut film, &maps);
    film.run(1.);
    let end = format!("end:{}", place(PROJECT, "offline-maps"));
    film.clicks_on(&end);
    wait_for_its_changes(&mut film, &maps);
    film.run(0.4);
    film.goes_to("change-line:0:9", 0.7);
    film.run(0.8);
    film.turns_the_wheel(9);
    film.run(0.9);
    film.clicks_on(&end);
    merges(&mut film);
    film.run(1.2);
    film.clicks_on(&place(PROJECT, "tide-alerts"));
    film.says(&mut alerts, &[(Ink::Tool, "npm test")]);
    film.run(2.5);
    film.says(&mut alerts, &[(Ink::Good, "46 passed")]);
    film.run(4.5);
    film.ends();
}

/// The list alone, from the merge to the end of the visit of the bird.
fn feast(theme: Theme) {
    let mut film = Film::start("feast", theme, (SIZE.0, 430.));
    let Cast { maps, .. } = cast(&mut film);
    is_done(&mut film, &maps);
    let end = format!("end:{}", place(PROJECT, "offline-maps"));
    film.harness.click_on(&end);
    wait_for_its_changes(&mut film, &maps);
    film.harness.click_on(&end);
    film.harness
        .wait_for_window("the merge is asked", |window| window.said.is_some());
    film.harness.click_on("agree");
    film.harness
        .wait_for_window("its line falls", Workspace::has_bones);
    film.seen.0 = film.harness.part("list-edge").center().x.as_f32().floor();
    let mut left = 40.;
    while left > 0. && film.harness.act_for(Workspace::has_bones) {
        film.run(0.25);
        left -= 0.25;
    }
    film.run(1.);
    film.ends();
}

/// One agent waits, one is done, and the others work.
fn waiting(theme: Theme) {
    let mut film = Film::start("waiting", theme, SIZE);
    let Cast { mut zone, maps, .. } = cast(&mut film);
    is_done(&mut film, &maps);
    film.reports(&zone, AgentEventKind::Blocked, WANTS, Status::Waiting);
    film.harness.click_on(&place(PROJECT, "fix-timezone"));
    film.says(&mut zone, &QUESTION);
    film.take();
    film.ends();
}

/// The changes of a worktree, with a comment for its agent.
fn review(theme: Theme) {
    let mut film = Film::start("review", theme, SIZE);
    let Cast { maps, .. } = cast(&mut film);
    is_done(&mut film, &maps);
    film.harness
        .click_on(&format!("end:{}", place(PROJECT, "offline-maps")));
    wait_for_its_changes(&mut film, &maps);
    film.harness.click_on("change-line:0:2");
    type_words(
        &mut film.harness,
        "An hour is short at sea. Keep them for a day.",
    );
    film.harness.press("enter");
    film.harness.draw();
    film.redraw(&maps);
    film.take();
    film.ends();
}

/// What an agent proposes when it is asked for something else.
fn proposal(theme: Theme) {
    let mut film = Film::start("proposal", theme, SIZE);
    let Cast { mut alerts, .. } = cast(&mut film);
    let proposal = Proposal {
        name: "dark-chart".to_owned(),
        agent: "claude".to_owned(),
        summary: "The tide chart is unreadable in dark mode".to_owned(),
        message: "The user says that the tide chart cannot be read in dark mode.\n\nThe colors \
                  are in src/chart.ts."
            .to_owned(),
        model: "opus".to_owned(),
        effort: "high".to_owned(),
        ..Proposal::default()
    };
    client(&film.harness)
        .propose(&alerts.session, proposal)
        .expect("it is proposed");
    film.harness.wait_for_window("it is proposed", |window| {
        window.sessions.iter().any(|tab| !tab.proposals.is_empty())
    });
    let lines = [
        (Ink::Plain, ""),
        (
            Ink::User,
            "By the way, the chart is unreadable in dark mode.",
        ),
        (Ink::Plain, ""),
        (
            Ink::Plain,
            "That is another subject: I proposed a session for it, and go on with the alerts.",
        ),
    ];
    film.says(&mut alerts, &lines);
    film.take();
    film.ends();
}

/// One test for each film and each theme: they are made at the same time.
macro_rules! films {
    ($($name:ident: $film:ident in $theme:ident,)*) => {$(
        #[test]
        #[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
        fn $name() {
            $film(Theme::$theme);
        }
    )*};
}

films! {
    cockpit_light: cockpit in Light,
    cockpit_dark: cockpit in Dark,
    feast_light: feast in Light,
    feast_dark: feast in Dark,
    waiting_light: waiting in Light,
    waiting_dark: waiting in Dark,
    review_light: review in Light,
    review_dark: review in Dark,
    proposal_light: proposal in Light,
    proposal_dark: proposal in Dark,
}
