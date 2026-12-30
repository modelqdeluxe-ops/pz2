//! What a server is: a folder with its world, what it was asked for and what
//! it keeps of itself. The launcher writes [`Plan`], and the server goes by it.
//!
//! The launcher has this very file among its own.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// The plan, in the server's folder.
pub const FILE: &str = "servidor.ini";
/// The rules of its world: an option of the sandbox in each line.
pub const RULES: &str = "reglas.ini";
/// Where who runs says how to talk to it, while it runs.
pub const CONTROL: &str = "control.txt";
/// All that can be asked of its world, as `--describe-server` leaves it.
pub const OFFERS: &str = "opciones.txt";
/// What the engine takes for the folder of a player: saves, mods, options.
pub const DATA: &str = "datos";
pub const COPIES: &str = "copias";
pub const LOGS: &str = "registros";
/// The databases of an open world, as they are in the copy that is made.
pub const APART: &str = "aparte";
/// Those who may come when only they may, those who may not, and those who
/// rule: a name in each line.
pub const ALLOWED: &str = "permitidos.txt";
pub const BANNED: &str = "vetados.txt";
pub const ADMINS: &str = "administradores.txt";

/// The port of a server when nobody says another: the original's.
pub const PORT: u16 = 16261;
/// The most who can play at once.
pub const MOST_PLAYERS: u32 = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// What its players see it is called.
    pub name: String,
    /// The save: the way to play, and its folder.
    pub mode: String,
    pub world: String,
    /// The maps, the first one over the others, with `;` between them.
    pub map: String,
    pub seed: String,
    pub port: u16,
    pub password: String,
    pub players: u32,
    /// Said to each one who comes.
    pub welcome: String,
    /// Only those of [`ALLOWED`].
    pub only_allowed: bool,
    /// Time goes on with nobody in it.
    pub goes_on_empty: bool,
    /// Minutes with nobody until the world is put away, to be opened again
    /// when somebody comes; 0 for never.
    pub rests_after: u32,
    /// Minutes between two saves.
    pub saves_every: u32,
    /// Hours between two copies, 0 for none, and how many are kept.
    pub copies_every: u32,
    pub copies_kept: u32,
    /// Ask the router to let the players in.
    pub router: bool,
    /// Runs again when the computer is turned on.
    pub with_computer: bool,
    /// The language its texts are in, as the game calls it.
    pub language: String,
    pub game_dir: PathBuf,
    /// Where the mods that were downloaded are.
    pub workshop: Vec<PathBuf>,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            name: "Mi servidor".into(),
            mode: "Apocalypse".into(),
            world: "servidor".into(),
            map: "Muldraugh, KY".into(),
            seed: String::new(),
            port: PORT,
            password: String::new(),
            players: 16,
            welcome: String::new(),
            only_allowed: false,
            goes_on_empty: false,
            rests_after: 10,
            saves_every: 10,
            copies_every: 24,
            copies_kept: 7,
            router: true,
            with_computer: false,
            language: "ES".into(),
            game_dir: PathBuf::new(),
            workshop: Vec::new(),
        }
    }
}

/// `key = value` in each line; `\n` and `\\` stand for what they say.
pub fn pairs(text: &str) -> impl Iterator<Item = (&str, String)> {
    let lines = text.lines().filter(|l| !l.trim_start().starts_with('#')).filter_map(|l| l.split_once('='));
    lines.map(|(key, value)| {
        let mut out = String::new();
        let mut letters = value.trim().chars();
        while let Some(c) = letters.next() {
            match c {
                '\\' => out.push(letters.next().map_or('\\', |c| if c == 'n' { '\n' } else { c })),
                c => out.push(c),
            }
        }
        (key.trim(), out)
    })
}

pub fn line(out: &mut String, key: &str, value: &str) {
    let value = value.trim().replace('\\', "\\\\").replace('\r', "").replace('\n', "\\n");
    let _ = writeln!(out, "{key} = {value}");
}

