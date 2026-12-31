//! La página de los servidores: tener un mundo encendido mientras el launcher esté abierto, se juegue o no.
mod amigos;
mod crear;
mod partes;
mod reglas;

use super::campo::{Campo, Escrito};
use super::{con_icono, parrafo, Juego, Launcher};
use crate::ajustes::{Entrada, Inicio};
use crate::estilo::*;
use crate::mods::Activos;
use crate::servidor::mirada::{Estado, Fase, Linea, Mirada, Noticia};
use crate::servidor::ofertas::{self, Ofertas};
use crate::servidor::plan::{self, Plan};
use crate::servidor::{self, Copia, Suyo};
use crate::{motor, partidas};
use gpui::{div, prelude::*, px, ClipboardItem, Context, Div, Entity, FontWeight, ScrollHandle, SharedString, Window};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};

const LINEAS_MAX: usize = 1000;
/// Cuántas se dibujan: cada una se mide otra vez con cada repaso de la ventana. Las demás salen al copiarlo todo.
const LINEAS_A_LA_VISTA: usize = 150;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Parte {
    Resumen,
    Jugadores,
    Reglas,
    Mods,
    Copias,
    Registro,
    Ajustes,
}

impl Parte {
    const TODAS: [(Self, &'static str); 7] = [
        (Self::Resumen, "Resumen"),
        (Self::Jugadores, "Jugadores"),
        (Self::Reglas, "Reglas de la partida"),
        (Self::Mods, "Mods"),
        (Self::Copias, "Copias"),
        (Self::Registro, "Registro"),
        (Self::Ajustes, "Ajustes"),
    ];
}

#[derive(Default)]
pub struct Servidores {
    hay: Vec<Suyo>,
    estados: HashMap<PathBuf, Estado>,
    /// Se pregunta solo mientras se mira la página.
    mirada: Option<Mirada>,
    elegido: Option<PathBuf>,
    parte: Option<Parte>,
    /// El que se está creando y por dónde va.
    nuevo: Option<(Suyo, crear::Paso)>,
    /// Del que se mira, o del que se crea.
    reglas: BTreeMap<String, String>,
    mods: Activos,
    ofertas: Option<Ofertas>,
    preguntando: Option<ofertas::Pregunta>,
    /// Las que dijo el motor la última vez aún no se han leído.
    por_leer: bool,
    /// Con qué mods se preguntó.
    dichas_con: Vec<String>,
    hoja: usize,
    copias: Vec<Copia>,
    registro: VecDeque<Linea>,
    registro_scroll: ScrollHandle,
    /// Se quiere ver también lo que dice el motor.
    registro_entero: bool,
    /// En su registro se mira lo de los mods.
    registro_de_mods: bool,
    consumo_scroll: ScrollHandle,
    campos: HashMap<String, Entity<Campo>>,
    /// Lo que se ha pedido y falta confirmar.
    por_confirmar: Option<String>,
    amigos: amigos::Amigos,
    encendiendo: Vec<(PathBuf, Receiver<Result<(), String>>)>,
    /// Los mapas que ya se ofrecieron al que se crea.
    mapas_vistos: Vec<String>,
}

impl Servidores {
    /// El que se está mirando: el que se crea o el elegido.
    fn este(&self) -> Option<&Suyo> {
        match &self.nuevo {
            Some((s, _)) => Some(s),
            None => self.hay.iter().find(|s| Some(&s.carpeta) == self.elegido.as_ref()),
        }
    }

    fn estado(&self, carpeta: &Path) -> Option<&Estado> {
        self.estados.get(carpeta)
    }

    fn creando(&self) -> bool {
        self.nuevo.is_some()
    }

