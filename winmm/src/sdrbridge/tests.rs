mod mixed;
use super::switch::Switch;
use super::*;
use crate::conn::Io;
use std::io::{BufRead, BufReader, Read};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Instant;

/// Runs a bridge; dropping it stops Run and joins it (Go's goleak check).
struct Running {
    stop: Arc<AtomicBool>,
    h: Option<JoinHandle<()>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.h.take().unwrap().join().unwrap();
    }
}

fn run(b: &Arc<Bridge>) -> Running {
    let stop = Arc::new(AtomicBool::new(false));
    let (b, s) = (b.clone(), stop.clone());
    Running {
        stop,
        h: Some(std::thread::spawn(move || b.run(&s))),
    }
}

fn start(sw: &Switch, id: u64) -> (Arc<Bridge>, Running) {
    let b = Bridge::new(sw.add(id), Log::discard());
    let r = run(&b);
    assert!(b.ready().0);
    (b, r)
}

fn read_line(c: &ConnRef) -> io::Result<String> {
    let mut s = String::new();
    BufReader::new(Io(c.clone())).read_line(&mut s)?;
    Ok(s)
}

/// Two bridges, each on its own identity; a stream dialed by one arrives at
/// the other's OnPeer, bytes flow both ways in order, and closing one side
/// ends the other's reads.
#[test]
fn streams_over_the_switch() {
    const HOST: u64 = 76_561_197_960_265_728 + 111;
    const GUEST: u64 = 76_561_197_960_265_728 + 222;
    let sw = Switch::new();
    let (hb, _hr) = start(&sw, HOST);
    let (tx, incoming) = mpsc::channel();
    hb.set_on_peer(move |c, peer| {
        let _ = tx.send((c, peer));
    });
    let (gb, _gr) = start(&sw, GUEST);

    let gc = gb.dial(HOST).unwrap();
    gc.write_all(b"hello host\n").unwrap();
    let (hc, peer) = incoming
        .recv_timeout(Duration::from_secs(5))
        .expect("the host never saw the stream");
    assert_eq!(peer, GUEST, "OnPeer from the wrong peer");
    let mut hr = BufReader::new(Io(hc.clone()));
    let mut line = String::new();
    hr.read_line(&mut line).unwrap();
    assert_eq!(line, "hello host\n");
    // A big write is chunked into several SDR messages and reassembled.
    let big = "x".repeat(200 * 1024) + "\n";
    let w = {
        let (hc, big) = (hc.clone(), big.clone());
        std::thread::spawn(move || hc.write_all(big.as_bytes()))
    };
    assert_eq!(read_line(&gc).unwrap(), big);
    w.join().unwrap().unwrap();
    // FIN from the guest ends the host's reads with EOF.
    gc.close();
    line.clear();
    assert_eq!(
        hr.read_line(&mut line).unwrap(),
        0,
        "after the guest closed, host read {line:?}, want EOF"
    );
    // And the guest's own conn is closed for good.
    assert!(
        gc.write_all(b"x").is_err(),
        "write on a closed stream succeeded"
    );
}

/// A send Steam refuses fails with its EResult (the ERR of the old bridge).
#[test]
fn dial_unknown_peer_is_reported() {
    let sw = Switch::new();
    let (b, _r) = start(&sw, 76_561_197_960_265_728 + 1);
    let err = b
        .dial(76_561_197_960_265_728 + 999)
        .err()
        .expect("dial to nobody succeeded");
    assert!(err.to_string().contains("EResult 3"), "dial err = {err}");
}

