//! The turns of who watches over a server: what comes to it goes through one
//! door ([`News`]), and between one thing and the next it sleeps.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::time::{Duration, Instant};

use pz_network::outside::{self, State, Way};
use pz_network::sign::{Board, Sign};

use crate::control::Desk;
use crate::journal::Journal;
use crate::plan::{self, Plan};
use crate::rest::Porter;
use crate::{computer, control, copies, cost};

/// Without news it looks at the clock this often.
const LOOKS: Duration = Duration::from_secs(5);
/// Saving a large world may take this long.
const CLOSES_IN: Duration = Duration::from_secs(300);
/// One that says nothing for so long is stuck.
const SPEAKS_IN: Duration = Duration::from_secs(120);
const OPENS_IN: Duration = Duration::from_secs(20 * 60);
/// It waits this long to open again one that fell, twice as long each time.
const FIRST_WAIT: Duration = Duration::from_secs(4);
const LONGEST_WAIT: Duration = Duration::from_secs(300);
/// One that has been open for so long did not fall because of the last time.
const SOUND: Duration = Duration::from_secs(600);
/// Routers forget, and addresses change.
const ASKS_ROUTER: Duration = Duration::from_secs(40 * 60);
const ASKS_ROUTER_SOON: Duration = Duration::from_secs(3 * 60);
/// The longest line of the world's that is kept whole.
const LINE: u64 = 4 << 10;
const FALLS_KEPT: usize = 10;

pub const BY_ITSELF: &str = "automatica";
pub const BY_HAND: &str = "a mano";
const BEFORE_GOING_BACK: &str = "antes de volver atras";

enum News {
    /// What the world opened in the time `.0` says.
    Line(u32, String),
    /// It says no more.
    Gone(u32),
    Ask(String, SyncSender<Vec<String>>),
    Knock(String),
    Way(Way),
    Copied(&'static str, Result<PathBuf, String>),
    Back(Result<(), String>),
    /// The computer is being turned off.
    End(SyncSender<()>),
    /// Whoever turned it on is not there any more.
    Alone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// The world is put away until somebody comes.
    Resting,
    Opening,
    Open,
    Closing,
    /// It fell, and will be opened again.
    Fallen,
    /// An older world is being put in its place.
    GoingBack,
}

impl Phase {
    fn word(self) -> &'static str {
        match self {
            Phase::Resting => "reposo",
            Phase::Opening => "abriendo",
            Phase::Open => "abierto",
            Phase::Closing => "cerrando",
            Phase::Fallen => "caido",
            Phase::GoingBack => "volviendo",
        }
    }
}

/// What is done once the world is closed.
#[derive(Clone, Debug, PartialEq)]
enum Then {
    Rest,
    Open,
    Stop,
    /// To how it was in this copy.
    GoBack(String),
}

struct Run {
    number: u32,
    child: Child,
    entry: Option<ChildStdin>,
    asked_to_close: Option<Instant>,
}

/// How a world is opened: this same program, or that of a test.
pub struct Opens {
    pub program: PathBuf,
    pub args: Vec<String>,
}

struct Keeper {
    folder: PathBuf,
    opens: Opens,
    plan: Plan,
    tell: Sender<News>,
    journal: Journal,
    run: Option<Run>,
    runs: u32,
    porter: Option<Porter>,
    phase: Phase,
    since: Instant,
    began: Instant,
    then: Option<Then>,
    /// It said it closed because it was asked from inside the game.
    said_goodbye: bool,
    falls: u32,
    fell: Option<String>,
    opens_at: Option<Instant>,
    heard: Instant,
    empty_since: Option<Instant>,
    /// Its last words about how it goes.
    state: Vec<String>,
    players: Vec<Vec<String>>,
    coming: Vec<Vec<String>>,
    /// What each mod takes, and those that are being told.
    mods: Vec<Vec<String>>,
    mods_coming: Vec<Vec<String>>,
    way: Way,
    way_asked: Option<Instant>,
    asking_way: bool,
    /// Somebody has played since the last copy.
    changed: bool,
    copied: Instant,
    copying: Option<&'static str>,
    copy_failed: Option<String>,
    /// The time and the processor it had used the last time it was asked.
    measured: Option<(u32, Instant, f64)>,
    stops: bool,
}

/// The mods its world is played with, as the game writes them.
fn mods_on(folder: &Path) -> Vec<String> {
    let text = std::fs::read(folder.join(plan::DATA).join("mods/default.txt")).unwrap_or_default();
    let of = |line: &str| {
        let (_, id) = line.split_once('=').filter(|(key, _)| key.trim() == "mod")?;
        Some(id.trim().trim_end_matches(',').trim_start_matches('\\').to_string()).filter(|id| !id.is_empty())
    };
    String::from_utf8_lossy(&text).lines().filter_map(of).collect()
}

