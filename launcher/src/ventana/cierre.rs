//! Cerrar el launcher apaga los servidores que tiene encendidos: si hay alguno, antes se pregunta.
use super::{parrafo, Launcher};
use crate::estilo::*;
use crate::servidor;
use gpui::{div, prelude::*, px, Context, Stateful, Window};

impl Launcher {
    /// Si la ventana puede cerrarse ya. Si no, deja la pregunta a la vista.
    pub(super) fn puede_cerrarse(&mut self, cx: &mut Context<Self>) -> bool {
        self.recoger_lo_escrito(cx);
        self.por_cerrar = !servidor::en_marcha().is_empty();
        cx.notify();
        !self.por_cerrar
    }

    pub(super) fn cuadro_de_cierre(&self, cx: &mut Context<Self>) -> Option<Stateful<gpui::Div>> {
        if !self.por_cerrar {
            return None;
        }
        let no = |yo: &mut Self, cx: &mut Context<Self>| {
            yo.por_cerrar = false;
            cx.notify();
        };
        let cuadro = panel()
            .id("cuadro-de-cierre")
            .occlude()
            .on_click(|_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            .gap(px(16.))
            .w(px(540.))
            .p(px(26.))
            .bg(c(PANEL))
            .shadow_lg()
            .child(titular(24.).child("Tu servidor está encendido"))
            .child(parrafo("Al cerrar el launcher se guarda el mundo y el servidor se apaga: quien esté jugando sale. Si solo quieres quitarlo de en medio, minimízalo."))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(10.))
                    .child(boton("cierre-minimizar", Tono::Normal, 40.).child("Minimizar").on_click(cx.listener(move |yo, _, window, cx| {
                        no(yo, cx);
                        window.minimize_window();
                    })))
                    .child(boton("cierre-si", Tono::Peligro, 40.).child("Apagar y cerrar").on_click(|_, window, _| window.remove_window())),
            );
        Some(
            div()
                .id("detras-del-cierre")
                .occlude()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(ca(0x000000, 0.66))
                .on_click(cx.listener(move |yo, _: &gpui::ClickEvent, _: &mut Window, cx| no(yo, cx)))
                .child(cuadro),
        )
    }
}
