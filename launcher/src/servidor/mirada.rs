//! Cómo van los servidores: se les pregunta mientras se mira su página, y las órdenes que se les dan.
use super::control;
use crate::consumo::{ordenar, DeMod};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

/// Entre una pregunta y la siguiente.
const CADA: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Fase {
    #[default]
    Apagado,
    /// Encendido, con el mundo guardado hasta que entre alguien.
    Descansa,
    Abriendo,
    Abierto,
    Cerrando,
    /// Se cayó y se volverá a abrir.
    Caido,
    Volviendo,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Jugador {
    pub nombre: String,
    pub ping: String,
}

/// Lo que cuenta de sí uno encendido.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Estado {
    pub fase: Fase,
    pub encendido: u64,
    pub jugadores: Vec<Jugador>,
    /// Lo que consume cada mod.
    pub mods: Vec<DeMod>,
    pub plazas: u32,
    /// Cómo está el camino desde fuera: «abierta», «a mano»…
    pub salida: String,
    /// Sus direcciones en casa y desde fuera, y el código para entrar.
    pub aqui: String,
    pub fuera: String,
    pub codigo: String,
    pub puerto: u16,
    /// Por qué se cayó la última vez, y cuándo se vuelve a abrir.
    pub fallo: String,
    pub abre_en: u64,
    pub copiando: bool,
    pub copia_fallida: String,
    /// En bytes, con lo de quien lo vigila.
    pub memoria: u64,
    /// De un hilo, en tanto por ciento.
    pub procesador: f32,
    pub vueltas: f32,
    pub ms: f32,
    pub dia: String,
    pub hora: String,
    pub parado: bool,
}

impl Estado {
    pub fn leer(lineas: &[String]) -> Self {
        let mut e = Self::default();
        for l in lineas {
            let Some((clave, valor)) = l.split_once('\t') else { continue };
            let numero = || valor.parse().unwrap_or(0.);
            let texto = || valor.to_string();
            match clave {
                "fase" => {
                    e.fase = match valor {
                        "reposo" => Fase::Descansa,
                        "abriendo" => Fase::Abriendo,
                        "abierto" => Fase::Abierto,
                        "cerrando" => Fase::Cerrando,
                        "caido" => Fase::Caido,
                        "volviendo" => Fase::Volviendo,
                        _ => Fase::Apagado,
                    }
                }
                "encendido" => e.encendido = numero() as u64,
                "puerto" => e.puerto = numero() as u16,
                "plazas" => e.plazas = numero() as u32,
                "salida" => e.salida = texto(),
                "aqui" => e.aqui = texto(),
                "fuera" => e.fuera = texto(),
                "codigo" => e.codigo = texto(),
                "fallo" => e.fallo = texto(),
                "abre_en" => e.abre_en = numero() as u64,
                "copiando" => e.copiando = true,
                "copia_fallida" => e.copia_fallida = texto(),
                "memoria" | "memoria_propia" => e.memoria += numero() as u64,
                "procesador" => e.procesador = numero() as f32,
                "vueltas" => e.vueltas = numero() as f32,
                "ms" => e.ms = numero() as f32,
                "dia" => e.dia = texto(),
                "hora" => e.hora = texto(),
                "parado" => e.parado = valor == "si",
                "jugador" => {
                    let mut partes = valor.split('\t');
                    e.jugadores.push(Jugador { nombre: partes.next().unwrap_or_default().into(), ping: partes.next().unwrap_or_default().into() });
                }
                "mod" => e.mods.extend(DeMod::leer(valor)),
                _ => {}
            }
        }
        ordenar(&mut e.mods);
        e
    }
}

/// Una línea de su registro. Las señaladas son las que se entienden sin saber de esto.
#[derive(Clone, Debug, PartialEq)]
pub struct Linea {
    pub numero: u64,
    pub importante: bool,
    pub texto: String,
}

fn linea(l: &str) -> Option<Linea> {
    let mut partes = l.splitn(3, '\t');
    Some(Linea { numero: partes.next()?.parse().ok()?, importante: partes.next()? == "*", texto: partes.next()?.to_string() })
}

pub enum Noticia {
    /// `None` si está apagado.
    Estado(PathBuf, Option<Box<Estado>>),
    /// Lo nuevo de su registro.
    Registro(PathBuf, Vec<Linea>),
    /// Una orden que no ha podido ser.
    Mal(String),
}

enum Pide {
    /// A quién se mira de cerca, y desde qué línea de su registro.
    Mirar(Option<PathBuf>),
    Orden { carpeta: PathBuf, orden: String, si_no: String },
}

/// Quien pregunta. Al soltarla, deja de preguntar.
pub struct Mirada {
    pide: Sender<Pide>,
    pub noticias: Receiver<Noticia>,
}

impl Mirada {
    pub fn empezar(todos: Vec<PathBuf>) -> Self {
        let (pide, pedidos) = channel();
        let (cuenta, noticias) = channel();
        std::thread::spawn(move || preguntar(&todos, &pedidos, &cuenta));
        Self { pide, noticias }
    }

