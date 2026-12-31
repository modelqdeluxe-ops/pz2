//! El motor: encontrarlo, arrancarlo y seguir lo que dice.
use crate::ajustes::{argumentos, Entrada, Inicio};
use crate::consumo::{DeMod, Dice, Oido};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;
use std::time::SystemTime;

/// El SHA-256 del motor que se compiló con este launcher (vacío si se compiló sin él).
const HUELLA: &str = env!("CUARENTENA_MOTOR_HUELLA");
pub const NOMBRE: &str = if cfg!(windows) { "pz-client.exe" } else { "pz-client" };
/// La DLL de DLSS, que el motor busca a su lado.
pub const NOMBRE_DLSS: &str = "nvngx_dlss.dll";

pub fn huella(b: &[u8]) -> String {
    <sha2::Sha256 as sha2::Digest>::digest(b).iter().map(|b| format!("{b:02x}")).collect()
}

/// La de un motor que ya se leyó, con lo que ocupaba y cuándo se escribió.
struct Leido {
    ruta: PathBuf,
    ocupa: u64,
    escrito: Option<SystemTime>,
    huella: String,
}

/// La huella de un archivo. Son más de cien megas y se pregunta por él con cada repaso de la ventana: solo se vuelve a
/// leer si ha cambiado. Si dos hilos preguntan a la vez, lo lee uno y el otro espera a que acabe.
fn huella_de(ruta: &Path) -> Option<String> {
    static LEIDOS: Mutex<Vec<Leido>> = Mutex::new(Vec::new());
    let mut leidos = LEIDOS.lock().unwrap_or_else(|e| e.into_inner());
    let como = std::fs::metadata(ruta).ok()?;
    let (ocupa, escrito) = (como.len(), como.modified().ok());
    if let Some(l) = leidos.iter().find(|l| l.ruta == ruta && l.ocupa == ocupa && l.escrito == escrito) {
        return Some(l.huella.clone());
    }
    let nueva = huella(&std::fs::read(ruta).ok()?);
    leidos.retain(|l| l.ruta != ruta);
    leidos.push(Leido { ruta: ruta.to_path_buf(), ocupa, escrito, huella: nueva.clone() });
    Some(nueva)
}

/// La del motor de esta versión, para saber si ha cambiado.
pub fn huella_esperada() -> &'static str {
    HUELLA
}

/// Las carpetas donde puede estar el motor: al lado del launcher, como viene en el .zip, o en la del
/// launcher, si alguien se llevó solo `MajesticZ.exe`.
fn carpetas() -> Vec<PathBuf> {
    let al_lado = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.to_path_buf()));
    al_lado.into_iter().chain([crate::rutas::launcher().join("motor")]).collect()
}

/// Dónde poner el motor de una versión nueva: donde esté el de ahora.
pub fn carpeta() -> PathBuf {
    let todas = carpetas();
    todas.iter().find(|c| c.join(NOMBRE).is_file()).or(todas.last()).cloned().expect("siempre hay una")
}

/// El ejecutable del motor, listo para arrancar.
pub fn preparar() -> Result<PathBuf, String> {
    if let Some(p) = std::env::var_os("CUARENTENA_MOTOR_RUTA") {
        return Ok(PathBuf::from(p));
    }
    buscar(&carpetas(), HUELLA)
}

/// El motor que tenga la huella `esperada`; cualquiera, si no se espera ninguna.
fn buscar(carpetas: &[PathBuf], esperada: &str) -> Result<PathBuf, String> {
    let hay: Vec<PathBuf> = carpetas.iter().map(|c| c.join(NOMBRE)).filter(|p| p.is_file()).collect();
    let el_mio = |p: &&PathBuf| esperada.is_empty() || huella_de(p).is_some_and(|h| h == esperada);
    hay.iter().find(el_mio).cloned().ok_or_else(|| {
        if hay.is_empty() {
            format!("Falta el motor ({NOMBRE}). Descomprime el .zip entero, sin sacar archivos sueltos, o pulsa «Descargar el motor».")
        } else {
            "El motor no es el de esta versión del launcher. Pulsa «Descargar el motor».".to_string()
        }
    })
}

/// El motor que necesita este launcher no está.
pub fn falta() -> bool {
    preparar().is_err()
}

/// Lo que cuenta una partida en marcha.
#[derive(Clone, Debug, PartialEq)]
pub enum Aviso {
    Linea(String),
    /// Lo que consume cada mod ahora.
    Mods(Vec<DeMod>),
    /// Terminó: bien, o con su código.
    Fin { bien: bool, codigo: Option<i32> },
}

