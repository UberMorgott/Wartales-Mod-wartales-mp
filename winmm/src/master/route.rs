//! The guest's way to a host: the routes of a join code, tried in order
//! (direct TCP, UDP punch, SDR), and the proxy-link that results.

use std::fmt::Write as _;
use std::io;
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail};
use serde_json::value::{to_raw_value, RawValue};
use serde_json::{Map, Value};

use super::lobby::is_lobby_info;
use super::{args_of, from_raw, spawn, text, EndpointFn, PeerRef, Server};
use crate::conn::ConnRef;
use crate::{code, link, logf, nat, punch, uid};

/// Bounds the guest's attempt to connect to the host's endpoint before it
/// falls back: a refused port fails at once, a silently dropped SYN (the
/// common firewall case) must not keep a player waiting. 3 s is one
/// retransmit past the first SYN on Windows, well inside the game's own 20 s
/// command timeout with the SDR attempt still to come.
pub const DEFAULT_DIRECT_TIMEOUT: Duration = Duration::from_secs(3);

/// Bounds the first command over a freshly connected direct link: the host
/// answered TCP, so anything slower is a wrong host or a dead one.
pub(super) const DIRECT_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Bounds commands over the SDR link, so that a dead host surfaces before the
/// game's own 20 s timeout even after a direct attempt.
pub(super) const SDR_CALL_TIMEOUT: Duration = Duration::from_secs(8);

/// Outlasts a search that started just now, so its end is seen, not cut off.
const LAN_END: Duration = punch::lan::WAIT.saturating_add(Duration::from_millis(500));

/// Bounds the question whether the host we are still linked to knows a new
/// code: a live one answers at once, a dead one must leave time for the code's
/// own routes.
pub(super) const UPLINK_PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// Bounds the probes of a cascade, which may follow UPLINK_PROBE_TIMEOUT: the
/// answer must beat the game's 20 s command timeout.
const CASCADE_BUDGET: Duration = Duration::from_secs(17);

/// What a probe gets even when the budget is spent.
const MIN_PROBE: Duration = Duration::from_secs(1);

/// How long the LAN search goes first: a host on the same network answers
/// within milliseconds, and its address beats a detour over the router.
const LAN_HEAD_START: Duration = Duration::from_millis(300);

/// The helper's UDP socket for join codes behind NAT (punch::Socket): the
/// host's code carries its address, a guest that cannot reach the host's TCP
/// port punches through it, and a host enters a guest's reply code to punch
/// back.
pub trait Puncher: Send + Sync {
    /// Whether our UDP address is known (a code can carry it).
    fn ready(&self) -> bool;
    /// The guest behind a loopback connection from the punch tunnel.
    fn udp_peer(&self, _relay: SocketAddr) -> Option<IpAddr> {
        None
    }
    /// The address STUN last saw us at, without asking again.
    fn mapped(&self) -> Option<IpAddr>;
    /// Asks STUN for our UDP address now.
    fn endpoint(&self) -> anyhow::Result<punch::StunResult>;
    /// The loopback address that leads to the host at addr.
    fn dial(&self, addr: &str) -> anyhow::Result<String>;
    /// Punches toward a guest's address (a reply code).
    fn toward(&self, addr: &str) -> anyhow::Result<()>;
}

/// The cascade's attempt at one route: (what, relay, dial, key, probe) ->
/// the host's LobbyInfo, or the failure line.
pub(super) type TryRoute<'a> = dyn FnMut(&str, &str, &dyn Fn() -> io::Result<ConnRef>, u32, Duration) -> Result<Value, String>
    + 'a;

/// The search for a host behind our own router, beside the other routes. It ends
/// when dropped.
#[derive(Default)]
struct LanSearch {
    /// The addresses the host answers from; closed when the search ends.
    rx: Option<mpsc::Receiver<SocketAddr>>,
    flags: Arc<LanFlags>,
    /// The last address handed out.
    found: Option<SocketAddr>,
}