    /// Alguno encendido: el juego y él se reparten el ordenador.
    fn encendido(&self, carpeta: &Path) -> bool {
        self.estados.contains_key(carpeta)
    }
}

/// «3 h 20 min», «2 días».
fn tiempo(segundos: u64) -> String {
    match (segundos / 86_400, segundos / 3600 % 24, segundos / 60 % 60) {
        (0, 0, 0) => "menos de un minuto".into(),
        (0, 0, m) => format!("{m} min"),
        (0, h, m) => format!("{h} h {m:02} min"),
        (1, h, _) => format!("1 día y {h} h"),
        (d, ..) => format!("{d} días"),
    }
}

fn sitio(bytes: u64) -> String {
    let mb = bytes as f64 / f64::from(1 << 20);
    if mb >= 1000. {
        format!("{:.1} GB", mb / 1024.).replace('.', ",")
    } else {
        format!("{mb:.0} MB")
    }
}

/// Cómo está, para el jugador, y de qué color.
fn como_esta(e: Option<&Estado>, encendiendo: bool) -> (SharedString, u32) {
    let Some(e) = e else { return if encendiendo { ("Encendiéndose".into(), AMBAR) } else { ("Apagado".into(), TENUE) } };
    match e.fase {
        Fase::Apagado => ("Apagado".into(), TENUE),
        Fase::Descansa => ("Encendido, esperando jugadores".into(), VERDE),
        Fase::Abriendo => ("Abriendo el mundo".into(), AMBAR),
        Fase::Abierto => ("Encendido".into(), VERDE),
        Fase::Cerrando => ("Guardando y cerrando".into(), AMBAR),
        Fase::Caido => (if e.abre_en > 0 { format!("Se ha parado. Se vuelve a abrir solo en {} s", e.abre_en) } else { "Se ha parado".into() }.into(), ROJO),
        Fase::Volviendo => ("Volviendo a una copia".into(), AMBAR),
    }
}

impl Launcher {
    pub(super) fn abrir_servidores(&mut self) {
        self.mods.releer_aparte();
        self.releer_servidores();
        self.abrir_amigos();
        if self.servidores.elegido.is_none() {
            self.servidores.elegido = self.servidores.hay.first().map(|s| s.carpeta.clone());
        }
        self.mirar_servidor();
    }

    /// Al irse de la página ya no se pregunta nada.
    pub(super) fn dejar_servidores(&mut self, cx: &mut Context<Self>) {
        self.recoger_lo_escrito(cx);
        self.servidores.mirada = None;
        self.servidores.por_confirmar = None;
        self.dejar_amigos();
        self.servidores.campos.clear();
    }

    fn releer_servidores(&mut self) {
        let s = &mut self.servidores;
        s.hay = servidor::listar();
        if s.elegido.as_ref().is_some_and(|e| !s.hay.iter().any(|h| h.carpeta == *e)) {
            s.elegido = s.hay.first().map(|h| h.carpeta.clone());
        }
        s.mirada = (!s.hay.is_empty()).then(|| Mirada::empezar(s.hay.iter().map(|h| h.carpeta.clone()).collect()));
        s.estados.retain(|c, _| s.hay.iter().any(|h| h.carpeta == *c));
    }

    /// Lo del elegido: sus reglas, sus mods y lo que cuenta.
    fn mirar_servidor(&mut self) {
        let s = &mut self.servidores;
        s.campos.clear();
        s.registro.clear();
        s.por_confirmar = None;
        s.ofertas = None;
        s.preguntando = None;
        s.hoja = if s.creando() { reglas::DEL_MUNDO } else { 0 };
        let Some(este) = s.este().cloned() else { return };
        s.reglas = servidor::reglas(&este.carpeta);
        s.mods = Activos::cargar(&este.datos());
        // Las que tenga dichas son de los mods que llevaba: se leen al ir a verlas, y al cambiarlos se vuelven a pedir.
        s.dichas_con = s.mods.mods.clone();
        s.por_leer = true;
        s.copias = servidor::copias(&este.carpeta);
        if let (Some(m), false) = (&s.mirada, s.creando()) {
            m.mirar(Some(este.carpeta));
        }
    }

    /// Pregunta al motor qué se puede elegir, si no se sabe ya para estos mods.
    fn pedir_ofertas(&mut self) {
        let s = &mut self.servidores;
        let Some(este) = s.este() else { return };
        let al_dia = s.dichas_con == s.mods.mods;
        let leidas = (s.por_leer && al_dia).then(|| ofertas::dichas(&este.carpeta)).flatten();
        s.por_leer = false;
        if leidas.is_some() {
            s.ofertas = leidas;
            return;
        }
        if al_dia && (s.ofertas.is_some() || s.preguntando.is_some()) {
            return;
        }
        let carpeta = este.carpeta.clone();
        // La de antes se deja primero: las dos escriben en la misma carpeta.
        s.preguntando = None;
        s.preguntando = Some(ofertas::preguntar(carpeta));
        s.dichas_con = s.mods.mods.clone();
    }

