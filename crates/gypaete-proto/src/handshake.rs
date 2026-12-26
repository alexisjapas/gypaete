//! Opening a connection: both sides agree on a protocol version, or part
//! ways with a reason.
//!
//! The two ends of a connection are upgraded independently, so each says
//! which versions it speaks and they use the highest one they share. This
//! exchange is the only part of the protocols that can never change.

use std::fmt;
use std::io::{Read, Write};

use crate::framing::{ProtocolError, read_proto, write_proto};
use crate::wire;

/// Which of the two protocols a connection speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Protocol {
    /// Between a client and the daemon.
    Client,
    /// Between the daemon and the host process of a session.
    Host,
}

impl Protocol {
    /// The versions of this protocol that this build speaks.
    pub const fn versions(self) -> Versions {
        match self {
            Protocol::Client => Versions { min: 1, max: 1 },
            Protocol::Host => Versions { min: 1, max: 1 },
        }
    }

    fn to_wire(self) -> wire::Protocol {
        match self {
            Protocol::Client => wire::Protocol::Client,
            Protocol::Host => wire::Protocol::Host,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Protocol::Client => "client",
            Protocol::Host => "host",
        }
    }
}

/// A range of protocol versions, both ends included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Versions {
    pub min: u32,
    pub max: u32,
}

impl Versions {
    /// The highest version in both ranges.
    fn highest_shared(self, other: Versions) -> Option<u32> {
        let version = self.max.min(other.max);
        (version >= self.min && version >= other.min).then_some(version)
    }
}

impl fmt::Display for Versions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.min == self.max {
            write!(f, "version {}", self.min)
        } else {
            write!(f, "versions {} to {}", self.min, self.max)
        }
    }
}

/// What a handshake established.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    /// The protocol version both sides speak from now on.
    pub version: u32,
    /// Name and version of the program at the other end, for logs.
    pub software: String,
    /// Which build of that program it is, as the side that accepted the
    /// connection told it (see [`crate::local::build_of`]). Empty when it
    /// was not told: by a program that tells none, by one too old to, and
    /// always for the side that connected.
    pub build: String,
    /// The builds whose place that build took, as it told them: the one it
    /// replaced, then those that one had replaced, the last one first.
    /// Empty like `build`.
    pub replaced: Vec<String>,
}

/// What the side that accepts a connection says of itself.
#[derive(Clone, Copy, Debug)]
pub struct Told<'a> {
    /// Name and version of the program, for logs and error messages.
    pub software: &'a str,
    /// Which build of that program it is; empty to tell none.
    pub build: &'a str,
    /// The builds whose place it took.
    pub replaced: &'a [String],
}

impl<'a> Told<'a> {
    /// A program that tells no build.
    pub const fn software(software: &'a str) -> Self {
        Self {
            software,
            build: "",
            replaced: &[],
        }
    }
}

/// Opens a connection from the side that connected.
pub fn connect<S: Read + Write>(
    stream: &mut S,
    protocol: Protocol,
    software: &str,
) -> Result<Peer, ProtocolError> {
    connect_with(stream, protocol, protocol.versions(), software, false)
}

/// The same as a client that has no daemon started for it: when none runs
/// where the connection is carried to, the answer comes once one does.
pub fn connect_waiting<S: Read + Write>(
    stream: &mut S,
    protocol: Protocol,
    software: &str,
) -> Result<Peer, ProtocolError> {
    connect_with(stream, protocol, protocol.versions(), software, true)
}

/// Whether the client that opened a connection with these bytes, its first
/// message whole, waits for a daemon rather than have one started. For a
/// program that carries connections, as [`refusal`] is.
pub fn waits_for_daemon(first: &[u8]) -> bool {
    let mut first = first;
    read_proto::<_, wire::Hello>(&mut first, &mut Vec::new())
        .is_ok_and(|hello| hello.waits_for_daemon)
}

/// Opens a connection from the side that accepted it, which tells the
/// other side what `told` says of it.
pub fn accept<S: Read + Write>(
    stream: &mut S,
    protocol: Protocol,
    told: Told<'_>,
) -> Result<Peer, ProtocolError> {
    accept_with(stream, protocol, protocol.versions(), told)
}

