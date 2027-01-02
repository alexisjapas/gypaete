//! The models that are on this computer, in `voice/` of the data directory,
//! and how they get there.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest as _, Sha256};

use crate::models::Model;

/// How long the other end is given to answer, and not to finish.
const PATIENCE: Duration = Duration::from_secs(30);

#[derive(Clone, Debug)]
pub(crate) struct Store {
    directory: PathBuf,
}

impl Store {
    pub(crate) fn new(data: &Path) -> Store {
        Store {
            directory: data.join("voice"),
        }
    }

    pub(crate) fn directory(&self) -> &Path {
        &self.directory
    }

    /// Where the model is, if it is on this computer. A file gets that name
    /// once all of it is there and was checked.
    pub(crate) fn path(&self, model: &Model) -> Option<PathBuf> {
        let path = self.directory.join(&model.file);
        path.is_file().then_some(path)
    }

    /// Takes the model away, and what there is of a download that was cut.
    /// `false` when there was nothing.
    pub(crate) fn remove(&self, model: &Model) -> io::Result<bool> {
        let mut any = false;
        for path in [self.directory.join(&model.file), self.part(model)] {
            match fs::remove_file(path) {
                Ok(()) => any = true,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(any)
    }

    fn part(&self, model: &Model) -> PathBuf {
        self.directory.join(format!("{}.part", model.file))
    }

    /// Downloads the model, from where an earlier download was cut if one
    /// was, and keeps it only if it is the one of the list, to the byte.
    /// `told` hears how many bytes are there.
    pub(crate) fn download(&self, model: &Model, told: &mut dyn FnMut(u64)) -> Result<(), String> {
        let failed = |error: &dyn std::fmt::Display| format!("{}: {error}", model.title);
        fs::create_dir_all(&self.directory).map_err(|error| failed(&error))?;
        let part = self.part(model);
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&part)
            .map_err(|error| failed(&error))?;
        // One at a time: two would write one after the other in it.
        file.try_lock()
            .map_err(|_| failed(&"it is being downloaded already"))?;
        let mut hash = Sha256::new();
        let mut there = take_in(&mut file, &mut hash).map_err(|error| failed(&error))?;
        if there > model.bytes {
            there = start_again(&mut file, &mut hash).map_err(|error| failed(&error))?;
        }
        if there < model.bytes {
            let mut asked = agent().get(&model.url);
            if there > 0 {
                asked = asked.header("Range", format!("bytes={there}-"));
            }
            let answer = asked.call().map_err(|error| failed(&error))?;
            // Whoever does not know how to go on sends it all.
            if there > 0 && answer.status() != 206 {
                there = start_again(&mut file, &mut hash).map_err(|error| failed(&error))?;
            }
            let mut body = answer.into_body().into_reader();
            let mut bytes = vec![0; 1 << 16];
            loop {
                told(there);
                let read = body.read(&mut bytes).map_err(|error| {
                    format!(
                        "{}. What is there is kept: ask again to go on",
                        failed(&error)
                    )
                })?;
                if read == 0 {
                    break;
                }
                there += read as u64;
                if there > model.bytes {
                    break;
                }
                hash.update(&bytes[..read]);
                file.write_all(&bytes[..read])
                    .map_err(|error| failed(&error))?;
            }
        }
        if there < model.bytes {
            return Err(failed(&"the download was cut. Ask again to go on"));
        }
        let hash: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if there > model.bytes || hash != model.sha256 {
            let _ = fs::remove_file(&part);
            return Err(failed(
                &"what was downloaded is not the model of the list, and was thrown away",
            ));
        }
        file.sync_all().map_err(|error| failed(&error))?;
        fs::rename(&part, self.directory.join(&model.file)).map_err(|error| failed(&error))
    }
}

/// Writes a file that only its user reads.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt as _;
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)
}

/// Takes in what the file has already, and says how much that is.
fn take_in(file: &mut File, hash: &mut Sha256) -> io::Result<u64> {
    let mut bytes = vec![0; 1 << 16];
    let mut there = 0;
    loop {
        let read = file.read(&mut bytes)?;
        if read == 0 {
            return Ok(there);
        }
        hash.update(&bytes[..read]);
        there += read as u64;
    }
}

fn start_again(file: &mut File, hash: &mut Sha256) -> io::Result<u64> {
    file.set_len(0)?;
    *hash = Sha256::new();
    Ok(0)
}