/// A refused write ends the stream with the reason, for later reads too.
#[test]
fn refused_write_ends_the_stream() {
    const HOST: u64 = 76_561_197_960_265_728 + 611;
    let sw = Switch::new();
    let _host = sw.add(HOST);
    let guest = sw.add(76_561_197_960_265_728 + 622);
    let b = Bridge::new(guest.clone(), Log::discard());
    let c = b.dial(HOST).unwrap();
    guest.set_status(Status::default()); // Steam now refuses every send
    let err = c.write_all(b"x").unwrap_err();
    assert!(
        err.to_string().contains("SDR: SDR not ready"),
        "write err = {err}"
    );
    let err = c.read(&mut [0u8; 1]).unwrap_err();
    assert!(
        err.to_string().contains("SDR: SDR not ready"),
        "read err = {err}"
    );
}

/// Without a ready transport nothing can be dialed, and the reason names its
/// verdict.
#[test]
fn not_ready() {
    let sw = Switch::new();
    let b = Bridge::new(
        sw.unavailable("steam_api64.dll is not loaded in this process"),
        Log::discard(),
    );
    let _r = run(&b);
    let err = b.dial(1).err().expect("dial succeeded");
    assert!(
        err.kind() == NOT_READY && err.to_string().contains("steam_api64.dll is not loaded"),
        "dial err = {err}"
    );
    let ep = sw.pending(5, "Steam API not initialised yet");
    let b2 = Bridge::new(ep.clone(), Log::discard());
    let (ok, why) = b2.ready();
    assert!(
        !ok && why.contains("initialising") && why.contains("not initialised"),
        "ready = {ok}, {why:?}"
    );
    assert!(!b2.status().known);
    ep.set_status(Status {
        known: true,
        ok: true,
        reason: String::new(),
    });
    assert!(b2.ready().0, "pending -> ok not seen");
}

/// Reconnecting without a delivered close, including a restart while the
/// host still holds its old stream.
#[test]
fn redial_resets_remote_stream() {
    const HOST: u64 = 76_561_197_960_265_728 + 311;
    const GUEST: u64 = 76_561_197_960_265_728 + 322;
    let sw = Switch::new();
    let (hb, _hr) = start(&sw, HOST);
    let (tx, incoming) = mpsc::channel();
    hb.set_on_peer(move |c, _| {
        let _ = tx.send(c);
    });
    let (gb, _gr) = start(&sw, GUEST);
    let first = gb.dial(HOST).unwrap();
    first.write_all(b"first\n").unwrap();
    let old = incoming
        .recv_timeout(Duration::from_secs(1))
        .expect("first stream missing");
    assert_eq!(read_line(&old).unwrap(), "first\n");
    let second = gb.dial(HOST).unwrap();
    second.write_all(b"second\n").unwrap();
    let fresh = incoming
        .recv_timeout(Duration::from_secs(1))
        .expect("redial reused the stale remote stream");
    assert_eq!(read_line(&fresh).unwrap(), "second\n");
    assert_eq!(
        old.read(&mut [0u8; 1]).unwrap(),
        0,
        "old stream read, want EOF"
    );
    // Closing the stale handler must not close the replacement stream.
    old.close();
    fresh.write_all(b"reply\n").unwrap();
    assert_eq!(read_line(&second).unwrap(), "reply\n");
    second.close();
}

/// Publications go straight to the transport; invalid ones never do, and a
/// stopped bridge withdraws the advert.
#[test]
fn lobby_invite_published_and_withdrawn() {
    const HOST: u64 = 76_561_197_960_265_728 + 455;
    let sw = Switch::new();
    let b = Bridge::new(sw.add(HOST), Log::discard());
    let next = || {
        sw.lobby_invites
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(3))
            .expect("lobby state was not delivered")
    };
    b.set_lobby_invite(&"x".repeat(33));
    b.set_lobby_invite("bad\nframe");
    b.set_lobby_invite("bad frame");
    b.set_lobby_invite("LATEST");
    let ev = next();
    assert!(ev.peer == HOST && ev.invite == "LATEST", "{ev:?}");
    let r = run(&b);
    drop(r);
    assert_eq!(next().invite, "", "stop did not withdraw the advert");
}