#[derive(Default)]
struct LanFlags {
    /// The code's address is our own public address.
    shared: AtomicBool,
    stop: AtomicBool,
}

impl Drop for LanSearch {
    fn drop(&mut self) {
        self.flags.stop.store(true, Ordering::SeqCst);
    }
}

impl LanSearch {
    fn shared(&self) -> bool {
        self.flags.shared.load(Ordering::SeqCst)
    }

    /// The next address of the host. Waits for one up to d, but only when the
    /// host is known to share our address: a join elsewhere never waits.
    fn poll(&mut self, d: Duration) -> Option<SocketAddr> {
        let d = if self.shared() { d } else { Duration::ZERO };
        let a = self.rx.as_ref()?.recv_timeout(d).ok()?;
        self.found = Some(a);
        self.found
    }

    /// What the player can do when no route reached the host behind the public
    /// address ip; None when that address is not ours. steam: the player's game
    /// has a Steam id, reply: its reply code for the host ("" = none).
    fn advice(&self, ip: IpAddr, steam: bool, reply: &str) -> Option<String> {
        if !self.shared() {
            return None;
        }
        let mut s = match self.found {
            Some(a) => format!(
                "The host was found on your local network at {a}, but the connection failed. \
                 On the host's PC, allow Wartales in the Windows Firewall."
            ),
            None => format!(
                "You and the host share the public address {ip}, but the host was not found on your local network. \
                 On one router: host the game first, use the same network (not a guest Wi-Fi), \
                 and allow Wartales in the Windows Firewall on the host's PC. \
                 On different routers: put both PCs on one VPN that works like a LAN (Radmin VPN, Hamachi, ZeroTier; \
                 not Tailscale or WireGuard), then join again."
            ),
        };
        if steam {
            s += " If you both play on Steam, a Steam invitation also works.";
        }
        if !reply.is_empty() {
            let _ = write!(
                s,
                " Or send the host this reply code: {reply}. \
                 The host enters it in Join by code, then join again within 2 minutes."
            );
        }
        Some(s)
    }
}

fn connect(addr: &str, timeout: Duration) -> io::Result<ConnRef> {
    let a: SocketAddr = addr
        .parse()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, format!("{addr}: {e}")))?;
    let c = TcpStream::connect_timeout(&a, timeout)?;
    let _ = c.set_nodelay(true);
    Ok(Arc::new(c))
}

fn parse_endpoint(addr: &str) -> anyhow::Result<code::Endpoint> {
    let a: SocketAddr = addr.parse()?;
    if !a.is_ipv4() {
        bail!("public address {addr:?} is not IPv4");
    }
    Ok(code::Endpoint::new(a.ip(), a.port()))
}

