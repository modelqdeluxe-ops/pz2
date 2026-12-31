//! La tarjeta gráfica que usará el juego y lo que se le puede pedir. Lo dice el motor (`--card`), que es quien la va a
//! usar: así el launcher no ofrece nada que luego no se pueda encender.
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tarjeta {
    pub nombre: String,
    /// La serie, si es una NVIDIA RTX: 20, 30, 40, 50…; si no, 0.
    pub rtx: u32,
    /// Tiene memoria propia: no es la que va dentro del procesador.
    pub dedicada: bool,
    pub dlss: bool,
    pub fsr: bool,
    /// Los fotogramas que se enseñan como mucho por cada uno dibujado.
    pub imagenes: u32,
    /// Con qué la mueve el motor si nadie elige, y con qué puede moverla: `vulkan`, `dx12`, `opengl`.
    pub api: String,
    pub apis: Vec<String>,
}

impl Tarjeta {
    /// Lo que se le puede pedir si el jugador ha elegido `api`: el DLSS solo va con Vulkan, y con OpenGL no hay ni
    /// escalado ni generación de fotogramas.
    pub fn con(&self, api: &str) -> Tarjeta {
        let api = if self.apis.iter().any(|a| a == api) { api } else { self.api.as_str() };
        Tarjeta { dlss: self.dlss && api == "vulkan", fsr: self.fsr && api != "opengl", ..self.clone() }
    }
}

/// El nombre, sin lo que añade el controlador.
fn limpio(nombre: &str) -> String {
    let n = nombre.replace("(R)", "").replace("(TM)", "").replace(" Laptop GPU", "");
    n.split(['/', '(']).next().unwrap_or_default().trim().to_string()
}

fn leer(dicho: &str) -> Option<Tarjeta> {
    let de = |clave: &str| dicho.lines().find_map(|l| l.strip_prefix(clave)?.strip_prefix(": ")).map(str::trim);
    Some(Tarjeta {
        nombre: limpio(de("card")?),
        rtx: de("rtx").and_then(|n| n.parse().ok()).unwrap_or(0),
        dedicada: de("discrete") == Some("yes"),
        dlss: de("dlss") == Some("yes"),
        fsr: de("fsr") == Some("yes"),
        imagenes: de("images").and_then(|n| n.parse().ok()).unwrap_or(1).clamp(1, crate::ajustes::IMAGENES_MAX),
        api: de("api").unwrap_or_default().to_string(),
        apis: de("apis").unwrap_or_default().split_whitespace().map(String::from).collect(),
    })
}

/// Tarda lo que el controlador en decir qué tarjeta hay: se llama desde un hilo aparte.
pub fn mirar(motor: &Path) -> Option<Tarjeta> {
    let mut orden = Command::new(motor);
    orden.arg("--card").stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        orden.creation_flags(CREATE_NO_WINDOW);
    }
    leer(&String::from_utf8_lossy(&orden.output().ok()?.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn se_entiende_lo_que_dice_el_motor() {
        let t = leer("card: NVIDIA GeForce RTX 4070 Laptop GPU\ndiscrete: yes\nrtx: 40\ndlss: yes\nfsr: yes\nimages: 2\napi: vulkan\napis: vulkan dx12 opengl\n").unwrap();
        let apis = ["vulkan", "dx12", "opengl"].map(String::from).to_vec();
        assert_eq!(t, Tarjeta { nombre: "NVIDIA GeForce RTX 4070".into(), rtx: 40, dedicada: true, dlss: true, fsr: true, imagenes: 2, api: "vulkan".into(), apis });
        let puede = |api: &str| (t.con(api).dlss, t.con(api).fsr);
        assert_eq!([puede("auto"), puede("vulkan"), puede("dx12"), puede("opengl")], [(true, true), (true, true), (false, true), (false, false)]);
        let t = leer("card: Intel(R) HD Graphics 2500\ndlss: no\nfsr: no\nimages: 2\n").unwrap();
        assert_eq!((t.nombre.as_str(), t.dlss, t.fsr, t.imagenes), ("Intel HD Graphics 2500", false, false, 2));
        assert_eq!(leer("card: AMD Radeon RX 6600 (RADV NAVI23)\nimages: 99").unwrap(), Tarjeta { nombre: "AMD Radeon RX 6600".into(), imagenes: 4, ..Default::default() });
        assert_eq!(leer("unknown argument --card"), None);
    }
}