/// Keeps the server in `folder` on until it is turned off, or until `leash`
/// ends: whoever turned it on has closed, or fallen. `at_rest`: its world is
/// not opened until somebody comes.
pub fn keep(folder: &Path, at_rest: bool, leash: Option<Box<dyn Read + Send>>, opens: Opens) -> i32 {
    if control::ask(folder, "estado").is_ok() {
        eprintln!("El servidor ya está encendido.");
        return 0;
    }
    let plan = match Plan::read(folder) {
        Ok(plan) => plan,
        Err(e) => {
            eprintln!("{}: {e}", folder.join(plan::FILE).display());
            return 2;
        }
    };
    let word: String = pz_network::chance::<16>().iter().map(|b| format!("{b:02x}")).collect();
    let desk = match Desk::open(folder, word) {
        Ok(desk) => desk,
        Err(e) => {
            eprintln!("{}: {e}", folder.join(plan::CONTROL).display());
            return 1;
        }
    };
    let (tell, news) = channel();
    let asks = tell.clone();
    let attends = move || {
        desk.attend(|order| {
            let (answer, said) = sync_channel(1);
            let sent = asks.send(News::Ask(order.to_string(), answer)).is_ok();
            let said = if sent { said.recv_timeout(Duration::from_secs(4)).ok() } else { None };
            said.unwrap_or_else(|| vec!["no contesta".into()])
        });
    };
    if let Err(e) = std::thread::Builder::new().name("mesa".into()).stack_size(128 << 10).spawn(attends) {
        eprintln!("{e}");
        return 1;
    }
    let ends = tell.clone();
    computer::tells_the_end(move || {
        let (done, wait) = sync_channel(1);
        if ends.send(News::End(done)).is_ok() {
            let _ = wait.recv_timeout(CLOSES_IN);
        }
    });
    if let Some(leash) = leash {
        let alone = tell.clone();
        hear(leash, |_| true, move || drop(alone.send(News::Alone)));
    }
    computer::stays_awake();
    let now = Instant::now();
    let copied = last_copy(&folder.join(plan::COPIES)).and_then(|ago| now.checked_sub(ago));
    let mut keeper = Keeper {
        folder: folder.to_path_buf(),
        opens,
        journal: Journal::open(&folder.join(plan::LOGS)),
        tell,
        run: None,
        runs: 0,
        porter: None,
        phase: Phase::Resting,
        since: now,
        began: now,
        then: None,
        said_goodbye: false,
        falls: 0,
        fell: None,
        opens_at: None,
        heard: now,
        empty_since: None,
        state: Vec::new(),
        players: Vec::new(),
        coming: Vec::new(),
        mods: Vec::new(),
        mods_coming: Vec::new(),
        way: Way::default(),
        way_asked: None,
        asking_way: false,
        // A world there was before the first copy deserves one.
        changed: copied.is_none(),
        copied: copied.unwrap_or(now),
        copying: None,
        copy_failed: None,
        measured: None,
        stops: false,
        plan,
    };
    keeper.journal.event(&format!("Servidor «{}» encendido", keeper.plan.name));
    keeper.stand();
    if !at_rest {
        keeper.open();
    }
    let waiting = keeper.turns(&news);
    drop(keeper.porter.take());
    if keeper.plan.router {
        outside::shut(keeper.plan.port);
    }
    keeper.journal.event("Servidor apagado");
    let _ = std::fs::remove_file(folder.join(plan::CONTROL));
    for w in waiting {
        let _ = w.send(());
    }
    0
}

/// How long ago the last copy was made.
fn last_copy(folder: &Path) -> Option<Duration> {
    let (name, _) = copies::list(folder).into_iter().next()?;
    std::fs::metadata(folder.join(name)).ok()?.modified().ok()?.elapsed().ok()
}

/// Tells each line that comes from `from`, none longer than [`LINE`].
fn hear(from: impl Read + Send + 'static, mut tell: impl FnMut(String) -> bool + Send + 'static, over: impl FnOnce() + Send + 'static) {
    let hears = move || {
        let mut from = BufReader::with_capacity(4 << 10, from);
        let mut line = Vec::new();
        loop {
            line.clear();
            match from.by_ref().take(LINE).read_until(b'\n', &mut line) {
                Ok(n) if n > 0 => {}
                _ => break,
            }
            let text = String::from_utf8_lossy(&line).trim_end().to_string();
            // Those of who is gone are read all the same, so that it does not
            // get stuck writing.
            if !text.is_empty() && !tell(text) {
                continue;
            }
        }
        over();
    };
    if let Err(e) = std::thread::Builder::new().name("oye".into()).stack_size(64 << 10).spawn(hears) {
        eprintln!("{e}");
    }
}

