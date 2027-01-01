//! Los mods que recomienda el launcher. Aquí solo está la ficha de cada uno: los archivos son de sus
//! autores y se bajan de su página del Workshop de Steam, nunca de este repositorio.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grupo {
    Vehiculos,
    Armas,
    Ropa,
    Animales,
    Pantalla,
    Mundo,
    Librerias,
}

impl Grupo {
    pub const TODOS: [(Self, &'static str); 7] = [
        (Self::Vehiculos, "Vehículos"),
        (Self::Armas, "Armas"),
        (Self::Ropa, "Ropa y mochilas"),
        (Self::Animales, "Animales"),
        (Self::Pantalla, "Menús y paneles"),
        (Self::Mundo, "Mundo y mecánicas"),
        (Self::Librerias, "Complementos"),
    ];
}

/// Un artículo del Workshop.
#[derive(Clone, Copy, Debug)]
pub struct Ficha {
    /// Su número: `steamcommunity.com/sharedfiles/filedetails/?id=…`.
    pub id: u64,
    pub nombre: &'static str,
    pub grupo: Grupo,
    pub que_hace: &'static str,
    /// Lo que ocupa la descarga, en MB.
    pub mb: u32,
    /// Los artículos sin los que no funciona.
    pub necesita: &'static [u64],
    /// Si trae varios mods, los que se activan. Vacío: todos los que traiga.
    pub activa: &'static [&'static str],
}

const DAMN: u64 = 3171167894;
const KATTAJ1: u64 = 3470422050;
const ESTADOS: u64 = 3396446795;
const NEAT_UI: u64 = 3508537032;
const SIMPLE_UI: u64 = 3418143319;
const PERROS: u64 = 3740052292;
const NEAT_FABRICAR: u64 = 3502080466;
const NEAT_CONSTRUIR: u64 = 3536052310;
const ROPA_1993: u64 = 3814472954;

impl Ficha {
    const fn con(mut self, necesita: &'static [u64]) -> Self {
        self.necesita = necesita;
        self
    }

    const fn activa(mut self, mods: &'static [&'static str]) -> Self {
        self.activa = mods;
        self
    }
}

const fn ficha(id: u64, nombre: &'static str, grupo: Grupo, mb: u32, que_hace: &'static str) -> Ficha {
    Ficha { id, nombre, grupo, que_hace, mb, necesita: &[], activa: &[] }
}

use Grupo::*;