fn connect_with<S: Read + Write>(
    stream: &mut S,
    protocol: Protocol,
    versions: Versions,
    software: &str,
    waits_for_daemon: bool,
) -> Result<Peer, ProtocolError> {
    let mut buffer = Vec::new();
    let hello = wire::Hello {
        protocol: protocol.to_wire() as i32,
        min_version: versions.min,
        max_version: versions.max,
        software: software.to_owned(),
        waits_for_daemon,
    };
    write_proto(stream, &mut buffer, &hello)?;

    let reply: wire::HelloReply = read_proto(stream, &mut buffer)?;
    match reply.result {
        Some(wire::hello_reply::Result::Version(version))
            if version >= versions.min && version <= versions.max =>
        {
            Ok(Peer {
                version,
                software: reply.software,
                build: reply.build,
                replaced: reply.replaced,
            })
        }
        Some(wire::hello_reply::Result::Version(version)) => Err(ProtocolError::malformed(
            format!("the other side chose version {version}, which was not offered"),
        )),
        Some(wire::hello_reply::Result::Refused(reason)) => Err(ProtocolError::Refused(reason)),
        None => Err(ProtocolError::malformed("empty answer to the handshake")),
    }
}

fn accept_with<S: Read + Write>(
    stream: &mut S,
    protocol: Protocol,
    versions: Versions,
    told: Told<'_>,
) -> Result<Peer, ProtocolError> {
    let Told {
        software,
        build,
        replaced,
    } = told;
    let mut buffer = Vec::new();
    let hello: wire::Hello = read_proto(stream, &mut buffer)?;

    let refusal = if hello.protocol != protocol.to_wire() as i32 {
        Some(format!(
            "this is the {} protocol of {software}, and {} speaks another one",
            protocol.name(),
            describe(&hello.software),
        ))
    } else {
        let theirs = Versions {
            min: hello.min_version,
            max: hello.max_version,
        };
        match versions.highest_shared(theirs) {
            Some(version) => {
                let reply = wire::HelloReply {
                    result: Some(wire::hello_reply::Result::Version(version)),
                    software: software.to_owned(),
                    build: build.to_owned(),
                    replaced: replaced.to_vec(),
                };
                write_proto(stream, &mut buffer, &reply)?;
                return Ok(Peer {
                    version,
                    software: hello.software,
                    build: String::new(),
                    replaced: Vec::new(),
                });
            }
            None => Some(format!(
                "{software} speaks {versions} of the {} protocol, and {} speaks {theirs}: \
                 one of the two has to be upgraded",
                protocol.name(),
                describe(&hello.software),
            )),
        }
    };

    let reason = refusal.unwrap_or_default();
    let reply = wire::HelloReply {
        result: Some(wire::hello_reply::Result::Refused(reason.clone())),
        software: software.to_owned(),
        build: build.to_owned(),
        replaced: replaced.to_vec(),
    };
    write_proto(stream, &mut buffer, &reply)?;
    Err(ProtocolError::Refused(reason))
}

/// The answer to a `Hello` that refuses the connection and says why, as the
/// bytes to write after it: for a program that carries connections to a
/// daemon and has none to carry this one to, such as the link of ADR 0050
/// when the other computer does not answer. The side that connected reads
/// it as [`ProtocolError::Refused`] with `reason`.
pub fn refusal(software: &str, reason: &str) -> Vec<u8> {
    let reply = wire::HelloReply {
        result: Some(wire::hello_reply::Result::Refused(reason.to_owned())),
        software: software.to_owned(),
        build: String::new(),
        replaced: Vec::new(),
    };
    let (mut bytes, mut buffer) = (Vec::new(), Vec::new());
    // Writing to memory fails only for a message larger than any frame,
    // which a reason in words is not; it is then cut to nothing.
    if write_proto(&mut bytes, &mut buffer, &reply).is_err() {
        bytes.clear();
    }
    bytes
}