impl Server {
    /// Tries the code's routes in order: direct first (bounded by
    /// DEFAULT_DIRECT_TIMEOUT, then one probe command), punch, SDR last. A host
    /// that shares our public address is also searched on the local network, and
    /// joined there as soon as it is found. A route counts only when the host's master actually answered
    /// lobby/resolveShortCode over it; a refused hello, a dead port or a
    /// timeout falls through to the next, and every outcome is logged with its
    /// reason. The guest sees nothing of it but a moment's delay.
    pub(super) fn cascade(
        &self,
        c: &code::Code,
        args: Option<&RawValue>,
        p: &PeerRef,
    ) -> anyhow::Result<Value> {
        let log = &self.opt.log;
        let mut user = link::User {
            id: p.user_id(),
            name: p.name(),
            steam: p.steam_id(),
            game: p.game_id(),
            key: 0,
            r#mod: self.local_mod(),
            nonce: self.nonce,
            tunnel: false,
        };
        let deadline = Instant::now() + CASCADE_BUDGET;
        let mut failures: Vec<String> = Vec::new();
        let mut try_route = |what: &str,
                             relay: &str,
                             dial: &dyn Fn() -> io::Result<ConnRef>,
                             key: u32,
                             probe: Duration| {
            user.key = key;
            user.tunnel = !relay.is_empty();
            self.probe_route(&user, args, what, relay, dial(), probe, deadline)
        };
        let key = c.steam.map_or(0, |s| s.key);
        let mut lan = self.lan_search(c, args, false);
        if let Some(e) = c.endpoint {
            while let Some(a) = lan.poll(LAN_HEAD_START) {
                if let Some(v) = self.lan_route(a, key, &mut try_route, &mut failures) {
                    return Ok(v);
                }
            }
            let addr = e.addr().to_string();
            let self_links = self.self_links.load(Ordering::SeqCst);
            match try_route(
                &format!("direct {addr}"),
                &addr,
                &|| self.dial_direct(&addr),
                key,
                DIRECT_PROBE_TIMEOUT,
            ) {
                Ok(v) => return Ok(v),
                Err(f) => failures.push(f),
            }
            // The call came back to us: the address is ours, whatever we knew.
            if self.self_links.load(Ordering::SeqCst) != self_links && !lan.shared() {
                lan = self.lan_search(c, args, true);
            }
            while let Some(a) = lan.poll(LAN_END) {
                if let Some(v) = self.lan_route(a, key, &mut try_route, &mut failures) {
                    return Ok(v);
                }
            }
            if c.steam.is_some() {
                logf!(
                    log,
                    "master: falling back to SDR after the direct route to {addr} failed"
                );
            }
        }
        let steam = !p.steam_id().is_empty();
        if let Some(t) = c.punch {
            match self.punch_route(c, &mut try_route, &mut failures) {
                Ok(Some(v)) => return Ok(v),
                Ok(None) => {}
                Err(e) => {
                    let reply = e
                        .downcast_ref::<punch::NoAnswerError>()
                        .map_or("", |n| &n.reply);
                    return Err(lan.advice(t.ip, steam, reply).map_or(e, anyhow::Error::msg));
                }
            }
        }
        if let Some(st) = c.steam {
            let target = st.steam_id64();
            let what = format!("SDR to SteamID {target}");
            match &self.opt.bridge {
                None => failures.push(format!("{what}: this helper has no SDR bridge")),
                Some(b) => {
                    let (ready, why) = b.ready();
                    if ready {
                        // "": no way for the game, the lobby still works.
                        let relay = b.relay_addr(target).unwrap_or_default();
                        match try_route(&what, &relay, &|| b.dial(target), st.key, SDR_CALL_TIMEOUT)
                        {
                            Ok(v) => return Ok(v),
                            Err(f) => failures.push(f),
                        }
                    } else {
                        logf!(log, "master: route {what} deferred: {why}");
                        if failures.is_empty() {
                            bail!("Steam relay not ready yet ({why}); try again in a few seconds");
                        }
                        failures.push(format!("{what}: not ready ({why})"));
                    }
                }
            }
        }
        if let (Some(e), None) = (c.endpoint, c.steam) {
            if let Some(s) = lan.advice(e.ip, steam, "") {
                bail!(s);
            }
        }
        bail!("Cannot reach the host: {}", failures.join("; "))
    }

    /// Starts the search for the code's host on the local network, if the code's
    /// address is ours (own: that is proven).
    fn lan_search(&self, c: &code::Code, args: Option<&RawValue>, own: bool) -> LanSearch {
        let (Some(ifaces), Some(e)) = (self.opt.lan, c.endpoint) else {
            return LanSearch::default();
        };
        let own = own || self.opt.punch.as_ref().and_then(|p| p.mapped()) == Some(e.ip);
        let flags = Arc::new(LanFlags {
            shared: own.into(),
            ..LanFlags::default()
        });
        let short = code::normalize(&text(&args_of(args), "shortCode"));
        let (tx, rx) = mpsc::channel();
        let (s, f) = (self.arc(), flags.clone());
        spawn(&self.opt.log, "lan-search", move || {
            // On this thread: the first resolve of our endpoint takes a while.
            if !own && s.opt.endpoint.as_ref().and_then(|f| f().ok()?.ip) != Some(e.ip) {
                return;
            }
            f.shared.store(true, Ordering::SeqCst);
            let ifaces = ifaces();
            let stop = || f.stop.load(Ordering::SeqCst) || s.state().closed;
            let log = |what: &str| {
                logf!(
                    s.opt.log,
                    "master: the host shares our public address {}; LAN search: {what}",
                    e.ip
                );
            };
            let mut found = false;
            punch::lan::find(&short, e.port, &ifaces, &stop, |a| {
                found = true;
                log(&format!("host at {a}"));
                let _ = tx.send(a); // Err: another route won
            });
            if !found && !stop() {
                log("nobody answered");
            }
        });
        LanSearch {
            rx: Some(rx),
            flags,
            found: None,
        }
    }