impl Plan {
    pub fn parse(text: &str) -> Self {
        let mut p = Self { workshop: Vec::new(), ..Self::default() };
        for (key, value) in pairs(text) {
            let yes = value == "si";
            let number = |usual: u32| value.parse().unwrap_or(usual);
            match key {
                "nombre" => p.name = value,
                "modo" => p.mode = value,
                "mundo" => p.world = value,
                "mapa" => p.map = value,
                "semilla" => p.seed = value,
                "puerto" => p.port = value.parse().ok().filter(|port| *port > 0).unwrap_or(PORT),
                "contrasena" => p.password = value,
                "jugadores" => p.players = number(p.players).clamp(1, MOST_PLAYERS),
                "bienvenida" => p.welcome = value,
                "solo_permitidos" => p.only_allowed = yes,
                "sigue_vacio" => p.goes_on_empty = yes,
                "descansa_tras" => p.rests_after = number(p.rests_after),
                "guarda_cada" => p.saves_every = number(p.saves_every).clamp(1, 240),
                "copia_cada" => p.copies_every = number(p.copies_every),
                "copias" => p.copies_kept = number(p.copies_kept).clamp(1, 100),
                "router" => p.router = yes,
                "con_el_ordenador" => p.with_computer = yes,
                "idioma" => p.language = value,
                "juego" => p.game_dir = value.into(),
                "taller" => p.workshop.push(value.into()),
                _ => {}
            }
        }
        p
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        let yes = |b: bool| if b { "si" } else { "no" }.to_string();
        let path = |p: &Path| p.to_string_lossy().into_owned();
        for (key, value) in [
            ("nombre", self.name.clone()),
            ("modo", self.mode.clone()),
            ("mundo", self.world.clone()),
            ("mapa", self.map.clone()),
            ("semilla", self.seed.clone()),
            ("puerto", self.port.to_string()),
            ("contrasena", self.password.clone()),
            ("jugadores", self.players.to_string()),
            ("bienvenida", self.welcome.clone()),
            ("solo_permitidos", yes(self.only_allowed)),
            ("sigue_vacio", yes(self.goes_on_empty)),
            ("descansa_tras", self.rests_after.to_string()),
            ("guarda_cada", self.saves_every.to_string()),
            ("copia_cada", self.copies_every.to_string()),
            ("copias", self.copies_kept.to_string()),
            ("router", yes(self.router)),
            ("con_el_ordenador", yes(self.with_computer)),
            ("idioma", self.language.clone()),
            ("juego", path(&self.game_dir)),
        ] {
            line(&mut out, key, &value);
        }
        self.workshop.iter().for_each(|w| line(&mut out, "taller", &path(w)));
        out
    }

    pub fn read(folder: &Path) -> std::io::Result<Self> {
        std::fs::read_to_string(folder.join(FILE)).map(|t| Self::parse(&t))
    }

    pub fn write(&self, folder: &Path) -> std::io::Result<()> {
        whole(&folder.join(FILE), self.text().as_bytes())
    }

    /// The save of its world.
    pub fn save_dir(&self, folder: &Path) -> PathBuf {
        folder.join(DATA).join("Saves").join(&self.mode).join(&self.world)
    }
}

/// Writes a file so that it is never seen half written.
pub fn whole(file: &Path, data: &[u8]) -> std::io::Result<()> {
    let new = file.with_extension("nuevo");
    std::fs::write(&new, data)?;
    std::fs::rename(&new, file)
}

/// The names in a list: one in each line.
pub fn names(file: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()
}

pub fn is_in(list: &[String], name: &str) -> bool {
    list.iter().any(|n| n.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_asked_comes_back() {
        let plan = Plan {
            name: "La casa = de Ana".into(),
            welcome: "Hola\nqué tal \\ bien".into(),
            password: "a#b".into(),
            seed: "-12".into(),
            router: false,
            game_dir: r"C:\Juegos\nuevo".into(),
            workshop: vec!["/uno".into(), "/dos".into()],
            ..Plan::default()
        };
        assert_eq!(Plan::parse(&plan.text()), plan);
        assert_eq!(Plan::parse("puerto = nada\njugadores = 900\n# nombre = x").players, MOST_PLAYERS);
    }
}
