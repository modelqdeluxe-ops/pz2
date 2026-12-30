//! El Workshop de Steam: qué artículos hay en este equipo y cómo se bajan los demás.
//!
//! Los mods son de sus autores y salen siempre de su página de Steam. Los baja SteamCMD, el programa
//! de Valve para eso, sin cuenta ni contraseña; los que ya tenga Steam por una suscripción se usan
//! donde están.
use super::catalogo;
use crate::rutas;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Project Zomboid en Steam.
const JUEGO: &str = "108600";
const CONTENIDO: &str = "steamapps/workshop/content/108600";
/// Veces que se vuelve a pedir lo que no llegó: Steam corta las descargas grandes y luego las sigue.
const INTENTOS: usize = 4;
/// Sin que se mueva nada en el disco ni diga nada, SteamCMD se ha quedado colgado.
const PACIENCIA: Duration = Duration::from_secs(240);

/// SteamCMD no entiende las rutas con tildes o eñes («C:\Users\Peña»): si la suya las tiene, va a una
/// carpeta común del equipo.
fn sin_tildes(preferida: PathBuf, nombre: &str) -> PathBuf {
    if preferida.to_str().is_some_and(str::is_ascii) {
        return preferida;
    }
    match std::env::var_os("ProgramData").filter(|_| cfg!(windows)) {
        Some(comun) => PathBuf::from(comun).join("MajesticZ").join(nombre),
        None => preferida,
    }
}

/// Donde pone SteamCMD lo que baja.
fn raiz() -> PathBuf {
    sin_tildes(rutas::datos().join("taller"), "taller")
}

/// Donde está SteamCMD.
fn herramienta() -> PathBuf {
    sin_tildes(rutas::launcher().join("steamcmd"), "steamcmd")
}

/// Las carpetas con artículos: la del launcher primero y luego las de Steam.
pub fn carpetas() -> Vec<PathBuf> {
    let mut c = vec![raiz().join(CONTENIDO)];
    c.extend(crate::steam::bibliotecas_todas().into_iter().map(|b| b.join(CONTENIDO)));
    c.retain(|p| p.is_dir());
    c.dedup();
    c
}

/// Si el artículo lo bajó el launcher (y no Steam).
pub fn es_mio(id: u64) -> bool {
    raiz().join(CONTENIDO).join(id.to_string()).is_dir()
}

