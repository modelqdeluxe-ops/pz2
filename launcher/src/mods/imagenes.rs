//! La imagen que puso el autor de cada mod en su página de Steam. Se bajan en pequeño la primera vez que se
//! enseñan y se guardan en la carpeta del launcher: aquí no viene ninguna.
use crate::rutas;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// De lado, en puntos: el doble de como se enseñan, para las pantallas con aumento.
const LADO: u32 = 192;
/// Ninguna en pequeño llega a tanto.
const MAXIMO: u64 = 4 << 20;
/// Las que se bajan a la vez.
const HILOS: usize = 4;
/// Pasado este tiempo se vuelve a pedir, por si el autor la ha cambiado.
const CADUCA: Duration = Duration::from_secs(30 * 24 * 3600);

#[derive(Default)]
pub struct Imagenes {
    hay: BTreeMap<u64, PathBuf>,
    llegan: Vec<Receiver<(u64, PathBuf)>>,
    /// Las que ya se han pedido en esta sesión: la que falla no se pide sin parar.
    pedidas: BTreeSet<u64>,
}

impl Imagenes {
    pub fn de(&self, id: u64) -> Option<&Path> {
        self.hay.get(&id).map(PathBuf::as_path)
    }

    /// Pide las que falten, sin hacer esperar a la ventana.
    pub fn pedir(&mut self, ids: impl Iterator<Item = u64>) {
        let carpeta = carpeta();
        let mut faltan = Vec::new();
        for id in ids {
            if !self.pedidas.insert(id) {
                continue;
            }
            let ruta = carpeta.join(format!("{id}.jpg"));
            let vieja = caducada(&ruta);
            if vieja != Some(false) {
                faltan.push(id);
            }
            if vieja.is_some() {
                self.hay.insert(id, ruta);
            }
        }
        if !faltan.is_empty() {
            let (a, llegan) = channel();
            self.llegan.push(llegan);
            std::thread::spawn(move || bajar(&faltan, &carpeta, &a));
        }
    }

    /// Las que acaban de llegar. Devuelve si hay algo nuevo que dibujar.
    pub fn atender(&mut self) -> bool {
        let nuevas: Vec<(u64, PathBuf)> = self.llegan.iter().flat_map(|l| l.try_iter()).collect();
        let hay = !nuevas.is_empty();
        self.hay.extend(nuevas);
        hay
    }
}

fn carpeta() -> PathBuf {
    rutas::launcher().join("imagenes")
}

/// Si la guardada ya tiene sus días. `None`: no hay ninguna.
fn caducada(ruta: &Path) -> Option<bool> {
    let hecha = std::fs::metadata(ruta).ok()?.modified().ok()?;
    Some(hecha.elapsed().is_ok_and(|hace| hace > CADUCA))
}

fn bajar(ids: &[u64], carpeta: &Path, a: &Sender<(u64, PathBuf)>) {
    let Some(json) = super::taller::fichas_de_steam(ids) else { return };
    let cola = Arc::new(Mutex::new(direcciones(&json)));
    let hilos: Vec<_> = (0..HILOS)
        .map(|_| {
            let (cola, carpeta, a) = (cola.clone(), carpeta.to_path_buf(), a.clone());
            std::thread::spawn(move || {
                let red = ureq::AgentBuilder::new()
                    .timeout_connect(Duration::from_secs(8))
                    .timeout_read(Duration::from_secs(20))
                    .user_agent("majestic-z-launcher")
                    .build();
                while let Some((id, direccion)) = cola.lock().ok().and_then(|mut c| c.pop()) {
                    let ruta = carpeta.join(format!("{id}.jpg"));
                    let bien = una(&red, &direccion).is_some_and(|foto| rutas::escribir(&ruta, &foto).is_ok());
                    if bien && a.send((id, ruta)).is_err() {
                        return;
                    }
                }
            })
        })
        .collect();
    for h in hilos {
        let _ = h.join();
    }
}

fn una(red: &ureq::Agent, direccion: &str) -> Option<Vec<u8>> {
    let mut foto = Vec::new();
    red.get(direccion).call().ok()?.into_reader().take(MAXIMO).read_to_end(&mut foto).ok()?;
    if foto.starts_with(b"GIF8") {
        return quieta(&foto);
    }
    es_jpg(&foto).then_some(foto)
}

