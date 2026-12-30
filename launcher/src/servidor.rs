//! Los servidores de este equipo: cada uno en su carpeta, con su mundo, sus reglas y sus copias. Los tiene encendidos el
//! propio motor, que sigue aunque se cierren el juego y el launcher; aquí se crean, se encienden y se les habla.
#[allow(dead_code)]
#[path = "../../crates/pz-keeper/src/control.rs"]
pub mod control;
pub mod mirada;
pub mod ofertas;
#[allow(dead_code)]
#[path = "../../crates/pz-keeper/src/plan.rs"]
pub mod plan;

use crate::{motor, rutas};
use plan::Plan;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Mientras se prepara, un servidor vive aquí: si no se termina de crear, no queda nada suyo en la lista.
const A_MEDIAS: &str = ".nuevo";
/// Con qué motor se encendió la última vez.
const MOTOR: &str = "motor.txt";

pub fn carpetas() -> PathBuf {
    rutas::launcher().join("servidores")
}

#[derive(Clone)]
pub struct Suyo {
    pub carpeta: PathBuf,
    pub plan: Plan,
}

impl Suyo {
    /// Lo que el motor toma por la carpeta del jugador: sus mods, sus opciones.
    pub fn datos(&self) -> PathBuf {
        self.carpeta.join(plan::DATA)
    }

    pub fn guardar(&self) -> std::io::Result<()> {
        self.plan.write(&self.carpeta)
    }

    /// Su mundo ya existe: el mapa y la manera de jugar no se cambian más.
    pub fn empezado(&self) -> bool {
        self.plan.save_dir(&self.carpeta).join("map_ver.bin").exists()
    }
}

