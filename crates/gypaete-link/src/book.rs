//! What the link keeps in the data directory (ADR 0051): the key of this
//! computer, and the book of the computers it is paired with, which is the
//! one place where access to this computer is granted.
//!
//! Both are for the user alone. A key that others could read, or a book
//! that others could write, is not used: whoever reads the key is this
//! computer to the others, and whoever writes the book lets anyone in.

use std::fs::{DirBuilder, File};
use std::io::{self, Write as _};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use gypaete_proto::local::is_computer_name;
use iroh::{PublicKey, RelayUrl, SecretKey};
use serde_json::{Value, json};

use crate::relay;

/// The UDP port a computer accepts on, unless its book says another: the
/// same one each time, so that a firewall needs one rule (ADR 0050).
pub(crate) const PORT: u16 = 7393;

/// Where the files of the link are, in the data directory.
#[derive(Clone, Debug)]
pub(crate) struct Files {
    directory: PathBuf,
}

impl Files {
    pub(crate) fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
        }
    }

    pub(crate) fn directory(&self) -> &Path {
        &self.directory
    }

    /// The secret key of this computer: 32 bytes.
    pub(crate) fn key(&self) -> PathBuf {
        self.directory.join("computer.key")
    }

    pub(crate) fn book(&self) -> PathBuf {
        self.directory.join(BOOK)
    }

    fn lock(&self) -> PathBuf {
        self.directory.join("computers.lock")
    }

    /// The key of this computer, made the first time it is asked for.
    pub(crate) fn secret(&self) -> Result<SecretKey, String> {
        self.check_directory()?;
        let path = self.key();
        match std::fs::symlink_metadata(&path) {
            Ok(about) => {
                private(&path, &about, 0o077)?;
                let bytes = std::fs::read(&path).map_err(|error| cannot("read", &path, &error))?;
                let bytes: [u8; 32] = bytes
                    .try_into()
                    .map_err(|_| format!("{} is not a key: it is not 32 bytes", path.display()))?;
                Ok(SecretKey::from_bytes(&bytes))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let secret = SecretKey::generate();
                // Created for the user alone, and never in the place of one
                // that another program made meanwhile.
                let written = File::options()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&path)
                    .and_then(|mut file| {
                        file.write_all(&secret.to_bytes())?;
                        file.sync_all()
                    });
                match written {
                    Ok(()) => Ok(secret),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => self.secret(),
                    Err(error) => Err(cannot("write", &path, &error)),
                }
            }
            Err(error) => Err(cannot("read", &path, &error)),
        }
    }

    /// The book as it is on disk: an empty one when there is none.
    pub(crate) fn read(&self) -> Result<Book, String> {
        self.check_directory()?;
        let path = self.book();
        match std::fs::symlink_metadata(&path) {
            Ok(about) => private(&path, &about, 0o022)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Book::default()),
            Err(error) => return Err(cannot("read", &path, &error)),
        }
        let text = std::fs::read_to_string(&path).map_err(|error| cannot("read", &path, &error))?;
        Book::parse(&text).map_err(|why| format!("{} cannot be read: {why}", path.display()))
    }

    /// Changes the book, one program at a time: the link and the commands
    /// that pair and forget can change it together.
    pub(crate) fn change<T>(
        &self,
        change: impl FnOnce(&mut Book) -> Result<T, String>,
    ) -> Result<T, String> {
        create_private_dir(&self.directory)?;
        let path = self.lock();
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(&path)
            .map_err(|error| cannot("open", &path, &error))?;
        lock.lock().map_err(|error| cannot("lock", &path, &error))?;
        let mut book = self.read()?;
        let before = book.clone();
        let result = change(&mut book)?;
        if book != before {
            self.write(&book)?;
        }
        Ok(result)
    }

    fn write(&self, book: &Book) -> Result<(), String> {
        let path = self.book();
        let beside = self.directory.join(format!("{BOOK}.new"));
        let text = book.to_text();
        File::options()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(&beside)
            .and_then(|mut file| {
                file.write_all(text.as_bytes())?;
                file.sync_all()
            })
            .and_then(|()| std::fs::rename(&beside, &path))
            .map_err(|error| cannot("write", &path, &error))
    }

    /// The data directory must not be one that others can write to: they
    /// could put a book of their own in it.
    fn check_directory(&self) -> Result<(), String> {
        match std::fs::metadata(&self.directory) {
            Ok(about) => private(&self.directory, &about, 0o022),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                create_private_dir(&self.directory)
            }
            Err(error) => Err(cannot("read", &self.directory, &error)),
        }
    }
}

