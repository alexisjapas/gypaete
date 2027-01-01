//! The relays through which the paired computers reach each other from
//! other networks (ADR 0068 and 0069): which one this computer waits at.
//!
//! The list has an order, which iroh would not follow: it is given one
//! relay at a time, the first of the list that answers. The next one is
//! taken when it fails, and the first is gone back to once it works again.
//! What says so is what iroh says of its connection to the relay, a change
//! of the network, and a wait that doubles up to an hour, only while the
//! first relay is not the one that is used.

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::time::Duration;

use iroh::dns::{BoxIter, DnsError, DnsResolver, FallbackMode, Resolver, TxtRecordData};
use iroh::endpoint::{NetReportConfig, presets};
use iroh::{
    Endpoint, EndpointAddr, RelayConfig, RelayMap, RelayMode, RelayUrl, SecretKey, Watcher as _,
};
use n0_future::boxed::BoxFuture;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::book::Book;
use crate::link::{Link, is_of_here};

/// What stands for the public relays in the list the user types.
pub(crate) const PUBLIC: &str = "public";

/// How many relays a list holds at most, one that another computer tells
/// included.
pub(crate) const MOST: usize = 8;

/// How long a relay is given to answer before the next one is taken.
const PATIENCE: Duration = Duration::from_secs(10);

/// How long a relay that was lost is given to come back, as one that is
/// restarted or a network that changes, before the next one is taken.
const GRACE: Duration = Duration::from_secs(3);

/// How long a relay keeps this computer connected, at least, when all is
/// well. One that hangs up sooner did not work.
const STEADY: Duration = Duration::from_secs(30);

/// How many times in a row a relay hangs up sooner than that before it is
/// left: one that lets in and cuts off at once would otherwise never be.
const CUTS: u32 = 3;

/// How many times the wait doubles before the first relays of the list are
/// tried again while another is used, or none, without any other reason:
/// after one minute, then two, then four, and so on, then about every hour. A
/// change of the network, or the loss of a relay that worked, begins it
/// again.
const DOUBLED: u32 = 6;

/// The first of these waits. The tests of a debug build shorten it.
fn first_wait() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(milliseconds) = std::env::var("GYPAETE_LINK_RELAY_WAIT_MS")
        .ok()
        .and_then(|milliseconds| milliseconds.parse().ok())
    {
        return Duration::from_millis(milliseconds);
    }
    Duration::from_secs(60)
}

/// The public relays of number 0, who make iroh: the European one first,
/// which is the nearest of the owner's (ADR 0069).
pub(crate) fn public() -> Vec<RelayUrl> {
    use iroh::defaults::prod::{
        AP_RELAY_HOSTNAME, EU_RELAY_HOSTNAME, NA_EAST_RELAY_HOSTNAME, NA_WEST_RELAY_HOSTNAME,
    };
    [
        EU_RELAY_HOSTNAME,
        NA_EAST_RELAY_HOSTNAME,
        NA_WEST_RELAY_HOSTNAME,
        AP_RELAY_HOSTNAME,
    ]
    .iter()
    .filter_map(|host| parse(&format!("https://{host}")).ok())
    .collect()
}

/// A relay from its address: `https://` and a name. Without TLS, only one of
/// this computer itself, as the tests have.
pub(crate) fn parse(text: &str) -> Result<RelayUrl, String> {
    let not = |why: &str| format!("{text:?} is not the address of a relay: {why}");
    let url: RelayUrl = text
        .trim()
        .parse()
        .map_err(|_| not("it looks like https://relay.example.org"))?;
    let Some(host) = url.host_str() else {
        return Err(not("it names no computer"));
    };
    let is_here = host
        .trim_matches(['[', ']'])
        .parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback());
    match url.scheme() {
        "https" => {}
        "http" if is_here => {}
        _ => return Err(not("it has to start with https://")),
    }
    // The longest name there is.
    if host.len() > 253 {
        return Err(not("its name is too long"));
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || !matches!(url.path(), "" | "/")
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(not("it is https:// and a name, and nothing after"));
    }
    Ok(url)
}

/// A list of relays, from what the user typed or another computer told:
/// each once, and `public` for the public ones.
pub(crate) fn list<'a>(texts: impl IntoIterator<Item = &'a str>) -> Result<Vec<RelayUrl>, String> {
    let mut list: Vec<RelayUrl> = Vec::new();
    for text in texts {
        let more = if text == PUBLIC {
            public()
        } else {
            vec![parse(text)?]
        };
        for url in more {
            if !list.contains(&url) {
                list.push(url);
            }
        }
    }
    if list.len() > MOST {
        return Err(format!("a list holds {MOST} relays at most"));
    }
    Ok(list)
}

