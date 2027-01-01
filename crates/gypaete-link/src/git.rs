//! Git, carried between two computers (ADR 0053): `git upload-pack`, which
//! only reads, run in a repository the daemon of this computer knows, for
//! the `git fetch` of a paired one.
//!
//! The other computer names the repository, and never a directory: where it
//! is, and which branch is its main one, are what the daemon of this
//! computer says at that moment. Nothing here can write to a repository.
//!
//! Each fetch has a connection of its own, on a protocol of its own, with
//! one stream: a line of JSON that names the repository, one that says
//! `ok` or why not, then the bytes of git.

use std::io;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;

use gypaete_client::Client;
use gypaete_git::serve_branch;
use iroh::endpoint::{Connection, RecvStream, SendStream};
use serde_json::json;
use tokio::io::{
    AsyncBufRead, AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _, BufReader,
};
use tokio::process::{Child, Command};

use crate::SOFTWARE;
use crate::bridge::Daemon;
use crate::lines::{self, text};
use crate::link::{Link, close, code};

/// The protocol of two links that carry git.
pub(crate) const GIT_ALPN: &[u8] = b"gypaete/git/1";

/// How much is kept of what git says of an error.
const SAID: u64 = 4096;

/// Serves the one stream of a connection of the paired computer that this
/// one calls `computer`.
pub(crate) async fn serve(link: Arc<Link>, connection: Connection, computer: String) {
    let Ok((send, recv)) = connection.accept_bi().await else {
        return;
    };
    tokio::select! {
        () = answer(&link.daemon, &computer, send, BufReader::new(recv)) => {}
        // It is forgotten, or gone: git ends with the stream.
        _ = connection.closed() => return,
    }
    // The other end closes it, once it has read everything.
    connection.closed().await;
}

async fn answer(
    daemon: &Daemon,
    computer: &str,
    mut send: SendStream,
    mut recv: BufReader<RecvStream>,
) {
    let Ok(Some(request)) = lines::read(&mut recv).await else {
        return;
    };
    let repository = text(&request, "repository").unwrap_or_default().to_owned();
    let served = async {
        let (path, branch) = place(daemon, repository.clone()).await?;
        start(&path, &branch).map_err(|error| format!("git cannot be run: {error}"))
    }
    .await;
    let mut git = match served {
        Ok(git) => git,
        Err(why) => {
            log::info!("{computer} cannot fetch {repository:?}: {why}");
            let _ = lines::write(&mut send, &json!({ "error": why })).await;
            let _ = send.finish();
            return;
        }
    };
    log::info!("{computer} fetches {repository}");
    if lines::write(&mut send, &json!({"ok": true})).await.is_err() {
        return;
    }
    if let (Some(input), Some(output)) = (git.stdin.take(), git.stdout.take()) {
        carry(recv, input, output, &mut send).await;
    }
    let _ = send.finish();
    let mut said = String::new();
    if let Some(errors) = git.stderr.take() {
        let _ = errors.take(SAID).read_to_string(&mut said).await;
    }
    match git.wait().await {
        Ok(status) if status.success() => {}
        Ok(_) => log::warn!(
            "git did not serve {repository} to {computer}: {}",
            said.trim()
        ),
        Err(error) => log::warn!("cannot tell how git ended: {error}"),
    }
}

/// Where the repository of that name is on this computer, and its main
/// branch, as the daemon says.
async fn place(daemon: &Daemon, repository: String) -> Result<(PathBuf, String), String> {
    // None is started for it: the user may have stopped it since the other
    // computer heard that there is something to fetch.
    if daemon.running().await?.is_none() {
        return Err("no daemon runs there".to_owned());
    }
    let socket = daemon.directory.daemon_socket();
    let asked = tokio::task::spawn_blocking(move || {
        let client = Client::connect(&socket, &SOFTWARE, |_| {})?;
        client.list_mains(false)
    });
    let mains = asked
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("the daemon does not say where its repositories are: {error}"))?;
    let main = mains
        .into_iter()
        .find(|main| main.repository == repository)
        .ok_or_else(|| format!("no repository is called {repository}"))?;
    if main.branch.is_empty() {
        return Err(format!("{repository} is on no branch"));
    }
    Ok((PathBuf::from(main.path), main.branch))
}

fn start(path: &std::path::Path, branch: &str) -> io::Result<Child> {
    let mut command = Command::from(serve_branch(path, branch));
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
}

/// Copies both ways until what is served has ended: the side that asks is
/// done talking before it has read everything.
async fn carry<R, I, O, W>(mut asks: R, mut input: I, mut output: O, answers: &mut W)
where
    R: AsyncRead + Unpin,
    I: AsyncWrite + Unpin,
    O: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let up = async move {
        let _ = tokio::io::copy(&mut asks, &mut input).await;
        let _ = input.shutdown().await;
        // Ends the input of what is served, which goes on answering.
        drop(input);
        std::future::pending::<()>().await;
    };
    let down = async {
        let _ = tokio::io::copy(&mut output, answers).await;
    };
    tokio::select! {
        () = up => {}
        () = down => {}
    }
}

/// Fetches from the repository `repository` of `computer`, for the git of
/// this computer that asked for it on the socket of the link: a line that
/// says `ok` or why not, then the bytes of git.
pub(crate) async fn ask<R, W>(
    link: Arc<Link>,
    read: R,
    mut write: W,
    computer: &str,
    repository: &str,
) where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let connection = match link.connect_for_git(computer).await {
        Ok(connection) => connection,
        Err(why) => {
            let _ = lines::write(&mut write, &json!({ "error": why })).await;
            return;
        }
    };
    let asked = async {
        let (mut send, recv) = connection.open_bi().await.map_err(io::Error::other)?;
        lines::write(&mut send, &json!({ "repository": repository })).await?;
        let mut recv = BufReader::new(recv);
        let answer = lines::read(&mut recv).await?;
        Ok::<_, io::Error>((send, recv, answer.unwrap_or_default()))
    };
    let (send, recv, answer) = match asked.await {
        Ok(asked) => asked,
        Err(error) => {
            let why = connection.close_reason().map_or_else(
                || format!("{computer} hung up: {error}"),
                |reason| crate::link::refused(computer, &reason),
            );
            let _ = lines::write(&mut write, &json!({ "error": why })).await;
            return;
        }
    };
    let served = answer.get("ok").is_some();
    let answer = match text(&answer, "error") {
        _ if served => json!({"ok": true}),
        Some(why) => json!({ "error": format!("{computer}: {why}") }),
        None => json!({ "error": format!("{computer} does not answer as expected") }),
    };
    if lines::write(&mut write, &answer).await.is_ok() && served {
        tokio::select! {
            () = carry(read, send, recv, &mut write) => {}
            _ = connection.closed() => {}
        }
    }
    let _ = write.shutdown().await;
    connection.close(code(close::DONE), b"done");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn what_is_served_is_read_to_its_end_after_the_other_side_is_done() {
        let (input, mut served) = tokio::io::duplex(64);
        let (mut serving, output) = tokio::io::duplex(64);
        let server = tokio::spawn(async move {
            let mut asked = Vec::new();
            served.read_to_end(&mut asked).await.expect("asked");
            assert_eq!(asked, b"want");
            // More than any buffer in between holds.
            serving.write_all(&[7; 1000]).await.expect("answer");
        });
        let mut answers = Vec::new();
        carry(&b"want"[..], input, output, &mut answers).await;
        assert_eq!(answers, [7; 1000]);
        server.await.expect("served");
    }
}