/// The name of the book in the data directory, which the link watches.
pub(crate) const BOOK: &str = "computers.json";

fn create_private_dir(path: &Path) -> Result<(), String> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(|error| cannot("create", path, &error))
}

/// Refuses a file of another user, a link, or one whose mode lets others
/// have what `forbidden` names.
fn private(path: &Path, about: &std::fs::Metadata, forbidden: u32) -> Result<(), String> {
    if about.file_type().is_symlink() {
        return Err(format!(
            "{} is a link: it is not used, for another file could be put behind it",
            path.display()
        ));
    }
    if about.uid() != rustix::process::geteuid().as_raw() {
        return Err(format!(
            "{} belongs to another user: it is not used",
            path.display()
        ));
    }
    let mode = about.mode() & 0o777;
    if mode & forbidden != 0 {
        let what = if forbidden & 0o044 != 0 {
            "read"
        } else {
            "changed"
        };
        return Err(format!(
            "{} can be {what} by other users (its mode is {mode:o}): it is not used until \
             only you can, as with `chmod go-rwx {}`",
            path.display(),
            path.display()
        ));
    }
    Ok(())
}

fn cannot(what: &str, path: &Path, error: &io::Error) -> String {
    format!("cannot {what} {}: {error}", path.display())
}

/// The computers this one is paired with, and how it lets them in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Book {
    /// Whether this computer lets the others in (ADR 0051). Off, it binds
    /// nothing the network can reach, and still reaches the others.
    pub(crate) accepting: bool,
    pub(crate) port: u16,
    /// The addresses it binds that port on; empty for every address of the
    /// computer.
    pub(crate) bind: Vec<IpAddr>,
    /// Whether the computers are looked for, and this one announces itself,
    /// on the local network.
    pub(crate) local_network: bool,
    /// Whether this computer is offline (ADR 0062): no connection either
    /// way, no port bound, nothing sent or listened to on the network.
    /// `accepting` is kept, for when it is left.
    pub(crate) offline: bool,
    /// Whether this computer is reached from other networks, and reaches
    /// the others there, through a relay when it has to (ADR 0068). `None`
    /// until the user says: no relay is contacted then either.
    pub(crate) anywhere: Option<bool>,
    /// The relays, in order, when they are not the public ones.
    pub(crate) own_relays: Option<Vec<RelayUrl>>,
    pub(crate) computers: Vec<Computer>,
}

impl Default for Book {
    fn default() -> Self {
        Self {
            accepting: true,
            port: PORT,
            bind: Vec::new(),
            local_network: true,
            offline: false,
            anywhere: None,
            own_relays: None,
            computers: Vec::new(),
        }
    }
}

/// A computer this one is paired with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Computer {
    /// What the user calls it here.
    pub(crate) name: String,
    pub(crate) key: PublicKey,
    /// When it was paired, in milliseconds since the Unix epoch.
    pub(crate) paired: u64,
    /// When it was last connected, in either direction; 0 for never.
    pub(crate) connected: u64,
    /// Where it accepted connections when it was last heard of.
    pub(crate) addresses: Vec<SocketAddr>,
    /// Whether the user disconnected it here (ADR 0062): it is refused,
    /// both ways, until it is connected again.
    pub(crate) disconnected: bool,
    /// The relays it said it can be found at: the one it was at first, then
    /// those of its list. None when it uses none, or never said.
    pub(crate) relays: Vec<RelayUrl>,
    /// Whether it is a phone (ADR 0070): it reaches this computer, and is
    /// not reached. Nothing dials it.
    pub(crate) phone: bool,
}

impl Book {
    /// The relays of this computer, in order.
    pub(crate) fn relays(&self) -> Vec<RelayUrl> {
        self.own_relays.clone().unwrap_or_else(relay::public)
    }

    /// Whether a relay is used: when the user said so, and only for as long
    /// as the paired computers are let in (ADR 0068).
    pub(crate) fn uses_relays(&self) -> bool {
        self.would_use_relays() && !self.computers.is_empty()
    }

    /// Whether one is once a computer is paired: and while a phone is waited
    /// for, which may be on another network (ADR 0070).
    pub(crate) fn would_use_relays(&self) -> bool {
        self.anywhere == Some(true)
            && self.accepting
            && !self.offline
            && self.own_relays.as_ref().is_none_or(|own| !own.is_empty())
    }

    /// The same on a phone, which lets nobody in and only reaches the
    /// computers (ADR 0070).
    pub(crate) fn reaches_through_relays(&self) -> bool {
        self.anywhere == Some(true) && !self.offline && !self.computers.is_empty()
    }

