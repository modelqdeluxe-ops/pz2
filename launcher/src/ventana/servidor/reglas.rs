//! Las reglas de la partida de un servidor: las mismas que al crear un mundo, con buscador.
use super::*;
use crate::servidor::ofertas::{Clase, Cosa, Regla};
use crate::ventana::ajustes::que_es;

/// Con una búsqueda muy abierta no se dibujan todas.
const MAX_ENCONTRADAS: usize = 60;
const BUSCAR: &str = "*buscar";
/// La hoja de lo que solo se elige al crear el mundo.
pub(in crate::ventana) const DEL_MUNDO: usize = usize::MAX;

impl Launcher {
    /// Pone una regla, o la deja como venía. En un mundo ya empezado hay que decirle también lo de antes.
    pub(super) fn poner_regla(&mut self, clave: &str, valor: Option<String>) {
        let s = &mut self.servidores;
        let Some(este) = s.este().cloned() else { return };
        let de_antes = || {
            let o = s.ofertas.as_ref()?;
            let todas = o.paginas.iter().flat_map(|p| &p.cosas);
            let regla = todas.filter_map(|c| if let Cosa::Regla(r) = c { Some(r) } else { None }).find(|r| r.clave == clave)?;
            Some(o.de_fabrica(regla, &este.plan.mode).to_string())
        };
        let valor = match valor {
            None if este.empezado() => de_antes(),
            v => v,
        };
        match &valor {
            Some(v) => drop(s.reglas.insert(clave.to_string(), v.clone())),
            None => drop(s.reglas.remove(clave)),
        }
        if let Err(e) = servidor::guardar_reglas(&este.carpeta, &s.reglas) {
            self.error = Some(format!("No se han podido guardar las reglas: {e}"));
        } else if let (Some(v), true) = (valor, s.estado(&este.carpeta).is_some_and(|e| e.fase == Fase::Abierto)) {
            self.ordenar(format!("regla\t{clave}\t{v}"), "");
        }
    }

    /// Lo escrito en el cuadro de una.
    pub(super) fn escribir_regla(&mut self, clave: &str, escrito: &str) {
        let s = &self.servidores;
        let (Some(o), Some(este)) = (&s.ofertas, s.este()) else { return };
        let todas = o.paginas.iter().flat_map(|p| &p.cosas);
        let Some(regla) = todas.filter_map(|c| if let Cosa::Regla(r) = c { Some(r) } else { None }).find(|r| r.clave == clave) else { return };
        let ahora = o.valor(regla, &este.plan.mode, &s.reglas).to_string();
        match regla.vale(escrito) {
            Some(v) if v == ahora || regla.vale(&ahora).as_ref() == Some(&v) => {}
            Some(v) => self.poner_regla(clave, Some(v)),
            None => self.error = Some(format!("«{}» no admite «{escrito}»: tiene que ser {}.", regla.nombre, que_admite(regla))),
        }
    }

