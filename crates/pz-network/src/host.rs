//! The other end of [`crate::client`]: the part of `UdpEngine` a game that
//! others join uses. One socket, a [`Session`] for each who is connected.
//!
//! [`RakHost::poll`] never waits longer than it is told; [`crate::link`]
//! runs it in a thread of its own.

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use crate::client::PING_INTERVAL;
use crate::raknet::connected::ControlMessage;
use crate::raknet::datagram::is_connected;
use crate::raknet::offline::OfflineMessage;
use crate::raknet::session::Session;
use crate::raknet::{id, Reliability, MTU_SIZES, PROTOCOL_VERSION};

/// One who is connected, never given to another in the same [`RakHost`].
pub type PeerId = u32;

/// How long one who has begun to connect has to finish.
const HANDSHAKE: Duration = Duration::from_secs(10);

/// What [`RakHost::poll`] produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostEvent {
    Joined(PeerId, SocketAddr),
    Message(PeerId, Vec<u8>),
    /// It left; `true` when it said so, `false` when it went silent.
    Left(PeerId, bool),
}

struct Peer {
    id: PeerId,
    guid: u64,
    session: Session,
    began: Instant,
    last_ping: Instant,
    /// Its password was right and it has answered.
    joined: bool,
}

pub struct RakHost {
    socket: UdpSocket,
    guid: u64,
    password: Vec<u8>,
    room: usize,
    peers: HashMap<SocketAddr, Peer>,
    next: PeerId,
    start: Instant,
    timeout: Duration,
    /// What is told to who asks without coming in.
    pub board: crate::sign::Board,
}

