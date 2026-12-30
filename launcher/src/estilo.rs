//! El estilo: el del launcher Majestic de Minecraft (menú a la izquierda, paneles oscuros de esquinas redondas, un color que
//! brilla y una franja con lo que importa), con los colores de Majestic Z: verde enfermo para lo que se pulsa y sangre para
//! lo que rompe. Chakra Petch en los títulos, que lleva los mismos cortes que el nombre; Outfit en lo demás. Las dos, con
//! licencia SIL OFL 1.1.
use gpui::{
    div, linear_color_stop, linear_gradient, point, prelude::*, px, svg, Background, BoxShadow, Div, ElementId, FontWeight, Hsla,
    SharedString, Stateful, Svg,
};

pub const LETRA: &str = "Outfit";
pub const TITULOS: &str = "Chakra Petch";

pub const FONDO: u32 = 0x050806;
pub const PANEL: u32 = 0x0c130d;
pub const TINTA: u32 = 0xf4f7ee;
pub const SUAVE: u32 = 0xb8c3b0;
pub const TENUE: u32 = 0x86927f;
/// El verde de la marca, y en el que acaba cuando es un degradado.
pub const VERDE: u32 = 0xa5ec38;
pub const HOJA: u32 = 0x4fae22;
pub const SOBRE_VERDE: u32 = 0x0a1503;
pub const ROJO: u32 = 0xe8323a;
pub const AMBAR: u32 = 0xf5b942;
pub const SOBRE_ROJO: u32 = 0xffc2bd;

pub fn c(hex: u32) -> Hsla {
    gpui::rgb(hex).into()
}

pub fn ca(hex: u32, alfa: f32) -> Hsla {
    let mut h = c(hex);
    h.a = alfa;
    h
}

/// De izquierda a derecha, algo inclinado.
pub fn degradado(de: Hsla, a: Hsla) -> Background {
    linear_gradient(105., linear_color_stop(de, 0.), linear_color_stop(a, 1.))
}

/// La luz que sueltan los botones verdes.
pub fn brillo(alfa: f32) -> Vec<BoxShadow> {
    vec![BoxShadow { color: ca(HOJA, alfa), offset: point(px(0.), px(8.)), blur_radius: px(26.), spread_radius: px(-6.), inset: false }]
}

/// La raya de los bordes.
pub fn raya() -> Hsla {
    ca(0xc4f59a, 0.10)
}

pub fn texto(tam: f32, peso: FontWeight, color: u32) -> Div {
    div().font_family(LETRA).text_size(px(tam)).font_weight(peso).text_color(c(color))
}

pub fn titular(tam: f32) -> Div {
    div()
        .font_family(TITULOS)
        .text_size(px(tam))
        .line_height(px(tam * 1.2))
        .font_weight(FontWeight::BOLD)
        .text_color(c(TINTA))
}

/// Mayúsculas separadas: los rótulos pequeños y JUGAR.
pub fn espaciado(s: &str, tam: f32, hueco: f32, letra: &'static str, color: u32) -> Div {
    div()
        .flex()
        .flex_none()
        .gap(px(hueco))
        .font_family(letra)
        .text_size(px(tam))
        .line_height(px(tam * 1.3))
        .font_weight(FontWeight::BOLD)
        .text_color(c(color))
        .children(s.split(' ').enumerate().map(|(i, palabra)| {
            div()
                .flex()
                .gap(px(hueco))
                .when(i > 0, |d| d.pl(px(tam * 0.3)))
                .children(palabra.chars().map(|x| div().child(x.to_uppercase().to_string())))
        }))
}

pub fn icono(nombre: &str, tam: f32, color: u32) -> Svg {
    svg().path(SharedString::from(format!("iconos/{nombre}.svg"))).flex_none().size(px(tam)).text_color(c(color))
}

/// Un icono en su caja verde.
pub fn caja_de_icono(nombre: &str, lado: f32) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(lado))
        .rounded(px(lado * 0.28))
        .bg(ca(VERDE, 0.09))
        .border_1()
        .border_color(ca(VERDE, 0.24))
        .child(icono(nombre, lado * 0.46, VERDE))
}

