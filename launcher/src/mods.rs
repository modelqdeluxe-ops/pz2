//! Los mods: qué hay instalado, qué está activo y en qué orden se carga.
//!
//! El juego manda: un mod es una carpeta con su `mod.info`, y los activos para las partidas nuevas
//! están en `<datos>/mods/default.txt`; los de cada partida, en su `mods.txt`.
pub mod catalogo;
pub mod imagenes;
pub mod taller;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// La versión del juego más alta para la que se mira la carpeta de un mod (`42.13`, `42.20`…).
const VERSION_MAX: (u32, u32) = (42, 999);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mod {
    pub id: String,
    pub nombre: String,
    /// El artículo del Workshop que lo trae.
    pub articulo: u64,
    requiere: Vec<String>,
    despues_de: Vec<String>,
    antes_de: Vec<String>,
    incompatible: Vec<String>,
}

/// `42.13` en el nombre de una carpeta.
fn version(nombre: &str) -> Option<(u32, u32)> {
    let mut partes = nombre.splitn(2, '.');
    let mayor = partes.next()?.parse().ok()?;
    let menor = match partes.next() {
        Some(p) => p.parse().ok()?,
        None => 0,
    };
    Some((mayor, menor))
}

/// Una lista de mods separados por comas; el juego les pone delante una barra que no es del nombre.
fn lista(valor: &str) -> Vec<String> {
    valor.split(',').map(|s| s.trim().trim_start_matches('\\').to_string()).filter(|s| !s.is_empty()).collect()
}

/// El mod de una carpeta: su `mod.info` está en la de la versión más alta o, si no, en `common`.
fn leer(carpeta: &Path, articulo: u64) -> Option<Mod> {
    let de_version = std::fs::read_dir(carpeta)
        .ok()?
        .flatten()
        .filter_map(|e| Some((version(e.file_name().to_str()?)?, e.path())))
        .filter(|(v, _)| (42, 0) <= *v && *v <= VERSION_MAX)
        .max()
        .map(|(_, p)| p);
    let texto = de_version
        .into_iter()
        .chain([carpeta.join("common")])
        .find_map(|c| std::fs::read(c.join("mod.info")).ok())?;
    let mut m = Mod { articulo, ..Mod::default() };
    for linea in String::from_utf8_lossy(&texto).lines() {
        let Some((clave, valor)) = linea.split_once('=') else { continue };
        let valor = valor.trim();
        match clave.trim() {
            "id" => m.id = valor.to_string(),
            "name" => m.nombre = valor.to_string(),
            "require" => m.requiere = lista(valor),
            "loadModAfter" => m.despues_de = lista(valor),
            "loadModBefore" => m.antes_de = lista(valor),
            "incompatible" => m.incompatible = lista(valor),
            _ => {}
        }
    }
    (!m.id.is_empty()).then_some(m)
}

/// Lo que hay en unas carpetas del Workshop (`…/content/108600`): cada artículo con sus mods.
pub fn instalados(carpetas: &[PathBuf]) -> BTreeMap<u64, Vec<Mod>> {
    let mut hay = BTreeMap::new();
    for carpeta in carpetas {
        for a in std::fs::read_dir(carpeta).into_iter().flatten().flatten() {
            let Some(id) = a.file_name().to_str().and_then(|n| n.parse::<u64>().ok()) else { continue };
            let mut mods: Vec<Mod> = std::fs::read_dir(a.path().join("mods"))
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|m| leer(&m.path(), id))
                .collect();
            mods.sort_by(|a, b| a.id.cmp(&b.id));
            if !mods.is_empty() {
                // El primero manda: también es el que coge el motor.
                hay.entry(id).or_insert(mods);
            }
        }
    }
    hay
}

fn esta(hay: &BTreeMap<u64, Vec<Mod>>, id: &str) -> bool {
    hay.values().flatten().any(|m| m.id == id)
}

/// Los mods de un artículo que se activan con él.
fn los_que_se_activan<'a>(hay: &BTreeMap<u64, Vec<Mod>>, id: u64, mods: &'a [Mod]) -> Vec<&'a Mod> {
    let elegidos = catalogo::de(id).map_or(&[][..], |f| f.activa);
    let quedan: Vec<&Mod> = mods.iter().filter(|m| elegidos.contains(&m.id.as_str())).collect();
    if !quedan.is_empty() {
        return quedan;
    }
    // Un artículo puede traer varias versiones de lo mismo que no van juntas, y añadidos para otros
    // mods que no están: van los que se pueden cargar, y de los que chocan, el primero.
    let completo = |m: &&Mod| m.requiere.iter().all(|r| esta(hay, r));
    let se_puede = mods.iter().any(|m| completo(&m));
    let mut van: Vec<&Mod> = Vec::new();
    for m in mods.iter().filter(|m| !se_puede || completo(m)) {
        if !van.iter().any(|v| v.incompatible.contains(&m.id) || m.incompatible.contains(&v.id)) {
            van.push(m);
        }
    }
    van
}

