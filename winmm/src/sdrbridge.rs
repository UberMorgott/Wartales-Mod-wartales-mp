//! The master-link over SDR: per-peer byte streams (`Conn`) on top of
//! reliable ISteamNetworkingMessages on their own channel, so the
//! master-to-master lobby traffic needs no public endpoint at all.
//!
//! The SDR side is a `Wire`: in the game `crate::steam::Sdr` (direct calls into
//! the in-process transport, channels 100 and 101), in tests `switch::Switch`.
//!
//! Inside each SDR message the stream layer adds one byte: 1 = data, 2 = end
//! of stream (the peer closed its side), 3 = ping. A process that dies sends no
//! end of stream and Steam reports nothing, so both sides ping and a stream
//! gone silent is closed. v0.3.10 reads a ping as empty data and sends none; a
//! peer that never pinged is never closed for its silence. 4, 5 and 6 carry the
//! game's relay connection (see tunnel) on channel 101 after a negotiated hello.

use std::collections::{HashMap, VecDeque};
use std::io::{self, ErrorKind};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use crate::conn::{Conn, ConnRef};
use crate::sendq::Queue;
use crate::{logf, Log};

#[cfg(feature = "harness")]
pub mod harness;
mod tunnel;

#[cfg(test)]
pub mod switch;

/// The SDR channel the master-link uses. The game's SteamService only uses
/// channel 0 and the shim serves it channels 0..7, so nothing the game does
/// can reach this one.
pub const CHANNEL: i32 = 100;
pub const GAME_CHANNEL: i32 = 101;

const OP_DATA: u8 = 1;
const OP_FIN: u8 = 2;
const OP_PING: u8 = 3;

/// The pings come from the bridge's own thread, so a loading or paused game
/// still sends them.
const PING_EVERY: Duration = Duration::from_secs(10);
/// The first one is early: it tells the peer that our silence means something.
const FIRST_PING: Duration = Duration::from_secs(1);
/// How long a peer that pings may be silent.
const SILENCE: Duration = Duration::from_secs(45);
/// The most one round of run counts, so that a process that was suspended
/// reads what waits for it before it judges anybody.
const MAX_TICK: Duration = Duration::from_secs(1);

/// Keeps one SDR message well under Steam's 512 KiB limit.
const MAX_CHUNK: usize = 64 * 1024;
/// A proxy-link never legitimately queues this many frames.
const PEER_QUEUE: usize = 256;
const MAX_HANDLERS: usize = 32;
const RESET_TIMEOUT: Duration = Duration::from_secs(1);

/// How the wire's refusal ends when the send buffer is full (EResult
/// LimitExceeded): more than the link takes was sent, a world to load say.
const BUFFER_FULL: &str = "EResult 25";
const FULL_RETRY: Duration = Duration::from_millis(5);

/// Go's ErrNotReady: errors of this kind mean SDR cannot carry streams yet.
pub const NOT_READY: ErrorKind = ErrorKind::NotConnected;

fn not_ready() -> io::Error {
    io::Error::new(NOT_READY, "SDR not ready")
}

/// The transport's verdict on SDR.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// A verdict exists (ok or unavailable); false while pending.
    pub known: bool,
    /// SDR works in the game process.
    pub ok: bool,
    /// Why not, or why still pending.
    pub reason: String,
}

/// What the bridge needs from SDR. Channels are ordered independently.
pub trait Wire: Send + Sync {
    fn status(&self) -> Status;
    /// One reliable message to peer; Err(text) when Steam refused it.
    fn send(&self, peer: u64, channel: i32, msg: &[u8]) -> Result<(), String>;
    /// What arrived since the last call, with the sender; never blocks.
    fn recv(&self, channel: i32) -> Vec<(u64, Vec<u8>)>;
    /// The desired friends-list lobby invite ("" clears); false if invalid.
    fn set_lobby_invite(&self, invite: &str) -> bool;
}

// ---------------------------------------------------------------- bridge

/// Receives a stream opened by a remote peer (host side), with its SteamID64.
pub type OnPeer = Arc<dyn Fn(ConnRef, u64) + Send + Sync>;

