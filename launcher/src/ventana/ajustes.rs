//! Los ajustes: rendimiento, pantalla y lo demás.
use super::{con_icono, Launcher};
use crate::ajustes::{Ajustes, ESCALA, PANTALLA, RESOLUCIONES, TAMANOS, TOPES};
use crate::estilo::*;
use gpui::{div, prelude::*, px, Context, Div, FontWeight, SharedString, Stateful};

#[derive(Clone, Copy, PartialEq)]
pub enum Apartado {
    Rendimiento,
    Pantalla,
    General,
}

impl Apartado {
    const TODOS: [(Self, &'static str, &'static str); 3] = [
        (Self::Rendimiento, "Rendimiento", "graficos"),
        (Self::Pantalla, "Pantalla", "monitor"),
        (Self::General, "General", "ajustes"),
    ];

    /// `CUARENTENA_APARTADO` abre en otro: para las capturas de las pruebas.
    pub fn pedido() -> Self {
        let pedido = std::env::var("CUARENTENA_APARTADO").unwrap_or_default();
        Self::TODOS.iter().find(|(_, n, ..)| *n == pedido).map_or(Self::Rendimiento, |(a, ..)| *a)
    }
}

/// Qué es un ajuste y para qué sirve.
fn que_es(titulo: &'static str, ayuda: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(px(200.))
        .gap(px(4.))
        .child(texto(15.5, FontWeight::SEMIBOLD, TINTA).child(titulo))
        .child(texto(13.5, FontWeight::NORMAL, TENUE).line_height(px(20.)).child(ayuda.into()))
}

/// Como [`que_es`], para lo que aún se está afinando: lleva su etiqueta al lado del nombre.
fn que_es_a_prueba(titulo: &'static str, ayuda: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div().flex().items_center().gap(px(10.)).child(texto(15.5, FontWeight::SEMIBOLD, TINTA).child(titulo)).child(
                texto(11.5, FontWeight::SEMIBOLD, AMBAR)
                    .px(px(9.))
                    .py(px(2.))
                    .rounded_full()
                    .border_1()
                    .border_color(ca(AMBAR, 0.45))
                    .bg(ca(AMBAR, 0.12))
                    .child("Experimental"),
            ),
        )
        .child(texto(13.5, FontWeight::NORMAL, TENUE).line_height(px(20.)).child(ayuda.into()))
}

/// Un ajuste con su mando a la derecha.
fn fila(titulo: &'static str, ayuda: impl Into<SharedString>, mando: impl IntoElement) -> Div {
    div().flex().items_center().justify_between().gap(px(28.)).py(px(18.)).border_t_1().border_color(raya()).child(que_es(titulo, ayuda)).child(mando)
}

/// Un ajuste con varias opciones, que van debajo.
fn fila_de_opciones(titulo: &'static str, ayuda: impl Into<SharedString>, mando: Div) -> Div {
    con_opciones(que_es(titulo, ayuda).min_w_0(), mando)
}

fn con_opciones(que_es: Div, mando: Div) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .py(px(18.))
        .border_t_1()
        .border_color(raya())
        .child(que_es)
        .child(div().flex().child(mando))
}

