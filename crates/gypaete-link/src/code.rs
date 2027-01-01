//! What pairing computes (ADR 0051): the six digits both computers show,
//! the commitment that keeps anyone between them from choosing those
//! digits, and the line of text that is carried from one to the other when
//! they share no local network.
//!
//! The six digits are the numeric comparison of Bluetooth and the short
//! authentication string of ZRTP: they are made from the keys of both ends,
//! as each end saw them in the handshake, and from a random number of each.
//! The end that joins sends a hash of its number before it learns the
//! other's, and the end that was asked sends its number before it learns
//! the one of the end that joins: neither, nor anyone between them, can
//! choose numbers that make the digits come out the same.

use std::fmt;
use std::net::SocketAddr;

use iroh::{PublicKey, RelayUrl};
use sha2::{Digest as _, Sha256};

use crate::relay;

/// A random number of one end, used once.
pub(crate) type Nonce = [u8; 32];

/// What a line of text starts with.
const LINE_PREFIX: &str = "gypaete-pair:";

/// A random number from the operating system.
pub(crate) fn nonce() -> Result<Nonce, String> {
    let mut nonce = [0; 32];
    getrandom::fill(&mut nonce).map_err(|error| format!("no random number: {error}"))?;
    Ok(nonce)
}

/// What the end that joins sends of its number before it learns the other.
pub(crate) fn commitment(nonce: &Nonce) -> [u8; 32] {
    Sha256::new()
        .chain_update(b"gypaete pairing commitment\0")
        .chain_update(nonce)
        .finalize()
        .into()
}

/// The six digits both ends show. `asked` is the end that was asked to be
/// paired, `joining` the one that connected to it.
pub(crate) fn digits(
    asked: &PublicKey,
    joining: &PublicKey,
    asked_nonce: &Nonce,
    joining_nonce: &Nonce,
) -> Code {
    let hash: [u8; 32] = Sha256::new()
        .chain_update(b"gypaete pairing code 1\0")
        .chain_update(asked.as_bytes())
        .chain_update(joining.as_bytes())
        .chain_update(asked_nonce)
        .chain_update(joining_nonce)
        .finalize()
        .into();
    let mut first = [0; 8];
    first.copy_from_slice(&hash[..8]);
    // 2^64 is so much larger than a million that every code is as likely.
    Code((u64::from_be_bytes(first) % 1_000_000) as u32)
}

/// Six digits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Code(u32);

impl fmt::Display for Code {
    /// In two groups of three, which are read more easily than six.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:03} {:03}", self.0 / 1000, self.0 % 1000)
    }
}

/// The secret of a line of text, which only the end that showed it and
/// whoever was given the line know.
pub(crate) type Secret = [u8; 16];

pub(crate) fn secret() -> Result<Secret, String> {
    let mut secret = [0; 16];
    getrandom::fill(&mut secret).map_err(|error| format!("no random number: {error}"))?;
    Ok(secret)
}

/// Compares two secrets in a time that does not depend on where they
/// differ.
pub(crate) fn same_secret(one: &Secret, other: &Secret) -> bool {
    one.iter().zip(other).fold(0, |acc, (a, b)| acc | (a ^ b)) == 0
}

/// What the computer that is asked shows when the two share no local
/// network: its key, where it accepts, and a secret that ends with the two
/// minutes. About a hundred characters, to carry to the other by any means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) key: PublicKey,
    pub(crate) addresses: Vec<SocketAddr>,
    /// The relays it is at, in the code a phone reads, which may be on
    /// another network (ADR 0070). They are written among the addresses, and
    /// a version that does not know them leaves them out.
    pub(crate) relays: Vec<RelayUrl>,
    pub(crate) secret: Secret,
}

impl fmt::Display for Line {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let addresses = self.addresses.iter().map(ToString::to_string);
        let relays = self.relays.iter().map(ToString::to_string);
        let addresses: Vec<String> = addresses.chain(relays).collect();
        write!(
            f,
            "{LINE_PREFIX}{}@{}#{}",
            self.key.to_z32(),
            addresses.join(","),
            hex(&self.secret)
        )
    }
}

