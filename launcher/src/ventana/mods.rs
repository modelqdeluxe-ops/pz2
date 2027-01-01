//! La página de los mods: la lista recomendada y lo que Steam ya tenga, con su interruptor.
use super::{con_icono, parrafo, Juego, Launcher};
use crate::estilo::*;
use crate::mods::catalogo::{self, Ficha, Grupo};
use crate::mods::imagenes::Imagenes;
use crate::mods::taller::{self, Descarga, Paso};
use crate::mods::{self, Activos, Mod};
use crate::rutas;
use gpui::{div, img, prelude::*, px, Context, Div, FontWeight, ObjectFit, SharedString, Stateful};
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
    /// Lo que hay en el disco, que se mira en un hilo aparte.
    mirando: Option<Receiver<BTreeMap<u64, Vec<Mod>>>>,
    /// Los que su autor ha cambiado desde que se bajaron.
    nuevos: Vec<u64>,
    buscando: Option<Receiver<Vec<u64>>>,
    buscado: bool,
    /// El que se ha pedido quitar y falta confirmar.
    por_quitar: Option<u64>,
    imagenes: Imagenes,
}

/// La imagen de cada mod en la lista.
const LADO_DE_FOTO: f32 = 88.;

struct EnMarcha {
    descarga: Descarga,
    ids: Vec<u64>,
    paso: Paso,
    /// Es para entrar en un servidor: en las partidas de este jugador siguen apagados.
    para_entrar: bool,
}

impl Mods {
    pub fn releer(&mut self) {
        self.hay = mods::instalados(&taller::carpetas());
        self.mirando = None;
        self.activos = Activos::cargar(&rutas::datos());
    }

    /// Lo mismo sin hacer esperar a la ventana: mientras se mira el disco se enseña lo que ya se sabía.
    pub fn releer_aparte(&mut self) {
        self.activos = Activos::cargar(&rutas::datos());
        let (a, visto) = channel();
        std::thread::spawn(move || {
            let _ = a.send(mods::instalados(&taller::carpetas()));
        });
        self.mirando = Some(visto);
    }

    /// Al entrar en la página.
    pub fn abrir(&mut self) {
        self.por_quitar = None;
        self.releer_aparte();
        self.pedir_imagenes();
        if !self.buscado {
            self.buscado = true;
            let (a, nuevos) = channel();
            std::thread::spawn(move || {
                let _ = a.send(taller::con_version_nueva());
            });
            self.buscando = Some(nuevos);
        }
    }

    /// Las de la lista y las de los que haya puesto el jugador.
    fn pedir_imagenes(&mut self) {
        self.imagenes.pedir(catalogo::TODOS.iter().map(|f| f.id).chain(self.hay.keys().copied()));
    }

    /// Cuántos mods se cargarán de los que están instalados.
    pub fn cuantos(&self) -> usize {
        self.activos.mods.iter().filter(|a| self.hay.values().flatten().any(|m| m.id == **a)).count()
    }

    /// Los encendidos, como los lee el motor.
    pub fn activos(&self) -> &[String] {
        &self.activos.mods
    }

    /// Los que hay, por artículo del Workshop.
    pub fn instalados(&self) -> &BTreeMap<u64, Vec<Mod>> {
        &self.hay
    }