impl Launcher {
    pub(super) fn pagina_ajustes(&self, cx: &mut Context<Self>) -> Div {
        let indice: Vec<_> = Apartado::TODOS.into_iter().map(|(a, nombre, dibujo)| {
            let aqui = self.apartado == a;
            div()
                .id(nombre)
                .flex()
                .items_center()
                .gap(px(13.))
                .h(px(48.))
                .px(px(18.))
                .rounded(px(13.))
                .border_1()
                .cursor_pointer()
                .when(aqui, |d| d.bg(degradado(ca(VERDE, 0.17), ca(HOJA, 0.05))).border_color(ca(VERDE, 0.38)))
                .when(!aqui, |d| d.border_color(ca(0, 0.)).hover(|s| s.bg(ca(0xd6f5bd, 0.05))))
                .child(icono(dibujo, 18., if aqui { TINTA } else { TENUE }))
                .child(texto(15., FontWeight::SEMIBOLD, if aqui { TINTA } else { SUAVE }).flex_1().child(nombre))
                .when(aqui, |d| d.child(div().size(px(8.)).rounded_full().bg(c(VERDE))))
                .on_click(cx.listener(move |yo, _, _, cx| {
                    yo.apartado = a;
                    cx.notify();
                }))
        }).collect();
        let (_, titulo, _) = Apartado::TODOS.into_iter().find(|(a, ..)| *a == self.apartado).expect("uno de ellos");
        let filas = match self.apartado {
            Apartado::Rendimiento => self.ajustes_de_rendimiento(cx),
            Apartado::Pantalla => self.ajustes_de_pantalla(cx),
            Apartado::General => self.ajustes_generales(cx),
        };
        let contenido = div()
            .flex()
            .items_start()
            .gap(px(22.))
            .child(
                div().flex().flex_col().flex_none().w(px(230.)).gap(px(6.)).children(indice).child(
                    panel()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .mt(px(8.))
                        .p(px(16.))
                        .child(texto(14., FontWeight::SEMIBOLD, TINTA).child("Motor Majestic"))
                        .child(texto(13., FontWeight::NORMAL, TENUE).child(Self::version()))
                        .when_some(self.tarjeta.as_ref(), |d, t| {
                            d.child(texto(14., FontWeight::SEMIBOLD, TINTA).mt(px(10.)).child("Tu tarjeta gráfica"))
                                .child(texto(13., FontWeight::NORMAL, TENUE).child(t.nombre.clone()))
                        }),
                ),
            )
            .child(
                panel()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .px(px(28.))
                    .pt(px(24.))
                    .pb(px(8.))
                    .child(titular(21.).pb(px(18.)).child(titulo))
                    .children(filas),
            );
        Self::hoja("ajustes", "Ajustes", "Ya viene a punto para tu equipo. Lo que cambies se nota la próxima vez que entres al juego.", contenido)
    }

    fn interruptor_de(&self, id: &'static str, si: bool, f: fn(&mut Ajustes), cx: &mut Context<Self>) -> Stateful<Div> {
        interruptor(id, si).on_click(cx.listener(move |yo, _, _, cx| yo.cambiar(cx, f)))
    }

    fn ajustes_de_rendimiento(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let a = &self.ajustes;
        let tope = opciones().children(TOPES.iter().map(|&n| {
            let nombre = match n {
                PANTALLA => "Toda la de tu pantalla".to_string(),
                0 => "Sin límite".to_string(),
                n => n.to_string(),
            };
            opcion(("tope", n as usize), nombre, a.tope == n).on_click(cx.listener(move |yo, _, _, cx| yo.cambiar(cx, |a| a.tope = n)))
        }));
        let mut filas = vec![fila_de_opciones(
            "Fluidez",
            "Majestic se ajusta a lo que tu pantalla puede mostrar. Bájala si quieres que tu equipo trabaje menos.",
            tope,
        )];
        // Solo lo que la tarjeta puede hacer: lo demás ni se enseña.
        let t = self.tarjeta.as_ref();
        if let Some(t) = t.filter(|t| t.fsr && t.imagenes > 1) {
            let elegida = a.imagenes.min(t.imagenes);
            let extra = opciones().children([1, 0].into_iter().chain(2..=t.imagenes).map(|n| {
                let nombre = match n {
                    0 => "Automático".to_string(),
                    1 => "Apagado".to_string(),
                    n => format!("× {n}"),
                };
                opcion(("extra", n as usize), nombre, elegida == n).on_click(cx.listener(move |yo, _, _, cx| yo.cambiar(cx, |a| a.imagenes = n)))
            }));
            let ayuda = format!("Crea fotogramas entre los que dibuja tu tarjeta para que todo se mueva más suave. La tuya llega hasta × {}.", t.imagenes);
            filas.push(con_opciones(que_es_a_prueba("Generación de fotogramas", ayuda), extra));
        }
        if let Some(t) = t.filter(|t| t.dlss || t.fsr) {
            let escala = opciones().children(ESCALA.iter().enumerate().map(|(i, &(clave, nombre))| {
                opcion(("escala", i), nombre, a.escala == clave).on_click(cx.listener(move |yo, _, _, cx| yo.cambiar(cx, |a| a.escala = clave.into())))
            }));
            let (titulo, que_hace) = if t.dlss {
                ("NVIDIA DLSS", "La inteligencia artificial de tu RTX reconstruye la imagen: más fotogramas y bordes más limpios.")
            } else {
                ("AMD FSR 3.1", "Dibuja menos y reconstruye la imagen con lo que ya se vio: más fotogramas sin perder el detalle.")
            };
            let que_hace = match &self.escalado {
                Some(como) if a.escala != "off" => format!("{que_hace} {como}"),
                _ => que_hace.to_string(),
            };
            filas.push(con_opciones(que_es_a_prueba(titulo, que_hace), escala));
        }
        // Con DLSS o FSR el tamaño lo ponen ellos.
        if !a.ampliada(t) || t.is_none() {
            let nitidez = opciones().children(RESOLUCIONES.iter().map(|&(n, nombre)| {
                opcion(("nitidez", n as usize), nombre, a.resolucion == n)
                    .on_click(cx.listener(move |yo, _, _, cx| yo.cambiar(cx, |a| a.resolucion = n)))
            }));
            filas.push(fila_de_opciones("Nitidez del mundo", "¿Equipo modesto? Baja un punto: ganas mucha fluidez y casi no se nota.", nitidez));
            filas.push(fila(
                "Aguante en las hordas",
                "Cuando se te echan encima, la imagen se aligera un momento para que nada se trabe.",
                self.interruptor_de("dinamica", a.dinamica, |a| a.dinamica = !a.dinamica, cx),
            ));
        }
        filas
    }

