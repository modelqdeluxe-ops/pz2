//! La ventana: inicio, partidas, servidores, mods, ajustes y consola.
mod ajustes;
mod campo;
mod cierre;
mod consumo;
mod inicio;
mod jugar;
mod marco;
mod mods;
mod novedad;
mod servidor;
mod solicitar;

use crate::ajustes::{elegir_perfil, recomendado, Ajustes, Inicio};
use crate::consumo::{copiable, DeMod};
use crate::estilo::*;
use crate::motor::{self, Aviso};
use crate::novedades::{self, Novedad};
use crate::partidas::{self, Partida};
use crate::precarga;
use crate::tarjeta::{self, Tarjeta};
use crate::{majestic, rutas, steam};
use gpui::{
    div, ease_out_quint, img, prelude::*, px, Animation, AnimationExt, ClipboardItem, Context, Div, FocusHandle, FontWeight, ObjectFit,
    PathPromptOptions, ScrollHandle, SharedString, Stateful, Window,
};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::{Duration, Instant};

const LINEAS_MAX: usize = 2000;

#[derive(Clone, Copy, PartialEq)]
enum Pagina {
    Inicio,
    Partidas,
    Servidor,
    Mods,
    Ajustes,
    Consola,
}

impl Pagina {
    /// Con su icono.
    const TODAS: [(Self, &'static str, &'static str); 6] = [
        (Self::Inicio, "Inicio", "casa"),
        (Self::Partidas, "Partidas", "partidas"),
        (Self::Servidor, "Servidor", "servidor"),
        (Self::Mods, "Mods", "mods"),
        (Self::Ajustes, "Ajustes", "ajustes"),
        (Self::Consola, "Consola", "consola"),
    ];

    /// `CUARENTENA_PAGINA` abre en otra: para las capturas de las pruebas.
    fn primera() -> Self {
        let pedida = std::env::var("CUARENTENA_PAGINA").unwrap_or_default();
        Self::TODAS.iter().find(|(_, n, _)| *n == pedida).map_or(Self::Inicio, |(p, ..)| *p)
    }
}

enum Juego {
    Parado,
    /// Sacando el motor: tarda la primera vez.
    Preparando(Receiver<Result<motor::Partida, String>>),
    Jugando { partida: motor::Partida, desde: Instant },
}

enum Actualizacion {
    Nada,
    Buscando(Receiver<Option<Novedad>>),
    Hay(Novedad),
    Bajando { avance: Receiver<Result<f32, Result<PathBuf, String>>>, parte: f32 },
}

/// Dejar hecho lo que el juego hace al abrir ([`precarga`]).
enum Precarga {
    Falta,
    EnMarcha { hace: precarga::EnMarcha, parte: f32 },
    Hecha,
}

pub struct Launcher {
    pagina: Pagina,
    ajustes: Ajustes,
    /// Nadie ha elegido aún cómo se ve el juego: se le pone lo que le va a su tarjeta.
    sin_elegir: bool,
    juego: Option<PathBuf>,
    build: Option<String>,
    /// El logo de siempre, de la copia del juego del jugador.
    logo: Option<PathBuf>,
    partidas: Vec<Partida>,
    estado: Juego,
    actualizacion: Actualizacion,
    novedad: novedad::Aviso,
    precarga: Precarga,
    /// Qué parte de los ajustes se mira.
    apartado: ajustes::Apartado,
    consola: Vec<String>,
    consola_scroll: ScrollHandle,
    /// En la consola se mira lo de los mods, y lo que se sabe de ellos en esta partida o en la última.
    consola_de_mods: bool,
    consumo: Vec<DeMod>,
    consumo_scroll: ScrollHandle,
    /// Lo que pasó y hay que contar.
    error: Option<String>,
    /// Cómo les fue a DLSS o a FSR en la última partida.
    escalado: Option<String>,
    /// La que usará el juego, cuando el motor lo ha dicho.
    tarjeta: Option<Tarjeta>,
    mirando: Option<Receiver<Option<Tarjeta>>>,
    /// La partida que se ha pedido borrar y falta confirmar.
    por_borrar: Option<String>,
    mods: mods::Mods,
    /// El cuadro para pedir un mod, si está abierto.
    solicitud: Option<solicitar::Solicitud>,
    /// Se ha pedido cerrar con un servidor encendido.
    por_cerrar: bool,
    servidores: servidor::Servidores,
    raiz: FocusHandle,
}