    pub(super) fn atender_servidores(&mut self) -> bool {
        let mut algo = false;
        let mut mal = None;
        let s = &mut self.servidores;
        if let Some(p) = &s.preguntando {
            match p.dicho.try_recv() {
                Ok(Ok(o)) => {
                    s.con_mapas_nuevos(&o);
                    s.ofertas = Some(o);
                    s.preguntando = None;
                    s.hoja = if s.creando() { reglas::DEL_MUNDO } else { 0 };
                    algo = true;
                }
                Ok(Err(e)) => {
                    mal = Some(e);
                    s.preguntando = None;
                    s.dichas_con = vec!["ninguno".into()];
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => s.preguntando = None,
            }
        }
        s.encendiendo.retain(|(c, r)| match r.try_recv() {
            Ok(Err(e)) => {
                mal = Some(e);
                false
            }
            Ok(Ok(())) => true,
            Err(TryRecvError::Empty) => true,
            // Hasta que conteste.
            Err(TryRecvError::Disconnected) => !s.estados.contains_key(c) && s.mirada.is_some(),
        });
        let noticias: Vec<Noticia> = s.mirada.as_ref().map_or_else(Vec::new, |m| m.noticias.try_iter().collect());
        for n in noticias {
            match n {
                Noticia::Estado(c, Some(e)) => {
                    let antes = s.estados.insert(c.clone(), (*e).clone());
                    algo |= antes.as_ref() != Some(&*e);
                    // Acaba de hacerse una copia, o de volver a otra.
                    if antes.is_some_and(|a| a.copiando != e.copiando || a.fase != e.fase) && s.elegido.as_ref() == Some(&c) {
                        s.copias = servidor::copias(&c);
                    }
                }
                Noticia::Estado(c, None) => algo |= s.estados.remove(&c).is_some(),
                Noticia::Registro(c, lineas) => {
                    if s.elegido.as_ref() == Some(&c) {
                        // Encendido otra vez: empieza de nuevo.
                        if lineas.first().zip(s.registro.back()).is_some_and(|(n, v)| n.numero <= v.numero) {
                            s.registro.clear();
                        }
                        s.registro.extend(lineas);
                        let sobran = s.registro.len().saturating_sub(LINEAS_MAX);
                        s.registro.drain(..sobran);
                        s.registro_scroll.scroll_to_bottom();
                        algo = true;
                    }
                }
                Noticia::Mal(e) => mal = Some(e),
            }
        }
        if mal.is_some() {
            self.error = mal;
            algo = true;
        }
        algo && self.pagina == super::Pagina::Servidor
    }

    fn encender_servidor(&mut self, s: &Suyo) {
        let (a, hecho) = channel();
        let suyo = s.clone();
        std::thread::spawn(move || {
            let _ = a.send(servidor::encender(&suyo));
        });
        self.error = None;
        self.servidores.encendiendo.push((s.carpeta.clone(), hecho));
        self.servidores.registro.clear();
    }

    fn ordenar(&self, orden: impl Into<String>, si_no: &str) {
        if let (Some(m), Some(e)) = (&self.servidores.mirada, &self.servidores.elegido) {
            m.ordenar(e, orden.into(), si_no);
        }
    }

    /// Cambia algo del que se mira y lo guarda; si está encendido, se entera ahora.
    fn cambiar_plan(&mut self, f: impl FnOnce(&mut Plan)) {
        let s = &mut self.servidores;
        let mut este = match (&mut s.nuevo, &s.elegido) {
            (Some((n, _)), _) => Some(n),
            (None, Some(e)) => s.hay.iter_mut().find(|h| h.carpeta == *e),
            _ => None,
        };
        let Some(este) = este.as_mut() else { return };
        f(&mut este.plan);
        let guardado = este.guardar();
        let creando = s.nuevo.is_some();
        if let Err(e) = guardado {
            self.error = Some(format!("No se han podido guardar los cambios del servidor: {e}"));
        } else if !creando {
            self.ordenar("relee", "");
        }
    }

    /// Pide confirmar la primera vez; la segunda, dice que sí.
    fn seguro(&mut self, que: &str, cx: &mut Context<Self>) -> bool {
        cx.notify();
        let ya = self.servidores.por_confirmar.as_deref() == Some(que);
        self.servidores.por_confirmar = (!ya).then(|| que.to_string());
        ya
    }

    fn por_confirmar(&self, que: &str) -> bool {
        self.servidores.por_confirmar.as_deref() == Some(que)
    }

    /// El cuadro donde se escribe eso, hecho la primera vez que se ve.
    fn campo(&mut self, clave: &str, valor: &str, ejemplo: &str, largo: usize, window: &mut Window, cx: &mut Context<Self>) -> Entity<Campo> {
        if let Some(c) = self.servidores.campos.get(clave) {
            // Lo ha cambiado otra cosa: mientras se escribe en él no se le toca.
            if !c.read(cx).tiene_el_foco(window) && !clave.starts_with(SUELTO) && c.read(cx).texto() != valor {
                c.update(cx, |c, cx| c.poner(valor, cx));
            }
            return c.clone();
        }
        let nuevo = cx.new(|cx| Campo::new(valor, ejemplo.to_string(), largo, window, cx));
        let suya = clave.to_string();
        cx.subscribe_in(&nuevo, window, move |yo, c, e: &Escrito, window, cx| {
            let texto = c.read(cx).texto().to_string();
            yo.escrito(&suya, &texto, matches!(e, Escrito::Listo), window, cx);
            cx.notify();
        })
        .detach();
        self.servidores.campos.insert(clave.to_string(), nuevo.clone());
        nuevo
    }

    /// Lo que se estaba escribiendo cuenta aunque no se haya pulsado Intro: antes de cambiar de sitio.
    pub(super) fn recoger_lo_escrito(&mut self, cx: &mut Context<Self>) {
        let campos: Vec<(String, Entity<Campo>)> = self.servidores.campos.iter().filter(|(c, _)| !c.starts_with(SUELTO)).map(|(c, e)| (c.clone(), e.clone())).collect();
        for (clave, campo) in campos {
            if let Some(texto) = campo.update(cx, |c, _| c.recoger()) {
                self.poner_lo_escrito(&clave, texto.trim(), true);
            }
        }
    }

    fn escrito(&mut self, clave: &str, texto: &str, listo: bool, window: &mut Window, cx: &mut Context<Self>) {
        let escrito = texto.trim();
        match clave {
            "*permitir" | "*vetar" | "*ayudar" if listo && self.servidores.campos[clave].read(cx).tiene_el_foco(window) => self.apuntar(clave, cx),
            "*decir" if listo && !escrito.is_empty() && self.servidores.campos[clave].read(cx).tiene_el_foco(window) => {
                self.ordenar(format!("di\t{escrito}"), "El mundo tiene que estar abierto para decir algo.");
                self.servidores.campos[clave].update(cx, |c, cx| c.poner("", cx));
            }
            _ => self.poner_lo_escrito(clave, escrito, listo),
        }
    }

    fn poner_lo_escrito(&mut self, clave: &str, escrito: &str, listo: bool) {
        if let Some(regla) = clave.strip_prefix("regla:") {
            if listo {
                self.escribir_regla(regla, escrito);
            }
            return;
        }
        match clave {
            "nombre" if !escrito.is_empty() => self.cambiar_plan(|p| p.name = escrito.into()),
            "contrasena" => self.cambiar_plan(|p| p.password = escrito.into()),
            "semilla" => self.cambiar_plan(|p| p.seed = escrito.into()),
            "bienvenida" => self.cambiar_plan(|p| p.welcome = escrito.into()),
            "puerto" if listo => {
                if let Some(puerto) = escrito.parse().ok().filter(|p| *p >= 1024) {
                    self.cambiar_plan(|p| p.port = puerto);
                } else {
                    self.error = Some("El puerto tiene que ser un número entre 1024 y 65535.".into());
                }
            }
            _ => {}
        }
    }
}

/// Los cuadros que no enseñan nada del servidor: lo que se escribe en ellos es solo de quien escribe.
const SUELTO: char = '*';

// Lo que se ve.
impl Launcher {
    pub(super) fn pagina_servidor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if self.servidores.creando() {
            return self.pagina_de_crear(window, cx);
        }
        let Some(este) = self.servidores.este().cloned() else { return self.sin_servidores(window, cx) };
        let parte = self.servidores.parte.unwrap_or(Parte::Resumen);
        let contenido = match parte {
            Parte::Resumen => self.resumen(&este, cx),
            Parte::Jugadores => self.jugadores(&este, window, cx),
            Parte::Reglas => {
                self.pedir_ofertas();
                self.editor_de_reglas(window, cx)
            }
            Parte::Mods => self.mods_del_servidor(cx),
            Parte::Copias => self.copias_del_servidor(&este, cx),
            Parte::Registro => self.registro_del_servidor(window, cx),
            Parte::Ajustes => self.ajustes_del_servidor(&este, window, cx),
        };
        let partes = opciones().children(Parte::TODAS.into_iter().map(|(p, nombre)| {
            opcion(nombre, nombre, p == parte).on_click(cx.listener(move |yo, _, _, cx| {
                yo.recoger_lo_escrito(cx);
                yo.servidores.parte = Some(p);
                yo.servidores.por_confirmar = None;
                yo.servidores.campos.clear();
                cx.notify();
            }))
        }));
        let dice = "Tu mundo en línea: tus amigos entran cuando quieran, estés tú jugando o no.";
        let de_amigos = (parte == Parte::Resumen).then(|| self.servidores_de_amigos(window, cx));
        let todo = div().flex().flex_col().gap(px(16.)).child(self.lista_de_servidores(cx).flex_none()).child(div().flex().flex_none().child(partes)).child(contenido).children(de_amigos);
        if parte == Parte::Reglas {
            Self::hoja_fija("Servidor", dice, todo)
        } else {
            Self::hoja("servidor", "Servidor", dice, todo)
        }
    }