/// Stopping the bridge ends every open stream with NOT_READY.
#[test]
fn stop_ends_streams() {
    const HOST: u64 = 76_561_197_960_265_728 + 511;
    const GUEST: u64 = 76_561_197_960_265_728 + 522;
    let sw = Switch::new();
    let (_hb, _hr) = start(&sw, HOST);
    let (gb, gr) = start(&sw, GUEST);
    let gc = gb.dial(HOST).unwrap();
    drop(gr);
    let err = gc.read(&mut [0u8; 1]).unwrap_err();
    assert_eq!(err.kind(), NOT_READY, "{err}");
}

/// A runaway peer overflows its queue: what was queued still drains, then the
/// reads fail.
#[test]
fn overflow_drains_then_fails() {
    let sw = Switch::new();
    let b = Bridge::new(sw.add(7), Log::discard());
    let p = b.new_peer(&mut b.mu.lock().unwrap(), 7, false);
    for _ in 0..=PEER_QUEUE {
        p.push(vec![OP_DATA, b'x']);
    }
    assert!(
        !b.mu.lock().unwrap().peers.contains_key(&7),
        "overflowed stream still registered"
    );
    let mut got = Vec::new();
    let err = Io(p).read_to_end(&mut got).unwrap_err();
    assert_eq!(got.len(), PEER_QUEUE);
    assert!(err.to_string().contains("stream overflow"), "{err}");
}

/// Fake transport: a FIN blocks until released.
struct ResetWire {
    fin: Mutex<Option<mpsc::Sender<()>>>,
    release: Mutex<mpsc::Receiver<()>>,
    data_frames: Mutex<usize>,
}

impl Wire for ResetWire {
    fn status(&self) -> Status {
        Status {
            known: true,
            ok: true,
            reason: String::new(),
        }
    }
    fn send(&self, _: u64, _: i32, p: &[u8]) -> Result<(), String> {
        if p[0] == OP_FIN {
            drop(self.fin.lock().unwrap().take());
            let _ = self.release.lock().unwrap().recv();
        } else {
            *self.data_frames.lock().unwrap() += 1;
        }
        Ok(())
    }
    fn recv(&self, _: i32) -> Vec<(u64, Vec<u8>)> {
        Vec::new()
    }
    fn set_lobby_invite(&self, _: &str) -> bool {
        true
    }
}

