//! La página de los mods: la lista recomendada y lo que Steam ya tenga, con su interruptor.
use super::{con_icono, parrafo, Juego, Launcher};
use crate::estilo::*;
use crate::mods::catalogo::{self, Ficha, Grupo};
use crate::mods::taller::{self, Descarga, Paso};
use crate::mods::{self, Activos, Mod};
use crate::rutas;
use gpui::{div, prelude::*, px, Context, Div, FontWeight, SharedString, Stateful};
use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver};

/// Lo que se sabe de los mods de este equipo.
#[derive(Default)]
pub struct Mods {
    /// Los instalados, por artículo del Workshop.
    hay: BTreeMap<u64, Vec<Mod>>,
    activos: Activos,
    /// El grupo que se mira; sin él, todos.
    grupo: Option<Grupo>,
    descarga: Option<EnMarcha>,
    /// Los que su autor ha cambiado desde que se bajaron.
    nuevos: Vec<u64>,
    buscando: Option<Receiver<Vec<u64>>>,
    buscado: bool,
    /// El que se ha pedido quitar y falta confirmar.
    por_quitar: Option<u64>,
}

struct EnMarcha {
    descarga: Descarga,
    ids: Vec<u64>,
    paso: Paso,
}

impl Mods {
    pub fn releer(&mut self) {
        self.hay = mods::instalados(&taller::carpetas());
        self.activos = Activos::cargar(&rutas::datos());
    }

    /// Al entrar en la página.
    pub fn abrir(&mut self) {
        self.por_quitar = None;
        self.releer();
        if !self.buscado {
            self.buscado = true;
            let (a, nuevos) = channel();
            std::thread::spawn(move || {
                let _ = a.send(taller::con_version_nueva());
            });
            self.buscando = Some(nuevos);
        }
    }

    /// Cuántos mods se cargarán de los que están instalados.
    pub fn cuantos(&self) -> usize {
        self.activos.mods.iter().filter(|a| self.hay.values().flatten().any(|m| m.id == **a)).count()
    }

    fn activo(&self, articulo: u64) -> bool {
        self.hay.get(&articulo).is_some_and(|l| l.iter().any(|m| self.activos.mods.contains(&m.id)))
    }

    fn sin_instalar(&self) -> Vec<u64> {
        catalogo::TODOS.iter().map(|f| f.id).filter(|id| !self.hay.contains_key(id)).collect()
    }
}

impl Launcher {
    /// Los avisos de la descarga. Devuelve si hay algo nuevo que dibujar.
    pub(super) fn atender_mods(&mut self) -> bool {
        let mut algo = false;
        if let Some(nuevos) = self.mods.buscando.as_ref().and_then(|b| b.try_recv().ok()) {
            self.mods.nuevos = nuevos;
            self.mods.buscando = None;
            algo = true;
        }
        let Some(m) = &mut self.mods.descarga else { return algo };
        let pasos: Vec<Paso> = m.descarga.pasos.try_iter().collect();
        algo |= !pasos.is_empty();
        let mut fin = None;
        for p in pasos {
            match p {
                Paso::Fin(f) => fin = Some(f),
                p => m.paso = p,
            }
        }
        let Some(fin) = fin else { return algo };
        self.mods.descarga = None;
        self.mods.releer();
        self.mods.nuevos.retain(|n| !fin.bien.contains(n));
        // Lo que se instala se activa; lo que ya estaba y solo se pone al día sigue como estaba.
        for id in &fin.bien {
            self.cambiar_mod(*id, true);
        }
        self.error = match (fin.error, fin.mal.as_slice()) {
            (Some(e), _) => Some(e),
            (None, []) => None,
            (None, mal) => {
                let cuales: Vec<String> = mal
                    .iter()
                    .map(|(id, porque)| format!("{}: {porque}", catalogo::de(*id).map_or_else(|| id.to_string(), |f| f.nombre.into())))
                    .collect();
                Some(format!("No se han podido bajar {} mods. {}", mal.len(), cuales.join(" ")))
            }
        };
        true
    }

    fn cambiar_mod(&mut self, articulo: u64, si: bool) {
        self.mods.activos.mods = mods::cambiar(&self.mods.hay, &self.mods.activos.mods, articulo, si);
        if let Err(e) = self.mods.activos.guardar(&rutas::datos()) {
            self.error = Some(format!("No se pudo guardar la lista de mods: {e}"));
        }
    }

