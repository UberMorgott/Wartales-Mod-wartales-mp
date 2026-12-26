//! Two local games, one TCP stream per SDR channel. A stays on its direct
//! relay. B's Steam-only code exercises the normal SDR hello and tunnel.

use std::io::Read;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use super::{Status, Wire, BUFFER_FULL, CHANNEL, GAME_CHANNEL};
use crate::{code, uid};

fn host() -> Option<bool> {
    if std::env::var("WARTALES_MP_TEST_SDR").as_deref() != Ok("1") {
        return None;
    }
    match std::env::var("WARTALES_MP_TEST_INSTANCE").as_deref() {
        Ok("1") => Some(true),
        Ok("2") => Some(false),
        _ => None,
    }
}

fn route(key: u32) -> code::Steam {
    code::Steam {
        flags: 0,
        account_id: 0x1122_3301,
        key,
    }
}

pub fn host_code(key: u32) -> Option<String> {
    (host() == Some(true)).then(|| code::encode_steam(route(key)))
}

pub fn wire(steam: Arc<dyn Wire>) -> Arc<dyn Wire> {
    let Some(host) = host() else { return steam };
    let peer = if host {
        uid::steam_id64("S02332211").unwrap() // patcher/src/harness.rs::build_uid
    } else {
        route(0).steam_id64()
    };
    let lanes = [14600, 14601].map(|port| {
        let addr = (Ipv4Addr::LOCALHOST, port);
        let (lane, inbox) = Lane::new();
        let out = lane.out.clone();
        thread::spawn(move || {
            if host {
                let listener = match TcpListener::bind(addr) {
                    Ok(l) => l,
                    Err(e) => {
                        crate::applog::append(&format!("WMP_TEST_SEAM: SDR port {port}: {e}"));
                        return;
                    }
                };
                while let Ok((s, _)) = listener.accept() {
                    exchange(s, &inbox, &out);
                }
            } else {
                loop {
                    if let Ok(s) = TcpStream::connect(addr) {
                        exchange(s, &inbox, &out);
                    }
                    thread::sleep(Duration::from_millis(250));
                }
            }
        });
        lane
    });
    Arc::new(SocketWire { peer, lanes })
}

type Out = Arc<Mutex<Option<SyncSender<Vec<u8>>>>>;

struct Lane {
    out: Out,
    inbox: Mutex<Receiver<Vec<u8>>>,
}

impl Lane {
    fn new() -> (Self, SyncSender<Vec<u8>>) {
        let (tx, rx) = sync_channel(32);
        (
            Self {
                out: Out::default(),
                inbox: Mutex::new(rx),
            },
            tx,
        )
    }
}

fn exchange(mut stream: TcpStream, inbox: &SyncSender<Vec<u8>>, out: &Out) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let _ = stream.set_nodelay(true);
    let (tx, rx) = sync_channel::<Vec<u8>>(32);
    *out.lock().unwrap() = Some(tx);
    thread::spawn(move || {
        use std::io::Write;
        for frame in rx {
            if writer.write_all(&frame).is_err() {
                crate::conn::close_tcp(&writer);
                break;
            }
        }
    });
    let mut len = [0; 4];
    while stream.read_exact(&mut len).is_ok() {
        let n = u32::from_le_bytes(len) as usize;
        if !(1..=512 * 1024).contains(&n) {
            break;
        }
        let mut msg = vec![0; n];
        if stream.read_exact(&mut msg).is_err() || inbox.send(msg).is_err() {
            break;
        }
    }
    *out.lock().unwrap() = None;
    crate::conn::close_tcp(&stream);
}

struct SocketWire {
    peer: u64,
    lanes: [Lane; 2],
}

impl SocketWire {
    fn lane(&self, channel: i32) -> Option<&Lane> {
        match channel {
            CHANNEL => Some(&self.lanes[0]),
            GAME_CHANNEL => Some(&self.lanes[1]),
            _ => None,
        }
    }
}

impl Wire for SocketWire {
    fn status(&self) -> Status {
        let ok = self.lanes.iter().all(|l| l.out.lock().unwrap().is_some());
        Status {
            known: ok,
            ok,
            reason: if ok {
                String::new()
            } else {
                "waiting for the other harness instance".into()
            },
        }
    }

    fn send(&self, peer: u64, channel: i32, msg: &[u8]) -> Result<(), String> {
        let Some(lane) = self.lane(channel).filter(|_| self.peer == peer) else {
            return Err("unknown socket peer or channel".into());
        };
        let len = u32::try_from(msg.len()).map_err(|e| e.to_string())?;
        let frame = [&len.to_le_bytes()[..], msg].concat();
        let out = lane.out.lock().unwrap();
        out.as_ref()
            .ok_or("socket disconnected")?
            .try_send(frame)
            .map_err(|e| match e {
                TrySendError::Full(_) => BUFFER_FULL.into(),
                TrySendError::Disconnected(_) => "socket disconnected".into(),
            })
    }

    fn recv(&self, channel: i32) -> Vec<(u64, Vec<u8>)> {
        let Some(lane) = self.lane(channel) else {
            return vec![];
        };
        lane.inbox
            .lock()
            .unwrap()
            .try_iter()
            .take(32)
            .map(|m| (self.peer, m))
            .collect()
    }

    fn set_lobby_invite(&self, _: &str) -> bool {
        false
    }
}

#[test]
fn socket_wire() -> std::io::Result<()> {
    use std::io::Write;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let mut client = TcpStream::connect(listener.local_addr()?)?;
    client.set_read_timeout(Some(Duration::from_secs(5)))?;
    let (s, _) = listener.accept()?;
    let (lane, inbox) = Lane::new();
    let out = lane.out.clone();
    let worker = thread::spawn(move || exchange(s, &inbox, &out));
    let peer = route(0).steam_id64();
    let w = SocketWire {
        peer,
        lanes: [Lane::new().0, lane],
    };
    client.write_all(&[1, 0, 0, 0, 4])?;
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let received = w.recv(GAME_CHANNEL);
        if !received.is_empty() {
            assert_eq!(received, [(peer, vec![4])]);
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "socket did not deliver"
        );
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(w.recv(CHANNEL), []);
    assert!(w.send(peer + 1, GAME_CHANNEL, b"hello").is_err());
    let payload = vec![5; super::MAX_CHUNK + 13];
    w.send(peer, GAME_CHANNEL, &payload).unwrap();
    let mut len = [0; 4];
    client.read_exact(&mut len)?;
    assert_eq!(u32::from_le_bytes(len) as usize, payload.len());
    let mut received = vec![0; payload.len()];
    client.read_exact(&mut received)?;
    assert_eq!(received, payload);
    drop(client);
    worker.join().unwrap();
    assert!(w.send(peer, GAME_CHANNEL, b"hello").is_err());
    Ok(())
}