    fn sin_servidores(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let de_amigos = self.servidores_de_amigos(window, cx);
        let ventaja = |dibujo: &str, titulo: &'static str, dice: &'static str| {
            panel()
                .flex()
                .flex_col()
                .gap(px(10.))
                .p(px(20.))
                .child(caja_de_icono(dibujo, 42.))
                .child(titular(17.).child(titulo))
                .child(texto(13.5, FontWeight::NORMAL, SUAVE).line_height(px(20.)).child(dice))
        };
        let puede = self.juego.is_some() && !motor::falta();
        Self::hoja(
            "servidor",
            "Servidor",
            "Tu mundo en línea: tus amigos entran cuando quieran, estés tú jugando o no.",
            div()
                .flex()
                .flex_col()
                .gap(px(18.))
                .child(
                    div()
                        .grid()
                        .grid_cols(3)
                        .gap(px(14.))
                        .child(ventaja("rayo", "Encendido sin ti", "Sigue abierto aunque salgas del juego. Se apaga, con el mundo guardado, cuando tú lo dices o al cerrar el launcher."))
                        .child(ventaja("ajustes", "A tu manera", "Elige cómo se juega, las reglas y los mods al crearlo, y cámbialos cuando quieras."))
                        .child(ventaja("amigos", "Entrar es fácil", "Pásales tu IP y tu puerto a tus amigos. Entran desde su casa, solo con el juego y Majestic Z.")),
                )
                .child(
                    div().flex().child(
                        con_icono(boton("crear-servidor", Tono::Principal, 52.), "mas", Tono::Principal, "Crear mi servidor")
                            .when(!puede, |d| d.opacity(0.45).cursor_default())
                            .when(puede, |d| d.on_click(cx.listener(|yo, _, _, cx| yo.empezar_servidor(cx)))),
                    ),
                )
                .when(!puede, |d| d.child(texto(14., FontWeight::MEDIUM, SOBRE_ROJO).child("Antes hay que tener Project Zomboid instalado en este equipo.")))
                .child(de_amigos),
        )
    }