#[test]
fn dial_retires_old_stream_before_reset() {
    let (fin_tx, fin_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let wire = Arc::new(ResetWire {
        fin: Mutex::new(Some(fin_tx)),
        release: Mutex::new(release_rx),
        data_frames: Mutex::new(0),
    });
    let b = Bridge::new(wire.clone(), Log::discard());
    let old = b.new_peer(&mut b.mu.lock().unwrap(), 123, false);
    let dialed = {
        let b = b.clone();
        std::thread::spawn(move || b.dial(123).map(|_| ()))
    };
    let _ = fin_rx.recv(); // FIN is on the wire
    assert!(
        old.st.lock().unwrap().end.is_some(),
        "old stream remains writable while reset is on the wire"
    );
    let written = {
        let old = old.clone();
        std::thread::spawn(move || old.write_all(b"stale"))
    };
    let closed = {
        let old = old.clone();
        std::thread::spawn(move || old.close())
    };
    let t0 = Instant::now();
    drop(release_tx);
    dialed.join().unwrap().unwrap();
    assert!(
        written.join().unwrap().is_err(),
        "old write succeeded after reset"
    );
    closed.join().unwrap();
    assert!(t0.elapsed() < Duration::from_secs(5));
    assert_eq!(
        *wire.data_frames.lock().unwrap(),
        0,
        "stale data followed reset"
    );
}

/// A guest whose process died sends no FIN: its stream ends once it has been
/// silent for SILENCE, and not while it still pings.
#[test]
fn dead_peer_ends_the_stream() {
    const HOST: u64 = 76_561_197_960_265_728 + 711;
    const GUEST: u64 = 76_561_197_960_265_728 + 722;
    let sw = Switch::new();
    let host = sw.add(HOST);
    let guest = sw.add(GUEST);
    let (hb, gb) = (
        Bridge::new(host.clone(), Log::discard()),
        Bridge::new(guest.clone(), Log::discard()),
    );
    let (tx, incoming) = mpsc::channel();
    hb.set_on_peer(move |c, _| {
        let _ = tx.send(c);
    });
    let pump = |b: &Bridge, w: &Arc<super::switch::Endpoint>| {
        b.tick(MAX_TICK);
        for (p, m) in w.recv(CHANNEL) {
            b.deliver(p, CHANNEL, m);
        }
    };
    let gc = gb.dial(HOST).unwrap();
    gc.write_all(b"hello\n").unwrap();
    // The lobby or the loading screen: nobody says anything for ten minutes.
    for _ in 0..600 {
        pump(&gb, &guest);
        pump(&hb, &host);
    }
    let hc = incoming.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(read_line(&hc).unwrap(), "hello\n");
    hc.write_all(b"reply\n").expect("a quiet stream was closed");
    pump(&gb, &guest);
    assert_eq!(read_line(&gc).unwrap(), "reply\n");

    // The guest's process is gone.
    let rounds = (0..600)
        .find(|_| {
            pump(&hb, &host);
            hc.write_all(b"x").is_err()
        })
        .expect("the dead guest was never dropped");
    assert!((30..=60).contains(&rounds), "dropped after {rounds} s");
    let err = hc.read(&mut [0u8; 1]).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::TimedOut, "{err}");
}

/// v0.3.10 sends no pings: its silence means nothing. What it does with ours
/// is queue them like data (every op but FIN), where they add no byte.
#[test]
fn peer_without_pings_is_kept() {
    const HOST: u64 = 76_561_197_960_265_728 + 811;
    let sw = Switch::new();
    let old = sw.add(HOST);
    let b = Bridge::new(sw.add(76_561_197_960_265_728 + 822), Log::discard());
    let c = b.dial(HOST).unwrap();
    for _ in 0..3600 {
        b.tick(MAX_TICK);
    }
    c.write_all(b"still here\n")
        .expect("the old peer was dropped");

    let ob = Bridge::new(old.clone(), Log::discard());
    let p = ob.new_peer(&mut ob.mu.lock().unwrap(), 822, false);
    let got = old.recv(CHANNEL);
    let pings = got.iter().filter(|(_, m)| m[..] == [OP_PING]).count();
    assert!((300..=400).contains(&pings), "{pings} pings in an hour");
    for (_, m) in got.into_iter().rev().take(5).rev() {
        if m[0] != OP_FIN {
            p.push(m);
        }
    }
    assert_eq!(read_line(&(p as ConnRef)).unwrap(), "still here\n");
}

/// The switch with a send buffer: it takes a message and refuses the next few.
pub(super) struct SmallBuffer(
    pub(super) Arc<super::switch::Endpoint>,
    pub(super) Mutex<u32>,
);

impl Wire for SmallBuffer {
    fn status(&self) -> Status {
        self.0.status()
    }
    fn send(&self, peer: u64, channel: i32, msg: &[u8]) -> Result<(), String> {
        if msg == [OP_PING] {
            return self.0.send(peer, channel, msg);
        }
        let mut n = self.1.lock().unwrap();
        *n += 1;
        if !n.is_multiple_of(3) {
            return Err("SendMessageToUser failed: EResult 25".into());
        }
        self.0.send(peer, channel, msg)
    }
    fn recv(&self, channel: i32) -> Vec<(u64, Vec<u8>)> {
        self.0.recv(channel)
    }
    fn set_lobby_invite(&self, invite: &str) -> bool {
        self.0.set_lobby_invite(invite)
    }
}

