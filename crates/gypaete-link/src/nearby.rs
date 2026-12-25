//! The paired computers heard on the local network, by mDNS (ADR 0050).
//!
//! A computer that accepts announces itself under its key; every computer
//! listens, so that it finds the others where they are now. What is heard of
//! a computer that is not paired is ignored: it is not even logged.
//!
//! Not tried yet: the tests run with `local_network` off, so that nothing
//! is sent beyond the computer they run on.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use iroh::Endpoint;
use iroh_mdns_address_lookup::{DiscoveryEvent, MdnsAddressLookup};
use n0_future::StreamExt as _;

use crate::link::{Link, lock};

/// What the announcements are made under: `<key>._gypaete._udp.local`.
const SERVICE: &str = "gypaete";

/// How often the network is asked who is there, at least. swarm-discovery
/// asks every 0.7 s by default; a computer that comes on the network is
/// found later this way, and the network carries less.
const CADENCE: Duration = Duration::from_secs(5);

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
        .add(mdns.clone());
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
            let Some(name) = link
                .book
                .borrow()
                .computer(&key)
                .map(|computer| computer.name.clone())
            else {
                return;
            };
            let addresses: Vec<SocketAddr> = endpoint_info.ip_addrs().copied().collect();
            let before = lock(&link.nearby).insert(key, addresses.clone());
            if before.as_ref() != Some(&addresses) {
                log::info!("heard {name} on the local network");
                link.bump();
            }
        }
        DiscoveryEvent::Expired { endpoint_id }
            if lock(&link.nearby).remove(&endpoint_id).is_some() =>
        {
            link.bump();
        }
        _ => {}
    }
}
