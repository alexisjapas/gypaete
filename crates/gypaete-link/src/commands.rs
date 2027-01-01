//! The commands of `gypaete-link`, the one that runs the link included.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufRead as _, BufReader, IsTerminal as _, Write as _};
use std::os::unix::net::UnixStream;
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gypaete_client::{Client, QrCode, daemon_program, start_link};
use gypaete_proto::local::{READY_LINE, RuntimeDir, data_dir_from_env, is_computer_name};
use gypaete_proto::software::{self, Release};
use serde_json::{Value, json};

use crate::book::Files;
use crate::lines::text;
use crate::{SOFTWARE, autostart, book, bridge, control, lines, link, relay, watch};

/// How long the computers that are connected are given to say their version.
const VERSION_PATIENCE: Duration = Duration::from_secs(3);

/// How long what the link runs is given to end once it was asked to stop.
const STOP_PATIENCE: Duration = Duration::from_secs(5);

const USAGE: &str = "\
Usage: gypaete-link <command>

  run                       Run the link in the foreground; the commands
                            below start one when none is running
  stop                      Stop the link; the computers are not forgotten
  pair [--name <name>]      Ask for this computer to be paired with
                            another, for two minutes: it shows a line to
                            type on the other one, then a code to compare.
                            The name is what this computer calls the other
  pair with <line> [--name <name>]
                            Pair this computer with the one that shows
                            this line
  pair --phone [--name <name>]
                            Show a code that the application of Gypaete on
                            a phone reads to be paired with this computer
  computer list             List the paired computers and phones
  computer forget <name>... Forget computers: their connections end at once,
                            and they are refused from then on
  computer accept on|off    Let the paired computers in, or not; this one
                            still reaches them
  computer offline on|off   Go offline, or leave it: no connection either
                            way, and nothing on the network
  computer anywhere on|off  Reach the paired computers and be reached from
                            other networks too, through a relay when there
                            is no direct way; off, no relay is contacted
  computer relays           List the relays, in order: the first that
                            answers is used
  computer relays set <address>...
                            Set them; `public` stands for the public ones,
                            as in `relays set https://relay.example.org public`
  computer disconnect <name>...
                            Refuse computers, both ways, until they are
                            connected again; they are not forgotten
  computer connect <name>...
                            Let disconnected computers in again

Each computer drives the other once they are paired: it can type in its
terminals. `gypaete --computer <name> <command>` runs a command of gypaete
on a paired computer.";

