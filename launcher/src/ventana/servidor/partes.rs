//! Las demás partes de la página de un servidor: quién juega, sus mods, sus copias, su registro y sus ajustes.
use super::*;
use crate::mods;
use crate::servidor::{guardar_nombres, plan};
use crate::ventana::ajustes::{fila, fila_de_opciones};
use crate::ventana::consumo;

/// Uno de sus tres papeles con nombres.
#[derive(Clone, Copy)]
struct Papel {
    archivo: &'static str,
    titulo: &'static str,
    dice: &'static str,
    campo: &'static str,
}

const PERMITIDOS: Papel = Papel {
    archivo: plan::ALLOWED,
    titulo: "Los que pueden entrar",
    dice: "Solo cuenta con «Solo entran los de mi lista» encendido.",
    campo: "*permitir",
};
const VETADOS: Papel = Papel { archivo: plan::BANNED, titulo: "Los que no pueden entrar", dice: "Ni aunque sepan la contraseña. Quítalos de aquí para perdonarlos.", campo: "*vetar" };
const AYUDANTES: Papel = Papel {
    archivo: plan::ADMINS,
    titulo: "Los que te ayudan a llevarlo",
    dice: "Desde el chat del juego pueden echar y vetar a otros, avisar a todos, guardar y apagar el servidor.",
    campo: "*ayudar",
};

impl Papel {
    fn de(clave: &str) -> Option<Self> {
        [PERMITIDOS, VETADOS, AYUDANTES].into_iter().find(|p| p.campo == clave)
    }
}

impl Launcher {
    // --- Quién juega ---