pub const TODOS: [Ficha; 65] = [
    ficha(3447272250, "’66 Pontiac LeMans / GTO", Vehiculos, 18, "El Pontiac GTO, un clásico, en cuatro variantes.").con(&[DAMN]),
    ficha(3478633453, "’04 Volkswagen Touran", Vehiculos, 11, "Una familiar de cinco plazas, con blindaje y cofres de techo.").con(&[DAMN]),
    ficha(3379334330, "’82 Porsche 911", Vehiculos, 27, "Un deportivo ligero y rápido, en cuatro variantes.").con(&[DAMN]),
    ficha(3730833846, "’76 Chrysler New Yorker", Vehiculos, 13, "Un sedán gigante con un maletero enorme.").con(&[DAMN]),
    ficha(3766571591, "’70 Chevrolet Chevelle / El Camino", Vehiculos, 46, "Los clásicos Chevelle y El Camino, en varias versiones.").con(&[DAMN]),
    ficha(3756938756, "’69 Ford Mustang", Vehiculos, 27, "El Ford Mustang clásico, con varias variantes.").con(&[DAMN]),
    ficha(3631989559, "’69 Dodge Charger", Vehiculos, 21, "El Dodge Charger clásico, en tres variantes.").con(&[DAMN]),
    ficha(3820938264, "’67 Chevrolet Impala", Vehiculos, 13, "El Impala, también en negro como el de «Supernatural».").con(&[DAMN]),
    ficha(2937786633, "’69 Mini Mk2", Vehiculos, 14, "Un Mini pequeño, silencioso y con muchas piezas para cambiar.").con(&[DAMN]),
    ficha(3726526329, "’78 Lamborghini Countach", Vehiculos, 15, "El superdeportivo Lamborghini Countach.").con(&[DAMN]),
    ficha(2846036306, "’92 NISSAN Skyline GT-R (R32)", Vehiculos, 19, "El Skyline R32, con muchas piezas para prepararlo.").con(&[DAMN]),
    ficha(3647735736, "’95 Subaru Impreza WRX STI", Vehiculos, 11, "El Impreza de rally.").con(&[DAMN]),
    ficha(3670064951, "Campers!", Vehiculos, 28, "Casas rodantes para guardar cosas y dormir.").con(&[DAMN]),
    ficha(3330403100, "Trailers!", Vehiculos, 12, "Remolques para enganchar al coche y llevar más carga.").con(&[DAMN]),
    ficha(3739256322, "Banger’s Retro Car Dashboard", Vehiculos, 3, "Un tablero retro, con las agujas en movimiento."),
    ficha(3788393574, "Real Vehicle VFX", Vehiculos, 5, "Humo, vapor del radiador y polvo en los coches."),
    ficha(3814900127, "Brita’s Weapon Pack [B42]", Armas, 930, "Un arsenal enorme de armas reales, con miras, silenciadores, cargadores y accesorios."),
    ficha(3839006111, "Hardpoint – Cross-Mod Gun Attachments", Armas, 3, "Las miras, silenciadores y linternas de un mod de armas sirven en las de otro, y en las del juego."),
    ficha(3470426196, "KATTAJ1 Military Pack", Ropa, 118, "Uniformes, mochilas y blindaje militar.").con(&[KATTAJ1]),
    ficha(3687353319, "Hardwood’s Swat Pack", Ropa, 9, "El equipo táctico de la policía SWAT."),
    ficha(3783094058, "Vanilla Outfits Expanded", Ropa, 21, "Más colores y variantes para la ropa del juego."),
    ficha(3822813865, "Knox Packs: Upgradable Backpacks", Ropa, 43, "26 mochilas nuevas que se mejoran con sastrería."),
    ficha(3824394933, "Off the Rack: The 1993 Bags", Ropa, 72, "Las mochilas y bolsos del juego, rehechos al estilo de 1993.").con(&[ROPA_1993]),
    ficha(ROPA_1993, "Surplus & Thrift: The 1993 Wardrobe", Ropa, 344, "Ropa de los 90 con modelos 3D por capas.").activa(&["DesertCargo"]),
    ficha(2447729538, "Fluffy Hair", Ropa, 9, "El pelo no se aplasta ni cambia de peinado al ponerte gorros o cascos."),
    ficha(PERROS, "Companion Dogs [BETA]", Animales, 35, "Perros callejeros que adoptas: te siguen, te avisan y atacan."),
    ficha(3775657408, "Companion Dogs – Pomeranian", Animales, 12, "La raza pomerania para el mod de perros.").con(&[PERROS]),
    ficha(3779327129, "CD: Labrador", Animales, 7, "La raza labrador para el mod de perros.").con(&[PERROS]),
    ficha(3779907776, "Cats Mod", Animales, 25, "Gatos callejeros que adoptas. Solo para un jugador."),
    ficha(3658756227, "Nearby Animals", Animales, 1, "Un panel que rastrea los animales cercanos."),
    ficha(3571222611, "Darker Map & Satellite View", Pantalla, 1, "El mapa más oscuro, con vista de satélite y alcance de los sonidos."),
    ficha(3451167732, "Modern Status", Pantalla, 5, "Un panel con tu cansancio, tu estrés y lo que duran las medicinas.").con(&[NEAT_UI]),
    ficha(3387640099, "Bigger Character Avatar", Pantalla, 1, "La figura de tu personaje, más grande en el panel de información.").activa(&["BiggerCharacterAvatarLarge"]),
    ficha(3480305133, "TwisTonFire – Stats", Pantalla, 6, "Tus estadísticas: bajas, distancia, tiempo vivo y récords.").activa(&["twistonfirestats"]),
    ficha(3447775367, "Drink Smart", Pantalla, 1, "Beber justo lo necesario para quitarte la sed."),
    ficha(NEAT_FABRICAR, "Neat Crafting", Pantalla, 4, "El menú de fabricar, más limpio y fácil de buscar.").con(&[NEAT_UI]),
    ficha(NEAT_CONSTRUIR, "Neat Building", Pantalla, 56, "El menú de construir, más compacto y ordenado.").con(&[NEAT_UI]),
    ficha(3540503606, "Neat Crafting & Neat Building – XP & Mod Display", Pantalla, 4, "Cuánta experiencia da cada receta y de qué mod viene.").con(&[NEAT_FABRICAR, NEAT_CONSTRUIR]),
    ficha(3778147509, "To-Do List", Pantalla, 1, "Una lista de tareas y notas dentro del juego.").con(&[SIMPLE_UI]),
    ficha(3830018449, "Better Context Menu Icons", Pantalla, 1, "Iconos en el menú del clic derecho."),
    ficha(3808944882, "Survivor Briefing", Pantalla, 11, "Al empezar cada sesión, un resumen: día, hora, tiempo y bajas."),
    ficha(3576056135, "Better Generator Info", Pantalla, 6, "Cuántos días y horas de gasolina le quedan al generador."),
    ficha(2553809727, "KillCount", Pantalla, 1, "Cuántas bajas llevas con cada arma."),
    ficha(3717082142, "Chaos Mod + Twitch/YouTube", Mundo, 11, "Un efecto al azar cada cierto tiempo. Solo para un jugador."),
    ficha(2953621037, "The Calm Before The Storm", Mundo, 31, "Las hordas se juntan lejos y atacan todas a la vez."),
    ficha(3749026793, "Carry Visible Items In Hands", Mundo, 4, "Se ven más objetos de los que llevas en las manos."),
    ficha(3774826484, "Jumbo Tree Indoor Fix", Mundo, 11, "Arregla cómo se ven los árboles gigantes desde dentro de casa."),
    ficha(3739210444, "Cut That Tree!", Mundo, 10, "Un minijuego al talar árboles."),
    ficha(3656190498, "Reactive Sound Events", Mundo, 20, "Sonidos lejanos que dejan escenas que investigar, y una radio."),
    ficha(3784677588, "3D Gun Racks", Mundo, 1, "Estantes donde guardas las armas y se ven en 3D."),
    ficha(3688594206, "SpearTraps Fix", Mundo, 1, "Trampas de lanzas para defender tu base."),
    ficha(3698715963, "Cheval de Frise Fix", Mundo, 1, "Barricadas de madera y metal con pinchos."),
    ficha(2459400130, "Dynamic Traits and Expanded Moodles", Mundo, 4, "Ganas o pierdes rasgos según juegas, y hay más estados.").con(&[ESTADOS]),
    ficha(3786970737, "Exhaustive Power Rework", Mundo, 1, "Recupera la luz y el agua reparando seis lugares del mapa.").activa(&["ExhaustivePowerRework"]),
    ficha(3615135168, "Zombie Virus Vaccine", Mundo, 97, "Un laboratorio para investigar y fabricar una vacuna."),
    ficha(2875059598, "Herbalist", Mundo, 4, "Medicinas y comida con hierbas.").activa(&["herbalist"]),
    ficha(3371613588, "Snow Lands – Darker Snow", Mundo, 2, "La nieve más oscura, para que no canse la vista."),
    ficha(3810071828, "Immersive Snow", Mundo, 25, "Huellas, marcas de ruedas y nieve sobre los coches."),
    ficha(3850288327, "Planks To Ground", Mundo, 1, "Al serrar troncos, las tablas caen al suelo."),
    ficha(3755993986, "Gas Pump Indicator", Mundo, 1, "La luz del surtidor dice si hay gasolina y corriente."),
    ficha(DAMN, "that DAMN Library", Librerias, 44, "La que usan todos los vehículos de KI5."),
    ficha(KATTAJ1, "KATTAJ1 Clothes Core", Librerias, 21, "Los modelos 3D de la ropa de KATTAJ1."),
    ficha(ESTADOS, "Moodle Framework", Librerias, 1, "Para que otros mods añadan estados."),
    ficha(NEAT_UI, "NeatUI Framework", Librerias, 2, "Los menús de la serie Neat y de Modern Status."),
    ficha(SIMPLE_UI, "Simple UI API", Librerias, 1, "Ventanas para otros mods."),
];

