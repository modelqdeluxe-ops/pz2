//! What the game talks to: [`Table`] for who hosts and [`Seat`] for who
//! joins. Each runs its socket in a thread, so that the connection answers
//! and lives on while the game loads or draws a slow frame.

use std::net::SocketAddr;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::client::{ClientEvent, ConnectError, RakClient};
use crate::host::{HostEvent, PeerId, RakHost};
use crate::raknet::{id, Reliability};
use crate::sign::Board;

/// How a message travels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// How things are now: one that is lost or late is worth nothing once
    /// there is a newer one.
    Now,
    /// It arrives, and in order.
    Sure,
    /// Long: it arrives, in order with the others of its kind, without
    /// holding up the rest.
    Long,
}

/// How often the thread looks for something to send.
const TURN: Duration = Duration::from_millis(4);
/// The same with nobody there: whoever calls is heard at once all the same.
const ALONE: Duration = Duration::from_millis(100);

fn framed(data: &[u8]) -> Vec<u8> {
    let mut all = Vec::with_capacity(data.len() + 1);
    all.push(id::USER_PACKET_ENUM);
    all.extend_from_slice(data);
    all
}

fn opened(mut data: Vec<u8>) -> Option<Vec<u8>> {
    (data.first() == Some(&id::USER_PACKET_ENUM)).then(|| {
        data.remove(0);
        data
    })
}

/// A number nobody else is likely to have.
fn guid() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u32(std::process::id());
    h.finish()
}

enum Order {
    Send(PeerId, Way, Vec<u8>),
    Drop(PeerId),
    Hang(Board),
}

/// The open game of who hosts.
pub struct Table {
    orders: Option<Sender<Order>>,
    events: Receiver<HostEvent>,
    port: u16,
    left: Arc<Mutex<Vec<(PeerId, usize, Option<f64>)>>>,
    thread: Option<JoinHandle<()>>,
}