/// Los que hay, por su nombre.
pub fn listar() -> Vec<Suyo> {
    let dentro = std::fs::read_dir(carpetas()).into_iter().flatten().flatten().map(|e| e.path());
    let mut todos: Vec<Suyo> = dentro
        .filter(|c| !c.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
        .filter_map(|c| Some(Suyo { plan: Plan::read(&c).ok()?, carpeta: c }))
        .collect();
    todos.sort_by_key(|s| (s.plan.name.to_lowercase(), s.carpeta.clone()));
    todos
}

/// Uno nuevo, a medias: lo que el jugador va eligiendo se guarda en él.
pub fn a_medias(plan: Plan) -> std::io::Result<Suyo> {
    let carpeta = carpetas().join(A_MEDIAS);
    if carpeta.exists() {
        std::fs::remove_dir_all(&carpeta)?;
    }
    std::fs::create_dir_all(carpeta.join(plan::DATA))?;
    let nuevo = Suyo { carpeta, plan };
    nuevo.guardar()?;
    Ok(nuevo)
}

/// El de a medias pasa a ser uno de verdad.
pub fn terminar(mut nuevo: Suyo) -> std::io::Result<Suyo> {
    nuevo.guardar()?;
    let base = nombre_de_carpeta(&nuevo.plan.name);
    let libre = (1..)
        .map(|n| carpetas().join(if n == 1 { base.clone() } else { format!("{base}-{n}") }))
        .find(|c| !c.exists())
        .expect("siempre hay un número libre");
    std::fs::rename(&nuevo.carpeta, &libre)?;
    nuevo.carpeta = libre;
    Ok(nuevo)
}

/// Letras y números, que valen en cualquier disco.
fn nombre_de_carpeta(nombre: &str) -> String {
    let limpio: String = nombre.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let limpio: Vec<&str> = limpio.split('-').filter(|p| !p.is_empty()).collect();
    let corto: String = limpio.join("-").chars().take(32).collect();
    if corto.is_empty() {
        "servidor".into()
    } else {
        corto
    }
}

/// Las reglas que se han tocado: las demás son las de su manera de jugar.
pub fn reglas(carpeta: &Path) -> BTreeMap<String, String> {
    let texto = std::fs::read_to_string(carpeta.join(plan::RULES)).unwrap_or_default();
    plan::pairs(&texto).map(|(clave, valor)| (clave.to_string(), valor)).collect()
}

pub fn guardar_reglas(carpeta: &Path, reglas: &BTreeMap<String, String>) -> std::io::Result<()> {
    let mut texto = String::new();
    reglas.iter().for_each(|(clave, valor)| plan::line(&mut texto, clave, valor));
    plan::whole(&carpeta.join(plan::RULES), texto.as_bytes())
}

/// Una de sus listas de nombres.
pub fn guardar_nombres(archivo: &Path, nombres: &[String]) -> std::io::Result<()> {
    plan::whole(archivo, nombres.iter().map(|n| format!("{n}\n")).collect::<String>().as_bytes())
}

pub fn encendido(carpeta: &Path) -> bool {
    control::ask(carpeta, "estado").is_ok()
}

/// El motor con el que corre ya no es el de este launcher.
pub fn motor_de_antes(carpeta: &Path) -> bool {
    let suyo = std::fs::read_to_string(carpeta.join(MOTOR)).unwrap_or_default();
    !suyo.is_empty() && !motor::huella_esperada().is_empty() && suyo != motor::huella_esperada()
}

/// Tras actualizar el motor, los que siguen encendidos con el de antes y sin nadie dentro se encienden con el nuevo. A los
/// que tienen gente no se los toca.
pub fn poner_al_dia() {
    for s in listar().into_iter().filter(|s| motor_de_antes(&s.carpeta)) {
        let Ok(estado) = control::ask(&s.carpeta, "estado") else { continue };
        if mirada::Estado::leer(&estado).jugadores.is_empty() {
            let _ = cambiar_de_motor(&s);
        }
    }
}

/// Lo apaga, espera a que acabe de guardar y lo enciende con el motor de ahora.
pub fn cambiar_de_motor(s: &Suyo) -> Result<(), String> {
    let _ = control::ask(&s.carpeta, "apaga");
    // Un mundo grande tarda en guardarse.
    for _ in 0..600 {
        if !encendido(&s.carpeta) {
            return encender(s);
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    Err("El servidor no acaba de apagarse. Prueba otra vez en un momento.".into())
}

/// Lo enciende y no espera a que abra: el motor se queda solo, sin colgar de este programa.
pub fn encender(s: &Suyo) -> Result<(), String> {
    let motor = motor::preparar()?;
    if !encendido(&s.carpeta) {
        soltar(&motor, "--serve", &s.carpeta).map_err(|e| format!("No se pudo encender el servidor: {e}"))?;
        let _ = std::fs::write(s.carpeta.join(MOTOR), motor::huella_esperada());
    }
    Ok(())
}

fn soltar(motor: &Path, orden: &str, carpeta: &Path) -> std::io::Result<()> {
    let mut hijo = Command::new(motor);
    hijo.arg(orden).arg(carpeta).current_dir(carpeta).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        hijo.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut hijo, 0);
    let mut hijo = hijo.spawn()?;
    // Quien lo enciende recoge lo que devuelva, si acaba antes que el launcher.
    std::thread::spawn(move || hijo.wait());
    Ok(())
}

/// Que se encienda con el ordenador, o que deje de hacerlo. Descansa hasta que llame alguien.
#[cfg(windows)]
pub fn con_el_ordenador(s: &Suyo) -> Result<(), String> {
    const CLAVE: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    let nombre = format!("Majestic Z {}", s.carpeta.file_name().unwrap_or_default().to_string_lossy());
    let hecho = windows_registry::CURRENT_USER.create(CLAVE).and_then(|k| {
        if s.plan.with_computer {
            let motor = motor::carpeta().join(motor::NOMBRE);
            k.set_string(&nombre, format!("\"{}\" --serve-at-rest \"{}\"", motor.display(), s.carpeta.display()))
        } else {
            // Puede que nunca haya estado.
            let _ = k.remove_value(&nombre);
            Ok(())
        }
    });
    hecho.map_err(|e| format!("Windows no ha dejado cambiar lo que se enciende con el ordenador: {e}"))
}

#[cfg(not(windows))]
pub fn con_el_ordenador(_: &Suyo) -> Result<(), String> {
    Ok(())
}

/// A la papelera, con su mundo y sus copias.
pub fn borrar(mut s: Suyo) -> Result<(), String> {
    if encendido(&s.carpeta) {
        return Err("Apaga el servidor antes de borrarlo.".into());
    }
    s.plan.with_computer = false;
    let _ = con_el_ordenador(&s);
    trash::delete(&s.carpeta).map_err(|e| format!("No se pudo mandar el servidor a la papelera: {e}"))
}

/// Sus copias, la última primero: el archivo, cuándo se hizo, por qué y lo que ocupa.
pub struct Copia {
    pub archivo: String,
    pub cuando: String,
    pub porque: String,
    pub mb: u64,
}

pub fn copias(carpeta: &Path) -> Vec<Copia> {
    let dentro = std::fs::read_dir(carpeta.join(plan::COPIES)).into_iter().flatten().flatten();
    let mut todas: Vec<Copia> = dentro
        .filter_map(|e| copia(e.file_name().into_string().ok()?, e.metadata().ok()?.len()))
        .collect();
    todas.sort_by(|a, b| b.archivo.cmp(&a.archivo));
    todas
}

/// «2026-12-30 18.04.55 a mano.zip».
fn copia(archivo: String, bytes: u64) -> Option<Copia> {
    let (cuando, porque) = archivo.strip_suffix(".zip")?.split_at_checked(19)?;
    let (dia, hora) = cuando.split_once(' ')?;
    let mut fecha = dia.splitn(3, '-');
    let (a, m, d) = (fecha.next()?, fecha.next()?, fecha.next()?);
    let cuando = format!("{d}/{m}/{a} a las {}", hora.get(..5)?.replace('.', ":"));
    let porque = match porque.trim() {
        "automatica" => "Automática".to_string(),
        "a mano" => "La hiciste tú".to_string(),
        "antes de volver atras" => "De antes de volver atrás".to_string(),
        otro => otro.to_string(),
    };
    Some(Copia { cuando, porque, mb: bytes.div_ceil(1 << 20), archivo })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn se_crea_a_medias_y_luego_de_verdad() {
        let base = crate::pruebas::carpeta("servidores");
        let _casa = crate::pruebas::casa(&base);
        let con = |nombre: &str| Plan { name: nombre.into(), ..Plan::default() };
        assert!(listar().is_empty());
        let nuevo = a_medias(con("Los Náufragos: 2")).unwrap();
        assert!(listar().is_empty() && nuevo.carpeta.is_dir());
        let uno = terminar(nuevo).unwrap();
        assert_eq!(uno.carpeta.file_name().unwrap(), "los-n-ufragos-2");
        let dos = terminar(a_medias(con("Los Náufragos: 2")).unwrap()).unwrap();
        assert_eq!(dos.carpeta.file_name().unwrap(), "los-n-ufragos-2-2");
        terminar(a_medias(con("Aquí")).unwrap()).unwrap();
        assert_eq!(listar().iter().map(|s| s.plan.name.as_str()).collect::<Vec<_>>(), ["Aquí", "Los Náufragos: 2", "Los Náufragos: 2"]);
        assert!(!uno.empezado() && !encendido(&uno.carpeta));
        assert_eq!(nombre_de_carpeta("¿¡!?"), "servidor");
    }

    #[test]
    fn las_reglas_van_y_vuelven() {
        let c = crate::pruebas::carpeta("reglas");
        assert!(reglas(&c).is_empty());
        let unas: BTreeMap<String, String> =
            [("Zombies", "3"), ("Loot.Lista", "a;b\nc\\d"), ("Vacia", "")].map(|(k, v)| (k.to_string(), v.to_string())).into();
        guardar_reglas(&c, &unas).unwrap();
        assert_eq!(reglas(&c), unas);
    }

    #[test]
    fn las_copias_dicen_cuando_y_por_que() {
        let c = copia("2026-12-30 18.04.55 antes de volver atras.zip".into(), 3 << 20).unwrap();
        assert_eq!((c.cuando.as_str(), c.porque.as_str(), c.mb), ("30/12/2026 a las 18:04", "De antes de volver atrás", 3));
        assert!(copia("2026-12-30 18.04.55 a mano.medias".into(), 0).is_none() && copia("ñ.zip".into(), 0).is_none());
    }

    #[test]
    #[cfg(unix)]
    fn se_queda_encendido_solo() {
        use std::os::unix::fs::PermissionsExt;
        let c = crate::pruebas::carpeta("soltar");
        let motor = c.join("motor.sh");
        std::fs::write(&motor, "#!/bin/sh\necho \"$1\" > \"$2/dicho\"\n").unwrap();
        std::fs::set_permissions(&motor, std::fs::Permissions::from_mode(0o755)).unwrap();
        soltar(&motor, "--serve", &c).unwrap();
        for _ in 0..100 {
            if std::fs::read_to_string(c.join("dicho")).is_ok_and(|t| t == "--serve\n") {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("no se ha encendido");
    }
}