    /// The route to a host found on the local network; the game's relay
    /// connection takes the same address.
    fn lan_route(
        &self,
        a: SocketAddr,
        key: u32,
        try_route: &mut TryRoute<'_>,
        failures: &mut Vec<String>,
    ) -> Option<Value> {
        let addr = a.to_string();
        try_route(
            &format!("LAN {addr}"),
            &addr,
            &|| self.dial_direct(&addr),
            key,
            DIRECT_PROBE_TIMEOUT,
        )
        .map_err(|f| failures.push(f))
        .ok()
    }

    /// Answers a guest's LAN query for the code of one of our lobbies (host role).
    pub fn lan_answer(&self, query: &[u8]) -> Option<Vec<u8>> {
        let l = self.lobbies();
        let codes = l.codes.iter().filter(|(_, id)| l.by_id.contains_key(*id));
        punch::lan::answer(query, codes.map(|(c, _)| c.as_str()), self.opt.relay_port)
    }

    /// One route of the cascade over an open (or failed) connection: the link,
    /// then the probe command, which waits for probe but not past deadline.
    /// The host's LobbyInfo, or the failure line.
    #[allow(clippy::too_many_arguments)]
    fn probe_route(
        &self,
        u: &link::User,
        args: Option<&RawValue>,
        what: &str,
        relay: &str,
        conn: io::Result<ConnRef>,
        probe: Duration,
        deadline: Instant,
    ) -> Result<Value, String> {
        let log = &self.opt.log;
        let fail = |e: &dyn std::fmt::Display| {
            logf!(log, "master: route {what} failed: {e}");
            format!("{what}: {e}")
        };
        let conn = conn.map_err(|e| fail(&e))?;
        let cl = self
            .attach_link(conn, u, what, relay, probe)
            .map_err(|e| fail(&e))?;
        let left = deadline.saturating_duration_since(Instant::now());
        let r = cl
            .call_within(
                "lobby/resolveShortCode",
                normalize_resolve_args(args),
                probe.min(left).max(MIN_PROBE),
            )
            .map(|r| from_raw(r.as_deref()))
            .and_then(|v| {
                if is_lobby_info(&v) {
                    Ok(v)
                } else {
                    Err(anyhow!(link::UPDATE))
                }
            });
        match r {
            Err(e) => {
                // Connected, but not to a master that takes this code: a stale
                // address now owned by someone else, a refused key, a dead
                // host, or one that answered "no such lobby".
                logf!(
                    log,
                    "master: route {what} answered the probe with an error, dropping it: {}",
                    code::mask(&format!("{e:#}"))
                );
                self.drop_link(&cl);
                Err(format!("{what}: {e:#}"))
            }
            Ok(v) => {
                logf!(log, "master: route {what} WORKS; joining over it");
                // Resolving a remote lobby makes this helper a guest: do not
                // leave a previous local lobby advertised while the game's join
                // is in flight.
                {
                    let mut l = self.lobbies();
                    l.invite_lobby.clear();
                    self.sync_invite(&mut l);
                }
                // A route that works is final, whatever the mod check says: a
                // mismatch must not fall through to the next route.
                Ok(self.host_answer(Some(&cl), v))
            }
        }
    }

