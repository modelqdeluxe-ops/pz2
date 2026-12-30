//! Pedir un mod para la lista: se pega su enlace de Steam y va al repositorio, donde se revisa
//! antes de meterlo. (`.github/workflows/sugerencias.yml` lo apunta en `sugerencias/`.)
use super::{con_icono, parrafo, Launcher};
use crate::estilo::*;
use crate::mods::{catalogo, taller};
use crate::novedades;
use gpui::{div, prelude::*, px, Context, Div, FocusHandle, FontWeight, KeyDownEvent, SharedString, Stateful, Window};

/// Un enlace del Workshop no llega ni a la mitad.
const LARGO_MAX: usize = 300;

pub struct Solicitud {
    enlace: String,
    foco: FocusHandle,
    enviada: bool,
}

/// Lo que dice un enlace: el mod que se pide, o por qué no se puede.
fn pedido(enlace: &str) -> Result<u64, &'static str> {
    let id = taller::del_enlace(enlace).ok_or("Ese enlace no es de un mod. Tiene que ser el de su página en el Workshop de Steam.")?;
    match catalogo::de(id) {
        Some(_) => Err("Ese mod ya está en la lista: puedes instalarlo ahora mismo."),
        None => Ok(id),
    }
}

/// La página donde se manda, ya escrita.
fn envio(repo: &str, id: u64) -> String {
    let enlace = format!("https%3A%2F%2Fsteamcommunity.com%2Fsharedfiles%2Ffiledetails%2F%3Fid%3D{id}");
    format!("https://github.com/{repo}/issues/new?title=Solicitud%20de%20mod%20{id}&body={enlace}")
}

impl Launcher {
    pub(super) fn abrir_solicitud(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let foco = cx.focus_handle();
        window.focus(&foco, cx);
        // Si ya viene de copiarlo, se le ahorra pegarlo.
        let copiado = cx.read_from_clipboard().and_then(|c| c.text()).filter(|t| t.contains("steamcommunity.com/") && taller::del_enlace(t).is_some());
        self.solicitud = Some(Solicitud { enlace: copiado.map_or(String::new(), |t| t.trim().chars().take(LARGO_MAX).collect()), foco, enviada: false });
        cx.notify();
    }

    fn cerrar_solicitud(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.solicitud = None;
        window.focus(&self.raiz, cx);
        cx.notify();
    }

    fn escribir(&mut self, tecla: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &mut self.solicitud else { return };
        let (t, con) = (&tecla.keystroke, tecla.keystroke.modifiers);
        match t.key.as_str() {
            "escape" => return self.cerrar_solicitud(window, cx),
            "enter" => return self.enviar_solicitud(cx),
            _ if s.enviada => return,
            "backspace" if con.secondary() => s.enlace.clear(),
            "backspace" | "delete" => drop(s.enlace.pop()),
            "v" if con.secondary() => return self.pegar(cx),
            "insert" if con.shift => return self.pegar(cx),
            _ if con.control || con.platform => return,
            _ => {
                let letra = t.key_char.as_deref().unwrap_or_default();
                if s.enlace.len() + letra.len() <= LARGO_MAX {
                    s.enlace.extend(letra.chars().filter(|c| !c.is_control() && !c.is_whitespace()));
                }
            }
        }
        cx.notify();
    }

    fn pegar(&mut self, cx: &mut Context<Self>) {
        let texto = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
        if let Some(s) = self.solicitud.as_mut().filter(|s| !s.enviada) {
            s.enlace = texto.trim().chars().filter(|c| !c.is_control()).take(LARGO_MAX).collect();
            cx.notify();
        }
    }

    fn enviar_solicitud(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.solicitud.as_mut().filter(|s| !s.enviada) else { return };
        if let Ok(id) = pedido(&s.enlace) {
            cx.open_url(&envio(novedades::repositorio(), id));
            s.enviada = true;
            cx.notify();
        }
    }