    /// On a phone: uses the relays of its computers and no other, whose
    /// users said there whether any is (ADR 0070).
    pub(crate) fn follow_relays_of_computers(&mut self) {
        let mut relays: Vec<RelayUrl> = Vec::new();
        for relay in self.computers.iter().flat_map(|computer| &computer.relays) {
            if !relays.contains(relay) && relays.len() < relay::MOST {
                relays.push(relay.clone());
            }
        }
        self.anywhere = Some(!relays.is_empty());
        self.own_relays = Some(relays);
    }

    pub(crate) fn computer(&self, key: &PublicKey) -> Option<&Computer> {
        self.computers.iter().find(|computer| computer.key == *key)
    }

    pub(crate) fn named(&self, name: &str) -> Option<&Computer> {
        self.computers.iter().find(|computer| computer.name == name)
    }

    /// Disconnects the computer called `name`, or connects it again
    /// (ADR 0062).
    pub(crate) fn disconnect(&mut self, name: &str, disconnected: bool) -> Result<(), String> {
        let computer = self
            .computers
            .iter_mut()
            .find(|computer| computer.name == name)
            .ok_or(format!("no computer called {name} is paired with this one"))?;
        computer.disconnected = disconnected;
        Ok(())
    }

    /// The addresses the port is bound on, with `port` in place of it.
    pub(crate) fn bind_addresses(&self, port: u16) -> Vec<SocketAddr> {
        if self.bind.is_empty() {
            vec![
                SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port),
                SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), port),
            ]
        } else {
            self.bind
                .iter()
                .map(|ip| SocketAddr::new(*ip, port))
                .collect()
        }
    }

    /// A name that no computer of the book has: `wanted`, or it followed by
    /// a number.
    pub(crate) fn free_name(&self, wanted: &str) -> String {
        let wanted = if is_computer_name(wanted) {
            wanted.to_owned()
        } else {
            "computer".to_owned()
        };
        if self.named(&wanted).is_none() {
            return wanted;
        }
        (2..)
            .map(|n| format!("{wanted}-{n}"))
            .find(|name| is_computer_name(name) && self.named(name).is_none())
            .unwrap_or(wanted)
    }

    fn parse(text: &str) -> Result<Self, String> {
        let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
        let mut book = Book::default();
        if let Some(accepting) = value.get("accepting") {
            book.accepting = accepting
                .as_bool()
                .ok_or("accepting is not true or false")?;
        }
        if let Some(port) = value.get("port") {
            book.port = port
                .as_u64()
                .and_then(|port| u16::try_from(port).ok())
                .ok_or("port is not a port")?;
        }
        if let Some(bind) = value.get("bind") {
            book.bind = bind
                .as_array()
                .ok_or("bind is not a list")?
                .iter()
                .map(|ip| ip.as_str().and_then(|ip| ip.parse().ok()))
                .collect::<Option<_>>()
                .ok_or("bind holds what is not an address")?;
        }
        if let Some(local) = value.get("local_network") {
            book.local_network = local
                .as_bool()
                .ok_or("local_network is not true or false")?;
        }
        if let Some(offline) = value.get("offline") {
            book.offline = offline.as_bool().ok_or("offline is not true or false")?;
        }
        if let Some(anywhere) = value.get("anywhere") {
            book.anywhere = Some(anywhere.as_bool().ok_or("anywhere is not true or false")?);
        }
        if let Some(relays) = value.get("relays") {
            let relays = relays
                .as_array()
                .ok_or("relays is not a list")?
                .iter()
                .map(|relay| relay.as_str().ok_or("relays holds what is not an address"))
                .collect::<Result<Vec<_>, _>>()?;
            book.own_relays = Some(relay::list(relays)?);
        }
        for (n, computer) in value
            .get("computers")
            .map(|list| list.as_array().ok_or("computers is not a list"))
            .transpose()?
            .into_iter()
            .flatten()
            .enumerate()
        {
            let computer = Computer::parse(computer)
                .map_err(|why| format!("computer {} of the list: {why}", n + 1))?;
            if book.named(&computer.name).is_some() || book.computer(&computer.key).is_some() {
                return Err(format!("{} is in the list twice", computer.name));
            }
            book.computers.push(computer);
        }
        Ok(book)
    }

    fn to_text(&self) -> String {
        let mut value = json!({
            "accepting": self.accepting,
            "port": self.port,
            "local_network": self.local_network,
            "offline": self.offline,
            "computers": self.computers.iter().map(Computer::to_value).collect::<Vec<_>>(),
        });
        if !self.bind.is_empty() {
            value["bind"] = self.bind.iter().map(ToString::to_string).collect();
        }
        if let Some(anywhere) = self.anywhere {
            value["anywhere"] = Value::Bool(anywhere);
        }
        if let Some(relays) = &self.own_relays {
            value["relays"] = relays.iter().map(ToString::to_string).collect();
        }
        let mut text = serde_json::to_string_pretty(&value).unwrap_or_default();
        text.push('\n');
        text
    }
}