/// Runs the command the program was given.
pub fn main() -> ExitCode {
    software::built_from(option_env!("GYPAETE_COMMIT"));
    logger::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match words.as_slice() {
        ["run"] => run(),
        ["stop"] => stop(),
        ["pair", rest @ ..] => pair(rest),
        ["computer", "list" | "ls"] => list(),
        ["computer", "forget", names @ ..] if !names.is_empty() => forget(names),
        ["computer", "accept", "on"] => accept(true),
        ["computer", "accept", "off"] => accept(false),
        ["computer", "offline", "on"] => offline(true),
        ["computer", "offline", "off"] => offline(false),
        ["computer", "anywhere", "on"] => anywhere(true),
        ["computer", "anywhere", "off"] => anywhere(false),
        ["computer", "relays"] => relays(),
        ["computer", "relays", "set", list @ ..] if !list.is_empty() => set_relays(list),
        ["computer", "disconnect", names @ ..] if !names.is_empty() => disconnect(names, true),
        ["computer", "connect", names @ ..] if !names.is_empty() => disconnect(names, false),
        ["-h" | "--help" | "help"] => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        ["-V" | "--version"] => {
            println!("{}", *SOFTWARE);
            Ok(ExitCode::SUCCESS)
        }
        _ => {
            eprintln!("gypaete-link: that is not a command\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(code) => code,
        Err(message) => {
            eprintln!("gypaete: {message}");
            ExitCode::FAILURE
        }
    }
}

fn files() -> Files {
    Files::new(data_dir_from_env())
}

/// Runs the link until it is asked to stop, or told to terminate.
fn run() -> Result<ExitCode, String> {
    let runtime = RuntimeDir::from_env();
    runtime.create().map_err(|error| error.to_string())?;
    // One link per runtime directory. Whoever starts one while another
    // starts waits for it to be ready.
    let starting = open(&runtime.link_starting())?;
    starting.lock().map_err(|error| error.to_string())?;
    let held = open(&runtime.link_lock())?;
    match held.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            println!("{READY_LINE}");
            return Ok(ExitCode::SUCCESS);
        }
        Err(std::fs::TryLockError::Error(error)) => return Err(error.to_string()),
    }
    let _ = (&held).write_all(format!("{}\n", std::process::id()).as_bytes());
    let files = files();
    let secret = files.secret()?;
    // Also for a computer paired before the link wrote the entry, or with
    // a build that wrote another program in it.
    if files.read().is_ok_and(|book| !book.computers.is_empty()) {
        autostart::add();
    }
    let host_name = host_name();
    let daemon = bridge::Daemon {
        directory: runtime.clone(),
        program: daemon_program(),
        appeared: tokio::sync::watch::Sender::new(()),
    };
    let appeared = daemon.appeared.clone();
    if let Err(error) = watch::changes(runtime.path(), bridge::DAEMON_SOCKET, move || {
        appeared.send_replace(());
    }) {
        log::warn!("not told when a daemon starts: {error}");
    }
    let _ = std::fs::remove_dir_all(runtime.computers());
    let _ = std::fs::remove_file(runtime.link_socket());

    let threads = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("gypaete-link")
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    threads.block_on(async move {
        let control = tokio::net::UnixListener::bind(runtime.link_socket())
            .map_err(|error| format!("{}: {error}", runtime.link_socket().display()))?;
        let link = link::Link::new(
            runtime,
            files.clone(),
            secret,
            host_name,
            daemon,
            link::Kind::Computer,
        );
        // Not kept alive by the thread that watches, which outlives it: the
        // link holds connections, and they hold the port.
        let watched = std::sync::Arc::downgrade(&link);
        let changed = move || {
            if let Some(link) = watched.upgrade() {
                link.reload();
            }
        };
        if let Err(error) = watch::changes(files.directory(), book::BOOK, changed) {
            log::warn!("not told when the list of computers changes: {error}");
        }
        let signalled = std::sync::Arc::clone(&link);
        tokio::spawn(async move {
            use tokio::signal::unix::{SignalKind, signal};
            let (Ok(mut terminate), Ok(mut interrupt)) = (
                signal(SignalKind::terminate()),
                signal(SignalKind::interrupt()),
            ) else {
                return;
            };
            tokio::select! {
                _ = terminate.recv() => {}
                _ = interrupt.recv() => {}
            }
            signalled.stop();
        });
        log::info!("the link of {} runs", link.host_name);
        link.run(control, move || {
            println!("{READY_LINE}");
            let _ = io::stdout().flush();
            drop(starting);
        })
        .await;
        Ok::<_, String>(())
    })?;
    // The endpoint and its connections go with it, and the port they hold:
    // whoever waits for the lock starts a link that wants that port. On a
    // computer too busy to end them in time, the lock is held until the
    // process ends, which takes the port with it.
    threads.shutdown_timeout(STOP_PATIENCE);
    std::mem::forget(held);
    Ok(ExitCode::SUCCESS)
}

fn open(path: &std::path::Path) -> Result<File, String> {
    File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .map_err(|error| format!("{}: {error}", path.display()))
}

/// The name of this computer on its network, which the other one is
/// offered to call it.
fn host_name() -> String {
    let name = rustix::system::uname();
    let name = name.nodename().to_string_lossy();
    let name = name.split('.').next().unwrap_or_default();
    if is_computer_name(name) {
        name.to_owned()
    } else {
        "computer".to_owned()
    }
}