pub struct Partida {
    pub avisos: Receiver<Aviso>,
    pid: u32,
}

fn seguir(salida: impl Read + Send + 'static, a: Sender<Aviso>) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut lector = BufReader::new(salida);
        let mut linea = Vec::new();
        while lector.read_until(b'\n', &mut linea).is_ok_and(|n| n > 0) {
            let texto = String::from_utf8_lossy(&linea).trim_end().to_string();
            linea.clear();
            if a.send(Aviso::Linea(texto)).is_err() {
                // La ventana se cerró: se sigue leyendo para que el juego no se atasque al escribir.
                continue;
            }
        }
    })
}

/// Un fallo que se repite en cada fotograma llenaría el disco y taparía lo demás: de cada línea se
/// guardan las primeras [`Repetidas::ENTERAS`] veces y luego solo cuando su cuenta se dobla.
#[derive(Default)]
struct Repetidas(std::collections::HashMap<String, u32>);

impl Repetidas {
    const ENTERAS: u32 = 16;
    const DISTINTAS: usize = 20_000;

    fn pasa(&mut self, linea: String) -> Option<String> {
        if self.0.len() >= Self::DISTINTAS {
            self.0.clear();
        }
        let Some(veces) = self.0.get_mut(&linea) else {
            self.0.insert(linea.clone(), 1);
            return Some(linea);
        };
        *veces = veces.saturating_add(1);
        match *veces {
            n if n <= Self::ENTERAS => Some(linea),
            n if n.is_power_of_two() => Some(format!("{linea} [{n} veces]")),
            _ => None,
        }
    }
}

/// Arranca el motor. Todo lo que diga llega por `avisos` y queda en `registros/ultimo.log`.
pub fn arrancar(motor: &Path, juego: &Path, inicio: &Inicio) -> Result<Partida, String> {
    let datos = crate::rutas::datos();
    std::fs::create_dir_all(&datos).map_err(|e| format!("No se pudo crear {}: {e}", datos.display()))?;
    let registros = crate::rutas::launcher().join("registros");
    let _ = std::fs::create_dir_all(&registros);
    let _ = std::fs::rename(registros.join("ultimo.log"), registros.join("anterior.log"));
    if let Inicio::Servidor(Entrada { mods: Some(mods), .. }) = inicio {
        let lista = crate::mods::Activos::solo_mods(mods.clone());
        lista.guardar_en_partida(&Entrada::lista_de_mods()).map_err(|e| format!("No se pudieron apuntar los mods del servidor: {e}"))?;
    }
    let mut orden = Command::new(motor);
    orden
        .args(argumentos(juego, &datos, inicio))
        .arg("--tell-mods")
        .args(crate::mods::taller::carpetas().into_iter().flat_map(|c| ["--workshop".into(), c.into_os_string()]))
        .current_dir(juego)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Sin ventana de consola, y por delante de lo que haya abierto (navegador, Discord): los
        // tirones de los demás programas no le quitan el procesador al juego.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const ABOVE_NORMAL_PRIORITY_CLASS: u32 = 0x0000_8000;
        orden.creation_flags(CREATE_NO_WINDOW | ABOVE_NORMAL_PRIORITY_CLASS);
    }
    let mut hijo: Child = orden.spawn().map_err(|e| format!("No se pudo abrir el motor: {e}"))?;
    let pid = hijo.id();
    let (a, avisos) = channel();
    let (crudo, lineas) = channel();
    let lectores = [
        seguir(hijo.stdout.take().expect("stdout"), crudo.clone()),
        seguir(hijo.stderr.take().expect("stderr"), crudo),
    ];
    std::thread::spawn(move || {
        let mut registro = std::fs::File::create(registros.join("ultimo.log")).ok();
        // Los segundos que lleva abierto: así se ve dónde se quedó esperando.
        let abierto = std::time::Instant::now();
        let mut repetidas = Repetidas::default();
        let mut oido = Oido::default();
        for aviso in lineas {
            let Aviso::Linea(l) = aviso else { continue };
            // Cada pocos segundos: no son para el registro.
            match oido.oir(&l) {
                Dice::Nada => {}
                Dice::Sigue => continue,
                Dice::Todos(mods) => {
                    let _ = a.send(Aviso::Mods(mods));
                    continue;
                }
            }
            let Some(l) = repetidas.pasa(l) else { continue };
            if let Some(r) = registro.as_mut() {
                let _ = writeln!(r, "{:7.2} {l}", abierto.elapsed().as_secs_f32());
            }
            let _ = a.send(Aviso::Linea(l));
        }
        for l in lectores {
            let _ = l.join();
        }
        let estado = hijo.wait();
        let _ = a.send(Aviso::Fin {
            bien: estado.as_ref().is_ok_and(|e| e.success()),
            codigo: estado.ok().and_then(|e| e.code()),
        });
    });
    Ok(Partida { avisos, pid })
}