/// Whether the relay `url`, which another computer says it is at, may be
/// contacted: anywhere on the Internet, but on the network of this computer
/// or on this computer itself only when the user has it in the list, `own`.
/// Otherwise a paired computer would choose what this one asks there.
///
/// A name that only its DNS sends there is not seen here.
pub(crate) fn may_be_asked(url: &RelayUrl, own: &[RelayUrl]) -> bool {
    own.contains(url) || url.host_str().is_some_and(|host| !is_near(host))
}

/// Whether a host is of this computer or of the networks around it.
fn is_near(host: &str) -> bool {
    let host = host.trim_matches(['[', ']']).trim_end_matches('.');
    match host.parse::<IpAddr>().map(|ip| ip.to_canonical()) {
        Ok(IpAddr::V4(ip)) => {
            let [first, second, ..] = ip.octets();
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_multicast()
                || ip.is_broadcast()
                || first == 0
                // Between a provider and its clients, and in VPNs.
                || (first == 100 && (64..128).contains(&second))
        }
        Ok(IpAddr::V6(ip)) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_unique_local()
                || ip.is_unicast_link_local()
                || ip.is_multicast()
        }
        Err(_) => {
            let last = host.rsplit('.').next().unwrap_or_default();
            !host.contains('.')
                || ["localhost", "local", "internal", "lan", "home"].contains(&last)
                || host.ends_with(".home.arpa")
        }
    }
}

/// How the names of the relays are looked up: by the DNS of the system, as
/// everything else of this computer. iroh would ask public ones when that one
/// fails, and so tell them that Gypaete runs here.
pub(crate) fn names() -> DnsResolver {
    DnsResolver::builder()
        .with_system_defaults()
        .with_fallback_mode(FallbackMode::Never)
        .build()
}

/// The same on a phone: asked of the system itself, which does not say to a
/// library which servers it uses.
pub(crate) fn names_of_the_system() -> DnsResolver {
    DnsResolver::custom(System)
}

#[derive(Debug)]
struct System;

impl System {
    async fn addresses(host: String) -> Result<Vec<IpAddr>, DnsError> {
        let found = tokio::net::lookup_host((host.as_str(), 0)).await;
        let found = found.map_err(|error| {
            log::debug!("the system does not find a relay: {error}");
            n0_error::e!(DnsError::NoResponse)
        })?;
        Ok(found.map(|address| address.ip()).collect())
    }
}

impl Resolver for System {
    fn lookup_ipv4(&self, host: String) -> BoxFuture<Result<BoxIter<Ipv4Addr>, DnsError>> {
        Box::pin(async move {
            let found = Self::addresses(host).await?.into_iter();
            let of_it = found.filter_map(|ip| match ip {
                IpAddr::V4(ip) => Some(ip),
                IpAddr::V6(_) => None,
            });
            Ok(Box::new(of_it) as BoxIter<Ipv4Addr>)
        })
    }

    fn lookup_ipv6(&self, host: String) -> BoxFuture<Result<BoxIter<Ipv6Addr>, DnsError>> {
        Box::pin(async move {
            let found = Self::addresses(host).await?.into_iter();
            let of_it = found.filter_map(|ip| match ip {
                IpAddr::V6(ip) => Some(ip),
                IpAddr::V4(_) => None,
            });
            Ok(Box::new(of_it) as BoxIter<Ipv6Addr>)
        })
    }

    /// Nothing that the link uses is there.
    fn lookup_txt(&self, _host: String) -> BoxFuture<Result<BoxIter<TxtRecordData>, DnsError>> {
        Box::pin(async { Err(n0_error::e!(DnsError::NoResponse)) })
    }

    fn clear_cache(&self) {}

    fn reset(&self) -> Box<dyn Resolver> {
        Box::new(System)
    }
}

/// The name of a relay, for the user.
pub(crate) fn name(url: &RelayUrl) -> String {
    let host = url.host_str().unwrap_or_default().trim_end_matches('.');
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    }
}

fn config(url: &RelayUrl) -> RelayConfig {
    let mut config = RelayConfig::from(url.clone());
    // One without TLS cannot tell addresses over QUIC either.
    if url.scheme() == "http" {
        config.quic = None;
    }
    config
}

/// How an endpoint is bound to use the relays that [`keep`] gives it: none
/// yet.
pub(crate) fn mode() -> RelayMode {
    RelayMode::Custom(RelayMap::empty())
}

