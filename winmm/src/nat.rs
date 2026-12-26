//! Port of internal/nat: discovers the public endpoint other players must
//! connect to, UPnP first (it can also open the port), STUN as a fallback.
//!
//! A router that is itself behind carrier NAT happily answers
//! GetExternalIPAddress with a private address; such an answer is rejected here
//! and STUN is asked instead, while the UPnP port mapping is kept, since the
//! router still needs it to forward traffic inwards.

mod addr;
mod mapping;
mod stun;
mod upnp;

pub use addr::is_public_ipv4;
pub use mapping::{classify, Mapping, STUN_SERVERS};
pub use stun::{binding_request, is_stun, parse_binding};

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::bail;

use crate::{logf, Log};
use addr::describe_ip;

/// How long the UPnP port mapping is requested for; it is refreshed while we run.
const MAPPING_LEASE: Duration = Duration::from_hours(2);

/// How often a mapping is renewed: a few tries fit into one lease.
const RENEW_EVERY: Duration = Duration::from_mins(30);

/// How old a resolved endpoint may be before it is resolved again: the WAN
/// address can change between lobbies (observed alternating on a carrier that
/// hands out two), and the UPnP gateway may answer one time and not the next.
const DEFAULT_MAX_AGE: Duration = Duration::from_secs(90);

/// The address we hand out, plus how honest we can be about it.
///
/// `reachable` is only a HINT: a router that answered UPnP and a STUN server
/// that saw a public address prove nothing about inbound traffic (a firewall
/// rule missing on this machine, a mapping the router silently dropped, a
/// second NAT). `verified` is the proof: a connection from a public address has
/// actually arrived on the port during this run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Endpoint {
    /// "ip:port"
    pub addr: String,
    /// the public (or LAN fallback) address
    pub ip: Option<IpAddr>,
    /// "UPnP", "STUN", "UPnP+STUN" (mapped port + STUN address), "LAN"
    pub source: &'static str,
    /// ip is a public IPv4 (a hint, see above)
    pub reachable: bool,
    /// inbound from the internet has been seen on the port this run
    pub verified: bool,
    /// a UPnP port mapping is in place
    pub mapped: bool,
    /// why the endpoint is not internet-reachable
    pub warning: String,
    /// when it was resolved
    pub at: Option<Instant>,
}

#[derive(Default)]
struct State {
    igd: Option<upnp::Igd>,
    ep: Endpoint,
    done: bool,
    mapped: bool,
    verified_from: Option<IpAddr>,
    refreshing: bool,           // a background resolve runs (cached)
    failed_at: Option<Instant>, // when the last resolve failed
}

type Resolver = dyn Fn(&Mapper) -> anyhow::Result<Endpoint> + Send + Sync;

/// Resolves and caches the public "ip:port" for our relay port.
pub struct Mapper {
    port: u16,
    log: Log,
    max_age: Duration,
    renew_every: Duration,
    resolver: Box<Resolver>, // Mapper::resolve; tests replace it
    resolving: Mutex<()>,    // one resolve at a time; taken before st
    st: Mutex<State>,
}

impl Endpoint {
    pub(crate) fn is_fresh(&self) -> bool {
        self.at.is_some_and(|at| at.elapsed() < DEFAULT_MAX_AGE)
    }
}