    /// Con uno solo no hay nada que elegir: su nombre y el botón de crear otro.
    fn lista_de_servidores(&self, cx: &mut Context<Self>) -> Div {
        let s = &self.servidores;
        let tarjetas = s.hay.iter().enumerate().map(|(i, h)| {
            let aqui = s.elegido.as_ref() == Some(&h.carpeta);
            let encendiendo = s.encendiendo.iter().any(|(c, _)| *c == h.carpeta);
            let (_, color) = como_esta(s.estado(&h.carpeta), encendiendo);
            let carpeta = h.carpeta.clone();
            div()
                .id(("servidor", i))
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(42.))
                .px(px(16.))
                .rounded(px(12.))
                .border_1()
                .cursor_pointer()
                .bg(if aqui { ca(VERDE, 0.12) } else { ca(PANEL, 0.86) })
                .border_color(if aqui { ca(VERDE, 0.4) } else { raya() })
                .child(div().size(px(8.)).rounded_full().bg(c(color)))
                .child(texto(14.5, FontWeight::SEMIBOLD, if aqui { TINTA } else { SUAVE }).child(h.plan.name.clone()))
                .on_click(cx.listener(move |yo, _, _, cx| {
                    yo.recoger_lo_escrito(cx);
                    yo.servidores.elegido = Some(carpeta.clone());
                    yo.mirar_servidor();
                    cx.notify();
                }))
        });
        div()
            .flex()
            .flex_wrap()
            .gap(px(10.))
            .children(tarjetas)
            .child(con_icono(boton("crear-otro", Tono::Normal, 42.), "mas", Tono::Normal, "Crear otro").on_click(cx.listener(|yo, _, _, cx| yo.empezar_servidor(cx))))
    }

