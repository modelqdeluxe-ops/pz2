//! Lo que consume cada mod, según lo cuenta el motor cada pocos segundos: en líneas `@mod` que acaban con una `@mods`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Marcha {
    Lag,
    Regular,
    Bien,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeMod {
    pub nombre: String,
    /// Milisegundos en cada fotograma, o en cada vuelta de un servidor.
    pub ms: f32,
    /// Lo más que ha tardado en uno.
    pub peor: f32,
    pub tirones: u32,
    /// Los del último minuto.
    pub recientes: u32,
    pub marcha: Marcha,
}

impl DeMod {
    /// De lo que va detrás de `@mod`.
    pub fn leer(linea: &str) -> Option<Self> {
        let mut p = linea.split('\t');
        Some(Self {
            nombre: p.next().filter(|n| !n.is_empty())?.to_string(),
            ms: p.next()?.parse().ok()?,
            peor: p.next()?.parse().ok()?,
            tirones: p.next()?.parse().ok()?,
            recientes: p.next()?.parse().ok()?,
            marcha: match p.next()? {
                "bien" => Marcha::Bien,
                "regular" => Marcha::Regular,
                _ => Marcha::Lag,
            },
        })
    }
}

/// Primero los que dan problemas, y de esos los que más tardan.
pub fn ordenar(mods: &mut [DeMod]) {
    mods.sort_by(|a, b| a.marcha.cmp(&b.marcha).then(b.ms.total_cmp(&a.ms)).then_with(|| a.nombre.to_lowercase().cmp(&b.nombre.to_lowercase())));
}

/// Junta las líneas sueltas de una partida.
#[derive(Default)]
pub struct Oido(Vec<DeMod>);

pub enum Dice {
    /// No va de esto.
    Nada,
    /// Es de esto y faltan más.
    Sigue,
    Todos(Vec<DeMod>),
}

impl Oido {
    pub fn oir(&mut self, linea: &str) -> Dice {
        if linea == "@mods" {
            let mut todos = std::mem::take(&mut self.0);
            ordenar(&mut todos);
            return Dice::Todos(todos);
        }
        let Some(uno) = linea.strip_prefix("@mod\t") else { return Dice::Nada };
        self.0.extend(DeMod::leer(uno));
        Dice::Sigue
    }
}

/// Un número como se escribe en español.
pub fn numero(n: f32, decimales: usize) -> String {
    format!("{n:.decimales$}").replace('.', ",")
}

/// La tabla para pegarla en un mensaje.
pub fn copiable(mods: &[DeMod]) -> String {
    let fila = |m: &DeMod| {
        let como = match m.marcha {
            Marcha::Bien => "va bien",
            Marcha::Regular => "se nota",
            Marcha::Lag => "da lag",
        };
        format!("{}: {} ms, lo peor {} ms, {} tirones, {como}", m.nombre, numero(m.ms, 2), numero(m.peor, 1), m.tirones)
    };
    mods.iter().map(fila).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn se_juntan_y_se_ordenan() {
        let mut o = Oido::default();
        assert!(matches!(o.oir("ritmo: 3 fotogramas"), Dice::Nada));
        for l in ["@mod\tBueno\t0.10\t1.0\t0\t0\tbien", "@mod\tMedio\t0.90\t4.0\t1\t1\tregular", "@mod\tMalo\t0.50\t31.5\t7\t4\tlag", "@mod\troto"] {
            assert!(matches!(o.oir(l), Dice::Sigue));
        }
        let Dice::Todos(todos) = o.oir("@mods") else { panic!() };
        assert_eq!(todos.iter().map(|m| m.nombre.as_str()).collect::<Vec<_>>(), ["Malo", "Medio", "Bueno"]);
        assert_eq!(copiable(&todos[..1]), "Malo: 0,50 ms, lo peor 31,5 ms, 7 tirones, da lag");
        // La siguiente vez se empieza de nuevo.
        assert!(matches!(o.oir("@mods"), Dice::Todos(t) if t.is_empty()));
    }
}