    fn bajar_mods(&mut self, ids: Vec<u64>, cx: &mut Context<Self>) {
        if self.mods.descarga.is_some() || ids.is_empty() {
            return;
        }
        self.error = None;
        self.mods.descarga = Some(EnMarcha { descarga: taller::bajar(ids.clone()), ids, paso: Paso::Preparando });
        cx.notify();
    }

    fn quitar_mod(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.mods.por_quitar != Some(id) {
            self.mods.por_quitar = Some(id);
            return cx.notify();
        }
        self.mods.por_quitar = None;
        self.cambiar_mod(id, false);
        if let Err(e) = taller::quitar(id) {
            self.error = Some(format!("No se pudo quitar el mod: {e}"));
        }
        self.mods.releer();
        cx.notify();
    }

    fn fila_de_mod(&self, id: u64, nombre: SharedString, que_hace: SharedString, mb: Option<u32>, cx: &mut Context<Self>) -> Div {
        let m = &self.mods;
        let instalado = m.hay.contains_key(&id);
        let parado = matches!(self.estado, Juego::Parado);
        let bajando = m.descarga.as_ref().filter(|d| d.ids.contains(&id));
        let falta = mods::le_falta(&m.hay, id);
        let necesita: Vec<&str> = catalogo::de(id)
            .map_or(&[][..], |f| f.necesita)
            .iter()
            .filter(|n| !m.hay.contains_key(n))
            .filter_map(|n| catalogo::de(*n).map(|f| f.nombre))
            .collect();
        let nota = if !falta.is_empty() {
            Some((0xffb3a8, format!("Le falta: {}", falta.join(", "))))
        } else if !instalado && !necesita.is_empty() {
            Some((TENUE, format!("Se instala con: {}", necesita.join(", "))))
        } else {
            None
        };
        let mandos = div().flex().flex_none().items_center().gap(px(8.));
        let mandos = match (instalado, bajando) {
            (_, Some(d)) => {
                let ahora = matches!(&d.paso, Paso::Bajando { ahora: Some(a), .. } if *a == id);
                mandos.child(texto(14., FontWeight::MEDIUM, if ahora { AMARILLO } else { TENUE }).child(if ahora { "Bajando…" } else { "En la cola" }))
            }
            (true, None) => {
                let si = m.activo(id);
                let segura = m.por_quitar == Some(id);
                let tono = if segura { Tono::Peligro } else { Tono::Normal };
                mandos
                    .when(m.nuevos.contains(&id), |d| {
                        d.child(
                            boton(("al-dia", id as usize), Tono::Normal, 32.)
                                .child("Actualizar")
                                .on_click(cx.listener(move |yo, _, _, cx| yo.bajar_mods(vec![id], cx))),
                        )
                    })
                    .when(taller::es_mio(id) && parado, |d| {
                        d.child(
                            boton(("quitar", id as usize), tono, 32.)
                                .child(if segura { "¿Seguro?" } else { "Quitar" })
                                .on_click(cx.listener(move |yo, _, _, cx| yo.quitar_mod(id, cx))),
                        )
                    })
                    .child(interruptor(("mod", id as usize), si).when(!parado, |d| d.opacity(0.4).cursor_default()).when(parado, |d| {
                        d.on_click(cx.listener(move |yo, _, _, cx| {
                            yo.cambiar_mod(id, !si);
                            cx.notify();
                        }))
                    }))
            }
            (false, None) => mandos.child(
                con_icono(boton(("instalar", id as usize), Tono::Normal, 34.), "bajar", Tono::Normal, "Instalar")
                    .when(m.descarga.is_some(), |d| d.opacity(0.4).cursor_default())
                    .when(m.descarga.is_none(), |d| d.on_click(cx.listener(move |yo, _, _, cx| yo.bajar_mods(yo.con_lo_que_falta(&[id]), cx)))),
            ),
        };
        div()
            .flex()
            .items_center()
            .gap(px(20.))
            .py(px(12.))
            .border_b_1()
            .border_color(ca(TINTA, 0.08))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(texto(16., FontWeight::SEMIBOLD, TINTA).child(nombre))
                            .children(mb.map(|n| texto(13., FontWeight::NORMAL, TENUE).child(format!("{n} MB")))),
                    )
                    .child(texto(14., FontWeight::NORMAL, TENUE).line_height(px(19.)).child(que_hace))
                    .children(nota.map(|(color, n)| texto(13.5, FontWeight::MEDIUM, color).child(n))),
            )
            .child(
                boton(("en-steam", id as usize), Tono::Normal, 32.)
                    .child("Ver en Steam")
                    .on_click(move |_, _, cx| cx.open_url(&format!("https://steamcommunity.com/sharedfiles/filedetails/?id={id}"))),
            )
            .child(mandos)
    }

    /// Lo pedido y lo que necesita, sin lo que ya está.
    fn con_lo_que_falta(&self, ids: &[u64]) -> Vec<u64> {
        catalogo::con_lo_que_necesitan(ids).into_iter().filter(|id| !self.mods.hay.contains_key(id)).collect()
    }

    fn cabecera_de_mods(&self, cx: &mut Context<Self>) -> Div {
        let m = &self.mods;
        let faltan = m.sin_instalar();
        let caja = div().flex().flex_col().gap(px(14.)).p(px(20.)).rounded(px(8.)).bg(c(PANEL));
        if let Some(d) = &m.descarga {
            let (dice, parte) = match &d.paso {
                Paso::Bajando { hechos, total, ahora } => (
                    match ahora.and_then(catalogo::de) {
                        Some(f) => format!("{hechos} de {total}. Ahora: {}", f.nombre),
                        None => format!("{hechos} de {total}"),
                    },
                    *hechos as f32 / (*total).max(1) as f32,
                ),
                _ => ("Preparando la herramienta de Steam. La primera vez tarda un minuto.".to_string(), 0.),
            };
            return caja
                .child(texto(17., FontWeight::SEMIBOLD, TINTA).child("Instalando mods"))
                .child(parrafo(dice))
                .child(
                    div().h(px(6.)).w_full().rounded_full().bg(ca(0x000000, 0.4)).child(
                        div().h_full().w(gpui::relative(parte.clamp(0.02, 1.))).rounded_full().bg(c(AMARILLO)),
                    ),
                )
                .child(div().flex().child(boton("parar-mods", Tono::Normal, 38.).child("Parar").on_click(cx.listener(|yo, _, _, _| {
                    if let Some(d) = &yo.mods.descarga {
                        d.descarga.parar();
                    }
                }))));
        }
        let mb: u32 = faltan.iter().filter_map(|id| catalogo::de(*id)).map(|f| f.mb).sum();
        let peso = if mb >= 1000 { format!("{:.1} GB", mb as f32 / 1000.).replace('.', ",") } else { format!("{mb} MB") };
        let botones = div()
            .flex()
            .flex_wrap()
            .gap(px(10.))
            .when(!faltan.is_empty(), |d| {
                d.child(
                    con_icono(
                        boton("instalar-todos", Tono::Principal, 40.),
                        "bajar",
                        Tono::Principal,
                        if m.hay.is_empty() { format!("Instalar todos ({peso})") } else { format!("Instalar los {} que faltan ({peso})", faltan.len()) },
                    )
                    .on_click(cx.listener(|yo, _, _, cx| {
                        let ids = yo.con_lo_que_falta(&yo.mods.sin_instalar());
                        yo.bajar_mods(ids, cx);
                    })),
                )
            })
            .when(!m.nuevos.is_empty(), |d| {
                d.child(
                    boton("poner-al-dia", Tono::Normal, 40.)
                        .child(format!("Actualizar {}", m.nuevos.len()))
                        .on_click(cx.listener(|yo, _, _, cx| yo.bajar_mods(yo.mods.nuevos.clone(), cx))),
                )
            })
            .when(m.cuantos() > 0, |d| {
                d.child(boton("ninguno", Tono::Normal, 40.).child("Apagar todos").on_click(cx.listener(|yo, _, _, cx| {
                    let encendidos: Vec<u64> = yo.mods.hay.keys().copied().collect();
                    encendidos.into_iter().for_each(|id| yo.cambiar_mod(id, false));
                    cx.notify();
                })))
            })
            .when(!m.hay.is_empty() && m.cuantos() == 0, |d| {
                d.child(boton("todos", Tono::Normal, 40.).child("Encender todos").on_click(cx.listener(|yo, _, _, cx| {
                    let ids: Vec<u64> = yo.mods.hay.keys().copied().collect();
                    ids.into_iter().for_each(|id| yo.cambiar_mod(id, true));
                    cx.notify();
                })))
            });
        caja.child(texto(17., FontWeight::SEMIBOLD, TINTA).child(match (m.hay.len(), m.cuantos()) {
            (0, _) => "Todavía no hay mods instalados".to_string(),
            (n, 0) => format!("{n} instalados, todos apagados"),
            (n, a) => format!("{n} instalados, {a} encendidos"),
        }))
        .child(parrafo(
            "Se bajan del Workshop de Steam, de la página de cada autor. Los encendidos valen para las partidas nuevas; \
             a una que ya tengas se los pones en «Partidas».",
        ))
        .child(botones)
    }

    pub(super) fn pagina_mods(&self, cx: &mut Context<Self>) -> Div {
        let m = &self.mods;
        let grupos = opciones()
            .child(opcion("grupo-todos", "Todos", m.grupo.is_none()).on_click(cx.listener(|yo, _, _, cx| {
                yo.mods.grupo = None;
                cx.notify();
            })))
            .children(Grupo::TODOS.into_iter().map(|(g, nombre)| {
                opcion(nombre, nombre, m.grupo == Some(g)).on_click(cx.listener(move |yo, _, _, cx| {
                    yo.mods.grupo = Some(g);
                    cx.notify();
                }))
            }));
        let seccion = |titulo: &'static str| texto(19., FontWeight::BOLD, TINTA).pt(px(22.)).pb(px(4.)).child(titulo);
        let mut lista = div().flex().flex_col();
        for (g, titulo) in Grupo::TODOS {
            if m.grupo.is_some_and(|x| x != g) {
                continue;
            }
            lista = lista.child(seccion(titulo));
            for f in catalogo::TODOS.iter().filter(|f| f.grupo == g) {
                let Ficha { id, nombre, que_hace, mb, .. } = *f;
                lista = lista.child(self.fila_de_mod(id, nombre.into(), que_hace.into(), Some(mb), cx));
            }
        }
        // Lo que el jugador tenga por su cuenta en Steam.
        let otros: Vec<u64> = m.hay.keys().copied().filter(|id| catalogo::de(*id).is_none()).collect();
        if m.grupo.is_none() && !otros.is_empty() {
            lista = lista.child(seccion("Otros que ya tenías en Steam"));
            for id in otros {
                let nombres: Vec<&str> = m.hay[&id].iter().map(|m| if m.nombre.is_empty() { m.id.as_str() } else { m.nombre.as_str() }).collect();
                let nota = "No está en la lista probada con este motor.";
                lista = lista.child(self.fila_de_mod(id, nombres.join(", ").into(), nota.into(), None, cx));
            }
        }
        Self::hoja("mods", "Mods", div().flex().flex_col().gap(px(18.)).child(self.cabecera_de_mods(cx)).child(div().flex().child(grupos)).child(lista))
    }

    /// En «Partidas»: los mods de una, y el botón para ponerle los encendidos ahora.
    pub(super) fn mods_de_partida(&self, i: usize, carpeta: std::path::PathBuf, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let ahora = &self.mods.activos;
        let suyos = Activos::de_partida(&carpeta);
        let iguales = suyos.mods.len() == ahora.mods.len() && suyos.mods.iter().all(|m| ahora.mods.contains(m));
        (!iguales && matches!(self.estado, Juego::Parado)).then(|| {
            let letra = if ahora.mods.is_empty() { "Quitarle los mods".to_string() } else { format!("Ponerle los mods ({})", ahora.mods.len()) };
            boton(("mods-de", i), Tono::Normal, 38.).child(letra).on_click(cx.listener(move |yo, _, _, cx| {
                if let Err(e) = yo.mods.activos.guardar_en_partida(&carpeta) {
                    yo.error = Some(format!("No se pudo cambiar los mods de la partida: {e}"));
                }
                cx.notify();
            }))
        })
    }
}
