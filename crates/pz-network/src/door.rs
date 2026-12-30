//! The door of the house: at what address this computer is found, and asking
//! the router to let others in (UPnP, Internet Gateway Device), which many
//! do. Who hosts a game would otherwise have to open the port by hand.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(3);
/// More than any router says of itself.
const MOST: u64 = 1 << 20;
/// What the router calls the opening.
const LABEL: &str = "Majestic Z";
/// How long the router keeps it, in seconds, if the computer dies.
const LEASE: u32 = 6 * 3600;

static OUTSIDE: Mutex<Option<Ipv4Addr>> = Mutex::new(None);

/// The address of this computer in its own house.
pub fn address_here() -> Option<Ipv4Addr> {
    // Nothing is sent: it only finds which way out it would take.
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_unspecified() && !ip.is_loopback() => Some(ip),
        _ => None,
    }
}

/// The address of the house, once the router has said it.
pub fn address_outside() -> Option<Ipv4Addr> {
    OUTSIDE.lock().ok().and_then(|o| *o)
}

/// Whether others can call `ip` from outside: some companies put many houses
/// behind one address, and then the router's own is not a real one.
pub fn is_reachable(ip: Ipv4Addr) -> bool {
    let shared = ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]);
    !(shared || ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified())
}

/// How asking the router went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Door {
    Asking,
    /// Open, and the address of the house if it is a real one.
    Open(Option<Ipv4Addr>),
    /// The router does not do it: it has to be opened by hand.
    Closed,
}

/// A port of the router open to this computer, until it is dropped.
pub struct Opening {
    port: u16,
    state: Arc<Mutex<(Door, Option<Router>)>>,
}

impl Opening {
    /// Asks for it without waiting.
    pub fn ask(port: u16) -> Self {
        let state = Arc::new(Mutex::new((Door::Asking, None)));
        let shared = state.clone();
        let _ = std::thread::Builder::new().name("router".into()).spawn(move || {
            let done = open(port, LEASE);
            let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
            *state = match done {
                Some((router, outside)) => {
                    let outside = outside.filter(|ip| is_reachable(*ip));
                    if let Ok(mut o) = OUTSIDE.lock() {
                        *o = outside;
                    }
                    (Door::Open(outside), Some(router))
                }
                None => (Door::Closed, None),
            };
            // Whoever wanted it is not there any more.
            if Arc::strong_count(&shared) == 1 {
                if let Some(router) = state.1.take() {
                    router.close(port);
                }
            }
        });
        Self { port, state }
    }

    pub fn door(&self) -> Door {
        self.state.lock().map_or(Door::Closed, |s| s.0)
    }
}

impl Drop for Opening {
    fn drop(&mut self) {
        if let Ok(mut o) = OUTSIDE.lock() {
            *o = None;
        }
        let Some(router) = self.state.lock().ok().and_then(|mut s| s.1.take()) else { return };
        let port = self.port;
        // The game may be closing: it is given a moment, no more.
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            router.close(port);
            let _ = done.send(());
        });
        let _ = wait.recv_timeout(Duration::from_secs(1));
    }
}

/// The service of a router that opens ports.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Router {
    at: SocketAddr,
    path: String,
    service: String,
}

/// Asks the router to let others in for `lease` seconds, waiting for it to
/// answer. Gives the address it says it has.
pub(crate) fn keep_open(port: u16, lease: u32) -> Option<Option<Ipv4Addr>> {
    open(port, lease).map(|(_, outside)| outside)
}

/// Whatever router there is lets nobody in by `port` any more.
pub(crate) fn shut(port: u16) {
    let Some(here) = address_here() else { return };
    find(here).iter().filter_map(Place::describe).for_each(|router| router.close(port));
}

