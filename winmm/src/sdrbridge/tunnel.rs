//! The game's relay connection over the bridge. A game that runs on the host's
//! relay takes websocket connections only; a guest that joined over Steam has no
//! route to that port. So its master gives its game a loopback address
//! (relay_addr), and what connects there travels beside the proxy-link to the
//! host's relay, as punch::tunnel does over UDP.
//!
//! Messages: [op][id: u32 le][hello session: u64 le][bytes]. 4 opens a tunnel and carries the first
//! bytes, 5 carries more, 6 ends it. Tunnels live no longer than the peer's
//! stream, so a crashed guest leaves the relay when its silence is noticed.

use std::net::{TcpListener, TcpStream};

use super::{
    guard, io, logf, Arc, Bridge, ConnRef, Duration, Ordering, Peer, Queue, SocketAddr, MAX_CHUNK,
};

const OP_OPEN: u8 = 4;
const OP_BYTES: u8 = 5;
const OP_END: u8 = 6;
const HEAD: usize = 13;

/// A guest's game holds one, and an old one for a moment when it reconnects.
const MAX_TUNNELS: usize = 8;
/// How far the local end may fall behind: two of the game's largest frames.
const SYNC_BUDGET: usize = 128 << 20;
const GUEST_BUDGET: usize = 20 << 20; // two guest frames
const MAX_REFUSALS: usize = 2 * MAX_TUNNELS;

pub(super) enum Tunnel {
    Connecting(Vec<u8>),
    Open(Queue),
}

fn header(op: u8, id: u32, session: u64) -> [u8; HEAD] {
    let mut h = [0; HEAD];
    h[0] = op;
    h[1..5].copy_from_slice(&id.to_le_bytes());
    h[5..].copy_from_slice(&session.to_le_bytes());
    h
}

const CONNECT: Duration = Duration::from_millis(500);

pub(super) fn is_tunnel(op: u8) -> bool {
    (OP_OPEN..=OP_END).contains(&op)
}

impl Bridge {
    /// Where the tunnels of remote guests end: our relay.
    pub fn set_relay(&self, to: SocketAddr) {
        self.mu.lock().unwrap().relay = Some(to);
    }

    pub fn has_relay(&self) -> bool {
        self.mu.lock().unwrap().relay.is_some()
    }

    /// Keep a door across redials to the same host. Retire idle doors on a host switch.
    pub fn relay_addr(&self, host: u64) -> io::Result<String> {
        let mut s = self.mu.lock().unwrap();
        if s.stopped {
            return Err(super::not_ready());
        }
        let super::State { doors, peers, .. } = &mut *s;
        doors.retain(|id, _| *id == host || peers.contains_key(id));
        if let Some(ln) = doors.get(&host) {
            return Ok(ln.local_addr()?.to_string());
        }
        let ln = TcpListener::bind("127.0.0.1:0")?;
        ln.set_nonblocking(true)?;
        let addr = ln.local_addr()?.to_string();
        doors.insert(host, ln);
        Ok(addr)
    }

    pub fn relay_host(&self, addr: &str) -> Option<u64> {
        let addr: SocketAddr = addr.parse().ok()?;
        let s = self.mu.lock().unwrap();
        s.doors
            .iter()
            .find(|(_, ln)| ln.local_addr().ok() == Some(addr))
            .map(|(h, _)| *h)
    }

    /// Poll alongside Steam. No blocked accept thread survives the listener.
    pub(super) fn accept_doors(&self) {
        let accepted: Vec<_> = self
            .mu
            .lock()
            .unwrap()
            .doors
            .iter()
            .filter_map(|(&host, ln)| ln.accept().ok().map(|(c, _)| (host, c)))
            .collect();
        for (host, c) in accepted {
            if c.set_nonblocking(false).is_ok() {
                self.open(host, c);
            }
        }
    }