/// Lo que pasa mientras baja.
#[derive(Clone, Debug, PartialEq)]
pub enum Paso {
    /// Todo lo que se va a bajar, que puede ser más de lo que se pidió.
    Lista(Vec<u64>),
    /// Bajando la herramienta de Valve, o poniéndose ella al día.
    Preparando,
    /// Cuántos van, de cuántos, y cuál está bajando.
    Bajando { hechos: usize, total: usize, ahora: Option<u64> },
    Fin(Fin),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fin {
    pub bien: Vec<u64>,
    pub mal: Vec<(u64, String)>,
    /// No se pudo ni empezar.
    pub error: Option<String>,
}

/// Una descarga en marcha.
pub struct Descarga {
    pub pasos: std::sync::mpsc::Receiver<Paso>,
    parar: Arc<AtomicBool>,
}

impl Descarga {
    pub fn parar(&self) {
        self.parar.store(true, Ordering::Relaxed);
    }
}

/// Baja (o pone al día) unos artículos y lo que necesiten, en otro hilo. `ids` puede traer
/// colecciones. Lo que diga `revisar` ya está: solo se baja lo que le falte.
pub fn bajar(ids: Vec<u64>, revisar: Vec<u64>) -> Descarga {
    let (a, pasos) = std::sync::mpsc::channel();
    let parar = Arc::new(AtomicBool::new(false));
    let alto = parar.clone();
    std::thread::spawn(move || {
        let _ = a.send(Paso::Preparando);
        let fin = match preparar(&herramienta()) {
            Ok(programa) => {
                let instalados = || super::instalados(&carpetas());
                con_lo_que_necesiten(ids, revisar, &instalados, &pagina, |ids| {
                    let _ = a.send(Paso::Lista(ids.to_vec()));
                    bajar_con(&programa, &raiz(), ids, &alto, &a)
                })
            }
            Err(error) => Fin { error: Some(error), ..Fin::default() },
        };
        let _ = a.send(Paso::Fin(fin));
    });
    Descarga { pasos, parar }
}

/// Cuántas veces se busca lo que necesita lo que necesita lo que se pidió.
const VUELTAS: usize = 6;

/// Baja `ids` y después, mientras a algo le falte otro mod, lo busca en su página de Steam y lo baja.
fn con_lo_que_necesiten(
    ids: Vec<u64>,
    mut revisar: Vec<u64>,
    instalados: &dyn Fn() -> BTreeMap<u64, Vec<super::Mod>>,
    pagina: &dyn Fn(u64) -> Option<String>,
    mut bajar: impl FnMut(&[u64]) -> Fin,
) -> Fin {
    let mut todo = Fin::default();
    let mut pedidos = Vec::new();
    let pedidas = ids.clone();
    // Lo que no es de la lista del launcher se mira antes: así se baja todo de una vez.
    let mut quedan = Vec::new();
    for id in ids {
        match catalogo::de(id) {
            Some(_) => quedan.push(id),
            None => match pagina(id) {
                Some(p) if es_coleccion(&p) => quedan.extend(de_la_coleccion(&p)),
                Some(p) => {
                    quedan.extend(lo_que_necesita(&p));
                    quedan.push(id);
                }
                None => quedan.push(id),
            },
        }
    }
    // Lo que se pide a propósito se baja aunque esté: es ponerlo al día.
    let ya = instalados();
    let mut quedan: Vec<u64> =
        catalogo::con_lo_que_necesitan(&quedan).into_iter().filter(|id| pedidas.contains(id) || !ya.contains_key(id)).collect();
    for _ in 0..VUELTAS {
        quedan.retain(|id| !pedidos.contains(id));
        if !quedan.is_empty() {
            pedidos.extend(&quedan);
            let fin = bajar(&quedan);
            revisar.extend(&fin.bien);
            todo.bien.extend(fin.bien);
            todo.mal.extend(fin.mal);
            if fin.error.is_some() {
                todo.error = fin.error;
                return todo;
            }
        }
        let hay = instalados();
        let mut piden = Vec::new();
        for id in std::mem::take(&mut revisar) {
            // Lo más pedido ya se sabe dónde está; lo demás lo dice Steam.
            let sin: Vec<Option<u64>> = super::pide_y_no_esta(&hay, id).iter().map(|m| catalogo::el_que_trae(m)).collect();
            piden.extend(sin.iter().flatten());
            if sin.contains(&None) {
                piden.extend(pagina(id).iter().flat_map(|p| lo_que_necesita(p)));
            }
        }
        quedan = catalogo::con_lo_que_necesitan(&piden).into_iter().filter(|id| !hay.contains_key(id)).collect();
        if quedan.iter().all(|id| pedidos.contains(id)) {
            break;
        }
    }
    todo
}

/// La página de un artículo en Steam.
fn pagina(id: u64) -> Option<String> {
    let agente = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(20))
        .user_agent("majestic-z-launcher")
        .build();
    let direccion = format!("https://steamcommunity.com/sharedfiles/filedetails/?id={id}&l=english");
    let mut espera = [5, 15, 30].into_iter();
    let respuesta = loop {
        match agente.get(&direccion).call() {
            Ok(r) => break r,
            // Demasiadas seguidas: Steam pide un respiro.
            Err(ureq::Error::Status(429, _)) => std::thread::sleep(Duration::from_secs(espera.next()?)),
            Err(_) => return None,
        }
    };
    let mut texto = Vec::new();
    respuesta.into_reader().take(16 << 20).read_to_end(&mut texto).ok()?;
    Some(String::from_utf8_lossy(&texto).into_owned())
}

/// Los números que van detrás de `marca` en un trozo de página, cada uno una vez.
fn numeros(trozo: &str, marca: &str) -> Vec<u64> {
    let mut ids = Vec::new();
    for (en, marca) in trozo.match_indices(marca) {
        let resto = &trozo[en + marca.len()..];
        let fin = resto.find(|c: char| !c.is_ascii_digit()).unwrap_or(resto.len());
        if let Some(id) = resto[..fin].parse().ok().filter(|id| !ids.contains(id)) {
            ids.push(id);
        }
    }
    ids
}