/// Activa un artículo y lo que sus mods necesiten, o lo desactiva junto con lo que dependa de él.
/// Devuelve los activos ya en orden.
pub fn cambiar(hay: &BTreeMap<u64, Vec<Mod>>, activos: &[String], articulo: u64, si: bool) -> Vec<String> {
    let todos: Vec<&Mod> = hay.values().flatten().collect();
    let de = |id: &str| todos.iter().find(|m| m.id == id);
    let Some(suyos) = hay.get(&articulo) else { return activos.to_vec() };
    let mut quedan = activos.to_vec();
    if si {
        let mut faltan: Vec<String> = los_que_se_activan(hay, articulo, suyos).iter().map(|m| m.id.clone()).collect();
        while let Some(id) = faltan.pop() {
            if quedan.contains(&id) {
                continue;
            }
            if let Some(m) = de(&id) {
                quedan.retain(|otro| !m.incompatible.contains(otro));
                faltan.extend(m.requiere.iter().cloned());
                quedan.push(id);
            }
        }
    } else {
        let mut fuera: Vec<String> = suyos.iter().map(|m| m.id.clone()).collect();
        while let Some(id) = fuera.pop() {
            quedan.retain(|q| *q != id);
            fuera.extend(quedan.iter().filter(|q| de(q).is_some_and(|m| m.requiere.contains(&id))).cloned());
        }
    }
    ordenar(hay, &quedan)
}

/// Lo que le falta a un artículo instalado para funcionar.
pub fn le_falta(hay: &BTreeMap<u64, Vec<Mod>>, articulo: u64) -> Vec<String> {
    let Some(suyos) = hay.get(&articulo) else { return Vec::new() };
    let mut faltan: Vec<String> =
        los_que_se_activan(hay, articulo, suyos).iter().flat_map(|m| &m.requiere).filter(|r| !esta(hay, r)).cloned().collect();
    faltan.sort();
    faltan.dedup();
    faltan
}

/// Lo que piden los mods de un artículo, se activen o no, y no está.
pub fn pide_y_no_esta(hay: &BTreeMap<u64, Vec<Mod>>, articulo: u64) -> Vec<String> {
    hay.get(&articulo).into_iter().flatten().flat_map(|m| &m.requiere).filter(|r| !esta(hay, r)).cloned().collect()
}

/// El orden de carga: cada mod después de los que necesita y de los que pide ir detrás. Lo que da
/// igual se queda como estaba. Los que no estén instalados van al final, sin tocarlos.
pub fn ordenar(hay: &BTreeMap<u64, Vec<Mod>>, activos: &[String]) -> Vec<String> {
    let de = |id: &str| hay.values().flatten().find(|m| m.id == id);
    let antes = |id: &str| -> Vec<String> {
        let Some(m) = de(id) else { return Vec::new() };
        let mut a: Vec<String> = m.requiere.iter().chain(&m.despues_de).cloned().collect();
        a.extend(activos.iter().filter(|o| de(o).is_some_and(|o| o.antes_de.iter().any(|x| x == id))).cloned());
        a.retain(|x| activos.contains(x) && x != id);
        a
    };
    let mut hechos: Vec<String> = Vec::new();
    // Dos mods que se piden el uno al otro no pueden dar vueltas sin fin: se recuerda por dónde se va.
    fn poner(id: &str, antes: &dyn Fn(&str) -> Vec<String>, camino: &mut Vec<String>, hechos: &mut Vec<String>) {
        if hechos.iter().any(|h| h == id) || camino.iter().any(|c| c == id) {
            return;
        }
        camino.push(id.to_string());
        for a in antes(id) {
            poner(&a, antes, camino, hechos);
        }
        camino.pop();
        hechos.push(id.to_string());
    }
    let (instalados, otros): (Vec<&String>, Vec<&String>) = activos.iter().partition(|id| de(id).is_some());
    for id in instalados.into_iter().chain(otros) {
        poner(id, &antes, &mut Vec::new(), &mut hechos);
    }
    hechos
}

/// Una lista de mods del juego: los mods y el orden de los mapas.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Activos {
    pub mods: Vec<String>,
    mapas: Vec<String>,
}

