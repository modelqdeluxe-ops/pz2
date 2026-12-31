//! Los servidores de los amigos a los que se ha entrado: los apunta el juego al entrar, o el jugador a mano, y mientras se
//! miran se pregunta a cada uno si está encendido. Preguntar no despierta a uno que descansa.
use super::sign::{self, Friend, Sign};
use crate::mods::catalogo;
use crate::rutas;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

/// Entre una pregunta y la siguiente.
const CADA: Duration = Duration::from_secs(4);
/// Lo que se espera a que conteste, con tres intentos dentro.
const PACIENCIA: Duration = Duration::from_millis(2400);

pub fn listar() -> Vec<Friend> {
    sign::friends(&rutas::datos())
}

pub fn guardar(todos: &[Friend]) -> std::io::Result<()> {
    sign::keep_friends(&rutas::datos(), todos)
}

/// Con qué nombre entró este jugador la última vez.
pub fn mi_nombre(todos: &[Friend]) -> String {
    todos.iter().map(|f| f.player.clone()).find(|n| !n.is_empty()).unwrap_or_default()
}

/// Quien pregunta, uno por servidor para que uno apagado no haga esperar a los demás. Al soltarla, dejan de preguntar.
pub struct Vigia {
    /// La dirección, y lo que ha dicho; `None` si no contesta.
    pub luces: Receiver<(String, Option<Sign>)>,
    _sigue: Vec<Sender<()>>,
}

pub fn vigilar(direcciones: Vec<String>) -> Vigia {
    let (cuenta, luces) = channel();
    let sigue = direcciones.into_iter().map(|d| {
        let (sigue, basta) = channel::<()>();
        let cuenta = cuenta.clone();
        std::thread::spawn(move || loop {
            let luz = sign::find(&d).and_then(|donde| sign::look(donde, PACIENCIA));
            if cuenta.send((d.clone(), luz)).is_err() || basta.recv_timeout(CADA) != Err(RecvTimeoutError::Timeout) {
                break;
            }
        });
        sigue
    });
    let sigue = sigue.collect();
    Vigia { luces, _sigue: sigue }
}

/// Los mods con los que se juega en él. Uno que no los dice es de una versión de antes: el juego ya avisará.
pub fn sus_mods(direccion: String) -> Receiver<Result<Option<Vec<String>>, ()>> {
    let (a, dicho) = channel();
    std::thread::spawn(move || {
        let encendido = sign::find(&direccion).filter(|d| sign::look(*d, PACIENCIA).is_some());
        let _ = a.send(encendido.map(|d| sign::mods(d, PACIENCIA)).ok_or(()));
    });
    dicho
}

/// De los mods que faltan, los artículos de la lista que los traen, y los que no están en ella.
pub fn de_donde(faltan: &[String]) -> (Vec<u64>, Vec<String>) {
    let (mut articulos, mut sueltos) = (Vec::new(), Vec::new());
    for m in faltan {
        match catalogo::el_que_trae(m) {
            Some(a) if !articulos.contains(&a) => articulos.push(a),
            Some(_) => {}
            None => sueltos.push(m.clone()),
        }
    }
    (articulos, sueltos)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn se_sabe_si_esta_encendido() {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let encendido = socket.local_addr().unwrap().to_string();
        let apagado = {
            let otro = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
            otro.local_addr().unwrap().to_string()
        };
        std::thread::spawn(move || {
            let tablon = sign::Board::new(&Sign { name: "Casa".into(), playing: 1, room: 4, ..Sign::default() }, &["uno".into()]);
            let mut sitio = [0; 2048];
            while let Ok((n, de)) = socket.recv_from(&mut sitio) {
                let dice = tablon.answer(&sitio[..n]).map(<[u8]>::to_vec);
                let dice = dice.unwrap_or_else(|| [&[0x1c][..], &sitio[1..9], &[0; 8], &sitio[9..25], tablon.said()].concat());
                let _ = socket.send_to(&dice, de);
            }
        });
        let v = vigilar(vec![encendido.clone(), apagado.clone()]);
        let mut dichas: Vec<_> = (0..2).map(|_| v.luces.recv_timeout(Duration::from_secs(20)).unwrap()).collect();
        dichas.sort_by_key(|d| d.1.is_none());
        assert_eq!(dichas[0].0, encendido);
        assert_eq!(dichas[0].1.as_ref().map(|s| (s.name.as_str(), s.playing, s.room)), Some(("Casa", 1, 4)));
        assert_eq!(dichas[1], (apagado.clone(), None));
        assert_eq!(sus_mods(encendido).recv().unwrap(), Ok(Some(vec!["uno".to_string()])));
        assert_eq!(sus_mods(apagado).recv().unwrap(), Err(()));
    }

    #[test]
    fn lo_que_falta_se_busca_en_la_lista() {
        let faltan = ["damnlib", "uno-que-nadie-conoce", "Neat_Building", "damnlib"].map(String::from);
        let (articulos, sueltos) = de_donde(&faltan);
        assert_eq!((articulos, sueltos), (vec![3171167894, 3536052310], vec!["uno-que-nadie-conoce".to_string()]));
    }
}