pub fn panel() -> Div {
    div().rounded(px(16.)).bg(ca(PANEL, 0.86)).border_1().border_color(raya())
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tono {
    /// Lo que se ha venido a hacer.
    Principal,
    Normal,
    Peligro,
}

impl Tono {
    pub fn letra(self) -> u32 {
        match self {
            Tono::Principal => SOBRE_VERDE,
            Tono::Normal => TINTA,
            Tono::Peligro => SOBRE_ROJO,
        }
    }
}

pub fn boton(id: impl Into<ElementId>, tono: Tono, alto: f32) -> Stateful<Div> {
    let b = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(9.))
        .h(px(alto))
        .px(px(if alto >= 50. { 30. } else { 15. }))
        .rounded(px(if alto >= 50. { 14. } else { 10. }))
        .border_1()
        .cursor_pointer()
        .font_family(LETRA)
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(if alto >= 50. { 17. } else { 14. }))
        .text_color(c(tono.letra()))
        .whitespace_nowrap();
    match tono {
        Tono::Principal => b
            .bg(degradado(c(VERDE), c(HOJA)))
            .border_color(ca(0xefffd0, 0.45))
            .shadow(brillo(if alto >= 50. { 0.75 } else { 0.45 }))
            .hover(|s| s.bg(degradado(c(0xbdf95a), c(0x5fc62c))))
            .active(|s| s.bg(degradado(c(0x8fd02c), c(0x43961c)))),
        Tono::Normal => b
            .bg(ca(0xd6f5bd, 0.055))
            .border_color(ca(0xd6f5bd, 0.15))
            .hover(|s| s.bg(ca(0xd6f5bd, 0.11)).border_color(ca(VERDE, 0.42)))
            .active(|s| s.bg(ca(0xd6f5bd, 0.04))),
        Tono::Peligro => b
            .bg(ca(ROJO, 0.13))
            .border_color(ca(ROJO, 0.5))
            .hover(|s| s.bg(ca(ROJO, 0.26)))
            .active(|s| s.bg(ca(ROJO, 0.09))),
    }
}

/// Un interruptor.
pub fn interruptor(id: impl Into<ElementId>, si: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .w(px(44.))
        .h(px(24.))
        .p(px(2.))
        .rounded_full()
        .cursor_pointer()
        .border_1()
        .when(si, |d| d.bg(degradado(c(VERDE), c(HOJA))).border_color(ca(0xefffd0, 0.4)))
        .when(!si, |d| d.bg(ca(0xd6f5bd, 0.09)).border_color(ca(0xd6f5bd, 0.16)))
        .child(div().size(px(18.)).rounded_full().ml(px(if si { 20. } else { 0. })).bg(c(if si { SOBRE_VERDE } else { TINTA })))
}

/// Una opción de varias, en fila.
pub fn opcion(id: impl Into<ElementId>, texto: impl Into<SharedString>, elegida: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .h(px(34.))
        .px(px(14.))
        .rounded(px(9.))
        .cursor_pointer()
        .font_family(LETRA)
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .when(elegida, |d| d.bg(degradado(c(VERDE), c(HOJA))).text_color(c(SOBRE_VERDE)))
        .when(!elegida, |d| d.text_color(c(SUAVE)).hover(|s| s.bg(ca(0xd6f5bd, 0.08)).text_color(c(TINTA))))
        .child(texto.into())
}

pub fn opciones() -> Div {
    div().flex().flex_wrap().gap(px(3.)).p(px(4.)).rounded(px(13.)).bg(ca(0x000000, 0.35)).border_1().border_color(raya())
}

/// Lo que va por `parte` (de 0 a 1).
pub fn progreso(parte: f32) -> Div {
    div().h(px(6.)).w_full().rounded_full().bg(ca(0x000000, 0.45)).child(
        div().h_full().w(gpui::relative(parte.clamp(0.02, 1.))).rounded_full().bg(degradado(c(HOJA), c(VERDE))),
    )
}

/// Un sello pequeño.
pub fn sello(s: &str, color: u32) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(22.))
        .px(px(9.))
        .rounded(px(7.))
        .bg(ca(color, 0.13))
        .border_1()
        .border_color(ca(color, 0.42))
        .child(espaciado(s, 10.5, 1.2, LETRA, color))
}
