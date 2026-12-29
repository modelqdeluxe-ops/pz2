//! La precarga: dejar hecho, antes de jugar, lo que el juego hace cada vez que abre. La hace el motor (`--prepare`), sin
//! ventana; aquí se arranca, se sigue y se recuerda para qué juego, qué motor y qué mods se hizo.
use crate::{motor, mods, rutas};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Debug, PartialEq)]
pub enum Avance {
    /// De 0 a 1.
    Parte(f32),
    Fin(Result<(), String>),
}

pub struct EnMarcha {
    pub avances: Receiver<Avance>,
    hijo: Arc<Mutex<Hijo>>,
}

enum Hijo {
    PorNacer,
    Vivo(Child),
    Parado,
}

fn abre(h: &Mutex<Hijo>) -> MutexGuard<'_, Hijo> {
    h.lock().unwrap_or_else(|e| e.into_inner())
}

fn ruta() -> PathBuf {
    rutas::launcher().join("precarga.txt")
}

/// De qué depende lo precargado: si cambia el motor, el juego o los mods encendidos, hay que volver a hacerlo.
pub fn de_que_depende(juego: &Path, build: Option<&str>, activos: &[String]) -> String {
    format!("{}\n{}\n{}\n{}\n", motor::huella_esperada(), juego.display(), build.unwrap_or("-"), activos.join(";"))
}

/// Está hecha para eso mismo, y lo que dejó sigue ahí.
pub fn hecha(depende: &str) -> bool {
    std::fs::read_to_string(ruta()).is_ok_and(|h| h == depende) && rutas::datos().join("arranque/juntos.idx").is_file()
}

pub fn empezar(juego: PathBuf, depende: String) -> EnMarcha {
    let (a, avances) = channel();
    let hijo = Arc::new(Mutex::new(Hijo::PorNacer));
    let suyo = hijo.clone();
    std::thread::spawn(move || {
        let b = a.clone();
        let fin = motor::preparar().and_then(|m| hacer(&m, &juego, &suyo, |p| {
            let _ = b.send(Avance::Parte(p));
        }));
        if fin.is_ok() {
            let _ = rutas::escribir(&ruta(), depende.as_bytes());
        }
        let _ = a.send(Avance::Fin(fin));
    });
    EnMarcha { avances, hijo }
}

fn hacer(motor: &Path, juego: &Path, hijo: &Mutex<Hijo>, parte: impl Fn(f32)) -> Result<(), String> {
    let datos = rutas::datos();
    std::fs::create_dir_all(&datos).map_err(|e| format!("No se pudo crear {}: {e}", datos.display()))?;
    let mut orden = Command::new(motor);
    orden
        .arg("--prepare")
        .arg("--game-dir")
        .arg(juego)
        .arg("--cache-dir")
        .arg(&datos)
        .args(mods::taller::carpetas().into_iter().flat_map(|c| ["--workshop".into(), c.into_os_string()]))
        .current_dir(juego)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Sin ventana, y cediendo el paso a lo que se esté haciendo mientras tanto.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        orden.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
    }
    let (salida, errores) = {
        // Con el cerrojo echado: quien la pare ahora espera a que haya algo que parar.
        let mut h = abre(hijo);
        if matches!(*h, Hijo::Parado) {
            return Err(PARADA.into());
        }
        let mut nuevo = orden.spawn().map_err(|e| format!("No se pudo abrir el motor: {e}"))?;
        let tubos = (nuevo.stdout.take().expect("stdout"), nuevo.stderr.take().expect("stderr"));
        *h = Hijo::Vivo(nuevo);
        tubos
    };
    // Lo último que diga por el otro lado es el porqué, si acaba mal.
    let porque = std::thread::spawn(move || {
        let mut todo = Vec::new();
        let _ = BufReader::new(errores).read_to_end(&mut todo);
        String::from_utf8_lossy(&todo).lines().rev().find(|l| !l.trim().is_empty()).map(str::to_string)
    });
    for linea in BufReader::new(salida).split(b'\n').map_while(Result::ok) {
        let linea = String::from_utf8_lossy(&linea);
        if let Some(n) = linea.strip_prefix("PRECARGA ").and_then(|n| n.trim().parse::<f32>().ok()) {
            parte(n / 100.);
        }
    }
    let porque = porque.join().ok().flatten();
    let vivo = std::mem::replace(&mut *abre(hijo), Hijo::Parado);
    let Hijo::Vivo(mut vivo) = vivo else { return Err(PARADA.into()) };
    match vivo.wait() {
        Ok(e) if e.success() => Ok(()),
        _ => Err(format!("No se pudo precargar: {}", porque.unwrap_or_else(|| "el motor se cerró antes de tiempo".into()))),
    }
}

/// Lo que dice al acabar una que se ha parado: no es un fallo que contar.
pub const PARADA: &str = "parada";

impl EnMarcha {
    /// La para, y espera a que suelte los archivos: lo que ya tenía guardado, se queda.
    pub fn parar(&self) {
        if let Hijo::Vivo(mut h) = std::mem::replace(&mut *abre(&self.hijo), Hijo::Parado) {
            let _ = h.kill();
            let _ = h.wait();
        }
    }
}

impl Drop for EnMarcha {
    fn drop(&mut self) {
        self.parar();
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn falso(base: &Path, que_hace: &str) -> PathBuf {
        let m = base.join("falso.sh");
        std::fs::write(&m, format!("#!/bin/sh\n{que_hace}\n")).unwrap();
        std::fs::set_permissions(&m, std::fs::Permissions::from_mode(0o755)).unwrap();
        m
    }

    #[test]
    fn sigue_al_motor_y_dice_como_acaba() {
        let base = crate::pruebas::carpeta("precarga");
        let _casa = crate::pruebas::casa(&base);
        let partes = Mutex::new(Vec::new());
        let corre = |que: &str| {
            partes.lock().unwrap().clear();
            hacer(&falso(&base, que), &base, &Mutex::new(Hijo::PorNacer), |p| partes.lock().unwrap().push(p))
        };
        assert_eq!(corre("echo otra cosa; echo PRECARGA 20; echo PRECARGA 100"), Ok(()));
        assert_eq!(*partes.lock().unwrap(), [0.2, 1.0]);
        assert_eq!(corre("echo falta media >&2; exit 1"), Err("No se pudo precargar: falta media".into()));
        assert!(corre("echo \"$@\" | grep -q -- '--prepare --game-dir' && exit 0; exit 1").is_ok());
        // Una parada no llega a arrancar.
        assert_eq!(hacer(&falso(&base, "exit 0"), &base, &Mutex::new(Hijo::Parado), |_| ()), Err(PARADA.into()));
    }

    #[test]
    fn vale_para_lo_que_se_hizo_y_mientras_siga_ahi() {
        let base = crate::pruebas::carpeta("precarga-hecha");
        let _casa = crate::pruebas::casa(&base);
        let uno = de_que_depende(&base, Some("1"), &["a".into()]);
        assert!(!hecha(&uno));
        rutas::escribir(&ruta(), uno.as_bytes()).unwrap();
        assert!(!hecha(&uno));
        rutas::escribir(&rutas::datos().join("arranque/juntos.idx"), b"x").unwrap();
        assert!(hecha(&uno));
        assert!(!hecha(&de_que_depende(&base, Some("2"), &["a".into()])));
        assert!(!hecha(&de_que_depende(&base, Some("1"), &[])));
    }
}