/// What iroh asks of the relay beside the connection: addresses and delays,
/// and not whether the network has a page to sign in to.
pub(crate) fn reports() -> NetReportConfig {
    let mut reports = NetReportConfig::default();
    reports.captive_portal_check = false;
    reports
}

/// Keeps `endpoint`, bound with [`mode`], at the first relay of the list
/// that answers, until it closes.
pub(crate) async fn keep(link: Arc<Link>, endpoint: Endpoint) {
    let closed = endpoint.closed();
    closed
        .run_until(async move {
            let mut keeper = Keeper {
                book: link.book.subscribe(),
                network: Network::of(&endpoint),
                again: Again::new(),
                used: None,
                endpoint,
            };
            keeper.follow(&link).await;
        })
        .await;
}

struct Keeper {
    endpoint: Endpoint,
    book: watch::Receiver<Book>,
    network: Network,
    again: Again,
    /// The one relay iroh has.
    used: Option<RelayUrl>,
}

impl Keeper {
    async fn follow(&mut self, link: &Link) {
        // The one that was just lost, which is tried after the others.
        let mut lost: Option<RelayUrl> = None;
        // Those that let this computer in and cut it off, again and again:
        // left alone until the relays are tried again.
        let mut cutting: Vec<RelayUrl> = Vec::new();
        'rounds: loop {
            let list = self.book.borrow_and_update().relays();
            let Some(first) = list.first().cloned() else {
                // A list with nothing in it: the endpoint is bound again
                // without any relay.
                return;
            };
            let mut found = None;
            for url in list
                .iter()
                .filter(|url| Some(*url) != lost.as_ref())
                .chain(lost.iter().filter(|lost| list.contains(lost)))
                .filter(|url| !cutting.contains(url))
                .cloned()
                .collect::<Vec<_>>()
            {
                let url = &url;
                self.take(url).await;
                let answers = tokio::select! {
                    answers = tokio::time::timeout(PATIENCE, connected(&self.endpoint, url, true)) => {
                        answers == Ok(true)
                    }
                    // None could answer without a network: from the first
                    // again on this one.
                    () = self.network.changed() => {
                        lost = None;
                        cutting.clear();
                        continue 'rounds;
                    }
                };
                if answers {
                    found = Some(url.clone());
                    break;
                }
                log::info!("the relay {} does not answer", name(url));
            }
            lost = None;
            let Some(url) = found else {
                // The first is left to iroh, which goes on trying it, unless
                // it only lets in to cut off.
                let is_left = !cutting.contains(&first);
                if is_left {
                    self.take(&first).await;
                } else {
                    self.leave().await;
                }
                link.relay_is(None);
                log::warn!("no relay of the list answers");
                tokio::select! {
                    is = connected(&self.endpoint, &first, true), if is_left => {
                        if !is { return }
                        continue;
                    }
                    () = other_list(&mut self.book, &list) => {}
                    () = self.again.next() => {}
                    () = self.network.changed() => self.again = Again::new(),
                }
                cutting.clear();
                continue;
            };
            log::info!("reachable through the relay {}", name(&url));
            link.relay_is(Some(url.clone()));
            let is_first = url == first;
            let (endpoint, at) = (self.endpoint.clone(), url.clone());
            let gone = gone(&endpoint, &at, || link.relay_is(Some(at.clone())));
            // Tried while the one that is used is still watched.
            let first_works = async {
                if is_first {
                    std::future::pending::<()>().await;
                }
                loop {
                    tokio::select! {
                        () = self.again.next() => {}
                        () = self.network.changed() => self.again = Again::new(),
                    }
                    if works(&first, link.secret.clone()).await {
                        return;
                    }
                    log::debug!("the relay {} still does not work", name(&first));
                }
            };
            tokio::select! {
                how = gone => {
                    if how.cuts {
                        log::warn!("the relay {} lets in and hangs up: it is left", name(&url));
                        cutting.push(url.clone());
                    } else {
                        log::info!("the relay {} was lost", name(&url));
                    }
                    self.again.lost(how.worked);
                    link.lost_relay(&url);
                    lost = Some(url.clone());
                }
                () = other_list(&mut self.book, &list) => cutting.clear(),
                () = first_works => cutting.clear(),
            }
        }
    }

    /// Gives iroh `url` in the place of the relay it has. A connection that
    /// still goes through the one before keeps it for as long as it answers.
    async fn take(&mut self, url: &RelayUrl) {
        if self.used.as_ref() == Some(url) {
            return;
        }
        let config = Arc::new(config(url));
        self.endpoint.insert_relay(url.clone(), config).await;
        if let Some(before) = self.used.replace(url.clone()) {
            self.endpoint.remove_relay(&before).await;
        }
    }

    /// Takes from iroh the relay it has: it contacts none.
    async fn leave(&mut self) {
        if let Some(before) = self.used.take() {
            self.endpoint.remove_relay(&before).await;
        }
    }
}