    /// Connects to the host's endpoint within DEFAULT_DIRECT_TIMEOUT
    /// (Options.direct_timeout), through Options.dial_direct when set.
    fn dial_direct(&self, addr: &str) -> io::Result<ConnRef> {
        let timeout = if self.opt.direct_timeout.is_zero() {
            DEFAULT_DIRECT_TIMEOUT
        } else {
            self.opt.direct_timeout
        };
        match &self.opt.dial_direct {
            Some(f) => f(addr, timeout),
            None => connect(addr, timeout),
        }
    }

    /// Runs the guest side of a link over c and makes it the master's uplink.
    /// probe bounds each command over it. relay is the host endpoint a direct
    /// route dialed, or the bridge's relay_addr ("" without one): the game's
    /// relay address in the host's lobby messages is rewritten to it
    /// (guest_relay_addr).
    pub(super) fn attach_link(
        &self,
        c: ConnRef,
        u: &link::User,
        what: &str,
        relay: &str,
        probe: Duration,
    ) -> io::Result<Arc<link::Client>> {
        let (me, me2) = (self.me.clone(), self.me.clone());
        let sdr_host = if relay.is_empty() {
            Some(0)
        } else {
            self.opt.bridge.as_ref().and_then(|b| b.relay_host(relay))
        };
        let (what1, what2, relay) = (what.to_string(), what.to_string(), relay.to_string());
        // on_close must see the client it belongs to, which exists only once
        // dial_conn returned.
        let (attached, wait) = mpsc::channel::<std::sync::Weak<link::Client>>();
        let cl = link::dial_conn(
            c,
            u,
            move |cmd, args| {
                let Some(s) = me.upgrade() else { return };
                let Some(sess) = s.local_session() else {
                    logf!(
                        s.opt.log,
                        "master: {what1} pushed {cmd} {}, but no game is connected; dropped",
                        super::payload(cmd, args.as_ref().map_or("", |a| a.get()))
                    );
                    return;
                };
                let args = if !relay.is_empty() && cmd == "lobby/chat" {
                    s.guest_relay_addr(args, &relay)
                } else {
                    args
                };
                let null = RawValue::NULL.to_owned();
                super::Peer::push(&*sess, cmd, args.as_deref().unwrap_or(&null));
            },
            move || {
                let Ok(cl) = wait.recv() else { return };
                let Some(s) = me2.upgrade() else { return };
                {
                    let mut st = s.state();
                    if st
                        .client
                        .as_ref()
                        .is_some_and(|c| std::ptr::eq(Arc::as_ptr(c), cl.as_ptr()))
                    {
                        st.client = None;
                    }
                }
                logf!(s.opt.log, "master: {what2} closed");
            },
        )?;
        cl.set_call_timeout(probe);
        if let Some(host) = sdr_host {
            cl.set_sdr_host(host);
        }
        self.state().client = Some(cl.clone());
        let _ = attached.send(Arc::downgrade(&cl));
        // Over SDR this only means the hello left; the first reply (or the
        // probe's timeout) is what proves the host was reached.
        logf!(
            self.opt.log,
            "master: {what}: link open, hello sent; waiting for the host's first reply"
        );
        Ok(cl)
    }

    /// Closes a link that turned out not to lead to the host.
    pub(super) fn drop_link(&self, cl: &Arc<link::Client>) {
        {
            let mut st = self.state();
            if st.client.as_ref().is_some_and(|c| Arc::ptr_eq(c, cl)) {
                st.client = None;
            }
        }
        cl.close();
    }

    /// The endpoint f tells as a code route together with its `reachable` flag from a
    /// single resolver snapshot (so callers never mix `addr` and `reachable`
    /// across cache refreshes).
    pub(super) fn endpoint_route_with_reachability(
        &self,
        f: Option<&Arc<EndpointFn>>,
    ) -> anyhow::Result<(code::Endpoint, bool)> {
        let (addr, reachable) = match f {
            Some(f) => {
                let ep = f().map_err(|e| anyhow!("no public address: {e:#}"))?;
                (ep.addr, ep.reachable)
            }
            None => (
                self.public_addr()
                    .map_err(|e| anyhow!("no public address: {e:#}"))?,
                true,
            ),
        };
        Ok((parse_endpoint(&addr)?, reachable))
    }

