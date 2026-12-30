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
    ("low", "PC modesto", "Para equipos con años o sin tarjeta gráfica: fuera todo lo que pesa. La máxima fluidez, también con hordas."),
    ("smooth", "Fluido", "Para portátiles y gráficas sencillas: la fluidez va primero y el juego conserva su aspecto."),
    ("balanced", "Equilibrado", "Buen aspecto y buena fluidez. El que mejor le va a la mayoría."),
    ("quality", "Calidad", "Para una tarjeta gráfica dedicada: detalle alto en todo."),
    ("ultra", "Ultra", "Lo mejor que puede verse, para equipos potentes."),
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
}

impl Default for Ajustes {
    fn default() -> Self {
        Self { juego: None, minimizar: true, precargar: true }
    }
}

/// Qué se abre al jugar.
#[derive(Clone, Debug, PartialEq)]
pub enum Inicio {
    Menu,
    Cargar(String),
    /// El menú, abierto ya en ese modo ([`crate::partidas::MODOS`]).
    Modo(&'static str),
}

impl Ajustes {
    fn ruta() -> PathBuf {
        crate::rutas::launcher().join("ajustes.json")
    }

    /// Los guardados; un archivo roto o de otra versión no impide jugar.
    pub fn cargar() -> Self {
        std::fs::read(Self::ruta()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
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
