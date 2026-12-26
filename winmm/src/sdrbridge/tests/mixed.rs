use super::*;
use crate::relay::tests::{
    dial, listen, log_in, pack_from_host, parse_connect, parse_to_host, read_frame, wait_host,
    write_frame,
};
use crate::{punch, relay};
use std::sync::atomic::AtomicUsize;

const WAIT: Duration = Duration::from_secs(5);

/// Both channels compete for the same free space in each direction.
struct Congested {
    wire: Arc<switch::Endpoint>,
    free: AtomicUsize,
    ping_blocked: AtomicBool,
    refused: mpsc::SyncSender<()>,
    ping: mpsc::SyncSender<()>,
}

impl Wire for Congested {
    fn status(&self) -> Status {
        self.wire.status()
    }

    fn send(&self, peer: u64, channel: i32, msg: &[u8]) -> Result<(), String> {
        if msg.len() > self.free.load(Ordering::SeqCst) {
            if channel == CHANNEL && msg == [OP_PING] {
                self.ping_blocked.store(true, Ordering::SeqCst);
            } else if channel == GAME_CHANNEL {
                let _ = self.refused.try_send(());
            }
            return Err("SendMessageToUser failed: EResult 25".into());
        }
        self.wire.send(peer, channel, msg)
    }

    fn recv(&self, channel: i32) -> Vec<(u64, Vec<u8>)> {
        let messages = self.wire.recv(channel);
        if channel == 100 && messages.iter().any(|(_, m)| m.as_slice() == [OP_PING]) {
            let _ = self.ping.try_send(());
        }
        messages
    }

    fn set_lobby_invite(&self, invite: &str) -> bool {
        self.wire.set_lobby_invite(invite)
    }
}

#[test]
fn mixed_relay_full_sync() {
    const HOST: u64 = 76_561_197_960_265_728 + 991;
    let relay = Arc::new(relay::Server::new(Log::discard()));
    let tunnels = listen(&relay, None, true);
    let sw = Switch::new();
    let (refused, full) = mpsc::sync_channel(1);
    let endpoint = |id| {
        let (ping, heard) = mpsc::sync_channel(1);
        let wire = Arc::new(Congested {
            wire: sw.add(id),
            free: AtomicUsize::new(512 << 10),
            ping_blocked: AtomicBool::new(false),
            refused: refused.clone(),
            ping,
        });
        let b = Bridge::new(wire.clone(), Log::discard());
        (b, wire, heard)
    };
    let (hb, host_wire, host_ping) = endpoint(HOST);
    let (gb, _, guest_ping) = endpoint(HOST + 1);
    hb.set_relay(tunnels);
    let (tx, hello) = mpsc::channel();
    hb.set_on_peer(move |c, _| {
        assert_eq!(read_line(&c).unwrap(), "hello\n");
        c.enable_tunnel(1);
        tx.send(c).unwrap();
    });
    let (_hr, _gr) = (run(&hb), run(&gb));
    let link = gb.dial(HOST).unwrap();
    link.write_all(b"hello\n").unwrap();
    let hlink = hello.recv_timeout(WAIT).unwrap();
    link.enable_tunnel(1);
    let door = gb.relay_addr(HOST).unwrap().parse().unwrap();

    // Even the right password cannot take the empty host slot through SDR.
    let fake = dial(door);
    assert!(!log_in(&fake, "@:remote", &relay.host_pw).1);
    fake.close();
    let host = dial(listen(&relay, None, false));
    let (mut hbr, ok) = log_in(&host, "@:local", &relay.host_pw);
    assert!(ok);
    wait_host(&relay);

    let dest = crate::relay::tests::listen_tunnel(&relay, crate::relay::Source::Punch);
    let hp = punch::open(0, &dest.to_string(), &[], Log::discard()).unwrap();
    let gp = punch::open(0, "", &[], Log::discard()).unwrap();
    let punched = gp
        .dial(&format!("127.0.0.1:{}", hp.local_addr().port()))
        .unwrap();
    let direct = listen(&relay, Some(([192, 0, 2, 1], 5000).into()), false);
    let mut join = |addr, name: &str| {
        let c = dial(addr);
        let (br, ok) = log_in(&c, name, &relay.slave_pw);
        assert!(ok, "{name} refused");
        let connect = read_frame(&mut hbr).unwrap();
        let (typ, cid, ident) = parse_to_host(&connect).unwrap();
        assert_eq!(typ, 1);
        assert_eq!(parse_connect(ident).unwrap(), name);
        (cid, c, br)
    };
    let mut others = [
        join(direct, "direct"),
        join(punched.parse().unwrap(), "punch"),
    ];
    let (cid, steam, mut sbr) = join(door, "steam");

    let world: Vec<_> = (0..(1_u32 << 20)).flat_map(u32::to_le_bytes).collect();
    host_wire.free.store(0, Ordering::SeqCst);
    write_frame(&host, &pack_from_host(cid, &world));
    full.recv_timeout(WAIT).expect("no game traffic on 101");
    hb.tick(PING_EVERY);
    assert!(host_wire.ping_blocked.load(Ordering::SeqCst));
    host_wire.free.store(1024, Ordering::SeqCst);
    hb.tick(FIRST_PING);
    guest_ping
        .recv_timeout(WAIT)
        .expect("retry when space returns");
    // A little space lets pings and chat through while the large frame waits.
    for _ in 0..6 {
        hb.tick(PING_EVERY);
        gb.tick(PING_EVERY);
        host_ping.recv_timeout(WAIT).expect("guest ping on 100");
        guest_ping.recv_timeout(WAIT).expect("host ping on 100");
    }
    let (tx, chat) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        hlink.write_all(b"chat\n").unwrap();
        tx.send(read_line(&link).unwrap()).unwrap();
    });
    assert_eq!(chat.recv_timeout(WAIT).unwrap(), "chat\n");
    for (other, c, br) in &mut others {
        write_frame(&host, &pack_from_host(*other, b"turn"));
        assert_eq!(read_frame(br).unwrap(), b"turn");
        write_frame(c, b"ready");
        let frame = read_frame(&mut hbr).unwrap();
        assert_eq!(parse_to_host(&frame), Some((3, *other, &b"ready"[..])));
    }
    full.recv_timeout(WAIT).expect("no retry after EResult 25");
    host_wire.free.store(512 << 10, Ordering::SeqCst);
    assert!(read_frame(&mut sbr).unwrap() == world, "sync corrupted");
    write_frame(&steam, b"SyncDone");
    let frame = read_frame(&mut hbr).unwrap();
    assert_eq!(parse_to_host(&frame), Some((3, cid, &b"SyncDone"[..])));
    host.close();
    gp.close();
    hp.close();
}