/// A connection to the link that runs, which is started if need be.
fn connect(start: bool) -> Result<Option<UnixStream>, String> {
    let runtime = RuntimeDir::from_env();
    match UnixStream::connect(runtime.link_socket()) {
        Ok(stream) => return Ok(Some(stream)),
        Err(_) if !start => return Ok(None),
        Err(_) => {}
    }
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    start_link(&program, &runtime).map_err(|error| error.to_string())?;
    UnixStream::connect(runtime.link_socket())
        .map(Some)
        .map_err(|error| format!("the link does not answer: {error}"))
}

/// Asks the link one thing, and returns its answer.
fn ask(request: Value, start: bool) -> Result<Option<Value>, String> {
    let Some(mut stream) = connect(start)? else {
        return Ok(None);
    };
    let mut request = request;
    request["link"] = json!(control::VERSION);
    lines::write_blocking(&mut stream, &request).map_err(|error| error.to_string())?;
    let answer =
        lines::read_blocking(&mut BufReader::new(stream)).map_err(|error| error.to_string())?;
    match answer {
        Some(answer) => match text(&answer, "error") {
            Some(why) => Err(why.to_owned()),
            None => Ok(Some(answer)),
        },
        None => Err("the link hung up".to_owned()),
    }
}

fn stop() -> Result<ExitCode, String> {
    match ask(json!({"ask": "stop"}), false)? {
        Some(_) => {
            // Gone once its lock is free, which it holds until it ends.
            if let Ok(lock) = File::open(RuntimeDir::from_env().link_lock()) {
                let _ = lock.lock();
            }
            eprintln!("The link stopped. The paired computers are not forgotten.");
        }
        None => eprintln!("No link is running."),
    }
    Ok(ExitCode::SUCCESS)
}

/// Asks for this computer to be paired, or pairs it with the one that
/// shows a line, and asks the user to compare the codes.
fn pair(words: &[&str]) -> Result<ExitCode, String> {
    let (mut line, mut name, mut for_phone) = (None, None, false);
    let mut words = words.iter();
    while let Some(word) = words.next() {
        match *word {
            "with" if line.is_none() => line = Some(*words.next().ok_or("pair with needs a line")?),
            "--name" | "-n" => name = Some(*words.next().ok_or("--name needs a name")?),
            "--phone" => for_phone = true,
            other => return Err(format!("pair does not take {other:?}")),
        }
    }
    if let Some(name) = name
        && !is_computer_name(name)
    {
        return Err(format!(
            "{name:?} cannot name a computer: letters, digits, '-', '_' and '.' only"
        ));
    }
    if for_phone && line.is_some() {
        return Err("a phone reads the code of this computer, and shows none".to_owned());
    }
    let request = match line {
        Some(line) => json!({"ask": "join", "line": line, "name": name}),
        None => json!({"ask": "pair", "name": name, "phone": for_phone}),
    };
    if for_phone {
        knows_phones()?;
    }
    let mut stream = connect(true)?.ok_or("the link does not run")?;
    let mut request = request;
    request["link"] = json!(control::VERSION);
    lines::write_blocking(&mut stream, &request).map_err(|error| error.to_string())?;
    let answers = stream.try_clone().map_err(|error| error.to_string())?;
    let mut said = BufReader::new(stream);
    loop {
        let message = lines::read_blocking(&mut said)
            .map_err(|error| error.to_string())?
            .ok_or("the link hung up")?;
        if let Some(why) = text(&message, "error") {
            return Err(why.to_owned());
        }
        if for_phone && let Some(line) = text(&message, "line") {
            let code = QrCode::of(line).ok_or("the code is too long to be drawn")?;
            println!(
                "On the phone, open Gypaete and read this code. It lasts two minutes, and is \
                 only for you: who reads it can ask to be paired.\n\n{}\nWithout a camera, paste \
                 this there:\n\n    {line}",
                code.in_a_terminal()
            );
        } else if let Some(line) = text(&message, "line") {
            let here = text(&message, "name").unwrap_or("This computer");
            println!(
                "{here} can be paired for two minutes. On the other computer, type:\n\n    \
                 gypaete pair with {line}\n\nThen check that both show the same code."
            );
        } else if let Some(note) = text(&message, "note") {
            println!("{note}");
        } else if let Some(code) = text(&message, "code") {
            let from = text(&message, "from").unwrap_or("computer");
            let other = if for_phone { "phone" } else { "other computer" };
            println!(
                "\nThe {other} is {from}. Both screens show a code:\n\n    {code}\n\n\
                 Is it the same code on both? Type yes or no, then Enter."
            );
            if io::stdout().is_terminal() {
                print!("> ");
            }
            let _ = io::stdout().flush();
            let mut answers = answers.try_clone().map_err(|error| error.to_string())?;
            // Read on its own: the other computer can end the pairing while
            // the user thinks.
            std::thread::spawn(move || {
                let mut typed = String::new();
                let yes = io::stdin().lock().read_line(&mut typed).is_ok()
                    && matches!(typed.trim().to_lowercase().as_str(), "yes" | "y");
                let _ = lines::write_blocking(&mut answers, &json!({ "answer": yes }));
            });
        } else if for_phone && let Some(name) = text(&message, "paired") {
            println!("Paired. The phone is called {name} here.");
            ask_anywhere()?;
            return Ok(ExitCode::SUCCESS);
        } else if let Some(name) = text(&message, "paired") {
            println!(
                "Paired. The other computer is called {name} here: `gypaete --computer {name} \
                 list` lists its sessions."
            );
            if message.get("confirmed").and_then(Value::as_bool) == Some(false) {
                println!(
                    "The other computer did not say that it kept this one: \
                     `gypaete computer list` there tells."
                );
            }
            ask_anywhere()?;
            return Ok(ExitCode::SUCCESS);
        } else if let Some(why) = text(&message, "ended") {
            println!("Not paired: {why}.");
            if let Some(help) = text(&message, "help") {
                println!("{help}.");
            }
            return Ok(ExitCode::FAILURE);
        }
    }
}