/// Los artículos que su autor puso como necesarios.
fn lo_que_necesita(pagina: &str) -> Vec<u64> {
    let Some((_, resto)) = pagina.split_once("id=\"RequiredItems\"") else { return Vec::new() };
    // Lo siguiente es quién lo ha hecho, con enlaces a otros suyos.
    let fin = resto.find("rightSectionTopTitle").or_else(|| resto.find("class=\"panel\"")).unwrap_or(resto.len());
    numeros(&resto[..fin], "filedetails/?id=")
}

fn es_coleccion(pagina: &str) -> bool {
    pagina.contains("class=\"collectionChildren\"")
}

fn de_la_coleccion(pagina: &str) -> Vec<u64> {
    let Some((_, resto)) = pagina.split_once("class=\"collectionChildren\"") else { return Vec::new() };
    // Los enlaces no valen: también los hay en las descripciones.
    numeros(resto, "id=\"sharedfile_")
}

/// El artículo de un enlace del Workshop (o su número a secas).
pub fn del_enlace(texto: &str) -> Option<u64> {
    let texto = texto.trim();
    let numero = if texto.chars().all(|c| c.is_ascii_digit()) {
        texto
    } else {
        let resto = texto.split_once("steamcommunity.com/")?.1.split_once("id=")?.1;
        &resto[..resto.find(|c: char| !c.is_ascii_digit()).unwrap_or(resto.len())]
    };
    numero.parse().ok().filter(|id| *id > 100_000)
}

/// SteamCMD, de los servidores de Valve; solo la primera vez.
fn preparar(carpeta: &Path) -> Result<PathBuf, String> {
    let (programa, archivo) = if cfg!(windows) {
        ("steamcmd.exe", "steamcmd.zip")
    } else if cfg!(target_os = "macos") {
        ("steamcmd.sh", "steamcmd_osx.tar.gz")
    } else {
        ("steamcmd.sh", "steamcmd_linux.tar.gz")
    };
    let programa = carpeta.join(programa);
    if programa.is_file() {
        return Ok(programa);
    }
    let fallo = |e: String| format!("No se pudo bajar SteamCMD, la herramienta de Valve para los mods: {e}");
    std::fs::create_dir_all(carpeta).map_err(|e| fallo(e.to_string()))?;
    let mut paquete = Vec::new();
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(30))
        .user_agent("majestic-z-launcher")
        .build()
        .get(&format!("https://steamcdn-a.akamaihd.net/client/installer/{archivo}"))
        .call()
        .map_err(|e| fallo(e.to_string()))?
        .into_reader()
        .take(64 << 20)
        .read_to_end(&mut paquete)
        .map_err(|e| fallo(e.to_string()))?;
    if archivo.ends_with(".zip") {
        zip::ZipArchive::new(std::io::Cursor::new(paquete))
            .and_then(|mut z| z.extract(carpeta))
            .map_err(|e| fallo(e.to_string()))?;
    } else {
        let tar = carpeta.join(archivo);
        std::fs::write(&tar, paquete).map_err(|e| fallo(e.to_string()))?;
        let bien = Command::new("tar").arg("xzf").arg(&tar).arg("-C").arg(carpeta).status().is_ok_and(|s| s.success());
        let _ = std::fs::remove_file(&tar);
        if !bien {
            return Err(fallo("no se pudo descomprimir".into()));
        }
    }
    programa.is_file().then_some(programa).ok_or_else(|| fallo("no venía dentro".into()))
}

/// Lo que cuenta SteamCMD de un artículo.
#[derive(Debug, PartialEq)]
enum Dicho {
    Empieza(u64),
    Bien(u64),
    Mal(u64, String),
}

fn entender(linea: &str) -> Vec<Dicho> {
    let numero = |s: &str| s.trim_start().split(|c: char| !c.is_ascii_digit()).next().and_then(|n| n.parse().ok());
    // Lo escribe seguido, sin saltos de línea: «Downloading item 1 ...Success. Downloaded item 1 to…».
    let mut dichos: Vec<(usize, Dicho)> = Vec::new();
    for (marca, que) in [("Downloading item ", 0), ("Success. Downloaded item ", 1), ("ERROR! Download item ", 2), ("ERROR! Timeout downloading item ", 3)] {
        for (en, _) in linea.match_indices(marca) {
            let resto = &linea[en + marca.len()..];
            let Some(id) = numero(resto) else { continue };
            dichos.push((en, match que {
                0 => Dicho::Empieza(id),
                1 => Dicho::Bien(id),
                2 => {
                    let porque = resto.split_once('(').and_then(|(_, r)| r.split_once(')')).map_or("", |(r, _)| r);
                    Dicho::Mal(id, porque.to_string())
                }
                _ => Dicho::Mal(id, "Timeout".into()),
            }));
        }
    }
    dichos.sort_by_key(|(en, _)| *en);
    dichos.into_iter().map(|(_, d)| d).collect()
}

