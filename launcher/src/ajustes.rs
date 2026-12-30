//! Lo que elige el jugador, y los argumentos con los que arranca el motor.
use serde::{Deserialize, Serialize};
use crate::tarjeta::Tarjeta;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// El tope que sigue a la pantalla: tantas imágenes por segundo como enseña.
pub const PANTALLA: u32 = 1;
pub const TOPES: [u32; 8] = [PANTALLA, 30, 60, 120, 144, 165, 240, 0];
pub const TAMANOS: [(u32, u32); 5] = [(1280, 720), (1600, 900), (1920, 1080), (2560, 1440), (3840, 2160)];
/// El motor enseña como mucho cuatro imágenes por cada una que dibuja.
pub const IMAGENES_MAX: u32 = 4;
/// A qué tamaño se dibuja el mundo antes de ampliarlo, en tantos por ciento de la pantalla.
pub const RESOLUCIONES: [(u32, &str); 4] = [(100, "Máxima"), (83, "Alta"), (67, "Media"), (50, "Baja")];
/// Cuánto amplían DLSS o FSR, como lo llaman el motor y el jugador, de más nítido a más rápido.
pub const ESCALA: [(&str, &str); 6] = [
    ("off", "Apagado"),
    ("native", "Máxima calidad"),
    ("quality", "Calidad"),
    ("balanced", "Equilibrado"),
    ("performance", "Rendimiento"),
    ("ultra", "Ultra rendimiento"),
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ajustes {
    /// La carpeta del juego elegida a mano; sin ella se busca en Steam.
    pub juego: Option<PathBuf>,
    /// Generación de fotogramas: imágenes en pantalla por cada una dibujada (1 = apagada). Con 0
    /// decide el motor, que sabe qué tarjeta hay.
    pub imagenes: u32,
    /// Tamaño al que se dibuja el mundo, en tantos por ciento ([`RESOLUCIONES`]).
    pub resolucion: u32,
    /// Bajar de `resolucion` mientras la gráfica no llegue al límite de fotogramas.
    pub dinamica: bool,
    /// Dibujar el mundo más pequeño y ampliarlo ([`ESCALA`]) con DLSS o con FSR 3.1, según la
    /// tarjeta, en lugar de con `resolucion`.
    #[serde(alias = "dlss")]
    pub escala: String,
    /// Fotogramas dibujados por segundo como mucho ([`TOPES`]; 0 = sin límite).
    pub tope: u32,
    pub vsync: bool,
    pub ver_fps: bool,
    /// Ver los 360 grados alrededor del personaje, también lo que tiene detrás, en lugar del cono
    /// de visión del juego original.
    pub vista: bool,
    pub completa: bool,
    pub tamano: (u32, u32),
    /// Quitar el launcher de en medio mientras se juega.
    pub minimizar: bool,
    /// Precargar sin que se lo pidan, cuando cambian el juego, el motor o los mods.
    pub precargar: bool,
}

impl Default for Ajustes {
    fn default() -> Self {
        Self {
            juego: None,
            // Es experimental, como el escalado: lo enciende quien quiera probarlo.
            imagenes: 1,
            resolucion: 100,
            dinamica: true,
            escala: "off".into(),
            tope: PANTALLA,
            vsync: false,
            ver_fps: false,
            vista: false,
            completa: true,
            tamano: (1600, 900),
            minimizar: true,
            precargar: true,
        }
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
        std::fs::read(Self::ruta())
            .ok()
            .and_then(|b| serde_json::from_slice::<Self>(&b).ok())
            .unwrap_or_default()
            .en_orden()
    }

    pub fn guardar(&self) -> std::io::Result<()> {
        crate::rutas::escribir(&Self::ruta(), &serde_json::to_vec_pretty(self).expect("ajustes"))
    }

    /// Solo valores que el motor acepta.
    fn en_orden(mut self) -> Self {
        self.imagenes = self.imagenes.min(IMAGENES_MAX);
        if !RESOLUCIONES.iter().any(|(n, _)| *n == self.resolucion) {
            self.resolucion = 100;
        }
        if !ESCALA.iter().any(|(n, _)| *n == self.escala) {
            self.escala = "off".into();
        }
        if !TOPES.contains(&self.tope) {
            self.tope = PANTALLA;
        }
        if !TAMANOS.contains(&self.tamano) {
            self.tamano = (1600, 900);
        }
        self
    }

    /// Si el mundo lo amplía DLSS o FSR.
    pub fn ampliada(&self, tarjeta: Option<&Tarjeta>) -> bool {
        self.escala != "off" && tarjeta.is_none_or(|t| t.dlss || t.fsr)
    }

    /// Los del motor en esa tarjeta. Sin saber cuál es se pide lo elegido: el motor tampoco le da lo que no es suyo.
    pub fn argumentos(&self, juego: &Path, datos: &Path, inicio: &Inicio, tarjeta: Option<&Tarjeta>) -> Vec<OsString> {
        let mut a: Vec<OsString> = vec!["--game-dir".into(), juego.into(), "--cache-dir".into(), datos.into()];
        let mut par = |nombre: &str, valor: String| a.extend([OsString::from(nombre), valor.into()]);
        let imagenes = self.imagenes.min(tarjeta.map_or(IMAGENES_MAX, |t| t.imagenes));
        par("--frame-gen", if imagenes == 0 { "auto".into() } else { imagenes.to_string() });
        par("--world-scale", self.resolucion.to_string());
        par("--dynamic-scale", if self.dinamica { "on" } else { "off" }.into());
        if self.ampliada(tarjeta) {
            par(if tarjeta.is_none_or(|t| t.dlss) { "--dlss" } else { "--fsr" }, self.escala.clone());
        }
        par("--max-fps", if self.tope == PANTALLA { "monitor".into() } else { self.tope.to_string() });
        par("--vsync", if self.vsync { "on" } else { "off" }.into());
        par("--view", if self.vista { "all" } else { "cone" }.into());
        if !self.completa {
            par("--size", format!("{}x{}", self.tamano.0, self.tamano.1));
        }
        match inicio {
            Inicio::Menu => {}
            Inicio::Cargar(clave) => par("--load-game", clave.clone()),
            Inicio::Modo(modo) => par("--choose-mode", modo.to_string()),
        }
        if self.completa {
            a.push("--fullscreen".into());
        }
        if self.ver_fps {
            a.push("--show-fps".into());
        }
        a
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texto(a: &Ajustes, i: &Inicio) -> String {
        let v = a.argumentos(Path::new("/juego"), Path::new("/datos"), i, None);
        v.iter().map(|x| x.to_str().unwrap()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn los_argumentos_son_los_del_motor() {
        let mut a = Ajustes::default();
        assert_eq!(
            texto(&a, &Inicio::Menu),
            "--game-dir /juego --cache-dir /datos --frame-gen 1 --world-scale 100 --dynamic-scale on --max-fps monitor --vsync off --view cone --fullscreen"
        );
        a = Ajustes { completa: false, ver_fps: true, vsync: true, vista: true, tope: 0, imagenes: 0, resolucion: 67, dinamica: false, escala: "quality".into(), ..a };
        assert_eq!(
            texto(&a, &Inicio::Cargar("Sandbox/Casa".into())),
            "--game-dir /juego --cache-dir /datos --frame-gen auto --world-scale 67 --dynamic-scale off --dlss quality --max-fps 0 --vsync on --view all --size 1600x900 --load-game Sandbox/Casa --show-fps"
        );
        assert!(texto(&a, &Inicio::Modo("Sandbox")).contains(" --choose-mode Sandbox --show-fps"));
    }

    #[test]
    fn a_cada_tarjeta_solo_lo_suyo() {
        let a = Ajustes { imagenes: 4, escala: "balanced".into(), ..Default::default() };
        let en = |t: Tarjeta| {
            let v = a.argumentos(Path::new("j"), Path::new("d"), &Inicio::Menu, Some(&t));
            let tras = |n: &str| v.iter().position(|x| x == n).map(|i| v[i + 1].to_str().unwrap().to_string());
            (tras("--frame-gen").unwrap(), tras("--dlss"), tras("--fsr"))
        };
        let si = Some("balanced".to_string());
        assert_eq!(en(Tarjeta { rtx: 50, dlss: true, fsr: true, imagenes: 4, ..Default::default() }), ("4".into(), si.clone(), None));
        assert_eq!(en(Tarjeta { rtx: 40, dlss: true, fsr: true, imagenes: 2, ..Default::default() }), ("2".into(), si.clone(), None));
        assert_eq!(en(Tarjeta { fsr: true, imagenes: 2, ..Default::default() }), ("2".into(), None, si));
        assert_eq!(en(Tarjeta { imagenes: 1, ..Default::default() }), ("1".into(), None, None));
    }

    #[test]
    fn un_archivo_roto_o_raro_no_impide_jugar() {
        let raro: Ajustes = serde_json::from_str(r#"{"imagenes": 99, "resolucion": 3, "dlss": "mucho", "tope": 7, "limite": 60, "tamano": [1, 1], "otro": true}"#).unwrap();
        let bien = raro.en_orden();
        assert_eq!((bien.imagenes, bien.resolucion, bien.tope, bien.tamano), (4, 100, PANTALLA, (1600, 900)));
        assert_eq!(bien.escala, "off");
        // De antes de que hubiera FSR.
        let antes: Ajustes = serde_json::from_str(r#"{"dlss": "quality"}"#).unwrap();
        assert_eq!(antes.en_orden().escala, "quality");
        // De una versión sin resolución dinámica ni vista completa.
        assert!(bien.dinamica && !bien.vista);
    }
}