/// Streams to other players over SDR.
pub struct Bridge {
    me: Weak<Bridge>,
    wire: Arc<dyn Wire>,
    log: Log,
    mu: Mutex<State>,
    /// Serializes stream replacement, writes and local closes in wire order.
    wmu: Mutex<()>,
    tunnel_id: AtomicU32, // the last tunnel opened here
}

struct State {
    peers: HashMap<u64, Arc<Peer>>,
    on_peer: Option<OnPeer>,
    relay: Option<SocketAddr>, // where tunnels from remote guests end
    stopped: bool,
    handlers: usize, // includes callbacks still unwinding after FIN
    doors: HashMap<u64, std::net::TcpListener>, // per host, where our game finds its relay
}

impl Bridge {
    /// A bridge on wire (in the game: `Arc::new(crate::steam::Sdr)`).
    pub fn new(wire: Arc<dyn Wire>, log: Log) -> Arc<Bridge> {
        Arc::new_cyclic(|me| Bridge {
            me: me.clone(),
            wire,
            log,
            mu: Mutex::new(State {
                peers: HashMap::new(),
                on_peer: None,
                relay: None,
                stopped: false,
                handlers: 0,
                doors: HashMap::new(),
            }),
            wmu: Mutex::new(()),
            tunnel_id: AtomicU32::new(0),
        })
    }

    /// Go's OnPeer: streams opened by remote peers go to f; unset drops them.
    pub fn set_on_peer(&self, f: impl Fn(ConnRef, u64) + Send + Sync + 'static) {
        self.mu.lock().unwrap().on_peer = Some(Arc::new(f));
    }

    /// Publishes the desired native Steam lobby invite (an empty one clears
    /// it); invalid ones are ignored. Never waits for Steam.
    pub fn set_lobby_invite(&self, invite: &str) {
        if invite.len() <= 32 && invite.bytes().all(|c| (33..=126).contains(&c)) {
            self.wire.set_lobby_invite(invite);
        }
    }

    /// The transport's current verdict.
    pub fn status(&self) -> Status {
        self.wire.status()
    }

    /// Whether streams can be opened right now, and if not, why.
    pub fn ready(&self) -> (bool, String) {
        let st = self.status();
        if st.ok {
            (true, String::new())
        } else if st.known {
            (false, format!("SDR unavailable: {}", st.reason))
        } else {
            (false, format!("SDR still initialising: {}", st.reason))
        }
    }

    /// Delivers what arrives to the streams until stop is set (polled at 20
    /// ms: the proxy-link is command traffic; at 1 ms while a game runs through
    /// a tunnel). Then every open stream ends with NOT_READY and the lobby
    /// advert is withdrawn.
    pub fn run(&self, stop: &AtomicBool) {
        guard(&self.log, "receiver", || {
            let mut last = Instant::now();
            while !stop.load(Ordering::SeqCst) {
                let now = Instant::now();
                let mut idle = true;
                for channel in [CHANNEL, GAME_CHANNEL] {
                    for (peer, msg) in self.wire.recv(channel) {
                        idle = false;
                        self.deliver(peer, channel, msg);
                    }
                }
                self.accept_doors();
                let game = self.tick((now - last).min(MAX_TICK));
                last = now;
                std::thread::sleep(Duration::from_millis(if idle && !game { 20 } else { 1 }));
            }
        });
        let peers = {
            let mut s = self.mu.lock().unwrap();
            s.stopped = true;
            s.doors.clear();
            std::mem::take(&mut s.peers)
        };
        for p in peers.values() {
            p.remote_closed(End::Err(NOT_READY, not_ready().to_string()));
        }
        self.wire.set_lobby_invite("");
    }

