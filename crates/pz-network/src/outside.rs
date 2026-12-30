//! How a server that is always on is found from outside: the router is asked
//! again and again to let the players in (they forget, and they restart), the
//! rest of the world is asked what address it sees, and both together say
//! whether anybody can come and what to give them ([`code`]).

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket};
use std::time::Duration;

use crate::door::{self, address_here, is_reachable};
use crate::raknet::offline::OfflineMessage;

/// Who tells the address that others see: they are asked nothing else.
const MIRRORS: [&str; 3] = ["stun.cloudflare.com:3478", "stun.l.google.com:19302", "stun1.l.google.com:19302"];
/// Seconds the router keeps the door open if nobody asks again.
const LEASE: u32 = 2 * 3600;

/// How the way in from outside is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Way {
    /// In the house.
    pub here: Option<Ipv4Addr>,
    /// Seen from outside.
    pub outside: Option<Ipv4Addr>,
    pub state: State,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Asking,
    /// The router lets the players in.
    Open,
    /// Somebody came to it from outside, whatever the router says.
    Proven,
    /// The router does not do it by itself: it has to be opened by hand.
    ByHand,
    /// The company of the line puts many houses behind one address, or there
    /// is a router behind another: nobody can call here.
    Shared,
    /// There is no line.
    NoLine,
}

impl State {
    pub fn word(self) -> &'static str {
        match self {
            State::Asking => "mirando",
            State::Open => "abierta",
            State::Proven => "comprobada",
            State::ByHand => "a mano",
            State::Shared => "compartida",
            State::NoLine => "sin linea",
        }
    }
}

/// Asks everybody, which takes some seconds. `router`: whether the router is
/// to be asked to open the port.
pub fn look(port: u16, router: bool) -> Way {
    let here = address_here();
    let mirror = std::thread::spawn(seen_from_outside);
    let opened = if router { here.and_then(|here| open(here, port)) } else { None };
    let seen = mirror.join().ok().flatten();
    let says = opened.flatten();
    let state = match (opened, says, seen) {
        _ if here.is_none() => State::NoLine,
        // The address of the router itself is not one of the world.
        (Some(_), Some(ip), _) if !is_reachable(ip) => State::Shared,
        (Some(_), Some(ip), Some(seen)) if ip != seen => State::Shared,
        _ if seen.is_some_and(|ip| answers((ip, port).into())) => State::Proven,
        (Some(_), ..) => State::Open,
        (None, _, None) => State::NoLine,
        (None, ..) => State::ByHand,
    };
    Way { here, outside: seen.or(says.filter(|ip| is_reachable(*ip))), state }
}

/// The router lets no more players in.
pub fn shut(port: u16) {
    door::shut(port);
    if let Some(here) = address_here() {
        for gate in gates(here) {
            let _ = pmp(gate, port, 0);
        }
    }
}

/// The router lets those who call `port` in: by UPnP, or as those that speak
/// NAT-PMP or PCP do. Gives the address it says it has.
fn open(here: Ipv4Addr, port: u16) -> Option<Option<Ipv4Addr>> {
    if let Some(outside) = door::keep_open(port, LEASE) {
        return Some(outside);
    }
    gates(here).into_iter().find_map(|gate| pmp(gate, port, LEASE).or_else(|| pcp(gate, here, port, LEASE)))
}

/// Where the router usually is.
fn gates(here: Ipv4Addr) -> Vec<SocketAddr> {
    let [a, b, c, own] = here.octets();
    let all = [1, 254].into_iter().filter(|d| *d != own && here.is_private());
    all.map(|d| SocketAddrV4::new(Ipv4Addr::new(a, b, c, d), 5351).into()).collect()
}

fn talk(to: SocketAddr, what: &[u8], wait: Duration) -> Option<Vec<u8>> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect(to).ok()?;
    socket.set_read_timeout(Some(wait)).ok()?;
    let mut room = [0; 1100];
    // What is lost on the way is asked again.
    (0..2).find_map(|_| {
        socket.send(what).ok()?;
        socket.recv(&mut room).ok().map(|n| room[..n].to_vec())
    })
}