/// A guest's game connection to the host's relay: a world both ways through a
/// full send buffer, beside the proxy-link; either end closing ends the other,
/// and so does the death of the guest's process.
#[test]
fn tunnel_to_the_relay() {
    const HOST: u64 = 76_561_197_960_265_728 + 911;
    const GUEST: u64 = 76_561_197_960_265_728 + 922;
    let sw = Switch::new();
    let relay = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let small = |id| Arc::new(SmallBuffer(sw.add(id), Mutex::new(0)));
    let hb = Bridge::new(small(HOST), Log::discard());
    let gb = Bridge::new(small(GUEST), Log::discard());
    hb.set_relay(relay.local_addr().unwrap());
    let (tx, incoming) = mpsc::channel();
    hb.set_on_peer(move |c, _| {
        let _ = tx.send(c);
    });
    let (_hr, gr) = (run(&hb), run(&gb));
    let link = gb.dial(HOST).unwrap();
    link.write_all(b"hello\n").unwrap();
    let hlink = incoming.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(read_line(&hlink).unwrap(), "hello\n");
    let until = |what: &str, f: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !f() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    until("no ping", &|| gb.pings(HOST) && hb.pings(GUEST));
    link.enable_tunnel(1);
    hlink.enable_tunnel(1);
    let door = gb.relay_addr(HOST).unwrap();
    assert_eq!(gb.relay_addr(HOST).unwrap(), door);
    assert_eq!(gb.relay_host(&door), Some(HOST));
    let open = || {
        let mut game = std::net::TcpStream::connect(&door).unwrap();
        io::Write::write_all(&mut game, b"GET / HTTP/1.1\r\n").unwrap();
        let mut end = relay.accept().unwrap().0;
        for c in [&game, &end] {
            c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        }
        let mut b = [0; 16];
        end.read_exact(&mut b).unwrap();
        assert_eq!(&b, b"GET / HTTP/1.1\r\n");
        (game, end)
    };

    let (game, end) = open();
    let world: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    for (mut from, mut to) in [(&end, &game), (&game, &end)] {
        let mut got = vec![0; world.len()];
        std::thread::scope(|s| {
            s.spawn(|| io::Write::write_all(&mut from, &world).unwrap());
            to.read_exact(&mut got).unwrap();
        });
        assert!(got == world, "the world arrived damaged");
        hlink.write_all(b"chat\n").unwrap();
        assert_eq!(read_line(&link).unwrap(), "chat\n");
    }
    drop(game);
    assert_eq!((&end).read(&mut [0; 1]).unwrap(), 0, "the game left");
    let (game, end) = open();
    drop(end);
    assert_eq!((&game).read(&mut [0; 1]).unwrap(), 0, "the relay closed");

    // The guest's process dies: no FIN, no end of the tunnel.
    let (_game, end) = open();
    gr.stop.store(true, Ordering::SeqCst);
    drop(gr);
    for _ in 0..50 {
        hb.tick(MAX_TICK);
    }
    assert_eq!(
        (&end).read(&mut [0; 1]).unwrap(),
        0,
        "the relay keeps a dead guest"
    );
}