/// La primera imagen de un GIF, para que no se mueva en la lista.
fn quieta(gif: &[u8]) -> Option<Vec<u8>> {
    let tabla = |marcas: u8| if marcas & 0x80 == 0 { 0 } else { 3 << ((marcas & 7) + 1) };
    // Trozos con su largo delante, hasta el vacío.
    let trozos = |mut en: usize| loop {
        let largo = *gif.get(en)? as usize;
        en += largo + 1;
        if largo == 0 {
            return Some(en);
        }
    };
    let mut en = 13 + tabla(*gif.get(10)?);
    loop {
        match gif.get(en)? {
            0x21 => en = trozos(en + 2)?,
            0x2c => {
                let fin = trozos(en + 11 + tabla(*gif.get(en + 9)?))?;
                let mut una = gif.get(..fin)?.to_vec();
                una.push(0x3b);
                return Some(una);
            }
            _ => return None,
        }
    }
}

fn es_jpg(foto: &[u8]) -> bool {
    foto.starts_with(&[0xff, 0xd8, 0xff]) && foto.ends_with(&[0xff, 0xd9])
}

/// Dónde está la imagen de cada artículo, pedida en pequeño: solo de los servidores de Steam.
fn direcciones(json: &str) -> Vec<(u64, String)> {
    let v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let articulos = v["response"]["publishedfiledetails"].as_array().cloned().unwrap_or_default();
    articulos
        .iter()
        .rev()
        .filter_map(|a| {
            let id = a["publishedfileid"].as_str()?.parse().ok()?;
            let limpia = a["preview_url"].as_str()?.split('?').next()?;
            let servidor = limpia.strip_prefix("https://")?.split('/').next()?;
            let de_steam = ["steamusercontent.com", "steamuserimages-a.akamaihd.net"].iter().any(|s| servidor == *s || servidor.ends_with(&format!(".{s}")));
            de_steam.then(|| (id, format!("{limpia}?imw={LADO}&imh={LADO}&ima=fit&impolicy=Letterbox&letterbox=false&output-format=jpeg")))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_pide_imagenes_a_steam_y_en_pequeno() {
        let json = r#"{"response":{"publishedfiledetails":[
            {"publishedfileid":"7","preview_url":"https://images.steamusercontent.com/ugc/1/A/?imw=5000"},
            {"publishedfileid":"8","preview_url":"https://otra.com/steamusercontent.com/a.png"},
            {"publishedfileid":"9","preview_url":"http://images.steamusercontent.com/ugc/1/A/"},
            {"publishedfileid":"10"}]}}"#;
        let d = direcciones(json);
        assert_eq!(d.len(), 1);
        assert!(d[0].0 == 7 && d[0].1.starts_with("https://images.steamusercontent.com/ugc/1/A/?imw=192&"), "{d:?}");
        assert!(direcciones("no es json").is_empty());
    }

    #[test]
    fn de_una_que_se_mueve_solo_la_primera() {
        let cabeza = [&b"GIF89a"[..], &[1, 0, 1, 0, 0x80, 0, 0], &[0, 0, 0, 255, 255, 255]].concat();
        let una = [&[0x21, 0xf9, 4, 0, 10, 0, 0, 0][..], &[0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 1, 0]].concat();
        let gif = [&cabeza[..], &una, &una, &una, &[0x3b]].concat();
        assert_eq!(super::quieta(&gif), Some([&cabeza[..], &una, &[0x3b]].concat()));
        assert_eq!(super::quieta(&gif[..30]), None);
    }

    #[test]
    fn lo_que_no_es_una_imagen_no_se_guarda() {
        assert!(es_jpg(&[0xff, 0xd8, 0xff, 0, 0xff, 0xd9]));
        assert!(!es_jpg(b"<html></html>") && !es_jpg(&[0xff, 0xd8, 0xff, 0]) && !es_jpg(&[]));
    }

    #[test]
    fn la_guardada_sale_sin_pedirla_otra_vez() {
        let base = crate::pruebas::carpeta("imagenes");
        let ruta = base.join("7.jpg");
        assert_eq!(caducada(&ruta), None);
        std::fs::write(&ruta, "x").unwrap();
        assert_eq!(caducada(&ruta), Some(false));
    }
}