    /// Cómo se llama un mod, para el jugador.
    pub fn nombre<'a>(&'a self, id: &'a str) -> &'a str {
        self.hay.values().flatten().find(|m| m.id == id && !m.nombre.is_empty()).map_or(id, |m| &m.nombre)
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
        if let Some(hay) = self.mods.mirando.as_ref().and_then(|b| b.try_recv().ok()) {
            algo |= self.mods.hay != hay;
            self.mods.hay = hay;
            self.mods.mirando = None;
            self.mods.pedir_imagenes();
        }
        algo |= self.mods.imagenes.atender();
        let Some(m) = &mut self.mods.descarga else { return algo };
        let pasos: Vec<Paso> = m.descarga.pasos.try_iter().collect();
        algo |= !pasos.is_empty();
        let mut fin = None;
        for p in pasos {
            match p {
                Paso::Fin(f) => fin = Some(f),
                Paso::Lista(ids) => m.ids = ids,
                p => m.paso = p,
            }
        }
        let Some(fin) = fin else { return algo };
        let para_entrar = m.para_entrar;
        self.mods.descarga = None;
        self.mods.releer();
        self.mods.nuevos.retain(|n| !fin.bien.contains(n));
        // Lo que se instala se activa; lo que ya estaba y solo se pone al día sigue como estaba.
        for id in fin.bien.iter().filter(|_| !para_entrar) {
            self.cambiar_mod(*id, true);
        }
        self.ya_bajados(para_entrar);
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
        let antes = std::mem::take(&mut self.mods.activos.mods);
        self.mods.activos.mods = mods::cambiar(&self.mods.hay, &antes, articulo, si);
        if si {
            let apagados: Vec<&str> = antes.iter().filter(|a| !self.mods.activos.mods.contains(a)).map(|a| self.mods.nombre(a)).collect();
            if !apagados.is_empty() {
                self.error = Some(format!("Se ha apagado {}: no puede ir junto al que acabas de encender.", apagados.join(", ")));
            }
        }
        if let Err(e) = self.mods.activos.guardar(&rutas::datos()) {
            self.error = Some(format!("No se pudo guardar la lista de mods: {e}"));
        }
    }

    fn bajar_mods(&mut self, ids: Vec<u64>, cx: &mut Context<Self>) {
        if self.mods.descarga.is_some() || ids.is_empty() {
            return;
        }
        self.error = None;
        self.mods.descarga = Some(EnMarcha { descarga: taller::bajar(ids.clone(), Vec::new()), ids, paso: Paso::Preparando, para_entrar: false });
        cx.notify();
    }

    /// Los de un servidor. `false` si ya se está bajando otra cosa.
    pub(super) fn bajar_para_entrar(&mut self, ids: Vec<u64>) -> bool {
        let libre = self.mods.descarga.is_none();
        if libre {
            self.error = None;
            self.mods.descarga = Some(EnMarcha { descarga: taller::bajar(ids.clone(), Vec::new()), ids, paso: Paso::Preparando, para_entrar: true });
        }
        libre
    }

    /// Por dónde va esa descarga: cuántos, de cuántos, y cuál.
    pub(super) fn bajando_para_entrar(&self) -> Option<(usize, usize, &'static str)> {
        let m = self.mods.descarga.as_ref().filter(|m| m.para_entrar)?;
        Some(match m.paso {
            Paso::Bajando { hechos, total, ahora } => (hechos, total, ahora.and_then(catalogo::de).map_or("", |f| f.nombre)),
            _ => (0, m.ids.len(), ""),
        })
    }

    pub(super) fn parar_descarga(&self) {
        if let Some(m) = &self.mods.descarga {
            m.descarga.parar();
        }
    }

