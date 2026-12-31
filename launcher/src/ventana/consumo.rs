//! La tabla de lo que consume cada mod: la misma en la consola de la partida y en la de un servidor.
use super::con_icono;
use crate::consumo::{copiable, numero, DeMod, Marcha};
use crate::estilo::*;
use gpui::{div, prelude::*, px, ClipboardItem, Div, FontWeight, ScrollHandle, SharedString};

/// De quién es: cambia a cuánto se va y cómo se llama.
#[derive(Clone, Copy)]
pub enum De {
    Partida,
    Servidor,
}

impl De {
    fn explica(self) -> &'static str {
        match self {
            De::Partida => "Lo que tarda cada mod en cada fotograma, mientras juegas. Cuanto menos, mejor. Si uno pone «Da lag», prueba a jugar sin él.",
            De::Servidor => "Lo que tarda cada mod en cada vuelta del servidor. Cuanto menos, mejor. Si uno pone «Da lag», ese es el que retrasa la partida de todos.",
        }
    }

    fn entre_todos(self, ms: f32) -> String {
        match self {
            De::Partida => format!("Entre todos: {} ms por fotograma. Para ir a 60 FPS, un fotograma entero tiene 16,7.", numero(ms, 1)),
            De::Servidor => format!("Entre todos: {} ms por vuelta. Una vuelta entera tiene 50 para que no haya retrasos.", numero(ms, 1)),
        }
    }
}

const MS: f32 = 74.;
const PEOR: f32 = 84.;
const TIRONES: f32 = 74.;
const ESTADO: f32 = 104.;

fn celda(ancho: f32, dice: impl Into<SharedString>, peso: FontWeight, color: u32) -> Div {
    texto(14., peso, color).flex().flex_none().justify_end().w(px(ancho)).child(dice.into())
}

fn fila(m: &DeMod) -> Div {
    let (dice, color) = match m.marcha {
        Marcha::Bien => ("Va bien", VERDE),
        Marcha::Regular => ("Se nota", AMBAR),
        Marcha::Lag => ("Da lag", ROJO),
    };
    let fuerte = if m.marcha == Marcha::Bien { SUAVE } else { TINTA };
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .py(px(9.))
        .border_b_1()
        .border_color(raya())
        .child(texto(14.5, FontWeight::SEMIBOLD, TINTA).flex_1().min_w_0().truncate().child(m.nombre.clone()))
        .child(celda(MS, numero(m.ms, 2), FontWeight::SEMIBOLD, fuerte))
        .child(celda(PEOR, numero(m.peor, 1), FontWeight::NORMAL, SUAVE))
        .child(celda(TIRONES, m.tirones.to_string(), FontWeight::NORMAL, if m.recientes > 0 { color } else { SUAVE }))
        .child(div().flex().flex_none().justify_end().w(px(ESTADO)).child(sello(dice, color)))
}

/// La tabla con su cabecera; `cabe` es su alto, si no es todo el que haya.
pub fn tabla(de: De, mods: &[DeMod], alto: Option<f32>, scroll: &ScrollHandle) -> Div {
    let cabecera = |ancho, dice: &'static str| celda(ancho, dice, FontWeight::SEMIBOLD, TENUE).text_size(px(12.5));
    let titulos = div()
        .flex()
        .flex_none()
        .items_end()
        .gap(px(12.))
        .pb(px(8.))
        .pr(px(6.))
        .border_b_1()
        .border_color(raya())
        .child(texto(12.5, FontWeight::SEMIBOLD, TENUE).flex_1().child("Mod"))
        .child(cabecera(MS, "ms"))
        .child(cabecera(PEOR, "Lo peor"))
        .child(cabecera(TIRONES, "Tirones"))
        .child(cabecera(ESTADO, "Cómo va"));
    let nada = texto(15., FontWeight::NORMAL, TENUE).child(match de {
        De::Partida => "Juega con mods y, a los pocos segundos de entrar en el mundo, aquí sale cada uno.",
        De::Servidor => "Con el mundo abierto y mods puestos, aquí sale cada uno a los pocos segundos.",
    });
    let caja = panel().flex().flex_col().p(px(18.));
    let caja = match alto {
        Some(alto) => caja.h(px(alto)),
        None => caja.flex_1().min_h_0(),
    };
    let lleno = !mods.is_empty();
    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .when(alto.is_none(), |d| d.flex_1().min_h_0())
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(texto(14., FontWeight::NORMAL, SUAVE).child(de.explica()))
                .when(lleno, |d| d.child(texto(14., FontWeight::SEMIBOLD, TINTA).child(de.entre_todos(mods.iter().map(|m| m.ms).sum())))),
        )
        .child(
            caja.when(lleno, |d| d.child(titulos))
                .when(!lleno, |d| d.child(nada))
                .child(div().id("consumo-de-los-mods").flex_1().min_h_0().overflow_y_scroll().track_scroll(scroll).pr(px(6.)).children(mods.iter().map(fila))),
        )
}

/// El botón que la copia.
pub fn copiar(mods: &[DeMod]) -> impl IntoElement {
    let todo = copiable(mods);
    con_icono(boton("copiar-consumo", Tono::Principal, 38.), "copiar", Tono::Principal, "Copiar todo")
        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(todo.clone())))
}
