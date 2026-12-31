//! What a game tells of itself, at its port, to whoever asks without coming
//! in: its name, whether its world is open and how many play, and the mods it
//! needs. And the games of others this computer has been in. The launcher
//! compiles this same file: nothing of the crate is used here.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::path::Path;
use std::time::{Duration, Instant};

/// The port of a game when none is said.
pub const PORT: u16 = 16261;

const PING: u8 = 0x01;
const PONG: u8 = 0x1c;
const MAGIC: [u8; 16] = [0x00, 0xff, 0xff, 0x00, 0xfe, 0xfe, 0xfe, 0xfe, 0xfd, 0xfd, 0xfd, 0xfd, 0x12, 0x34, 0x56, 0x78];
/// What comes before the data of a pong.
const PONG_HEAD: usize = 1 + 8 + 8 + 16;
const MARK: &str = "MZ1";
/// The question for the mods. It is as long as any answer: nobody can use
/// this port to have more sent to another than they send.
const ASKS: &[u8] = b"MZ?mods";
const TELLS: &[u8] = b"MZ!mods";
const LONG: usize = 1200;
/// Letters of a page, after its number and how many there are.
const PAGE: usize = LONG - TELLS.len() - 4;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sign {
    pub name: String,
    /// It is on, with its world put away until somebody comes.
    pub resting: bool,
    pub playing: u32,
    pub room: u32,
    /// It has a password.
    pub locked: bool,
}

/// One field of a line with tabs.
fn field(text: &str, most: usize) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(most).collect()
}

impl Sign {
    fn text(&self) -> String {
        let yes = |b: bool| u8::from(b);
        format!("{MARK}\t{}\t{}\t{}\t{}\t{}", field(&self.name, 40), yes(self.resting), self.playing, self.room, yes(self.locked))
    }

    /// A game of the versions before this one says nothing: it is there all
    /// the same.
    fn read(data: &[u8]) -> Self {
        let text = String::from_utf8_lossy(data);
        let mut parts = text.split('\t');
        if parts.next() != Some(MARK) {
            return Self::default();
        }
        let mut next = || parts.next().unwrap_or_default();
        let name = field(next(), 40);
        let resting = next() == "1";
        let mut number = || next().parse().unwrap_or(0);
        Self { name, resting, playing: number(), room: number(), locked: number() == 1 }
    }
}

/// What hangs at the port: ready to be sent to whoever asks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Board {
    said: Vec<u8>,
    pages: Vec<Vec<u8>>,
}

impl Board {
    pub fn new(sign: &Sign, mods: &[String]) -> Self {
        let all = mods.iter().map(|m| m.replace(['\n', '\r'], " ")).collect::<Vec<_>>().join("\n").into_bytes();
        // With no mods there is one page, empty.
        let many = all.len().div_ceil(PAGE).max(1).min(usize::from(u16::MAX));
        let page = |n: usize| {
            let part = &all[(n * PAGE).min(all.len())..((n + 1) * PAGE).min(all.len())];
            [TELLS, &(n as u16).to_be_bytes(), &(many as u16).to_be_bytes(), part].concat()
        };
        Self { said: sign.text().into_bytes(), pages: (0..many).map(page).collect() }
    }

    /// The data of the answer to a ping.
    pub fn said(&self) -> &[u8] {
        &self.said
    }

    /// The answer to a question that is ours and not of the protocol.
    pub fn answer(&self, asked: &[u8]) -> Option<&[u8]> {
        let rest = asked.strip_prefix(ASKS).filter(|_| asked.len() >= LONG)?;
        let page = u16::from_be_bytes([*rest.first()?, *rest.get(1)?]);
        self.pages.get(usize::from(page)).map(Vec::as_slice)
    }
}

/// An address as it is kept: a short code says its own, and one without port
/// has the usual one.
pub fn whole(address: &str) -> String {
    let address = address.trim();
    match from_code(address) {
        Some(at) => at.to_string(),
        None if address.contains(':') => address.to_string(),
        None => format!("{address}:{PORT}"),
    }
}

