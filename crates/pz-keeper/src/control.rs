//! How the launcher talks to a server that runs: a line with an order, and
//! the lines of the answer until an empty one. It only listens in this
//! computer, and only to who knows what is written in [`plan::CONTROL`].
//!
//! The launcher has this very file among its own.

use std::io::{BufRead, BufReader, Error, ErrorKind, Read, Result, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

use super::plan;

/// A thing to say is short; more than this is not from the launcher.
const LONGEST: u64 = 64 << 10;
const PATIENCE: Duration = Duration::from_secs(5);

/// The number of the program that keeps the server in `folder`, whether it
/// runs still or not, and where it listens.
pub fn written(folder: &Path) -> Option<(u32, u16, String)> {
    let text = std::fs::read_to_string(folder.join(plan::CONTROL)).ok()?;
    let mut lines = text.lines();
    Some((lines.next()?.parse().ok()?, lines.next()?.parse().ok()?, lines.next()?.to_string()))
}

/// Asks the server in `folder` for something. An error when it does not run.
pub fn ask(folder: &Path, order: &str) -> Result<Vec<String>> {
    let (_, port, word) = written(folder).ok_or_else(|| Error::from(ErrorKind::NotFound))?;
    let mut line = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_millis(800))?;
    line.set_read_timeout(Some(PATIENCE))?;
    line.set_nodelay(true)?;
    let order = order.replace(['\r', '\n'], " ");
    line.write_all(format!("{word}\n{order}\n").as_bytes())?;
    let mut out = Vec::new();
    for said in BufReader::new(line).lines() {
        let said = said?;
        if said.is_empty() {
            return Ok(out);
        }
        out.push(said);
    }
    Err(ErrorKind::UnexpectedEof.into())
}

pub struct Desk {
    listener: TcpListener,
    word: String,
}

impl Desk {
    /// Begins to listen, and writes in the folder how to be found.
    pub fn open(folder: &Path, word: String) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        plan::whole(&folder.join(plan::CONTROL), format!("{}\n{port}\n{word}\n", std::process::id()).as_bytes())?;
        Ok(Self { listener, word })
    }

    /// Answers those who come, one after another, for ever.
    pub fn attend(self, mut answer: impl FnMut(&str) -> Vec<String>) {
        for line in self.listener.incoming() {
            // Whoever says nothing does not keep the rest waiting for long.
            let done = line.and_then(|line| self.hear(line, &mut answer));
            if done.is_err() {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    fn hear(&self, mut line: TcpStream, answer: &mut impl FnMut(&str) -> Vec<String>) -> Result<()> {
        line.set_read_timeout(Some(Duration::from_secs(2)))?;
        line.set_write_timeout(Some(Duration::from_secs(2)))?;
        let mut said = BufReader::new(line.try_clone()?.take(LONGEST));
        let (mut word, mut order) = (String::new(), String::new());
        said.read_line(&mut word)?;
        if word.trim_end() != self.word {
            return Err(ErrorKind::PermissionDenied.into());
        }
        said.read_line(&mut order)?;
        let mut out = String::new();
        for l in answer(order.trim_end_matches(['\r', '\n'])) {
            // An empty line is the end.
            out.push_str(if l.is_empty() { " " } else { &l });
            out.push('\n');
        }
        out.push('\n');
        line.write_all(out.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_knows_the_word_is_answered() {
        let folder = std::env::temp_dir().join(format!("control-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(ask(&folder, "estado").unwrap_err().kind(), ErrorKind::NotFound);
        let desk = Desk::open(&folder, "secreto".into()).unwrap();
        std::thread::spawn(move || desk.attend(|order| vec![format!("has dicho {order}"), String::new(), "fin".into()]));
        assert_eq!(ask(&folder, "hola\nque tal").unwrap(), ["has dicho hola que tal", " ", "fin"]);
        let (pid, port, _) = written(&folder).unwrap();
        plan::whole(&folder.join(plan::CONTROL), format!("{pid}\n{port}\notro\n").as_bytes()).unwrap();
        assert!(ask(&folder, "hola").is_err());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
