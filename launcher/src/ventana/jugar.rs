//! Las partidas: empezar una en cualquiera de los modos del juego, con amigos, o seguir con otra.
use super::{con_icono, Juego, Launcher};
use crate::ajustes::Inicio;
use crate::estilo::*;
use crate::partidas::{self, Modo, Partida, MODOS};
use gpui::{div, img, prelude::*, px, Context, Div, FontWeight, ObjectFit, Stateful, Window};
use std::time::SystemTime;

impl Launcher {
    pub(super) fn pagina_partidas(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let columnas = if window.viewport_size().width < px(1180.) { 2 } else { 3 };
        let titulo = |s: &'static str| div().pt(px(14.)).child(espaciado(s, 12., 1.8, LETRA, VERDE));
        let mut contenido = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(div().grid().grid_cols(columnas).gap(px(14.)).children(MODOS.iter().map(|m| self.tarjeta_de_modo(m, cx))))
            .child(self.con_amigos(cx));
        if !self.partidas.is_empty() {
            let ahora = SystemTime::now();
            contenido = contenido
                .child(titulo("Sigue donde lo dejaste"))
                .children(self.partidas.iter().enumerate().map(|(i, p)| self.fila_de_partida(i, p, ahora, cx)));
        }
        Self::hoja("partidas", "Nueva partida", "¿Cómo quieres sobrevivir esta vez?", contenido)
    }

    fn puede_jugar(&self) -> bool {
        matches!(self.estado, Juego::Parado) && self.juego.is_some()
    }

    /// Abre el juego en `inicio` al pulsar `d`, o la apaga si ahora no se puede.
    fn que_abre(&self, d: Stateful<Div>, inicio: Inicio, cx: &mut Context<Self>) -> Stateful<Div> {
        let puede = self.puede_jugar();
        d.when(!puede, |d| d.opacity(0.45).cursor_default())
            .when(puede, |d| d.on_click(cx.listener(move |yo, _, _, cx| yo.jugar(inicio.clone(), cx))))
    }

    fn tarjeta_de_modo(&self, m: &'static Modo, cx: &mut Context<Self>) -> Stateful<Div> {
        let dibujo = self.juego.as_ref().map(|j| m.dibujo(j)).filter(|d| d.is_file());
        let tarjeta = panel()
            .id(m.clave)
            .flex()
            .items_center()
            .min_w_0()
            .h(px(136.))
            .gap(px(14.))
            .p(px(14.))
            .cursor_pointer()
            .hover(|s| s.border_color(ca(VERDE, 0.5)).bg(ca(0x122010, 0.94)))
            .child(match dibujo {
                Some(d) => div().flex_none().child(img(d).w(px(88.)).h(px(99.)).object_fit(ObjectFit::Contain)),
                None => caja_de_icono("calavera", 56.),
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(5.))
                    .child(titular(18.).child(m.nombre))
                    .child(texto(13.5, FontWeight::NORMAL, SUAVE).line_height(px(19.)).child(m.dice)),
            );
        self.que_abre(tarjeta, Inicio::Modo(m.clave), cx)
    }

    fn con_amigos(&self, cx: &mut Context<Self>) -> Div {
        let abrir = con_icono(boton("abrir-a-amigos", Tono::Principal, 40.), "jugar", Tono::Principal, "Abrir partida");
        let unirse = con_icono(boton("unirse", Tono::Normal, 40.), "flecha", Tono::Normal, "Unirme a una");
        panel()
            .flex()
            .items_center()
            .gap(px(16.))
            .p(px(18.))
            .child(caja_de_icono("amigos", 46.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .child(titular(18.).child("Juega con amigos"))
                    .child(texto(13.5, FontWeight::NORMAL, SUAVE).child("Hasta cuatro en el mismo mundo. Uno abre la partida y los demás entran.")),
            )
            .child(self.que_abre(abrir, Inicio::Modo("Host"), cx))
            .child(self.que_abre(unirse, Inicio::Modo("Join"), cx))
    }

    fn fila_de_partida(&self, i: usize, p: &Partida, ahora: SystemTime, cx: &mut Context<Self>) -> Div {
        let (borrar, abrir) = (p.clave(), p.carpeta.clone());
        let segura = self.por_borrar.as_ref() == Some(&borrar);
        let puede = self.puede_jugar();
        let foto = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(104.))
            .h(px(66.))
            .rounded(px(11.))
            .overflow_hidden()
            .bg(ca(VERDE, 0.06))
            .border_1()
            .border_color(raya())
            .map(|d| match p.foto.clone() {
                Some(f) => d.child(img(f).size_full().rounded(px(10.)).object_fit(ObjectFit::Cover)),
                None => d.child(icono("calavera", 26., TENUE)),
            });
        panel()
            .flex()
            .items_center()
            .gap(px(16.))
            .p(px(14.))
            .child(foto)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .child(titular(18.).truncate().child(p.nombre.clone()))
                    .child(texto(14., FontWeight::NORMAL, TENUE).child(format!("{} · {}", p.como(), partidas::hace(p.jugada, ahora)))),
            )
            .children(self.mods_de_partida(i, p.carpeta.clone(), cx))
            .child(
                boton(("abrir", i), Tono::Normal, 38.)
                    .px(px(11.))
                    .child(icono("carpeta", 17., SUAVE))
                    .on_click(move |_, _, cx| cx.reveal_path(&abrir)),
            )
            .child({
                let tono = if segura { Tono::Peligro } else { Tono::Normal };
                boton(("borrar", i), tono, 38.)
                    .px(px(11.))
                    .child(icono("papelera", 17., if segura { SOBRE_ROJO } else { SUAVE }))
                    .when(segura, |d| d.child("¿Borrarla?"))
                    .when(puede, |d| d.on_click(cx.listener(move |yo, _, _, cx| yo.borrar(borrar.clone(), cx))))
                    .when(!puede, |d| d.opacity(0.4).cursor_default())
            })
            .child(self.que_abre(con_icono(boton(("cargar", i), Tono::Principal, 38.), "jugar", Tono::Principal, "Continuar"), Inicio::Cargar(p.clave()), cx))
    }
}