impl Mapper {
    /// Creates a mapper for the given public TCP port.
    pub fn new(port: u16, log: Log) -> Self {
        Mapper {
            port,
            log,
            max_age: DEFAULT_MAX_AGE,
            renew_every: RENEW_EVERY,
            resolver: Box::new(Mapper::resolve),
            resolving: Mutex::default(),
            st: Mutex::default(),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records that a connection arrived on the port from ip. Only a public
    /// source proves internet reachability; a LAN guest proves nothing about
    /// the router. Reports whether the endpoint is now verified.
    pub fn mark_inbound(&self, ip: IpAddr) -> bool {
        if !is_public_ipv4(ip) {
            return false;
        }
        let mut st = self.state();
        // Before the first resolve there is no address to verify yet.
        if st.done && st.verified_from.is_none() {
            st.verified_from = Some(ip);
            st.ep.verified = true;
            logf!(
                self.log,
                "nat: inbound connection from {}: the public endpoint is now VERIFIED reachable",
                ip.to_canonical()
            );
        }
        true
    }

    /// Returns the public endpoint address, at most 90 s old.
    pub fn addr(&self) -> anyhow::Result<String> {
        Ok(self.endpoint()?.addr)
    }

    /// The endpoint, when it was resolved within max_age.
    fn fresh(&self, st: &State) -> Option<Endpoint> {
        (st.done && st.ep.at.is_some_and(|at| at.elapsed() < self.max_age)).then(|| st.ep.clone())
    }

    /// Returns the last known endpoint at once and refreshes an old one in the
    /// background: a resolve takes seconds without a UPnP gateway. Only the
    /// first resolve is waited for.
    pub fn cached(self: &Arc<Self>) -> anyhow::Result<Endpoint> {
        let mut st = self.state();
        if !st.done {
            drop(st);
            return self.endpoint();
        }
        // A failed refresh leaves the endpoint old; it is not tried again at once.
        let failed = st.failed_at.is_some_and(|t| t.elapsed() < self.max_age);
        if self.fresh(&st).is_none() && !st.refreshing && !failed {
            let me = self.clone();
            let spawned = std::thread::Builder::new()
                .name("nat-refresh".into())
                .spawn(move || {
                    if catch_unwind(AssertUnwindSafe(|| me.endpoint())).is_err() {
                        logf!(me.log, "nat: the background refresh panicked");
                    }
                    me.state().refreshing = false;
                });
            st.refreshing = spawned.is_ok();
        }
        Ok(st.ep.clone())
    }

    /// Resolves (at most every 90 s) and returns the full result, including
    /// whether the address is actually reachable from the internet.
    pub fn endpoint(&self) -> anyhow::Result<Endpoint> {
        let _one = self
            .resolving
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(ep) = self.fresh(&self.state()) {
            return Ok(ep);
        }
        let resolved = (self.resolver)(self);
        let mut st = self.state();
        let mut ep = match resolved {
            Ok(ep) => ep,
            Err(e) if st.done => {
                st.failed_at = Some(Instant::now());
                logf!(
                    self.log,
                    "nat: re-resolving the public endpoint failed ({e:#}), keeping {}",
                    st.ep.addr
                );
                return Ok(st.ep.clone());
            }
            Err(e) => return Err(e),
        };
        let ip = ep.ip.expect("resolve always sets ip");
        ep.addr = SocketAddr::new(ip, self.port).to_string();
        ep.mapped = st.mapped;
        ep.at = Some(Instant::now());
        // Verification is per address: a new WAN address starts unproven.
        if st.done && st.ep.ip != ep.ip {
            logf!(
                self.log,
                "nat: public address changed {} -> {ip}",
                st.ep.ip.map_or("<nil>".into(), |i| i.to_string())
            );
            st.verified_from = None;
        }
        ep.verified = st.verified_from.is_some() && st.done;
        st.ep = ep;
        st.done = true;
        st.failed_at = None;
        let note = if st.ep.verified {
            ", verified by inbound traffic"
        } else if !st.ep.reachable {
            ", NOT internet-reachable"
        } else {
            ", unverified"
        };
        logf!(
            self.log,
            "nat: public endpoint {} (source {}{note})",
            st.ep.addr,
            st.ep.source
        );
        Ok(st.ep.clone())
    }

    /// Runs UPnP, then STUN, then the LAN fallback; called without the state lock.
    fn resolve(&self) -> anyhow::Result<Endpoint> {
        let mut upnp_ip = None;
        match upnp::discover_igd(Duration::from_secs(3)) {
            Ok(igd) => {
                if self.map_port(&igd) {
                    self.state().mapped = true;
                }
                let ext = igd.external_ip();
                self.state().igd = Some(igd);
                match ext {
                    Ok(ip) if is_public_ipv4(ip) => {
                        logf!(self.log, "nat: external ip {ip} (UPnP)");
                        return Ok(Endpoint {
                            ip: Some(ip),
                            source: "UPnP",
                            reachable: true,
                            ..Default::default()
                        });
                    }
                    Ok(ip) => {
                        upnp_ip = Some(ip);
                        // Double NAT: keep the mapping, distrust the address.
                        logf!(
                            self.log,
                            "nat: UPnP reported external ip {}, not usable; keeping the port mapping and asking STUN",
                            describe_ip(upnp_ip)
                        );
                    }
                    Err(e) => logf!(self.log, "nat: GetExternalIPAddress failed: {e:#}"),
                }
            }
            Err(e) => logf!(self.log, "nat: no UPnP gateway: {e:#}"),
        }

        let mut stun_ip = None;
        match stun::stun_external_ip(STUN_SERVERS, Duration::from_secs(5)) {
            Ok(ip) if is_public_ipv4(ip) => {
                // Port from the UPnP mapping, address from STUN.
                let source = if self.state().mapped {
                    "UPnP+STUN"
                } else {
                    "STUN"
                };
                logf!(
                    self.log,
                    "nat: external ip {ip} (STUN); UPnP said {}",
                    describe_ip(upnp_ip)
                );
                return Ok(Endpoint {
                    ip: Some(ip),
                    source,
                    reachable: true,
                    ..Default::default()
                });
            }
            Ok(ip) => {
                stun_ip = Some(ip);
                logf!(
                    self.log,
                    "nat: STUN reported external ip {}, not usable",
                    describe_ip(stun_ip)
                );
            }
            Err(e) => logf!(self.log, "nat: STUN failed: {e:#}"),
        }

        let warning = format!(
            "no public address found: UPnP={}, STUN={}; the join code works on the LAN only",
            describe_ip(upnp_ip),
            describe_ip(stun_ip)
        );
        logf!(self.log, "nat: {warning}");
        let Some(ip) = local_ip().or(upnp_ip).or(stun_ip) else {
            bail!("could not determine any address: {warning}");
        };
        logf!(self.log, "nat: falling back to the LAN address {ip}");
        Ok(Endpoint {
            ip: Some(ip),
            source: "LAN",
            reachable: false,
            warning,
            ..Default::default()
        })
    }

    /// Asks igd for the port mapping; also renews an existing one.
    fn map_port(&self, igd: &upnp::Igd) -> bool {
        match igd.add_port_mapping(self.port, "wartales-mp", MAPPING_LEASE) {
            Ok(lease) => {
                let term = if lease.is_zero() {
                    "permanently: the router takes no lease time".into()
                } else {
                    format!("for {} s", lease.as_secs())
                };
                logf!(self.log, "nat: UPnP mapped TCP {} {term}", self.port);
                true
            }
            Err(e) => {
                logf!(self.log, "nat: AddPortMapping failed: {e:#}");
                false
            }
        }
    }

    /// Keeps the port mapping alive for as long as the game runs; never
    /// returns. Without a mapping (none was made, or close removed it) it idles.
    pub fn keep_mapped(&self) {
        loop {
            std::thread::sleep(self.renew_every);
            self.renew();
        }
    }

    fn renew(&self) {
        let _one = self
            .resolving
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(mut igd) = self.mapped_igd() else {
            return;
        };
        igd.refresh_local_ip();
        if !self.map_port(&igd) {
            // A restarted router may answer on another URL: discover it again.
            if let Err(e) = (self.resolver)(self) {
                logf!(self.log, "nat: renewing the port mapping failed: {e:#}");
            }
        }
    }

    /// Removes the UPnP mapping we added, if any.
    pub fn close(&self) {
        // A resolve still running would map the port again.
        let _one = self
            .resolving
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // Not under the state lock: the router may take seconds to answer, and
        // mark_inbound needs it for every new connection.
        let Some(igd) = self.mapped_igd() else {
            return;
        };
        self.state().mapped = false;
        if let Err(e) = igd.delete_port_mapping(self.port) {
            logf!(self.log, "nat: DeletePortMapping failed: {e:#}");
        }
    }

    /// The gateway that holds our mapping, if any.
    fn mapped_igd(&self) -> Option<upnp::Igd> {
        let st = self.state();
        st.igd.clone().filter(|_| st.mapped)
    }
}

/// This machine's primary IPv4 address (the route towards 8.8.8.8; nothing is sent).
fn local_ip() -> Option<IpAddr> {
    let c = UdpSocket::bind("0.0.0.0:0").ok()?;
    c.connect("8.8.8.8:53").ok()?;
    Some(c.local_addr().ok()?.ip()).filter(IpAddr::is_ipv4)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mapper with a mapping on igd; the resolver only counts its calls, so
    /// nothing ever looks for a real gateway.
    fn mapped_on(igd: upnp::Igd) -> (Arc<Mapper>, Arc<Mutex<u32>>) {
        let calls = Arc::new(Mutex::new(0));
        let n = calls.clone();
        let m = Mapper {
            resolver: Box::new(move |_| {
                *n.lock().unwrap() += 1;
                bail!("no gateway")
            }),
            ..Mapper::new(14250, Log::discard())
        };
        {
            let mut st = m.state();
            st.igd = Some(igd);
            st.mapped = true;
        }
        (Arc::new(m), calls)
    }

    /// The mapping is renewed again and again, from our current address, while
    /// nobody asks for the endpoint; close ends that.
    #[test]
    fn mapping_is_renewed_until_close() {
        let (mut igd, seen) = upnp::tests::router(|_| "HTTP/1.1 200 OK\r\n\r\n".into());
        igd.move_to([10, 9, 8, 7].into()); // the address of the discovery
        let (m, resolves) = mapped_on(igd);
        let mut m = Arc::into_inner(m).unwrap();
        m.renew_every = Duration::from_millis(50);
        let m = Arc::new(m);
        std::thread::spawn({
            let m = m.clone();
            move || m.keep_mapped()
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while seen.lock().unwrap().len() < 3 {
            assert!(Instant::now() < deadline, "the mapping was not renewed");
            std::thread::sleep(Duration::from_millis(5));
        }
        for r in seen.lock().unwrap().iter() {
            assert!(
                r.contains("<NewLeaseDuration>7200<")
                    && r.contains("<NewInternalClient>127.0.0.1<"),
                "{r}"
            );
        }
        m.close();
        let n = seen.lock().unwrap().len();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(seen.lock().unwrap().len(), n, "renewed after close");
        assert_eq!(*resolves.lock().unwrap(), 0, "the known gateway was enough");
    }

    /// A gateway that no longer answers is discovered again.
    #[test]
    fn failed_renewal_discovers_the_gateway() {
        let (igd, _) = upnp::tests::router(|_| "HTTP/1.1 404 Not Found\r\n\r\n".into());
        let (m, resolves) = mapped_on(igd);
        m.renew();
        assert_eq!(*resolves.lock().unwrap(), 1);
        assert!(m.state().mapped, "tried again next time");
    }

    /// A router slow to delete the mapping does not hold up a new connection
    /// (relay::dispatch reports each one to mark_inbound).
    #[test]
    fn close_does_not_block_mark_inbound() {
        let slow = Duration::from_millis(800);
        let (igd, seen) = upnp::tests::router(move |_| {
            std::thread::sleep(slow);
            "HTTP/1.1 200 OK\r\n\r\n".into()
        });
        let (m, _) = mapped_on(igd);
        let closing = std::thread::spawn({
            let m = m.clone();
            move || m.close()
        });
        while seen.lock().unwrap().is_empty() {
            std::thread::sleep(Duration::from_millis(5));
        }
        let start = Instant::now();
        m.mark_inbound([8, 8, 8, 8].into());
        assert!(start.elapsed() < slow / 2, "waited for the router");
        closing.join().unwrap();
        assert!(seen.lock().unwrap()[0].contains("DeletePortMapping"));
        m.close();
        assert_eq!(seen.lock().unwrap().len(), 1, "removed once");
    }

    /// While the network is down, asking for the endpoint does not start one
    /// refresh after another; a caller that waits for a fresh one still tries.
    #[test]
    fn failed_refresh_is_not_repeated_at_once() {
        let calls = Arc::new(Mutex::new(0));
        let n = calls.clone();
        let max_age = Duration::from_millis(400);
        let m = Arc::new(Mapper {
            max_age,
            resolver: Box::new(move |_| {
                *n.lock().unwrap() += 1;
                bail!("the network is down")
            }),
            ..Mapper::new(14250, Log::discard())
        });
        {
            let mut st = m.state();
            st.done = true;
            st.ep.addr = "45.154.88.66:14250".into(); // resolved long ago
        }
        let ask = || {
            assert_eq!(m.cached().unwrap().addr, "45.154.88.66:14250");
            while m.state().refreshing {
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        for _ in 0..10 {
            ask();
        }
        assert_eq!(*calls.lock().unwrap(), 1, "one try for all of them");
        m.endpoint().unwrap();
        assert_eq!(*calls.lock().unwrap(), 2, "endpoint does not try");
        std::thread::sleep(max_age);
        ask();
        assert_eq!(*calls.lock().unwrap(), 3, "never tried again");
    }

    /// Only a public source verifies the endpoint.
    #[test]
    fn test_mark_inbound() {
        let m = Mapper {
            max_age: Duration::MAX,
            ..Mapper::new(14250, Log::discard())
        };
        {
            let mut st = m.state();
            st.done = true;
            st.ep = Endpoint {
                ip: Some([45, 154, 88, 66].into()),
                addr: "45.154.88.66:14250".into(),
                reachable: true,
                at: Some(Instant::now()),
                ..Default::default()
            };
        }
        assert!(
            !m.mark_inbound([192, 168, 1, 7].into()),
            "a LAN guest must not verify internet reachability"
        );
        assert!(
            !m.endpoint().unwrap().verified,
            "verified without any public inbound"
        );
        assert!(
            m.mark_inbound([8, 8, 8, 8].into()),
            "a public source verifies"
        );
        assert!(
            m.endpoint().unwrap().verified,
            "not verified after a public inbound"
        );
    }

    /// An old endpoint is handed out at once and refreshed once in the
    /// background; endpoint waits for the same refresh, and a changed address
    /// starts unverified.
    #[test]
    fn cached_never_waits_for_a_refresh() {
        let slow = Duration::from_millis(600);
        let calls = Arc::new(Mutex::new(0u8));
        let n = calls.clone();
        let m = Arc::new(Mapper {
            max_age: Duration::from_millis(300),
            resolver: Box::new(move |_| {
                std::thread::sleep(slow);
                *n.lock().unwrap() += 1;
                Ok(Endpoint {
                    ip: Some([45, 154, 88, *n.lock().unwrap()].into()),
                    reachable: true,
                    ..Default::default()
                })
            }),
            ..Mapper::new(14250, Log::discard())
        });
        assert_eq!(m.cached().unwrap().addr, "45.154.88.1:14250", "the first");
        m.mark_inbound([8, 8, 8, 8].into());
        std::thread::sleep(Duration::from_millis(350)); // now it is old
        let start = Instant::now();
        for _ in 0..5 {
            let ep = m.cached().unwrap();
            assert!(ep.addr == "45.154.88.1:14250" && ep.verified, "{ep:?}");
        }
        assert!(start.elapsed() < slow / 2, "cached waited");
        let ep = m.endpoint().unwrap();
        assert!(ep.addr == "45.154.88.2:14250" && !ep.verified, "{ep:?}");
        assert_eq!(*calls.lock().unwrap(), 2, "one refresh for all of them");
        assert_eq!(m.cached().unwrap().addr, "45.154.88.2:14250");
    }
}