impl Table {
    pub fn open(port: u16, password: &[u8], room: usize) -> std::io::Result<Self> {
        let mut host = RakHost::open(port, password, room, guid())?;
        let port = host.port();
        let (orders, todo) = channel();
        let (tell, events) = channel();
        let left = Arc::new(Mutex::new(Vec::new()));
        let sizes = left.clone();
        let thread = std::thread::Builder::new().name("red".into()).spawn(move || {
            let mut here: Vec<PeerId> = Vec::new();
            loop {
                loop {
                    match todo.try_recv() {
                        Ok(Order::Send(to, way, data)) => match way {
                            Way::Now => host.send(to, &framed(&data), Reliability::UnreliableSequenced, 1),
                            Way::Sure => host.send(to, &framed(&data), Reliability::ReliableOrdered, 0),
                            Way::Long => host.send_bulk(to, &framed(&data), 2),
                        },
                        Ok(Order::Drop(who)) => {
                            host.drop_peer(who);
                            here.retain(|p| *p != who);
                        }
                        Ok(Order::Hang(board)) => host.board = board,
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => return,
                    }
                }
                // A socket that fails once is asked again: only the end of
                // the game closes it.
                let Ok(news) = host.poll(if here.is_empty() { ALONE } else { TURN }) else {
                    std::thread::sleep(TURN);
                    continue;
                };
                for e in news {
                    let e = match e {
                        HostEvent::Message(from, data) => match opened(data) {
                            Some(data) => HostEvent::Message(from, data),
                            None => continue,
                        },
                        e => e,
                    };
                    match &e {
                        HostEvent::Joined(p, _) => here.push(*p),
                        HostEvent::Left(p, _) => here.retain(|h| h != p),
                        HostEvent::Message(..) => {}
                    }
                    if tell.send(e).is_err() {
                        return;
                    }
                }
                if let Ok(mut s) = sizes.lock() {
                    s.clear();
                    s.extend(here.iter().map(|p| (*p, host.bulk_left(*p), host.rtt_ms(*p))));
                }
            }
        })?;
        Ok(Self { orders: Some(orders), events, port, left, thread: Some(thread) })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// What is told from now on to who asks without coming in.
    pub fn hang(&self, board: Board) {
        if let Some(o) = &self.orders {
            let _ = o.send(Order::Hang(board));
        }
    }

    pub fn news(&self) -> Vec<HostEvent> {
        self.events.try_iter().collect()
    }

    pub fn send(&self, to: PeerId, way: Way, data: Vec<u8>) {
        if let Some(o) = &self.orders {
            let _ = o.send(Order::Send(to, way, data));
        }
    }

    pub fn dismiss(&self, who: PeerId) {
        if let Some(o) = &self.orders {
            let _ = o.send(Order::Drop(who));
        }
    }

    /// Bytes of long messages still on their way to `who`.
    pub fn waiting(&self, who: PeerId) -> usize {
        self.left.lock().ok().and_then(|l| l.iter().find(|p| p.0 == who).map(|p| p.1)).unwrap_or(0)
    }

    /// The ping of `who`, in milliseconds.
    pub fn ping(&self, who: PeerId) -> Option<f64> {
        self.left.lock().ok().and_then(|l| l.iter().find(|p| p.0 == who).and_then(|p| p.2))
    }
}

impl Drop for Table {
    fn drop(&mut self) {
        // The thread says goodbye to everybody as it ends.
        self.orders = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// How joining goes.
#[derive(Debug)]
pub enum SeatEvent {
    /// The host has let us in.
    Joined,
    /// The server was at rest, and is getting up for us.
    GettingUp,
    /// It could not be.
    Failed(ConnectError),
    Message(Vec<u8>),
    /// It is over; `true` when the host said so.
    Left(bool),
}

/// The connection of who joins.
pub struct Seat {
    orders: Option<Sender<(Way, Vec<u8>)>>,
    events: Receiver<SeatEvent>,
    ping: Arc<Mutex<Option<f64>>>,
    thread: Option<JoinHandle<()>>,
}

impl Seat {
    /// Starts to join; [`SeatEvent::Joined`] or [`SeatEvent::Failed`] tells
    /// how it went.
    pub fn take(host: SocketAddr, password: &[u8]) -> std::io::Result<Self> {
        let password = password.to_vec();
        let (orders, todo) = channel::<(Way, Vec<u8>)>();
        let (tell, events) = channel();
        let ping = Arc::new(Mutex::new(None));
        let shown = ping.clone();
        let thread = std::thread::Builder::new().name("red".into()).spawn(move || {
            let mut waits = || tell.send(SeatEvent::GettingUp).is_ok();
            let mut line = match RakClient::connect_when_up(host, &password, guid(), &mut waits) {
                Ok(l) => l,
                Err(e) => {
                    let _ = tell.send(SeatEvent::Failed(e));
                    return;
                }
            };
            line.set_timeout(Duration::from_secs(30));
            if tell.send(SeatEvent::Joined).is_err() {
                return;
            }
            loop {
                loop {
                    match todo.try_recv() {
                        Ok((Way::Now, d)) => line.send_raw(&framed(&d), Reliability::UnreliableSequenced, 1),
                        Ok((Way::Sure, d)) => line.send_raw(&framed(&d), Reliability::ReliableOrdered, 0),
                        Ok((Way::Long, d)) => line.send_bulk(&framed(&d), 2),
                        Err(TryRecvError::Empty) => break,
                        // It says goodbye as it is dropped.
                        Err(TryRecvError::Disconnected) => return,
                    }
                }
                let Ok(news) = line.poll_raw(TURN) else {
                    std::thread::sleep(TURN);
                    continue;
                };
                for e in news {
                    let e = match e {
                        ClientEvent::Other(d) => match opened(d) {
                            Some(d) => SeatEvent::Message(d),
                            None => continue,
                        },
                        ClientEvent::Packet(..) => continue,
                        ClientEvent::Disconnected => SeatEvent::Left(true),
                        ClientEvent::ConnectionLost => SeatEvent::Left(false),
                    };
                    let over = matches!(e, SeatEvent::Left(_));
                    if tell.send(e).is_err() || over {
                        return;
                    }
                }
                if let Ok(mut p) = shown.lock() {
                    *p = line.session().rtt_ms();
                }
            }
        })?;
        Ok(Self { orders: Some(orders), events, ping, thread: Some(thread) })
    }

    pub fn news(&self) -> Vec<SeatEvent> {
        self.events.try_iter().collect()
    }

    pub fn send(&self, way: Way, data: Vec<u8>) {
        if let Some(o) = &self.orders {
            let _ = o.send((way, data));
        }
    }

    pub fn ping(&self) -> Option<f64> {
        self.ping.lock().ok().and_then(|p| *p)
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        self.orders = None;
        // One still trying to connect ends by itself: nobody waits for it.
        if let Some(t) = self.thread.take() {
            if self.ping.lock().map_or(true, |p| p.is_some()) || t.is_finished() {
                let _ = t.join();
            }
        }
    }
}

#[cfg(test)]
mod tests;