/// Los mods que trae cada artículo, por el nombre con el que los apunta el juego y los piden otros.
#[rustfmt::skip]
const TRAEN: [(u64, &[&str]); 65] = [
    (2447729538, &["FH"]),
    (2459400130, &["DynamicTraits"]),
    (2553809727, &["KillCount"]),
    (2846036306, &["92nissanGTR"]),
    (2875059598, &["herbalist_nobiofuel", "herbalist"]),
    (2937786633, &["69mini_PitbullSpecial", "69mini_MrBean", "69mini_ItalianJob", "69mini"]),
    (2953621037, &["CBTS"]),
    (3171167894, &["damnlibGlass", "damnlib"]),
    (3330403100, &["KI5trailers"]),
    (3371613588, &["SLDarkerSnow"]),
    (3379334330, &["82porsche911"]),
    (3387640099, &["BiggerCharacterAvatarMedium", "BiggerCharacterAvatarLarge", "BiggerCharacterAvatarExtraLarge"]),
    (3396446795, &["MoodleFramework"]),
    (3418143319, &["42UIAPI"]),
    (3447272250, &["66pontiacLeMans"]),
    (3447775367, &["Drink_Smart"]),
    (3451167732, &["ModernStatus"]),
    (3470422050, &["KATTAJ1_ClothesCore"]),
    (3470426196, &["KATTAJ1_Military"]),
    (3478633453, &["04vwTouran"]),
    (3480305133, &["twistonfirestatsmpstable", "twistonfirestats"]),
    (3502080466, &["Neat_Crafting"]),
    (3508537032, &["NeatUI_Framework"]),
    (3536052310, &["Neat_Building_UIOnly", "Neat_Building_Railings", "Neat_Building_Buildables_SESCompat", "Neat_Building"]),
    (3540503606, &["Neat_Crafting_AddonXP", "Neat_Building_AddonXP"]),
    (3571222611, &["twistdarkermap"]),
    (3576056135, &["BetterGeneratorInfo"]),
    (3615135168, &["ZVirusVaccine42BETA", "ResearchLabInternProfession"]),
    (3631989559, &["69charger"]),
    (3647735736, &["95impreza"]),
    (3656190498, &["ReactiveSE"]),
    (3658756227, &["DBD_NearbyAnimals"]),
    (3670064951, &["KI5campers"]),
    (3687353319, &["HardwoodsPolicePack"]),
    (3688594206, &["SpearTrapsFix"]),
    (3698715963, &["ChevalDeFriseFix"]),
    (3717082142, &["ChaosMod"]),
    (3726526329, &["78lamboCountach"]),
    (3730833846, &["76chryslerNewYorker"]),
    (3739210444, &["CutThatTree"]),
    (3739256322, &["RetroDashboard"]),
    (3740052292, &["CompanionDogs"]),
    (3749026793, &["CVI"]),
    (3755993986, &["GasPumpIndicator"]),
    (3756938756, &["69fordMustangExtra", "69fordMustang"]),
    (3766571591, &["70chevelle"]),
    (3774826484, &["JumboTreeIndoorFix"]),
    (3775657408, &["CompanionDogsPomeranian"]),
    (3778147509, &["42_20_2_ToDoList"]),
    (3779327129, &["CompanionDogsLabrador"]),
    (3779907776, &["CatsMod"]),
    (3783094058, &["VanillaOutfitsExpanded"]),
    (3784677588, &["Tuna_GunRacks"]),
    (3786970737, &["ExhaustivePowerReworkZB", "ExhaustivePowerRework"]),
    (3788393574, &["RVVFX"]),
    (3808944882, &["SurvivorBriefing"]),
    (3810071828, &["ImmersiveSnow"]),
    (3814472954, &["DesertCargo", "ClothingJava1993"]),
    (3814900127, &["BritaArsenalB42"]),
    (3820938264, &["67chevyImpala"]),
    (3822813865, &["KnoxPacks"]),
    (3824394933, &["OffTheRackBags1993"]),
    (3830018449, &["SuperOl3gContextMenuIcons"]),
    (3839006111, &["Hardpoint"]),
    (3850288327, &["PlanksToGround"]),
];