fn open(port: u16, lease: u32) -> Option<(Router, Option<Ipv4Addr>)> {
    let here = address_here()?;
    for place in find(here) {
        let Some(router) = place.describe() else { continue };
        for lease in [lease, 0] {
            let (port, lease) = (port.to_string(), lease.to_string());
            let here = here.to_string();
            let args = [
                ("NewRemoteHost", ""),
                ("NewExternalPort", &port),
                ("NewProtocol", "UDP"),
                ("NewInternalPort", &port),
                ("NewInternalClient", &here),
                ("NewEnabled", "1"),
                ("NewPortMappingDescription", LABEL),
                ("NewLeaseDuration", &lease),
            ];
            if router.does("AddPortMapping", &args).is_some() {
                let outside = router
                    .does("GetExternalIPAddress", &[])
                    .and_then(|said| within(&said, "NewExternalIPAddress").and_then(|ip| ip.parse().ok()));
                return Some((router, outside));
            }
        }
    }
    None
}

impl Router {
    fn does(&self, action: &str, args: &[(&str, &str)]) -> Option<String> {
        let args: String = args.iter().map(|(k, v)| format!("<{k}>{v}</{k}>")).collect();
        let service = &self.service;
        let body = format!(
            "<?xml version=\"1.0\"?>\r\n<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
             s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
             <u:{action} xmlns:u=\"{service}\">{args}</u:{action}></s:Body></s:Envelope>\r\n"
        );
        let head = format!(
            "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: text/xml; charset=\"utf-8\"\r\n\
             SOAPAction: \"{service}#{action}\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.path,
            self.at,
            body.len()
        );
        ask(self.at, &(head + &body))
    }

    fn close(&self, port: u16) {
        let port = port.to_string();
        self.does("DeletePortMapping", &[("NewRemoteHost", ""), ("NewExternalPort", &port), ("NewProtocol", "UDP")]);
    }
}

/// Where a router says what it does.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Place {
    at: SocketAddr,
    path: String,
}

impl Place {
    /// Of `http://host:port/path`. Only an address of the house itself: what
    /// answers there is not trusted to send us anywhere else.
    fn of(url: &str, base: Option<&Place>) -> Option<Self> {
        let Some(rest) = url.trim().strip_prefix("http://") else {
            let base = base?;
            let path = url.trim();
            let path = if path.starts_with('/') { path.to_string() } else { format!("/{path}") };
            return Some(Self { at: base.at, path });
        };
        let (host, path) = rest.find('/').map_or((rest, "/"), |i| rest.split_at(i));
        let host = if host.contains(':') { host.to_string() } else { format!("{host}:80") };
        let at = host.to_socket_addrs().ok()?.find(SocketAddr::is_ipv4)?;
        let IpAddr::V4(ip) = at.ip() else { return None };
        (ip.is_private() || ip.is_link_local() || (ip.octets()[0] == 100 && !is_reachable(ip)))
            .then(|| Self { at, path: path.to_string() })
    }

    fn describe(&self) -> Option<Router> {
        let request = format!("GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n", self.path, self.at);
        self.service(&ask(self.at, &request)?)
    }

    fn service(&self, said: &str) -> Option<Router> {
        let base = within(said, "URLBase").and_then(|u| Place::of(u, Some(self)));
        let base = base.as_ref().unwrap_or(self);
        said.split("<service>").skip(1).find_map(|service| {
            let kind = within(service, "serviceType")?;
            if !kind.contains(":WANIPConnection:") && !kind.contains(":WANPPPConnection:") {
                return None;
            }
            let control = Place::of(within(service, "controlURL")?, Some(base))?;
            Some(Router { at: control.at, path: control.path, service: kind.to_string() })
        })
    }
}

/// The routers of the house that answer.
fn find(here: Ipv4Addr) -> Vec<Place> {
    let mut out = Vec::new();
    let Ok(socket) = UdpSocket::bind((here, 0)) else { return out };
    let _ = socket.set_read_timeout(Some(Duration::from_millis(300)));
    for _ in 0..2 {
        for what in [
            "urn:schemas-upnp-org:device:InternetGatewayDevice:1",
            "urn:schemas-upnp-org:service:WANIPConnection:1",
            "urn:schemas-upnp-org:service:WANPPPConnection:1",
            "urn:schemas-upnp-org:device:InternetGatewayDevice:2",
        ] {
            let ask = format!(
                "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {what}\r\n\r\n"
            );
            let _ = socket.send_to(ask.as_bytes(), (Ipv4Addr::new(239, 255, 255, 250), 1900));
        }
    }
    let end = Instant::now() + WAIT;
    let mut room = [0; 2048];
    while Instant::now() < end && out.len() < 8 {
        let Ok((n, _)) = socket.recv_from(&mut room) else {
            if out.is_empty() {
                continue;
            }
            break;
        };
        let said = String::from_utf8_lossy(&room[..n]);
        let place = header(&said, "location").and_then(|url| Place::of(url, None));
        if let Some(place) = place.filter(|p| !out.contains(p)) {
            out.push(place);
        }
    }
    out
}