    /// Our endpoint as a code route, if we have an IPv4 one.
    pub(super) fn endpoint_route(&self) -> anyhow::Result<code::Endpoint> {
        let addr = self
            .public_addr()
            .map_err(|e| anyhow!("no public address: {e:#}"))?;
        parse_endpoint(&addr)
    }

    /// Use the fresh endpoint immediately. Only a stale address needs confirmation.
    pub(super) fn confirmed_route(&self) -> anyhow::Result<code::Endpoint> {
        if let (Some(_), Some(pu)) = (&self.opt.fresh_endpoint, &self.opt.punch) {
            // An error comes from a resolve that failed just now: not again.
            let Some(resolve) = &self.opt.endpoint else {
                return self.endpoint_route();
            };
            let ep = resolve()?;
            let e = parse_endpoint(&ep.addr)?;
            if ep.is_fresh() {
                return Ok(e);
            }
            let stun = pu.endpoint();
            if stun.is_ok_and(|r| r.mapped.ip().to_canonical() == e.ip) {
                return Ok(e);
            }
        }
        self.endpoint_route()
    }

    /// Whether inbound from the internet has been seen.
    pub(super) fn endpoint_verified(&self) -> (bool, nat::Endpoint) {
        match self.opt.endpoint.as_ref().map(|f| f()) {
            Some(Ok(ep)) => (ep.verified, ep),
            _ => (false, nat::Endpoint::default()),
        }
    }

    /// Our SDR route, if the game gave us a Steam id and the bridge is up;
    /// otherwise the reason.
    pub(super) fn steam_route(&self, steam: &str) -> (Option<code::Steam>, String) {
        let Some(id64) = uid::steam_id64(steam) else {
            return (None, "the game reported no Steam id".into());
        };
        let (account_id, ok) = code::account_id(id64);
        if !ok {
            return (None, format!("{id64} is not a player account"));
        }
        let Some(b) = &self.opt.bridge else {
            return (None, "this helper has no SDR bridge".into());
        };
        let (ready, why) = b.ready();
        if !ready {
            return (None, why);
        }
        (
            Some(code::Steam {
                flags: 0,
                account_id,
                key: self.opt.link_key,
            }),
            String::new(),
        )
    }

    /// The host's code with its UDP address, when STUN knows it. The TCP
    /// route is the one the endpoint resolver found (the configured relay port
    /// or default port on the UDP IP when it found none, or when the TCP
    /// endpoint is an unreachable LAN fallback); on another reachable WAN IP
    /// there is no punch code.
    pub(super) fn punch_code(&self, tcp: Option<(code::Endpoint, bool)>) -> Option<String> {
        let pu = self.opt.punch.as_ref()?;
        let r = match pu.endpoint() {
            Ok(r) => r,
            Err(e) => {
                logf!(
                    self.opt.log,
                    "master: join code without a punch address: {e:#}"
                );
                return None;
            }
        };
        let udp_ip = r.mapped.ip().to_canonical();
        let default_port = if self.opt.relay_port != 0 {
            self.opt.relay_port
        } else {
            code::DEFAULT_PORT
        };
        let mut ep = code::Endpoint::new(udp_ip, default_port);
        if let Some((t, tcp_reachable)) = tcp {
            ep.port = t.port;
            if t.ip.to_canonical() != udp_ip {
                if !tcp_reachable && nat::is_public_ipv4(udp_ip) {
                    logf!(
                        self.opt.log,
                        "master: TCP endpoint {} is unreachable LAN; using UDP WAN {udp_ip}:{} for punch code",
                        t.ip,
                        ep.port
                    );
                } else {
                    // Two WAN addresses: the code has room for one, keep the TCP one.
                    logf!(
                        self.opt.log,
                        "master: join code without a punch address: UDP leaves by {udp_ip}, TCP is reached at {}",
                        t.ip
                    );
                    return None;
                }
            }
        }
        let short = code::encode_punch(ep, r.mapped.port()).ok()?;
        let note = if r.mapping == nat::Mapping::Symmetric {
            "; guests will likely need a reply code or a Steam invitation"
        } else {
            ""
        };
        logf!(
            self.opt.log,
            "master: punch address {} (NAT mapping {}{note})",
            r.mapped,
            r.mapping
        );
        Some(short)
    }

