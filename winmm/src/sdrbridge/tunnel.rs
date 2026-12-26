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
const BUDGET: usize = 128 << 20;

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

    /// The loopback address that leads to the relay of host, for as long as we run.
    pub fn relay_addr(&self, host: u64) -> io::Result<String> {
        let mut s = self.mu.lock().unwrap();
        if let Some(a) = s.doors.get(&host) {
            return Ok(a.clone());
        }
        let ln = TcpListener::bind("127.0.0.1:0")?;
        let addr = ln.local_addr()?.to_string();
        let me = self.me.clone();
        std::thread::Builder::new().spawn(move || loop {
            let c = ln.accept();
            let Some(b) = me.upgrade() else { return };
            match c {
                Ok((c, _)) => {
                    std::thread::spawn(move || guard(&b.log, "tunnel", || b.open(host, c)));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        })?;
        s.doors.insert(host, addr.clone());
        Ok(addr)
    }

    /// The host whose relay_addr is addr.
    pub fn relay_host(&self, addr: &str) -> Option<u64> {
        let s = self.mu.lock().unwrap();
        s.doors.iter().find(|(_, a)| *a == addr).map(|(h, _)| *h)
    }

    /// Carries our game's connection to host's relay until it ends.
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
            .insert(id, Tunnel::Open(Queue::new(c.clone(), BUDGET)));
        drop(st);
        logf!(self.log, "sdr-bridge: tunnel {id} to the relay of {host}");
        p.carry(id, session, &c, OP_OPEN);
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
                Some(Tunnel::Connecting(buf)) if buf.len() + bytes.len() <= BUDGET => {
                    return buf.extend_from_slice(bytes)
                }
                Some(Tunnel::Connecting(buf)) => buf.clear(),
                None => return,
            },
            _ => return,
        }
        drop(st);
        let _ = self
            .b
            .wire
            .send(self.id, super::GAME_CHANNEL, &header(OP_END, id, session));
    }

    /// Reserve the slot before spawning so later frames queue in wire order.
    fn connect(
        self: &Arc<Self>,
        id: u32,
        session: u64,
        dial: impl FnOnce() -> io::Result<TcpStream> + Send + 'static,
    ) {
        let p = self.clone();
        std::thread::spawn(move || {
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
                let q = Queue::new(c.clone(), BUDGET);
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
    fn sync_progress_keeps_link_alive() {
        let sw = Switch::new();
        let b = Bridge::new(sw.add(1), Log::discard());
        let remote = sw.add(2);
        let p = b.new_peer(&mut b.mu.lock().unwrap(), 2, false);
        p.enable_tunnel(42);
        b.deliver(2, CHANNEL, vec![OP_PING]);
        // No returning ping while a one-way transfer is still advancing.
        let data = [&header(OP_BYTES, 1, 42)[..], b"chunk"].concat();
        for _ in 0..6 {
            b.tick(SILENCE / 2);
            p.send(&data).unwrap();
            assert_eq!(remote.recv(GAME_CHANNEL).len(), 1);
        }
        b.tick(SILENCE);
        assert!(p.send(&data).is_err(), "a dead peer stayed connected");
    }
}
