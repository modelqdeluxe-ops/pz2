//! Crear un servidor: cómo se llama, cómo se juega, con qué mods y con qué reglas. Nada de esto toca lo que ya hay hasta
//! que se pulsa «Crear».
use super::*;
use crate::estilo::opcion;
use crate::mods::taller;
use crate::partidas::Modo;
use crate::ventana::ajustes::{fila, fila_de_opciones};
use gpui::{img, ObjectFit};

/// Cómo se puede jugar en él. Los desafíos son de uno solo.
pub const MODOS: [Modo; 6] = [
    partidas::MODOS[0],
    partidas::MODOS[1],
    partidas::MODOS[2],
    partidas::MODOS[3],
    Modo { clave: "SixMonthsLater", nombre: "Seis meses después", dice: "Ya no hay luz ni agua, casi todo está saqueado y la naturaleza se come las casas." },
    partidas::MODOS[4],
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paso {
    Nombre,
    Modo,
    Mods,
    Reglas,
    Listo,
}

impl Paso {
    pub const TODOS: [(Self, &'static str); 5] =
        [(Self::Nombre, "Nombre"), (Self::Modo, "Cómo se juega"), (Self::Mods, "Mods"), (Self::Reglas, "Reglas"), (Self::Listo, "Listo")];

    fn a(self, cuantos: isize) -> Option<Self> {
        let i = Self::TODOS.iter().position(|(p, _)| *p == self)? as isize + cuantos;
        Self::TODOS.get(usize::try_from(i).ok()?).map(|(p, _)| *p)
    }
}

/// El primer puerto que no tiene otro de los servidores de aquí: dos encendidos a la vez no pueden compartirlo.
fn puerto_libre(hay: &[Suyo]) -> u16 {
    (plan::PORT..).step_by(2).find(|p| !hay.iter().any(|s| s.plan.port == *p)).unwrap_or(plan::PORT)
}

impl Servidores {
    /// Los mapas de los mods van todos puestos, por encima del de siempre: es lo que hace el juego al activar uno.
    pub(super) fn con_mapas_nuevos(&mut self, o: &Ofertas) {
        let Some((nuevo, _)) = &mut self.nuevo else { return };
        let (de_siempre, de_mods): (Vec<&str>, Vec<&str>) = o.mapas.iter().map(|(c, _)| c.as_str()).partition(|c| *c == DE_SIEMPRE);
        let antes: Vec<String> = self.mapas_vistos.clone();
        // Uno que ya se vio y no está puesto es que se ha quitado a mano.
        let puestos: Vec<&str> = nuevo.plan.map.split(';').collect();
        let mut van: Vec<&str> = de_mods.into_iter().filter(|m| puestos.contains(m) || !antes.iter().any(|a| a == m)).collect();
        van.extend(de_siempre);
        self.mapas_vistos = o.mapas.iter().map(|(c, _)| c.clone()).collect();
        nuevo.plan.map = van.join(";");
        let _ = nuevo.guardar();
    }
}

/// El mapa del juego: va siempre, debajo de los demás.
pub(super) const DE_SIEMPRE: &str = "Muldraugh, KY";

impl Launcher {
    pub(super) fn empezar_servidor(&mut self, cx: &mut Context<Self>) {
        let Some(juego) = self.juego.clone() else { return };
        self.recoger_lo_escrito(cx);
        self.error = None;
        let s = &mut self.servidores;
        s.preguntando = None;
        let plan = Plan {
            name: if s.hay.is_empty() { "Mi servidor".into() } else { format!("Mi servidor {}", s.hay.len() + 1) },
            port: puerto_libre(&s.hay),
            game_dir: juego,
            workshop: taller::carpetas(),
            ..Plan::default()
        };
        let nuevo = match servidor::a_medias(plan) {
            Ok(n) => n,
            Err(e) => {
                self.error = Some(format!("No se ha podido preparar la carpeta del servidor: {e}"));
                return cx.notify();
            }
        };
        // Empieza con los mods con los que juega quien lo crea.
        let suyos = Activos::solo_mods(self.mods.activos().to_vec());
        if let Err(e) = suyos.guardar(&nuevo.datos()) {
            self.error = Some(format!("No se han podido preparar los mods del servidor: {e}"));
        }
        let s = &mut self.servidores;
        s.mapas_vistos.clear();
        s.nuevo = Some((nuevo, Paso::Nombre));
        self.mirar_servidor();
        // Mientras se eligen el nombre y el modo, el motor va diciendo qué reglas hay.
        self.servidores.dichas_con = vec!["ninguno".into()];
        self.pedir_ofertas();
        cx.notify();
    }

    fn dejar_de_crear(&mut self, cx: &mut Context<Self>) {
        let s = &mut self.servidores;
        s.preguntando = None;
        if let Some((n, _)) = s.nuevo.take() {
            let _ = std::fs::remove_dir_all(&n.carpeta);
        }
        self.mirar_servidor();
        cx.notify();
    }

    fn crear_servidor(&mut self, encender: bool, cx: &mut Context<Self>) {
        self.recoger_lo_escrito(cx);
        let s = &mut self.servidores;
        s.preguntando = None;
        let Some((nuevo, _)) = s.nuevo.clone() else { return };
        match servidor::terminar(nuevo) {
            Ok(hecho) => {
                s.nuevo = None;
                s.elegido = Some(hecho.carpeta.clone());
                s.parte = Some(Parte::Resumen);
                self.releer_servidores();
                self.mirar_servidor();
                if encender {
                    self.encender_servidor(&hecho);
                }
            }
            Err(e) => self.error = Some(format!("No se ha podido crear el servidor: {e}")),
        }
        cx.notify();
    }

    fn al_paso(&mut self, paso: Paso, cx: &mut Context<Self>) {
        self.recoger_lo_escrito(cx);
        if let Some((_, p)) = &mut self.servidores.nuevo {
            *p = paso;
        }
        self.servidores.campos.clear();
        self.servidores.hoja = reglas::DEL_MUNDO;
        if paso == Paso::Reglas {
            self.pedir_ofertas();
        }
        cx.notify();
    }

    pub(super) fn pagina_de_crear(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some((nuevo, paso)) = self.servidores.nuevo.clone() else { return div() };
        let van = Paso::TODOS.iter().position(|(p, _)| *p == paso).unwrap_or(0);
        let pasos = div().flex().flex_wrap().items_center().gap(px(8.)).children(Paso::TODOS.into_iter().enumerate().map(|(i, (p, nombre))| {
            let (aqui, hecho) = (i == van, i < van);
            div()
                .id(("paso", i))
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(40.))
                .pl(px(7.))
                .pr(px(16.))
                .rounded_full()
                .border_1()
                .cursor_pointer()
                .bg(if aqui { ca(VERDE, 0.12) } else { ca(PANEL, 0.86) })
                .border_color(if aqui { ca(VERDE, 0.42) } else { raya() })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(26.))
                        .rounded_full()
                        .bg(if aqui || hecho { c(VERDE) } else { ca(0xd6f5bd, 0.10) })
                        .child(texto(13., FontWeight::BOLD, if aqui || hecho { SOBRE_VERDE } else { SUAVE }).child((i + 1).to_string())),
                )
                .child(texto(14., FontWeight::SEMIBOLD, if aqui { TINTA } else { SUAVE }).child(nombre))
                .on_click(cx.listener(move |yo, _, _, cx| yo.al_paso(p, cx)))
        }));
        let (dice, contenido) = match paso {
            Paso::Nombre => ("Ponle nombre y decide quién puede entrar.", self.paso_nombre(&nuevo, window, cx)),
            Paso::Modo => ("El punto de partida. En «Reglas» puedes cambiar después lo que quieras.", self.paso_modo(&nuevo, window, cx)),
            Paso::Mods => ("Los que lleva el servidor. Empiezas con los que tienes encendidos para jugar.", self.mods_del_servidor(cx)),
            Paso::Reglas => ("Las mismas de «Mundo abierto»: todo se puede cambiar, ahora y más adelante.", self.editor_de_reglas(window, cx)),
            Paso::Listo => ("Repásalo y enciéndelo.", self.paso_listo(&nuevo, cx)),
        };
        // Siempre a la vista: las reglas son muchas.
        let pie = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .px(px(40.))
            .py(px(14.))
            .border_t_1()
            .border_color(raya())
            .bg(ca(0x000000, 0.35))
            .child(boton("dejar-de-crear", Tono::Normal, 44.).child("Cancelar").on_click(cx.listener(|yo, _, _, cx| yo.dejar_de_crear(cx))))
            .child(div().flex_1())
            .when_some(paso.a(-1), |d, antes| d.child(boton("paso-atras", Tono::Normal, 44.).child("Atrás").on_click(cx.listener(move |yo, _, _, cx| yo.al_paso(antes, cx)))))
            .map(|d| match paso.a(1) {
                Some(sigue) => d.child(
                    con_icono(boton("paso-siguiente", Tono::Principal, 44.), "flecha", Tono::Principal, "Seguir").on_click(cx.listener(move |yo, _, _, cx| yo.al_paso(sigue, cx))),
                ),
                None => d
                    .child(boton("crear-apagado", Tono::Normal, 44.).child("Crear sin encender").on_click(cx.listener(|yo, _, _, cx| yo.crear_servidor(false, cx))))
                    .child(con_icono(boton("crear-y-encender", Tono::Principal, 44.), "rayo", Tono::Principal, "Crear y encender").on_click(cx.listener(|yo, _, _, cx| yo.crear_servidor(true, cx)))),
            });
        let todo = div().flex().flex_col().gap(px(18.)).child(pasos.flex_none()).child(contenido);
        let titulo = "Crear un servidor";
        if paso == Paso::Reglas { Self::hoja_fija(titulo, dice, todo) } else { Self::hoja("crear", titulo, dice, todo) }.child(pie)
    }

    fn paso_nombre(&mut self, nuevo: &Suyo, window: &mut Window, cx: &mut Context<Self>) -> Div {
        panel()
            .flex()
            .flex_col()
            .px(px(26.))
            .pb(px(6.))
            .child(self.fila_nombre(&nuevo.plan, window, cx).border_t_0())
            .child(self.fila_contrasena(&nuevo.plan, window, cx))
            .child(self.fila_plazas(&nuevo.plan, cx))
    }

    fn paso_modo(&mut self, nuevo: &Suyo, window: &Window, cx: &mut Context<Self>) -> Div {
        let columnas = if window.viewport_size().width < px(1180.) { 2 } else { 3 };
        let tarjetas = MODOS.iter().map(|m| {
            let elegido = nuevo.plan.mode == m.clave;
            let dibujo = self.juego.as_ref().map(|j| m.dibujo(j)).filter(|d| d.is_file());
            panel()
                .id(m.clave)
                .flex()
                .items_center()
                .min_w_0()
                .h(px(136.))
                .gap(px(14.))
                .p(px(14.))
                .cursor_pointer()
                .when(elegido, |d| d.border_color(ca(VERDE, 0.7)).bg(ca(0x122010, 0.94)))
                .when(!elegido, |d| d.hover(|s| s.border_color(ca(VERDE, 0.4))))
                .child(match dibujo {
                    Some(d) => div().flex_none().child(img(d).w(px(88.)).h(px(99.)).object_fit(ObjectFit::Contain)),
                    None => div().flex().flex_none().items_center().justify_center().w(px(88.)).child(caja_de_icono("calavera", 56.)),
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(5.))
                        .child(div().flex().items_center().gap(px(8.)).child(titular(if m.nombre.len() > 14 { 15.5 } else { 18. }).whitespace_nowrap().child(m.nombre)).when(elegido, |d| d.child(icono("bien", 16., VERDE))))
                        .child(texto(13.5, FontWeight::NORMAL, SUAVE).line_height(px(19.)).child(m.dice)),
                )
                .on_click(cx.listener(move |yo, _, _, cx| {
                    yo.cambiar_plan(|p| p.mode = m.clave.into());
                    cx.notify();
                }))
        });
        div().grid().grid_cols(columnas).gap(px(14.)).children(tarjetas)
    }

    /// Lo que solo se elige antes de que el mundo empiece.
    pub(super) fn semilla_y_mapas(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<Div> {
        let Some(nuevo) = self.servidores.este().cloned() else { return Vec::new() };
        let semilla = self.campo("semilla", &nuevo.plan.seed, "Al azar", 40, window, cx);
        let mapas = self.servidores.ofertas.as_ref().map_or_else(Vec::new, |o| o.mapas.clone());
        let otros: Vec<(String, String)> = mapas.into_iter().filter(|(c, _)| c != DE_SIEMPRE).collect();
        let puestos: Vec<String> = nuevo.plan.map.split(';').map(str::to_string).collect();
        let mandos = opciones().children(otros.iter().enumerate().map(|(i, (carpeta, nombre))| {
            let (puesto, suya) = (puestos.contains(carpeta), carpeta.clone());
            opcion(("mapa", i), if nombre.is_empty() { carpeta.clone() } else { nombre.clone() }, puesto).on_click(cx.listener(move |yo, _, _, cx| {
                yo.cambiar_plan(|p| {
                    let mut van: Vec<&str> = p.map.split(';').filter(|m| *m != suya).collect();
                    if !puesto {
                        van.insert(0, &suya);
                    }
                    p.map = van.join(";");
                });
                cx.notify();
            }))
        }));
        let mut filas = vec![fila("Semilla", "Con la misma semilla, el botín y las casas salen igual. Vacía, cada mundo es distinto.", div().flex().w(px(240.)).child(semilla)).border_t_0()];
        if !otros.is_empty() {
            filas.push(fila_de_opciones("Mapas de tus mods", "Se añaden al mapa del juego. Luego no se pueden cambiar sin empezar un mundo nuevo.", mandos));
        }
        filas
    }

    fn paso_listo(&mut self, nuevo: &Suyo, cx: &mut Context<Self>) -> Div {
        let p = &nuevo.plan;
        let s = &self.servidores;
        let dato = |que: &'static str, valor: String| {
            div()
                .flex()
                .gap(px(14.))
                .py(px(9.))
                .child(texto(14.5, FontWeight::NORMAL, TENUE).w(px(190.)).flex_none().child(que))
                .child(texto(14.5, FontWeight::SEMIBOLD, TINTA).flex_1().min_w_0().child(valor))
        };
        let cambiadas = match s.reglas.len() {
            0 => "Las del modo, sin cambios".to_string(),
            1 => "Las del modo, con 1 cambio tuyo".to_string(),
            n => format!("Las del modo, con {n} cambios tuyos"),
        };
        let mods = if s.mods.mods.is_empty() { "Ninguno".to_string() } else { s.mods.mods.iter().map(|m| self.mods.nombre(m)).collect::<Vec<_>>().join(", ") };
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                panel()
                    .flex()
                    .flex_col()
                    .px(px(26.))
                    .py(px(16.))
                    .child(dato("Nombre", p.name.clone()))
                    .child(dato("Cómo se juega", modo_de(&p.mode).to_string()))
                    .child(dato("Reglas", cambiadas))
                    .child(dato("Mods", mods))
                    .child(dato("Jugadores a la vez", p.players.to_string()))
                    .child(dato("Contraseña", if p.password.is_empty() { "Sin contraseña: entra quien tenga tu IP y tu puerto".into() } else { "Sí".into() })),
            )
            .child(panel().flex().flex_col().px(px(26.)).pb(px(6.)).child(self.fila_router(p, cx).border_t_0()).child(self.fila_vacio(p, cx)))
            .child(parrafo("Funciona en este ordenador mientras el launcher esté abierto. Puedes salir del juego o minimizarlo; al cerrarlo, se guarda el mundo y el servidor se apaga."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn se_va_y_se_vuelve_por_los_pasos() {
        assert_eq!((Paso::Nombre.a(-1), Paso::Nombre.a(1), Paso::Listo.a(1), Paso::Listo.a(-1)), (None, Some(Paso::Modo), None, Some(Paso::Reglas)));
        assert!(MODOS.iter().all(|m| m.clave != "Challenges") && MODOS.iter().any(|m| m.clave == "SixMonthsLater"));
    }

    #[test]
    fn cada_uno_con_su_puerto_y_los_mapas_de_sus_mods() {
        let suyo = |port| Suyo { carpeta: PathBuf::new(), plan: Plan { port, ..Plan::default() } };
        assert_eq!(puerto_libre(&[]), plan::PORT);
        assert_eq!(puerto_libre(&[suyo(plan::PORT), suyo(plan::PORT + 2)]), plan::PORT + 4);
        let mut s = Servidores { nuevo: Some((Suyo { carpeta: crate::pruebas::carpeta("mapas"), plan: Plan::default() }, Paso::Reglas)), ..Servidores::default() };
        let con = |mapas: &[&str]| Ofertas { mapas: mapas.iter().map(|m| (m.to_string(), String::new())).collect(), ..Ofertas::default() };
        let puesto = |s: &Servidores| s.nuevo.as_ref().unwrap().0.plan.map.clone();
        s.con_mapas_nuevos(&con(&["Muldraugh, KY", "Isla", "Bosque"]));
        assert_eq!(puesto(&s), "Isla;Bosque;Muldraugh, KY");
        // Lo quitado a mano sigue quitado, y lo que ya no está se va.
        s.nuevo.as_mut().unwrap().0.plan.map = "Bosque;Muldraugh, KY".into();
        s.con_mapas_nuevos(&con(&["Muldraugh, KY", "Isla", "Playa"]));
        assert_eq!(puesto(&s), "Playa;Muldraugh, KY");
    }
}
