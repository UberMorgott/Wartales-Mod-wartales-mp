//! Finds the host on the local network when it shares the guest's public
//! address: most routers do not send a call to their own public address back
//! inside, so the address in the join code leads nowhere (or to the guest).
//!
//! The guest broadcasts a query on the host's port (the punch socket has the
//! relay's port number); the host's punch socket answers the sender when it has
//! a lobby with that code. Neither packet carries the code, only a hash of it
//! with the query's nonce, and the answer proves the host knows the code too.
//!
//! ```text
//! query  [magic:8][nonce:16][sha256(magic nonce code):32]            56 bytes
//! answer [magic:8][tcp port:2 BE][sha256(magic nonce port code):32]  42 bytes
//! ```
//!
//! The answer is shorter than the query, so it amplifies nothing. Byte 4 of the
//! magics is no KCP command, so neither packet is taken for a stream's.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use windows_sys::Win32::NetworkManagement::IpHelper::GetIpAddrTable;

use crate::log::{digest, Alg};

/// How long a guest searches.
pub const WAIT: Duration = Duration::from_secs(2);
/// Broadcasts get lost, on Wi-Fi above all.
const RESEND: Duration = Duration::from_millis(250);

const QUERY: &[u8; 8] = b"WMPLANQ1";
const ANSWER: &[u8; 8] = b"WMPLANA1";
const NONCE_END: usize = 8 + 16;
const QUERY_LEN: usize = NONCE_END + 32;
const ANSWER_LEN: usize = 8 + 2 + 32;

/// Where to search: (our address on an interface, where to send from it).
pub type Iface = (Ipv4Addr, Ipv4Addr);

fn proof(magic: &[u8], nonce: &[u8], port: &[u8], code: &str) -> Vec<u8> {
    digest(Alg::Sha256, &[magic, nonce, port, code.as_bytes()].concat())
}

pub(super) fn is_query(pkt: &[u8]) -> bool {
    pkt.len() == QUERY_LEN && pkt.starts_with(QUERY)
}

/// The host's answer to a query for one of its codes (normalized), None when it
/// asks for anything else.
pub fn answer<'a>(
    pkt: &[u8],
    mut codes: impl Iterator<Item = &'a str>,
    port: u16,
) -> Option<Vec<u8>> {
    if !is_query(pkt) {
        return None;
    }
    let nonce = &pkt[8..NONCE_END];
    let code = codes.find(|c| proof(QUERY, nonce, &[], c) == pkt[NONCE_END..])?;
    let port = port.to_be_bytes();
    Some([&ANSWER[..], &port, &proof(ANSWER, nonce, &port, code)].concat())
}

/// The host's TCP port, when pkt answers the query with this nonce and code.
fn answer_port(pkt: &[u8], nonce: &[u8], code: &str) -> Option<u16> {
    if pkt.len() != ANSWER_LEN || !pkt.starts_with(ANSWER) {
        return None;
    }
    let port = &pkt[8..10];
    (pkt[10..] == proof(ANSWER, nonce, port, code)).then(|| u16::from_be_bytes([port[0], port[1]]))
}