/// Por qué no se bajó, para el jugador.
fn motivo(porque: &str) -> String {
    match porque {
        "File Not Found" | "Item Removed" => "Su autor lo ha quitado de Steam.".into(),
        "Access Denied" => "Su autor no deja bajarlo sin suscribirse: ábrelo en Steam y pulsa «Suscribirse».".into(),
        "Timeout" => "Steam tardó demasiado. Prueba otra vez: sigue por donde iba.".into(),
        "" => "Steam no lo entregó. Prueba otra vez.".into(),
        otro => format!("Steam no lo entregó ({otro})."),
    }
}

fn bajar_con(programa: &Path, raiz: &Path, ids: &[u64], parar: &AtomicBool, a: &Sender<Paso>) -> Fin {
    let mut fin = Fin::default();
    if let Err(e) = std::fs::create_dir_all(raiz) {
        fin.error = Some(format!("No se pudo crear {}: {e}", raiz.display()));
        return fin;
    }
    let mut quedan = ids.to_vec();
    let mut porque: BTreeMap<u64, String> = BTreeMap::new();
    for _ in 0..INTENTOS {
        if quedan.is_empty() || parar.load(Ordering::Relaxed) {
            break;
        }
        match una_vez(programa, raiz, ids.len(), &mut quedan, &mut porque, parar, a) {
            Ok(()) => {}
            Err(e) => {
                fin.error = Some(e);
                break;
            }
        }
    }
    fin.bien = ids.iter().copied().filter(|i| !quedan.contains(i)).collect();
    if !parar.load(Ordering::Relaxed) && fin.error.is_none() {
        fin.mal = quedan.iter().map(|i| (*i, motivo(porque.get(i).map_or("", String::as_str)))).collect();
    }
    fin
}

/// Pide a SteamCMD lo que queda. Lo que llegue sale de `quedan`.
fn una_vez(
    programa: &Path,
    raiz: &Path,
    total: usize,
    quedan: &mut Vec<u64>,
    porque: &mut BTreeMap<u64, String>,
    parar: &AtomicBool,
    a: &Sender<Paso>,
) -> Result<(), String> {
    let mut orden = Command::new(programa);
    orden.arg("+force_install_dir").arg(raiz).args(["+login", "anonymous"]);
    for id in quedan.iter() {
        orden.args(["+workshop_download_item", JUEGO, &id.to_string()]);
    }
    orden.arg("+quit").current_dir(programa.parent().unwrap_or(raiz)).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        orden.creation_flags(CREATE_NO_WINDOW);
    }
    let mut hijo = orden.spawn().map_err(|e| format!("No se pudo abrir SteamCMD: {e}"))?;
    let dichos: Arc<Mutex<Vec<Dicho>>> = Arc::default();
    let salida = hijo.stdout.take().expect("stdout");
    let lector = std::thread::spawn({
        let dichos = dichos.clone();
        move || {
            let mut lector = BufReader::new(salida);
            let mut linea = Vec::new();
            while lector.read_until(b'\n', &mut linea).is_ok_and(|n| n > 0) {
                let nuevos = entender(&String::from_utf8_lossy(&linea));
                linea.clear();
                dichos.lock().unwrap_or_else(|e| e.into_inner()).extend(nuevos);
            }
        }
    });
    // SteamCMD guarda lo que dice y lo suelta de golpe: por dónde va se ve en el disco.
    let contenido = raiz.join(CONTENIDO);
    let bajando = raiz.join("steamapps/workshop/downloads").join(JUEGO);
    let suyo = programa.parent().unwrap_or(raiz).join("package");
    let de_antes: Vec<u64> = quedan.iter().copied().filter(|i| contenido.join(i.to_string()).is_dir()).collect();
    let (mut visto, mut movido) = (None, Instant::now());
    let mut colgado = false;
    let mut acabo = false;
    while !acabo {
        std::thread::sleep(Duration::from_millis(400));
        acabo = !matches!(hijo.try_wait(), Ok(None));
        let en_curso = std::fs::read_dir(&bajando).into_iter().flatten().flatten().find_map(|e| e.file_name().to_str()?.parse::<u64>().ok());
        let llegados = quedan.iter().filter(|i| !de_antes.contains(i) && contenido.join(i.to_string()).is_dir()).count();
        let ahora = (llegados, en_curso, en_curso.map_or_else(|| peso(&suyo), |i| peso(&bajando.join(i.to_string()))));
        if visto != Some(ahora) {
            visto = Some(ahora);
            movido = Instant::now();
            // Al principio se pone ella misma al día: hasta que no baje nada, está preparándose.
            if llegados > 0 || en_curso.is_some() {
                let _ = a.send(Paso::Bajando { hechos: total - quedan.len() + llegados, total, ahora: en_curso });
            }
        }
        colgado = movido.elapsed() > PACIENCIA;
        if parar.load(Ordering::Relaxed) || colgado {
            let _ = hijo.kill();
        }
    }
    let _ = hijo.wait();
    let _ = lector.join();
    for d in dichos.lock().unwrap_or_else(|e| e.into_inner()).drain(..) {
        match d {
            Dicho::Bien(id) if contenido.join(id.to_string()).is_dir() => quedan.retain(|q| *q != id),
            Dicho::Mal(id, p) => {
                porque.insert(id, p);
            }
            _ => {}
        }
    }
    if colgado {
        quedan.iter().for_each(|i| {
            porque.entry(*i).or_insert_with(|| "Timeout".into());
        });
    }
    Ok(())
}