// What is downloaded is public, and checked against the list: that someone
// could read it in twenty years changes nothing.
#[expect(deprecated, reason = "no other provider is in the tree")]
fn agent() -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    // The name says nothing of the user, nor of what they use.
    ureq::Agent::config_builder()
        .tls_config(tls)
        .user_agent("gypaete-voice")
        .timeout_connect(Some(PATIENCE))
        .timeout_recv_response(Some(PATIENCE))
        .build()
        .into()
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    /// A server that answers one request after the other with `answers`, and
    /// gives back what it was asked for.
    fn serve(answers: Vec<Vec<u8>>) -> (String, thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("listen");
        let url = format!("http://{}/model", listener.local_addr().expect("address"));
        let asked = thread::spawn(move || {
            answers
                .into_iter()
                .map(|answer| {
                    let (mut stream, _) = listener.accept().expect("asked");
                    let mut asked = String::new();
                    let mut lines = BufReader::new(stream.try_clone().expect("read"));
                    while lines.read_line(&mut asked).expect("a line") > 2 {}
                    stream.write_all(&answer).expect("answer");
                    asked.to_lowercase()
                })
                .collect()
        });
        (url, asked)
    }

    fn answer(head: &str, length: usize, body: &[u8]) -> Vec<u8> {
        let mut answer =
            format!("HTTP/1.1 {head}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n")
                .into_bytes();
        answer.extend(body);
        answer
    }

    fn store(test: &str) -> Store {
        let directory =
            std::env::temp_dir().join(format!("gypaete-voice-{}-{test}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        Store::new(&directory)
    }

    fn model(url: String, whole: &[u8]) -> Model {
        let sha256 = Sha256::digest(whole);
        Model {
            url,
            bytes: whole.len() as u64,
            sha256: sha256.iter().map(|b| format!("{b:02x}")).collect(),
            ..crate::models::all()[0].clone()
        }
    }

    #[test]
    fn a_download_that_is_cut_goes_on_from_there() {
        let store = store("cut");
        let whole = b"what a model weighs";
        let (url, asked) = serve(vec![
            answer("200 OK", whole.len(), &whole[..6]),
            answer("206 Partial Content", whole.len() - 6, &whole[6..]),
        ]);
        let model = model(url, whole);

        let cut = store.download(&model, &mut |_| {}).expect_err("cut");
        assert!(cut.contains("go on"), "{cut}");
        assert_eq!(store.path(&model), None, "not all of it is there");
        let mut heard = Vec::new();
        store
            .download(&model, &mut |there| heard.push(there))
            .expect("the rest");
        assert_eq!(heard.first(), Some(&6), "it goes on");
        let path = store.path(&model).expect("there");
        assert_eq!(fs::read(path).expect("read"), whole);
        let asked = asked.join().expect("the server");
        assert!(!asked[0].contains("range:"), "{}", asked[0]);
        assert!(asked[1].contains("range: bytes=6-"), "{}", asked[1]);

        assert!(store.remove(&model).expect("removed"));
        assert!(!store.remove(&model).expect("nothing left"));
        let _ = fs::remove_dir_all(store.directory());
    }

    #[test]
    fn what_is_not_the_model_of_the_list_is_thrown_away() {
        let store = store("other");
        let (url, _asked) = serve(vec![
            answer("200 OK", 5, b"wrong"),
            answer("200 OK", 9, b"too long!"),
        ]);
        let model = model(url, b"right");
        for _ in 0..2 {
            let refused = store.download(&model, &mut |_| {}).expect_err("refused");
            assert!(refused.contains("not the model"), "{refused}");
            assert_eq!(store.path(&model), None);
            assert!(!store.part(&model).exists(), "nothing is left of it");
        }
        let _ = fs::remove_dir_all(store.directory());
    }

    #[test]
    fn a_server_that_cannot_go_on_is_taken_from_the_start() {
        let store = store("again");
        let whole = b"what a model weighs";
        let (url, _asked) = serve(vec![answer("200 OK", whole.len(), whole)]);
        let model = model(url, whole);
        fs::create_dir_all(store.directory()).expect("create");
        fs::write(store.part(&model), &whole[..4]).expect("a part");
        store.download(&model, &mut |_| {}).expect("all of it");
        assert!(store.path(&model).is_some());
        let _ = fs::remove_dir_all(store.directory());
    }
}
