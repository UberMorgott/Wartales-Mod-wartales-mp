//! The game's relay connection over the bridge. A game that runs on the host's
//! relay takes websocket connections only; a guest that joined over Steam has no
//! route to that port. So its master gives its game a loopback address
//! (relay_addr), and what connects there travels beside the proxy-link to the
//! host's relay, as punch::tunnel does over UDP.
//!
//! Messages: [op][id: u32 le][bytes]. 4 opens a tunnel and carries the first
//! bytes, 5 carries more, 6 ends it. Tunnels live no longer than the peer's
//! stream, so a crashed guest leaves the relay when its silence is noticed.

use std::net::{TcpListener, TcpStream};

use super::{
    guard, io, logf, Arc, Bridge, ConnRef, Duration, Ordering, Peer, Queue, SocketAddr, MAX_CHUNK,
};

const OP_OPEN: u8 = 4;
const OP_BYTES: u8 = 5;
const OP_END: u8 = 6;
const HEAD: usize = 5;

/// A guest's game holds one, and an old one for a moment when it reconnects.
const MAX_TUNNELS: usize = 8;
/// How far the local end may fall behind: two of the game's largest frames.
const BUDGET: usize = 128 << 20;
/// The relay is on this PC and answers at once; this holds up the receiver.
const CONNECT: Duration = Duration::from_millis(500);

pub(super) fn is_tunnel(op: u8) -> bool {
    (OP_OPEN..=OP_END).contains(&op)
}

impl Bridge {
    /// Where the tunnels of remote guests end: our relay.
    pub fn set_relay(&self, to: SocketAddr) {
        self.mu.lock().unwrap().relay = Some(to);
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
        // An older host would take our messages for bytes of the proxy-link.
        let Some(p) = p.filter(|p| p.st.lock().unwrap().pings) else {
            logf!(
                self.log,
                "sdr-bridge: no way to the relay of {host}: no link, or an older wartales-mp there"
            );
            return;
        };
        let id = self.tunnel_id.fetch_add(1, Ordering::Relaxed) + 1;
        if let Some(c) = p.add_tunnel(id, c) {
            logf!(self.log, "sdr-bridge: tunnel {id} to the relay of {host}");
            p.carry(id, &c, OP_OPEN);
        }
    }
}

impl Peer {
    /// Registers a tunnel's local end; None: no more of them, or the stream ended.
    fn add_tunnel(&self, id: u32, c: TcpStream) -> Option<ConnRef> {
        let _ = c.set_nodelay(true); // game frames are small and latency-bound
        let c: ConnRef = Arc::new(c);
        let mut st = self.st.lock().unwrap();
        if st.end.is_some() || st.tunnels.len() >= MAX_TUNNELS || st.tunnels.contains_key(&id) {
            return None;
        }
        st.tunnels.insert(id, Queue::new(c.clone(), BUDGET));
        Some(c)
    }

    /// Sends what c reads until it ends, the first of it as op.
    fn carry(&self, id: u32, c: &ConnRef, mut op: u8) {
        let mut buf = vec![0; HEAD + MAX_CHUNK];
        buf[1..HEAD].copy_from_slice(&id.to_le_bytes());
        while let Ok(n @ 1..) = c.read(&mut buf[HEAD..]) {
            buf[0] = op;
            if self.send(&buf[..HEAD + n]).is_err() {
                break;
            }
            op = OP_BYTES;
        }
        // Gone from the table: the peer ended it and knows.
        let q = self.st.lock().unwrap().tunnels.remove(&id);
        if let Some(q) = q {
            q.close();
            buf[0] = OP_END;
            let _ = self.send(&buf[..HEAD]);
        }
        logf!(
            self.b.log,
            "sdr-bridge: tunnel {id} with {} closed",
            self.id
        );
    }

    /// One message of a tunnel. Never waits for its local end.
    pub(super) fn tunnel_message(self: &Arc<Self>, m: &[u8]) {
        let Some((head, bytes)) = m.split_at_checked(HEAD) else {
            return;
        };
        let id = u32::from_le_bytes([head[1], head[2], head[3], head[4]]);
        if head[0] == OP_OPEN {
            if !self.accept_tunnel(id, bytes) {
                logf!(
                    self.b.log,
                    "sdr-bridge: tunnel {id} from {} refused",
                    self.id
                );
                let _w = self.b.wmu.lock().unwrap();
                let _ = self.b.wire.send(self.id, &[&[OP_END], &head[1..]].concat());
            }
            return;
        }
        let mut st = self.st.lock().unwrap();
        let q = if head[0] == OP_END {
            st.tunnels.remove(&id)
        } else {
            st.tunnels.get(&id).cloned()
        };
        drop(st);
        match q {
            Some(q) if head[0] == OP_END => q.drain(),
            Some(q) => _ = q.send(&[bytes]), // a failed one ends in carry
            None => {}
        }
    }

    /// Connects a new tunnel to our relay. Only a websocket: the relay's
    /// password guards it, while the proxy-link behind the same port would
    /// not ask a stranger for the key of the join code here.
    fn accept_tunnel(self: &Arc<Self>, id: u32, first: &[u8]) -> bool {
        let relay = self.b.mu.lock().unwrap().relay;
        let Some(to) = relay.filter(|_| first.starts_with(b"GET ")) else {
            return false;
        };
        let Ok(c) = TcpStream::connect_timeout(&to, CONNECT) else {
            return false;
        };
        let Some(c) = self.add_tunnel(id, c) else {
            return false;
        };
        let q = self.st.lock().unwrap().tunnels.get(&id).cloned();
        if let Some(q) = q {
            let _ = q.send(&[first]);
        }
        logf!(
            self.b.log,
            "sdr-bridge: tunnel {id} from {} to our relay",
            self.id
        );
        let p = self.clone();
        std::thread::spawn(move || {
            guard(&p.b.log, "tunnel", || p.carry(id, &c, OP_BYTES));
        });
        true
    }
}
