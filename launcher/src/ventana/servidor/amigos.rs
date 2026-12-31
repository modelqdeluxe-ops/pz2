//! Los servidores de los amigos: si están encendidos, y entrar con un clic. Si falta algún mod del servidor, se descarga antes.
use super::*;
use crate::ajustes::Entrada;
use crate::mods::catalogo;
use crate::servidor::amigos::{self, Vigia};
use crate::servidor::sign::{self, Friend, Sign};
use gpui::Stateful;

#[derive(Default)]
pub(super) struct Amigos {
    hay: Vec<Friend>,
    /// Lo último que ha dicho cada uno, por su dirección: `None` si no contesta.
    luces: HashMap<String, Option<Sign>>,
    vigia: Option<Vigia>,
    /// Se está apuntando uno a mano.
    apuntando: bool,
    /// En cuál se quiere entrar, y sus mods en cuanto los diga.
    entrando: Option<(Friend, Receiver<Result<Option<Vec<String>>, ()>>)>,
    faltan: Option<Faltan>,
}

/// Lo que hay que descargar antes de entrar.
struct Faltan {
    como_se_llama: String,
    entrada: Entrada,
    articulos: Vec<u64>,
    bajando: bool,
}

const DIRECCION: &str = "*amigo-direccion";
const CLAVE: &str = "*amigo-clave";
const NOMBRE: &str = "*amigo-nombre";

fn se_llama(f: &Friend) -> String {
    if f.name.is_empty() { f.address.clone() } else { f.name.clone() }
}

/// Lo que se dice de uno, y de qué color.
fn como_va(luz: Option<&Option<Sign>>) -> (String, u32) {
    match luz {
        None => ("Mirando si está encendido…".into(), TENUE),
        Some(None) => ("Apagado".into(), TENUE),
        Some(Some(s)) if s.room == 0 => ("Encendido".into(), VERDE),
        Some(Some(s)) => match s.playing {
            0 => ("Encendido · nadie dentro ahora".into(), VERDE),
            1 => (format!("Encendido · 1 jugando de {}", s.room), VERDE),
            n => (format!("Encendido · {n} jugando de {}", s.room), VERDE),
        },
    }
}

impl Launcher {
    pub(super) fn abrir_amigos(&mut self) {
        let a = &mut self.servidores.amigos;
        a.hay = amigos::listar();
        a.vigia = (!a.hay.is_empty()).then(|| amigos::vigilar(a.hay.iter().map(|f| f.address.clone()).collect()));
        a.luces.retain(|d, _| a.hay.iter().any(|f| f.address == *d));
    }

    pub(super) fn dejar_amigos(&mut self) {
        let a = &mut self.servidores.amigos;
        (a.vigia, a.apuntando, a.entrando) = (None, false, None);
    }

    fn guardar_amigos(&mut self) {
        if let Err(e) = amigos::guardar(&self.servidores.amigos.hay) {
            self.error = Some(format!("No se ha podido guardar la lista de servidores: {e}"));
        }
    }

    pub(in crate::ventana) fn atender_amigos(&mut self, cx: &mut Context<Self>) -> bool {
        let a = &mut self.servidores.amigos;
        let (mut algo, mut otro_nombre) = (false, false);
        let luces: Vec<_> = a.vigia.as_ref().map_or_else(Vec::new, |v| v.luces.try_iter().collect());
        for (direccion, luz) in luces {
            // Cómo se llama se sabe al encenderse, y se recuerda para cuando esté apagado.
            if let Some((s, f)) = luz.as_ref().zip(a.hay.iter_mut().find(|f| f.address == direccion)) {
                if !s.name.is_empty() && f.name != s.name {
                    f.name = s.name.clone();
                    otro_nombre = true;
                }
            }
            algo |= a.luces.get(&direccion) != Some(&luz);
            a.luces.insert(direccion, luz);
        }
        let dicho = a.entrando.as_ref().and_then(|(_, r)| match r.try_recv() {
            Err(TryRecvError::Empty) => None,
            Ok(d) => Some(d),
            Err(TryRecvError::Disconnected) => Some(Err(())),
        });
        if let Some((dicho, (f, _))) = dicho.and_then(|d| Some((d, a.entrando.take()?))) {
            algo = true;
            match dicho {
                Ok(mods) => {
                    let entrada = Entrada { direccion: f.address.clone(), contrasena: f.password.clone(), nombre: f.player.clone(), mods };
                    self.entrar_en(se_llama(&f), entrada, cx);
                }
                Err(()) => {
                    a.luces.insert(f.address.clone(), None);
                    self.error = Some(format!("«{}» está apagado o no se llega a él. Tu amigo tiene que tenerlo encendido.", se_llama(&f)));
                }
            }
        }
        if otro_nombre {
            self.guardar_amigos();
        }
        algo && self.pagina == crate::ventana::Pagina::Servidor
    }

