//! The paired computers heard on the local network, by mDNS (ADR 0050).
//!
//! A computer that accepts announces itself under its key; every computer
//! listens, so that it finds the others where they are now. What is heard of
//! a computer that is not paired is ignored, and not even logged, unless it
//! waits to be paired: its name and the line it shows are then kept, for
//! "Pair with a computer" to list it (ADR 0062).
//!
//! Not tried yet: the tests run with `local_network` off, so that nothing
//! is sent beyond the computer they run on.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use iroh::Endpoint;
use iroh::address_lookup::{AddressLookup, EndpointData};
use iroh_mdns_address_lookup::{DiscoveryEvent, MdnsAddressLookup};
use n0_future::StreamExt as _;

use gypaete_proto::local::is_computer_name;

use crate::code::{Line, Secret, hex, unhex};
use crate::link::{Link, lock};

/// What the announcements are made under: `<key>._gypaete._udp.local`.
const SERVICE: &str = "gypaete";

/// How often the network is asked who is there, at least. swarm-discovery
/// asks every 0.7 s by default; a computer that comes on the network is
/// found later this way, and the network carries less.
const CADENCE: Duration = Duration::from_secs(5);

/// What iroh has of the local network: it announces this computer there, and
/// is told nothing of what is heard. Anybody there can announce anything
/// under the key of a paired computer, a relay of their choice included,
/// which iroh would contact. [`heard`] keeps the addresses alone, for the link
/// to dial.
#[derive(Debug)]
struct AnnounceOnly<L>(L);

// `resolve` is the one of the trait, which finds nothing.
impl<L: AddressLookup> AddressLookup for AnnounceOnly<L> {
    fn publish(&self, data: &EndpointData) {
        self.0.publish(data);
    }
}

/// Listens on the local network for as long as the returned task is not
/// aborted, and announces this computer there if it accepts.
pub(crate) fn listen(
    link: &Arc<Link>,
    endpoint: &Endpoint,
    announce: bool,
) -> Result<tokio::task::AbortHandle, String> {
    let mdns = MdnsAddressLookup::builder()
        .service_name(SERVICE)
        .advertise(announce)
        .discovery_cadence(CADENCE)
        .build(endpoint.id())
        .map_err(|error| format!("cannot listen on the local network: {error}"))?;
    endpoint
        .address_lookup()
        .map_err(|error| format!("cannot listen on the local network: {error}"))?
        .add(AnnounceOnly(mdns.clone()));
    let link = Arc::clone(link);
    let task = tokio::spawn(async move {
        let mut events = mdns.subscribe().await;
        while let Some(event) = events.next().await {
            heard(&link, event);
        }
    });
    Ok(task.abort_handle())
}

fn heard(link: &Link, event: DiscoveryEvent) {
    match event {
        DiscoveryEvent::Discovered { endpoint_info, .. } => {
            let key = endpoint_info.endpoint_id;
            let addresses: Vec<SocketAddr> = endpoint_info.ip_addrs().copied().collect();
            let Some(name) = link
                .book
                .borrow()
                .computer(&key)
                .map(|computer| computer.name.clone())
            else {
                // A computer that waits to be paired, or no longer does.
                let waits = endpoint_info
                    .user_data()
                    .and_then(|data| waiting(data.as_ref()))
                    .filter(|_| key != link.public());
                let changed = match waits {
                    Some((name, secret)) => {
                        let line = Line {
                            key,
                            addresses,
                            secret,
                        };
                        let entry = (name, line);
                        let before = lock(&link.pairable).insert(key, entry.clone());
                        before.as_ref() != Some(&entry)
                    }
                    None => lock(&link.pairable).remove(&key).is_some(),
                };
                if changed {
                    link.bump();
                }
                return;
            };
            let before = lock(&link.nearby).insert(key, addresses.clone());
            if before.as_ref() != Some(&addresses) {
                log::info!("heard {name} on the local network");
                link.bump();
            }
        }
        DiscoveryEvent::Expired { endpoint_id } => {
            let nearby = lock(&link.nearby).remove(&endpoint_id).is_some();
            let pairable = lock(&link.pairable).remove(&endpoint_id).is_some();
            if nearby || pairable {
                link.bump();
            }
        }
        _ => {}
    }
}

/// What a computer that waits to be paired announces, after its key and
/// addresses: the secret of the line it shows, and the name it offers.
const WAITING: &str = "gypaete-pairing:";

/// What this computer announces while it waits to be paired.
pub(crate) fn waiting_to_be_paired(secret: &Secret, name: &str) -> String {
    format!("{WAITING}{}:{name}", hex(secret))
}

/// The name and the secret a computer that waits to be paired announces.
fn waiting(announced: &str) -> Option<(String, Secret)> {
    let (secret, name) = announced.strip_prefix(WAITING)?.split_once(':')?;
    let secret = unhex(secret)?.try_into().ok()?;
    let name = if is_computer_name(name) {
        name.to_owned()
    } else {
        "computer".to_owned()
    };
    Some((name, secret))
}

#[cfg(test)]
mod tests {
    use iroh::address_lookup::{EndpointInfo, Error, Item};
    use iroh::{EndpointId, SecretKey};
    use n0_future::boxed::BoxStream;

    use super::*;

    /// Finds every computer at a relay, as somebody can announce it.
    #[derive(Debug)]
    struct Anything;

    impl AddressLookup for Anything {
        fn resolve(&self, key: EndpointId) -> Option<BoxStream<Result<Item, Error>>> {
            let relay = "https://chosen.example.org".parse().expect("a relay");
            let info = EndpointInfo::new(key).with_relay_url(relay);
            Some(Box::pin(n0_future::stream::iter([Ok(Item::new(
                info, "anybody", None,
            ))])))
        }
    }

    #[test]
    fn iroh_is_told_nothing_of_what_is_announced_on_the_local_network() {
        let key = SecretKey::from_bytes(&[7; 32]).public();
        assert!(Anything.resolve(key).is_some());
        assert!(AnnounceOnly(Anything).resolve(key).is_none());
    }

    #[test]
    fn what_a_computer_that_waits_to_be_paired_announces_is_read_back() {
        let secret = [7; 16];
        let announced = waiting_to_be_paired(&secret, "laptop");
        assert!(announced.len() <= 245, "it fits in what mDNS carries");
        assert_eq!(waiting(&announced), Some(("laptop".to_owned(), secret)));
        assert_eq!(
            waiting(&announced.replace("laptop", "../etc")),
            Some(("computer".to_owned(), secret))
        );
        assert_eq!(waiting(""), None);
        assert_eq!(waiting("gypaete-pairing:00:laptop"), None);
    }
}
