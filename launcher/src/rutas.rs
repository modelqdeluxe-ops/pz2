//! Las carpetas del launcher y las del juego.
use std::path::PathBuf;

/// Donde el launcher guarda lo suyo: ajustes, motor y registros. `CUARENTENA_CASA` la cambia (pruebas).
pub fn launcher() -> PathBuf {
    if let Some(p) = std::env::var_os("CUARENTENA_CASA") {
        return PathBuf::from(p);
    }
    let casa = crate::steam::casa();
    let (donde, nombre, antes) = if cfg!(windows) {
        (std::env::var_os("LOCALAPPDATA").map_or_else(|| casa.join("AppData/Local"), PathBuf::from), "MajesticZ", "Cuarentena")
    } else if cfg!(target_os = "macos") {
        (casa.join("Library/Application Support"), "MajesticZ", "Cuarentena")
    } else {
        (std::env::var_os("XDG_DATA_HOME").map_or_else(|| casa.join(".local/share"), PathBuf::from), "majestic-z", "cuarentena")
    };
    la_de_antes(donde.join(nombre), donde.join(antes))
}

/// Hasta la compilación 20 esto se llamaba Cuarentena: su carpeta pasa a la nueva, con los ajustes y todo. Si no se
/// puede mover (algo la tiene abierta), se sigue usando donde está.
fn la_de_antes(nueva: PathBuf, vieja: PathBuf) -> PathBuf {
    let se_queda = !nueva.exists() && vieja.is_dir() && std::fs::rename(&vieja, &nueva).is_err();
    // Otro hilo puede haberla movido a la vez.
    if se_queda && vieja.is_dir() {
        vieja
    } else {
        nueva
    }
}

/// Los datos del motor (partidas, opciones, mods): `~/Zomboid-rs`. La `~/Zomboid` del juego original no se toca nunca.
pub fn datos() -> PathBuf {
    std::env::var_os("CUARENTENA_DATOS").map_or_else(|| crate::steam::casa().join("Zomboid-rs"), PathBuf::from)
}

/// Escribe entero o nada: primero al lado y luego en su sitio.
pub fn escribir(ruta: &std::path::Path, contenido: &[u8]) -> std::io::Result<()> {
    if let Some(carpeta) = ruta.parent() {
        std::fs::create_dir_all(carpeta)?;
    }
    let aparte = ruta.with_extension("nuevo");
    std::fs::write(&aparte, contenido)?;
    std::fs::rename(&aparte, ruta)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_carpeta_de_antes_pasa_a_la_nueva_una_vez() {
        let base = crate::pruebas::carpeta("rutas");
        let (nueva, vieja) = (base.join("MajesticZ"), base.join("Cuarentena"));
        assert_eq!(la_de_antes(nueva.clone(), vieja.clone()), nueva);
        assert!(!nueva.exists());
        std::fs::create_dir(&vieja).unwrap();
        std::fs::write(vieja.join("ajustes.json"), "mios").unwrap();
        assert_eq!(la_de_antes(nueva.clone(), vieja.clone()), nueva);
        assert_eq!(std::fs::read_to_string(nueva.join("ajustes.json")).unwrap(), "mios");
        // Con las dos, manda la nueva y la otra no se toca.
        std::fs::create_dir(&vieja).unwrap();
        assert_eq!(la_de_antes(nueva.clone(), vieja.clone()), nueva);
        assert!(vieja.exists() && nueva.join("ajustes.json").exists());
    }
}