    /// Sends the pings that are due and closes the streams whose peer is gone;
    /// dt has passed since the last call. Whether any tunnel is open.
    pub(crate) fn tick(&self, dt: Duration) -> bool {
        let mut game = false;
        let peers: Vec<_> = self.mu.lock().unwrap().peers.values().cloned().collect();
        for p in peers {
            let (ping, gone, pending) = {
                let mut st = p.st.lock().unwrap();
                game |= !st.tunnels.is_empty();
                st.silent += dt;
                st.ping_in = st.ping_in.saturating_sub(dt);
                let ping = st.ping_in.is_zero();
                if ping {
                    st.ping_in = PING_EVERY;
                }
                (
                    ping,
                    st.pings && st.silent >= SILENCE,
                    !st.refused.is_empty(),
                )
            };
            if gone {
                logf!(
                    self.log,
                    "sdr-bridge: nothing from {} for {} s, closing its stream",
                    p.id,
                    SILENCE.as_secs()
                );
                p.end(End::Err(
                    ErrorKind::TimedOut,
                    "the other player's game stopped answering".into(),
                ));
                continue;
            }
            if pending {
                p.flush_refusals();
            }
            if ping {
                let _w = self.wmu.lock().unwrap();
                if p.st.lock().unwrap().end.is_none() {
                    // Not self.send: a hiccup must not end a stream nobody writes to.
                    if self.wire.send(p.id, CHANNEL, &[OP_PING]).is_err() {
                        p.st.lock().unwrap().ping_in = FIRST_PING;
                    }
                }
            }
        }
        game
    }

    /// Routes one SDR message to its stream, opening one for a new peer.
    fn deliver(&self, peer: u64, channel: i32, payload: Vec<u8>) {
        if payload.is_empty() {
            return;
        }
        let op = payload[0];
        if channel == GAME_CHANNEL {
            let p = self.mu.lock().unwrap().peers.get(&peer).cloned();
            if let Some(p) = p {
                p.tunnel_message(&payload);
            }
            return;
        }
        if payload.len() > 1 + MAX_CHUNK || !matches!(op, OP_DATA | OP_FIN | OP_PING) {
            return;
        }
        let mut s = self.mu.lock().unwrap();
        let p = if let Some(p) = s.peers.get(&peer).cloned() {
            drop(s);
            p
        } else {
            let on_peer = if let (Some(f), OP_DATA) = (&s.on_peer, op) {
                f.clone()
            } else {
                drop(s);
                logf!(
                    self.log,
                    "sdr-bridge: {} bytes from unknown peer {peer} dropped",
                    payload.len() - 1
                );
                return;
            };
            if s.handlers >= MAX_HANDLERS {
                return;
            }
            s.handlers += 1;
            let p = self.new_peer(&mut s, peer, true);
            drop(s);
            logf!(self.log, "sdr-bridge: incoming stream from {peer}");
            let (c, b) = (p.clone(), p.b.clone());
            let worker = std::thread::Builder::new().spawn(move || {
                guard(&b.log, "OnPeer", || on_peer(c, peer));
                b.mu.lock().unwrap().handlers -= 1;
            });
            if let Err(e) = worker {
                self.mu.lock().unwrap().handlers -= 1;
                logf!(self.log, "sdr-bridge: cannot serve {peer}: {e}");
                p.close();
                return;
            }
            p
        };
        p.st.lock().unwrap().silent = Duration::ZERO;
        if op == OP_PING {
            p.st.lock().unwrap().pings = true;
            return;
        }
        if op == OP_FIN {
            self.forget(peer, &p);
            p.remote_closed(End::Eof);
            return;
        }
        p.push(payload);
    }