    /// Reserve a slot before spawning a reader.
    fn open(&self, host: u64, c: TcpStream) {
        let p = self.mu.lock().unwrap().peers.get(&host).cloned();
        let Some(p) = p.filter(|p| !p.incoming) else {
            return;
        };
        let id = self
            .tunnel_id
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        let _ = c.set_nodelay(true);
        let c: ConnRef = Arc::new(c);
        let mut st = p.st.lock().unwrap();
        let Some(session) = st.session else { return };
        if st.end.is_some() || st.tunnels.len() >= MAX_TUNNELS {
            return;
        }
        st.tunnels
            .insert(id, Tunnel::Open(Queue::new(c.clone(), SYNC_BUDGET)));
        drop(st);
        logf!(self.log, "sdr-bridge: tunnel {id} to the relay of {host}");
        let reader = p.clone();
        if let Err(e) = std::thread::Builder::new().spawn(move || {
            guard(&reader.b.log, "tunnel", || {
                reader.carry(id, session, &c, OP_OPEN);
            });
        }) {
            p.st.lock().unwrap().tunnels.remove(&id);
            logf!(self.log, "sdr-bridge: cannot open tunnel {id}: {e}");
        }
    }
}

impl Peer {
    fn carry(&self, id: u32, session: u64, c: &ConnRef, mut op: u8) {
        let mut buf = vec![0; HEAD + MAX_CHUNK];
        buf[..HEAD].copy_from_slice(&header(op, id, session));
        // TCP may split even the GET prefix. The host checks all four bytes.
        let mut n = HEAD;
        while let Ok(got @ 1..) = c.read(&mut buf[n..]) {
            n += got;
            if op == OP_OPEN && n < HEAD + 4 {
                continue;
            }
            buf[0] = op;
            if self.send(&buf[..n]).is_err() {
                break;
            }
            op = OP_BYTES;
            n = HEAD;
        }
        let t = self.st.lock().unwrap().tunnels.remove(&id);
        if let Some(Tunnel::Open(q)) = t {
            q.close();
            let _ = self.send(&header(OP_END, id, session));
        }
        logf!(
            self.b.log,
            "sdr-bridge: tunnel {id} with {} closed",
            self.id
        );
    }

    pub(super) fn tunnel_message(self: &Arc<Self>, m: &[u8]) {
        let Some((head, bytes)) = m.split_at_checked(HEAD) else {
            return;
        };
        let id = u32::from_le_bytes(head[1..5].try_into().unwrap());
        let session = u64::from_le_bytes(head[5..].try_into().unwrap());
        let mut st = self.st.lock().unwrap();
        // A FIN on channel 100 may overtake the old game's frames on 101.
        if st.end.is_some()
            || st.session != Some(session)
            || !is_tunnel(head[0])
            || bytes.len() > MAX_CHUNK
        {
            return;
        }
        st.silent = Duration::ZERO;
        match head[0] {
            OP_OPEN => {
                // The shared listener also speaks proxy-link. Only allow WebSockets.
                if self.incoming
                    && bytes.starts_with(b"GET ")
                    && st.tunnels.len() < MAX_TUNNELS
                    && !st.tunnels.contains_key(&id)
                {
                    st.tunnels.insert(id, Tunnel::Connecting(bytes.to_vec()));
                    drop(st);
                    let relay = self.b.mu.lock().unwrap().relay;
                    return self.connect(id, session, move || {
                        TcpStream::connect_timeout(&relay.ok_or_else(super::not_ready)?, CONNECT)
                    });
                }
            }
            OP_END => {
                // Keep the slot until its worker returns, even on cancellation.
                if let Some(Tunnel::Connecting(buf)) = st.tunnels.get_mut(&id) {
                    buf.clear();
                    return;
                }
                let t = st.tunnels.remove(&id);
                drop(st);
                if let Some(Tunnel::Open(q)) = t {
                    q.drain();
                }
                return;
            }
            _ if !bytes.is_empty() => match st.tunnels.get_mut(&id) {
                Some(Tunnel::Open(q)) => {
                    let q = q.clone();
                    drop(st);
                    let _ = q.send(&[bytes]);
                    return;
                }
                Some(Tunnel::Connecting(buf)) if buf.is_empty() => return,
                Some(Tunnel::Connecting(buf)) if buf.len() + bytes.len() <= MAX_CHUNK => {
                    return buf.extend_from_slice(bytes)
                }
                Some(Tunnel::Connecting(buf)) => buf.clear(),
                None => return,
            },
            _ => return,
        }
        drop(st);
        self.refuse(id);
    }