impl Computer {
    fn parse(value: &Value) -> Result<Self, String> {
        let text = |name: &str| {
            value
                .get(name)
                .and_then(Value::as_str)
                .ok_or(format!("it has no {name}"))
        };
        let number = |name: &str| value.get(name).and_then(Value::as_u64).unwrap_or(0);
        let name = text("name")?.to_owned();
        if !is_computer_name(&name) {
            return Err(format!("{name:?} cannot name a computer"));
        }
        let key = text("key")?
            .parse()
            .map_err(|_| format!("the key of {name} is not a key"))?;
        let addresses = value
            .get("addresses")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|address| address.as_str()?.parse().ok())
            .collect();
        let disconnected = match value.get("disconnected") {
            None => false,
            Some(it) => it
                .as_bool()
                .ok_or(format!("disconnected of {name} is not true or false"))?,
        };
        // What another computer said, and not what the user typed: what
        // cannot be read of it is left out.
        let relays = value
            .get("relays")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|relay| relay::parse(relay.as_str()?).ok())
            .collect();
        let phone = value.get("phone").and_then(Value::as_bool) == Some(true);
        Ok(Self {
            name,
            key,
            paired: number("paired"),
            connected: number("connected"),
            addresses,
            disconnected,
            relays,
            phone,
        })
    }

    fn to_value(&self) -> Value {
        let mut value = json!({
            "name": self.name,
            "key": self.key.to_string(),
            "paired": self.paired,
            "connected": self.connected,
            "addresses": self.addresses.iter().map(ToString::to_string).collect::<Vec<_>>(),
            "disconnected": self.disconnected,
        });
        if !self.relays.is_empty() {
            value["relays"] = self.relays.iter().map(ToString::to_string).collect();
        }
        if self.phone {
            value["phone"] = Value::Bool(true);
        }
        value
    }
}