/// What the user agrees to, said wherever they are asked; the page of the
/// computers says the same.
const WHAT_A_RELAY_IS: &str = "When your computers are on different networks, they talk through a \
                               relay: a server on the Internet, run by the company number 0 \
                               unless you choose your own. This computer stays connected to it \
                               all the time, at home too. The relay sees the Internet addresses \
                               of your computers, when they are connected and how much they \
                               exchange, never what";

/// Asks once whether this computer reaches the others from anywhere, with
/// yes chosen beforehand (ADR 0068). Somebody who is not in front of a
/// terminal is not asked: nothing is contacted until they say so.
fn ask_anywhere() -> Result<(), String> {
    if files().read()?.anywhere.is_some() {
        return Ok(());
    }
    if let Err(why) = knows_relays() {
        println!("{why}");
        return Ok(());
    }
    if !io::stdin().is_terminal() {
        println!("{}", anywhere_in_words(None));
        return Ok(());
    }
    println!(
        "\nReach each other from anywhere? {WHAT_A_RELAY_IS}.\nType yes or no, then Enter; Enter alone is yes."
    );
    print!("> ");
    let _ = io::stdout().flush();
    let mut typed = String::new();
    // Nothing at all is no answer: it is asked again on the page of the
    // computers.
    if io::stdin()
        .lock()
        .read_line(&mut typed)
        .is_ok_and(|read| read > 0)
        && let Some(on) = yes_unless_no(&typed)
    {
        let _done = anywhere(on)?;
    }
    Ok(())
}

/// What was typed to a question whose answer is yes unless something else is
/// said; `None` for what is neither.
fn yes_unless_no(typed: &str) -> Option<bool> {
    match typed.trim().to_lowercase().as_str() {
        "" | "yes" | "y" => Some(true),
        "no" | "n" => Some(false),
        _ => None,
    }
}

