//! The port of a server whose world is not open: whoever asks how it is hears
//! that it is there, and whoever wants to come in is told to wait, and gets
//! it up.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use pz_network::raknet::offline::OfflineMessage;
use pz_network::raknet::{id, PROTOCOL_VERSION};
use pz_network::sign::Board;

/// The same caller gets up a server once in this time.
const AGAIN: Duration = Duration::from_secs(5);

pub struct Porter {
    port: u16,
    ends: Arc<AtomicBool>,
    board: Arc<Mutex<Board>>,
    thread: Option<JoinHandle<()>>,
}

fn read(board: &Mutex<Board>) -> MutexGuard<'_, Board> {
    board.lock().unwrap_or_else(|e| e.into_inner())
}

impl Porter {
    /// `knock` is called when somebody wants to come in, and `board` is what
    /// is told to who only asks.
    pub fn stand(port: u16, board: Board, knock: impl Fn(SocketAddr) + Send + 'static) -> io::Result<Self> {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port))?;
        // Only if the one who calls to stop is not heard.
        socket.set_read_timeout(Some(Duration::from_secs(5)))?;
        let port = socket.local_addr()?.port();
        let ends = Arc::new(AtomicBool::new(false));
        let board = Arc::new(Mutex::new(board));
        let (over, tells) = (ends.clone(), board.clone());
        let thread = std::thread::Builder::new().name("portero".into()).stack_size(64 << 10).spawn(move || {
            let guid = u64::from_ne_bytes(pz_network::chance());
            let mut told: Option<Instant> = None;
            let mut room = [0; 2048];
            while !over.load(Ordering::Acquire) {
                let Ok((n, from)) = socket.recv_from(&mut room) else {
                    // Windows says so of one who is gone; the rest is no news.
                    continue;
                };
                let board = read(&tells).clone();
                if let Some(page) = board.answer(&room[..n]) {
                    let _ = socket.send_to(page, from);
                    continue;
                }
                let answer = match OfflineMessage::decode(&room[..n]) {
                    Ok(Some(OfflineMessage::UnconnectedPing { time, .. })) => OfflineMessage::UnconnectedPong { time, server_guid: guid, data: board.said().to_vec() },
                    Ok(Some(OfflineMessage::OpenConnectionRequest1 { protocol: PROTOCOL_VERSION, .. })) => {
                        if told.is_none_or(|t| t.elapsed() > AGAIN) {
                            told = Some(Instant::now());
                            knock(from);
                        }
                        OfflineMessage::Refused { id: id::GETTING_UP, server_guid: guid }
                    }
                    _ => continue,
                };
                let _ = socket.send_to(&answer.encode(), from);
            }
        })?;
        Ok(Self { port, ends, board, thread: Some(thread) })
    }

    /// From now on tells this, without leaving the port for a moment.
    pub fn hang(&self, board: Board) {
        *read(&self.board) = board;
    }
}

impl Drop for Porter {
    /// The port is free once it is gone.
    fn drop(&mut self) {
        self.ends.store(true, Ordering::Release);
        if let Ok(socket) = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)) {
            let _ = socket.send_to(&[0xff], (Ipv4Addr::LOCALHOST, self.port));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pz_network::client::RakClient;
    use pz_network::link::Table;

    #[test]
    fn who_calls_gets_it_up() {
        let (tell, knocks) = std::sync::mpsc::channel();
        let porter = Porter::stand(0, Board::default(), move |_| {
            let _ = tell.send(());
        }).unwrap();
        let port = porter.port;
        let at: SocketAddr = (Ipv4Addr::LOCALHOST, port).into();
        assert!(pz_network::outside::answers(at));
        assert!(knocks.try_recv().is_err());
        let guest = std::thread::spawn(move || {
            let mut times = 0;
            let line = RakClient::connect_when_up(at, b"clave", 1, &mut || {
                times += 1;
                true
            });
            (line.is_ok(), times)
        });
        knocks.recv_timeout(Duration::from_secs(5)).unwrap();
        let start = Instant::now();
        drop(porter);
        assert!(start.elapsed() < Duration::from_secs(1));
        // Another test may have it for a moment.
        let _table = (0..200)
            .find_map(|_| Table::open(port, b"clave", 4).map_err(|_| std::thread::sleep(Duration::from_millis(20))).ok())
            .unwrap();
        let (is_in, times) = guest.join().unwrap();
        assert!(is_in && times > 0);
    }
}