    pub fn mirar(&self, carpeta: Option<PathBuf>) {
        let _ = self.pide.send(Pide::Mirar(carpeta));
    }

    /// `si_no`: lo que se le dice al jugador si el servidor no puede hacerlo ahora.
    pub fn ordenar(&self, carpeta: &Path, orden: String, si_no: &str) {
        let _ = self.pide.send(Pide::Orden { carpeta: carpeta.into(), orden, si_no: si_no.into() });
    }
}

fn preguntar(todos: &[PathBuf], pedidos: &Receiver<Pide>, cuenta: &Sender<Noticia>) {
    let mut cerca: Option<PathBuf> = None;
    let mut ultima = 0;
    loop {
        for c in todos {
            let estado = control::ask(c, "estado").ok().map(|l| Box::new(Estado::leer(&l)));
            let encendido = estado.is_some();
            if cuenta.send(Noticia::Estado(c.clone(), estado)).is_err() {
                return;
            }
            if encendido && cerca.as_ref() == Some(c) {
                let dichas: Vec<Linea> = control::ask(c, &format!("registro\t{ultima}")).unwrap_or_default().iter().filter_map(|l| linea(l)).collect();
                if let Some(l) = dichas.last() {
                    ultima = l.numero;
                    let _ = cuenta.send(Noticia::Registro(c.clone(), dichas));
                }
            } else if cerca.as_ref() == Some(c) {
                // Al volver a encenderse cuenta desde el principio.
                ultima = 0;
            }
        }
        // Una orden se atiende al llegar, y luego se mira en qué ha quedado.
        match pedidos.recv_timeout(CADA) {
            Ok(Pide::Mirar(c)) => {
                ultima = 0;
                cerca = c;
            }
            Ok(Pide::Orden { carpeta, orden, si_no }) => {
                let bien = control::ask(&carpeta, &orden).is_ok_and(|r| r.first().is_some_and(|l| l == "bien"));
                if !bien && !si_no.is_empty() {
                    let _ = cuenta.send(Noticia::Mal(si_no));
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn se_entiende_lo_que_cuenta() {
        let dice = "fase\tabierto\nencendido\t3700\npuerto\t16261\nplazas\t16\nsalida\ta mano\ncodigo\tAB-CD\nmemoria_propia\t1000\nmemoria\t5000\nprocesador\t1.5\nvueltas\t20.0\nms\t0.80\nparado\tno\njugador\tAna\t35\t10,20\njugador\tLuis\t?\t\nalgo nuevo\t1\nsuelta";
        let e = Estado::leer(&dice.lines().map(str::to_string).collect::<Vec<_>>());
        assert_eq!((e.fase, e.encendido, e.puerto, e.plazas, e.memoria), (Fase::Abierto, 3700, 16261, 16, 6000));
        assert_eq!((e.salida.as_str(), e.codigo.as_str(), e.procesador, e.parado), ("a mano", "AB-CD", 1.5, false));
        assert_eq!(e.jugadores, [Jugador { nombre: "Ana".into(), ping: "35".into() }, Jugador { nombre: "Luis".into(), ping: "?".into() }]);
        assert_eq!(linea("12\t*\tHa entrado\tAna").unwrap(), Linea { numero: 12, importante: true, texto: "Ha entrado\tAna".into() });
        assert!(linea("nada").is_none());
    }

    #[test]
    fn pregunta_y_manda() {
        let c = crate::pruebas::carpeta("mirada");
        let desk = control::Desk::open(&c, "secreto".into()).unwrap();
        std::thread::spawn(move || {
            desk.attend(|orden| match orden {
                "estado" => vec!["fase\treposo".into()],
                "registro\t0" => vec!["1\t*\tEncendido".into(), "2\t-\tnada".into()],
                "apaga" => vec!["bien".into()],
                _ if orden.starts_with("registro") => Vec::new(),
                _ => vec!["no".into()],
            })
        });
        let apagado = c.join("otro");
        let m = Mirada::empezar(vec![c.clone(), apagado.clone()]);
        m.mirar(Some(c.clone()));
        m.ordenar(&c, "apaga".into(), "no se apaga");
        m.ordenar(&c, "copia".into(), "no se copia");
        let (mut descansa, mut esta_apagado, mut lineas) = (false, false, Vec::new());
        loop {
            match m.noticias.recv_timeout(Duration::from_secs(10)).expect("se queda callado") {
                Noticia::Estado(de, Some(e)) => descansa |= de == c && e.fase == Fase::Descansa,
                Noticia::Estado(de, None) => esta_apagado |= de == apagado,
                Noticia::Registro(_, l) => lineas.extend(l),
                Noticia::Mal(porque) => {
                    assert_eq!(porque, "no se copia");
                    break;
                }
            }
        }
        assert!(descansa && esta_apagado);
        assert_eq!(lineas.iter().map(|l| l.numero).collect::<Vec<_>>(), [1, 2]);
    }
}
