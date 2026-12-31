//! El monitor: a cuánto está en Windows y a qué más se puede poner, para ofrecer solo lo que tiene de verdad.
use crate::majestic;
use std::sync::OnceLock;

pub struct Pantalla {
    /// Ancho, alto y hercios de ahora.
    pub ahora: [u32; 3],
    /// Lo que se ofrece: lo mayor primero.
    pub otras: Vec<[u32; 3]>,
}

/// La principal, que es donde se abre el juego. Nada si el sistema no lo dice.
pub fn principal() -> Option<&'static Pantalla> {
    static PANTALLA: OnceLock<Option<Pantalla>> = OnceLock::new();
    PANTALLA
        .get_or_init(|| {
            let (ahora, modos) = pedida().or_else(del_sistema)?;
            Some(Pantalla { ahora, otras: majestic::worth_offering(&modos, ahora) })
        })
        .as_ref()
}

/// `CUARENTENA_PANTALLA=1440x900@60,1440x900@75…` hace como si fuera otra, la primera la de ahora: para las capturas.
fn pedida() -> Option<([u32; 3], Vec<[u32; 3]>)> {
    let modos: Vec<_> = std::env::var("CUARENTENA_PANTALLA").ok()?.split(',').filter_map(majestic::size_of).collect();
    Some((*modos.first()?, modos))
}

#[cfg(windows)]
fn del_sistema() -> Option<([u32; 3], Vec<[u32; 3]>)> {
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS};
    let modo = |cual: u32| {
        // Seguridad: a cero es válido, y vive hasta que la llamada vuelve.
        unsafe {
            let mut m: DEVMODEW = std::mem::zeroed();
            m.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
            (EnumDisplaySettingsW(std::ptr::null(), cual, &mut m) != 0).then(|| [m.dmPelsWidth, m.dmPelsHeight, m.dmDisplayFrequency])
        }
    };
    Some((modo(ENUM_CURRENT_SETTINGS)?, (0..).map_while(modo).collect()))
}

#[cfg(not(windows))]
fn del_sistema() -> Option<([u32; 3], Vec<[u32; 3]>)> {
    None
}

/// Lo que puede ser `clave`, la resolución o el tamaño de la ventana, y cómo se dice.
pub fn opciones(clave: &str, pantalla: Option<&Pantalla>) -> Vec<(String, String)> {
    let ahora = pantalla.map(|p| p.ahora);
    let otras = pantalla.map_or(&[][..], |p| &p.otras);
    let mut todas: Vec<(String, String)>;
    if clave == "resolution" {
        let suya = ahora.map_or("La de Windows".to_string(), |[a, b, h]| if h == 0 { format!("La de Windows ({a} × {b})") } else { format!("La de Windows ({a} × {b}, {h} Hz)") });
        todas = vec![("screen".to_string(), suya)];
        todas.extend(otras.iter().filter(|o| Some(**o) != ahora).map(|[a, b, h]| (format!("{a}x{b}@{h}"), format!("{a} × {b}, {h} Hz"))));
    } else {
        let cabe = |t: &[u32; 3]| ahora.map_or(true, |p| t[0] <= p[0] && t[1] <= p[1]);
        let de_siempre = majestic::SETTINGS.iter().find(|s| s.0 == clave).map_or(&[][..], |s| s.1);
        let mut tamanos: Vec<_> = de_siempre.iter().filter_map(|t| majestic::size_of(t)).chain(otras.iter().copied()).filter(cabe).collect();
        tamanos.sort_unstable();
        tamanos.dedup_by_key(|t| (t[0], t[1]));
        todas = tamanos.iter().map(|[a, b, _]| (format!("{a}x{b}"), format!("{a} × {b}"))).collect();
    }
    // Lo elegido con otro monitor sigue ahí hasta que se cambie.
    if let Some(v) = majestic::get(clave).filter(|v| todas.iter().all(|t| t.0 != *v)) {
        todas.push((v.to_string(), v.replace('x', " × ").replace('@', ", ") + if v.contains('@') { " Hz" } else { "" }));
    }
    todas
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn se_ofrece_lo_que_tiene_el_monitor() {
        let ahora = [1440, 900, 60];
        let otras = majestic::worth_offering(&[ahora, [1440, 900, 75], [1280, 800, 75], [1024, 768, 75]], ahora);
        let p = Pantalla { ahora, otras };
        let dicho: Vec<_> = opciones("resolution", Some(&p)).into_iter().map(|o| o.1).collect();
        assert_eq!(dicho, ["La de Windows (1440 × 900, 60 Hz)", "1440 × 900, 75 Hz", "1280 × 800, 75 Hz"]);
        // La de 1600 × 900 no cabe en él, pero es la que está puesta.
        let ventana: Vec<_> = opciones("size", Some(&p)).into_iter().map(|o| o.0).collect();
        assert_eq!(ventana, ["1280x720", "1280x800", "1440x900", "1600x900"]);
        assert_eq!(opciones("resolution", None), [("screen".to_string(), "La de Windows".to_string())]);
    }
}