impl std::str::FromStr for Line {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let not = || "this is not a line that `gypaete pair` showed".to_owned();
        let rest = text.trim().strip_prefix(LINE_PREFIX).ok_or_else(not)?;
        let (rest, secret) = rest.rsplit_once('#').ok_or_else(not)?;
        let (key, addresses) = rest.split_once('@').ok_or_else(not)?;
        let key = PublicKey::from_z32(key).map_err(|_| not())?;
        let relays = addresses
            .split(',')
            .filter(|relay| relay.contains("://"))
            .filter_map(|relay| relay::parse(relay).ok())
            .take(relay::MOST)
            .collect();
        let addresses = addresses
            .split(',')
            .filter(|address| !address.is_empty())
            // One of a kind that a later version adds is left out.
            .filter_map(|address| address.parse().ok())
            .collect();
        let secret = unhex(secret)
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or_else(not)?;
        Ok(Self {
            key,
            addresses,
            relays,
            secret,
        })
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use iroh::SecretKey;

    use super::*;

    #[test]
    fn both_ends_show_the_same_digits_from_the_same_keys_and_numbers() {
        let (asked, joining) = (
            SecretKey::generate().public(),
            SecretKey::generate().public(),
        );
        let (one, two) = (nonce().expect("a number"), nonce().expect("a number"));
        let code = digits(&asked, &joining, &one, &two);
        assert_eq!(code, digits(&asked, &joining, &one, &two));
        assert_eq!(code.to_string().len(), 7);
        assert_eq!(Code(42).to_string(), "000 042");
        assert_eq!(Code(123_456).to_string(), "123 456");

        // Anyone between the two has keys of their own, and each end then
        // computes with another key than the other: the digits differ, but
        // for one chance in a million.
        let stranger = SecretKey::generate().public();
        assert_ne!(code, digits(&stranger, &joining, &one, &two));
        assert_ne!(code, digits(&asked, &stranger, &one, &two));
        // The order of the ends counts.
        assert_ne!(code, digits(&joining, &asked, &two, &one));
    }

    #[test]
    fn a_number_is_not_the_one_committed_to() {
        let one = nonce().expect("a number");
        let other = nonce().expect("a number");
        assert_ne!(one, other);
        assert_eq!(commitment(&one), commitment(&one));
        assert_ne!(commitment(&one), commitment(&other));
    }

    #[test]
    fn a_line_is_read_as_it_was_shown() {
        let line = Line {
            key: SecretKey::generate().public(),
            addresses: vec![
                "192.168.1.20:7393".parse().expect("an address"),
                "[fe80::1]:7393".parse().expect("an address"),
            ],
            relays: Vec::new(),
            secret: secret().expect("a secret"),
        };
        let shown = line.to_string();
        assert!(shown.len() < 160, "{shown}");
        assert_eq!(shown.parse::<Line>(), Ok(line.clone()));
        assert_eq!(format!("  {shown}\n").parse::<Line>(), Ok(line));

        for broken in [
            "",
            "gypaete-pair:",
            "gypaete-pair:nokey@1.2.3.4:5#00",
            &shown.replace('#', "%"),
            &shown[..shown.len() - 2],
            &shown.replacen("gypaete-pair:", "", 1),
        ] {
            assert!(broken.parse::<Line>().is_err(), "{broken}");
        }
    }

    #[test]
    fn secrets_are_compared_whole() {
        let one = secret().expect("a secret");
        let mut other = one;
        assert!(same_secret(&one, &other));
        other[15] ^= 1;
        assert!(!same_secret(&one, &other));
        assert_eq!(unhex(&hex(&one)).as_deref(), Some(&one[..]));
        assert_eq!(unhex("0g"), None);
        assert_eq!(unhex("abc"), None);
    }
}
