//! Un cuadro para escribir una línea: con tildes, cursor, pegar y copiar.
use crate::estilo::*;
use gpui::{
    canvas, div, fill, point, prelude::*, px, size, Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, ShapedLine, SharedString, TextRun, UTF16Selection, Window,
};
use std::ops::Range;

const LETRA_DEL_CAMPO: f32 = 14.5;
const TAPADA: char = '•';

pub enum Escrito {
    Cambia,
    /// Se ha pulsado Intro, o se ha ido a otra parte.
    Listo,
}

/// Lo escrito y dónde se escribe, en bytes.
#[derive(Default)]
struct Linea {
    texto: String,
    cursor: usize,
    /// Todo está elegido: lo siguiente que se escriba lo cambia.
    todo: bool,
    /// Lo que el teclado aún está componiendo.
    componiendo: Option<Range<usize>>,
    largo: usize,
}

pub struct Campo {
    l: Linea,
    /// Lo que se ve cuando no hay nada escrito.
    ejemplo: SharedString,
    foco: FocusHandle,
    tapado: bool,
    alto: f32,
    /// Cómo quedó dibujado: para poner el cursor donde se pulsa.
    dibujado: Option<(ShapedLine, Bounds<Pixels>, Pixels)>,
}

impl Linea {
    fn antes(&self) -> usize {
        self.texto[..self.cursor].char_indices().last().map_or(0, |(i, _)| i)
    }

    fn despues(&self) -> usize {
        self.texto[self.cursor..].chars().next().map_or(self.cursor, |c| self.cursor + c.len_utf8())
    }

    /// Pone `nuevo` en el sitio de `donde`, sin pasar de lo que cabe.
    fn cambiar(&mut self, donde: Range<usize>, nuevo: &str) -> Range<usize> {
        let quedan = self.texto.chars().count() - self.texto[donde.clone()].chars().count();
        let nuevo: String = nuevo.chars().map(|c| if c == '\n' || c == '\t' { ' ' } else { c }).filter(|c| !c.is_control()).take(self.largo.saturating_sub(quedan)).collect();
        self.texto.replace_range(donde.clone(), &nuevo);
        self.cursor = donde.start + nuevo.len();
        self.todo = false;
        donde.start..self.cursor
    }

    fn elegido(&self) -> Range<usize> {
        if self.todo {
            0..self.texto.len()
        } else {
            self.cursor..self.cursor
        }
    }

    fn a_utf16(&self, i: usize) -> usize {
        self.texto[..i].encode_utf16().count()
    }

    fn de_utf16(&self, n: usize) -> usize {
        let mut van = 0;
        for (i, c) in self.texto.char_indices() {
            if van >= n {
                return i;
            }
            van += c.len_utf16();
        }
        self.texto.len()
    }

    fn rango(&self, r: Range<usize>) -> Range<usize> {
        self.de_utf16(r.start)..self.de_utf16(r.end)
    }
}

impl EventEmitter<Escrito> for Campo {}

impl Focusable for Campo {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.foco.clone()
    }
}

impl Campo {
    pub fn new(texto: impl Into<String>, ejemplo: impl Into<SharedString>, largo: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let texto = texto.into();
        let foco = cx.focus_handle();
        cx.on_blur(&foco, window, |yo, _, cx| {
            yo.l.todo = false;
            yo.l.componiendo = None;
            cx.emit(Escrito::Listo);
            cx.notify();
        })
        .detach();
        Self { l: Linea { cursor: texto.len(), texto, largo, ..Linea::default() }, ejemplo: ejemplo.into(), foco, tapado: false, alto: 40., dibujado: None }
    }

    /// No se lee lo escrito.
    pub fn tapado(mut self) -> Self {
        self.tapado = true;
        self
    }

    pub fn bajo(mut self) -> Self {
        self.alto = 34.;
        self
    }

    pub fn destapar(&mut self, cx: &mut Context<Self>) {
        self.tapado = !self.tapado;
        cx.notify();
    }

    pub fn tiene_el_foco(&self, window: &Window) -> bool {
        self.foco.is_focused(window)
    }

    pub fn se_lee(&self) -> bool {
        !self.tapado
    }

    pub fn texto(&self) -> &str {
        &self.l.texto
    }

    /// Lo escrito, sin decirlo: lo cambia el programa.
    pub fn poner(&mut self, texto: &str, cx: &mut Context<Self>) {
        if self.l.texto != texto {
            self.l.texto = texto.into();
            self.l.cursor = self.l.texto.len();
            self.l.todo = false;
            self.l.componiendo = None;
            cx.notify();
        }
    }