fn peso(p: &Path) -> u64 {
    match std::fs::metadata(p) {
        Ok(m) if m.is_dir() => std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| peso(&e.path())).sum(),
        Ok(m) => m.len(),
        Err(_) => 0,
    }
}

/// Quita un artículo que bajó el launcher: sus archivos y lo que SteamCMD apunta de él, que si no, no
/// lo volvería a bajar.
pub fn quitar(id: u64) -> std::io::Result<()> {
    quitar_de(&raiz(), id)
}

fn quitar_de(raiz: &Path, id: u64) -> std::io::Result<()> {
    let carpeta = raiz.join(CONTENIDO).join(id.to_string());
    if carpeta.is_dir() {
        std::fs::remove_dir_all(carpeta)?;
    }
    let apuntes = raiz.join("steamapps/workshop").join(format!("appworkshop_{JUEGO}.acf"));
    match std::fs::read_to_string(&apuntes) {
        Ok(t) => rutas::escribir(&apuntes, sin_bloque(&t, id).as_bytes()),
        Err(_) => Ok(()),
    }
}

/// Un archivo de Steam (`"clave" { … }`) sin los bloques que se llaman `id`.
fn sin_bloque(texto: &str, id: u64) -> String {
    let nombre = format!("\"{id}\"");
    let (mut queda, mut lineas) = (String::new(), texto.lines().peekable());
    while let Some(l) = lineas.next() {
        if l.trim() == nombre && lineas.peek().is_some_and(|s| s.trim() == "{") {
            let mut hondo = 0;
            for l in lineas.by_ref() {
                match l.trim() {
                    "{" => hondo += 1,
                    "}" => hondo -= 1,
                    _ => {}
                }
                if hondo == 0 {
                    break;
                }
            }
            continue;
        }
        queda.push_str(l);
        queda.push('\n');
    }
    queda
}

/// Cuándo se publicó la versión que se bajó de cada artículo, según lo apunta SteamCMD.
fn bajados(texto: &str) -> BTreeMap<u64, u64> {
    let mut fechas = BTreeMap::new();
    let mut id = None;
    for l in texto.lines() {
        let mut entre_comillas = l.split('"').skip(1).step_by(2);
        match (entre_comillas.next(), entre_comillas.next()) {
            (Some(clave), None) => id = clave.parse::<u64>().ok(),
            (Some("timeupdated"), Some(f)) => {
                if let (Some(i), Ok(f)) = (id, f.parse()) {
                    fechas.insert(i, f);
                }
            }
            _ => {}
        }
    }
    fechas
}