impl Launcher {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (a, novedad) = channel();
        std::thread::spawn(move || {
            let _ = a.send(novedades::buscar());
        });
        let mut yo = Self {
            pagina: Pagina::primera(),
            ajustes: Ajustes::cargar(),
            sin_elegir: !majestic::chosen(&rutas::datos()),
            juego: None,
            build: None,
            logo: None,
            partidas: Vec::new(),
            estado: Juego::Parado,
            actualizacion: Actualizacion::Buscando(novedad),
            novedad: novedad::Aviso::default(),
            precarga: Precarga::Falta,
            apartado: ajustes::Apartado::pedido(),
            consola: Vec::new(),
            consola_scroll: ScrollHandle::new(),
            consola_de_mods: false,
            consumo: Vec::new(),
            consumo_scroll: ScrollHandle::new(),
            error: None,
            escalado: None,
            tarjeta: None,
            mirando: None,
            por_borrar: None,
            mods: mods::Mods::default(),
            solicitud: None,
            por_cerrar: false,
            servidores: servidor::Servidores::default(),
            raiz: cx.focus_handle(),
        };
        majestic::open(&rutas::datos());
        yo.ajustes.mirar_fps();
        yo.buscar_juego();
        yo.releer();
        yo.mods.releer();
        yo.mirar_precarga();
        yo.mirar_tarjeta();
        std::thread::spawn(crate::servidor::seguir);
        let este = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| este.update(cx, |yo: &mut Self, cx| yo.puede_cerrarse(cx)).unwrap_or(true));
        window.focus(&yo.raiz, cx);
        if yo.pagina == Pagina::Servidor {
            yo.abrir_servidores();
        }
        // Para las capturas de las pruebas.
        if std::env::var_os("CUARENTENA_SOLICITAR").is_some() {
            yo.abrir_solicitud(window, cx);
        }
        // Diez veces por segundo se miran los avisos del motor y de las descargas. Solo se vuelve a
        // dibujar si hay algo nuevo, así que con el juego abierto el launcher no gasta nada.
        cx.spawn_in(window, async move |este, cx| loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            if este.update_in(cx, |yo, window, cx| yo.atender(window, cx)).is_err() {
                break;
            }
        })
        .detach();
        yo
    }

    fn buscar_juego(&mut self) {
        self.juego = self.ajustes.juego.as_deref().and_then(steam::carpeta_del_juego).or_else(steam::buscar);
        self.build = self.juego.as_deref().and_then(steam::build_de_steam);
        self.logo = self.juego.as_ref().map(|j| j.join("media/launcher/logoProjectZomboid.png")).filter(|l| l.is_file());
    }

    /// Pregunta al motor qué tarjeta hay; sin él, o a medio actualizar, no hay a quién.
    fn mirar_tarjeta(&mut self) {
        if self.tarjeta.is_none() && self.mirando.is_none() && !motor::falta() {
            let (a, dicho) = channel();
            std::thread::spawn(move || {
                let _ = a.send(motor::preparar().ok().and_then(|m| tarjeta::mirar(&m)));
            });
            self.mirando = Some(dicho);
        }
    }

    /// De qué depende lo precargado, con lo que hay ahora.
    fn depende(&self) -> Option<String> {
        self.juego.as_ref().map(|j| precarga::de_que_depende(j, self.build.as_deref(), self.mods.activos()))
    }

    /// Si está hecha para lo que hay ahora; y si no, y el jugador lo deja en manos del launcher, se empieza.
    fn mirar_precarga(&mut self) {
        if matches!(self.precarga, Precarga::EnMarcha { .. }) {
            return;
        }
        let hecha = self.depende().is_some_and(|d| precarga::hecha(&d));
        self.precarga = if hecha { Precarga::Hecha } else { Precarga::Falta };
        // El juego abierto, o una actualización a medias, van antes.
        if !hecha && self.ajustes.precargar && !motor::falta() {
            self.precargar();
        }
    }

    fn precargar(&mut self) {
        let (Some(juego), Some(depende), Juego::Parado) = (self.juego.clone(), self.depende(), &self.estado) else { return };
        if !matches!(self.precarga, Precarga::EnMarcha { .. }) {
            self.precarga = Precarga::EnMarcha { hace: precarga::empezar(juego, depende), parte: 0. };
        }
    }

    /// La que hubiera en marcha se corta: era para antes.
    fn dejar_precarga(&mut self) {
        if matches!(self.precarga, Precarga::EnMarcha { .. }) {
            self.precarga = Precarga::Falta;
        }
    }

    fn atender_precarga(&mut self) -> bool {
        let Precarga::EnMarcha { hace, parte } = &mut self.precarga else { return false };
        let avances: Vec<precarga::Avance> = hace.avances.try_iter().collect();
        let algo = !avances.is_empty();
        for a in avances {
            match a {
                precarga::Avance::Parte(p) => *parte = p,
                precarga::Avance::Fin(fin) => {
                    self.precarga = Precarga::Falta;
                    match fin {
                        Ok(()) => {
                            // Mientras tanto han podido cambiar los mods.
                            let vale = self.depende().is_some_and(|d| precarga::hecha(&d));
                            self.precarga = if vale { Precarga::Hecha } else { Precarga::Falta };
                        }
                        Err(e) if e == precarga::PARADA => {}
                        Err(e) => self.error = Some(e),
                    }
                    break;
                }
            }
        }
        algo
    }

    fn ir_a(&mut self, pagina: Pagina, cx: &mut Context<Self>) {
        let de_mods = self.pagina == Pagina::Mods;
        if self.pagina == Pagina::Servidor && pagina != Pagina::Servidor {
            self.dejar_servidores(cx);
        }
        self.pagina = pagina;
        self.por_borrar = None;
        match pagina {
            Pagina::Partidas => {
                self.partidas = partidas::listar(&rutas::datos());
                self.mods.releer_aparte();
            }
            Pagina::Mods => self.mods.abrir(),
            Pagina::Servidor => self.abrir_servidores(),
            Pagina::Consola => self.consola_scroll.scroll_to_bottom(),
            Pagina::Inicio | Pagina::Ajustes => {}
        }
        // Al salir de los mods ya se sabe cuáles quedan encendidos.
        if de_mods && pagina != Pagina::Mods {
            self.mirar_precarga();
        }
        cx.notify();
    }

    fn releer(&mut self) {
        self.partidas = partidas::listar(&rutas::datos());
    }

    fn cambiar(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Ajustes)) {
        f(&mut self.ajustes);
        if let Err(e) = self.ajustes.guardar() {
            self.error = Some(format!("No se pudieron guardar los ajustes: {e}"));
        }
        cx.notify();
    }

    /// Algo de cómo se ve el juego.
    fn elegir(&mut self, cx: &mut Context<Self>, f: impl FnOnce()) {
        f();
        self.sin_elegir = false;
        cx.notify();
    }

    fn elegir_carpeta(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pedida = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Elegir la carpeta de Project Zomboid".into()),
        });
        cx.spawn_in(window, async move |este, cx| {
            let Ok(Ok(Some(rutas))) = pedida.await else { return };
            let _ = este.update_in(cx, |yo, _, cx| {
                match rutas.first().and_then(|r| steam::carpeta_del_juego(r)) {
                    Some(juego) => {
                        yo.error = None;
                        yo.cambiar(cx, |a| a.juego = Some(juego));
                        yo.buscar_juego();
                        yo.dejar_precarga();
                        yo.mirar_precarga();
                    }
                    None => {
                        yo.error = Some("En esa carpeta no está el juego: elige la que tiene dentro la carpeta «media».".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn jugar(&mut self, inicio: Inicio, cx: &mut Context<Self>) {
        if !matches!(self.estado, Juego::Parado) {
            return;
        }
        let Some(juego) = self.juego.clone() else { return };
        self.dejar_precarga();
        self.error = None;
        self.consola.clear();
        self.consumo.clear();
        let (a, listo) = channel();
        self.escalado = None;
        std::thread::spawn(move || {
            let _ = a.send(motor::preparar().and_then(|m| motor::arrancar(&m, &juego, &inicio)));
        });
        self.estado = Juego::Preparando(listo);
        if self.pagina == Pagina::Servidor {
            self.dejar_servidores(cx);
        }
        self.pagina = Pagina::Inicio;
        cx.notify();
    }

    fn atender(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut algo = false;
        if let Some(dicho) = &self.mirando {
            match dicho.try_recv() {
                Ok(t) => {
                    self.tarjeta = t;
                    self.mirando = None;
                    if let Some(t) = self.tarjeta.as_ref().filter(|_| self.sin_elegir) {
                        elegir_perfil(recomendado(t));
                        self.sin_elegir = false;
                    }
                    algo = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.mirando = None,
            }
        }
        if let Juego::Preparando(listo) = &self.estado {
            match listo.try_recv() {
                Ok(Ok(partida)) => {
                    self.estado = Juego::Jugando { partida, desde: Instant::now() };
                    if self.ajustes.minimizar {
                        window.minimize_window();
                    }
                    algo = true;
                }
                Ok(Err(e)) => {
                    self.error = Some(e);
                    self.estado = Juego::Parado;
                    algo = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.estado = Juego::Parado,
            }
        }
        let mut fin = None;
        if let Juego::Jugando { partida, desde } = &self.estado {
            // El tiempo jugado cambia cada minuto.
            algo |= desde.elapsed().as_secs() % 60 == 0;
            for aviso in partida.avisos.try_iter() {
                algo = true;
                match aviso {
                    Aviso::Linea(l) => {
                        if let Some(como) = motor::escalado(&l) {
                            // Si DLSS no pudo, el motor sigue con FSR: se cuentan los dos.
                            self.escalado = Some(self.escalado.take().map_or(como.clone(), |antes| format!("{antes} {como}")));
                        }
                        self.consola.push(l);
                    }
                    Aviso::Mods(m) => self.consumo = m,
                    Aviso::Fin { bien, codigo } => fin = Some((bien, codigo)),
                }
            }
            if self.consola.len() > LINEAS_MAX {
                self.consola.drain(..self.consola.len() - LINEAS_MAX);
            }
        }
        if let Some((bien, codigo)) = fin {
            self.estado = Juego::Parado;
            // Lo que se haya cambiado en el menú del juego.
            majestic::open(&rutas::datos());
            if !bien {
                self.error = Some(motor::motivo(&self.consola, codigo));
            }
            self.releer();
            self.mirar_precarga();
            self.mirar_tarjeta();
            if self.ajustes.minimizar {
                window.activate_window();
            }
        }
        match &mut self.actualizacion {
            Actualizacion::Buscando(r) => match r.try_recv() {
                Ok(Some(n)) => {
                    self.actualizacion = Actualizacion::Hay(n);
                    algo = true;
                }
                Ok(None) | Err(TryRecvError::Disconnected) => self.actualizacion = Actualizacion::Nada,
                Err(TryRecvError::Empty) => {}
            },
            Actualizacion::Bajando { avance, parte } => {
                let mut acabada = None;
                for a in avance.try_iter() {
                    algo = true;
                    match a {
                        Ok(p) => *parte = p,
                        Err(f) => acabada = Some(f),
                    }
                }
                match acabada {
                    Some(Ok(programa)) => {
                        // La nueva se abre y esta se va. Con ella se apagan los servidores: la nueva los vuelve a encender.
                        crate::servidor::apuntar_los_encendidos();
                        match std::process::Command::new(programa).spawn() {
                            Ok(_) => cx.quit(),
                            Err(e) => self.error = Some(format!("Ya está instalada: vuelve a abrir el launcher ({e}).")),
                        }
                        self.actualizacion = Actualizacion::Nada;
                    }
                    Some(Err(e)) => {
                        self.error = Some(e);
                        self.actualizacion = Actualizacion::Nada;
                    }
                    None => {}
                }
            }
            Actualizacion::Nada | Actualizacion::Hay(_) => {}
        }
        self.buscar_novedades();
        algo |= self.atender_mods();
        algo |= self.atender_servidores();
        algo |= self.atender_amigos(cx);
        self.seguir_entrando(cx);
        algo |= self.atender_precarga();
        if algo {
            if self.pagina == Pagina::Consola {
                self.consola_scroll.scroll_to_bottom();
            }
            cx.notify();
        }
    }

    fn actualizar(&mut self, cx: &mut Context<Self>) {
        let Actualizacion::Hay(n) = &self.actualizacion else { return };
        let n = n.clone();
        self.dejar_precarga();
        let (a, avance) = channel();
        std::thread::spawn(move || {
            let b = a.clone();
            let r = novedades::instalar(&n, move |p| {
                let _ = b.send(Ok(p));
            });
            let _ = a.send(Err(r));
        });
        self.actualizacion = Actualizacion::Bajando { avance, parte: 0. };
        cx.notify();
    }

    fn borrar(&mut self, clave: String, cx: &mut Context<Self>) {
        if self.por_borrar.as_ref() != Some(&clave) {
            self.por_borrar = Some(clave);
            return cx.notify();
        }
        self.por_borrar = None;
        if let Some(p) = self.partidas.iter().find(|p| p.clave() == clave) {
            if let Err(e) = trash::delete(&p.carpeta) {
                self.error = Some(format!("No se pudo mandar la partida a la papelera: {e}"));
            }
        }
        self.releer();
        cx.notify();
    }
}

/// Un botón con su icono.
fn con_icono(b: Stateful<Div>, nombre: &str, tono: Tono, letra: impl Into<SharedString>) -> Stateful<Div> {
    b.child(icono(nombre, 17., tono.letra())).child(letra.into())
}

fn parrafo(s: impl Into<SharedString>) -> Div {
    texto(15., FontWeight::NORMAL, SUAVE).line_height(px(23.)).child(s.into())
}

/// Cuánto se lleva jugando.
fn reloj(d: Duration) -> String {
    match d.as_secs() / 60 {
        0 => "Acabas de entrar".into(),
        m @ 1..=59 => format!("Llevas {m} min"),
        m => format!("Llevas {} h {:02} min", m / 60, m % 60),
    }
}

// Lo que se ve.
impl Launcher {
    /// Una página de contenido, con su desplazamiento.
    fn hoja(id: &'static str, titulo: &'static str, dice: impl Into<SharedString>, contenido: Div) -> Div {
        div().flex().flex_col().flex_1().min_h_0().child(
            div()
                .id(id)
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(40.))
                .pt(px(8.))
                .pb(px(36.))
                .child(titular(32.).flex_none().child(titulo))
                .child(parrafo(dice).flex_none().pt(px(4.)).pb(px(20.)))
                .child(contenido.flex_none().max_w(px(1180.))),
        )
    }

    /// Una que no se desplaza entera: su contenido llena lo que queda, y cada parte se desplaza por su lado.
    fn hoja_fija(titulo: &'static str, dice: impl Into<SharedString>, contenido: Div) -> Div {
        div().flex().flex_col().flex_1().min_h_0().child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .px(px(40.))
                .pt(px(8.))
                .pb(px(20.))
                .child(titular(32.).flex_none().child(titulo))
                .child(parrafo(dice).flex_none().pt(px(4.)).pb(px(20.)))
                .child(contenido.flex_1().min_h_0().w_full().max_w(px(1180.))),
        )
    }

    fn pagina_consola(&self, cx: &mut Context<Self>) -> Div {
        let registros = rutas::launcher().join("registros").join("ultimo.log");
        let lineas = self.consola.iter().rev().take(400).rev().map(|l| {
            let mal = l.contains("panicked") || l.starts_with("ERROR") || l.starts_with("graphics error");
            div()
                .font_family(if cfg!(windows) { "Consolas" } else { "monospace" })
                .text_size(px(13.))
                .line_height(px(19.))
                .text_color(c(if mal { SOBRE_ROJO } else { SUAVE }))
                .child(if l.is_empty() { " ".to_string() } else { l.clone() })
        });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(18.))
            .px(px(40.))
            .pt(px(8.))
            .pb(px(32.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_end()
                    .justify_between()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(titular(32.).child("Consola"))
                            .child(parrafo("¿Algo falló? Copia esto y mándanoslo: con ello lo arreglamos.")),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                con_icono(boton("copiar", Tono::Principal, 38.), "copiar", Tono::Principal, "Copiar todo").on_click(
                                    cx.listener(|yo, _, _, cx| {
                                        if yo.consola_de_mods {
                                            return cx.write_to_clipboard(ClipboardItem::new_string(copiable(&yo.consumo)));
                                        }
                                        // La ventana solo guarda las últimas líneas; el archivo, todas.
                                        let texto = motor::registro().unwrap_or_else(|| yo.consola.join("\n"));
                                        cx.write_to_clipboard(ClipboardItem::new_string(texto));
                                    }),
                                ),
                            )
                            .child(
                                con_icono(boton("registros", Tono::Normal, 38.), "carpeta", Tono::Normal, "Abrir la carpeta")
                                    .on_click(move |_, _, cx| cx.reveal_path(&registros)),
                            ),
                    ),
            )
            .child(
                opciones()
                    .flex_none()
                    .self_start()
                    .child(opcion("consola-registro", "Registro", !self.consola_de_mods).on_click(cx.listener(|yo, _, _, cx| {
                        yo.consola_de_mods = false;
                        yo.consola_scroll.scroll_to_bottom();
                        cx.notify();
                    })))
                    .child(opcion("consola-mods", "Mods", self.consola_de_mods).on_click(cx.listener(|yo, _, _, cx| {
                        yo.consola_de_mods = true;
                        cx.notify();
                    }))),
            )
            .when(self.consola_de_mods, |d| d.child(consumo::tabla(consumo::De::Partida, &self.consumo, None, &self.consumo_scroll)))
            .when(!self.consola_de_mods, |d| d.child(
                panel()
                    .id("lineas")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.consola_scroll)
                    .p(px(18.))
                    .children(lineas)
                    .when(self.consola.is_empty(), |d| d.child(texto(15., FontWeight::NORMAL, TENUE).child("Aquí se irá apuntando tu próxima partida."))),
            ))
    }
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pagina = match self.pagina {
            Pagina::Inicio => self.pagina_inicio(window, cx),
            Pagina::Partidas => self.pagina_partidas(window, cx),
            Pagina::Servidor => self.pagina_servidor(window, cx),
            Pagina::Mods => self.pagina_mods(cx),
            Pagina::Ajustes => self.pagina_ajustes(cx),
            Pagina::Consola => self.pagina_consola(cx),
        };
        // Al cambiar de página, la nueva llega: una vez, y ya no se dibuja más.
        let pagina = pagina.relative().with_animation(
            ("pagina", self.pagina as usize),
            Animation::new(Duration::from_millis(260)).with_easing(ease_out_quint()),
            |d, t| d.opacity(t).top(px(10. * (1. - t))),
        );
        div()
            .track_focus(&self.raiz)
            .relative()
            .flex()
            .size_full()
            .overflow_hidden()
            .bg(c(FONDO))
            .child(div().absolute().inset_0().child(img("fondo.jpg").size_full().object_fit(ObjectFit::Cover)))
            .child(self.lateral(cx))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.barra(cx))
                    .children(self.avisos(cx))
                    .child(pagina),
            )
            .children(self.cuadro_de_solicitud(window, cx))
            .children(self.cuadro_de_mods_que_faltan(cx))
            .children(self.cuadro_de_novedad(cx))
            .children(self.cuadro_de_cierre(cx))
    }
}
