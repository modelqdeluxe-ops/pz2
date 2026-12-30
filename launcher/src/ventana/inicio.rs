//! La primera página: la marca, jugar, y qué da este motor.
use super::{con_icono, parrafo, Juego, Launcher, Pagina};
use crate::ajustes::Inicio;
use crate::estilo::*;
use gpui::{div, ease_out_quint, img, prelude::*, px, Animation, AnimationExt, Context, Div, FontWeight, Window};
use std::time::Duration;

/// Lo que da el motor: el dibujo, el nombre y qué hace.
const MOTOR: [(&str, &str, &str); 6] = [
    ("nativo", "Rendimiento puro", "Escrito al 100 % en Rust: exprime tu procesador y usa la memoria justa. Sin pausas y sin tirones."),
    ("hilos", "Procesamiento en paralelo", "Reparte el trabajo entre todos los núcleos de tu procesador. Cuantos más tengas, más rápido va."),
    ("monitor", "Renderizado moderno", "Vulkan y DirectX 12: tu tarjeta gráfica dibuja a toda velocidad y el procesador queda libre."),
    ("rayo", "Carga veloz", "Lee y prepara todo al mismo tiempo, y guarda lo ya hecho para abrir antes la próxima vez."),
    ("imagenes", "Generación de fotogramas", "Crea fotogramas nuevos entre los que dibuja tu tarjeta: todo se mueve mucho más suave."),
    ("reescalado", "Reescalado inteligente", "NVIDIA DLSS y AMD FSR 3.1, según tu tarjeta: más fotogramas cuidando el detalle de la imagen."),
];

/// Desde este ancho de ventana caben la marca y el motor uno al lado del otro.
const DOS_COLUMNAS: f32 = 1160.;

impl Launcher {
    pub(super) fn pagina_inicio(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let al_lado = window.viewport_size().width >= px(DOS_COLUMNAS);
        let todo = div()
            .id("inicio")
            .flex()
            .flex_1()
            .min_h_0()
            .gap(px(28.))
            .px(px(40.))
            .pb(px(32.))
            .overflow_y_scroll()
            .child(self.portada(al_lado, cx).when(al_lado, |d| d.w(px(392.)).justify_center()))
            .child(motor().when(al_lado, |d| d.flex_1()))
            .when(!al_lado, |d| d.flex_col());
        div().flex().flex_col().flex_1().min_h_0().child(todo)
    }

    /// La marca y los botones; `alta`: en una columna para ella.
    fn portada(&self, alta: bool, cx: &mut Context<Self>) -> Div {
        let marca = div()
            .relative()
            .flex()
            .flex_col()
            .items_center()
            .child(img("marca.webp").w(px(if alta { 330. } else { 216. })).h(px(if alta { 270. } else { 176.7 })))
            .child(div().pt(px(if alta { 14. } else { 6. })).child(img("nombre.webp").w(px(388.)).h(px(28.5))))
            // Al abrir, llega; después no gasta nada.
            .with_animation("marca", Animation::new(Duration::from_millis(900)).with_easing(ease_out_quint()), |d, t| {
                d.opacity(t).top(px(22. * (1. - t)))
            });
        let botones = || div().flex().gap(px(12.)).when(alta, |d| d.flex_col()).when(!alta, |d| d.justify_center());
        let jugar = |yo: &Self, cx: &mut Context<Self>| yo.boton_de_jugar("jugar", 62., 22., cx).when(!alta, |d| d.w(px(290.)));
        let aviso = |titulo: &'static str, dice: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .pb(px(18.))
                .text_center()
                .child(titular(21.).child(titulo))
                .child(parrafo(dice).text_size(px(15.)).line_height(px(22.)))
        };
        let (aviso, botones) = match (&self.estado, &self.juego) {
            (Juego::Parado, None) => (
                Some(aviso("¿Dónde tienes el juego?", "No aparece en tus bibliotecas de Steam. Instálalo, o elige la carpeta donde está.")),
                botones()
                    .child(
                        con_icono(boton("elegir", Tono::Principal, 58.), "carpeta", Tono::Principal, "Elegir la carpeta")
                            .on_click(cx.listener(|yo, _, window, cx| yo.elegir_carpeta(window, cx))),
                    )
                    .child(con_icono(boton("otra-vez", Tono::Normal, 58.), "recargar", Tono::Normal, "Buscar otra vez").on_click(cx.listener(
                        |yo, _, _, cx| {
                            yo.buscar_juego();
                            yo.mirar_precarga();
                            cx.notify();
                        },
                    ))),
            ),
            (Juego::Jugando { .. }, _) => (
                None,
                botones().child(jugar(self, cx)).child(boton("matar", Tono::Peligro, 58.).child("Cerrar sin guardar").on_click(cx.listener(
                    |yo, _, _, _| {
                        if let Juego::Jugando { partida, .. } = &yo.estado {
                            partida.matar();
                        }
                    },
                ))),
            ),
            _ => {
                let segundo = match self.partidas.first() {
                    Some(p) => {
                        let clave = p.clave();
                        let nombre: String = p.nombre.chars().take(24).collect();
                        con_icono(boton("continuar", Tono::Normal, 58.), "partidas", Tono::Normal, format!("Continuar «{nombre}»"))
                            .on_click(cx.listener(move |yo, _, _, cx| yo.jugar(Inicio::Cargar(clave.clone()), cx)))
                    }
                    None => con_icono(boton("nueva", Tono::Normal, 58.), "mas", Tono::Normal, "Nueva partida")
                        .on_click(cx.listener(|yo, _, _, cx| yo.ir_a(Pagina::Partidas, cx))),
                };
                (None, botones().child(jugar(self, cx)).child(segundo))
            }
        };
        div().flex().flex_col().flex_none().child(marca).child(div().h(px(if alta { 34. } else { 24. }))).children(aviso).child(botones)
    }
}

/// Por qué el motor va como va.
fn motor() -> Div {
    let ficha = |(dibujo, nombre, dice): (&'static str, &'static str, &'static str)| {
        panel()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .justify_center()
            .px(px(18.))
            .py(px(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(caja_de_icono(dibujo, 40.))
                    .child(titular(17.).font_weight(FontWeight::SEMIBOLD).flex_1().min_w_0().line_height(px(21.)).child(nombre)),
            )
            .child(texto(14.5, FontWeight::NORMAL, SUAVE).line_height(px(21.)).pt(px(10.)).child(dice))
    };
    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .min_w_0()
        .child(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .pb(px(2.))
                .child(espaciado("Motor Majestic", 13., 2.2, TITULOS, VERDE))
                .child(titular(27.).pt(px(4.)).child("Rendimiento puro en Rust")),
        )
        .children(MOTOR.chunks(2).map(|dos| div().flex().flex_1().gap(px(14.)).children(dos.iter().map(|&f| ficha(f)))))
}