    fn entrar_con_amigo(&mut self, f: &Friend, cx: &mut Context<Self>) {
        if !self.puede_entrar() || self.servidores.amigos.entrando.is_some() {
            return;
        }
        self.error = None;
        self.servidores.amigos.entrando = Some((f.clone(), amigos::sus_mods(f.address.clone())));
        cx.notify();
    }

    fn puede_entrar(&self) -> bool {
        matches!(self.estado, Juego::Parado) && self.juego.is_some() && !motor::falta()
    }

    /// Dentro, si están todos sus mods; si no, se pregunta si se descargan.
    pub(super) fn entrar_en(&mut self, como_se_llama: String, entrada: Entrada, cx: &mut Context<Self>) {
        self.mods.releer();
        let hay = |m: &String| self.mods.instalados().values().flatten().any(|i| i.id == *m);
        let faltan: Vec<String> = entrada.mods.iter().flatten().filter(|m| !hay(m)).cloned().collect();
        // De los que no están en la lista avisa el juego, que también conoce los que el jugador haya puesto a mano.
        let (articulos, _) = amigos::de_donde(&faltan);
        if articulos.is_empty() {
            self.servidores.amigos.faltan = None;
            self.jugar(Inicio::Servidor(entrada), cx);
        } else {
            self.servidores.amigos.faltan = Some(Faltan { como_se_llama, entrada, articulos, bajando: false });
        }
        cx.notify();
    }

    /// Ha terminado una descarga. La de un servidor, si ha ido bien, sigue hasta dentro ([`Self::seguir_entrando`]).
    pub(in crate::ventana) fn ya_bajados(&mut self, para_entrar: bool) {
        if let Some(f) = self.servidores.amigos.faltan.as_mut().filter(|_| para_entrar) {
            f.bajando = false;
            f.articulos.clear();
        }
    }

    /// Después de una descarga: dentro, o el porqué de que no.
    pub(in crate::ventana) fn seguir_entrando(&mut self, cx: &mut Context<Self>) {
        let Some(f) = self.servidores.amigos.faltan.take_if(|f| f.articulos.is_empty()) else { return };
        if self.error.is_none() {
            self.entrar_en(f.como_se_llama, f.entrada, cx);
        }
        cx.notify();
    }

    fn apuntar_amigo(&mut self, cx: &mut Context<Self>) {
        let dice = |clave: &str| self.servidores.campos.get(clave).map_or(String::new(), |c| c.read(cx).texto().trim().to_string());
        let (direccion, clave, nombre) = (dice(DIRECCION), dice(CLAVE), dice(NOMBRE));
        let bien = |d: &str| d.rsplit_once(':').is_some_and(|(donde, puerto)| !donde.is_empty() && puerto.parse::<u16>().is_ok_and(|p| p > 0));
        let direccion = sign::whole(&direccion);
        if direccion.contains(char::is_whitespace) || !bien(&direccion) {
            self.error = Some("Escribe la IP y el puerto que te haya pasado tu amigo, así: 203.0.113.7:16261".into());
            return cx.notify();
        }
        self.error = None;
        let a = &mut self.servidores.amigos;
        a.hay.retain(|f| f.address != direccion);
        a.hay.insert(0, Friend { address: direccion, password: clave, player: nombre, name: String::new() });
        a.apuntando = false;
        self.servidores.campos.clear();
        self.guardar_amigos();
        self.abrir_amigos();
        cx.notify();
    }