/// NAT-PMP (RFC 6886). `lease` 0 closes it.
fn pmp(gate: SocketAddr, port: u16, lease: u32) -> Option<Option<Ipv4Addr>> {
    let wait = Duration::from_millis(400);
    let mut ask = vec![0, 1, 0, 0];
    ask.extend(port.to_be_bytes());
    ask.extend(if lease == 0 { 0 } else { port }.to_be_bytes());
    ask.extend(lease.to_be_bytes());
    let said = talk(gate, &ask, wait)?;
    let good = said.len() >= 16 && said[..4] == [0, 129, 0, 0] && (lease == 0 || said[10..12] == port.to_be_bytes());
    if !good {
        return None;
    }
    let said = talk(gate, &[0, 0], wait).filter(|s| s.len() >= 12 && s[..4] == [0, 128, 0, 0]);
    Some(said.map(|s| Ipv4Addr::new(s[8], s[9], s[10], s[11])))
}

/// PCP (RFC 6887): the same for those that have forgotten the old one.
fn pcp(gate: SocketAddr, here: Ipv4Addr, port: u16, lease: u32) -> Option<Option<Ipv4Addr>> {
    const UDP: u8 = 17;
    let mut ask = vec![2, 1, 0, 0];
    ask.extend(lease.to_be_bytes());
    ask.extend(here.to_ipv6_mapped().octets());
    let nonce: [u8; 12] = crate::chance();
    ask.extend(nonce);
    ask.extend([UDP, 0, 0, 0]);
    ask.extend(port.to_be_bytes());
    ask.extend(port.to_be_bytes());
    ask.extend(Ipv4Addr::UNSPECIFIED.to_ipv6_mapped().octets());
    let said = talk(gate, &ask, Duration::from_millis(400))?;
    let good = said.len() >= 60 && said[0] == 2 && said[1] == 129 && said[3] == 0 && said[24..36] == nonce && said[42..44] == port.to_be_bytes();
    good.then(|| Some(Ipv4Addr::new(said[56], said[57], said[58], said[59])).filter(|ip| !ip.is_unspecified()))
}

/// The address others see of this house (STUN, RFC 8489).
fn seen_from_outside() -> Option<Ipv4Addr> {
    MIRRORS.iter().find_map(|mirror| {
        let at = mirror.to_socket_addrs().ok()?.find(SocketAddr::is_ipv4)?;
        let mut ask = vec![0, 1, 0, 0, 0x21, 0x12, 0xa4, 0x42];
        ask.extend(crate::chance::<12>());
        mirrored(&talk(at, &ask, Duration::from_millis(900))?, &ask[8..])
    })
}

/// `XOR-MAPPED-ADDRESS` of the answer to the question numbered `number`.
fn mirrored(said: &[u8], number: &[u8]) -> Option<Ipv4Addr> {
    if said.get(..2)? != [1, 1] || said.get(8..20)? != number {
        return None;
    }
    let mut rest = said.get(20..)?;
    loop {
        let (kind, size) = (rest.get(..2)?, usize::from(u16::from_be_bytes([*rest.get(2)?, *rest.get(3)?])));
        let value = rest.get(4..4 + size)?;
        if kind == [0, 0x20] && value.get(1) == Some(&1) {
            let ip: [u8; 4] = value.get(4..8)?.try_into().ok()?;
            return Some(Ipv4Addr::from(u32::from_be_bytes(ip) ^ 0x2112_a442));
        }
        rest = rest.get(4 + size.next_multiple_of(4)..)?;
    }
}

/// Whether a server answers at `at`. From the house itself not every router
/// lets it be tried: a no says nothing.
pub fn answers(at: SocketAddr) -> bool {
    let ask = OfflineMessage::UnconnectedPing { time: 7, client_guid: 0, open_only: false }.encode();
    let said = talk(at, &ask, Duration::from_millis(500));
    said.is_some_and(|s| matches!(OfflineMessage::decode(&s), Ok(Some(OfflineMessage::UnconnectedPong { time: 7, .. }))))
}

/// Without those that are taken for others when they are read aloud.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const START: &str = "MZ";