    /// Opens a stream to peer (guest side). Errors of kind NOT_READY name why.
    pub fn dial(&self, peer: u64) -> io::Result<ConnRef> {
        let (ok, why) = self.ready();
        if !ok {
            return Err(io::Error::new(NOT_READY, format!("{}: {why}", not_ready())));
        }
        // FIN and the new hello must stay ordered, even after a process restart.
        let deadline = Instant::now() + RESET_TIMEOUT;
        let mut w = self.wmu.lock().unwrap();
        let old = self.mu.lock().unwrap().peers.remove(&peer);
        if let Some(old) = old {
            old.remote_closed(End::Err(
                ErrorKind::Other,
                "replaced by a new stream".into(),
            ));
        }
        loop {
            match self.send(peer, &[OP_FIN]) {
                Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                    drop(w);
                    std::thread::sleep(FULL_RETRY);
                    w = self.wmu.lock().unwrap();
                    if self.mu.lock().unwrap().peers.contains_key(&peer) {
                        return Err(io::Error::other("SDR dial superseded"));
                    }
                }
                result => {
                    result?;
                    let mut s = self.mu.lock().unwrap();
                    if s.stopped {
                        return Err(not_ready());
                    }
                    return Ok(self.new_peer(&mut s, peer, false));
                }
            }
        }
    }

    /// Registers a stream; the caller holds mu (passes its guard).
    fn new_peer(&self, s: &mut State, peer: u64, incoming: bool) -> Arc<Peer> {
        let p = Arc::new(Peer {
            b: self.me.upgrade().expect("bridge alive while in use"),
            id: peer,
            incoming,
            st: Mutex::new(PeerState {
                q: VecDeque::new(),
                rest: Vec::new(),
                off: 0,
                end: None,
                ping_in: if incoming { Duration::ZERO } else { FIRST_PING },
                silent: Duration::ZERO,
                pings: false,
                session: None,
                refused: VecDeque::new(),
                tunnels: HashMap::new(),
            }),
            cv: Condvar::new(),
        });
        s.peers.insert(peer, p.clone());
        p
    }

    /// Whether peer has pinged on its open stream.
    #[cfg(test)]
    pub(crate) fn pings(&self, peer: u64) -> bool {
        let p = self.mu.lock().unwrap().peers.get(&peer).cloned();
        p.is_some_and(|p| p.st.lock().unwrap().pings)
    }

    fn forget(&self, peer: u64, p: &Peer) {
        let mut s = self.mu.lock().unwrap();
        if s.peers
            .get(&peer)
            .is_some_and(|q| std::ptr::eq(&raw const **q, p))
        {
            s.peers.remove(&peer);
            if s.doors.len() > 1 {
                s.doors.remove(&peer);
            }
        }
    }

    /// Sends one message; the caller holds wmu. A refusal ends peer's stream
    /// with Steam's reason, but for WouldBlock: its send buffer is full.
    fn send(&self, peer: u64, payload: &[u8]) -> io::Result<()> {
        let channel = if tunnel::is_tunnel(payload[0]) {
            GAME_CHANNEL
        } else {
            CHANNEL
        };
        self.wire.send(peer, channel, payload).map_err(|text| {
            if text.ends_with(BUFFER_FULL) {
                return io::Error::new(ErrorKind::WouldBlock, format!("SDR: {text}"));
            }
            logf!(
                self.log,
                "sdr-bridge: send to {peer} refused by Steam: {text}"
            );
            let p = self.mu.lock().unwrap().peers.get(&peer).cloned();
            if let Some(p) = p {
                p.remote_closed(End::Err(ErrorKind::Other, format!("SDR: {text}")));
            }
            io::Error::other(format!("SDR: {text}"))
        })
    }
}

/// Runs a thread body; a panic is logged instead of killing the game.
fn guard(log: &Log, what: &str, f: impl FnOnce()) {
    if let Err(p) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        let msg = p
            .downcast_ref::<&str>()
            .map(std::string::ToString::to_string)
            .or_else(|| p.downcast_ref::<String>().cloned());
        logf!(
            log,
            "sdr-bridge: {what} panicked: {}",
            msg.unwrap_or_default()
        );
    }
}

// ---------------------------------------------------------------- streams

/// One byte stream to one peer over SDR: reliable and ordered per channel, so
/// the payloads simply concatenate.
struct Peer {
    // shortcut: Bridge->peers->Peer->Bridge cycle; harmless for the one
    // process-lifetime bridge, use Weak if bridges are ever created per session.
    b: Arc<Bridge>,
    id: u64,
    incoming: bool, // only guests can open tunnels to our relay
    st: Mutex<PeerState>,
    cv: Condvar,
}

struct PeerState {
    q: VecDeque<Vec<u8>>, // whole SDR messages, op byte first

    rest: Vec<u8>,
    off: usize,
    end: Option<End>,
    ping_in: Duration,
    silent: Duration,                      // since the peer's last message
    pings: bool,                           // the peer has pinged, so it always will
    session: Option<u64>,                  // established by link/hello, not a ping
    refused: VecDeque<u32>,                // tunnel ends waiting for Steam buffer space
    tunnels: HashMap<u32, tunnel::Tunnel>, // to the local end of each
}