impl Keeper {
    fn turns(&mut self, news: &Receiver<News>) -> Vec<SyncSender<()>> {
        let mut waiting = Vec::new();
        while !(self.stops && self.run.is_none() && self.copying.is_none()) {
            let wait = self.opens_at.map_or(LOOKS, |at| at.saturating_duration_since(Instant::now()).min(LOOKS));
            match news.recv_timeout(wait) {
                Ok(News::Line(run, line)) => {
                    if self.run.as_ref().is_some_and(|r| r.number == run) {
                        self.heard = Instant::now();
                        self.said(&line);
                    }
                }
                Ok(News::Gone(run)) => {
                    if self.run.as_ref().is_some_and(|r| r.number == run) {
                        self.closed();
                    }
                }
                Ok(News::Ask(order, answer)) => {
                    let _ = answer.try_send(self.order(&order));
                }
                Ok(News::Knock(from)) => self.knock(&from),
                Ok(News::Way(way)) => self.way_is(way),
                Ok(News::Copied(why, done)) => self.copy_made(why, done),
                Ok(News::Back(done)) => self.went_back(done),
                Ok(News::Alone) => {
                    self.journal.event("Se ha cerrado el launcher: guardando");
                    self.close(Then::Stop);
                }
                Ok(News::End(done)) => {
                    self.journal.event("El ordenador se apaga: guardando");
                    waiting.push(done);
                    self.close(Then::Stop);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            self.look();
        }
        waiting
    }

    fn goes(&mut self, phase: Phase) {
        if self.phase != phase {
            self.phase = phase;
            self.since = Instant::now();
        }
    }

    /// What is told to who asks at the port while the world is not open.
    fn board(&self) -> Board {
        let Plan { name, password, players, .. } = &self.plan;
        let sign = Sign { name: name.clone(), resting: true, playing: 0, room: *players, locked: !password.is_empty() };
        Board::new(&sign, &mods_on(&self.folder))
    }

    /// Answers at the port in the place of the world.
    fn stand(&mut self) {
        if self.porter.is_some() || self.stops {
            return;
        }
        let tell = self.tell.clone();
        match Porter::stand(self.plan.port, self.board(), move |from| drop(tell.send(News::Knock(from.ip().to_string())))) {
            Ok(porter) => self.porter = Some(porter),
            Err(e) => self.journal.event(&format!("El puerto {} está ocupado por otro programa: {e}", self.plan.port)),
        }
    }

    fn knock(&mut self, from: &str) {
        if matches!(self.phase, Phase::Resting | Phase::Fallen) && self.run.is_none() {
            self.journal.event(&format!("Alguien quiere entrar ({from}): abriendo el mundo"));
            self.open();
        }
    }

    fn open(&mut self) {
        if self.run.is_some() || self.stops || self.phase == Phase::GoingBack {
            return;
        }
        self.opens_at = None;
        self.then = None;
        self.said_goodbye = false;
        self.runs += 1;
        let number = self.runs;
        let mut order = Command::new(&self.opens.program);
        order.args(&self.opens.args).arg(&self.folder).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            // Opening a world takes every core there is: whatever is being
            // done in this computer goes first. Once open it goes with the
            // rest ([`crate::computer::keeps_pace`]).
            const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
            order.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
        }
        let mut child = match order.spawn() {
            Ok(child) => child,
            Err(e) => return self.falls(&format!("el motor no se puede abrir: {e}")),
        };
        let entry = child.stdin.take();
        if let (Some(out), Some(errors)) = (child.stdout.take(), child.stderr.take()) {
            let (tell, more) = (self.tell.clone(), self.tell.clone());
            // It is gone once both are over: the last it said tells why.
            let left = std::sync::Arc::new(std::sync::atomic::AtomicU8::new(2));
            let over = || {
                let (left, gone) = (left.clone(), self.tell.clone());
                move || {
                    if left.fetch_sub(1, std::sync::atomic::Ordering::AcqRel) == 1 {
                        let _ = gone.send(News::Gone(number));
                    }
                }
            };
            hear(out, move |l| tell.send(News::Line(number, l)).is_ok(), over());
            hear(errors, move |l| more.send(News::Line(number, l)).is_ok(), over());
        }
        self.run = Some(Run { number, child, entry, asked_to_close: None });
        self.heard = Instant::now();
        self.empty_since = None;
        self.goes(Phase::Opening);
        self.journal.event("Abriendo el mundo");
    }

    fn write(&mut self, line: &str) -> bool {
        let Some(entry) = self.run.as_mut().and_then(|r| r.entry.as_mut()) else { return false };
        entry.write_all(format!("{line}\n").as_bytes()).and_then(|()| entry.flush()).is_ok()
    }

    fn close(&mut self, then: Then) {
        self.stops |= then == Then::Stop;
        if self.stops {
            self.opens_at = None;
        }
        let Some(run) = &mut self.run else {
            self.after(then);
            return;
        };
        self.then = Some(if self.stops { Then::Stop } else { then });
        if run.asked_to_close.is_none() {
            run.asked_to_close = Some(Instant::now());
            self.write("apaga");
            self.goes(Phase::Closing);
        }
    }

    /// What was to be done with the world closed.
    fn after(&mut self, then: Then) {
        match then {
            Then::Stop => self.stops = true,
            Then::Rest => {
                self.goes(Phase::Resting);
                self.stand();
            }
            Then::Open => {
                self.stand();
                self.open();
            }
            Then::GoBack(copy) => {
                self.goes(Phase::GoingBack);
                self.stand();
                let (tell, save, folder) = (self.tell.clone(), self.plan.save_dir(&self.folder), self.folder.join(plan::COPIES));
                std::thread::spawn(move || {
                    // How it is now can be gone back to as well.
                    let done = copies::make(&save, &folder, BEFORE_GOING_BACK, None).and_then(|_| {
                        copies::tidy(&folder, BEFORE_GOING_BACK, 2);
                        copies::put_back(&folder.join(&copy), &save)
                    });
                    let _ = tell.send(News::Back(done.map_err(|e| e.to_string())));
                });
            }
        }
    }

    fn went_back(&mut self, done: Result<(), String>) {
        match done {
            Ok(()) => self.journal.event("El mundo ha vuelto a como estaba en la copia"),
            Err(e) => self.journal.event(&format!("La copia no se puede poner: {e}. El mundo sigue como estaba.")),
        }
        self.goes(Phase::Resting);
        self.open();
    }

    /// The world is closed, for better or worse.
    fn closed(&mut self) {
        let Some(mut run) = self.run.take() else { return };
        run.entry = None;
        let code = run.child.wait().ok().and_then(|s| s.code());
        self.players.clear();
        self.coming.clear();
        self.mods.clear();
        self.mods_coming.clear();
        self.state.clear();
        self.measured = None;
        match self.then.take() {
            Some(then) => {
                if code != Some(0) {
                    self.journal.event(&format!("El mundo se cerró mal ({})", code.map_or("sin código".into(), |c| c.to_string())));
                    self.keeps_the_fall("al cerrar");
                }
                self.after(then);
            }
            // Asked by who rules it, from inside the game.
            None if self.said_goodbye && code == Some(0) => self.after(Then::Stop),
            None => {
                let open = self.phase == Phase::Open && self.since.elapsed() > SOUND;
                if open {
                    self.falls = 0;
                }
                self.falls(&format!("el mundo se cerró solo ({})", code.map_or("sin código".into(), |c| format!("código {c}"))));
            }
        }
    }

    fn falls(&mut self, why: &str) {
        let wait = (FIRST_WAIT * 2u32.pow(self.falls.min(8))).min(LONGEST_WAIT);
        self.falls += 1;
        self.fell = Some(why.to_string());
        self.goes(Phase::Fallen);
        self.keeps_the_fall(why);
        self.journal.event(&format!("Fallo: {why}. Se abre otra vez en {} s", wait.as_secs()));
        self.opens_at = Some(Instant::now() + wait);
        self.stand();
    }

    /// The last that was heard, in a file of its own.
    fn keeps_the_fall(&self, why: &str) {
        let folder = self.folder.join(plan::LOGS);
        let last: String = self.journal.since(0).map(|l| format!("{}\n", l.text)).collect();
        let name = format!("fallo {}.log", jiff::Zoned::now().strftime("%Y-%m-%d %H.%M.%S"));
        let _ = std::fs::write(folder.join(name), format!("{why}\n\n{last}"));
        let entries = std::fs::read_dir(&folder).into_iter().flatten().flatten();
        let mut all: Vec<PathBuf> = entries.map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("fallo "))).collect();
        all.sort();
        let old = all.len().saturating_sub(FALLS_KEPT);
        all.drain(..old).for_each(|p| drop(std::fs::remove_file(p)));
    }

    fn said(&mut self, line: &str) {
        let Some(line) = line.strip_prefix('@') else { return self.journal.write(line) };
        let mut words = line.split('\t').map(str::to_string);
        let what = words.next().unwrap_or_default();
        let words: Vec<String> = words.collect();
        let first = words.first().map_or("", String::as_str);
        match what.as_str() {
            "fase" => match first {
                "puerto" => self.porter = None,
                "abierto" => {
                    self.journal.event(&format!("Mundo abierto en {} s", self.since.elapsed().as_secs()));
                    self.goes(Phase::Open);
                    self.fell = None;
                    self.empty_since = Some(Instant::now());
                }
                "guardando" => self.goes(Phase::Closing),
                "cerrado" => self.said_goodbye = true,
                _ => {}
            },
            "estado" => self.state = words,
            "jugador" => self.coming.push(words),
            "todos" => {
                self.players = std::mem::take(&mut self.coming);
                if !self.players.is_empty() {
                    self.changed = true;
                    self.empty_since = None;
                } else if self.empty_since.is_none() {
                    self.empty_since = Some(Instant::now());
                }
            }
            "mod" => self.mods_coming.push(words),
            "mods" => self.mods = std::mem::take(&mut self.mods_coming),
            "copiable" => {
                if let Some(why) = self.copying {
                    self.copy_now(why);
                }
            }
            "guardado" => self.journal.event(&format!("Mundo guardado ({first} ms)")),
            "entra" => {
                self.changed = true;
                self.empty_since = None;
                self.journal.event(&format!("{first} ha entrado"));
                // Nothing proves better that the door is open.
                let from = words.get(1).and_then(|ip| ip.parse().ok());
                if from.is_some_and(pz_network::door::is_reachable) {
                    self.way.state = State::Proven;
                }
            }
            "sale" => self.journal.event(&format!("{first} ha salido")),
            "vetado" => self.journal.event(&format!("{first} no puede volver a entrar")),
            "echado" if words.get(1).is_some_and(|w| w == "si") => self.journal.event(&format!("{first} está fuera de la partida")),
            "regla" => self.journal.event(&format!("Regla: {first} = {}", words.get(1).map_or("", String::as_str))),
            "dice" => self.journal.event(&format!("{first}: {}", words.get(1).map_or("", String::as_str))),
            _ => {}
        }
    }

    /// What is due.
    fn look(&mut self) {
        let now = Instant::now();
        if self.opens_at.is_some_and(|at| at <= now) {
            self.open();
        }
        if let Some(run) = &mut self.run {
            let stuck = match (run.asked_to_close, self.phase) {
                (Some(at), _) => at.elapsed() > CLOSES_IN,
                (None, Phase::Opening) => self.since.elapsed() > OPENS_IN,
                (None, _) => self.heard.elapsed() > SPEAKS_IN,
            };
            if stuck {
                self.journal.event("El mundo no contesta: se cierra a la fuerza");
                // Its silence, when it is over, says that it is gone.
                let _ = run.child.kill();
                self.heard = now;
            }
        }
        let rests = Duration::from_secs(u64::from(self.plan.rests_after) * 60);
        let empty = self.empty_since.is_some_and(|s| s.elapsed() >= rests);
        if self.phase == Phase::Open && !rests.is_zero() && empty && !self.plan.goes_on_empty && self.copying.is_none() {
            self.journal.event("No hay nadie: el mundo descansa hasta que alguien entre");
            self.close(Then::Rest);
        }
        let every = Duration::from_secs(u64::from(self.plan.copies_every) * 3600);
        if self.changed && !every.is_zero() && self.copied.elapsed() >= every {
            self.copy(BY_ITSELF);
        }
        let asks = if matches!(self.way.state, State::Asking | State::NoLine) { ASKS_ROUTER_SOON } else { ASKS_ROUTER };
        if !self.asking_way && self.way_asked.is_none_or(|at| at.elapsed() >= asks) {
            self.ask_way();
        }
    }

    fn ask_way(&mut self) {
        self.asking_way = true;
        self.way_asked = Some(Instant::now());
        let (tell, port, router) = (self.tell.clone(), self.plan.port, self.plan.router);
        std::thread::spawn(move || drop(tell.send(News::Way(outside::look(port, router)))));
    }

    fn way_is(&mut self, mut way: Way) {
        self.asking_way = false;
        // Whoever came from outside still proves it, in the same address.
        if self.way.state == State::Proven && self.way.outside == way.outside && matches!(way.state, State::Open | State::ByHand) {
            way.state = State::Proven;
        }
        if way != self.way {
            let address = way.outside.map_or_else(|| "sin dirección pública".into(), |ip| ip.to_string());
            self.journal.event(&format!("Entrada desde internet: {} ({address})", way.state.word()));
        }
        self.way = way;
    }

    /// Asks for a copy; `false` when there is one under way or no world.
    fn copy(&mut self, why: &'static str) -> bool {
        let there = self.plan.save_dir(&self.folder).join("map_ver.bin").is_file();
        if self.copying.is_some() || !there || !matches!(self.phase, Phase::Open | Phase::Resting) {
            return false;
        }
        self.copying = Some(why);
        // An open one puts all it has in its files first.
        if self.phase == Phase::Resting || !self.write("copia") {
            self.copy_now(why);
        }
        true
    }

    fn copy_now(&mut self, why: &'static str) {
        let (tell, save, folder, kept) = (self.tell.clone(), self.plan.save_dir(&self.folder), self.folder.join(plan::COPIES), self.plan.copies_kept);
        let own = self.folder.join(plan::APART);
        std::thread::spawn(move || {
            computer::goes_behind();
            let done = copies::make(&save, &folder, why, Some(&own)).map_err(|e| e.to_string());
            let _ = std::fs::remove_dir_all(&own);
            if done.is_ok() && why == BY_ITSELF {
                copies::tidy(&folder, why, kept as usize);
            }
            let _ = tell.send(News::Copied(why, done));
        });
    }

    fn copy_made(&mut self, why: &str, done: Result<PathBuf, String>) {
        self.copying = None;
        self.copied = Instant::now();
        self.changed = !self.players.is_empty();
        self.copy_failed = done.as_ref().err().cloned();
        match done {
            Ok(_) => self.journal.event(&format!("Copia del mundo hecha ({why})")),
            Err(e) => self.journal.event(&format!("La copia del mundo no se ha podido hacer: {e}")),
        }
    }

    /// An order of the launcher.
    fn order(&mut self, order: &str) -> Vec<String> {
        let (what, rest) = order.split_once('\t').unwrap_or((order, ""));
        let good = |done: bool| vec![if done { "bien" } else { "no" }.to_string()];
        match what {
            "estado" => self.tells(),
            "registro" => self.journal.since(rest.parse().unwrap_or(0)).map(|l| format!("{}\t{}\t{}", l.number, if l.event { "*" } else { "-" }, l.text)).collect(),
            "abre" => {
                self.falls = 0;
                self.open();
                good(self.run.is_some())
            }
            "apaga" => {
                self.close(Then::Stop);
                good(true)
            }
            "reinicia" => {
                self.close(Then::Open);
                good(true)
            }
            "copia" => good(self.copy(BY_HAND)),
            "vuelve" => {
                let there = !rest.contains(['/', '\\']) && self.folder.join(plan::COPIES).join(rest).is_file();
                let can = there && self.copying.is_none() && self.phase != Phase::GoingBack && !self.stops;
                if can {
                    self.journal.event(&format!("Volviendo a la copia «{rest}»"));
                    self.close(Then::GoBack(rest.to_string()));
                }
                good(can)
            }
            "router" => {
                if !self.asking_way {
                    self.ask_way();
                }
                good(true)
            }
            "relee" => {
                let read = Plan::read(&self.folder);
                let done = read.is_ok();
                if let Ok(plan) = read {
                    let (port, router) = (self.plan.port, self.plan.router);
                    self.plan = plan;
                    if (port, router) != (self.plan.port, self.plan.router) {
                        if router {
                            std::thread::spawn(move || outside::shut(port));
                        }
                        self.way_asked = None;
                    }
                    if port != self.plan.port && self.porter.take().is_some() {
                        self.stand();
                    } else if let Some(porter) = &self.porter {
                        porter.hang(self.board());
                    }
                }
                self.write(order);
                good(done)
            }
            "guarda" | "di" | "echa" | "veta" | "regla" if self.phase == Phase::Open => good(self.write(order)),
            _ => good(false),
        }
    }

    fn tells(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        let mut line = |key: &str, value: String| out.push(format!("{key}\t{}", value.replace(['\n', '\r'], " ")));
        line("fase", self.phase.word().into());
        line("fase_desde", self.since.elapsed().as_secs().to_string());
        line("encendido", self.began.elapsed().as_secs().to_string());
        line("nombre", self.plan.name.clone());
        line("puerto", self.plan.port.to_string());
        line("plazas", self.plan.players.to_string());
        line("salida", self.way.state.word().into());
        if let Some(ip) = self.way.here {
            line("aqui", ip.to_string());
        }
        if let Some(ip) = self.way.outside {
            line("fuera", ip.to_string());
            line("codigo", outside::code(std::net::SocketAddrV4::new(ip, self.plan.port)));
        }
        if let Some(why) = &self.fell {
            line("fallo", why.clone());
            line("fallos", self.falls.to_string());
        }
        if let Some(at) = self.opens_at {
            line("abre_en", at.saturating_duration_since(Instant::now()).as_secs().to_string());
        }
        if let Some(why) = self.copying {
            line("copiando", why.into());
        }
        if let Some(why) = &self.copy_failed {
            line("copia_fallida", why.clone());
        }
        if let Some((memory, _)) = cost::of(std::process::id()) {
            line("memoria_propia", memory.to_string());
        }
        if let Some(pid) = self.run.as_ref().map(|r| r.child.id()) {
            if let Some((memory, used)) = cost::of(pid) {
                line("memoria", memory.to_string());
                if let Some((_, at, before)) = self.measured.filter(|m| m.0 == pid) {
                    // Of one of the threads of the computer.
                    line("procesador", format!("{:.1}", (used - before).max(0.0) / at.elapsed().as_secs_f64().max(0.001) * 100.0));
                }
                if self.measured.is_none_or(|m| m.0 != pid || m.1.elapsed() >= Duration::from_millis(900)) {
                    self.measured = Some((pid, Instant::now(), used));
                }
            }
        }
        for two in self.state.chunks_exact(2) {
            line(&two[0], two[1].clone());
        }
        for player in &self.players {
            line("jugador", player.join("\t"));
        }
        for one in &self.mods {
            line("mod", one.join("\t"));
        }
        out
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A world of mentira: it opens, has a player from the start, and does as
    /// it is told.
    const WORLD: &str = r#"
f="$1"; echo "abre" >> "$f/veces"
printf '@fase\tabriendo\n'
[ -f "$f/falla" ] && { rm "$f/falla"; echo "algo se ha roto" >&2; exit 3; }
mkdir -p "$f/datos/Saves/Apocalypse/servidor"; echo 1 > "$f/datos/Saves/Apocalypse/servidor/map_ver.bin"
printf '@fase\tpuerto\n@fase\tabierto\n@estado\tms\t1.50\tzombis\t7\n@jugador\tAna\t20\t1,2\n@todos\n@mod\tUn mod\t0.10\t1.0\t0\t0\tbien\n@mods\n'
while read -r o; do
  case "$o" in
    apaga*) printf '@fase\tguardando\n@fase\tcerrado\n'; exit 0;;
    copia*) printf '@copiable\n';;
    di*) printf '@dice\tSrv\t%s\n' "$o";;
    vacio*) printf '@todos\n';;
  esac