/// El registro de la última partida para copiarlo: entero o, si es enorme, el principio y el final.
/// Lo del principio (la tarjeta, la versión del juego, qué no se ha podido leer) hace tanta falta como el final.
pub fn registro() -> Option<String> {
    let texto = std::fs::read(crate::rutas::launcher().join("registros").join("ultimo.log")).ok()?;
    Some(recortar(&String::from_utf8_lossy(&texto), 2000, 4000)).filter(|t| !t.is_empty())
}

fn recortar(texto: &str, principio: usize, final_: usize) -> String {
    let lineas: Vec<&str> = texto.lines().collect();
    if lineas.len() <= principio + final_ {
        return lineas.join("\n");
    }
    let quitadas = lineas.len() - principio - final_;
    let aviso = format!("[... {quitadas} líneas más en registros/ultimo.log ...]");
    [&lineas[..principio], &[aviso.as_str()], &lineas[lineas.len() - final_..]].concat().join("\n")
}

impl Partida {
    /// Cierra el juego a la fuerza (se ha quedado colgado): lo que no se haya guardado se pierde.
    pub fn matar(&self) {
        let pid = self.pid.to_string();
        let _ = if cfg!(windows) {
            Command::new("taskkill").args(["/F", "/PID", &pid]).status()
        } else {
            Command::new("kill").args(["-9", &pid]).status()
        };
    }
}

/// Cómo les fue a DLSS o a FSR («DLSS: on», «FSR: off, …») en español; `None` si la línea no va de eso.
pub fn escalado(linea: &str) -> Option<String> {
    let (cual, estado) = linea.split_once(": ").filter(|(c, _)| ["DLSS", "FSR"].contains(c))?;
    Some(match estado.strip_prefix("off, ") {
        None => format!("En la última partida se usó {cual}."),
        Some(p) => format!("En la última partida {cual} no se pudo encender ({p}). Prueba con el controlador de tu gráfica al día."),
    })
}