/// Waits until the list of the book is another one.
async fn other_list(book: &mut watch::Receiver<Book>, list: &[RelayUrl]) {
    if book.wait_for(|book| book.relays() != list).await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// Waits until iroh is connected to the relay `url`, or is not any more.
/// False when the endpoint is gone.
async fn connected(endpoint: &Endpoint, url: &RelayUrl, wanted: bool) -> bool {
    let mut status = endpoint.home_relay_status();
    let mut relays = status.get();
    loop {
        let is = relays
            .iter()
            .any(|relay| relay.url() == url && relay.is_connected());
        if is == wanted {
            return true;
        }
        match status.updated().await {
            Ok(updated) => relays = updated,
            Err(_) => return false,
        }
    }
}

/// How a relay was lost.
struct Gone {
    /// It hung up [`CUTS`] times in a row, soon after it let this computer
    /// in.
    cuts: bool,
    /// It kept this computer connected for a while before.
    worked: bool,
}

/// Waits until the relay `url`, which has just let this computer in, is
/// lost, and did not come back soon, or cuts each time it does. When it came
/// back for good, as after a sleep or on another network, `back` is told.
async fn gone(endpoint: &Endpoint, url: &RelayUrl, back: impl Fn()) -> Gone {
    let (mut cuts, mut worked) = (0, false);
    loop {
        let since = Instant::now();
        let is_there = connected(endpoint, url, false).await;
        if since.elapsed() >= STEADY {
            (cuts, worked) = (0, true);
        } else {
            cuts += 1;
        }
        let cuts = cuts >= CUTS;
        if cuts
            || !is_there
            || tokio::time::timeout(GRACE, connected(endpoint, url, true)).await != Ok(true)
        {
            return Gone { cuts, worked };
        }
        back();
    }
}

/// Whether the relay `url` lets this computer in, and stays: asked from an
/// endpoint for that alone, without leaving the relay that is used.
async fn works(url: &RelayUrl, secret: SecretKey) -> bool {
    let bound = Endpoint::builder(presets::Minimal)
        .secret_key(secret)
        .clear_ip_transports()
        .relay_mode(RelayMode::Custom(RelayMap::from_iter([config(url)])))
        .net_report_config(reports())
        .dns_resolver(names())
        .bind()
        .await;
    let Ok(endpoint) = bound else {
        return false;
    };
    let works = tokio::time::timeout(PATIENCE, connected(&endpoint, url, true)).await == Ok(true)
        && tokio::time::timeout(GRACE, connected(&endpoint, url, false))
            .await
            .is_err();
    endpoint.close().await;
    works
}

/// The waits after which the relays are tried again: they double up to about
/// an hour, and go on, for nothing else may say that a relay works again.
struct Again {
    next: Instant,
    passed: u32,
}

impl Again {
    fn new() -> Self {
        Self {
            next: Instant::now() + first_wait(),
            passed: 0,
        }
    }

    /// A relay was lost, the first or not: when it worked, it is worth
    /// trying again soon.
    fn lost(&mut self, worked: bool) {
        if worked {
            *self = Self::new();
        }
    }

    async fn next(&mut self) {
        tokio::time::sleep_until(self.next).await;
        self.passed = (self.passed + 1).min(DOUBLED);
        self.next = Instant::now() + first_wait() * 2u32.pow(self.passed);
    }
}

/// The addresses of this computer on its networks, as iroh sees them
/// change. Not the one a relay sees it come from, whose port can be another
/// at each look.
struct Network {
    endpoint: Endpoint,
    known: BTreeSet<IpAddr>,
}

/// Those of `addresses` that this computer has itself.
fn of_here(addresses: &EndpointAddr) -> BTreeSet<IpAddr> {
    let addresses = addresses.ip_addrs();
    addresses
        .filter(|address| is_of_here(address))
        .map(|address| address.ip())
        .collect()
}

impl Network {
    fn of(endpoint: &Endpoint) -> Self {
        Self {
            known: of_here(&endpoint.addr()),
            endpoint: endpoint.clone(),
        }
    }

    async fn changed(&mut self) {
        let mut addresses = self.endpoint.watch_addr();
        loop {
            let now = of_here(&addresses.get());
            // One that goes alone is not a network to try the relays on.
            let is_new = !now.is_subset(&self.known);
            self.known = now;
            if is_new {
                return;
            }
            if addresses.updated().await.is_err() {
                return std::future::pending().await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_european_relay_is_the_first_of_the_public_ones() {
        let public = public();
        assert_eq!(public.len(), 4);
        assert!(name(&public[0]).starts_with("eu"), "{}", name(&public[0]));
    }

    #[test]
    fn a_list_is_typed_in_order_with_the_public_ones_by_one_word() {
        let mine = parse("https://relay.example.org").expect("a relay");
        let before = list(["https://relay.example.org", PUBLIC]).expect("a list");
        assert_eq!(before[0], mine);
        assert_eq!(before[1..], public());
        assert_eq!(list(["https://relay.example.org"]), Ok(vec![mine.clone()]));
        // Each once, where it comes first.
        assert_eq!(
            list([PUBLIC, "https://relay.example.org", PUBLIC]).map(|list| list.len()),
            Ok(5)
        );
        let many: Vec<String> = (0..=MOST).map(|n| format!("https://r{n}.org")).collect();
        assert!(list(many.iter().map(String::as_str)).is_err());
    }

    #[test]
    fn a_relay_is_an_address_with_tls() {
        for not in [
            "",
            "relay.example.org",
            "http://relay.example.org",
            "ftp://relay.example.org",
            "https://me:word@relay.example.org",
            "https://relay.example.org/?a=b",
            "https://relay.example.org/a/path",
        ] {
            assert!(parse(not).is_err(), "{not}");
        }
        let url = parse("https://relay.example.org:8443").expect("a relay");
        assert_eq!(name(&url), "relay.example.org:8443");
        assert!(parse("http://127.0.0.1:3340").is_ok());
    }

    #[test]
    fn another_computer_does_not_choose_a_relay_of_the_network_of_this_one() {
        let ask = |text: &str| may_be_asked(&parse(text).expect(text), &[]);
        for near in [
            "http://127.0.0.1:3340",
            "https://127.1",
            "https://0x7f000001",
            "https://localhost",
            "https://printer",
            "https://nas.local.",
            "https://10.0.0.1",
            "https://192.168.1.1:8443",
            "https://169.254.169.254",
            "https://100.64.0.1",
            "https://0.0.0.0",
            "https://[::1]",
            "https://[fe80::1]",
            "https://[fd00::1]",
            "https://[::ffff:192.168.1.1]",
        ] {
            assert!(!ask(near), "{near}");
            let own = parse(near).expect("a relay");
            assert!(may_be_asked(&own, std::slice::from_ref(&own)), "{near}");
        }
        for far in ["https://relay.example.org", "https://192.0.2.1"] {
            assert!(ask(far), "{far}");
        }
        assert!(public().iter().all(|url| may_be_asked(url, &[])));
    }

    #[test]
    fn names_are_asked_of_the_dns_of_the_system_only() {
        let asked = |names: DnsResolver| format!("{names:?}").to_lowercase();
        let by_itself = asked(DnsResolver::builder().with_system_defaults().build());
        let here = asked(names());
        for public in ["1.1.1.1", "8.8.8.8"] {
            assert!(by_itself.contains(public), "{by_itself}");
            // Unless it is what this system uses.
            let theirs = std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default();
            assert!(!here.contains(public) || theirs.contains(public), "{here}");
        }
    }

    #[tokio::test]
    async fn a_phone_asks_the_system_for_names() {
        let names = names_of_the_system();
        let wait = Duration::from_secs(5);
        let found = names.lookup_ipv4("localhost", wait).await;
        let found: Vec<IpAddr> = found.expect("its own name").collect();
        assert_eq!(found, [IpAddr::from([127, 0, 0, 1])]);
    }

    #[tokio::test(start_paused = true)]
    async fn the_waits_double_up_to_an_hour_go_on_and_begin_again_once_a_relay_that_worked_is_lost()
    {
        let mut again = Again::new();
        let mut waits = Vec::new();
        for n in 0..14 {
            match n {
                10 => again.lost(false),
                12 => again.lost(true),
                _ => {}
            }
            let asked = Instant::now();
            again.next().await;
            waits.push(asked.elapsed().as_secs() / 60);
        }
        assert_eq!(waits, [1, 2, 4, 8, 16, 32, 64, 64, 64, 64, 64, 64, 1, 2]);
    }
}