    pub(super) fn servidores_de_amigos(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let puede = self.puede_entrar();
        let filas: Vec<Stateful<Div>> = self.servidores.amigos.hay.iter().enumerate().map(|(i, f)| self.fila_de_amigo(i, f, puede, cx)).collect();
        let (vacio, apuntando) = (filas.is_empty(), self.servidores.amigos.apuntando);
        let formulario = apuntando.then(|| self.formulario_de_amigo(window, cx));
        panel()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(20.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(titular(17.).child("Servidores de tus amigos"))
                    .when(!apuntando, |d| {
                        d.child(con_icono(boton("anadir-amigo", Tono::Normal, 36.), "mas", Tono::Normal, "Añadir uno").on_click(cx.listener(|yo, _, _, cx| {
                            yo.servidores.amigos.apuntando = true;
                            yo.servidores.campos.retain(|c, _| ![DIRECCION, CLAVE, NOMBRE].contains(&c.as_str()));
                            cx.notify();
                        })))
                    }),
            )
            .when(vacio && !apuntando, |d| {
                d.child(texto(14., FontWeight::NORMAL, TENUE).line_height(px(21.)).child("Añade el de un amigo con su IP y su puerto. Aquí verás si está encendido y entrarás con un clic."))
            })
            .children(filas)
            .children(formulario)
    }