    pub(super) fn jugadores(&mut self, este: &Suyo, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let dentro = self.servidores.estado(&este.carpeta).map_or_else(Vec::new, |e| e.jugadores.clone());
        let filas = dentro.iter().enumerate().map(|(i, j)| {
            let orden = |id: &'static str, que: &'static str, letra: &'static str| {
                let clave = format!("{que} {}", j.nombre);
                let seguro = self.por_confirmar(&clave);
                let nombre = j.nombre.clone();
                boton((id, i), if seguro { Tono::Peligro } else { Tono::Normal }, 34.).child(if seguro { "¿Seguro?" } else { letra }).on_click(cx.listener(move |yo, _, _, cx| {
                    if yo.seguro(&clave, cx) {
                        yo.ordenar(format!("{que}\t{nombre}\t"), "Ya no está en el servidor.");
                    }
                }))
            };
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .py(px(11.))
                .border_t_1()
                .border_color(raya())
                .child(texto(15., FontWeight::SEMIBOLD, TINTA).flex_1().min_w_0().truncate().child(j.nombre.clone()))
                .child(texto(13.5, FontWeight::NORMAL, TENUE).child(format!("{} ms", j.ping)))
                .child(orden("echar", "echa", "Echar"))
                .child(orden("vetar", "veta", "Vetar"))
        });
        let solo = este.plan.only_allowed;
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                panel()
                    .flex()
                    .flex_col()
                    .p(px(22.))
                    .child(titular(17.).pb(px(8.)).child("Jugando ahora"))
                    .children(filas)
                    .when(dentro.is_empty(), |d| d.child(parrafo("Nadie ahora mismo."))),
            )
            .child(
                panel().px(px(22.)).pb(px(4.)).child(
                    fila(
                        "Solo entran los de mi lista",
                        "Aunque alguien tenga tu IP y la contraseña, si su nombre no está en la lista no entra. A cambio, tienes que apuntar a cada amigo.",
                        interruptor("solo-mi-lista", solo).on_click(cx.listener(move |yo, _, _, cx| {
                            yo.cambiar_plan(|p| p.only_allowed = !solo);
                            cx.notify();
                        })),
                    )
                    .border_t_0(),
                ),
            )
            .when(solo, |d| d.child(self.papel(este, PERMITIDOS, window, cx)))
            .child(self.papel(este, AYUDANTES, window, cx))
            .child(self.papel(este, VETADOS, window, cx))
    }

    fn papel(&mut self, este: &Suyo, p: Papel, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let nombres = plan::names(&este.carpeta.join(p.archivo));
        let campo = self.campo(p.campo, "", "Su nombre en el juego", 32, window, cx);
        let chapas = nombres.into_iter().enumerate().map(|(i, nombre)| {
            let suyo = nombre.clone();
            div()
                .id((p.archivo, i))
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(34.))
                .px(px(13.))
                .rounded_full()
                .border_1()
                .border_color(raya())
                .bg(ca(0xd6f5bd, 0.055))
                .cursor_pointer()
                .hover(|s| s.border_color(ca(ROJO, 0.5)))
                .child(texto(14., FontWeight::SEMIBOLD, TINTA).child(nombre))
                .child(icono("cerrar", 12., TENUE))
                .on_click(cx.listener(move |yo, _, _, cx| {
                    yo.cambiar_nombres(p, |n| n.retain(|x| *x != suyo));
                    cx.notify();
                }))
        });
        panel()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(22.))
            .child(titular(17.).child(p.titulo))
            .child(texto(13.5, FontWeight::NORMAL, TENUE).line_height(px(20.)).child(p.dice))
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .max_w(px(460.))
                    .child(campo)
                    .child(boton(p.titulo, Tono::Normal, 40.).child("Añadir").on_click(cx.listener(move |yo, _, _, cx| {
                        yo.apuntar(p.campo, cx);
                        cx.notify();
                    }))),
            )
            .child(div().flex().flex_wrap().gap(px(8.)).children(chapas))
    }

    /// Lo escrito en el cuadro de un papel, a su lista. Si no es de ninguno, no hace nada.
    pub(super) fn apuntar(&mut self, clave: &str, cx: &mut Context<Self>) {
        let (Some(p), Some(campo)) = (Papel::de(clave), self.servidores.campos.get(clave).cloned()) else { return };
        let nombre = campo.read(cx).texto().trim().to_string();
        if !nombre.is_empty() {
            self.cambiar_nombres(p, |n| {
                if !plan::is_in(n, &nombre) {
                    n.push(nombre.clone());
                }
            });
            campo.update(cx, |c, cx| c.poner("", cx));
        }
    }

    fn cambiar_nombres(&mut self, p: Papel, f: impl FnOnce(&mut Vec<String>)) {
        let Some(este) = self.servidores.este() else { return };
        let archivo = este.carpeta.join(p.archivo);
        let mut nombres = plan::names(&archivo);
        f(&mut nombres);
        match guardar_nombres(&archivo, &nombres) {
            Ok(()) => self.ordenar("relee", ""),
            Err(e) => self.error = Some(format!("No se ha podido guardar la lista: {e}")),
        }
    }

    // --- Sus mods ---

    pub(super) fn mods_del_servidor(&mut self, cx: &mut Context<Self>) -> Div {
        let s = &self.servidores;
        let (creando, encendido) = (s.creando(), s.este().is_some_and(|e| s.encendido(&e.carpeta)));
        let empezado = s.este().is_some_and(Suyo::empezado);
        let hay = self.mods.instalados();
        let tarjetas = hay.iter().map(|(&id, suyos)| {
            let encendido = suyos.iter().any(|m| s.mods.mods.contains(&m.id));
            let nombre = suyos.iter().map(|m| if m.nombre.is_empty() { m.id.as_str() } else { m.nombre.as_str() }).collect::<Vec<_>>().join(", ");
            let nombre = crate::mods::catalogo::de(id).map_or(nombre, |f| f.nombre.to_string());
            let falta = mods::le_falta(hay, id);
            panel()
                .flex()
                .items_center()
                .min_w_0()
                .gap(px(12.))
                .px(px(18.))
                .py(px(13.))
                .when(encendido, |d| d.border_color(ca(VERDE, 0.32)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(texto(15., FontWeight::SEMIBOLD, TINTA).truncate().child(nombre))
                        .when(!falta.is_empty(), |d| d.child(texto(13., FontWeight::MEDIUM, SOBRE_ROJO).child(format!("Necesita {}", falta.join(", "))))),
                )
                .child(interruptor(("mod-del-servidor", id as usize), encendido).on_click(cx.listener(move |yo, _, _, cx| {
                    yo.cambiar_mods(|yo| mods::cambiar(yo.mods.instalados(), &yo.servidores.mods.mods, id, !encendido));
                    cx.notify();
                })))
        });
        let mios = self.mods.activos();
        let iguales = mios.len() == s.mods.mods.len() && mios.iter().all(|m| s.mods.mods.contains(m));
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                panel()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .p(px(18.))
                    .child(caja_de_icono("mods", 42.))
                    .child(parrafo("Tus amigos juegan con estos mismos mods: al entrar desde «Servidor», en su launcher, se descargan los que les falten.").flex_1().min_w_0())
                    .when(!iguales, |d| {
                        d.child(boton("como-los-mios", Tono::Normal, 40.).child("Poner los que uso yo").on_click(cx.listener(|yo, _, _, cx| {
                            yo.cambiar_mods(|yo| yo.mods.activos().to_vec());
                            cx.notify();
                        })))
                    }),
            )
            .when(!creando && encendido, |d| d.child(aviso("El servidor está encendido: los mods que cambies se ponen la próxima vez que lo enciendas o lo reinicies.".into(), AMBAR)))
            .when(!creando && empezado, |d| {
                d.child(texto(13.5, FontWeight::NORMAL, TENUE).child("Al quitar un mod de un mundo empezado desaparece lo que trajo: sus coches, sus objetos y sus casas. Haz antes una copia."))
            })
            .when(hay.is_empty(), |d| d.child(parrafo("Aún no tienes mods instalados. Instálalos en «Mods» y aparecerán aquí.")))
            .child(div().grid().grid_cols(2).gap(px(12.)).children(tarjetas))
    }

    fn cambiar_mods(&mut self, f: impl FnOnce(&Self) -> Vec<String>) {
        let Some(este) = self.servidores.este().cloned() else { return };
        self.servidores.mods.mods = f(self);
        if let Err(e) = self.servidores.mods.guardar(&este.datos()) {
            self.error = Some(format!("No se han podido guardar los mods del servidor: {e}"));
        }
        // Puede haber carpetas de mods nuevas desde que se creó.
        let ahora = mods::taller::carpetas();
        if este.plan.workshop != ahora {
            self.cambiar_plan(|p| p.workshop = ahora);
        }
        // El que descansa dice sus mods a quien pregunta: que diga los de ahora.
        self.ordenar("relee", "");
        // Las reglas que se sabían eran con los mods de antes: las de ahora se piden al ir a verlas.
        self.servidores.preguntando = None;
    }

    // --- Sus copias ---

    pub(super) fn copias_del_servidor(&mut self, este: &Suyo, cx: &mut Context<Self>) -> Div {
        let s = &self.servidores;
        let e = s.estado(&este.carpeta);
        let (encendido, copiando) = (e.is_some(), e.is_some_and(|e| e.copiando));
        let filas = s.copias.iter().enumerate().map(|(i, copia)| {
            let (volver, borrar) = (format!("volver {}", copia.archivo), format!("borrar {}", copia.archivo));
            let (seguro_volver, seguro_borrar) = (self.por_confirmar(&volver), self.por_confirmar(&borrar));
            let (archivo, ruta) = (copia.archivo.clone(), este.carpeta.join(plan::COPIES).join(&copia.archivo));
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .py(px(12.))
                .border_t_1()
                .border_color(raya())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(texto(15., FontWeight::SEMIBOLD, TINTA).child(copia.cuando.clone()))
                        .child(texto(13.5, FontWeight::NORMAL, TENUE).child(format!("{} · {} MB", copia.porque, copia.mb))),
                )
                .when(encendido, |d| {
                    d.child(
                        boton(("volver-a", i), if seguro_volver { Tono::Peligro } else { Tono::Normal }, 36.)
                            .child(if seguro_volver { "¿Seguro? Lo de después se aparta" } else { "Volver a esta" })
                            .on_click(cx.listener(move |yo, _, _, cx| {
                                if yo.seguro(&volver, cx) {
                                    yo.ordenar(format!("vuelve\t{archivo}"), "Ahora no se puede: hay otra copia en marcha. Prueba en un momento.");
                                }
                            })),
                    )
                })
                .child(
                    boton(("borrar-copia", i), if seguro_borrar { Tono::Peligro } else { Tono::Normal }, 36.)
                        .px(px(10.))
                        .child(icono("papelera", 15., if seguro_borrar { SOBRE_ROJO } else { TENUE }))
                        .when(seguro_borrar, |d| d.child("¿Borrarla?"))
                        .on_click(cx.listener(move |yo, _, _, cx| {
                            if yo.seguro(&borrar, cx) {
                                if let Err(e) = trash::delete(&ruta) {
                                    yo.error = Some(format!("No se pudo mandar la copia a la papelera: {e}"));
                                }
                                if let Some(c) = yo.servidores.elegido.clone() {
                                    yo.servidores.copias = servidor::copias(&c);
                                }
                            }
                        })),
                )
        });
        let cuentan = |cuantas: usize| if cuantas == 0 { "Aún no hay ninguna.".to_string() } else { format!("Hay {cuantas}.") };
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .children(e.filter(|e| !e.copia_fallida.is_empty()).map(|e| aviso(format!("La última copia no se ha podido hacer: {}", e.copia_fallida), ROJO)))
            .child(
                panel()
                    .flex()
                    .flex_col()
                    .p(px(22.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(16.))
                            .pb(px(12.))
                            .child(div().flex().flex_col().flex_1().min_w_0().gap(px(4.)).child(titular(17.).child("Copias del mundo")).child(texto(13.5, FontWeight::NORMAL, TENUE).child(
                                if encendido { cuentan(s.copias.len()) } else { format!("{} Enciende el servidor para hacer una o volver a otra.", cuentan(s.copias.len())) },
                            )))
                            .child(
                                boton("copiar-mundo", Tono::Principal, 42.)
                                    .child(if copiando { "Haciendo la copia…" } else { "Hacer una copia" })
                                    .when(!encendido || copiando, |d| d.opacity(0.45).cursor_default())
                                    .when(encendido && !copiando, |d| d.on_click(cx.listener(|yo, _, _, _| yo.ordenar("copia", "Ya hay una copia en marcha.")))),
                            ),
                    )
                    .children(filas),
            )
            .child(
                panel()
                    .flex()
                    .flex_col()
                    .px(px(22.))
                    .pb(px(4.))
                    .child(
                        fila_de_opciones(
                            "Copia automática",
                            "Por si algo sale mal, o alguien rompe el mundo. Se hace con el servidor encendido y sin echar a nadie. A cambio, cada una ocupa sitio en tu disco.",
                            self.elige_plan("copia-cada", &[(0, "Nunca"), (6, "Cada 6 horas"), (12, "Cada 12 horas"), (24, "Cada día"), (168, "Cada semana")], este.plan.copies_every, |p, n| p.copies_every = n, cx),
                        )
                        .border_t_0(),
                    )
                    .child(fila_de_opciones(
                        "Cuántas se guardan",
                        "Al llegar a esas, la más vieja de las automáticas se borra.",
                        self.elige_plan("copias-guardadas", &[(3, "3"), (7, "7"), (14, "14"), (30, "30")], este.plan.copies_kept, |p, n| p.copies_kept = n, cx),
                    )),
            )
    }

    /// Un número del servidor entre varios.
    fn elige_plan(&self, id: &'static str, valores: &[(u32, &'static str)], ahora: u32, pone: fn(&mut Plan, u32), cx: &mut Context<Self>) -> Div {
        opciones().children(valores.iter().map(|&(n, nombre)| {
            opcion((id, n as usize), nombre, ahora == n).on_click(cx.listener(move |yo, _, _, cx| {
                yo.cambiar_plan(|p| pone(p, n));
                cx.notify();
            }))
        }))
    }

    // --- Lo que cuenta ---

    pub(super) fn registro_del_servidor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let estado = self.servidores.este().and_then(|e| self.servidores.estado(&e.carpeta));
        let abierto = estado.is_some_and(|e| e.fase == Fase::Abierto);
        let que_se_mira = opciones()
            .flex_none()
            .self_start()
            .child(opcion("registro-lo-que-pasa", "Registro", !self.servidores.registro_de_mods).on_click(cx.listener(|yo, _, _, cx| {
                yo.servidores.registro_de_mods = false;
                yo.servidores.registro_scroll.scroll_to_bottom();
                cx.notify();
            })))
            .child(opcion("registro-mods", "Mods", self.servidores.registro_de_mods).on_click(cx.listener(|yo, _, _, cx| {
                yo.servidores.registro_de_mods = true;
                cx.notify();
            })));
        if self.servidores.registro_de_mods {
            let mods = estado.map_or(&[][..], |e| &e.mods);
            return div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(que_se_mira)
                .child(consumo::tabla(consumo::De::Servidor, mods, Some(420.), &self.servidores.consumo_scroll))
                .when(!mods.is_empty(), |d| d.child(div().flex().child(consumo::copiar(mods))));
        }
        let campo = abierto.then(|| self.campo("*decir", "", "Escribe algo y lo leen todos los que están jugando", 200, window, cx));
        let s = &self.servidores;
        let carpeta = s.este().map(|e| e.carpeta.join(plan::LOGS)).unwrap_or_default();
        let entero = s.registro_entero;
        let vistas: Vec<&Linea> = s.registro.iter().rev().filter(|l| entero || l.importante).take(LINEAS_A_LA_VISTA).collect();
        let nada = vistas.is_empty();
        let lineas = vistas.into_iter().rev().map(|l| {
            div()
                .when(entero, |d| d.font_family(if cfg!(windows) { "Consolas" } else { "monospace" }))
                .text_size(px(if entero { 13. } else { 14. }))
                .line_height(px(if entero { 19. } else { 25. }))
                .text_color(c(if l.importante && entero { TINTA } else { SUAVE }))
                .child(if l.texto.is_empty() { " ".to_string() } else { l.texto.clone() })
        });
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(que_se_mira)
            .children(campo.map(|campo| {
                div().flex().gap(px(10.)).child(campo).child(boton("decir", Tono::Principal, 40.).child("Decir a todos").on_click(cx.listener(|yo, _, _, cx| {
                    let Some(campo) = yo.servidores.campos.get("*decir").cloned() else { return };
                    let dice = campo.read(cx).texto().trim().to_string();
                    if !dice.is_empty() {
                        yo.ordenar(format!("di\t{dice}"), "El mundo tiene que estar abierto para decir algo.");
                        campo.update(cx, |c, cx| c.poner("", cx));
                    }
                })))
            }))
            .child(
                panel()
                    .id("registro-del-servidor")
                    .h(px(420.))
                    .overflow_y_scroll()
                    .track_scroll(&s.registro_scroll)
                    .p(px(18.))
                    .children(lineas)
                    .when(nada, |d| d.child(texto(15., FontWeight::NORMAL, TENUE).child("Aquí se apunta lo que pasa mientras está encendido."))),
            )
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(
                        boton("registro-entero", Tono::Normal, 38.).child(if entero { "Ver solo lo importante" } else { "Ver también lo que dice el motor" }).on_click(cx.listener(
                            |yo, _, _, cx| {
                                yo.servidores.registro_entero ^= true;
                                yo.servidores.registro_scroll.scroll_to_bottom();
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        con_icono(boton("copiar-registro", Tono::Normal, 38.), "copiar", Tono::Normal, "Copiar todo")
                            .on_click(cx.listener(|yo, _, _, cx| {
                                let todo = yo.servidores.registro.iter().map(|l| l.texto.as_str()).collect::<Vec<_>>().join("\n");
                                cx.write_to_clipboard(ClipboardItem::new_string(todo));
                            })),
                    )
                    .child(con_icono(boton("abrir-registros", Tono::Normal, 38.), "carpeta", Tono::Normal, "Abrir la carpeta").on_click(move |_, _, cx| cx.reveal_path(&carpeta))),
            )
    }

    // --- Sus ajustes ---

    pub(super) fn fila_nombre(&mut self, p: &Plan, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let campo = self.campo("nombre", &p.name, "Mi servidor", 40, window, cx);
        fila("Nombre", "Lo ven tus amigos al entrar.", div().flex().flex_none().w(px(300.)).child(campo))
    }

    pub(super) fn fila_contrasena(&mut self, p: &Plan, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let campo = self.campo("contrasena", &p.password, "Sin contraseña", 32, window, cx);
        fila("Contraseña", "Quien entra tiene que saberla. Sin ella entra cualquiera que tenga tu IP y tu puerto.", div().flex().flex_none().w(px(300.)).child(campo))
    }

    pub(super) fn fila_plazas(&self, p: &Plan, cx: &mut Context<Self>) -> Div {
        fila_de_opciones(
            "Jugadores a la vez",
            "Cuántos caben. Cuantos más haya dentro, más trabaja este ordenador y más internet de subida hace falta.",
            self.elige_plan("plazas", &[(2, "2"), (4, "4"), (8, "8"), (12, "12"), (16, "16"), (24, "24"), (32, "32")], p.players, |p, n| p.players = n, cx),
        )
    }

    pub(super) fn fila_router(&self, p: &Plan, cx: &mut Context<Self>) -> Div {
        let si = p.router;
        fila(
            "Abrir la puerta de mi router",
            "Se lo pide a tu router para que tus amigos puedan entrar desde sus casas, y la cierra al apagar el servidor. Apagado, solo entran desde la tuya o si abres el puerto a mano.",
            interruptor("router", si).on_click(cx.listener(move |yo, _, _, cx| {
                yo.cambiar_plan(|p| p.router = !si);
                cx.notify();
            })),
        )
    }

    pub(super) fn fila_vacio(&self, p: &Plan, cx: &mut Context<Self>) -> Div {
        let si = p.goes_on_empty;
        fila(
            "El tiempo corre aunque no haya nadie",
            "La comida se pudre y los cultivos crecen mientras dormís. A cambio, el mundo nunca se cierra y gasta memoria todo el día. Apagado, se queda en pausa y os espera como lo dejasteis.",
            interruptor("sigue-vacio", si).on_click(cx.listener(move |yo, _, _, cx| {
                yo.cambiar_plan(|p| p.goes_on_empty = !si);
                cx.notify();
            })),
        )
    }

    pub(super) fn ajustes_del_servidor(&mut self, este: &Suyo, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = &este.plan;
        let encendido = self.servidores.encendido(&este.carpeta);
        let (puerto, bienvenida) = (self.campo("puerto", &p.port.to_string(), "16261", 5, window, cx), self.campo("bienvenida", &p.welcome, "Nada", 300, window, cx));
        let caja = || panel().flex().flex_col().px(px(26.)).pb(px(6.));
        let (carpeta, suyo) = (este.carpeta.clone(), este.clone());
        let seguro = self.por_confirmar("borrar-servidor");
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                caja()
                    .child(self.fila_nombre(p, window, cx).border_t_0())
                    .child(self.fila_contrasena(p, window, cx))
                    .child(fila("Saludo", "Lo lee cada uno al entrar: tus normas, un aviso…", div().flex().flex_none().w(px(300.)).child(bienvenida)))
                    .child(self.fila_plazas(p, cx)),
            )
            .child(
                caja()
                    .child(self.fila_vacio(p, cx).border_t_0())
                    .when(!p.goes_on_empty, |d| {
                        d.child(fila_de_opciones(
                            "Descansar sin nadie",
                            "Cuánto espera para guardar el mundo y soltar la memoria cuando no queda nadie. Vuelve a abrirse solo cuando alguien entra, que entonces espera unos segundos más.",
                            self.elige_plan("descansa", &[(1, "1 min"), (10, "10 min"), (30, "30 min"), (60, "1 hora"), (0, "Nunca")], p.rests_after, |p, n| p.rests_after = n, cx),
                        ))
                    })
                    .child(fila_de_opciones(
                        "Guardar el mundo",
                        "Si se va la luz, se pierde solo lo de después de la última vez.",
                        self.elige_plan("guarda", &[(5, "Cada 5 min"), (10, "Cada 10 min"), (20, "Cada 20 min"), (30, "Cada 30 min")], p.saves_every, |p, n| p.saves_every = n, cx),
                    )),
            )
            .child(caja().child(self.fila_router(p, cx).border_t_0()).child(fila(
                "Puerto",
                "Por dónde entran. Cámbialo solo si otro programa lo usa: vale desde la próxima vez que se encienda, y tus amigos tienen que poner el nuevo.",
                div().flex().flex_none().w(px(110.)).child(puerto),
            )))
            .child(
                caja()
                    .child(
                        fila(
                            "Su carpeta",
                            carpeta.display().to_string(),
                            con_icono(boton("carpeta-del-servidor", Tono::Normal, 38.), "carpeta", Tono::Normal, "Abrir").on_click(move |_, _, cx| cx.reveal_path(&carpeta)),
                        )
                        .border_t_0(),
                    )
                    .child(fila(
                        "Borrar el servidor",
                        if encendido { "Apágalo antes de borrarlo." } else { "Va a la papelera con su mundo, sus personajes y sus copias." },
                        con_icono(boton("borrar-servidor", Tono::Peligro, 38.), "papelera", Tono::Peligro, if seguro { "¿Seguro?" } else { "Borrar" })
                            .when(encendido, |d| d.opacity(0.45).cursor_default())
                            .when(!encendido, |d| {
                                d.on_click(cx.listener(move |yo, _, _, cx| {
                                    if yo.seguro("borrar-servidor", cx) {
                                        yo.servidores.preguntando = None;
                                        if let Err(e) = servidor::borrar(suyo.clone()) {
                                            yo.error = Some(e);
                                        }
                                        yo.servidores.parte = None;
                                        yo.releer_servidores();
                                        yo.mirar_servidor();
                                    }
                                }))
                            }),
                    )),
            )
    }
}
