//! Todo lo que se puede elegir en el mundo de un servidor. Lo dice el motor, que lo saca de la copia del juego del jugador
//! y de los mods de ese servidor: `--describe-server CARPETA` lo deja en [`plan::OFFERS`].
use super::plan;
use crate::motor;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Clase {
    SiNo,
    Entero,
    Decimal,
    Lista,
    Texto,
}

#[derive(Clone, Debug)]
pub struct Regla {
    pub clave: String,
    pub clase: Clase,
    pub nombre: String,
    pub ayuda: String,
    /// Lo que vale si nadie dice otra cosa.
    pub normal: String,
    pub menor: f64,
    pub mayor: f64,
    /// Los que tienen nombre: valor y nombre.
    pub valores: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
pub enum Cosa {
    Titulo(String),
    Regla(Regla),
}

#[derive(Clone, Debug)]
pub struct Pagina {
    pub nombre: String,
    pub cosas: Vec<Cosa>,
}

/// Una manera de jugar: las reglas que pone.
#[derive(Clone, Debug)]
pub struct Modo {
    pub clave: String,
    pub da: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default)]
pub struct Ofertas {
    pub paginas: Vec<Pagina>,
    pub modos: Vec<Modo>,
    /// Carpeta y nombre.
    pub mapas: Vec<(String, String)>,
}

impl Regla {
    /// Lo escrito, como lo entiende el juego; `None` si no puede ser.
    pub fn vale(&self, escrito: &str) -> Option<String> {
        let escrito = escrito.trim();
        let numero = || escrito.replace(',', ".").parse::<f64>().ok().filter(|n| n.is_finite());
        match self.clase {
            Clase::SiNo => ["true", "false"].contains(&escrito).then(|| escrito.to_string()),
            Clase::Entero | Clase::Lista => {
                let n = numero().filter(|n| n.fract() == 0.)?;
                Some(format!("{}", n.clamp(self.menor, self.mayor) as i64))
            }
            Clase::Decimal => Some(format!("{}", numero()?.clamp(self.menor, self.mayor))),
            Clase::Texto => (escrito.chars().count() as f64 <= self.mayor).then(|| escrito.to_string()),
        }
    }

    /// Un valor, dicho para el jugador.
    pub fn dice(&self, valor: &str) -> String {
        let mismo = |v: &str| v == valor || v.parse::<f64>().is_ok_and(|a| valor.parse::<f64>().is_ok_and(|b| a == b));
        match self.valores.iter().find(|(v, _)| mismo(v)) {
            Some((_, nombre)) => nombre.clone(),
            None if self.clase == Clase::SiNo => if valor == "true" { "Sí" } else { "No" }.into(),
            None if self.clase == Clase::Decimal => valor.replace('.', ","),
            None => valor.into(),
        }
    }

    fn contiene(&self, buscado: &str) -> bool {
        [&self.nombre, &self.ayuda, &self.clave].iter().any(|t| sin_tildes(t).contains(buscado))
    }
}

/// Para buscar sin tener que acertar con las tildes.
pub fn sin_tildes(texto: &str) -> String {
    let cambia = |c: char| match c {
        'á' | 'à' | 'ä' | 'â' => 'a',
        'é' | 'è' | 'ë' | 'ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' => 'o',
        'ú' | 'ù' | 'ü' | 'û' => 'u',
        c => c,
    };
    texto.to_lowercase().chars().map(cambia).collect()
}

impl Ofertas {
    pub fn leer(texto: &str) -> Self {
        let mut o = Self::default();
        for linea in texto.lines() {
            let mut palabras = linea.split('\t').map(|p| p.replace("\\n", "\n"));
            let que = palabras.next().unwrap_or_default();
            let mut otra = || palabras.next().unwrap_or_default();
            match que.as_str() {
                "pagina" => o.paginas.push(Pagina { nombre: otra(), cosas: Vec::new() }),
                "titulo" => {
                    if let Some(p) = o.paginas.last_mut() {
                        p.cosas.push(Cosa::Titulo(otra()));
                    }
                }
                "ajuste" => {
                    let (clave, clase) = (otra(), otra());
                    let clase = match clase.as_str() {
                        "si_no" => Clase::SiNo,
                        "entero" => Clase::Entero,
                        "decimal" => Clase::Decimal,
                        "lista" => Clase::Lista,
                        "texto" => Clase::Texto,
                        // De un motor más nuevo.
                        _ => continue,
                    };
                    let (nombre, ayuda, normal) = (otra(), otra(), otra());
                    let menor = otra().parse().unwrap_or(f64::MIN);
                    // Un texto sin medida es como de los del juego, que admite -1.
                    let mayor = otra().parse().ok().filter(|n| clase != Clase::Texto || *n > 0.).unwrap_or(f64::MAX);
                    if let Some(p) = o.paginas.last_mut() {
                        p.cosas.push(Cosa::Regla(Regla { clave, clase, nombre, ayuda, normal, menor, mayor, valores: Vec::new() }));
                    }
                }
                "valor" => {
                    if let Some(Cosa::Regla(r)) = o.paginas.last_mut().and_then(|p| p.cosas.last_mut()) {
                        r.valores.push((otra(), otra()));
                    }
                }
                "modo" => o.modos.push(Modo { clave: otra(), da: BTreeMap::new() }),
                "da" => {
                    if let Some(m) = o.modos.last_mut() {
                        m.da.insert(otra(), otra());
                    }
                }
                "mapa" => o.mapas.push((otra(), otra())),
                _ => {}
            }
        }
        o
    }