/// Lo que se enseña cuando el juego se cierra mal: la línea que lo explica, sin rodeos.
pub fn motivo(consola: &[String], codigo: Option<i32>) -> String {
    let busca = |f: &dyn Fn(&str) -> bool| consola.iter().rev().take(200).find(|l| f(l)).cloned();
    busca(&|l| l.contains("panicked at"))
        .and_then(|l| {
            // El mensaje va en la línea siguiente a «panicked at».
            let i = consola.iter().rposition(|x| *x == l)?;
            consola.get(i + 1).cloned().or(Some(l))
        })
        .or_else(|| busca(&|l| l.starts_with("graphics: ") && l.contains("rror")))
        .or_else(|| busca(&|l| !l.trim().is_empty() && !["frame rate:", "graphics:", "DLSS:", "FSR:"].iter().any(|p| l.starts_with(p))))
        .unwrap_or_else(|| match codigo {
            Some(c) => format!("El motor se cerró con el código {c}."),
            None => "El sistema cerró el motor.".into(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_registro_se_copia_con_su_principio() {
        let texto: String = (0..10).map(|i| format!("{i}\n")).collect();
        assert_eq!(recortar(&texto, 4, 6), "0\n1\n2\n3\n4\n5\n6\n7\n8\n9");
        assert_eq!(recortar(&texto, 2, 1), "0\n1\n[... 7 líneas más en registros/ultimo.log ...]\n9");
    }

    #[test]
    fn un_fallo_repetido_no_llena_el_registro() {
        let mut r = Repetidas::default();
        let pasan: Vec<String> = (0..1000).filter_map(|_| r.pasa("ERROR: x".into())).collect();
        assert_eq!(pasan.len(), 16 + 5);
        assert_eq!(pasan.last().unwrap(), "ERROR: x [512 veces]");
        assert_eq!(r.pasa("otra".into()).as_deref(), Some("otra"));
    }

    #[test]
    fn el_motor_es_el_de_esta_version_o_se_dice_por_que_no() {
        let base = crate::pruebas::carpeta("motor");
        let (lado, casa) = (base.join("lado"), base.join("casa"));
        let las_dos = [lado.clone(), casa.clone()];
        for c in &las_dos {
            std::fs::create_dir_all(c).unwrap();
        }
        let h = huella(b"motor");
        assert!(buscar(&las_dos, &h).unwrap_err().contains("Falta el motor"));
        std::fs::write(lado.join(NOMBRE), b"el viejo").unwrap();
        assert!(buscar(&las_dos, &h).unwrap_err().contains("no es el de esta"));
        assert_eq!(buscar(&las_dos, "").unwrap(), lado.join(NOMBRE));
        std::fs::write(casa.join(NOMBRE), b"motor").unwrap();
        assert_eq!(buscar(&las_dos, &h).unwrap(), casa.join(NOMBRE));
        std::fs::write(lado.join(NOMBRE), b"motor").unwrap();
        assert_eq!(buscar(&las_dos, &h).unwrap(), lado.join(NOMBRE));
    }

    #[test]
    fn el_motor_se_lee_una_vez_y_no_con_cada_pregunta() {
        let ruta = crate::pruebas::carpeta("huella").join(NOMBRE);
        let escribir = |que: &[u8], cuando: SystemTime| {
            std::fs::write(&ruta, que).unwrap();
            std::fs::File::options().write(true).open(&ruta).unwrap().set_modified(cuando).unwrap();
        };
        let (antes, luego) = (SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1000), SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(2000));
        assert_eq!(huella_de(&ruta), None);
        escribir(b"uno", antes);
        assert_eq!(huella_de(&ruta), Some(huella(b"uno")));
        // Nada dice que haya cambiado: no se ha vuelto a leer.
        escribir(b"dos", antes);
        assert_eq!(huella_de(&ruta), Some(huella(b"uno")));
        escribir(b"dos", luego);
        assert_eq!(huella_de(&ruta), Some(huella(b"dos")));
        std::fs::remove_file(&ruta).unwrap();
        assert_eq!(huella_de(&ruta), None);
    }

    #[test]
    #[cfg(unix)]
    fn arranca_sigue_y_cuenta_como_acabo() {
        use std::os::unix::fs::PermissionsExt;
        let base = crate::pruebas::carpeta("arrancar");
        let _casa = crate::pruebas::casa(&base);
        let motor = base.join("falso.sh");
        std::fs::write(&motor, "#!/bin/sh\necho \"graphics: GPU / Vulkan\"\necho \"$@\"\nprintf '@mod\\tUno\\t0.50\\t2.0\\t1\\t0\\tbien\\n@mods\\n'\necho mal >&2\nexit 3\n").unwrap();
        std::fs::set_permissions(&motor, std::fs::Permissions::from_mode(0o755)).unwrap();
        let p = arrancar(&motor, &base, &Inicio::Menu).unwrap();
        let todo: Vec<Aviso> = p.avisos.iter().collect();
        assert_eq!(todo.last(), Some(&Aviso::Fin { bien: false, codigo: Some(3) }));
        assert!(todo.contains(&Aviso::Linea("mal".into())));
        assert!(todo.iter().any(|a| matches!(a, Aviso::Linea(l) if l.contains("--cache-dir"))));
        let registro = std::fs::read_to_string(base.join("launcher/registros/ultimo.log")).unwrap();
        assert!(registro.contains("graphics: GPU / Vulkan") && registro.contains("mal"));
        // Lo de los mods va a su sitio, y no al registro.
        assert!(todo.iter().any(|a| matches!(a, Aviso::Mods(m) if m.len() == 1 && m[0].nombre == "Uno")));
        assert!(!registro.contains("@mod"));
        assert!(arrancar(&base.join("no esta"), &base, &Inicio::Menu).is_err());
    }

    #[test]
    fn lo_del_escalado_se_entiende() {
        assert_eq!(escalado("DLSS: on").unwrap(), "En la última partida se usó DLSS.");
        assert_eq!(escalado("FSR: on").unwrap(), "En la última partida se usó FSR.");
        assert!(escalado("DLSS: off, the driver lacks a Vulkan extension it needs").unwrap().contains("Vulkan extension"));
        assert_eq!(escalado("graphics: llvmpipe"), None);
    }

    #[test]
    fn el_motivo_es_el_error_y_no_la_ultima_linea_cualquiera() {
        let c = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let panico = c(&["graphics: X / Vulkan", "thread 'main' panicked at crates/a.rs:1:2:", "índice fuera", "note: run with"]);
        assert_eq!(motivo(&panico, Some(101)), "índice fuera");
        let error = c(&["open game JAR: no such file", "frame rate: 60 FPS"]);
        assert_eq!(motivo(&error, Some(1)), "open game JAR: no such file");
        assert_eq!(motivo(&[], Some(5)), "El motor se cerró con el código 5.");
        assert_eq!(motivo(&[], None), "El sistema cerró el motor.");
    }
}