#[derive(Clone)]
enum End {
    Eof,
    Err(ErrorKind, String),
}

impl Peer {
    fn push(&self, data: Vec<u8>) {
        let mut st = self.st.lock().unwrap();
        if st.end.is_some() {
            return;
        }
        if st.q.len() < PEER_QUEUE {
            st.q.push_back(data);
            self.cv.notify_all();
            return;
        }
        drop(st);
        // The reader is not keeping up; a proxy-link never legitimately
        // queues 256 frames, so this is a runaway peer.
        logf!(
            self.b.log,
            "sdr-bridge: stream from {} overflowed, closing it",
            self.id
        );
        self.b.forget(self.id, self);
        self.remote_closed(End::Err(ErrorKind::Other, "stream overflow".into()));
    }

    /// Ends the stream from our side and tells the peer.
    fn end(&self, end: End) {
        let _w = self.b.wmu.lock().unwrap();
        self.b.forget(self.id, self);
        if self.remote_closed(end) {
            let _ = self.b.send(self.id, &[OP_FIN]);
        }
    }

    /// Sends one message, waiting while Steam's send buffer is full.
    fn send(&self, msg: &[u8]) -> io::Result<()> {
        loop {
            {
                let _w = self.b.wmu.lock().unwrap();
                if let Some(end) = &self.st.lock().unwrap().end {
                    let why = match end {
                        End::Eof => "EOF".to_string(),
                        End::Err(_, m) => m.clone(),
                    };
                    return Err(io::Error::new(
                        ErrorKind::BrokenPipe,
                        format!("sdr stream to {} closed: {why}", self.id),
                    ));
                }
                match self.b.send(self.id, msg) {
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                    r => return r,
                }
            }
            std::thread::sleep(FULL_RETRY);
        }
    }

    /// Ends the stream (first end wins): reads drain then fail. Its tunnels end
    /// with it.
    fn remote_closed(&self, end: End) -> bool {
        let mut st = self.st.lock().unwrap();
        if st.end.is_some() {
            return false;
        }
        st.end = Some(end);
        self.cv.notify_all();
        let tunnels = std::mem::take(&mut st.tunnels);
        drop(st);
        for t in tunnels.values() {
            if let tunnel::Tunnel::Open(q) = t {
                q.close();
            }
        }
        true
    }
}

impl Conn for Peer {
    fn enable_tunnel(&self, session: u64) {
        self.st.lock().unwrap().session.get_or_insert(session);
    }

    fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        let mut st = self.st.lock().unwrap();
        loop {
            if st.off < st.rest.len() {
                let n = buf.len().min(st.rest.len() - st.off);
                buf[..n].copy_from_slice(&st.rest[st.off..st.off + n]);
                st.off += n;
                return Ok(n);
            }
            if let Some(d) = st.q.pop_front() {
                (st.rest, st.off) = (d, 1); // skip the op byte
                continue;
            }
            match &st.end {
                Some(End::Eof) => return Ok(0),
                Some(End::Err(k, m)) => return Err(io::Error::new(*k, m.clone())),
                None => st = self.cv.wait(st).unwrap(),
            }
        }
    }

    fn write_all(&self, data: &[u8]) -> io::Result<()> {
        for chunk in data.chunks(MAX_CHUNK) {
            let mut msg = Vec::with_capacity(1 + chunk.len());
            msg.push(OP_DATA);
            msg.extend_from_slice(chunk);
            self.send(&msg)?;
        }
        Ok(())
    }

    // Deadlines are no-ops, as on the Go peerConn.
    fn set_read_timeout(&self, _: Option<Duration>) -> io::Result<()> {
        Ok(())
    }
    fn set_write_timeout(&self, _: Option<Duration>) -> io::Result<()> {
        Ok(())
    }

    fn close(&self) {
        self.end(End::Err(
            ErrorKind::NotConnected,
            "use of closed network connection".into(),
        ));
    }
}

#[cfg(test)]
mod tests;