/// Searches every interface for the host of code (normalized) and returns its
/// TCP address on the local network, or None after wait.
// shortcut: a host whose UDP port was taken at start listens on another one and is not found; put its UDP port in the query's target if that turns up.
pub fn find(code: &str, port: u16, ifaces: &[Iface], wait: Duration) -> Option<SocketAddr> {
    let mut nonce = [0u8; 16];
    crate::rand_bytes(&mut nonce);
    let query = [&QUERY[..], &nonce, &proof(QUERY, &nonce, &[], code)].concat();
    // One socket per interface: a limited broadcast leaves by the interface its
    // socket is bound to, and by the default one only when it is bound to none.
    let open = |&(ip, to): &Iface| -> io::Result<(UdpSocket, Ipv4Addr)> {
        let s = UdpSocket::bind((ip, 0))?;
        s.set_broadcast(true)?;
        s.set_nonblocking(true)?;
        Ok((s, to))
    };
    let socks: Vec<_> = ifaces.iter().filter_map(|i| open(i).ok()).collect();
    if socks.is_empty() {
        return None;
    }
    let end = Instant::now() + wait;
    let mut next_send = Instant::now();
    let mut buf = [0u8; 256];
    while Instant::now() < end {
        if Instant::now() >= next_send {
            next_send += RESEND;
            for (s, to) in &socks {
                let _ = s.send_to(&query, (*to, port)); // the next one may get through
            }
        }
        for (s, _) in &socks {
            while let Ok((n, from)) = s.recv_from(&mut buf) {
                if let Some(p) = answer_port(&buf[..n], &nonce, code) {
                    return Some(SocketAddr::new(from.ip(), p));
                }
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

/// Every IPv4 interface with an address, VPN and virtual ones included.
pub fn interfaces() -> Vec<Iface> {
    // MIB_IPADDRTABLE: a count, then rows of 6 dwords that start with the address.
    let mut buf = vec![0u32; 1 + 6 * 64];
    loop {
        let mut size = u32::try_from(buf.len() * 4).expect("a small table");
        // SAFETY: buf is writable for size bytes and aligned for the table's u32 fields.
        let r = unsafe { GetIpAddrTable(buf.as_mut_ptr().cast(), &raw mut size, 0) };
        let need = size as usize / 4 + 1;
        match r {
            0 => break,
            _ if need > buf.len() => buf.resize(need, 0), // ERROR_INSUFFICIENT_BUFFER
            _ => return Vec::new(),
        }
    }
    buf[1..]
        .as_chunks::<6>()
        .0
        .iter()
        .take(buf[0] as usize)
        .map(|row| Ipv4Addr::from(row[0].to_ne_bytes()))
        .filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
        .map(|ip| (ip, Ipv4Addr::BROADCAST))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = "1234567890ABCDEF";

    fn query(code: &str) -> Vec<u8> {
        [&QUERY[..], &[7; 16], &proof(QUERY, &[7; 16], &[], code)].concat()
    }

    #[test]
    fn only_the_right_code_is_answered() {
        let codes = ["OTHER", CODE];
        let q = query(CODE);
        let a = answer(&q, codes.into_iter(), 14250).unwrap();
        assert!(a.len() < q.len(), "the answer amplifies the query");
        for pkt in [&q, &a] {
            assert!(!pkt.windows(CODE.len()).any(|w| w == CODE.as_bytes()));
            assert!(!super::super::tunnel::is_kcp(pkt) && !crate::nat::is_stun(pkt));
        }
        assert_eq!(answer_port(&a, &[7; 16], CODE), Some(14250));
        assert_eq!(answer_port(&a, &[8; 16], CODE), None, "a replayed answer");
        assert_eq!(answer_port(&a, &[7; 16], "OTHER"), None);
        assert!(answer(&query("WRONG"), codes.into_iter(), 14250).is_none());
        assert!(answer(&q, std::iter::empty(), 14250).is_none());
    }

    #[test]
    fn malformed_packets_are_ignored() {
        let q = query(CODE);
        let a = answer(&q, [CODE].into_iter(), 14250).unwrap();
        for n in 0..=q.len() + 8 {
            let cut = |p: &[u8]| p.iter().copied().chain([0; 64]).take(n).collect::<Vec<_>>();
            assert_eq!(
                answer(&cut(&q), [CODE].into_iter(), 1).is_some(),
                n == q.len()
            );
            assert_eq!(
                answer_port(&cut(&a), &[7; 16], CODE).is_some(),
                n == a.len()
            );
        }
        for i in 0..q.len() {
            let mut bad = q.clone();
            bad[i] ^= 1;
            assert!(answer(&bad, [CODE].into_iter(), 1).is_none(), "byte {i}");
        }
        for i in 0..a.len() {
            let mut bad = a.clone();
            bad[i] ^= 1;
            assert!(answer_port(&bad, &[7; 16], CODE).is_none(), "byte {i}");
        }
    }

    /// The real broadcast path: needs a network interface and a firewall that
    /// lets this test receive, so it runs by hand only.
    #[test]
    #[ignore = "sends a broadcast on the real interfaces"]
    fn finds_over_every_real_interface() {
        let host = UdpSocket::bind("0.0.0.0:0").unwrap();
        let port = host.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let mut buf = [0u8; 256];
            while let Ok((n, from)) = host.recv_from(&mut buf) {
                if let Some(a) = answer(&buf[..n], [CODE].into_iter(), 4242) {
                    host.send_to(&a, from).unwrap();
                }
            }
        });
        let all = interfaces();
        assert!(!all.is_empty(), "no interfaces");
        for i in all {
            let got = find(CODE, port, &[i], Duration::from_secs(1));
            println!("{i:?} -> {got:?}");
            // An unplugged adapter keeps a link-local address.
            assert!(got.is_some_and(|a| a.port() == 4242) || i.0.is_link_local());
        }
    }
}