/// Where that is, as the system finds it.
pub fn find(address: &str) -> Option<SocketAddr> {
    use std::net::ToSocketAddrs;
    whole(address).to_socket_addrs().ok()?.find(SocketAddr::is_ipv4)
}

/// Asks once and once more: `take` says what is worth of what comes.
fn ask<T>(socket: &UdpSocket, question: &[u8], patience: Duration, mut take: impl FnMut(&[u8]) -> Option<T>) -> Option<T> {
    let mut room = [0; 2048];
    for _ in 0..3 {
        // One that has just gone may be told here (Windows): it is asked again.
        let _ = socket.send(question);
        let until = Instant::now() + patience / 3;
        while let Some(left) = until.checked_duration_since(Instant::now()).filter(|l| !l.is_zero()) {
            socket.set_read_timeout(Some(left.max(Duration::from_millis(1)))).ok()?;
            match socket.recv(&mut room) {
                Ok(n) => {
                    if let Some(told) = take(&room[..n]) {
                        return Some(told);
                    }
                }
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => break,
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    }
    None
}

fn to(at: SocketAddr) -> Option<UdpSocket> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect(at).ok()?;
    Some(socket)
}

/// The sign of the game at `at`; `None` if nobody answers. It wakes nobody.
pub fn look(at: SocketAddr, patience: Duration) -> Option<Sign> {
    let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |t| t.as_nanos() as u64).to_be_bytes();
    let question = [&[PING][..], &time, &MAGIC, &[0; 8]].concat();
    ask(&to(at)?, &question, patience, |said| (said.len() >= PONG_HEAD && said[0] == PONG && said[1..9] == time).then(|| Sign::read(&said[PONG_HEAD..])))
}

/// The mods the game at `at` is played with, by their ids; `None` if it does
/// not say.
pub fn mods(at: SocketAddr, patience: Duration) -> Option<Vec<String>> {
    let socket = to(at)?;
    let (mut all, mut n, mut many) = (Vec::new(), 0u16, 1u16);
    while n < many {
        let mut question = [ASKS, &n.to_be_bytes()].concat();
        question.resize(LONG, 0);
        let page = ask(&socket, &question, patience, |said| {
            let rest = said.strip_prefix(TELLS).filter(|r| r.len() >= 4 && r[..2] == n.to_be_bytes())?;
            Some((u16::from_be_bytes([rest[2], rest[3]]), rest[4..].to_vec()))
        })?;
        many = page.0.min(200);
        all.extend(page.1);
        n += 1;
    }
    let text = String::from_utf8_lossy(&all);
    Some(text.lines().filter(|l| !l.is_empty()).map(str::to_string).collect())
}

/// A game of another that has been joined.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Friend {
    pub address: String,
    pub password: String,
    /// How who plays here is called there.
    pub player: String,
    /// What the game is called, once it has said it.
    pub name: String,
}

/// Where they are kept, in the folder of the player.
pub const FRIENDS: &str = "servidores_de_amigos.txt";

pub fn friends(folder: &Path) -> Vec<Friend> {
    let text = std::fs::read_to_string(folder.join(FRIENDS)).unwrap_or_default();
    let of = |line: &str| {
        let mut parts = line.split('\t').map(str::to_string);
        let mut next = || parts.next().unwrap_or_default();
        Friend { address: next(), password: next(), player: next(), name: next() }
    };
    text.lines().map(of).filter(|f| !f.address.is_empty()).collect()
}

pub fn keep_friends(folder: &Path, list: &[Friend]) -> io::Result<()> {
    let one = |f: &Friend| format!("{}\t{}\t{}\t{}\n", field(&f.address, 200), field(&f.password, 200), field(&f.player, 60), field(&f.name, 40));
    let (file, half) = (folder.join(FRIENDS), folder.join(format!("{FRIENDS}.nuevo")));
    std::fs::create_dir_all(folder)?;
    std::fs::write(&half, list.iter().map(one).collect::<String>())?;
    std::fs::rename(half, file)
}