    fn resumen(&self, este: &Suyo, cx: &mut Context<Self>) -> Div {
        let s = &self.servidores;
        let e = s.estado(&este.carpeta);
        let encendiendo = s.encendiendo.iter().any(|(c, _)| *c == este.carpeta);
        let (dice, color) = como_esta(e, encendiendo);
        let puede = !encendiendo && self.juego.is_some();
        let mandos = div().flex().flex_none().gap(px(10.)).map(|d| match e {
            None => {
                let suyo = este.clone();
                d.child(
                    con_icono(boton("encender", Tono::Principal, 50.), "rayo", Tono::Principal, "Encender")
                        .when(!puede, |d| d.opacity(0.45).cursor_default())
                        .when(puede, |d| {
                            d.on_click(cx.listener(move |yo, _, _, cx| {
                                yo.encender_servidor(&suyo);
                                cx.notify();
                            }))
                        }),
                )
            }
            Some(e) => {
                let seguro = self.por_confirmar("apagar");
                let hay_gente = !e.jugadores.is_empty();
                d.when(e.fase == Fase::Descansa, |d| {
                    d.child(boton("abrir-ya", Tono::Normal, 44.).child("Abrir el mundo ahora").on_click(cx.listener(|yo, _, _, _| yo.ordenar("abre", "Ahora no se puede abrir."))))
                })
                .when(e.fase == Fase::Abierto, |d| {
                    d.child(
                        con_icono(boton("reiniciar", Tono::Normal, 44.), "recargar", Tono::Normal, if self.por_confirmar("reiniciar") { "¿Seguro? Salen todos" } else { "Reiniciar" }).on_click(
                            cx.listener(move |yo, _, _, cx| {
                                if !hay_gente || yo.seguro("reiniciar", cx) {
                                    yo.ordenar("reinicia", "Ahora no se puede reiniciar.");
                                }
                            }),
                        ),
                    )
                })
                .child(
                    con_icono(boton("apagar", Tono::Peligro, 44.), "cerrar", Tono::Peligro, if seguro { "¿Seguro? Salen todos" } else { "Apagar" }).on_click(cx.listener(
                        move |yo, _, _, cx| {
                            if !hay_gente || yo.seguro("apagar", cx) {
                                yo.ordenar("apaga", "El servidor no responde.");
                            }
                        },
                    )),
                )
            }
        });
        let ficha = |titulo: &'static str, valor: String, nota: String| {
            panel()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(4.))
                .p(px(18.))
                .child(espaciado(titulo, 11., 1.4, LETRA, TENUE))
                .child(titular(22.).truncate().child(valor))
                .child(texto(13., FontWeight::NORMAL, SUAVE).line_height(px(18.)).child(nota))
        };
        let modo = modo_de(&este.plan.mode);
        let mut contenido = div().flex().flex_col().gap(px(14.)).child(
            panel()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(18.))
                .p(px(22.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .gap(px(6.))
                        .child(titular(26.).child(este.plan.name.clone()))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(9.))
                                .child(div().size(px(9.)).rounded_full().bg(c(color)))
                                .child(texto(15., FontWeight::SEMIBOLD, color).child(dice)),
                        )
                        .children(e.filter(|e| e.encendido > 0).map(|e| texto(13.5, FontWeight::NORMAL, TENUE).child(format!("{modo} · lleva encendido {}", tiempo(e.encendido))))),
                )
                .child(mandos),
        );
        if let Some(e) = e.filter(|e| !e.fallo.is_empty()) {
            contenido = contenido.child(aviso(format!("La última vez se paró por esto: {}", e.fallo), ROJO));
        }
        if let Some(e) = e {
            contenido = contenido.child(self.como_entrar(este, e, cx));
            let abierto = e.fase == Fase::Abierto;
            contenido = contenido.child(
                div()
                    .grid()
                    .grid_cols(3)
                    .gap(px(14.))
                    .child(ficha(
                        "Jugando",
                        format!("{} de {}", e.jugadores.len(), e.plazas),
                        if e.jugadores.is_empty() { "Nadie ahora mismo.".into() } else { e.jugadores.iter().map(|j| j.nombre.as_str()).collect::<Vec<_>>().join(", ") },
                    ))
                    .child(ficha(
                        "El mundo",
                        if abierto { format!("Día {} · {}", e.dia, e.hora) } else { "Guardado".into() },
                        match (abierto, e.parado) {
                            (true, true) => "En pausa hasta que entre alguien.",
                            (true, false) => "El tiempo corre.",
                            (false, _) => "Se abre solo cuando entra alguien.",
                        }
                        .into(),
                    ))
                    .child(ficha("Consumo", sitio(e.memoria), format!("de memoria · {:.1} % de un núcleo", e.procesador).replace('.', ","))),
            );
        }
        let importantes: Vec<Div> = s
            .registro
            .iter()
            .rev()
            .filter(|l| l.importante)
            .take(8)
            .map(|l| texto(14., FontWeight::NORMAL, SUAVE).line_height(px(21.)).child(l.texto.clone()))
            .collect();
        contenido.when(!importantes.is_empty(), |d| {
            d.child(panel().flex().flex_col().gap(px(6.)).p(px(20.)).child(titular(17.).pb(px(4.)).child("Lo último que ha pasado")).children(importantes))
        })
    }

    /// La IP y el puerto, y lo que haya que hacer en casa para que valga desde fuera.
    fn como_entrar(&self, este: &Suyo, e: &Estado, cx: &mut Context<Self>) -> Div {
        let copiar = |id: &'static str, que: String| {
            con_icono(boton(id, Tono::Normal, 40.), "copiar", Tono::Normal, "Copiar").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(que.clone())))
        };
        let (dice, color) = match e.salida.as_str() {
            "comprobada" => ("Ya ha entrado gente desde fuera: funciona.".to_string(), VERDE),
            "abierta" => ("Tu router deja entrar a tus amigos. Pásales tu IP y tu puerto.".to_string(), VERDE),
            "a mano" => (
                format!("Tu router no se abre solo. Entra en su página de ajustes y abre el puerto {} (UDP) hacia {}. Desde tu casa ya se puede entrar.", e.puerto, e.aqui),
                AMBAR,
            ),
            "compartida" => (
                "Tu compañía de internet pone a varias casas tras la misma dirección y desde fuera no se llega a la tuya. Pídeles una «IP pública» o usad un programa como Radmin VPN o Tailscale. Desde tu casa sí se puede entrar.".to_string(),
                AMBAR,
            ),
            "sin linea" => ("Este equipo no tiene internet ahora mismo: solo se puede entrar desde tu casa.".to_string(), AMBAR),
            _ => ("Mirando si se puede entrar desde fuera…".to_string(), TENUE),
        };
        let dato = |que: &'static str| div().flex().items_center().gap(px(12.)).child(texto(14., FontWeight::NORMAL, SUAVE).w(px(150.)).child(que));
        let puede = matches!(self.estado, Juego::Parado) && self.juego.is_some() && e.fase != Fase::Cerrando;
        let mods = self.servidores.mods.mods.clone();
        let entrar = Entrada { direccion: format!("127.0.0.1:{}", e.puerto), contrasena: este.plan.password.clone(), nombre: String::new(), mods: Some(mods) };
        let nombre = este.plan.name.clone();
        panel()
            .flex()
            .flex_col()
            .gap(px(14.))
            .p(px(22.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(12.))
                    .child(div().flex().flex_col().flex_1().min_w(px(240.)).gap(px(4.)).child(titular(17.).child("Para entrar")).child(texto(14., FontWeight::MEDIUM, color).line_height(px(21.)).child(dice)))
                    .child(
                        con_icono(boton("entrar-yo", Tono::Principal, 44.), "jugar", Tono::Principal, "Entrar yo")
                            .when(!puede, |d| d.opacity(0.45).cursor_default())
                            .when(puede, |d| d.on_click(cx.listener(move |yo, _, _, cx| yo.entrar_en(nombre.clone(), entrar.clone(), cx)))),
                    ),
            )
            .when(!e.fuera.is_empty(), |d| {
                let direccion = format!("{}:{}", e.fuera, e.puerto);
                d.child(dato("Tu IP y puerto").child(titular(21.).child(direccion.clone())).child(copiar("copiar-fuera", direccion)))
            })
            .when(!e.aqui.is_empty(), |d| {
                let direccion = format!("{}:{}", e.aqui, e.puerto);
                d.child(dato("Desde tu casa").child(texto(15., FontWeight::SEMIBOLD, TINTA).child(direccion.clone())).child(copiar("copiar-aqui", direccion)))
            })
            .when(!e.codigo.is_empty(), |d| {
                d.child(
                    dato("Código corto")
                        .child(texto(15., FontWeight::SEMIBOLD, TINTA).child(e.codigo.clone()))
                        .child(copiar("copiar-codigo", e.codigo.clone()))
                        .child(texto(13.5, FontWeight::NORMAL, TENUE).child("Es tu IP y tu puerto, más fácil de dictar.")),
                )
            })
            .when(este.plan.password.is_empty(), |d| {
                d.child(texto(13.5, FontWeight::NORMAL, TENUE).child("No tiene contraseña: entra cualquiera que tenga tu IP y tu puerto. Se la puedes poner en «Ajustes»."))
            })
    }
}

