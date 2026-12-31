//! Lo que elige el jugador. Lo que es del motor (perfil, fluidez, pantalla) va en un archivo que también lee y escribe el
//! menú del juego ([`crate::majestic`]): lo que se cambia en un sitio aparece en el otro. Aquí queda lo del launcher.
use crate::majestic;
use crate::tarjeta::Tarjeta;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// El motor enseña como mucho cuatro imágenes por cada una que dibuja.
pub const IMAGENES_MAX: u32 = 4;

/// Los perfiles, con su nombre y para quién es cada uno.
pub const PERFILES: [(&str, &str, &str); 5] = [
    ("low", "PC modesto", "Para equipos con años o sin tarjeta gráfica. Quita las sombras, simplifica el agua, la niebla y la ropa, y baja la nitidez del mundo."),
    ("smooth", "Fluido", "Para portátiles y gráficas sencillas. Deja las sombras cercanas y aligera el agua, la niebla y la ropa. El juego conserva su aspecto."),
    ("balanced", "Equilibrado", "Todas las sombras, el mundo con toda su nitidez y texturas normales. El que mejor le va a la mayoría."),
    ("quality", "Calidad", "Para una tarjeta gráfica dedicada: agua, charcos, viento y texturas con mucho más detalle."),
    ("ultra", "Ultra", "Lo mejor que puede verse, con todo al máximo. Para equipos potentes."),
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ajustes {
    /// La carpeta del juego elegida a mano; sin ella se busca en Steam.
    pub juego: Option<PathBuf>,
    /// Quitar el launcher de en medio mientras se juega.
    pub minimizar: bool,
    /// Precargar sin que se lo pidan, cuando cambian el juego, el motor o los mods.
    pub precargar: bool,
    /// Ya se miró si el límite de 60 lo puso un perfil y no el jugador: hasta la 21 «PC modesto» lo ponía.
    pub fps_mirados: bool,
}

impl Default for Ajustes {
    fn default() -> Self {
        Self { juego: None, minimizar: true, precargar: true, fps_mirados: false }
    }
}

/// Qué se abre al jugar.
#[derive(Clone, Debug, PartialEq)]
pub enum Inicio {
    Menu,
    Cargar(String),
    /// El menú, abierto ya en ese modo ([`crate::partidas::MODOS`]).
    Modo(&'static str),
    /// Dentro de un servidor, de este equipo o de un amigo.
    Servidor(Entrada),
}

/// Lo que hace falta para entrar en un servidor.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entrada {
    pub direccion: String,
    pub contrasena: String,
    /// Cómo se llama allí el jugador; vacío, como el juego quiera.
    pub nombre: String,
    /// Los mods con los que se juega en él, si se saben: el juego se carga ya con ellos.
    pub mods: Option<Vec<String>>,
}

impl Entrada {
    /// Donde se le dejan al motor.
    pub fn lista_de_mods() -> PathBuf {
        crate::rutas::launcher().join("entrar")
    }
}

impl Ajustes {
    fn ruta() -> PathBuf {
        crate::rutas::launcher().join("ajustes.json")
    }

    /// Los guardados; un archivo roto o de otra versión no impide jugar.
    pub fn cargar() -> Self {
        std::fs::read(Self::ruta()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Quita el límite que ponía «PC modesto»: ningún perfil manda ya en la fluidez. Solo la primera vez, que después
    /// un 60 es del jugador.
    pub fn mirar_fps(&mut self) {
        if std::mem::replace(&mut self.fps_mirados, true) {
            return;
        }
        if majestic::get("profile") == Some("low") && majestic::get("max_fps") == Some("60") {
            majestic::set("max_fps", "screen");
            majestic::save();
        }
        let _ = self.guardar();
    }

    pub fn guardar(&self) -> std::io::Result<()> {
        crate::rutas::escribir(&Self::ruta(), &serde_json::to_vec_pretty(self).expect("ajustes"))
    }
}

/// Los del motor: dónde está todo y qué abrir. Cómo se ve lo lee él ([`majestic::FILE`]).
pub fn argumentos(juego: &Path, datos: &Path, inicio: &Inicio) -> Vec<OsString> {
    let mut a: Vec<OsString> = vec!["--game-dir".into(), juego.into(), "--cache-dir".into(), datos.into()];
    match inicio {
        Inicio::Menu => {}
        Inicio::Cargar(clave) => a.extend(["--load-game".into(), clave.into()]),
        Inicio::Modo(modo) => a.extend(["--choose-mode".into(), modo.into()]),
        Inicio::Servidor(e) => {
            a.extend(["--join".into(), (&e.direccion).into()]);
            for (que, valor) in [("--password", &e.contrasena), ("--name", &e.nombre)] {
                if !valor.is_empty() {
                    a.extend([que.into(), valor.into()]);
                }
            }
            if e.mods.is_some() {
                a.extend(["--mods".into(), Entrada::lista_de_mods().join("mods.txt").into()]);
            }
        }
    }
    a
}

/// Todo como dice ese perfil. Las opciones que son del juego las pone el motor la próxima vez que se abra.
pub fn elegir_perfil(perfil: &str) {
    for (clave, valor) in majestic::of_profile(perfil) {
        majestic::set(clave, valor);
    }
    majestic::set("profile", perfil);
    majestic::set("pending", perfil);
    majestic::save();
}

/// Un ajuste suelto: si el perfil decía otra cosa, ya es uno a medida.
pub fn elegir(clave: &str, valor: &str) {
    majestic::set(clave, valor);
    let perfil = majestic::get("profile").unwrap_or_default();
    if majestic::of_profile(perfil).iter().any(|(c, v)| *c == clave && *v != valor) {
        majestic::set("profile", "custom");
    }
    majestic::save();
}

/// El perfil para esa tarjeta.
pub fn recomendado(t: &Tarjeta) -> &'static str {
    match t {
        // Las que no pueden ni con FSR son las de hace más de diez años.
        t if !t.fsr => "low",
        t if !t.dedicada => "smooth",
        t if t.rtx >= 40 => "quality",
        _ => "balanced",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_argumentos_son_los_del_motor() {
        let texto = |i: &Inicio| {
            let v = argumentos(Path::new("/juego"), Path::new("/datos"), i);
            v.iter().map(|x| x.to_str().unwrap()).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(texto(&Inicio::Menu), "--game-dir /juego --cache-dir /datos");
        assert_eq!(texto(&Inicio::Cargar("Sandbox/Casa".into())), "--game-dir /juego --cache-dir /datos --load-game Sandbox/Casa");
        assert_eq!(texto(&Inicio::Modo("Sandbox")), "--game-dir /juego --cache-dir /datos --choose-mode Sandbox");
        let mut e = Entrada { direccion: "10.0.0.2:16261".into(), ..Entrada::default() };
        assert_eq!(texto(&Inicio::Servidor(e.clone())), "--game-dir /juego --cache-dir /datos --join 10.0.0.2:16261");
        (e.contrasena, e.nombre, e.mods) = ("clave".into(), "Ana".into(), Some(Vec::new()));
        let largo = texto(&Inicio::Servidor(e));
        assert!(largo.contains("--join 10.0.0.2:16261 --password clave --name Ana --mods ") && largo.ends_with("mods.txt"), "{largo}");
    }

    #[test]
    fn el_motor_lee_lo_que_se_elige() {
        let base = crate::pruebas::carpeta("perfil");
        majestic::open(&base);
        assert!(!majestic::chosen(&base));
        for (perfil, ..) in PERFILES {
            assert!(!majestic::of_profile(perfil).is_empty(), "{perfil}");
        }
        elegir_perfil("low");
        // Igual que en el perfil: sigue siendo ese.
        elegir("shadows", "off");
        elegir("vsync", "on");
        assert_eq!(majestic::get("profile"), Some("low"));
        elegir("shadows", "all");
        majestic::open(&base);
        assert!(majestic::chosen(&base));
        let ahora = ["profile", "pending", "shadows", "world_scale", "vsync"].map(|c| majestic::get(c).unwrap());
        assert_eq!(ahora, ["custom", "low", "all", "67", "on"]);
        // La fluidez es cosa del jugador: ningún perfil la toca.
        elegir("max_fps", "240");
        for (perfil, ..) in PERFILES {
            elegir_perfil(perfil);
            assert_eq!((majestic::get("profile"), majestic::get("max_fps")), (Some(perfil), Some("240")));
        }
        // El 60 que dejó «PC modesto» se quita una vez, y el que elige el jugador se queda.
        elegir_perfil("low");
        elegir("max_fps", "60");
        let mut a = Ajustes { fps_mirados: true, ..Ajustes::default() };
        a.mirar_fps();
        assert_eq!(majestic::get("max_fps"), Some("60"));
        a.fps_mirados = false;
        a.mirar_fps();
        assert_eq!((majestic::get("max_fps"), a.fps_mirados), (Some("screen"), true));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_cada_tarjeta_su_perfil() {
        let t = |rtx, fsr, dedicada| recomendado(&Tarjeta { rtx, fsr, dedicada, ..Default::default() });
        assert_eq!(t(0, false, false), "low");
        assert_eq!(t(0, true, false), "smooth");
        assert_eq!(t(0, true, true), "balanced");
        assert_eq!(t(40, true, true), "quality");
    }

    #[test]
    fn un_archivo_de_otra_version_no_impide_jugar() {
        let otro: Ajustes = serde_json::from_str(r#"{"imagenes": 99, "dlss": "mucho", "tamano": [1, 1], "precargar": false}"#).unwrap();
        assert_eq!(otro, Ajustes { precargar: false, ..Default::default() });
    }
}
