//! Los ajustes: rendimiento, pantalla y lo demás.
use super::{con_icono, Launcher};
use crate::ajustes::{elegir, elegir_perfil, recomendado, Ajustes, PERFILES};
use crate::estilo::*;
use crate::{majestic, pantalla};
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
pub(super) fn que_es(titulo: impl Into<SharedString>, ayuda: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(px(200.))
        .gap(px(4.))
        .child(texto(15.5, FontWeight::SEMIBOLD, TINTA).child(titulo.into()))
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
pub(super) fn fila(titulo: &'static str, ayuda: impl Into<SharedString>, mando: impl IntoElement) -> Div {
    div().flex().items_center().justify_between().gap(px(28.)).py(px(18.)).border_t_1().border_color(raya()).child(que_es(titulo, ayuda)).child(mando)
}

/// Un ajuste con varias opciones, que van debajo.
pub(super) fn fila_de_opciones(titulo: &'static str, ayuda: impl Into<SharedString>, mando: Div) -> Div {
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
        Self::hoja("ajustes", "Ajustes", "Ya viene a punto para tu equipo. También puedes cambiarlo dentro del juego, en Opciones.", contenido)
    }

    fn interruptor_de(&self, id: &'static str, si: bool, f: fn(&mut Ajustes), cx: &mut Context<Self>) -> Stateful<Div> {
        interruptor(id, si).on_click(cx.listener(move |yo, _, _, cx| yo.cambiar(cx, f)))
    }

    /// El interruptor de un ajuste que también está en el menú del juego.
    fn si_o_no(&self, clave: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        let si = majestic::is_on(clave);
        interruptor(clave, si).on_click(cx.listener(move |yo, _, _, cx| yo.elegir(cx, || elegir(clave, if si { "off" } else { "on" }))))
    }

    /// Las opciones de uno de esos, con el nombre que ve el jugador.
    fn entre(&self, clave: &'static str, valores: &[(&'static str, &'static str)], cx: &mut Context<Self>) -> Div {
        let ahora = majestic::get(clave);
        opciones().children(valores.iter().enumerate().map(|(i, &(valor, nombre))| {
            opcion((clave, i), nombre, ahora == Some(valor)).on_click(cx.listener(move |yo, _, _, cx| yo.elegir(cx, || elegir(clave, valor))))
        }))
    }

    /// Las de un tamaño: las que tiene el monitor.
    fn entre_tamanos(&self, clave: &'static str, cx: &mut Context<Self>) -> Div {
        let ahora = majestic::get(clave);
        opciones().children(pantalla::opciones(clave, pantalla::principal()).into_iter().enumerate().map(|(i, (valor, nombre))| {
            opcion((clave, i), nombre, ahora == Some(valor.as_str())).on_click(cx.listener(move |yo, _, _, cx| yo.elegir(cx, || elegir(clave, &valor))))
        }))
    }

    fn perfiles(&self, cx: &mut Context<Self>) -> Div {
        let ahora = majestic::get("profile").unwrap_or_default();
        let botones = opciones().children(PERFILES.iter().enumerate().map(|(i, &(perfil, nombre, _))| {
            opcion(("perfil", i), nombre, ahora == perfil).on_click(cx.listener(move |yo, _, _, cx| yo.elegir(cx, || elegir_perfil(perfil))))
        }));
        let que = PERFILES.iter().find(|p| p.0 == ahora).map_or("A tu gusto: has cambiado algo a mano. Elige uno y todo queda listo con un clic.", |p| p.2);
        let suyo = self.tarjeta.as_ref().map(recomendado).filter(|r| *r != ahora).and_then(|r| PERFILES.iter().find(|p| p.0 == r));
        let que = suyo.map_or(que.to_string(), |s| format!("{que} Para tu tarjeta recomendamos «{}».", s.1));
        // El motor quita el recado cuando lo ha puesto todo.
        let puesto = (ahora != "custom" && !ahora.is_empty()).then(|| match majestic::get("pending") == Some(ahora) {
            true => "Guardado. Lo verás la próxima vez que abras el juego.",
            false => "En uso: el juego ya está así.",
        });
        fila_de_opciones("Perfil", que, botones).border_t_0().pt_0().children(puesto.map(|p| {
            div().flex().items_center().gap(px(8.)).child(icono("bien", 15., VERDE)).child(texto(13.5, FontWeight::MEDIUM, SUAVE).child(p))
        }))
    }

    fn ajustes_de_rendimiento(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let elegida = majestic::get("graphics").unwrap_or("auto");
        let con_esa = self.tarjeta.as_ref().map(|t| t.con(elegida));
        let t = con_esa.as_ref();
        let (dlss, fsr) = (t.is_some_and(|t| t.dlss), t.is_some_and(|t| t.fsr));
        let mut filas = vec![
            self.perfiles(cx),
            fila_de_opciones(
                "Fluidez",
                "Cuántos FPS como máximo. «Toda la de tu pantalla» usa todos sus hercios. Los perfiles no la cambian.",
                self.entre(
                    "max_fps",
                    &[("screen", "Toda la de tu pantalla"), ("30", "30"), ("60", "60"), ("90", "90"), ("120", "120"), ("144", "144"), ("165", "165"), ("240", "240"), ("none", "Sin límite")],
                    cx,
                ),
            ),
        ];
        filas.extend(self.con_que_dibuja(elegida, cx));
        // Con DLSS o FSR el tamaño lo ponen ellos.
        let ampliada = majestic::get("upscale") != Some("off") && (dlss || fsr);
        if !ampliada {
            filas.push(fila_de_opciones(
                "Nitidez del mundo",
                "Más baja, muchos más FPS. A cambio, el mundo se ve algo más borroso; los menús y los textos siguen igual de nítidos.",
                self.entre("world_scale", &[("100", "Máxima"), ("83", "Alta"), ("67", "Media"), ("50", "Baja")], cx),
            ));
        }
        let mut suavizado = vec![("off", "Ninguno"), ("fxaa", "Rápido")];
        if dlss || fsr {
            suavizado.push(("taa", if dlss { "Máximo (DLAA)" } else { "Máximo (TAA)" }));
        }
        filas.push(fila_de_opciones("Bordes suaves", if dlss || fsr { "Quita los dientes de sierra. El rápido casi no cuesta, pero ablanda un poco la imagen. El máximo es el más limpio y el que más le pide a tu tarjeta." } else { "Quita los dientes de sierra. Casi no cuesta. A cambio, la imagen queda un poco más blanda." }, self.entre("smoothing", &suavizado, cx)));
        // Solo lo que la tarjeta puede hacer: lo demás ni se enseña.
        if let Some(t) = t.filter(|t| t.fsr && t.imagenes > 1) {
            let extra = [("1", "Apagado"), ("2", "× 2"), ("3", "× 3"), ("4", "× 4")];
            let ayuda = format!("Crea fotogramas entre los que dibuja tu tarjeta para que todo se mueva más suave. La tuya llega hasta × {}. A cambio, el ratón responde un poco más tarde y puede verse algún borde raro al moverte rápido.", t.imagenes);
            filas.push(con_opciones(que_es_a_prueba("Generación de fotogramas", ayuda), self.entre("images", &extra[..t.imagenes as usize], cx)));
        }
        if dlss || fsr {
            let (titulo, que_hace) = if dlss {
                ("NVIDIA DLSS", "La inteligencia artificial de tu RTX reconstruye la imagen: más FPS y bordes más limpios. A cambio, cuanto más rápido el modo, menos detalle fino.")
            } else {
                ("AMD FSR 3.1", "Dibuja menos y reconstruye el resto con lo que ya se vio: más FPS. A cambio, cuanto más rápido el modo, menos detalle fino.")
            };
            let que_hace = match &self.escalado {
                Some(como) if ampliada => format!("{que_hace} {como}"),
                _ => que_hace.to_string(),
            };
            let escala = [("off", "Apagado"), ("quality", "Calidad"), ("balanced", "Equilibrado"), ("performance", "Rendimiento"), ("ultra", "Ultra rendimiento")];
            filas.push(con_opciones(que_es_a_prueba(titulo, que_hace), self.entre("upscale", &escala, cx)));
        }
        filas.extend([
            fila_de_opciones(
                "Sombras de los personajes",
                "Las tuyas y las de los zombis. Sin ellas ganas FPS, sobre todo con hordas. A cambio, el juego se ve más plano.",
                self.entre("shadows", &[("off", "Ninguna"), ("near", "Solo las cercanas"), ("all", "Todas")], cx),
            ),
        ]);
        if !ampliada {
            filas.push(fila(
                "Sin tirones en los momentos difíciles",
                "Si los FPS caen, por ejemplo con una horda encima, la imagen baja de nitidez un momento para que nada se trabe, y luego vuelve.",
                self.si_o_no("dynamic_scale", cx),
            ));
        }
        filas
    }

    /// Con qué habla el juego con la tarjeta: solo lo que este equipo tiene, y si hay entre qué elegir.
    fn con_que_dibuja(&self, elegida: &str, cx: &mut Context<Self>) -> Option<Div> {
        const NOMBRES: [(&str, &str); 3] = [("vulkan", "Vulkan"), ("dx12", "DirectX 12"), ("opengl", "OpenGL")];
        let t = self.tarjeta.as_ref()?;
        let hay: Vec<(&'static str, &'static str)> = NOMBRES.into_iter().filter(|(a, _)| t.apis.iter().any(|b| a == b)).collect();
        let sola = hay.iter().find(|(a, _)| *a == t.api)?.1;
        if hay.len() < 2 { return None; }
        let que_hace = match elegida {
            "vulkan" => "Vulkan: la más rápida en tarjetas modernas, y la única con la que va el DLSS.".to_string(),
            "dx12" => "DirectX 12: la de Windows. Pruébala si con Vulkan ves fallos en la imagen. A cambio, no hay DLSS; el FSR y la generación de fotogramas sí van.".to_string(),
            "opengl" => "OpenGL: la de las tarjetas con años. Pruébala si las otras fallan. A cambio, en una tarjeta moderna da menos FPS y no hay DLSS, FSR ni generación de fotogramas.".to_string(),
            _ => format!("Automática: Majestic Z ha mirado tu equipo y usa {sola}, la que mejor le va. Cámbiala solo si ves fallos en la imagen."),
        };
        let opciones: Vec<_> = std::iter::once(("auto", "Automática")).chain(hay).collect();
        Some(fila_de_opciones("Tecnología gráfica", format!("{que_hace} El cambio se nota la próxima vez que abras el juego."), self.entre("graphics", &opciones, cx)))
    }

    fn ajustes_de_pantalla(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let mut filas = vec![fila("Pantalla completa", "El juego ocupa todo tu monitor. Apagada, va en una ventana.", self.si_o_no("fullscreen", cx))];
        filas.push(if majestic::is_on("fullscreen") {
            fila_de_opciones(
                "Resolución",
                "Las que admite tu monitor. Con más hercios todo se mueve más suave. Más baja que la de tu monitor, más FPS; a cambio, se ve menos nítido.",
                self.entre_tamanos("resolution", cx),
            )
        } else {
            fila_de_opciones("Tamaño de la ventana", "Elige cuánto ocupa el juego.", self.entre_tamanos("size", cx))
        });
        filas.extend([
            fila("Mostrar los FPS", "En la esquina de arriba, mientras juegas.", self.si_o_no("show_fps", cx)),
            fila("Imagen sin cortes", "Para cuando ves la imagen partirse al moverte rápido. A cambio, los FPS no pasan de los hercios de tu pantalla y el ratón responde un poco más tarde.", self.si_o_no("vsync", cx)),
            fila_de_opciones(
                "Lo que ve tu personaje",
                "Como el original: solo ves lo que tienes delante, y un zombi puede llegarte por la espalda. Todo alrededor: ves también lo que tienes detrás. A cambio pierdes el susto, el juego es más fácil y con hordas bajan los FPS.",
                self.entre("view", &[("cone", "Como el original"), ("all", "Todo alrededor")], cx),
            ),
            fila_de_opciones(
                "Descanso en segundo plano",
                "Los FPS del juego mientras estás en otra ventana. Menos, y tu PC queda más libre para lo demás. Al volver, todo sigue como estaba.",
                self.entre("idle_fps", &[("none", "Los mismos"), ("60", "60"), ("30", "30"), ("15", "15"), ("5", "5")], cx),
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
                "Deja el juego preparado mientras tú haces otra cosa, para que abra antes. A cambio, usa algo de espacio en tu disco.",
                interruptor("precargar-solo", a.precargar).on_click(cx.listener(|yo, _, _, cx| {
                    yo.cambiar(cx, |a| a.precargar = !a.precargar);
                    yo.mirar_precarga();
                })),
            ),
            fila(
                "Ocultar el launcher al jugar",
                "Se quita de en medio mientras juegas y vuelve solo cuando sales.",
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