    /// Lo que le falte a uno ya instalado.
    fn completar_mod(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.mods.descarga.is_none() {
            self.error = None;
            let ids = self.con_lo_que_falta(&[id]);
            self.mods.descarga = Some(EnMarcha { descarga: taller::bajar(ids.clone(), vec![id]), ids, paso: Paso::Preparando, para_entrar: false });
            cx.notify();
        }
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

    fn tarjeta_de_mod(&self, id: u64, nombre: SharedString, que_hace: SharedString, mb: Option<u32>, cx: &mut Context<Self>) -> Div {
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
        // El que cambia el programa original no tiene aquí qué cambiar.
        let del_original = falta.iter().any(|f| f == "ZombieBuddy");
        let nota = if del_original {
            Some((SOBRE_ROJO, "Está hecho para el motor original: con Majestic no hace nada.".to_string()))
        } else if !falta.is_empty() {
            // Por su nombre, si está en la lista; si no, como lo llama el mod.
            let cuales = if necesita.is_empty() { falta.join(", ") } else { necesita.join(", ") };
            Some((SOBRE_ROJO, format!("Necesita {cuales}")))
        } else {
            None
        };
        let encendido = instalado && m.activo(id);
        let mando = match (instalado, bajando) {
            (_, Some(d)) => {
                let ahora = matches!(&d.paso, Paso::Bajando { ahora: Some(a), .. } if *a == id);
                div().flex_none().child(if ahora { sello("Bajando", VERDE) } else { sello("En la cola", TENUE) })
            }
            (true, None) => div().flex_none().child(interruptor(("mod", id as usize), encendido).when(!parado, |d| d.opacity(0.4).cursor_default()).when(parado, |d| {
                d.on_click(cx.listener(move |yo, _, _, cx| {
                    yo.cambiar_mod(id, !encendido);
                    cx.notify();
                }))
            })),
            (false, None) => div().flex_none().child(
                con_icono(boton(("instalar", id as usize), Tono::Normal, 34.), "bajar", Tono::Normal, "Instalar")
                    .when(m.descarga.is_some(), |d| d.opacity(0.4).cursor_default())
                    .when(m.descarga.is_none(), |d| d.on_click(cx.listener(move |yo, _, _, cx| yo.bajar_mods(yo.con_lo_que_falta(&[id]), cx)))),
            ),
        };
        let foto = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(LADO_DE_FOTO))
            .rounded(px(11.))
            .overflow_hidden()
            .bg(ca(VERDE, 0.06))
            .border_1()
            .border_color(raya())
            .map(|d| match m.imagenes.de(id) {
                Some(f) => d.child(img(f.to_path_buf()).size_full().rounded(px(10.)).object_fit(ObjectFit::Cover)),
                None => d.child(icono("calavera", 26., TENUE)),
            });
        let segura = m.por_quitar == Some(id);
        let pie = div()
            .flex()
            .items_center()
            .gap(px(14.))
            .pt(px(4.))
            .children(mb.map(|n| texto(13., FontWeight::MEDIUM, TENUE).child(format!("{n} MB"))))
            .child(
                div()
                    .id(("en-steam", id as usize))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .cursor_pointer()
                    .child(texto(13., FontWeight::MEDIUM, SUAVE).hover(|s| s.text_color(c(VERDE))).child("Ver en Steam"))
                    .child(icono("externo", 12., TENUE))
                    .on_click(move |_, _, cx| cx.open_url(&format!("https://steamcommunity.com/sharedfiles/filedetails/?id={id}"))),
            )
            .child(div().flex_1())
            .when(instalado && !falta.is_empty() && !del_original && m.descarga.is_none(), |d| {
                d.child(
                    boton(("lo-que-falta", id as usize), Tono::Principal, 30.)
                        .child("Añadirlo")
                        .on_click(cx.listener(move |yo, _, _, cx| yo.completar_mod(id, cx))),
                )
            })
            .when(instalado && bajando.is_none() && m.nuevos.contains(&id), |d| {
                d.child(
                    boton(("al-dia", id as usize), Tono::Normal, 30.)
                        .child("Actualizar")
                        .on_click(cx.listener(move |yo, _, _, cx| yo.bajar_mods(vec![id], cx))),
                )
            })
            .when(instalado && bajando.is_none() && taller::es_mio(id) && parado, |d| {
                d.child(
                    boton(("quitar", id as usize), if segura { Tono::Peligro } else { Tono::Normal }, 30.)
                        .px(px(9.))
                        .child(icono("papelera", 14., if segura { SOBRE_ROJO } else { TENUE }))
                        .when(segura, |d| d.child("¿Quitarlo?"))
                        .on_click(cx.listener(move |yo, _, _, cx| yo.quitar_mod(id, cx))),
                )
            });
        panel()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(8.))
            .p(px(18.))
            .when(encendido, |d| d.border_color(ca(VERDE, 0.32)))
            .child(
                div().flex().gap(px(16.)).child(foto).child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .min_h(px(34.))
                                .gap(px(12.))
                                .child(titular(16.).font_weight(FontWeight::SEMIBOLD).flex_1().min_w_0().line_height(px(20.)).line_clamp(2).child(nombre))
                                .child(mando),
                        )
                        .child(texto(13.5, FontWeight::NORMAL, SUAVE).line_height(px(20.)).child(que_hace)),
                ),
            )
            .children(nota.map(|(color, n)| texto(13., FontWeight::MEDIUM, color).line_height(px(18.)).child(n)))
            .child(div().flex_1())
            .child(pie)
    }

    /// Lo pedido y lo que necesita, sin lo que ya está.
    fn con_lo_que_falta(&self, ids: &[u64]) -> Vec<u64> {
        catalogo::con_lo_que_necesitan(ids).into_iter().filter(|id| !self.mods.hay.contains_key(id)).collect()
    }

    fn cabecera_de_mods(&self, cx: &mut Context<Self>) -> Div {
        let m = &self.mods;
        let faltan = m.sin_instalar();
        if let Some(d) = &m.descarga {
            let (dice, parte) = match &d.paso {
                Paso::Bajando { hechos, total, ahora } => (
                    match ahora.and_then(catalogo::de) {
                        Some(f) => format!("{hechos} de {total}. Ahora: {}", f.nombre),
                        None => format!("{hechos} de {total}"),
                    },
                    *hechos as f32 / (*total).max(1) as f32,
                ),
                _ => ("Conectando con Steam. La primera vez tarda un minuto.".to_string(), 0.),
            };
            return panel()
                .flex()
                .flex_col()
                .gap(px(14.))
                .p(px(22.))
                .child(titular(19.).child("Instalando mods"))
                .child(parrafo(dice))
                .child(progreso(parte))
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
                        format!("Instalar todos · {peso}"),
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
                        .child("Actualizar los que tienes")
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
        botones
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
        let seccion = |titulo: &'static str| div().pt(px(12.)).child(espaciado(titulo, 12., 1.8, LETRA, VERDE));
        let rejilla = || div().grid().grid_cols(2).gap(px(14.));
        let mut lista = div().flex().flex_col().gap(px(14.));
        for (g, titulo) in Grupo::TODOS {
            if m.grupo.is_some_and(|x| x != g) {
                continue;
            }
            let mut suyos = rejilla();
            for f in catalogo::TODOS.iter().filter(|f| f.grupo == g) {
                let Ficha { id, nombre, que_hace, mb, .. } = *f;
                suyos = suyos.child(self.tarjeta_de_mod(id, nombre.into(), que_hace.into(), Some(mb), cx));
            }
            lista = lista.child(seccion(titulo)).child(suyos);
        }
        // Los que ha puesto el jugador, desde aquí o suscrito en Steam.
        let otros: Vec<u64> = m.hay.keys().copied().filter(|id| catalogo::de(*id).is_none()).collect();
        if m.grupo.is_none() && !otros.is_empty() {
            let mut suyos = rejilla();
            for id in otros {
                let nombres: Vec<&str> = m.hay[&id].iter().map(|m| if m.nombre.is_empty() { m.id.as_str() } else { m.nombre.as_str() }).collect();
                let nota = if taller::es_mio(id) { "Lo añadiste tú." } else { "Ya lo tenías en Steam." };
                suyos = suyos.child(self.tarjeta_de_mod(id, nombres.join(", ").into(), nota.into(), None, cx));
            }
            lista = lista.child(seccion("Los tuyos")).child(suyos);
        }
        Self::hoja(
            "mods",
            "Mods",
            "Haz tuyo el apocalipsis: instálalos y enciéndelos con un clic para tu próxima partida.",
            div().flex().flex_col().gap(px(16.)).child(self.cabecera_de_mods(cx)).child(div().flex().child(grupos)).child(lista),
        )
    }

    /// En «Partidas»: los mods de una, y el botón para ponerle los encendidos ahora.
    pub(super) fn mods_de_partida(&self, i: usize, carpeta: std::path::PathBuf, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let ahora = &self.mods.activos;
        let suyos = Activos::de_partida(&carpeta);
        let iguales = suyos.mods.len() == ahora.mods.len() && suyos.mods.iter().all(|m| ahora.mods.contains(m));
        (!iguales && matches!(self.estado, Juego::Parado)).then(|| {
            let letra = if ahora.mods.is_empty() { "Quitarle los mods" } else { "Usar mis mods" };
            boton(("mods-de", i), Tono::Normal, 38.).child(letra).on_click(cx.listener(move |yo, _, _, cx| {
                if let Err(e) = yo.mods.activos.guardar_en_partida(&carpeta) {
                    yo.error = Some(format!("No se pudo cambiar los mods de la partida: {e}"));
                }
                cx.notify();
            }))
        })
    }
}
