//! Las partidas guardadas: `<datos>/Saves/<modo>/<nombre>`, la última jugada primero.
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Una manera de jugar de las del juego.
#[derive(Clone, Copy)]
pub struct Modo {
    /// Cómo la llaman el juego y el motor.
    pub clave: &'static str,
    pub nombre: &'static str,
    pub dice: &'static str,
}

pub const MODOS: [Modo; 6] = [
    Modo { clave: "Apocalypse", nombre: "Apocalipsis", dice: "La experiencia auténtica. Ve despacio, no hagas ruido y cúbrete la espalda." },
    Modo { clave: "Outbreak", nombre: "Brote", dice: "Más botín y todo más rápido, igual de mortal. Para partidas cortas." },
    Modo { clave: "Rising", nombre: "Alzamiento", dice: "Menos zombis y más calma para levantar el refugio de tus sueños." },
    Modo { clave: "Extinction", nombre: "Extinción", dice: "Todo te quiere muerto, y ya. Solo para veteranos." },
    Modo { clave: "Sandbox", nombre: "Mundo abierto", dice: "Tus reglas: zombis, botín, clima, coches, animales… cámbialo todo." },
    Modo { clave: "Challenges", nombre: "Desafíos", dice: "Situaciones límite. A ver cuánto aguantas." },
];

impl Modo {
    /// Su dibujo, en la copia del juego del jugador.
    pub fn dibujo(&self, juego: &Path) -> PathBuf {
        juego.join("media/ui/playstyleIcons").join(self.clave).with_extension("png")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Partida {
    pub modo: String,
    pub nombre: String,
    pub carpeta: PathBuf,
    pub jugada: SystemTime,
    /// La captura que guarda el juego al salir (`thumb.png`).
    pub foto: Option<PathBuf>,
}

impl Partida {
    /// Lo que espera el motor en `--load-game`.
    pub fn clave(&self) -> String {
        format!("{}/{}", self.modo, self.nombre)
    }

    /// Su modo, como lo llama el jugador.
    pub fn como(&self) -> &str {
        MODOS.iter().find(|m| m.clave == self.modo).map_or(&self.modo, |m| m.nombre)
    }
}

fn carpetas(de: &Path) -> Vec<PathBuf> {
    let Ok(entradas) = std::fs::read_dir(de) else { return Vec::new() };
    entradas.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()
}

fn nombre(p: &Path) -> Option<String> {
    p.file_name()?.to_str().map(str::to_string)
}

/// Si es la copia que deja el motor del mundo de otro, al entrar en su servidor («… de otro 1a2b3c4d»). Se vuelve a él desde
/// «Servidor», no como a una partida propia.
fn de_otro(nombre: &str) -> bool {
    let nombre = nombre.replace('_', " ");
    nombre.rsplit_once(" de otro ").is_some_and(|(_, marca)| marca.len() == 8 && marca.bytes().all(|c| c.is_ascii_hexdigit()))
}

pub fn listar(datos: &Path) -> Vec<Partida> {
    let mut lista = Vec::new();
    for modo in carpetas(&datos.join("Saves")) {
        for carpeta in carpetas(&modo) {
            // La versión del mapa la escribe el juego al crear la partida; la hora del mundo, cada
            // vez que guarda. Sin ninguna, la carpeta no es una partida que se pueda cargar.
            let cuando = |f: &str| std::fs::metadata(carpeta.join(f)).and_then(|m| m.modified()).ok();
            let Some(jugada) = cuando("map_t.bin").max(cuando("map_ver.bin")) else { continue };
            let (Some(m), Some(n)) = (nombre(&modo), nombre(&carpeta)) else { continue };
            if de_otro(&n) {
                continue;
            }
            let foto = carpeta.join("thumb.png");
            lista.push(Partida {
                modo: m,
                nombre: n,
                jugada,
                foto: foto.is_file().then_some(foto),
                carpeta,
            });
        }
    }
    lista.sort_by(|a, b| b.jugada.cmp(&a.jugada).then_with(|| a.clave().cmp(&b.clave())));
    lista
}

/// «hace 3 h», «ayer», «hace 12 días».
pub fn hace(cuando: SystemTime, ahora: SystemTime) -> String {
    let min = ahora.duration_since(cuando).map_or(0, |d| d.as_secs() / 60);
    match min {
        0..=1 => "ahora mismo".into(),
        2..=59 => format!("hace {min} min"),
        60..=1439 => format!("hace {} h", min / 60),
        1440..=2879 => "ayer".into(),
        _ => format!("hace {} días", min / 1440),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn lista_las_partidas_por_la_ultima_jugada() {
        let datos = crate::pruebas::carpeta("partidas");
        let crear = |ruta: &str, segundos: u64| {
            let c = datos.join("Saves").join(ruta);
            std::fs::create_dir_all(&c).unwrap();
            let f = std::fs::File::create(c.join("map_t.bin")).unwrap();
            f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(segundos)).unwrap();
        };
        crear("Sandbox/Vieja", 1_000);
        crear("Survival/Nueva", 9_000);
        crear("Apocalypse/Los_Naufragos_de_otro_dc30b16a", 9_500);
        assert!(!de_otro("La casa de otro") && !de_otro("La_casa_de_otro_vecino"));
        std::fs::create_dir_all(datos.join("Saves/Sandbox/a medias")).unwrap();
        std::fs::write(datos.join("Saves/Survival/Nueva/thumb.png"), b"x").unwrap();
        let lista = listar(&datos);
        assert_eq!(lista.iter().map(Partida::clave).collect::<Vec<_>>(), ["Survival/Nueva", "Sandbox/Vieja"]);
        assert!(lista[0].foto.is_some() && lista[1].foto.is_none());
        assert_eq!(lista[1].como(), "Mundo abierto");
        // Uno de otra versión, o de un mod, se dice como se llame.
        assert_eq!(lista[0].como(), "Survival");
        assert!(listar(&datos.join("no existe")).is_empty());
    }

    #[test]
    fn dice_cuando_se_jugo() {
        let t = |min: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(min * 60);
        assert_eq!(hace(t(100), t(100)), "ahora mismo");
        assert_eq!(hace(t(0), t(45)), "hace 45 min");
        assert_eq!(hace(t(0), t(300)), "hace 5 h");
        assert_eq!(hace(t(0), t(1500)), "ayer");
        assert_eq!(hace(t(0), t(1440 * 12)), "hace 12 días");
        // Un reloj cambiado no rompe nada.
        assert_eq!(hace(t(500), t(0)), "ahora mismo");
    }
}