/// El artículo de la lista que trae el mod `id`.
pub fn el_que_trae(id: &str) -> Option<u64> {
    TRAEN.iter().find(|(_, mods)| mods.contains(&id)).map(|(a, _)| *a)
}

/// La ficha del artículo `id`.
pub fn de(id: u64) -> Option<&'static Ficha> {
    TODOS.iter().find(|f| f.id == id)
}

/// Los artículos pedidos y todo lo que necesitan, cada uno una vez y lo necesario antes.
pub fn con_lo_que_necesitan(pedidos: &[u64]) -> Vec<u64> {
    fn poner(id: u64, lista: &mut Vec<u64>) {
        if lista.contains(&id) {
            return;
        }
        for &n in de(id).map_or(&[][..], |f| f.necesita) {
            poner(n, lista);
        }
        lista.push(id);
    }
    let mut lista = Vec::new();
    pedidos.iter().for_each(|&id| poner(id, &mut lista));
    lista
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cada_ficha_es_una_y_lo_que_necesita_existe() {
        for (i, f) in TODOS.iter().enumerate() {
            assert!(!TODOS[..i].iter().any(|g| g.id == f.id || g.nombre == f.nombre), "{} repetida", f.nombre);
            assert!(!f.que_hace.is_empty() && f.mb > 0, "{}", f.nombre);
            assert!(f.necesita.iter().all(|n| de(*n).is_some() && *n != f.id), "{}", f.nombre);
        }
        for (g, nombre) in Grupo::TODOS {
            assert!(TODOS.iter().any(|f| f.grupo == g), "«{nombre}» está vacío");
        }
    }

    #[test]
    fn se_sabe_que_trae_cada_uno() {
        for f in &TODOS {
            let trae = TRAEN.iter().find(|(a, _)| *a == f.id).map_or(&[][..], |(_, m)| m);
            assert!(!trae.is_empty() && f.activa.iter().all(|m| trae.contains(m)), "{}", f.nombre);
        }
        assert_eq!((el_que_trae("damnlib"), el_que_trae("Damnlib"), el_que_trae("")), (Some(DAMN), None, None));
    }

    #[test]
    fn lo_necesario_va_antes_y_una_sola_vez() {
        assert_eq!(con_lo_que_necesitan(&[3540503606]), [NEAT_UI, NEAT_FABRICAR, NEAT_CONSTRUIR, 3540503606]);
        assert_eq!(con_lo_que_necesitan(&[DAMN, 3379334330, 3330403100]), [DAMN, 3379334330, 3330403100]);
        assert_eq!(con_lo_que_necesitan(&[1]), [1]);
    }
}