    fn refuse(&self, id: u32) {
        let mut st = self.st.lock().unwrap();
        if st.refused.len() < MAX_REFUSALS {
            st.refused.push_back(id);
        } else {
            drop(st);
            self.end(super::End::Err(
                io::ErrorKind::Other,
                "too many refused tunnels".into(),
            ));
        }
    }

    /// One attempt per tick. Never wait for Steam on the receiver thread.
    pub(super) fn flush_refusals(&self) {
        let _w = self.b.wmu.lock().unwrap();
        let st = self.st.lock().unwrap();
        let (Some(&id), Some(session), None) = (st.refused.front(), st.session, &st.end) else {
            return;
        };
        drop(st);
        if self.b.send(self.id, &header(OP_END, id, session)).is_ok() {
            self.st.lock().unwrap().refused.pop_front();
        }
    }

    /// Reserve the slot before spawning so later frames queue in wire order.
    fn connect(
        self: &Arc<Self>,
        id: u32,
        session: u64,
        dial: impl FnOnce() -> io::Result<TcpStream> + Send + 'static,
    ) {
        let p = self.clone();
        let worker = std::thread::Builder::new().spawn(move || {
            guard(&p.b.log, "tunnel", || {
                let result = dial();
                let mut st = p.st.lock().unwrap();
                let Some(Tunnel::Connecting(first)) = st.tunnels.remove(&id) else {
                    return;
                };
                if first.is_empty() {
                    return;
                }
                let Ok(c) = result else {
                    drop(st);
                    let _ = p.send(&header(OP_END, id, session));
                    return;
                };
                let _ = c.set_nodelay(true);
                let c: ConnRef = Arc::new(c);
                let q = Queue::new(c.clone(), GUEST_BUDGET);
                let _ = q.send(&[&first]);
                st.tunnels.insert(id, Tunnel::Open(q));
                drop(st);
                logf!(
                    p.b.log,
                    "sdr-bridge: tunnel {id} from {} to our relay",
                    p.id
                );
                p.carry(id, session, &c, OP_BYTES);
            });
        });
        if let Err(e) = worker {
            self.st.lock().unwrap().tunnels.remove(&id);
            self.refuse(id);
            logf!(self.b.log, "sdr-bridge: cannot connect tunnel {id}: {e}");
        }
    }
}