/// Whether this computer is reached from other networks, for the list.
fn anywhere_in_words(said: Option<bool>) -> String {
    match said {
        None => format!(
            "The computers reach each other on the same network only. From anywhere? \
             `gypaete computer anywhere on`, or `off` not to be asked again. {WHAT_A_RELAY_IS}."
        ),
        Some(false) => "They reach each other on the same network only: `gypaete computer \
                        anywhere on` changes it."
            .to_owned(),
        Some(true) => "They reach each other from anywhere.".to_owned(),
    }
}

/// Whether the link that runs, if one does, knows of relays. One of an
/// earlier version writes the book without what it does not know: the answer
/// of the user would be lost at the next connection.
fn knows_relays() -> Result<(), String> {
    match ask(json!({"ask": "status"}), false)? {
        Some(status) if status.get("anywhere").is_none() => Err(
            "The link that runs is of an earlier version, which reaches no computer from \
             anywhere and would forget what you say of it. `gypaete daemon restart` replaces it, \
             and the sessions keep running; then `gypaete computer anywhere on` or `off`. \
             Nothing was changed."
                .to_owned(),
        ),
        _ => Ok(()),
    }
}

/// Refuses to show a code to a phone when the link that runs is of a version
/// before phones: it would keep one as a computer.
fn knows_phones() -> Result<(), String> {
    match ask(json!({"ask": "status"}), false)? {
        Some(status) if status.get("phones").is_none() => Err(
            "the link that runs is of an earlier version, which knows of no phone. `gypaete \
             daemon restart` replaces it, and the sessions keep running; then ask again"
                .to_owned(),
        ),
        _ => Ok(()),
    }
}