    /// El cuadro, encima de todo lo demás.
    pub(super) fn cuadro_de_solicitud(&self, window: &Window, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let s = self.solicitud.as_ref()?;
        let aqui = s.foco.is_focused(window);
        let que_pide = pedido(&s.enlace);
        let caja = div()
            .id("enlace")
            .track_focus(&s.foco)
            .on_key_down(cx.listener(|yo, t: &KeyDownEvent, window, cx| yo.escribir(t, window, cx)))
            .on_click(cx.listener(|yo, _, window, cx| {
                if let Some(s) = &yo.solicitud {
                    window.focus(&s.foco, cx);
                    cx.notify();
                }
            }))
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h(px(44.))
            .px(px(14.))
            .rounded(px(10.))
            .bg(ca(0x000000, 0.42))
            .border_1()
            .border_color(if aqui { ca(VERDE, 0.55) } else { raya() })
            .cursor_text()
            .overflow_hidden()
            .child(match s.enlace.is_empty() {
                true => texto(14., FontWeight::NORMAL, TENUE).child("https://steamcommunity.com/sharedfiles/…"),
                false => texto(14., FontWeight::MEDIUM, TINTA).whitespace_nowrap().child(SharedString::from(s.enlace.clone())),
            })
            .when(aqui, |d| d.child(div().flex_none().ml(px(2.)).w(px(1.5)).h(px(18.)).bg(c(VERDE))));
        let mut cuadro = panel()
            .id("cuadro-de-solicitud")
            .occlude()
            .on_click(|_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            .gap(px(16.))
            .w(px(560.))
            .p(px(26.))
            .bg(c(PANEL))
            .shadow_lg()
            .child(titular(24.).child(if s.enviada { "Ya casi está" } else { "Solicitar un mod" }));
        let cerrar = |letra: &'static str, tono| boton("cerrar-solicitud", tono, 40.).child(letra).on_click(cx.listener(|yo, _, window, cx| yo.cerrar_solicitud(window, cx)));
        if s.enviada {
            cuadro = cuadro
                .child(parrafo("Se ha abierto GitHub con tu solicitud ya escrita. Pulsa el botón verde para mandarla. La revisaremos, y si va bien aparecerá en la lista."))
                .child(div().flex().justify_end().child(cerrar("Listo", Tono::Principal)));
        } else {
            let aviso = que_pide.err().filter(|_| !s.enlace.is_empty());
            cuadro = cuadro
                .child(parrafo("Pega el enlace del mod en el Workshop de Steam. Probamos cada uno antes de ponerlo en la lista, para que no te rompa la partida."))
                .child(
                    div()
                        .flex()
                        .gap(px(10.))
                        .child(caja)
                        .child(con_icono(boton("pegar", Tono::Normal, 44.), "copiar", Tono::Normal, "Pegar").on_click(cx.listener(|yo, _, _, cx| yo.pegar(cx)))),
                )
                .children(aviso.map(|a| texto(14., FontWeight::MEDIUM, SOBRE_ROJO).child(a)))
                .child(
                    div().flex().justify_end().gap(px(10.)).child(cerrar("Cancelar", Tono::Normal)).child(
                        boton("enviar", Tono::Principal, 40.)
                            .child("Enviar")
                            .when(que_pide.is_err(), |d| d.opacity(0.4).cursor_default())
                            .on_click(cx.listener(|yo, _, _, cx| yo.enviar_solicitud(cx))),
                    ),
                );
        }
        Some(
            div()
                .id("detras-de-la-solicitud")
                .occlude()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(ca(0x000000, 0.66))
                .on_click(cx.listener(|yo, _, window, cx| yo.cerrar_solicitud(window, cx)))
                .child(cuadro),
        )
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn solo_se_piden_mods_que_no_estan() {
        assert_eq!(pedido("https://steamcommunity.com/sharedfiles/filedetails/?id=3999999999&searchtext=x"), Ok(3999999999));
        assert!(pedido("").is_err() && pedido("https://example.com/?id=3999999999").is_err());
        let ya = catalogo::TODOS[0].id;
        assert!(pedido(&format!("https://steamcommunity.com/workshop/filedetails/?id={ya}")).unwrap_err().contains("ya está"));
        assert_eq!(
            envio("alguien/algo", 3999999999),
            "https://github.com/alguien/algo/issues/new?title=Solicitud%20de%20mod%203999999999&body=https%3A%2F%2Fsteamcommunity.com%2Fsharedfiles%2Ffiledetails%2F%3Fid%3D3999999999"
        );
    }
}