    fn ajustes_de_pantalla(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let a = &self.ajustes;
        let mut filas = vec![fila(
            "Pantalla completa",
            "El juego ocupa todo tu monitor.",
            self.interruptor_de("completa", a.completa, |a| a.completa = !a.completa, cx),
        )];
        if !a.completa {
            let tamano = opciones().children(TAMANOS.iter().enumerate().map(|(i, &t)| {
                opcion(("tamano", i), format!("{} × {}", t.0, t.1), a.tamano == t)
                    .on_click(cx.listener(move |yo, _, _, cx| yo.cambiar(cx, |a| a.tamano = t)))
            }));
            filas.push(fila_de_opciones("Tamaño de la ventana", "Elige cuánto ocupa el juego.", tamano));
            filas.push(fila(
                "Mostrar los FPS",
                "Arriba, en el título de la ventana del juego.",
                self.interruptor_de("ver-fps", a.ver_fps, |a| a.ver_fps = !a.ver_fps, cx),
            ));
        }
        filas.extend([
            fila(
                "Imagen sin cortes",
                "Actívalo si ves la imagen partirse al moverte rápido.",
                self.interruptor_de("vsync", a.vsync, |a| a.vsync = !a.vsync, cx),
            ),
            fila(
                "Ver todo alrededor",
                "Apagado es como el original: lo que tengas detrás no lo ves venir. Encendido, ves también tu espalda.",
                self.interruptor_de("vista", a.vista, |a| a.vista = !a.vista, cx),
            ),
        ]);
        filas
    }

    fn ajustes_generales(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let a = &self.ajustes;
        let datos = crate::rutas::datos();
        vec![
            fila(
                "Carga rápida",
                "Majestic deja el juego preparado mientras tú haces otra cosa, para que abra antes.",
                interruptor("precargar-solo", a.precargar).on_click(cx.listener(|yo, _, _, cx| {
                    yo.cambiar(cx, |a| a.precargar = !a.precargar);
                    yo.mirar_precarga();
                })),
            ),
            fila(
                "Ocultar el launcher al jugar",
                "Vuelve solo cuando sales del juego.",
                self.interruptor_de("minimizar-al-jugar", a.minimizar, |a| a.minimizar = !a.minimizar, cx),
            ),
            fila(
                "Carpeta del juego",
                self.juego.as_ref().map_or("No encontrada.".to_string(), |j| j.display().to_string()),
                con_icono(boton("carpeta", Tono::Normal, 38.), "carpeta", Tono::Normal, "Cambiar")
                    .on_click(cx.listener(|yo, _, window, cx| yo.elegir_carpeta(window, cx))),
            ),
            fila(
                "Tus partidas",
                "Van en su propia carpeta: las del juego original siguen intactas.",
                con_icono(boton("carpeta-de-partidas", Tono::Normal, 38.), "carpeta", Tono::Normal, "Abrir")
                    .on_click(move |_, _, cx| cx.reveal_path(&datos)),
            ),
        ]
    }
}