/// The bridge leads to the relay's websockets, not to the proxy-link behind the
/// same port, and only peers that know tunnels ever get their messages.
#[test]
fn tunnel_refusals() {
    const HOST: u64 = 76_561_197_960_265_728 + 931;
    const GUEST: u64 = 76_561_197_960_265_728 + 942;
    let sw = Switch::new();
    let relay = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    relay.set_nonblocking(true).unwrap();
    let (hb, _hr) = start(&sw, HOST);
    hb.set_relay(relay.local_addr().unwrap());
    let (tx, rx) = mpsc::channel();
    hb.set_on_peer(move |c, _| tx.send(c).unwrap());
    let (gb, _gr) = start(&sw, GUEST);
    let link = gb.dial(HOST).unwrap();
    link.write_all(b"hello\n").unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !gb.pings(HOST) || !hb.pings(GUEST) {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    let say = |b: &Arc<Bridge>, host, what: &[u8]| {
        let mut c = std::net::TcpStream::connect(b.relay_addr(host).unwrap()).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let _ = io::Write::write_all(&mut c, what);
        match c.read(&mut [0; 1]) {
            Ok(n) => n == 0,
            Err(e) => !crate::conn::is_timeout(&e),
        }
    };
    // Ping support alone does not negotiate tunnels, in either direction.
    assert!(say(&gb, HOST, b"GET / HTTP/1.1\r\n"));
    assert!(relay.accept().is_err(), "ping was mistaken for a hello ack");
    hb.assert_unnegotiated_open_ignored(GUEST);
    assert!(
        relay.accept().is_err(),
        "host accepted a tunnel without hello"
    );
    rx.recv_timeout(Duration::from_secs(5))
        .unwrap()
        .enable_tunnel(1);
    link.enable_tunnel(1);
    assert!(say(&gb, HOST, b"{\"uid\":1,\"cmd\":\"link/hello\"}\n"));
    assert!(relay.accept().is_err(), "a proxy-link reached the relay");

    // Even if a ping arrived from an earlier version of this link.
    let old = sw.add(HOST + 1);
    let _link = gb.dial(HOST + 1).unwrap();
    gb.deliver(HOST + 1, CHANNEL, vec![OP_PING]);
    assert!(say(&gb, HOST + 1, b"GET / HTTP/1.1\r\n"));
    assert_eq!(old.recv(GAME_CHANNEL), []);
    let sent = old.recv(CHANNEL);
    assert!(sent.iter().all(|(_, m)| m[0] <= OP_PING), "{sent:?}");
}

#[test]
fn reset_retries_full_buffer() {
    let sw = Switch::new();
    let host = sw.add(1);
    let wire = Arc::new(SmallBuffer(sw.add(2), Mutex::new(0)));
    let b = Bridge::new(wire.clone(), Log::discard());
    let c = b.dial(1).unwrap();
    assert_eq!(*wire.1.lock().unwrap(), 3);
    c.write_all(b"hello").unwrap();
    assert_eq!(
        host.recv(CHANNEL),
        [(2, vec![OP_FIN]), (2, b"\x01hello".to_vec())]
    );
    c.close();
}

#[test]
fn doors_retire() {
    let sw = Switch::new();
    let b = Bridge::new(sw.add(1), Log::discard());
    let retired = b.relay_addr(2).unwrap();
    let last = b.relay_addr(3).unwrap();
    assert!(b.relay_host(&retired).is_none());
    b.run(&AtomicBool::new(true));
    assert!(b.relay_addr(4).is_err());
    for addr in [retired, last] {
        std::net::TcpListener::bind(addr).expect("door still listening");
    }
}

#[test]
fn handler_limit_survives_fin() {
    let sw = Switch::new();
    let b = Bridge::new(sw.add(1), Log::discard());
    let (tx, rx) = mpsc::channel();
    let (release, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    b.set_on_peer(move |_, _| {
        tx.send(()).unwrap();
        let _ = wait.lock().unwrap().recv();
    });
    b.mu.lock().unwrap().handlers = MAX_HANDLERS - 1;
    b.deliver(2, CHANNEL, vec![OP_DATA]);
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    b.deliver(2, CHANNEL, vec![OP_FIN]);
    b.deliver(3, CHANNEL, vec![OP_DATA]);
    assert!(!b.mu.lock().unwrap().peers.contains_key(&3));
    drop(release);
    let until = Instant::now() + Duration::from_secs(5);
    while b.mu.lock().unwrap().handlers == MAX_HANDLERS {
        assert!(Instant::now() < until);
        std::thread::yield_now();
    }
    assert_eq!(b.mu.lock().unwrap().handlers, MAX_HANDLERS - 1);
}
