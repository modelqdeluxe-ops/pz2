//! La ventana que avisa de una versión nueva. No se cambia nada hasta que el jugador lo dice.
use super::{parrafo, Actualizacion, Juego, Launcher};
use crate::estilo::*;
use crate::{novedades, servidor};
use gpui::{div, prelude::*, px, Context, Div, FontWeight, Stateful};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

/// Con el launcher abierto días, por un servidor encendido, también se entera.
const CADA: Duration = Duration::from_secs(30 * 60);

pub struct Aviso {
    mirado: Instant,
    /// «Ahora no» a esa versión: queda el botón de arriba, y no se insiste hasta que haya otra o se abra de nuevo.
    dejada: Option<u64>,
}

impl Default for Aviso {
    fn default() -> Self {
        Self { mirado: Instant::now(), dejada: None }
    }
}

impl Launcher {
    pub(super) fn buscar_novedades(&mut self) {
        if matches!(self.actualizacion, Actualizacion::Nada) && self.novedad.mirado.elapsed() > CADA {
            self.novedad.mirado = Instant::now();
            let (a, r) = channel();
            std::thread::spawn(move || {
                let _ = a.send(novedades::buscar());
            });
            self.actualizacion = Actualizacion::Buscando(r);
        }
    }

    pub(super) fn cuadro_de_novedad(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !matches!(self.estado, Juego::Parado) {
            return None;
        }
        let cuadro = panel().id("cuadro-de-novedad").occlude().flex().flex_col().gap(px(16.)).w(px(540.)).p(px(26.)).bg(c(PANEL)).shadow_lg();
        let cuadro = match &self.actualizacion {
            Actualizacion::Hay(n) if self.novedad.dejada != Some(n.numero) => {
                let numero = n.numero;
                let dice = if n.falta_motor {
                    "A Majestic Z le falta una parte para poder jugar. Se descarga ahora y queda listo.".to_string()
                } else {
                    format!("Ha salido la versión {} de Majestic Z y tienes la {}. Tus partidas, servidores, mods y ajustes se quedan como están.", n.nombre(), Self::version().trim_start_matches("Versión "))
                };
                cuadro
                    .child(titular(24.).child(if n.falta_motor { "Falta terminar de instalar" } else { "Hay una actualización disponible" }))
                    .child(parrafo(dice))
                    .when(!servidor::en_marcha().is_empty(), |d| {
                        d.child(texto(14., FontWeight::MEDIUM, AMBAR).line_height(px(21.)).child("Tu servidor guarda, se apaga un momento y vuelve a encenderse solo: quien esté jugando sale."))
                    })
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(10.))
                            .child(boton("novedad-no", Tono::Normal, 40.).child("Ahora no").on_click(cx.listener(move |yo, _, _, cx| {
                                yo.novedad.dejada = Some(numero);
                                cx.notify();
                            })))
                            .child(boton("novedad-si", Tono::Principal, 40.).child(if n.falta_motor { "Descargar" } else { "Actualizar" }).on_click(cx.listener(|yo, _, _, cx| yo.actualizar(cx)))),
                    )
            }
            Actualizacion::Bajando { parte, .. } => cuadro
                .child(titular(24.).child("Actualizando Majestic Z"))
                .child(parrafo("Al terminar, el launcher se cierra y se abre otra vez ya actualizado."))
                .child(progreso(*parte))
                .child(texto(14., FontWeight::MEDIUM, SUAVE).child(format!("{} %", (parte * 100.) as u32))),
            _ => return None,
        };
        Some(div().id("detras-de-la-novedad").occlude().absolute().inset_0().flex().items_center().justify_center().bg(ca(0x000000, 0.66)).child(cuadro))
    }
}