fn header<'a>(said: &'a str, name: &str) -> Option<&'a str> {
    said.lines().filter_map(|l| l.split_once(':')).find(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim())
}

/// What `<tag>` holds.
fn within<'a>(said: &'a str, tag: &str) -> Option<&'a str> {
    let from = said.find(&format!("<{tag}>"))? + tag.len() + 2;
    let to = said[from..].find("</")? + from;
    Some(said[from..to].trim())
}

/// The answer, when it is a good one.
fn ask(at: SocketAddr, request: &str) -> Option<String> {
    let mut stream = TcpStream::connect_timeout(&at, WAIT).ok()?;
    stream.set_read_timeout(Some(WAIT)).ok()?;
    stream.set_write_timeout(Some(WAIT)).ok()?;
    stream.write_all(request.as_bytes()).ok()?;
    let mut said = Vec::new();
    // Some never close: what has come until then is what they had to say.
    let _ = stream.take(MOST).read_to_end(&mut said);
    let said = String::from_utf8_lossy(&said).into_owned();
    let good = said.lines().next()?.split_whitespace().nth(1)? == "200";
    good.then_some(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAID: &str = "HTTP/1.1 200 OK\r\n\r\n<root><device><serviceList><service>\
        <serviceType>urn:schemas-upnp-org:service:Layer3Forwarding:1</serviceType><controlURL>/no</controlURL></service></serviceList>\
        <service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType>\
        <serviceId>x</serviceId><controlURL>ctl/IPConn</controlURL></service></device></root>";

    #[test]
    fn the_service_that_opens_ports_is_found() {
        let place = Place::of("http://192.168.1.1:5000/desc.xml", None).unwrap();
        let router = place.service(SAID).unwrap();
        assert_eq!((router.at.to_string().as_str(), router.path.as_str()), ("192.168.1.1:5000", "/ctl/IPConn"));
        assert_eq!(router.service, "urn:schemas-upnp-org:service:WANIPConnection:1");
    }

    #[test]
    fn only_the_house_is_asked() {
        assert_eq!(Place::of("http://93.184.216.34/desc.xml", None), None);
        assert!(!is_reachable(Ipv4Addr::new(100, 70, 1, 1)) && !is_reachable(Ipv4Addr::new(192, 168, 1, 2)));
        assert!(is_reachable(Ipv4Addr::new(93, 184, 216, 34)));
    }

    /// A router of ours in this same computer.
    #[test]
    fn a_router_is_talked_to() {
        let door = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let at = door.local_addr().unwrap();
        let said = std::thread::spawn(move || {
            let (mut s, _) = door.accept().unwrap();
            let mut room = [0; 4096];
            let mut got = String::new();
            while !got.contains("</s:Envelope>") {
                let n = s.read(&mut room).unwrap();
                got.push_str(&String::from_utf8_lossy(&room[..n]));
            }
            s.write_all(b"HTTP/1.1 200 OK\r\n\r\n<NewExternalIPAddress>93.184.216.34</NewExternalIPAddress>").unwrap();
            got
        });
        let router = Router { at, path: "/ctl".into(), service: "urn:x:WANIPConnection:1".into() };
        let answer = router.does("GetExternalIPAddress", &[]).unwrap();
        assert_eq!(within(&answer, "NewExternalIPAddress"), Some("93.184.216.34"));
        assert!(said.join().unwrap().contains("SOAPAction: \"urn:x:WANIPConnection:1#GetExternalIPAddress\""));
    }
}