    fn visible(&self) -> String {
        if self.tapado {
            self.l.texto.chars().map(|_| TAPADA).collect()
        } else {
            self.l.texto.clone()
        }
    }

    /// De un sitio del texto al mismo de lo que se ve, y al revés.
    fn a_visible(&self, i: usize) -> usize {
        if self.tapado {
            self.l.texto[..i].chars().count() * TAPADA.len_utf8()
        } else {
            i
        }
    }

    fn de_visible(&self, i: usize) -> usize {
        if self.tapado {
            self.l.texto.char_indices().nth(i / TAPADA.len_utf8()).map_or(self.l.texto.len(), |(i, _)| i)
        } else {
            i
        }
    }

    fn cambiar(&mut self, donde: Range<usize>, nuevo: &str, cx: &mut Context<Self>) -> Range<usize> {
        let puesto = self.l.cambiar(donde, nuevo);
        cx.emit(Escrito::Cambia);
        cx.notify();
        puesto
    }

    fn tecla(&mut self, t: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (tecla, con) = (&t.keystroke, t.keystroke.modifiers);
        let mover = |yo: &mut Self, a: usize| {
            yo.l.cursor = a;
            yo.l.todo = false;
        };
        match tecla.key.as_str() {
            "enter" => cx.emit(Escrito::Listo),
            "escape" => window.blur(cx),
            "backspace" | "delete" if self.l.todo => drop(self.cambiar(0..self.l.texto.len(), "", cx)),
            "backspace" if con.secondary(cx) => drop(self.cambiar(0..self.l.cursor, "", cx)),
            "backspace" => drop(self.cambiar(self.l.antes()..self.l.cursor, "", cx)),
            "delete" => drop(self.cambiar(self.l.cursor..self.l.despues(), "", cx)),
            "left" => mover(self, self.l.antes()),
            "right" => mover(self, self.l.despues()),
            "home" => mover(self, 0),
            "end" => mover(self, self.l.texto.len()),
            "a" if con.secondary(cx) => self.l.todo = true,
            "v" if con.secondary(cx) => self.pegar(cx),
            "insert" if con.shift => self.pegar(cx),
            "c" | "x" if con.secondary(cx) => {
                if !self.tapado {
                    // Sin nada elegido, todo: es una línea.
                    cx.write_to_clipboard(ClipboardItem::new_string(self.l.texto.clone()));
                    if tecla.key == "x" {
                        self.cambiar(0..self.l.texto.len(), "", cx);
                    }
                }
            }
            // Lo demás lo escribe el sistema por su lado, ya compuesto.
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn pegar(&mut self, cx: &mut Context<Self>) {
        if let Some(texto) = cx.read_from_clipboard().and_then(|c| c.text()) {
            let donde = self.l.elegido();
            self.cambiar(donde, texto.trim(), cx);
        }
    }

    fn sitio(&self, donde: Point<Pixels>) -> usize {
        match &self.dibujado {
            Some((linea, caja, corrido)) if !self.l.texto.is_empty() => self.de_visible(linea.closest_index_for_x(donde.x - caja.left() + *corrido)),
            _ => self.l.texto.len(),
        }
    }
}

impl EntityInputHandler for Campo {
    fn text_for_range(&mut self, r: Range<usize>, justo: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let r = self.l.rango(r);
        *justo = Some(self.l.a_utf16(r.start)..self.l.a_utf16(r.end));
        Some(self.l.texto[r].to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let r = self.l.elegido();
        Some(UTF16Selection { range: self.l.a_utf16(r.start)..self.l.a_utf16(r.end), reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.l.componiendo.as_ref().map(|r| self.l.a_utf16(r.start)..self.l.a_utf16(r.end))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.l.componiendo = None;
    }

    fn replace_text_in_range(&mut self, r: Option<Range<usize>>, texto: &str, _: &mut Window, cx: &mut Context<Self>) {
        let donde = r.map(|r| self.l.rango(r)).or(self.l.componiendo.take()).unwrap_or_else(|| self.l.elegido());
        self.cambiar(donde, texto, cx);
        self.l.componiendo = None;
    }

    fn replace_and_mark_text_in_range(&mut self, r: Option<Range<usize>>, texto: &str, _: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        let donde = r.map(|r| self.l.rango(r)).or(self.l.componiendo.take()).unwrap_or_else(|| self.l.elegido());
        let puesto = self.cambiar(donde, texto, cx);
        self.l.componiendo = (!puesto.is_empty()).then_some(puesto);
    }

    fn bounds_for_range(&mut self, r: Range<usize>, caja: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let (linea, _, corrido) = self.dibujado.as_ref()?;
        let r = self.l.rango(r);
        let x = |i: usize| caja.left() + linea.x_for_index(self.a_visible(i)) - *corrido;
        Some(Bounds::from_corners(point(x(r.start), caja.top()), point(x(r.end), caja.bottom())))
    }

    fn character_index_for_point(&mut self, donde: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.l.a_utf16(self.sitio(donde)))
    }
}

impl Render for Campo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let aqui = self.foco.is_focused(window);
        let (yo, foco) = (cx.entity(), self.foco.clone());
        let (para_dibujar, vacio) = if self.l.texto.is_empty() { (self.ejemplo.clone(), true) } else { (self.visible().into(), false) };
        let (cursor, todo) = (self.a_visible(self.l.cursor), self.l.todo && !vacio);
        let linea = canvas(
            move |_, window, _| {
                let mut letra = gpui::font(LETRA);
                letra.weight = if vacio { FontWeight::NORMAL } else { FontWeight::MEDIUM };
                let tramo = TextRun { len: para_dibujar.len(), font: letra, color: c(if vacio { TENUE } else { TINTA }), background_color: None, underline: None, strikethrough: None };
                window.text_system().shape_line(para_dibujar, px(LETRA_DEL_CAMPO), &[tramo], None)
            },
            move |caja, linea, window, cx| {
                let x = if vacio { px(0.) } else { linea.x_for_index(cursor) };
                // Lo que no cabe se corre, para que se vea donde se escribe.
                let corrido = if aqui { (x - caja.size.width + px(2.)).max(px(0.)) } else { px(0.) };
                window.handle_input(&foco, ElementInputHandler::new(caja, yo.clone()), cx);
                window.with_content_mask(Some(gpui::ContentMask { bounds: caja }), |window| {
                    if todo {
                        window.paint_quad(fill(Bounds::new(caja.origin, size(linea.width() - corrido, caja.size.height)), ca(VERDE, 0.28)));
                    }
                    let _ = linea.paint(point(caja.left() - corrido, caja.top()), caja.size.height, gpui::TextAlign::Left, None, window, cx);
                    if aqui && !todo {
                        window.paint_quad(fill(Bounds::new(point(caja.left() + x - corrido, caja.top()), size(px(1.5), caja.size.height)), c(VERDE)));
                    }
                });
                yo.update(cx, |yo, _| yo.dibujado = Some((linea, caja, corrido)));
            },
        )
        .h(px(20.))
        .w_full();
        div()
            .id("campo")
            .track_focus(&self.foco)
            .on_key_down(cx.listener(Self::tecla))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|yo, e: &MouseDownEvent, window, cx| {
                    window.focus(&yo.foco, cx);
                    yo.l.cursor = yo.sitio(e.position);
                    yo.l.todo = e.click_count > 1;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h(px(self.alto))
            .px(px(13.))
            .rounded(px(10.))
            .bg(ca(0x000000, 0.42))
            .border_1()
            .border_color(if aqui { ca(VERDE, 0.55) } else { raya() })
            .cursor_text()
            .overflow_hidden()
            .child(linea)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn se_escribe_con_tildes_y_sin_pasarse() {
        let mut l = Linea { texto: "año".into(), cursor: "año".len(), largo: 6, ..Linea::default() };
        // Una tilde muerta: primero se compone y luego es la letra.
        let puesta = l.cambiar(l.elegido(), "´");
        assert_eq!((l.texto.as_str(), l.a_utf16(puesta.start)..l.a_utf16(puesta.end)), ("año´", 3..4));
        l.cambiar(puesta, "á");
        l.cursor = l.antes();
        l.cambiar(l.elegido(), "\n12345");
        assert_eq!((l.texto.as_str(), l.a_utf16(l.cursor)), ("año 1á", 5));
        assert_eq!((l.despues(), l.rango(1..2)), (l.texto.len(), 1..3));
        l.todo = true;
        l.cambiar(l.elegido(), "ñu");
        assert_eq!((l.texto.as_str(), l.cursor, l.todo), ("ñu", 3, false));
    }
}