impl Activos {
    pub fn solo_mods(mods: Vec<String>) -> Self {
        Self { mods, mapas: Vec::new() }
    }

    fn ruta(datos: &Path) -> PathBuf {
        datos.join("mods").join("default.txt")
    }

    /// La primera vez que el juego abre en una carpeta sin esta señal, vacía la lista: así aparta los mods de
    /// versiones viejas. Quien activa mods aquí antes de su primera partida los perdería.
    fn senal(datos: &Path) -> PathBuf {
        datos.join("mods").join("reset-mods-42_00.txt")
    }

    /// Los de las partidas nuevas: los que el juego cargaría.
    pub fn cargar(datos: &Path) -> Self {
        if !Self::senal(datos).exists() {
            return Self::default();
        }
        Self::leer(&Self::ruta(datos))
    }

    pub fn guardar(&self, datos: &Path) -> std::io::Result<()> {
        crate::rutas::escribir(&Self::ruta(datos), self.texto().as_bytes())?;
        let senal = Self::senal(datos);
        if !senal.exists() {
            crate::rutas::escribir(&senal, b"If this file does not exist, default.txt will be reset to empty (no mods active).")?;
        }
        Ok(())
    }

    /// Los de una partida guardada.
    pub fn de_partida(carpeta: &Path) -> Self {
        Self::leer(&carpeta.join("mods.txt"))
    }

    pub fn guardar_en_partida(&self, carpeta: &Path) -> std::io::Result<()> {
        crate::rutas::escribir(&carpeta.join("mods.txt"), self.texto().as_bytes())
    }

    fn leer(ruta: &Path) -> Self {
        let texto = std::fs::read(ruta).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let mut a = Self::default();
        // Uno por línea, como lo escribe el juego: hay mapas con una coma en el nombre.
        for linea in texto.lines() {
            let Some((clave, valor)) = linea.split_once('=') else { continue };
            let valor = valor.trim().trim_end_matches(',').trim_start_matches('\\').to_string();
            match clave.trim() {
                "mod" if !valor.is_empty() => a.mods.push(valor),
                "map" if !valor.is_empty() => a.mapas.push(valor),
                _ => {}
            }
        }
        a
    }

