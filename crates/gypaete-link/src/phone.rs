//! The link of a phone, in the process of its application (ADR 0070): a
//! phone starts no program beside it. It is the link of a computer, with the
//! same sockets for the clients, in a directory of the application: what
//! uses it is the same on both. It lets nobody in.

use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use gypaete_proto::local::{RuntimeDir, is_computer_name};

use crate::book::{Book, Files};
use crate::bridge::Daemon;
use crate::link::{Kind, Link};

/// How long what the link runs is given to end.
const STOP_PATIENCE: Duration = Duration::from_secs(2);

/// The link of a phone, which runs until this is dropped.
pub struct PhoneLink {
    link: Arc<Link>,
    /// Taken when it is dropped.
    threads: Option<tokio::runtime::Runtime>,
}

impl std::fmt::Debug for PhoneLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhoneLink").finish_non_exhaustive()
    }
}

impl PhoneLink {
    /// Starts the link, with its sockets in `runtime` and its key and its
    /// book in `data`, both of the application alone. `name` is what the
    /// computers are offered to call this phone. Returns once the socket of
    /// each paired computer is there.
    pub fn start(runtime: RuntimeDir, data: PathBuf, name: &str) -> Result<Self, String> {
        runtime.create().map_err(|error| error.to_string())?;
        let files = Files::new(data);
        let secret = files.secret()?;
        files.change(|book| {
            lets_nobody_in(book);
            Ok(())
        })?;
        // What a process that was ended left there.
        let _ = std::fs::remove_dir_all(runtime.computers());
        let _ = std::fs::remove_file(runtime.link_socket());

        let threads = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("gypaete-link")
            .enable_all()
            .build()
            .map_err(|error| error.to_string())?;
        let socket = runtime.link_socket();
        let control = {
            let _inside = threads.enter();
            tokio::net::UnixListener::bind(&socket)
                .map_err(|error| format!("{}: {error}", socket.display()))?
        };
        // Nobody is let in who could be joined to a daemon.
        let daemon = Daemon {
            directory: runtime.clone(),
            program: PathBuf::new(),
            appeared: tokio::sync::watch::Sender::new(()),
        };
        let link = {
            let _inside = threads.enter();
            Link::new(
                runtime,
                files,
                secret,
                phone_name(name),
                daemon,
                Kind::Phone,
            )
        };
        let (ready, is_ready) = mpsc::channel();
        threads.spawn(Arc::clone(&link).run(control, move || {
            let _ = ready.send(());
        }));
        is_ready
            .recv()
            .map_err(|_| "the link ended as it started".to_owned())?;
        Ok(Self {
            link,
            threads: Some(threads),
        })
    }

    /// Lets go of the network while the application is out of sight, and
    /// takes it again when it comes back. The computers are told.
    pub fn rest(&self, rests: bool) {
        self.link.rest(rests);
    }

    /// The system says that the phone is on another network: iroh does not
    /// see it by itself on Android.
    pub fn network_changed(&self) {
        if let Some(threads) = &self.threads {
            let link = Arc::clone(&self.link);
            threads.spawn(async move { link.network_changed().await });
        }
    }
}

impl Drop for PhoneLink {
    fn drop(&mut self) {
        self.link.stop();
        if let Some(threads) = self.threads.take() {
            threads.shutdown_timeout(STOP_PATIENCE);
        }
    }
}

/// Whatever the file says: nothing of a phone is there to be reached.
fn lets_nobody_in(book: &mut Book) {
    book.accepting = false;
    book.offline = false;
    book.follow_relays_of_computers();
}

/// A name that can name a phone on a computer, from the one its maker or its
/// user gave it.
fn phone_name(name: &str) -> String {
    let mut plain = String::new();
    for character in name.chars() {
        if character.is_ascii_alphanumeric() || matches!(character, '.' | '_') {
            plain.push(character);
        } else if !plain.is_empty() && !plain.ends_with('-') {
            plain.push('-');
        }
    }
    plain.truncate(40);
    let plain = plain.trim_matches(['-', '.', '_']);
    if is_computer_name(plain) {
        plain.to_owned()
    } else {
        "phone".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_is_called_by_a_name_that_can_be_one() {
        for (given, called) in [
            ("Pixel 9 Pro", "Pixel-9-Pro"),
            ("Téléphone de Zoé", "T-l-phone-de-Zo"),
            ("  (x) ", "x"),
            ("電話", "phone"),
            ("", "phone"),
        ] {
            assert_eq!(phone_name(given), called, "{given:?}");
        }
        assert!(is_computer_name(&phone_name(&"long name ".repeat(20))));
    }
}