/// Una nota que conviene leer.
fn aviso(dice: String, color: u32) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .p(px(14.))
        .rounded(px(12.))
        .bg(ca(color, 0.10))
        .border_1()
        .border_color(ca(color, 0.4))
        .child(icono("aviso", 18., color))
        .child(texto(14., FontWeight::MEDIUM, TINTA).flex_1().min_w_0().line_height(px(20.)).child(dice))
}

fn modo_de(clave: &str) -> &str {
    crear::MODOS.iter().find(|m| m.clave == clave).map_or(clave, |m| m.nombre)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn se_dice_como_esta() {
        let de = |fase, abre_en| Estado { fase, abre_en, ..Estado::default() };
        assert_eq!(como_esta(None, false).0, "Apagado");
        assert_eq!(como_esta(None, true).0, "Encendiéndose");
        assert_eq!(como_esta(Some(&de(Fase::Descansa, 0)), false), ("Encendido, esperando jugadores".into(), VERDE));
        assert_eq!(como_esta(Some(&de(Fase::Caido, 8)), false).0, "Se ha parado. Se vuelve a abrir solo en 8 s");
        assert_eq!([30, 300, 3660, 90_000, 200_000].map(tiempo), ["menos de un minuto", "5 min", "1 h 01 min", "1 día y 1 h", "2 días"]);
        assert_eq!((sitio(300 << 20), sitio(1536 << 20)), ("300 MB".to_string(), "1,5 GB".to_string()));
    }
}