fn anywhere(on: bool) -> Result<ExitCode, String> {
    knows_relays()?;
    let book = files().change(|book| {
        book.anywhere = Some(on);
        Ok(book.clone())
    })?;
    let _ = ask(json!({"ask": "reload"}), false);
    if !on {
        println!(
            "No relay is contacted: this computer and the paired ones reach each other on the \
             same network only."
        );
    } else {
        println!(
            "This computer and the paired ones reach each other from anywhere, once it is said \
             on each. {WHAT_A_RELAY_IS}."
        );
        if book.offline || !book.accepting {
            println!("Not while this computer lets nobody in: no relay is contacted then.");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn relays() -> Result<ExitCode, String> {
    let book = files().read()?;
    let status = ask(json!({"ask": "status"}), false)?;
    let used = status.as_ref().and_then(|status| text(status, "relay"));
    for relay in book.relays() {
        let name = relay::name(&relay);
        let now = if used == Some(&name) {
            "  used now"
        } else {
            ""
        };
        println!("{relay}{now}");
    }
    if !book.uses_relays() {
        println!("None is contacted now.");
    }
    Ok(ExitCode::SUCCESS)
}

fn set_relays(list: &[&str]) -> Result<ExitCode, String> {
    let list = relay::list(list.iter().copied())?;
    knows_relays()?;
    files().change(|book| {
        // The public ones are those of the version that runs, unless the
        // user has a list of their own.
        book.own_relays = (list != relay::public()).then_some(list);
        Ok(())
    })?;
    let _ = ask(json!({"ask": "reload"}), false);
    relays()
}

fn list() -> Result<ExitCode, String> {
    let book = files().read()?;
    let status = ask(json!({"ask": "status"}), false)?;
    let said_of = |name: &str| {
        let status = status.as_ref()?;
        ["computers", "phones"]
            .iter()
            .filter_map(|kind| status.get(kind)?.as_array())
            .flatten()
            .find(|computer| text(computer, "name") == Some(name))
    };
    let connected = |name: &str| {
        let computer = said_of(name)?;
        let count = |way| computer.get(way).and_then(Value::as_u64).unwrap_or(0);
        Some((count("in"), count("out")))
    };
    match &status {
        _ if book.offline => println!(
            "This computer is offline: no connection either way, and nothing on the network."
        ),
        None => println!("The link is not running: nothing is connected."),
        Some(status) if status.get("accepting").and_then(Value::as_bool) == Some(true) => {
            let addresses: Vec<&str> = status
                .get("addresses")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            println!(
                "This computer lets the paired computers in, on {}.",
                addresses.join(", ")
            );
        }
        Some(status) => {
            if let Some(why) = text(status, "bind_error") {
                println!("This computer lets nobody in: {why}.");
            } else if book.accepting {
                println!("This computer lets nobody in: no computer is paired.");
            } else {
                println!("This computer lets nobody in: accepting is off.");
            }
        }
    }
    if book.computers.is_empty() {
        println!("No computer is paired with this one.");
        return Ok(ExitCode::SUCCESS);
    }
    println!("{}", anywhere_in_words(book.anywhere));
    if book.uses_relays()
        && let Some(status) = &status
    {
        match text(status, "relay") {
            Some(relay) => println!("This one is at the relay {relay}."),
            None => println!("This one is at no relay for now: it is reached on its network only."),
        }
    }
    println!();
    let is_connected = |name: &str| connected(name).is_some_and(|ways| ways != (0, 0));
    let releases = releases(
        book.computers
            .iter()
            .filter(|computer| !computer.phone)
            .filter(|computer| !computer.disconnected && is_connected(&computer.name))
            .map(|computer| computer.name.clone()),
    );
    let mut rows = vec![["NAME", "NOW", "GYPAETE", "LAST CONNECTED", "PAIRED"].map(str::to_owned)];
    for computer in &book.computers {
        let now = match connected(&computer.name) {
            _ if computer.disconnected => "disconnected here".to_owned(),
            Some((0, 0)) | None => "-".to_owned(),
            Some((inward, 0)) => format!("it reaches this one ({inward})"),
            Some((0, _)) => "reached".to_owned(),
            Some(_) => "both ways".to_owned(),
        };
        let through = said_of(&computer.name).and_then(|said| said.get("through_relay"));
        let now = match through.and_then(Value::as_bool) {
            Some(true) => format!("{now}, through a relay"),
            Some(false) => format!("{now}, directly"),
            None => now,
        };
        let when = |ms: u64| {
            if ms == 0 {
                "never".to_owned()
            } else {
                date(ms)
            }
        };
        rows.push([
            computer.name.clone(),
            if computer.phone {
                format!("phone: {now}")
            } else {
                now
            },
            releases
                .get(&computer.name)
                .map_or_else(|| "-".to_owned(), ToString::to_string),
            when(computer.connected),
            when(computer.paired),
        ]);
    }
    let widths: Vec<usize> = (0..5)
        .map(|column| rows.iter().map(|row| row[column].len()).max().unwrap_or(0))
        .collect();
    for row in rows {
        let cells: Vec<String> = row
            .iter()
            .zip(&widths)
            .map(|(cell, width)| format!("{cell:width$}"))
            .collect();
        println!("{}", cells.join("  ").trim_end());
    }
    let here = Release::here();
    println!("\nThis computer has Gypaete {here}.");
    for (name, release) in &releases {
        if let Some(beside) = release.beside(&here) {
            println!("{name} has Gypaete {release}, {beside}.");
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Which Gypaete each of these computers has, as its daemon says to whoever
/// connects to it. They are connected, and asked at the same time; one that
/// does not answer soon is left out.
fn releases(names: impl Iterator<Item = String>) -> BTreeMap<String, Release> {
    let runtime = RuntimeDir::from_env();
    let (told, releases) = mpsc::channel();
    for name in names {
        let (told, socket) = (told.clone(), runtime.computer_socket(&name));
        std::thread::spawn(move || {
            let client = Client::connect_through(&socket?, &name, &SOFTWARE, |_| {}).ok()?;
            told.send((name, Release::of(client.daemon())?)).ok()
        });
    }
    drop(told);
    let until = Instant::now() + VERSION_PATIENCE;
    std::iter::from_fn(|| {
        let left = until.saturating_duration_since(Instant::now());
        releases.recv_timeout(left).ok()
    })
    .collect()
}

/// A date in UTC, to the minute.
fn date(ms: u64) -> String {
    let seconds = ms / 1000;
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // From the days since 1970 to a date of the proleptic Gregorian
    // calendar (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year}-{month:02}-{day:02} {:02}:{:02} UTC",
        rest / 3600,
        rest % 3600 / 60
    )
}

fn forget(names: &[&str]) -> Result<ExitCode, String> {
    let forgotten = files().change(|book| {
        let mut forgotten = Vec::new();
        for name in names {
            let before = book.computers.len();
            book.computers.retain(|computer| computer.name != *name);
            if book.computers.len() == before {
                return Err(format!("no computer called {name} is paired with this one"));
            }
            forgotten.push(*name);
        }
        Ok(forgotten)
    })?;
    // Told at once, rather than when the kernel says that the file changed.
    let _ = ask(json!({"ask": "reload"}), false);
    for name in forgotten {
        println!(
            "Forgotten: {name} is refused from now on, and its connections were closed. \
             It still lists this computer until it forgets it too."
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn accept(on: bool) -> Result<ExitCode, String> {
    files().change(|book| {
        book.accepting = on;
        Ok(())
    })?;
    let _ = ask(json!({"ask": "reload"}), false);
    if on {
        println!("The paired computers are let in.");
    } else {
        println!(
            "The paired computers are no longer let in, and nothing listens on the network; \
             this computer still reaches them."
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn offline(on: bool) -> Result<ExitCode, String> {
    let book = files().change(|book| {
        book.offline = on;
        Ok(book.clone())
    })?;
    let _ = ask(json!({"ask": "reload"}), false);
    if on {
        println!(
            "This computer is offline: its connections were closed, and nothing goes on the \
             network until `gypaete computer offline off`."
        );
    } else if book.accepting {
        println!("This computer is no longer offline: the paired computers are let in.");
    } else {
        println!(
            "This computer is no longer offline. It reaches the paired computers, and lets \
             none in: accepting is off."
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn disconnect(names: &[&str], disconnected: bool) -> Result<ExitCode, String> {
    files().change(|book| {
        for name in names {
            book.disconnect(name, disconnected)?;
        }
        Ok(())
    })?;
    let _ = ask(json!({"ask": "reload"}), false);
    for name in names {
        if disconnected {
            println!(
                "Disconnected: {name} is refused, both ways, until `gypaete computer connect \
                 {name}`. It is not forgotten."
            );
        } else {
            println!("Connected again: {name} is let in.");
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_alone_is_yes_and_what_is_neither_is_no_answer() {
        for yes in ["\n", "yes\n", "Y\n"] {
            assert_eq!(yes_unless_no(yes), Some(true), "{yes:?}");
        }
        assert_eq!(yes_unless_no("no\n"), Some(false));
        assert_eq!(yes_unless_no("what?\n"), None);
    }
}

mod logger {
    use log::{Level, LevelFilter, Log, Metadata, Record};

    struct Stderr;

    impl Log for Stderr {
        fn enabled(&self, metadata: &Metadata<'_>) -> bool {
            metadata.level() <= log::max_level() && metadata.target().starts_with("gypaete")
        }

        fn log(&self, record: &Record<'_>) {
            if self.enabled(record.metadata()) {
                let level = match record.level() {
                    Level::Error => "error",
                    Level::Warn => "warn",
                    Level::Info => "info",
                    Level::Debug => "debug",
                    Level::Trace => "trace",
                };
                eprintln!("[{level} {}] {}", record.target(), record.args());
            }
        }

        fn flush(&self) {}
    }

    /// What is logged is said by `GYPAETE_LOG`, as for the other programs;
    /// the link says what it connects to, by default.
    pub(crate) fn init() {
        let level = match std::env::var("GYPAETE_LOG").as_deref() {
            Ok("off") => LevelFilter::Off,
            Ok("error") => LevelFilter::Error,
            Ok("warn") => LevelFilter::Warn,
            Ok("debug") => LevelFilter::Debug,
            Ok("trace") => LevelFilter::Trace,
            _ => LevelFilter::Info,
        };
        if log::set_logger(&Stderr).is_ok() {
            log::set_max_level(level);
        }
    }
}