/// The first of the list is the last joined. The same address is one game.
pub fn joined(folder: &Path, new: Friend) -> io::Result<()> {
    // Those of this same computer have their own place in the launcher.
    if find(&new.address).is_none_or(|a| a.ip().is_loopback()) {
        return Ok(());
    }
    let new = Friend { address: whole(&new.address), ..new };
    let mut list = friends(folder);
    let known = list.iter().position(|f| f.address.eq_ignore_ascii_case(&new.address)).map(|i| list.remove(i));
    let name = if new.name.is_empty() { known.map(|f| f.name).unwrap_or_default() } else { new.name.clone() };
    list.insert(0, Friend { name, ..new });
    keep_friends(folder, &list)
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

    const PATIENCE: Duration = Duration::from_secs(6);

    /// A game that answers as the host does.
    fn game(board: Board) -> SocketAddr {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let at = socket.local_addr().unwrap();
        std::thread::spawn(move || {
            let mut room = [0; 2048];
            while let Ok((n, from)) = socket.recv_from(&mut room) {
                let asked = &room[..n];
                let answer = match board.answer(asked) {
                    Some(page) => page.to_vec(),
                    None if asked[0] == PING => [&[PONG][..], &asked[1..9], &[9; 8], &MAGIC, board.said()].concat(),
                    None => continue,
                };
                let _ = socket.send_to(&answer, from);
            }
        });
        at
    }

    #[test]
    fn a_game_says_how_it_is_and_what_it_needs() {
        let sign = Sign { name: "El búnker\tde Ana".into(), resting: false, playing: 2, room: 8, locked: true };
        // More than fits in one answer.
        let mods: Vec<String> = (0..150).map(|n| format!("un_mod_de_nombre_largo_{n}")).collect();
        let at = game(Board::new(&sign, &mods));
        assert_eq!(look(at, PATIENCE), Some(Sign { name: "El búnker de Ana".into(), ..sign.clone() }));
        assert_eq!(super::mods(at, PATIENCE), Some(mods));
        assert_eq!(super::mods(game(Board::new(&sign, &[])), PATIENCE), Some(Vec::new()));
        // One that says nothing of itself is on all the same.
        assert_eq!(look(game(Board::default()), PATIENCE), Some(Sign::default()));
    }

    #[test]
    fn no_answer_is_longer_than_its_question() {
        let mods: Vec<String> = (0..500).map(|n| format!("mod{n}")).collect();
        let board = Board::new(&Sign::default(), &mods);
        assert!(board.pages.len() > 1 && board.pages.iter().all(|p| p.len() <= LONG));
        let mut question = [ASKS, &[0, 1]].concat();
        assert_eq!(board.answer(&question), None);
        question.resize(LONG, 0);
        assert_eq!(board.answer(&question), Some(board.pages[1].as_slice()));
        question[ASKS.len()] = 9;
        assert_eq!(board.answer(&question), None);
    }

    #[test]
    fn nobody_there_is_nobody() {
        let free = UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        assert_eq!(look(free, Duration::from_millis(150)), None);
        assert_eq!(super::mods(free, Duration::from_millis(150)), None);
    }

    #[test]
    fn those_who_were_joined_are_kept() {
        let folder = std::env::temp_dir().join(format!("pz-friends-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let one = |address: &str, password: &str, name: &str| Friend { address: address.into(), password: password.into(), player: "Luis".into(), name: name.into() };
        assert!(friends(&folder).is_empty());
        joined(&folder, one("10.0.0.2:16261", "a", "El búnker")).unwrap();
        joined(&folder, one("10.0.0.3", "b", "")).unwrap();
        joined(&folder, one("127.0.0.1:16261", "", "")).unwrap();
        joined(&folder, one(" 10.0.0.2", "otra", "")).unwrap();
        assert_eq!(friends(&folder), [one("10.0.0.2:16261", "otra", "El búnker"), one("10.0.0.3:16261", "b", "")]);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