    /// The cascade's route for a code with a punch address: the host either
    /// answers within punch::ANSWER_WAIT and the link goes through the
    /// tunnel, or the player gets the reply code to send. relay for the link
    /// is the tunnel's loopback address, so the game's relay connection takes
    /// the same way (guest_relay_addr).
    pub(super) fn punch_route(
        &self,
        c: &code::Code,
        try_route: &mut TryRoute<'_>,
        failures: &mut Vec<String>,
    ) -> anyhow::Result<Option<Value>> {
        let (Some(pu), Some(target)) = (&self.opt.punch, c.punch) else {
            return Ok(None);
        };
        let what = format!("punch {}", target.addr());
        let fwd = match pu.dial(&target.addr().to_string()) {
            Ok(f) => f,
            Err(e) => {
                logf!(
                    self.opt.log,
                    "master: route {what} failed: {}",
                    code::mask(&format!("{e:#}"))
                );
                return Err(e);
            }
        };
        // DIRECT_PROBE_TIMEOUT, not SDR_CALL_TIMEOUT: TCP 3 s + its probe 5 s +
        // the answer wait 5 s + this 5 s stays inside the game's 20 s timeout.
        let dial = || connect(&fwd, DEFAULT_DIRECT_TIMEOUT);
        match try_route(&what, &fwd, &dial, 0, DIRECT_PROBE_TIMEOUT) {
            Ok(v) => Ok(Some(v)),
            Err(f) => {
                failures.push(f);
                Ok(None)
            }
        }
    }

    /// Handles a reply code the host entered in its join box; the answer is
    /// always an error text the game shows.
    pub(super) fn punch_reply(&self, r: code::Endpoint) -> anyhow::Error {
        let Some(pu) = &self.opt.punch else {
            return anyhow!("This is a reply code, but this helper has no UDP socket for it");
        };
        if let Err(e) = pu.toward(&r.addr().to_string()) {
            return anyhow!("Reply code: {e:#}");
        }
        anyhow!(
            "Reply code accepted: this PC now opens the way to the player at {} for 2 minutes. \
             Host the game and ask them to join again.",
            r.addr()
        )
    }

    /// The host's game asks its own master for the relay and gets
    /// "R127.0.0.1:<port>:<pw>": it reaches its relay on loopback. The game
    /// builds the guests' WServer id from the same host and port
    /// (Lobby.setupPlatform callback @26421) and sends it to them in a lobby
    /// message (StartClients; a drop-in joiner gets game.options.multi.serverID
    /// the same way), which our masters carry as lobby/chat. On another PC that
    /// address is the guest's own machine, so a guest's master puts the
    /// address it joined over (route, "ip:port") in its place before the
    /// message reaches its game: the endpoint it dialed, or the bridge's
    /// relay_addr over SDR.
    pub(super) fn guest_relay_addr(
        &self,
        args: Option<Box<RawValue>>,
        route: &str,
    ) -> Option<Box<RawValue>> {
        let Ok(a) = route.parse::<SocketAddr>() else {
            return args;
        };
        let raw = args.as_ref()?;
        let Ok(mut m) = serde_json::from_str::<Map<String, Value>>(raw.get()) else {
            return args;
        };
        let Some(Value::String(msg)) = m.get("msg") else {
            return args;
        };
        let (out, n) = rewrite_wserver(msg, &a.ip().to_string(), &a.port().to_string());
        if n == 0 {
            return args;
        }
        m.insert("msg".into(), Value::String(out));
        let Ok(r) = to_raw_value(&m) else {
            return args;
        };
        logf!(
            self.opt.log,
            "master: host's relay address 127.0.0.1 -> {route} in a lobby message ({n} id(s)); \
             the game connects over the route it joined by"
        );
        Some(r)
    }
}