/// Los artículos bajados por el launcher que su autor ha cambiado después. Sin red, ninguno.
pub fn con_version_nueva() -> Vec<u64> {
    let apuntes = raiz().join("steamapps/workshop").join(format!("appworkshop_{JUEGO}.acf"));
    let Ok(texto) = std::fs::read_to_string(apuntes) else { return Vec::new() };
    let fechas = bajados(&texto);
    if fechas.is_empty() {
        return Vec::new();
    }
    let mut campos = vec![("itemcount".to_string(), fechas.len().to_string())];
    campos.extend(fechas.keys().enumerate().map(|(n, id)| (format!("publishedfileids[{n}]"), id.to_string())));
    let campos: Vec<(&str, &str)> = campos.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let mut json = String::new();
    let leido = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(20))
        .user_agent("majestic-z-launcher")
        .build()
        .post("https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/")
        .send_form(&campos)
        .ok()
        .and_then(|r| r.into_reader().take(16 << 20).read_to_string(&mut json).ok());
    leido.map_or_else(Vec::new, |_| mas_nuevos(&json, &fechas))
}

fn mas_nuevos(json: &str, fechas: &BTreeMap<u64, u64>) -> Vec<u64> {
    let v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let articulos = v["response"]["publishedfiledetails"].as_array().cloned().unwrap_or_default();
    articulos
        .iter()
        .filter_map(|a| {
            let id = a["publishedfileid"].as_str()?.parse::<u64>().ok()?;
            (a["time_updated"].as_u64()? > *fechas.get(&id)?).then_some(id)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entiende_a_steamcmd() {
        assert_eq!(
            entender("Downloading item 385 ...Success. Downloaded item 385 to \"C:\\x\" (11516 bytes) Downloading item 12 ..."),
            [Dicho::Empieza(385), Dicho::Bien(385), Dicho::Empieza(12)]
        );
        assert_eq!(entender("ERROR! Download item 77 failed (File Not Found)."), [Dicho::Mal(77, "File Not Found".into())]);
        assert_eq!(entender("ERROR! Timeout downloading item 5"), [Dicho::Mal(5, "Timeout".into())]);
        assert!(entender("Loading Steam API...OK").is_empty());
        assert!(motivo("Access Denied").contains("Suscribirse"));
    }

    const APUNTES: &str = "\"AppWorkshop\"\n{\n\t\"appid\"\t\t\"108600\"\n\t\"WorkshopItemsInstalled\"\n\t{\n\t\t\"11\"\n\t\t{\n\t\t\t\"size\"\t\t\"5\"\n\t\t\t\"timeupdated\"\t\t\"100\"\n\t\t}\n\t\t\"22\"\n\t\t{\n\t\t\t\"timeupdated\"\t\t\"200\"\n\t\t}\n\t}\n}\n";

    #[test]
    fn quita_un_articulo_y_sus_apuntes() {
        let raiz = crate::pruebas::carpeta("taller-quitar");
        for id in ["11", "22"] {
            std::fs::create_dir_all(raiz.join(CONTENIDO).join(id).join("mods")).unwrap();
        }
        let apuntes = raiz.join("steamapps/workshop/appworkshop_108600.acf");
        std::fs::write(&apuntes, APUNTES).unwrap();
        quitar_de(&raiz, 11).unwrap();
        quitar_de(&raiz, 99).unwrap();
        assert!(!raiz.join(CONTENIDO).join("11").exists() && raiz.join(CONTENIDO).join("22").exists());
        let queda = std::fs::read_to_string(&apuntes).unwrap();
        assert_eq!(bajados(&queda), BTreeMap::from([(22, 200)]));
        assert_eq!((queda.matches('{').count(), queda.matches('}').count()), (3, 3));
    }

    #[test]
    fn avisa_de_lo_que_su_autor_ha_cambiado() {
        let fechas = bajados(APUNTES);
        assert_eq!(fechas, BTreeMap::from([(11, 100), (22, 200)]));
        let json = r#"{"response": {"publishedfiledetails": [
            {"publishedfileid": "11", "time_updated": 101}, {"publishedfileid": "22", "time_updated": 200},
            {"publishedfileid": "33", "time_updated": 900}, {"publishedfileid": "44", "result": 9}]}}"#;
        assert_eq!(mas_nuevos(json, &fechas), [11]);
        assert!(mas_nuevos("<html>", &fechas).is_empty());
    }

    #[test]
    fn entiende_las_paginas_de_steam() {
        let pagina = r#"<a href="https://steamcommunity.com/sharedfiles/filedetails/?id=9">otro</a>
            <div class="requiredItemsContainer" id="RequiredItems">
              <a href="https://steamcommunity.com/workshop/filedetails/?id=3814472954" target="_blank"><div class="requiredItem">Ropa</div></a>
              <a href="https://steamcommunity.com/workshop/filedetails/?id=77">Lib</a>
            </div>
            <div class="panel"><div class="rightSectionTopTitle condensed">Created by</div><a href="…/filedetails/?id=5">suyo</a></div>"#;
        assert_eq!(lo_que_necesita(pagina), [3814472954, 77]);
        assert!(lo_que_necesita("<html>").is_empty() && !es_coleccion(pagina));
        let coleccion = r#"<div class="collectionChildren"><div id="sharedfile_1" class="collectionItem"><a href="…/filedetails/?id=1">
            Mejor con <a href="…/filedetails/?id=8">este</a></div><div id="sharedfile_2" class="collectionItem">"#;
        assert!(es_coleccion(coleccion));
        assert_eq!(de_la_coleccion(coleccion), [1, 2]);
        assert_eq!(del_enlace(" https://steamcommunity.com/sharedfiles/filedetails/?id=3814472954&searchtext=ropa\n"), Some(3814472954));
        assert_eq!(del_enlace("3814472954"), Some(3814472954));
        for no in ["", "hola", "https://youtube.com/?id=3814472954", "42"] {
            assert_eq!(del_enlace(no), None, "{no}");
        }
    }

    #[test]
    fn baja_tambien_lo_que_necesita_lo_que_necesita() {
        use std::cell::RefCell;
        let base = crate::pruebas::carpeta("taller-cadena");
        // 200001 dice en Steam que necesita el 200002; el 200002 no dice nada, pero pide el mod del 200003.
        let info = |id: u64| match id {
            200_001 => "id=coche\nrequire=\\motor\n",
            200_002 => "id=motor\nrequire=\\ruedas\n",
            200_003 => "id=ruedas\n",
            _ => "id=suelto\n",
        };
        let pagina = |id: u64| {
            let pide = match id {
                200_001 => 200_002,
                200_002 => 200_003,
                200_009 => return Some("<div class=\"collectionChildren\"><div id=\"sharedfile_200004\">".to_string()),
                _ => return Some("<html>".to_string()),
            };
            Some(format!("<div id=\"RequiredItems\"><a href=\"/filedetails/?id={pide}\"></a></div>"))
        };
        let tandas = RefCell::new(Vec::new());
        let bajar = |ids: &[u64]| {
            tandas.borrow_mut().push(ids.to_vec());
            for id in ids {
                let c = base.join(format!("{id}/mods/m/42"));
                std::fs::create_dir_all(&c).unwrap();
                std::fs::write(c.join("mod.info"), info(*id)).unwrap();
            }
            Fin { bien: ids.to_vec(), ..Fin::default() }
        };
        let instalados = || crate::mods::instalados(&[base.clone()]);
        let fin = con_lo_que_necesiten(vec![200_001], Vec::new(), &instalados, &pagina, bajar);
        assert_eq!((fin.bien, fin.mal.len()), (vec![200_002, 200_001, 200_003], 0));
        assert_eq!(*tandas.borrow(), [vec![200_002, 200_001], vec![200_003]]);
        // Ya está todo: pedirlo otra vez es ponerlo al día, solo a él; y una colección trae lo suyo.
        assert_eq!(con_lo_que_necesiten(vec![200_001], Vec::new(), &instalados, &pagina, bajar).bien, [200_001]);
        assert_eq!(con_lo_que_necesiten(vec![200_009], Vec::new(), &instalados, &pagina, bajar).bien, [200_004]);
        // Uno que ya se tenía y al que le falta algo.
        std::fs::remove_dir_all(base.join("200003")).unwrap();
        assert_eq!(con_lo_que_necesiten(Vec::new(), vec![200_002], &instalados, &pagina, bajar).bien, [200_003]);
        // Lo que piden muchos se sabe sin preguntar.
        let c = base.join("200008/mods/m/42");
        std::fs::create_dir_all(&c).unwrap();
        std::fs::write(c.join("mod.info"), "id=otro_coche\nrequire=\\damnlib\n").unwrap();
        assert_eq!(con_lo_que_necesiten(Vec::new(), vec![200_008], &instalados, &|_| None, bajar).bien, [3171167894]);
        // Si nadie sabe dónde está lo que falta, no se queda dando vueltas.
        std::fs::remove_dir_all(base.join("200003")).unwrap();
        assert!(con_lo_que_necesiten(Vec::new(), vec![200_002], &instalados, &|_| None, bajar).bien.is_empty());
    }

    /// La lista contra los mods bajados de `TALLER_DE_PRUEBA` y sus páginas, guardadas en
    /// `PAGINAS_DE_PRUEBA`: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn la_lista_con_los_mods_de_verdad() {
        let de = |n: &str| PathBuf::from(std::env::var_os(n).expect("falta la carpeta"));
        let hay = crate::mods::instalados(&[de("TALLER_DE_PRUEBA")]);
        let pagina = |id: u64| std::fs::read(de("PAGINAS_DE_PRUEBA").join(format!("{id}.html"))).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
        for f in catalogo::TODOS {
            let dice = pagina(f.id).map(|p| lo_que_necesita(&p));
            assert!(hay.contains_key(&f.id), "{} no está bajado", f.nombre);
            assert_eq!(crate::mods::le_falta(&hay, f.id), [""; 0], "{}", f.nombre);
            // Con solo él y lo que la lista dice que necesita tampoco le falta nada.
            let suyos: BTreeMap<_, _> =
                catalogo::con_lo_que_necesitan(&[f.id]).into_iter().map(|id| (id, hay[&id].clone())).collect();
            assert_eq!(crate::mods::le_falta(&suyos, f.id), [""; 0], "{}", f.nombre);
            let van = crate::mods::cambiar(&suyos, &[], f.id, true);
            for m in &van {
                let de = hay.iter().find(|(_, l)| l.iter().any(|x| x.id == *m)).map(|(a, _)| *a).unwrap();
                assert!(de == f.id || catalogo::el_que_trae(m) == Some(de), "{m} no está en APOYOS");
            }
            println!("{} {}: en Steam {dice:?}, aquí {:?}, van {van:?}", f.id, f.nombre, f.necesita);
        }
    }

    /// Un SteamCMD de mentira: entrega el primero, falla el segundo una vez y el tercero siempre.
    #[cfg(unix)]
    #[test]
    fn vuelve_a_pedir_solo_lo_que_no_llego() {
        use std::os::unix::fs::PermissionsExt;
        let base = crate::pruebas::carpeta("taller-bajar");
        let (raiz, programa) = (base.join("taller"), base.join("steamcmd.sh"));
        let guion = format!(
            "#!/bin/sh\necho \"$@\" >> '{b}/pedidos'\nfor i in 1 2 3; do case \"$*\" in *\"108600 $i\"*)\nif [ $i = 1 ] || {{ [ $i = 2 ] && [ -f '{b}/otra' ]; }}; then mkdir -p '{r}/{CONTENIDO}/'$i/mods; echo \"Success. Downloaded item $i to x\"\nelse echo \"ERROR! Download item $i failed (Failure).\"; fi;; esac; done\ntouch '{b}/otra'\n",
            b = base.display(),
            r = raiz.display()
        );
        std::fs::write(&programa, guion).unwrap();
        std::fs::set_permissions(&programa, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (a, pasos) = std::sync::mpsc::channel();
        let fin = bajar_con(&programa, &raiz, &[1, 2, 3], &AtomicBool::new(false), &a);
        assert_eq!((fin.bien.clone(), fin.error.clone()), (vec![1, 2], None));
        assert_eq!(fin.mal, [(3, "Steam no lo entregó (Failure).".to_string())]);
        assert!(pasos.try_iter().any(|p| matches!(p, Paso::Bajando { hechos: 1.., total: 3, .. })));
        let pedidos = std::fs::read_to_string(base.join("pedidos")).unwrap();
        assert_eq!(pedidos.lines().count(), INTENTOS);
        assert!(pedidos.lines().next().unwrap().ends_with("108600 1 +workshop_download_item 108600 2 +workshop_download_item 108600 3 +quit"));
        assert!(!pedidos.lines().last().unwrap().contains("108600 1 ") && !pedidos.lines().last().unwrap().contains("108600 2 "));
        // Con el alto dado no se pide nada más.
        let nada = bajar_con(&programa, &raiz, &[1], &AtomicBool::new(true), &a);
        assert_eq!((nada.bien.len(), nada.mal.len()), (0, 0));
    }
}