    /// Lo que vale una regla: lo elegido, lo de su manera de jugar o lo de siempre.
    pub fn valor<'a>(&'a self, regla: &'a Regla, modo: &str, elegidas: &'a BTreeMap<String, String>) -> &'a str {
        let del_modo = || self.modos.iter().find(|m| m.clave == modo).and_then(|m| m.da.get(&regla.clave));
        elegidas.get(&regla.clave).or_else(del_modo).unwrap_or(&regla.normal)
    }

    /// Lo que valdría sin tocarla.
    pub fn de_fabrica<'a>(&'a self, regla: &'a Regla, modo: &str) -> &'a str {
        let del_modo = self.modos.iter().find(|m| m.clave == modo).and_then(|m| m.da.get(&regla.clave));
        del_modo.unwrap_or(&regla.normal)
    }

    /// Las que tienen que ver con lo buscado, con la página en la que están.
    pub fn buscar(&self, buscado: &str) -> Vec<(&str, &Regla)> {
        let buscado = sin_tildes(buscado.trim());
        let de_pagina = |p: &'_ Pagina| -> Vec<usize> { (0..p.cosas.len()).filter(|i| matches!(&p.cosas[*i], Cosa::Regla(r) if r.contiene(&buscado))).collect() };
        self.paginas
            .iter()
            .flat_map(|p| {
                de_pagina(p).into_iter().filter_map(move |i| match &p.cosas[i] {
                    Cosa::Regla(r) => Some((p.nombre.as_str(), r)),
                    Cosa::Titulo(_) => None,
                })
            })
            .collect()
    }
}

/// Las que ya se dijeron, si las hay.
pub fn dichas(carpeta: &Path) -> Option<Ofertas> {
    let o = Ofertas::leer(&std::fs::read_to_string(carpeta.join(plan::OFFERS)).ok()?);
    (!o.paginas.is_empty()).then_some(o)
}

/// Una pregunta al motor. Al soltarla se deja, y no queda nadie leyendo ni escribiendo en la carpeta del servidor.
pub struct Pregunta {
    pub dicho: Receiver<Result<Ofertas, String>>,
    hijo: Arc<Mutex<Hijo>>,
}

enum Hijo {
    AunNo,
    Suyo(Child),
    /// Ya no hace falta.
    Dejado,
}

impl Drop for Pregunta {
    fn drop(&mut self) {
        let mut hijo = self.hijo.lock().unwrap_or_else(|e| e.into_inner());
        if let Hijo::Suyo(h) = &mut *hijo {
            let _ = h.kill();
            let _ = h.wait();
        }
        *hijo = Hijo::Dejado;
    }
}

/// Se lo pregunta al motor, que tarda lo que el juego en abrir.
pub fn preguntar(carpeta: PathBuf) -> Pregunta {
    let (a, dicho) = channel();
    let hijo = Arc::new(Mutex::new(Hijo::AunNo));
    let suyo = hijo.clone();
    std::thread::spawn(move || {
        let _ = a.send(motor::preparar().and_then(|m| pedir(&m, &carpeta, &suyo)));
    });
    Pregunta { dicho, hijo }
}