/// Normalizes `shortCode` inside forwarded `lobby/resolveShortCode` JSON args
/// while preserving all other fields, so even an older unpatched host matches
/// formatted guest input (lowercase, dashes, spaces, Crockford look-alikes).
pub(super) fn normalize_resolve_args(args: Option<&RawValue>) -> Option<Box<RawValue>> {
    let raw = args?;
    let Ok(mut m) = serde_json::from_str::<Map<String, Value>>(raw.get()) else {
        return Some(raw.to_owned());
    };
    if let Some(Value::String(s)) = m.get("shortCode") {
        let norm = code::normalize(s);
        if norm != *s {
            m.insert("shortCode".into(), Value::String(norm));
            if let Ok(r) = to_raw_value(&m) {
                return Some(r);
            }
        }
    }
    Some(raw.to_owned())
}

/// Matches `y(\d+):W127\.0\.0\.1%3A(\d+)%3A` at i: (end of the length
/// digits, end of the match).
fn wserver_at(m: &[u8], i: usize) -> Option<(usize, usize)> {
    const HOST: &[u8] = b"W127.0.0.1%3A";
    let digits = |from: usize| from + m[from..].iter().take_while(|b| b.is_ascii_digit()).count();
    if m.get(i) != Some(&b'y') {
        return None;
    }
    let len_end = digits(i + 1);
    if len_end == i + 1 || m.get(len_end) != Some(&b':') || !m[len_end + 1..].starts_with(HOST) {
        return None;
    }
    let port = len_end + 1 + HOST.len();
    let port_end = digits(port);
    if port_end == port || !m[port_end..].starts_with(b"%3A") {
        return None;
    }
    Some((len_end, port_end + 3))
}

/// Replaces host and port of each "y<len>:W127.0.0.1%3A<port>%3A..." string in
/// msg, fixing its length prefix; the rest of the id (the password) is kept as
/// encoded. In a haxe-serialized string ':' only appears encoded (%3A) inside
/// the content, so the pattern cannot start inside another string; nor inside
/// a Bytes value, whose haxe base64 alphabet (A-Z a-z 0-9 % :) has no '.'.
pub(super) fn rewrite_wserver(msg: &str, host: &str, port: &str) -> (String, usize) {
    let m = msg.as_bytes();
    let (mut out, mut n, mut last, mut i) = (Vec::new(), 0, 0, 0);
    while i < m.len() {
        let Some((len_end, end)) = wserver_at(m, i) else {
            i += 1;
            continue;
        };
        let body = len_end + 1; // after "y<len>:"
        let limit = msg[i + 1..len_end]
            .parse::<usize>()
            .ok()
            .and_then(|size| body.checked_add(size));
        if let Some(limit) = limit.filter(|&s| i >= last && s <= m.len() && s >= end) {
            let mut token = format!("W{host}%3A{port}%3A").into_bytes();
            token.extend_from_slice(&m[end..limit]);
            out.extend_from_slice(&m[last..i]);
            out.extend_from_slice(format!("y{}:", token.len()).as_bytes());
            out.extend_from_slice(&token);
            last = limit;
            n += 1;
        }
        i = end; // matches never overlap, as with regexp FindAll
    }
    if n == 0 {
        return (msg.into(), 0);
    }
    out.extend_from_slice(&m[last..]);
    match String::from_utf8(out) {
        Ok(s) => (s, n),
        Err(_) => (msg.into(), 0), // a length that cut a character: not one of ours
    }
}