fn describe(software: &str) -> &str {
    if software.is_empty() {
        "the other program"
    } else {
        software
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixStream;
    use std::thread;

    use super::*;

    /// Runs both sides of a handshake over a real socket pair.
    fn handshake(
        connecting: (Protocol, Versions),
        accepting: (Protocol, Versions),
    ) -> (Result<Peer, ProtocolError>, Result<Peer, ProtocolError>) {
        let (mut near, mut far) = UnixStream::pair().expect("socket pair");
        let acceptor = thread::spawn(move || {
            let told = Told {
                software: "daemon 2.0",
                build: "build 7",
                replaced: &["build 6".to_owned(), "build 4".to_owned()],
            };
            accept_with(&mut far, accepting.0, accepting.1, told)
        });
        let connected = connect_with(&mut near, connecting.0, connecting.1, "client 1.0", false);
        (connected, acceptor.join().expect("acceptor thread"))
    }

    const fn versions(min: u32, max: u32) -> Versions {
        Versions { min, max }
    }

    #[test]
    fn both_sides_settle_on_the_highest_shared_version() {
        let (connected, accepted) = handshake(
            (Protocol::Client, versions(1, 3)),
            (Protocol::Client, versions(2, 5)),
        );
        assert_eq!(
            connected.expect("connect"),
            Peer {
                version: 3,
                software: "daemon 2.0".to_owned(),
                // Told by the side that accepted, and only by it.
                build: "build 7".to_owned(),
                replaced: vec!["build 6".to_owned(), "build 4".to_owned()],
            }
        );
        assert_eq!(
            accepted.expect("accept"),
            Peer {
                version: 3,
                software: "client 1.0".to_owned(),
                build: String::new(),
                replaced: Vec::new(),
            }
        );
    }

    #[test]
    fn this_build_can_talk_to_itself() {
        for protocol in [Protocol::Client, Protocol::Host] {
            let (connected, accepted) = handshake(
                (protocol, protocol.versions()),
                (protocol, protocol.versions()),
            );
            assert_eq!(connected.expect("connect").version, protocol.versions().max);
            assert_eq!(accepted.expect("accept").version, protocol.versions().max);
        }
    }

    #[test]
    fn versions_that_do_not_overlap_are_refused_with_a_reason() {
        let (connected, accepted) = handshake(
            (Protocol::Client, versions(1, 2)),
            (Protocol::Client, versions(3, 4)),
        );
        let Err(ProtocolError::Refused(reason)) = connected else {
            panic!("expected a refusal, got {connected:?}");
        };
        assert_eq!(
            reason,
            "daemon 2.0 speaks versions 3 to 4 of the client protocol, and client 1.0 speaks \
             versions 1 to 2: one of the two has to be upgraded"
        );
        assert!(matches!(accepted, Err(ProtocolError::Refused(_))));
    }

    #[test]
    fn the_wrong_protocol_is_refused() {
        let (connected, accepted) = handshake(
            (Protocol::Client, versions(1, 1)),
            (Protocol::Host, versions(1, 1)),
        );
        assert!(matches!(connected, Err(ProtocolError::Refused(_))));
        assert!(matches!(accepted, Err(ProtocolError::Refused(_))));
    }

    #[test]
    fn a_program_that_carries_connections_knows_which_wait_for_a_daemon() {
        for waits in [false, true] {
            let mut first = Vec::new();
            let hello = wire::Hello {
                software: "client 1.0".to_owned(),
                waits_for_daemon: waits,
                ..wire::Hello::default()
            };
            write_proto(&mut first, &mut Vec::new(), &hello).expect("in memory");
            assert_eq!(waits_for_daemon(&first), waits);
        }
        assert!(!waits_for_daemon(b"something else"));
    }

    #[test]
    fn a_program_that_carries_connections_can_refuse_one() {
        use std::io::Read as _;

        let (mut near, mut far) = UnixStream::pair().expect("socket pair");
        let carrier = thread::spawn(move || {
            // Only the length of the `Hello` is read, and what it says.
            let mut length = [0; 4];
            far.read_exact(&mut length).expect("length");
            let mut hello = vec![0; u32::from_le_bytes(length) as usize];
            far.read_exact(&mut hello).expect("hello");
            far.write_all(&refusal("gypaete-link", "desktop does not answer"))
                .expect("refuse");
        });
        let result = connect(&mut near, Protocol::Client, "client");
        carrier.join().expect("carrier");
        let Err(ProtocolError::Refused(reason)) = result else {
            panic!("expected a refusal, got {result:?}");
        };
        assert_eq!(reason, "desktop does not answer");
    }

    #[test]
    fn a_side_that_hangs_up_is_reported_as_closed() {
        let (mut near, far) = UnixStream::pair().expect("socket pair");
        drop(far);
        let result = accept(&mut near, Protocol::Client, Told::software("daemon"));
        assert!(matches!(result, Err(ProtocolError::Closed)));
    }
}