    pub(super) fn editor_de_reglas(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        // Se toma mientras se dibuja, que los cuadros también son de aquí.
        let Some(mut o) = self.servidores.ofertas.take() else {
            let dice = if self.servidores.preguntando.is_some() {
                "Leyendo todas las reglas de tu juego y de tus mods. Tarda lo que el juego en abrir."
            } else {
                "No se han podido leer las reglas."
            };
            return panel().flex().items_center().gap(px(14.)).p(px(26.)).child(caja_de_icono("ajustes", 42.)).child(parrafo(dice).flex_1()).when(self.servidores.preguntando.is_none(), |d| {
                d.child(boton("preguntar-otra-vez", Tono::Normal, 40.).child("Probar otra vez").on_click(cx.listener(|yo, _, _, cx| {
                    yo.error = None;
                    yo.servidores.dichas_con = vec!["ninguno".into()];
                    yo.pedir_ofertas();
                    cx.notify();
                })))
            });
        };
        let buscador = self.campo(BUSCAR, "", "Buscar: agua, zombis, botín…", 60, window, cx);
        let buscado = buscador.read(cx).texto().trim().to_string();
        // La búsqueda no la mira: no es una regla.
        let del_mundo = self.servidores.creando() && self.servidores.hoja == DEL_MUNDO;
        let hoja = if del_mundo { DEL_MUNDO } else { self.servidores.hoja.min(o.paginas.len().saturating_sub(1)) };
        let suya = self.servidores.creando().then_some((DEL_MUNDO, "Semilla y mapas"));
        let indice = suya.into_iter().chain(o.paginas.iter().enumerate().map(|(i, p)| (i, p.nombre.as_str()))).map(|(i, nombre)| {
            let aqui = buscado.is_empty() && i == hoja;
            div()
                .id(("pagina-de-reglas", i))
                .flex()
                .flex_none()
                .items_center()
                .h(px(38.))
                .px(px(14.))
                .rounded(px(10.))
                .border_1()
                .cursor_pointer()
                .when(aqui, |d| d.bg(ca(VERDE, 0.12)).border_color(ca(VERDE, 0.38)))
                .when(!aqui, |d| d.border_color(ca(0, 0.)).hover(|s| s.bg(ca(0xd6f5bd, 0.05))))
                .child(texto(14., FontWeight::SEMIBOLD, if aqui { TINTA } else { SUAVE }).min_w_0().truncate().child(nombre.to_string()))
                .on_click(cx.listener(move |yo, _, _, cx| {
                    yo.recoger_lo_escrito(cx);
                    yo.servidores.hoja = i;
                    yo.servidores.campos.clear();
                    cx.notify();
                }))
        });
        let indice: Vec<_> = indice.collect();
        let mut filas: Vec<Div> = Vec::new();
        let titulo;
        if buscado.is_empty() && del_mundo {
            titulo = "Semilla y mapas".to_string();
            // Los mapas están en lo que se ha tomado.
            self.servidores.ofertas = Some(o);
            filas = self.semilla_y_mapas(window, cx);
            o = self.servidores.ofertas.take().unwrap_or_default();
        } else if buscado.is_empty() {
            titulo = o.paginas.get(hoja).map_or(String::new(), |p| p.nombre.clone());
            for cosa in o.paginas.get(hoja).map_or(&[][..], |p| &p.cosas) {
                filas.push(match cosa {
                    Cosa::Titulo(t) => div().pt(px(20.)).pb(px(6.)).child(espaciado(t, 12., 1.6, LETRA, VERDE)),
                    Cosa::Regla(r) => self.fila_de_regla(&o, r, None, window, cx),
                });
            }
        } else {
            let hay = o.buscar(&buscado);
            titulo = match hay.len() {
                0 => format!("Nada se llama «{buscado}»"),
                1 => "1 regla".to_string(),
                n if n > MAX_ENCONTRADAS => format!("{n} reglas: escribe algo más para afinar"),
                n => format!("{n} reglas"),
            };
            for (pagina, r) in hay.into_iter().take(MAX_ENCONTRADAS) {
                filas.push(self.fila_de_regla(&o, r, Some(pagina), window, cx));
            }
        }
        let cambiadas = self.servidores.reglas.len();
        self.servidores.ofertas = Some(o);
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .items_start()
            .gap(px(22.))
            .child(
                div()
                    .id("indice-de-reglas")
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w(px(240.))
                    .h_full()
                    .overflow_y_scroll()
                    .gap(px(4.))
                    .child(div().flex().pb(px(8.)).child(buscador))
                    .children(indice)
                    .when(cambiadas > 0 && self.servidores.creando(), |d| {
                        let seguro = self.por_confirmar("reglas-de-fabrica");
                        let dice = if seguro { "¿Seguro?".to_string() } else { format!("Quitar mis cambios ({cambiadas})") };
                        d.child(boton("reglas-de-fabrica", if seguro { Tono::Peligro } else { Tono::Normal }, 38.).mt(px(10.)).child(dice).on_click(cx.listener(|yo, _, _, cx| {
                            if yo.seguro("reglas-de-fabrica", cx) {
                                let todas: Vec<String> = yo.servidores.reglas.keys().cloned().collect();
                                todas.iter().for_each(|clave| yo.poner_regla(clave, None));
                            }
                        })))
                    }),
            )
            .child(
                panel()
                    // Cada hoja empieza por arriba.
                    .id(("hoja-de-reglas", hoja))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .max_h_full()
                    .overflow_y_scroll()
                    .px(px(26.))
                    .pt(px(20.))
                    .pb(px(8.))
                    .child(titular(20.).flex_none().pb(px(12.)).child(titulo))
                    .children(filas.into_iter().map(|f| f.flex_none())),
            )
    }