impl RakHost {
    /// Listens on `port` of every address of this computer (0: any free one).
    /// `password` is what [`crate::client::RakClient::connect`] has to send,
    /// and `room` how many may be connected at once.
    pub fn open(port: u16, password: &[u8], room: usize, guid: u64) -> io::Result<Self> {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port))?;
        Ok(Self {
            socket,
            guid,
            password: password.to_vec(),
            room,
            peers: HashMap::new(),
            next: 1,
            start: Instant::now(),
            timeout: Duration::from_secs(30),
            board: Default::default(),
        })
    }

    pub fn port(&self) -> u16 {
        self.socket.local_addr().map_or(0, |a| a.port())
    }

    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    fn now_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    fn peer(&mut self, id: PeerId) -> Option<&mut Peer> {
        self.peers.values_mut().find(|p| p.id == id)
    }

    /// The time a message takes to go and come back, once measured.
    pub fn rtt_ms(&self, id: PeerId) -> Option<f64> {
        self.peers.values().find(|p| p.id == id).and_then(|p| p.session.rtt_ms())
    }

    pub fn send(&mut self, id: PeerId, data: &[u8], reliability: Reliability, channel: u8) {
        if let Some(p) = self.peer(id) {
            p.session.send(data, reliability, channel);
        }
    }

    /// [`Session::send_bulk`].
    pub fn send_bulk(&mut self, id: PeerId, data: &[u8], channel: u8) {
        if let Some(p) = self.peer(id) {
            p.session.send_bulk(data, channel);
        }
    }

    /// Bytes of [`Self::send_bulk`] that have not gone out yet.
    pub fn bulk_left(&self, id: PeerId) -> usize {
        self.peers.values().find(|p| p.id == id).map_or(0, |p| p.session.bulk_left())
    }

    /// `RakPeer::CloseConnection` with notification.
    pub fn drop_peer(&mut self, id: PeerId) {
        let Some(address) = self.peers.iter().find(|(_, p)| p.id == id).map(|(a, _)| *a) else { return };
        let now = self.now_ms();
        if let Some(mut p) = self.peers.remove(&address) {
            p.session.send(&ControlMessage::Disconnect.encode(), Reliability::ReliableOrdered, 0);
            for d in p.session.poll_transmit(now) {
                let _ = self.socket.send_to(&d, address);
            }
        }
    }

    /// Sends what is waiting and reads what has come, for up to `wait`.
    pub fn poll(&mut self, wait: Duration) -> io::Result<Vec<HostEvent>> {
        let mut events = Vec::new();
        let deadline = Instant::now() + wait;
        let mut buf = vec![0u8; 2048];
        self.upkeep(&mut events);
        self.flush();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            self.socket.set_read_timeout(Some(left.max(Duration::from_millis(1))))?;
            match self.socket.recv_from(&mut buf) {
                Ok((n, from)) if n > 0 => self.arrived(&buf[..n], from, &mut events),
                Ok(_) => {}
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
                // Windows tells here that one who left can not be reached.
                Err(e) if matches!(e.kind(), io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionRefused | io::ErrorKind::Interrupted) => {}
                Err(e) => return Err(e),
            }
            self.flush();
            if Instant::now() >= deadline || !events.is_empty() {
                return Ok(events);
            }
        }
    }

    pub fn flush(&mut self) {
        let now = self.now_ms();
        for (address, p) in &mut self.peers {
            for d in p.session.poll_transmit(now) {
                // One that can not be reached goes silent, and is dropped.
                let _ = self.socket.send_to(&d, address);
            }
        }
    }

    fn upkeep(&mut self, events: &mut Vec<HostEvent>) {
        let now = self.now_ms();
        let timeout = self.timeout.as_millis() as u64;
        self.peers.retain(|_, p| {
            let gone = p.session.idle_ms(now) >= timeout || !p.joined && p.began.elapsed() > HANDSHAKE;
            if gone && p.joined {
                events.push(HostEvent::Left(p.id, false));
            }
            !gone
        });
        for p in self.peers.values_mut().filter(|p| p.joined && p.last_ping.elapsed() >= PING_INTERVAL) {
            p.last_ping = Instant::now();
            p.session.send(&ControlMessage::ConnectedPing { time: now }.encode(), Reliability::Unreliable, 0);
        }
    }

    fn arrived(&mut self, data: &[u8], from: SocketAddr, events: &mut Vec<HostEvent>) {
        if !is_connected(data) {
            if let Some(page) = self.board.answer(data) {
                let _ = self.socket.send_to(page, from);
                return;
            }
            if let Ok(Some(message)) = OfflineMessage::decode(data) {
                self.knock(message, from, data.len());
            }
            return;
        }
        let (now, joined) = (self.now_ms(), self.peers.values().filter(|p| p.joined).count());
        let Some(p) = self.peers.get_mut(&from) else { return };
        if p.session.handle_datagram(data, now).is_err() {
            return;
        }
        let mut refused = None;
        while let Some(m) = p.session.receive() {
            match ControlMessage::decode(&m.payload) {
                Ok(Some(ControlMessage::ConnectedPing { time })) => {
                    let pong = ControlMessage::ConnectedPong { ping_time: time, pong_time: now };
                    p.session.send(&pong.encode(), Reliability::Unreliable, 0);
                }
                Ok(Some(ControlMessage::ConnectionRequest { time, password, .. })) => {
                    if password != self.password {
                        refused = Some(id::INVALID_PASSWORD);
                        break;
                    }
                    if joined >= self.room {
                        refused = Some(id::NO_FREE_INCOMING_CONNECTIONS);
                        break;
                    }
                    let accepted = ControlMessage::ConnectionRequestAccepted {
                        client_address: from,
                        system_index: p.id as u16,
                        internal_addresses: vec![],
                        request_time: time,
                        accept_time: now,
                    };
                    p.session.send(&accepted.encode(), Reliability::ReliableOrdered, 0);
                }
                Ok(Some(ControlMessage::NewIncomingConnection { .. })) => {
                    if !p.joined {
                        p.joined = true;
                        events.push(HostEvent::Joined(p.id, from));
                    }
                }
                Ok(Some(ControlMessage::Disconnect)) => {
                    let gone = self.peers.remove(&from);
                    if let Some(p) = gone.filter(|p| p.joined) {
                        events.push(HostEvent::Left(p.id, true));
                    }
                    return;
                }
                Ok(Some(_)) => {}
                _ if p.joined => events.push(HostEvent::Message(p.id, m.payload)),
                _ => {}
            }
        }
        if let Some(why) = refused {
            // The answer and then nothing more: there is no session to keep.
            p.session.send(&[why], Reliability::Unreliable, 0);
            for d in p.session.poll_transmit(now) {
                let _ = self.socket.send_to(&d, from);
            }
            self.peers.remove(&from);
        }
    }

    /// The handshake before there is a session.
    fn knock(&mut self, message: OfflineMessage, from: SocketAddr, size: usize) {
        let refuse = |id| OfflineMessage::Refused { id, server_guid: self.guid };
        let reply = match message {
            OfflineMessage::UnconnectedPing { time, .. } => {
                OfflineMessage::UnconnectedPong { time, server_guid: self.guid, data: self.board.said().to_vec() }
            }
            OfflineMessage::OpenConnectionRequest1 { protocol, .. } if protocol != PROTOCOL_VERSION => {
                OfflineMessage::IncompatibleProtocolVersion { protocol: PROTOCOL_VERSION, server_guid: self.guid }
            }
            OfflineMessage::OpenConnectionRequest1 { .. } => {
                let mtu = (size as u16 + crate::raknet::UDP_HEADER_SIZE).clamp(MTU_SIZES[MTU_SIZES.len() - 1], MTU_SIZES[0]);
                OfflineMessage::OpenConnectionReply1 { server_guid: self.guid, cookie: None, mtu }
            }
            OfflineMessage::OpenConnectionRequest2 { mtu, client_guid, .. } => {
                let mtu = mtu.clamp(MTU_SIZES[MTU_SIZES.len() - 1], MTU_SIZES[0]);
                // The same one asking again has not heard the answer; another
                // at the same address, or the same one back, is new.
                let known = self.peers.get(&from).is_some_and(|p| p.guid == client_guid && !p.joined);
                if self.peers.get(&from).is_some_and(|p| p.joined) {
                    refuse(id::ALREADY_CONNECTED)
                } else if !known && self.peers.len() >= self.room * 2 + 4 {
                    refuse(id::NO_FREE_INCOMING_CONNECTIONS)
                } else {
                    if !known {
                        let now = self.now_ms();
                        let peer = Peer {
                            id: self.next,
                            guid: client_guid,
                            session: Session::new(mtu, now),
                            began: Instant::now(),
                            last_ping: Instant::now(),
                            joined: false,
                        };
                        self.next += 1;
                        self.peers.insert(from, peer);
                    }
                    OfflineMessage::OpenConnectionReply2 { server_guid: self.guid, client_address: from, mtu, security: false }
                }
            }
            _ => return,
        };
        let _ = self.socket.send_to(&reply.encode(), from);
    }
}

impl Drop for RakHost {
    fn drop(&mut self) {
        let all: Vec<PeerId> = self.peers.values().map(|p| p.id).collect();
        for p in all {
            self.drop_peer(p);
        }
    }
}