/// Milliseconds since the Unix epoch.
pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| u64::try_from(time.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    fn directory(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("gyp-book-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        path
    }

    fn mode(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
    }

    #[test]
    fn the_key_is_made_once_and_kept_for_the_user_alone() {
        let path = directory("key");
        let files = Files::new(&path);
        let secret = files.secret().expect("a key");
        assert_eq!(files.secret().expect("the key").public(), secret.public());
        let about = std::fs::metadata(files.key()).expect("the file of the key");
        assert_eq!(about.mode() & 0o777, 0o600);
        assert_eq!(
            std::fs::metadata(&path).expect("the directory").mode() & 0o777,
            0o700
        );
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn a_key_that_others_can_read_is_not_used() {
        let path = directory("open-key");
        let files = Files::new(&path);
        files.secret().expect("a key");
        for open in [0o640, 0o604, 0o644] {
            mode(&files.key(), open);
            let why = files.secret().expect_err("a key others can read");
            assert!(why.contains("can be read by other users"), "{why}");
        }
        mode(&files.key(), 0o600);
        files.secret().expect("the key, once it is private again");

        // Nor one behind a link, which could lead anywhere.
        std::fs::rename(files.key(), path.join("elsewhere")).expect("move");
        std::os::unix::fs::symlink(path.join("elsewhere"), files.key()).expect("link");
        let why = files.secret().expect_err("a link");
        assert!(why.contains("is a link"), "{why}");

        // Nor one that is not a key.
        std::fs::remove_file(files.key()).expect("remove");
        std::fs::write(files.key(), b"short").expect("write");
        mode(&files.key(), 0o600);
        assert!(files.secret().is_err());
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn a_book_that_others_can_change_is_not_used() {
        let path = directory("open-book");
        let files = Files::new(&path);
        files
            .change(|book| {
                book.computers.push(computer("desktop"));
                Ok(())
            })
            .expect("pair");
        assert_eq!(
            std::fs::metadata(files.book()).expect("the book").mode() & 0o777,
            0o600
        );
        mode(&files.book(), 0o620);
        let why = files.read().expect_err("a book others can change");
        assert!(why.contains("can be changed by other users"), "{why}");
        // Nothing is changed in it either.
        assert!(files.change(|_| Ok(())).is_err());
        mode(&files.book(), 0o600);
        assert_eq!(files.read().expect("the book").computers.len(), 1);

        // Nor a directory that others can write to.
        mode(&path, 0o777);
        assert!(files.read().is_err());
        assert!(files.secret().is_err());
        mode(&path, 0o700);
        let _ = std::fs::remove_dir_all(path);
    }

    fn computer(name: &str) -> Computer {
        Computer {
            name: name.to_owned(),
            key: SecretKey::generate().public(),
            paired: 1,
            connected: 2,
            addresses: vec!["192.168.1.2:7393".parse().expect("an address")],
            disconnected: false,
            relays: Vec::new(),
            phone: false,
        }
    }

    #[test]
    fn a_phone_uses_the_relays_of_its_computers_and_no_other() {
        let mut book = Book {
            accepting: false,
            computers: vec![computer("desktop"), computer("laptop")],
            ..Book::default()
        };
        book.follow_relays_of_computers();
        assert!(!book.reaches_through_relays());
        assert!(book.relays().is_empty());

        let own = relay::list(["https://relay.example.org"]).expect("a list");
        for computer in &mut book.computers {
            computer.relays = own.clone();
        }
        book.follow_relays_of_computers();
        assert!(book.reaches_through_relays());
        assert_eq!(book.relays(), own);
        // A computer does not wait at a relay while it lets nobody in.
        assert!(!book.uses_relays());
        book.computers.clear();
        assert!(!book.reaches_through_relays());
    }

    #[test]
    fn the_book_is_read_as_it_was_written() {
        let path = directory("round");
        let files = Files::new(&path);
        assert_eq!(files.read().expect("no book"), Book::default());
        let book = Book {
            accepting: false,
            port: 4000,
            bind: vec!["127.0.0.1".parse().expect("an address")],
            local_network: false,
            offline: true,
            anywhere: Some(true),
            own_relays: Some(relay::list(["https://relay.example.org", "public"]).expect("a list")),
            computers: vec![
                computer("desktop"),
                Computer {
                    disconnected: true,
                    relays: relay::public(),
                    ..computer("laptop")
                },
                Computer {
                    phone: true,
                    ..computer("phone")
                },
            ],
        };
        let written = book.clone();
        files
            .change(|it| {
                *it = written;
                Ok(())
            })
            .expect("write");
        assert_eq!(files.read().expect("the book"), book);
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn a_book_that_cannot_be_read_lets_nobody_in() {
        for text in [
            "not json",
            r#"{"computers": [{"name": "../x", "key": "00"}]}"#,
            r#"{"computers": [{"name": "desktop", "key": "not a key"}]}"#,
            r#"{"computers": 3}"#,
            r#"{"accepting": "yes"}"#,
            r#"{"anywhere": "yes"}"#,
            r#"{"relays": ["http://relay.example.org"]}"#,
        ] {
            assert!(Book::parse(text).is_err(), "{text}");
        }
        let one = computer("desktop");
        let twice = Book {
            computers: vec![one.clone(), one],
            ..Book::default()
        };
        assert!(Book::parse(&twice.to_text()).is_err());
    }

    /// No relay is contacted before the user said so, nor while nobody is
    /// let in (ADR 0068). A list of an earlier version says nothing of it.
    #[test]
    fn a_relay_is_used_only_when_the_user_said_so_and_the_others_come_in() {
        let mut book = Book::parse(r#"{"accepting": true, "port": 7393}"#).expect("a book");
        assert_eq!(book.anywhere, None);
        assert_eq!(book.relays(), relay::public());
        assert!(!book.uses_relays());
        book.computers.push(computer("desktop"));
        assert!(!book.uses_relays());
        book.anywhere = Some(true);
        assert!(book.uses_relays());
        for off in [
            |book: &mut Book| book.anywhere = Some(false),
            |book: &mut Book| book.accepting = false,
            |book: &mut Book| book.offline = true,
            |book: &mut Book| book.computers.clear(),
            |book: &mut Book| book.own_relays = Some(Vec::new()),
        ] {
            let mut book = book.clone();
            off(&mut book);
            assert!(!book.uses_relays());
        }
    }

    #[test]
    fn a_new_name_is_one_no_computer_has() {
        let mut book = Book::default();
        assert_eq!(book.free_name("desktop"), "desktop");
        book.computers.push(computer("desktop"));
        assert_eq!(book.free_name("desktop"), "desktop-2");
        book.computers.push(computer("desktop-2"));
        assert_eq!(book.free_name("desktop"), "desktop-3");
        assert_eq!(book.free_name("../etc"), "computer");
    }
}