    fn fila_de_regla(&mut self, o: &Ofertas, r: &Regla, pagina: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let modo = self.servidores.este().map_or(String::new(), |e| e.plan.mode.clone());
        let valor = o.valor(r, &modo, &self.servidores.reglas).to_string();
        let de_fabrica = o.de_fabrica(r, &modo).to_string();
        let cambiada = r.dice(&valor) != r.dice(&de_fabrica);
        let pone = |clave: &str, v: String| {
            let clave = clave.to_string();
            cx.listener(move |yo: &mut Self, _: &gpui::ClickEvent, _, cx| {
                yo.poner_regla(&clave, Some(v.clone()));
                cx.notify();
            })
        };
        let mismo = |v: &str| r.vale(v).is_some() && r.vale(v) == r.vale(&valor);
        let con_nombre = (!r.valores.is_empty()).then(|| {
            opciones().children(
                r.valores.iter().enumerate().map(|(i, (v, nombre))| opcion((SharedString::from(r.clave.clone()), i), nombre.clone(), mismo(v)).on_click(pone(&r.clave, v.clone()))),
            )
        });
        let mando = match r.clase {
            Clase::SiNo => {
                let si = valor == "true";
                Some(div().flex_none().child(interruptor(SharedString::from(r.clave.clone()), si).on_click(pone(&r.clave, (!si).to_string()))))
            }
            Clase::Lista => None,
            Clase::Entero | Clase::Decimal | Clase::Texto => {
                let visto = if r.clase == Clase::Decimal { valor.replace('.', ",") } else { valor.clone() };
                let (largo, ancho) = if r.clase == Clase::Texto { (4000, 320.) } else { (12, 120.) };
                let campo = self.campo(&format!("regla:{}", r.clave), &visto, "", largo, window, cx);
                Some(div().flex().flex_none().w(px(ancho)).child(campo))
            }
        };
        let limites = match r.clase {
            Clase::Entero | Clase::Decimal if r.menor > -1e9 && r.mayor < 1e9 => Some(que_admite(r)),
            _ => None,
        };
        let clave = r.clave.clone();
        let nota = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .children(pagina.map(|p| texto(12.5, FontWeight::MEDIUM, TENUE).child(p.to_string())))
            .children(limites.map(|l| texto(12.5, FontWeight::NORMAL, TENUE).child(primera_mayuscula(&l))))
            .when(cambiada, |d| {
                d.child(texto(12.5, FontWeight::MEDIUM, AMBAR).child(format!("Venía en «{}»", r.dice(&de_fabrica)))).child(
                    div()
                        .id(SharedString::from(format!("volver-{}", r.clave)))
                        .cursor_pointer()
                        .child(texto(12.5, FontWeight::SEMIBOLD, VERDE).child("Dejarla como venía"))
                        .on_click(cx.listener(move |yo, _, _, cx| {
                            yo.poner_regla(&clave, None);
                            cx.notify();
                        })),
                )
            });
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .py(px(15.))
            .border_t_1()
            .border_color(raya())
            .child(div().flex().items_center().justify_between().gap(px(24.)).child(que_es(r.nombre.clone(), r.ayuda.clone())).children(mando))
            .children(con_nombre.map(|m| div().flex().child(m)))
            .child(nota)
    }
}

/// «un número entre 0 y 4».
fn que_admite(r: &Regla) -> String {
    let n = |v: f64| format!("{v}").replace('.', ",");
    let hasta = || r.mayor < 1e9 && r.menor > -1e9;
    match r.clase {
        Clase::Entero | Clase::Lista if hasta() => format!("un número entero entre {} y {}", n(r.menor), n(r.mayor)),
        Clase::Entero | Clase::Lista => "un número entero".into(),
        Clase::Decimal if hasta() => format!("un número entre {} y {}", n(r.menor), n(r.mayor)),
        Clase::Decimal => "un número".into(),
        Clase::SiNo => "sí o no".into(),
        Clase::Texto => "un texto más corto".into(),
    }
}

fn primera_mayuscula(t: &str) -> String {
    let mut letras = t.chars();
    letras.next().map_or(String::new(), |c| c.to_uppercase().chain(letras).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn se_dice_lo_que_admite() {
        let r = |clase, menor, mayor| Regla { clave: String::new(), clase, nombre: String::new(), ayuda: String::new(), normal: String::new(), menor, mayor, valores: Vec::new() };
        assert_eq!(que_admite(&r(Clase::Decimal, 0., 4.5)), "un número entre 0 y 4,5");
        assert_eq!(que_admite(&r(Clase::Entero, f64::MIN, f64::MAX)), "un número entero");
        assert_eq!(primera_mayuscula(&que_admite(&r(Clase::Entero, -1., 10.))), "Un número entero entre -1 y 10");
    }
}
