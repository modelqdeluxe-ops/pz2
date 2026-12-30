//! El marco: el menú de la izquierda, la barra de arriba y los avisos.
use super::{con_icono, reloj, Actualizacion, Juego, Launcher, Pagina, Precarga};
use crate::ajustes::Inicio;
use crate::estilo::*;
use crate::novedades;
use gpui::{div, img, prelude::*, px, Context, Div, FontWeight, ObjectFit, SharedString, Stateful, WindowControlArea};

const ANCHO_MENU: f32 = 256.;
const ALTO_BARRA: f32 = 54.;

impl Launcher {
    pub(super) fn lateral(&self, cx: &mut Context<Self>) -> Div {
        let entradas = Pagina::TODAS.into_iter().map(|(p, nombre, dibujo)| {
            let aqui = self.pagina == p;
            div()
                .id(nombre)
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(13.))
                .h(px(44.))
                .px(px(15.))
                .rounded(px(12.))
                .border_1()
                .cursor_pointer()
                .overflow_hidden()
                .when(aqui, |d| {
                    d.bg(degradado(ca(VERDE, 0.17), ca(HOJA, 0.05)))
                        .border_color(ca(VERDE, 0.30))
                        .child(div().absolute().left_0().top(px(12.)).w(px(3.)).h(px(18.)).rounded(px(2.)).bg(c(VERDE)))
                })
                .when(!aqui, |d| d.border_color(ca(0, 0.)).hover(|s| s.bg(ca(0xd6f5bd, 0.05))))
                .child(icono(dibujo, 19., if aqui { TINTA } else { TENUE }))
                .child(texto(15., if aqui { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM }, if aqui { TINTA } else { SUAVE }).flex_1().child(nombre))
                .on_click(cx.listener(move |yo, _, _, cx| yo.ir_a(p, cx)))
        });
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(ANCHO_MENU))
            .h_full()
            .bg(ca(0x070b07, 0.90))
            .border_r_1()
            .border_color(raya())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(12.))
                    .h(px(76.))
                    .pl(px(21.))
                    .child(img("marca-menu.webp").w(px(48.)).h(px(39.3)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .child(img("nombre-menu.webp").w(px(142.)).h(px(10.4)))
                            .child(espaciado("Launcher", 10.5, 1.6, LETRA, VERDE)),
                    ),
            )
            .child(div().flex().flex_col().flex_none().gap(px(4.)).pt(px(12.)).px(px(14.)).children(entradas))
            .child(div().flex_1())
            .child(div().flex_none().px(px(14.)).child(self.caja_de_jugar(cx)))
            .child(self.estado_de_precarga(cx))
    }

    /// Jugar, esté en la página que esté.
    fn caja_de_jugar(&self, cx: &mut Context<Self>) -> Div {
        let dice: Option<(SharedString, u32)> = match (&self.estado, &self.juego) {
            (Juego::Jugando { desde, .. }, _) => Some((reloj(desde.elapsed()).into(), VERDE)),
            (Juego::Parado, None) => Some(("No está en este equipo".into(), SOBRE_ROJO)),
            _ => None,
        };
        // El de siempre, de la copia del juego del jugador.
        let logo = self.juego.as_ref().map(|j| j.join("media/launcher/logoProjectZomboid.png")).filter(|l| l.is_file());
        panel()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .p(px(14.))
            .child(match logo {
                Some(l) => div().child(img(l).w(px(144.)).h(px(96.)).object_fit(ObjectFit::Contain)),
                None => titular(17.).child("Project Zomboid"),
            })
            .children(dice.map(|(d, color)| texto(13., FontWeight::MEDIUM, color).child(d)))
            // En el inicio ya está el grande.
            .when(self.pagina != Pagina::Inicio, |d| d.child(self.boton_de_jugar("jugar-siempre", 50., 17., cx).w_full()))
    }

    /// El botón grande. Sin el juego, o con él abierto, se apaga.
    pub(super) fn boton_de_jugar(&self, id: &'static str, alto: f32, letra: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let (dice, puede) = match (&self.estado, &self.juego) {
            (Juego::Preparando(_), _) => ("Abriendo", false),
            (Juego::Jugando { .. }, _) => ("Jugando", false),
            (_, juego) => ("Jugar", juego.is_some()),
        };
        boton(id, Tono::Principal, alto)
            .child(espaciado(dice, letra, letra * 0.16, TITULOS, SOBRE_VERDE))
            .when(!puede, |d| d.opacity(0.45).cursor_default())
            .when(puede, |d| d.on_click(cx.listener(|yo, _, _, cx| yo.jugar(Inicio::Menu, cx))))
    }

    fn estado_de_precarga(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let (dice, color): (SharedString, u32) = match (&self.precarga, &self.juego) {
            (_, None) => ("esperando al juego".into(), TENUE),
            (Precarga::Hecha, _) => ("lista".into(), VERDE),
            (Precarga::EnMarcha { parte, .. }, _) => (format!("preparándola · {} %", (parte * 100.) as u32).into(), VERDE),
            (Precarga::Falta, _) => ("pulsa y prepárala".into(), TENUE),
        };
        let se_puede = matches!(self.precarga, Precarga::Falta) && self.juego.is_some() && matches!(self.estado, Juego::Parado);
        div()
            .id("precarga-menu")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(11.))
            .h(px(76.))
            .px(px(24.))
            .child(caja_de_icono("rayo", 36.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(texto(14., FontWeight::SEMIBOLD, TINTA).child("Carga rápida"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(div().flex_none().size(px(7.)).rounded_full().bg(c(color)))
                            .child(texto(12.5, FontWeight::MEDIUM, TENUE).truncate().child(dice)),
                    ),
            )
            .when(se_puede, |d| {
                d.cursor_pointer().hover(|s| s.bg(ca(0xd6f5bd, 0.04))).child(icono("chevron", 16., TENUE)).on_click(cx.listener(|yo, _, _, cx| {
                    yo.precargar();
                    cx.notify();
                }))
            })
    }

    pub(super) fn barra(&self, cx: &mut Context<Self>) -> Div {
        let arrastre = div().id("arrastre").flex().flex_1().h_full();
        #[cfg(target_os = "windows")]
        let arrastre = arrastre.window_control_area(WindowControlArea::Drag);
        #[cfg(not(target_os = "windows"))]
        let arrastre = arrastre.on_mouse_down(gpui::MouseButton::Left, |_, window, _| window.start_window_move());
        let novedad = self.novedad(cx);
        let control = |nombre: &'static str, area: WindowControlArea| {
            let cerrar = nombre == "cerrar";
            let d = div()
                .id(nombre)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(px(46.))
                .h_full()
                .hover(move |s| s.bg(if cerrar { c(0xb3202a) } else { ca(TINTA, 0.08) }))
                .child(icono(nombre, 15., SUAVE));
            #[cfg(target_os = "windows")]
            {
                // Windows hace el clic (y las distribuciones de ventana) por su cuenta.
                d.window_control_area(area)
            }
            #[cfg(not(target_os = "windows"))]
            {
                d.on_click(cx.listener(move |yo, _, window, cx| match area {
                    WindowControlArea::Min => window.minimize_window(),
                    WindowControlArea::Max => window.zoom_window(),
                    _ if yo.puede_cerrarse(cx) => window.remove_window(),
                    _ => {}
                }))
            }
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .w_full()
            .h(px(ALTO_BARRA))
            .child(arrastre)
            .children(novedad)
            .child(control("minimizar", WindowControlArea::Min))
            .child(control("maximizar", WindowControlArea::Max))
            .child(control("cerrar", WindowControlArea::Close))
    }

    fn novedad(&self, cx: &mut Context<Self>) -> Option<Div> {
        let caja = |hijo: Stateful<Div>| div().flex_none().pr(px(14.)).child(hijo);
        match &self.actualizacion {
            Actualizacion::Hay(n) if matches!(self.estado, Juego::Parado) => Some(caja(
                con_icono(
                    boton("actualizar", Tono::Principal, 34.),
                    "bajar",
                    Tono::Principal,
                    if n.falta_motor { "Terminar de instalar" } else { "Actualizar Majestic Z" },
                )
                .on_click(cx.listener(|yo, _, _, cx| yo.actualizar(cx))),
            )),
            Actualizacion::Bajando { parte, .. } => {
                Some(caja(boton("bajando", Tono::Normal, 34.).cursor_default().child(format!("Descargando… {} %", (parte * 100.) as u32))))
            }
            _ => None,
        }
    }

    pub(super) fn avisos(&self, cx: &mut Context<Self>) -> Option<Div> {
        let e = self.error.clone()?;
        let con_consola = !self.consola.is_empty() && self.pagina != Pagina::Consola;
        Some(
            div().flex_none().px(px(40.)).pb(px(14.)).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .w_full()
                    .p(px(12.))
                    .pl(px(16.))
                    .rounded(px(14.))
                    .bg(ca(0x2a0709, 0.94))
                    .border_1()
                    .border_color(ca(ROJO, 0.5))
                    .child(icono("aviso", 19., SOBRE_ROJO))
                    .child(texto(14.5, FontWeight::MEDIUM, 0xffe1de).flex_1().min_w_0().line_height(px(20.)).child(e))
                    .when(con_consola, |d| {
                        d.child(
                            boton("ver-consola", Tono::Normal, 34.)
                                .child("Ver la consola")
                                .on_click(cx.listener(|yo, _, _, cx| yo.ir_a(Pagina::Consola, cx))),
                        )
                    })
                    .child(boton("quitar-aviso", Tono::Normal, 34.).px(px(9.)).child(icono("cerrar", 15., TINTA)).on_click(cx.listener(
                        |yo, _, _, cx| {
                            yo.error = None;
                            cx.notify();
                        },
                    ))),
            ),
        )
    }

    /// «Versión 21», si es una publicada.
    pub(super) fn version() -> String {
        let v = novedades::version();
        v.rsplit_once("compilación ").map_or("Versión de prueba".into(), |(_, n)| format!("Versión {n}"))
    }
}