/// The address of a server as something short to send to a friend.
pub fn code(at: SocketAddrV4) -> String {
    let mut bytes = [0u8; 8];
    bytes[1..5].copy_from_slice(&at.ip().octets());
    bytes[5..7].copy_from_slice(&at.port().to_be_bytes());
    bytes[7] = check(&bytes[1..7]);
    let all = u64::from_be_bytes(bytes);
    let letters: Vec<u8> = (0..12).rev().map(|i| LETTERS[(all >> (i * 5) & 31) as usize]).collect();
    letters.chunks(4).fold(START.to_string(), |s, four| s + "-" + &String::from_utf8_lossy(four))
}

/// What [`code`] said, however it was written.
pub fn from_code(text: &str) -> Option<SocketAddrV4> {
    let clean: String = text.chars().filter(|c| !c.is_whitespace() && *c != '-').collect::<String>().to_uppercase();
    let letters = clean.strip_prefix(START).filter(|l| l.len() == 12)?;
    let all = letters.bytes().try_fold(0u64, |all, c| {
        let c = match c {
            b'O' => b'0',
            b'I' | b'L' => b'1',
            c => c,
        };
        Some(all << 5 | LETTERS.iter().position(|l| *l == c)? as u64)
    })?;
    let b = all.to_be_bytes();
    (b[7] == check(&b[1..7]) && b[0] == 0).then(|| SocketAddrV4::new(Ipv4Addr::new(b[1], b[2], b[3], b[4]), u16::from_be_bytes([b[5], b[6]])))
}

fn check(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0x5a, |h, b| (h ^ b).wrapping_mul(31).rotate_left(3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_an_address() {
        for at in ["93.184.216.34:16261", "1.2.3.4:1", "255.255.255.255:65535", "0.0.0.0:0"] {
            let at: SocketAddrV4 = at.parse().unwrap();
            let code = code(at);
            assert_eq!(code.len(), 17, "{code}");
            assert_eq!(from_code(&code), Some(at));
            assert_eq!(from_code(&format!(" {} ", code.to_lowercase().replace('-', " "))), Some(at));
        }
        let good = code("93.184.216.34:16261".parse().unwrap());
        let last = good.chars().last().unwrap();
        let wrong = format!("{}{}", &good[..16], if last == 'A' { 'B' } else { 'A' });
        assert_eq!(from_code(&wrong), None);
        assert_eq!(from_code("93.184.216.34"), None);
    }

    #[test]
    fn the_mirror_is_understood() {
        // RFC 5769, 2.2: 192.0.2.1.
        let said = [
            0x01, 0x01, 0x00, 0x3c, 0x21, 0x12, 0xa4, 0x42, 0xb7, 0xe7, 0xa7, 0x01, 0xbc, 0x34, 0xd6, 0x86, 0xfa, 0x87, 0xdf, 0xae, 0x80, 0x22, 0x00, 0x0b, b't',
            b'e', b's', b't', b' ', b'v', b'e', b'c', b't', b'o', b'r', b' ', 0x00, 0x20, 0x00, 0x08, 0x00, 0x01, 0xa1, 0x47, 0xe1, 0x12, 0xa6, 0x43,
        ];
        assert_eq!(mirrored(&said, &said[8..20]), Some(Ipv4Addr::new(192, 0, 2, 1)));
        assert_eq!(mirrored(&said, &[0; 12]), None);
        assert_eq!(mirrored(&said[..30], &said[8..20]), None);
    }

    /// A router of ours in this same computer.
    #[test]
    fn a_router_of_the_other_kind_is_talked_to() {
        let router = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let at = router.local_addr().unwrap();
        std::thread::spawn(move || {
            let mut room = [0; 100];
            while let Ok((n, from)) = router.recv_from(&mut room) {
                let answer = match &room[..n] {
                    [0, 0] => vec![0, 128, 0, 0, 0, 0, 0, 9, 93, 184, 216, 34],
                    [0, 1, 0, 0, rest @ ..] => [&[0, 129, 0, 0, 0, 0, 0, 9], rest].concat(),
                    _ => continue,
                };
                let _ = router.send_to(&answer, from);
            }
        });
        assert_eq!(pmp(at, 16261, 7200), Some(Some(Ipv4Addr::new(93, 184, 216, 34))));
    }
}