    fn fila_de_amigo(&self, i: usize, f: &Friend, puede: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let luz = self.servidores.amigos.luces.get(&f.address);
        let entrando = self.servidores.amigos.entrando.as_ref().is_some_and(|(e, _)| e.address == f.address);
        let (dice, color) = if entrando { ("Entrando…".into(), AMBAR) } else { como_va(luz) };
        let encendido = matches!(luz, Some(Some(_)));
        let quitar = format!("quitar amigo {}", f.address);
        let seguro = self.por_confirmar(&quitar);
        let (suyo, direccion) = (f.clone(), f.address.clone());
        div()
            .id(("amigo", i))
            .flex()
            .items_center()
            .gap(px(14.))
            .py(px(10.))
            .px(px(12.))
            .rounded(px(12.))
            .when(encendido && puede, |d| d.cursor_pointer().hover(|s| s.bg(ca(VERDE, 0.08))))
            .on_click(cx.listener(move |yo, _, _, cx| yo.entrar_con_amigo(&suyo, cx)))
            .child(div().flex_none().size(px(10.)).rounded_full().bg(c(color)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(texto(15.5, FontWeight::SEMIBOLD, TINTA).truncate().child(se_llama(f)))
                    .child(texto(13.5, FontWeight::MEDIUM, color).child(dice)),
            )
            .when(!f.name.is_empty(), |d| d.child(texto(13., FontWeight::NORMAL, TENUE).flex_none().child(f.address.clone())))
            .child(con_icono(boton(("amigo-entrar", i), Tono::Principal, 38.), "jugar", Tono::Principal, "Entrar").when(!encendido || !puede || entrando, |d| d.opacity(0.4).cursor_default()))
            .child(boton(("amigo-quitar", i), if seguro { Tono::Peligro } else { Tono::Normal }, 38.).child(if seguro { "¿Seguro?" } else { "Quitar" }).on_click(cx.listener(
                move |yo, _, _, cx| {
                    cx.stop_propagation();
                    if yo.seguro(&quitar, cx) {
                        yo.servidores.amigos.hay.retain(|f| f.address != direccion);
                        yo.guardar_amigos();
                        yo.abrir_amigos();
                    }
                },
            )))
    }

    fn formulario_de_amigo(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mi_nombre = amigos::mi_nombre(&self.servidores.amigos.hay);
        let campos = [
            (DIRECCION, "IP y puerto, o su código corto", String::new(), "203.0.113.7:16261", 120),
            (CLAVE, "Contraseña, si tiene", String::new(), "La que te haya dado", 60),
            (NOMBRE, "Tu nombre dentro", mi_nombre, "Cómo te verán los demás", 30),
        ]
        .map(|(clave, titulo, valor, ejemplo, largo)| {
            let campo = self.campo(clave, &valor, ejemplo, largo, window, cx);
            div().flex().flex_col().flex_1().min_w(px(200.)).gap(px(6.)).child(texto(13., FontWeight::MEDIUM, SUAVE).child(titulo)).child(campo)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .pt(px(10.))
            .child(div().flex().flex_wrap().gap(px(12.)).children(campos))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(10.))
                    .child(boton("amigo-no", Tono::Normal, 40.).child("Cancelar").on_click(cx.listener(|yo, _, _, cx| {
                        yo.servidores.amigos.apuntando = false;
                        cx.notify();
                    })))
                    .child(boton("amigo-si", Tono::Principal, 40.).child("Añadir").on_click(cx.listener(|yo, _, _, cx| yo.apuntar_amigo(cx)))),
            )
    }

    pub(in crate::ventana) fn cuadro_de_mods_que_faltan(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let f = self.servidores.amigos.faltan.as_ref()?;
        let fichas: Vec<_> = f.articulos.iter().filter_map(|a| catalogo::de(*a)).collect();
        const A_LA_VISTA: usize = 12;
        let mut nombres = fichas.iter().take(A_LA_VISTA).map(|f| f.nombre).collect::<Vec<_>>().join(", ");
        if fichas.len() > A_LA_VISTA {
            nombres += &format!(" y {} más", fichas.len() - A_LA_VISTA);
        }
        let mb: u32 = fichas.iter().map(|f| f.mb).sum();
        let uno = f.articulos.len() == 1;
        let cuadro = panel().id("cuadro-de-mods").occlude().flex().flex_col().gap(px(16.)).w(px(580.)).p(px(26.)).bg(c(PANEL)).shadow_lg();
        let cuadro = if f.bajando {
            let (hechos, total, ahora) = self.bajando_para_entrar().unwrap_or((0, f.articulos.len(), ""));
            cuadro
                .child(titular(24.).child(format!("Descargando los mods de «{}»", f.como_se_llama)))
                .child(progreso(hechos as f32 / total.max(1) as f32))
                .child(texto(14., FontWeight::MEDIUM, SUAVE).child(if ahora.is_empty() { "Preparando la descarga…".to_string() } else { format!("{hechos} de {total} · {ahora}") }))
                .child(parrafo("Al terminar entras solo."))
                .child(div().flex().justify_end().child(boton("mods-parar", Tono::Normal, 40.).child("Cancelar").on_click(cx.listener(|yo, _, _, cx| {
                    yo.parar_descarga();
                    yo.servidores.amigos.faltan = None;
                    cx.notify();
                }))))
        } else {
            cuadro
                .child(titular(24.).child(if uno { "Te falta un mod de este servidor" } else { "Te faltan mods de este servidor" }))
                .child(parrafo(format!("Para jugar en «{}» hacen falta los mismos mods que usa: {nombres}.", f.como_se_llama)))
                .child(texto(14., FontWeight::MEDIUM, TENUE).line_height(px(21.)).child(format!("Ocupan {mb} MB. En tus otras partidas siguen apagados.")))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(10.))
                        .child(boton("mods-no", Tono::Normal, 40.).child("Ahora no").on_click(cx.listener(|yo, _, _, cx| {
                            yo.servidores.amigos.faltan = None;
                            cx.notify();
                        })))
                        .child(boton("mods-si", Tono::Principal, 40.).child(if uno { "Descargarlo y entrar" } else { "Descargarlos y entrar" }).on_click(cx.listener(|yo, _, _, cx| {
                            let Some(ids) = yo.servidores.amigos.faltan.as_ref().map(|f| f.articulos.clone()) else { return };
                            if yo.bajar_para_entrar(ids) {
                                yo.servidores.amigos.faltan.as_mut().expect("está abierto").bajando = true;
                            } else {
                                yo.error = Some("Se están descargando otros mods. Espera a que terminen y vuelve a entrar.".into());
                                yo.servidores.amigos.faltan = None;
                            }
                            cx.notify();
                        }))),
                )
        };
        Some(div().id("detras-de-los-mods").occlude().absolute().inset_0().flex().items_center().justify_center().bg(ca(0x000000, 0.66)).child(cuadro))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn se_dice_si_esta_encendido() {
        let luz = |playing, room| Some(Sign { playing, room, ..Sign::default() });
        assert_eq!(como_va(None).0, "Mirando si está encendido…");
        assert_eq!(como_va(Some(&None)), ("Apagado".into(), TENUE));
        assert_eq!(como_va(Some(&luz(0, 0))), ("Encendido".into(), VERDE));
        assert_eq!(como_va(Some(&luz(0, 8))).0, "Encendido · nadie dentro ahora");
        assert_eq!([1, 3].map(|n| como_va(Some(&luz(n, 8))).0), ["Encendido · 1 jugando de 8", "Encendido · 3 jugando de 8"]);
    }
}