#[cfg(test)]
impl Bridge {
    pub(crate) fn assert_unnegotiated_open_ignored(&self, guest: u64) {
        let p = self.mu.lock().unwrap().peers[&guest].clone();
        let msg = [&header(OP_OPEN, 1, 1)[..], b"GET / HTTP/1.1\r\n"].concat();
        self.deliver(guest, super::GAME_CHANNEL, msg);
        let st = p.st.lock().unwrap();
        assert!(st.pings && st.session.is_none() && st.tunnels.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conn::Conn;
    use crate::sdrbridge::{switch::Switch, Wire, CHANNEL, GAME_CHANNEL, OP_PING, SILENCE};
    use crate::Log;
    use std::sync::mpsc;

    #[test]
    fn connect_off_receiver() {
        let sw = Switch::new();
        let b = Bridge::new(sw.add(1), Log::discard());
        let remote = sw.add(2);
        let p = b.new_peer(&mut b.mu.lock().unwrap(), 2, false);
        p.enable_tunnel(42);
        let (tx, rx) = mpsc::channel();
        let (resume, wait) = mpsc::channel();
        p.st.lock()
            .unwrap()
            .tunnels
            .insert(1, Tunnel::Connecting(b"GET ".to_vec()));
        p.connect(1, 42, move || {
            tx.send(std::thread::current().id()).unwrap();
            let _ = wait.recv_timeout(Duration::from_secs(5));
            Err(io::ErrorKind::ConnectionRefused.into())
        });
        assert_ne!(
            rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            std::thread::current().id()
        );
        b.deliver(2, GAME_CHANNEL, header(OP_END, 1, 41).to_vec());
        b.deliver(
            2,
            GAME_CHANNEL,
            [&header(OP_BYTES, 1, 42)[..], b"/"].concat(),
        );
        b.deliver(2, CHANNEL, vec![OP_PING]);
        b.tick(Duration::from_secs(1));
        assert_eq!(remote.recv(CHANNEL), [(1, vec![OP_PING])]);
        assert!(
            matches!(&p.st.lock().unwrap().tunnels[&1], Tunnel::Connecting(v) if v == b"GET /")
        );
        resume.send(()).unwrap();
    }

    #[test]
    fn outbound_alone_times_out() {
        let sw = Switch::new();
        let b = Bridge::new(sw.add(1), Log::discard());
        let remote = sw.add(2);
        let p = b.new_peer(&mut b.mu.lock().unwrap(), 2, true);
        p.enable_tunnel(42);
        b.deliver(2, CHANNEL, vec![OP_PING]);
        let ping = [&header(OP_BYTES, 1, 42)[..], &[0x89, 0]].concat();
        let interval = Duration::from_secs(20);
        for _ in 0..2 {
            b.tick(interval);
            p.send(&ping).unwrap();
            assert_eq!(remote.recv(GAME_CHANNEL).len(), 1);
        }
        b.tick(SILENCE.checked_sub(2 * interval).unwrap());
        assert!(
            p.send(&ping).is_err(),
            "local writes kept a dead guest alive"
        );
        assert_eq!(
            p.read(&mut [0]).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
    }
    #[test]
    fn inbound_sync_survives_silence_window() {
        use std::io::Read;
        let sw = Switch::new();
        let b = Bridge::new(sw.add(1), Log::discard());
        let _host = sw.add(2);
        let p = b.new_peer(&mut b.mu.lock().unwrap(), 2, false);
        p.enable_tunnel(42);
        let (writer, reader) = crate::conn::pipe();
        reader
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut game = crate::conn::Io(reader);
        p.st.lock()
            .unwrap()
            .tunnels
            .insert(1, Tunnel::Open(Queue::new(writer, SYNC_BUDGET)));
        b.deliver(2, CHANNEL, vec![OP_PING]);
        // A 4 MiB sync over 64 seconds, with no room for returning host pings.
        let mut got = vec![0; MAX_CHUNK];
        for i in 0..64 {
            let chunk = vec![i; MAX_CHUNK];
            let frame = [&header(OP_BYTES, 1, 42)[..], &chunk].concat();
            b.deliver(2, GAME_CHANNEL, frame);
            b.tick(Duration::from_secs(1));
            game.read_exact(&mut got).unwrap();
            assert!(got == chunk);
        }
        p.close();
    }

    #[test]
    fn frame_limits_and_refusal_retry() {
        let sw = Switch::new();
        let remote = sw.add(2);
        let wire = Arc::new(crate::sdrbridge::tests::SmallBuffer(
            sw.add(1),
            std::sync::Mutex::new(0),
        ));
        let b = Bridge::new(wire, Log::discard());
        let p = b.new_peer(&mut b.mu.lock().unwrap(), 2, true);
        p.enable_tunnel(42);
        b.deliver(2, CHANNEL, vec![super::super::OP_DATA; MAX_CHUNK + 2]);
        assert_eq!(p.st.lock().unwrap().q.len(), 0);
        p.st.lock()
            .unwrap()
            .tunnels
            .insert(1, Tunnel::Connecting(vec![1; MAX_CHUNK]));
        b.deliver(
            2,
            GAME_CHANNEL,
            [&header(OP_BYTES, 1, 42)[..], b"x"].concat(),
        );
        for _ in 0..2 {
            b.tick(Duration::ZERO);
            assert_eq!(remote.recv(GAME_CHANNEL), []);
        }
        b.tick(Duration::ZERO);
        assert_eq!(
            remote.recv(GAME_CHANNEL),
            [(1, header(OP_END, 1, 42).to_vec())]
        );
        p.close();
    }
}