done
"#;

    struct Server {
        folder: PathBuf,
        thread: Option<std::thread::JoinHandle<i32>>,
    }

    impl Server {
        fn new(name: &str, plan: Plan) -> Self {
            let folder = std::env::temp_dir().join(format!("servidor-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("mundo.sh"), WORLD).unwrap();
            let free = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
            Plan { port: free, router: false, ..plan }.write(&folder).unwrap();
            Self { folder, thread: None }
        }

        fn on(&mut self, at_rest: bool) {
            let folder = self.folder.clone();
            let opens = Opens { program: "sh".into(), args: vec![folder.join("mundo.sh").to_string_lossy().into_owned()] };
            self.thread = Some(std::thread::spawn(move || keep(&folder, at_rest, None, opens)));
        }

        fn ask(&self, order: &str) -> Vec<String> {
            control::ask(&self.folder, order).unwrap_or_default()
        }

        fn until(&self, what: &str) -> Vec<String> {
            for _ in 0..400 {
                let said = self.ask("estado");
                if said.iter().any(|l| l == what) {
                    return said;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            panic!("nunca dice {what}: {:?} {:?}", self.ask("estado"), self.ask("registro\t0"));
        }

        fn off(mut self) -> String {
            assert_eq!(self.ask("apaga"), ["bien"]);
            assert_eq!(self.thread.take().unwrap().join().unwrap(), 0);
            assert!(control::ask(&self.folder, "estado").is_err());
            let log = std::fs::read_to_string(self.folder.join(plan::LOGS).join("servidor.log")).unwrap();
            std::fs::remove_dir_all(&self.folder).unwrap();
            log
        }
    }

    #[test]
    fn it_opens_again_if_it_falls_and_copies_and_goes_back() {
        let mut s = Server::new("cae", Plan::default());
        std::fs::write(s.folder.join("falla"), "").unwrap();
        s.on(false);
        let fallen = s.until("fase\tcaido");
        assert!(fallen.iter().any(|l| l.starts_with("fallo\tel mundo se cerró solo (código 3)")), "{fallen:?}");
        assert_eq!(s.ask("abre"), ["bien"]);
        let open = s.until("jugador\tAna\t20\t1,2");
        assert!(open.contains(&"fase\tabierto".to_string()) && open.contains(&"zombis\t7".to_string()));
        assert_eq!(s.ask("di\thola"), ["bien"]);
        assert_eq!(s.ask("copia"), ["bien"]);
        let copies = s.folder.join(plan::COPIES);
        while copies::list(&copies).is_empty() {
            std::thread::sleep(Duration::from_millis(20));
        }
        let version = Plan::read(&s.folder).unwrap().save_dir(&s.folder).join("map_ver.bin");
        std::fs::write(version.with_file_name("despues.bin"), "x").unwrap();
        assert_eq!(s.ask("vuelve\t../fuera.zip"), ["no"]);
        let copy = copies::list(&copies)[0].0.clone();
        while s.ask(&format!("vuelve\t{copy}")) != ["bien"] {
            std::thread::sleep(Duration::from_millis(20));
        }
        while !s.ask("registro\t0").iter().any(|l| l.contains("ha vuelto a como estaba")) {
            std::thread::sleep(Duration::from_millis(20));
        }
        s.until("fase\tabierto");
        assert!(version.is_file() && !version.with_file_name("despues.bin").exists());
        assert_eq!(std::fs::read_to_string(s.folder.join("veces")).unwrap().lines().count(), 3);
        let log = s.off();
        assert!(log.contains("algo se ha roto") && log.contains("Srv: di"), "{log}");
    }

    #[test]
    fn it_closes_with_who_turned_it_on() {
        let mut s = Server::new("correa", Plan::default());
        let (folder, opens) = (s.folder.clone(), Opens { program: "sh".into(), args: vec![s.folder.join("mundo.sh").to_string_lossy().into_owned()] });
        let mut launcher = std::process::Command::new("sleep").arg("60").stdout(std::process::Stdio::piped()).spawn().unwrap();
        let leash = launcher.stdout.take().unwrap();
        s.thread = Some(std::thread::spawn(move || keep(&folder, false, Some(Box::new(leash)), opens)));
        s.until("fase\tabierto");
        launcher.kill().unwrap();
        launcher.wait().unwrap();
        assert_eq!(s.thread.take().unwrap().join().unwrap(), 0);
        let log = std::fs::read_to_string(s.folder.join(plan::LOGS).join("servidor.log")).unwrap();
        assert!(log.contains("Se ha cerrado el launcher") && log.contains("Servidor apagado"), "{log}");
        std::fs::remove_dir_all(&s.folder).unwrap();
    }

    #[test]
    fn it_rests_until_somebody_calls() {
        let mut s = Server::new("reposa", Plan::default());
        s.on(true);
        s.until("fase\treposo");
        assert!(!s.folder.join("veces").exists());
        let port = Plan::read(&s.folder).unwrap().port;
        // Con otros mods, a quien pregunta se le dicen los de ahora.
        let told = || pz_network::sign::mods(([127, 0, 0, 1], port).into(), Duration::from_secs(2));
        assert_eq!(told(), Some(Vec::new()));
        std::fs::create_dir_all(s.folder.join(plan::DATA).join("mods")).unwrap();
        std::fs::write(s.folder.join(plan::DATA).join("mods/default.txt"), "VERSION = 1,\nmods\n{\n    mod = \\uno,\n}\n").unwrap();
        assert_eq!(s.ask("relee"), ["bien"]);
        assert_eq!(told(), Some(vec!["uno".to_string()]));
        assert!(!s.folder.join("veces").exists());
        let calls = std::thread::spawn(move || pz_network::client::RakClient::connect_when_up(([127, 0, 0, 1], port).into(), b"", 1, &mut || false).is_err());
        s.until("fase\tabierto");
        assert!(calls.join().unwrap());
        assert_eq!(s.ask("reinicia"), ["bien"]);
        while std::fs::read_to_string(s.folder.join("veces")).unwrap().lines().count() < 2 {
            std::thread::sleep(Duration::from_millis(20));
        }
        s.off();
    }
}