    fn texto(&self) -> String {
        let bloque = |nombre: &str, clave: &str, cosas: &[String]| {
            let dentro: String = cosas.iter().map(|c| format!("    {clave} = {c},\n")).collect();
            format!("{nombre}\n{{\n{dentro}}}\n")
        };
        format!("VERSION = 1,\n\n{}\n{}", bloque("mods", "mod", &self.mods), bloque("maps", "map", &self.mapas))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `articulo/mods/<carpeta>/<version>/mod.info`.
    fn poner(base: &Path, articulo: u64, carpeta: &str, version: &str, info: &str) {
        let c = base.join(articulo.to_string()).join("mods").join(carpeta).join(version);
        std::fs::create_dir_all(&c).unwrap();
        std::fs::write(c.join("mod.info"), info).unwrap();
    }

    fn ids(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    fn ejemplo(nombre: &str) -> BTreeMap<u64, Vec<Mod>> {
        let base = crate::pruebas::carpeta(nombre);
        poner(&base, 1, "Coche", "42.0", "name=Viejo\nid=coche\nrequire=\\nada\n");
        poner(&base, 1, "Coche", "42.13", "name=Coche\r\nid=coche\r\nrequire=\\libreria, \\ruedas\r\nversionMin=42.13\r\n");
        poner(&base, 2, "Lib", "common", "name=Librería\nid=libreria\n");
        poner(&base, 2, "Ruedas", "42", "name=Ruedas\nid=ruedas\nrequire=libreria\n");
        poner(&base, 3, "Primero", "42", "name=Primero\nid=primero\nloadModBefore=\\libreria\nincompatible=\\malo\n");
        poner(&base, 4, "Malo", "42", "name=Malo\nid=malo\nrequire=\\no_existe\nloadModAfter=\\coche\n");
        std::fs::create_dir_all(base.join("5/mods/Vacio/media")).unwrap();
        std::fs::create_dir_all(base.join("no es un numero")).unwrap();
        instalados(&[base, PathBuf::from("/no/existe")])
    }

    #[test]
    fn lee_la_carpeta_de_la_version_mas_alta() {
        let hay = ejemplo("mods-leer");
        assert_eq!(hay.keys().copied().collect::<Vec<_>>(), [1, 2, 3, 4]);
        assert_eq!((hay[&1][0].nombre.as_str(), hay[&1][0].requiere.clone()), ("Coche", ids(&["libreria", "ruedas"])));
        assert_eq!(hay[&2].len(), 2);
        assert_eq!(le_falta(&hay, 4), ["no_existe"]);
        assert!(le_falta(&hay, 1).is_empty());
    }

    #[test]
    fn activa_lo_que_hace_falta_y_en_orden() {
        let hay = ejemplo("mods-orden");
        let con_coche = cambiar(&hay, &[], 1, true);
        assert_eq!(con_coche, ids(&["libreria", "ruedas", "coche"]));
        // «primero» pide ir antes que la librería, aunque se active después.
        let con_dos = cambiar(&hay, &con_coche, 3, true);
        assert_eq!(con_dos, ids(&["primero", "libreria", "ruedas", "coche"]));
        // Lo que no está instalado se queda, al final.
        assert_eq!(ordenar(&hay, &ids(&["otro", "coche", "libreria"])), ids(&["libreria", "coche", "otro"]));
        // Sin la librería no hay nada que la use.
        assert_eq!(cambiar(&hay, &con_dos, 2, false), ids(&["primero"]));
        // Los incompatibles no van juntos.
        assert_eq!(cambiar(&hay, &ids(&["malo"]), 3, true), ids(&["primero"]));
        assert_eq!(cambiar(&hay, &con_dos, 99, true), con_dos);
    }

    #[test]
    fn de_un_articulo_con_varios_van_los_que_pueden_ir_juntos() {
        let base = crate::pruebas::carpeta("mods-varios");
        poner(&base, 1, "Todo", "42", "id=a_todo\nincompatible=\\b_solo_menus\n");
        poner(&base, 1, "Menus", "42", "id=b_solo_menus\nincompatible=\\a_todo\n");
        poner(&base, 1, "Parche", "42", "id=c_parche\nrequire=\\otro\n");
        let mut hay = instalados(&[base.clone()]);
        assert_eq!(cambiar(&hay, &[], 1, true), ids(&["a_todo"]));
        // No le falta nada para funcionar, pero hay más que buscar.
        assert!(le_falta(&hay, 1).is_empty() && pide_y_no_esta(&hay, 1) == ["otro"]);
        poner(&base, 2, "Otro", "42", "id=otro\n");
        hay = instalados(&[base]);
        let mut van = cambiar(&hay, &[], 1, true);
        van.sort();
        assert_eq!(van, ids(&["a_todo", "c_parche", "otro"]));
        assert!(pide_y_no_esta(&hay, 1).is_empty());
    }

    #[test]
    fn dos_que_se_piden_el_uno_al_otro_no_se_atascan() {
        let base = crate::pruebas::carpeta("mods-vuelta");
        poner(&base, 1, "A", "42", "id=a\nrequire=b\n");
        poner(&base, 2, "B", "42", "id=b\nrequire=a\n");
        let hay = instalados(&[base]);
        assert_eq!(cambiar(&hay, &[], 1, true).len(), 2);
        assert!(cambiar(&hay, &ids(&["a", "b"]), 2, false).is_empty());
    }

    #[test]
    fn la_lista_del_juego_va_y_vuelve() {
        let datos = crate::pruebas::carpeta("mods-lista");
        std::fs::create_dir_all(datos.join("mods")).unwrap();
        // Como la escribe el juego.
        std::fs::write(
            datos.join("mods/default.txt"),
            "VERSION = 1,\r\n\r\nmods\r\n{\r\n    mod = \\uno,\r\n    mod = dos tres,\r\n}\r\n\r\nmaps\r\n{\r\n    map = Muldraugh, KY,\r\n}\r\n",
        )
        .unwrap();
        // Sin la señal del juego, esa lista es de una versión vieja y el juego la vaciaría.
        assert_eq!(Activos::cargar(&datos), Activos::default());
        std::fs::write(datos.join("mods/reset-mods-42_00.txt"), "").unwrap();
        let mut a = Activos::cargar(&datos);
        assert_eq!((a.mods.clone(), a.mapas.clone()), (ids(&["uno", "dos tres"]), ids(&["Muldraugh, KY"])));
        a.mods.push("cuatro".into());
        a.guardar(&datos).unwrap();
        assert_eq!(Activos::cargar(&datos), a);
        // Y en una carpeta nueva, la señal queda puesta: la primera partida lleva los mods.
        let nueva = datos.join("nueva");
        assert_eq!(Activos::cargar(&nueva), Activos::default());
        a.guardar(&nueva).unwrap();
        assert!(nueva.join("mods/reset-mods-42_00.txt").exists());
        assert_eq!(Activos::cargar(&nueva), a);
    }
}