fn pedir(motor: &Path, carpeta: &Path, hijo: &Mutex<Hijo>) -> Result<Ofertas, String> {
    const DEJADA: &str = "Se ha dejado de preguntar.";
    let mut orden = Command::new(motor);
    orden.arg("--describe-server").arg(carpeta).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Abre el motor entero: que no se note en lo que se esté haciendo.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        orden.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
    }
    let mut errores = {
        let mut hijo = hijo.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*hijo, Hijo::Dejado) {
            return Err(DEJADA.into());
        }
        let mut nuevo = orden.spawn().map_err(|e| format!("No se pudo abrir el motor: {e}"))?;
        let errores = nuevo.stderr.take().expect("se ha pedido");
        *hijo = Hijo::Suyo(nuevo);
        errores
    };
    // Hasta que acaba, o hasta que se deja.
    let mut texto = Vec::new();
    let _ = errores.read_to_end(&mut texto);
    let bien = match &mut *hijo.lock().unwrap_or_else(|e| e.into_inner()) {
        Hijo::Suyo(h) => h.wait().is_ok_and(|e| e.success()),
        _ => return Err(DEJADA.into()),
    };
    if !bien {
        let texto = String::from_utf8_lossy(&texto);
        let porque = texto.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("el motor no ha dicho por qué");
        return Err(format!("No se han podido leer las reglas de la partida: {porque}"));
    }
    dichas(carpeta).ok_or_else(|| "El motor no ha dicho qué reglas tiene la partida.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DICHO: &str = "pagina\tPoblación\n\
        titulo\tZombis\n\
        ajuste\tZombies\tlista\tCuántos\tMás o menos\\nzombis\t4\t1\t3\n\
        valor\t1\tLocura\nvalor\t2\tNormal\nvalor\t3\tNinguno\n\
        ajuste\tZombieConfig.PopulationMultiplier\tdecimal\tMultiplicador\t\t0.65\t0.0\t4.0\n\
        valor\t1.6\tMuy alta\n\
        pagina\tMundo\n\
        ajuste\tAlgo\tinventado\tx\n\
        ajuste\tFuego\tsi_no\t¿Se propaga el fuego?\t\ttrue\t\t\n\
        ajuste\tDias\tentero\tDías\t\t14\t0\t100\n\
        ajuste\tLista\ttexto\tObjetos\t\tBase.Hat,Base.Gum\t\t-1\n\
        modo\tApocalypse\tApocalipsis\nda\tZombies\t2\nda\tDias\t30\n\
        mapa\tMuldraugh, KY\tMuldraugh\n";

    fn regla<'a>(o: &'a Ofertas, clave: &str) -> &'a Regla {
        let todas = o.paginas.iter().flat_map(|p| &p.cosas);
        todas.filter_map(|c| if let Cosa::Regla(r) = c { Some(r) } else { None }).find(|r| r.clave == clave).unwrap()
    }

    #[test]
    fn se_entiende_lo_que_dice_el_motor() {
        let o = Ofertas::leer(DICHO);
        assert_eq!((o.paginas.len(), o.paginas[0].cosas.len(), o.paginas[1].cosas.len()), (2, 3, 3));
        assert_eq!(o.mapas, [("Muldraugh, KY".to_string(), "Muldraugh".to_string())]);
        assert_eq!(regla(&o, "Zombies").ayuda, "Más o menos\nzombis");
        let mut elegidas = BTreeMap::new();
        let (z, d) = (regla(&o, "Zombies"), regla(&o, "Dias"));
        assert_eq!((o.valor(z, "Apocalypse", &elegidas), o.valor(z, "Sandbox", &elegidas)), ("2", "4"));
        elegidas.insert("Zombies".to_string(), "3".to_string());
        assert_eq!((z.dice(o.valor(z, "Apocalypse", &elegidas)), o.de_fabrica(z, "Apocalypse")), ("Ninguno".to_string(), "2"));
        assert_eq!(o.valor(d, "Apocalypse", &elegidas), "30");
        assert_eq!(o.buscar("POBLACION").len(), 0);
        assert_eq!(o.buscar("dias").iter().map(|(p, r)| (*p, r.clave.as_str())).collect::<Vec<_>>(), [("Mundo", "Dias")]);
    }

    #[test]
    fn solo_vale_lo_que_el_juego_admite() {
        let o = Ofertas::leer(DICHO);
        let vale = |clave: &str, v: &str| regla(&o, clave).vale(v);
        assert_eq!(vale("Dias", "250").as_deref(), Some("100"));
        assert!(vale("Dias", "1,5").is_none() && vale("Dias", "x").is_none() && vale("Fuego", "quizas").is_none());
        assert_eq!(vale("ZombieConfig.PopulationMultiplier", " 1,25 ").as_deref(), Some("1.25"));
        assert_eq!(vale("Lista", "Base.Hat").as_deref(), Some("Base.Hat"));
        let m = regla(&o, "ZombieConfig.PopulationMultiplier");
        assert_eq!((m.dice("1.60"), m.dice("0.65")), ("Muy alta".to_string(), "0,65".to_string()));
        assert_eq!(regla(&o, "Fuego").dice("true"), "Sí");
    }

    #[test]
    #[cfg(unix)]
    fn una_pregunta_que_se_deja_no_sigue_en_marcha() {
        use std::os::unix::fs::PermissionsExt;
        let c = crate::pruebas::carpeta("preguntar");
        let motor = c.join("motor.sh");
        std::fs::write(&motor, "#!/bin/sh\ntouch \"$2/empieza\"\nexec sleep 60\n").unwrap();
        std::fs::set_permissions(&motor, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (a, dicho) = channel();
        let hijo = Arc::new(Mutex::new(Hijo::AunNo));
        let (suyo, donde) = (hijo.clone(), c.clone());
        let hilo = std::thread::spawn(move || a.send(pedir(&motor, &donde, &suyo)));
        while !c.join("empieza").exists() {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let antes = std::time::Instant::now();
        drop(Pregunta { dicho, hijo });
        let _ = hilo.join().unwrap();
        assert!(antes.elapsed().as_secs() < 30);
    }
}
