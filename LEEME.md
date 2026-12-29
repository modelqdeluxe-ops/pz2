# Majestic Z

Nuestro launcher de Project Zomboid (build 42) con el motor del juego reescrito en Rust: sin Java, sin
Lua en C y con generación de fotogramas propia. Continúa [pz-rs](https://github.com/H4ZM47/pz-rs), de
H4ZM47 (licencia MIT); su historial completo está en este repositorio.

**Hace falta tu copia del juego.** Aquí no hay mapas, texturas, sonidos ni scripts del juego: el motor los
lee de tu instalación de Steam. Proyecto no oficial, sin relación con The Indie Stone.

## Descargar y jugar

1. Baja **[MajesticZ.zip](https://github.com/modelqdeluxe-ops/pz2/releases/download/majestic-z/MajesticZ.zip)**. El
   enlace es siempre el de la última versión.
2. Descomprímelo entero (clic derecho, «Extraer todo») y abre `MajesticZ.exe`. Encuentra Project Zomboid en tus
   bibliotecas de Steam; si no, elige la carpeta tú.
3. «Jugar» abre el menú del juego. «Partidas» empieza en el modo que elijas (Apocalipsis, Brote, Alzamiento, Extinción,
   Mundo abierto con todos sus ajustes o Desafíos), con amigos, o sigue con una guardada. «Mods» instala y enciende los del
   Workshop de Steam.

La primera vez, y cuando cambien el juego, el motor o los mods, el launcher prepara la **carga rápida**: deja hecho lo que el
juego hace al abrir. Se puede jugar sin esperar a que acabe, y se apaga en «Ajustes», «General».

Hasta la versión 20 se llamaba Cuarentena. Aquellos launchers buscan las novedades en otro sitio: esta hay que bajarla una vez
a mano, y recoge sus ajustes.

Las partidas van a `Zomboid-rs`, en tu carpeta de usuario. Las del juego original, en `Zomboid`, no se tocan.

Windows puede avisar de que no conoce el programa, porque no está firmado: «Más información» y «Ejecutar
de todas formas». Si lo que dice es que tiene un virus, no lo abras ni apagues el antivirus: avísanos con el nombre
que ponga en «Historial de protección».

## Qué funciona y qué falta

Lo comprobado con el juego 42.23 en Linux, sin tarjeta gráfica, haciendo de jugador con guiones. **Falta jugarlo en
Windows**: si algo falla, `registros\ultimo.log`, en `%LOCALAPPDATA%\MajesticZ`, dice qué. Lo que se sabe de cada parte está en
[docs/CUARENTENA.md](docs/CUARENTENA.md), y lo que no es exactamente como el original, en el mismo sitio.

| | |
| --- | --- |
| Crear personaje y mundo, moverse, pelear, morir, seguir con otro, guardar y cargar | Visto en el juego |
| Saquear, comer, curarse, leer, fabricar, construir, cultivar, cocinar, pescar, cazar, criar animales | Visto en el juego |
| Coches: entrar, conducir, repararlos, repostar, disparar desde ellos | Visto en el juego |
| Jugar con amigos, hasta cuatro | Visto con dos y tres copias en el mismo equipo; **falta por internet**. Ver [docs/MULTIJUGADOR.md](docs/MULTIJUGADOR.md) |
| Sonido y música | Grabado y comparado con el motor de sonido original; **falta oírlo en un altavoz** |
| Mods con muebles, objetos, modelos, animaciones, mapas y habilidades | Visto con un mod de prueba |
| Generación de fotogramas ×2, ×3 y ×4, y dibujar el mundo más pequeño y ampliarlo | Hechos, para cualquier tarjeta gráfica |
| Gráficas integradas y antiguas | Vulkan, DirectX 12 u OpenGL 4.0. Probado con gráficos por software; **falta jugarlo en una** |
| Ciudades grandes y hordas | Medidas: ver «Rendimiento» en [docs/CUARENTENA.md](docs/CUARENTENA.md) |
| DLSS (superresolución), para NVIDIA RTX | Hecho; se enciende en una RTX 4070. Apagado por defecto |

## Compilar

Con [Rust](https://rustup.rs) estable. En Linux hacen falta además `libasound2-dev libudev-dev
libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev libx11-dev libxcb1-dev`.

El motor solo:

```bash
cargo run --release -p pz-client -- --show-fps
```

El launcher con el motor dentro, como el que se publica:

```bash
cargo build --profile dist -p pz-client
```

```bash
cd launcher && CUARENTENA_MOTOR=../target/dist/pz-client cargo build --release
```

Con DLSS hace falta además el SDK de NVIDIA: ver «DLSS» en [docs/CUARENTENA.md](docs/CUARENTENA.md).

GitHub hace lo mismo con cada cambio en `main` (`.github/workflows/cuarentena.yml`) y deja el `.exe` en la Release
`majestic-z`, siempre con el mismo enlace.

## Licencias

El motor y el launcher son MIT ([LICENSE](LICENSE)). La DLL de DLSS que va en el `.zip` es de NVIDIA y tiene su
propia licencia. Las letras del launcher son Chakra Petch y Outfit (SIL Open Font License, en
`launcher/assets/fuentes`), y sus iconos, de Lucide (ISC, `launcher/assets/iconos/LICENCIA.txt`). Los avisos de lo que el motor adapta de otros están en cada módulo, y los
de todas las bibliotecas que van en el programa, en su `LICENCIAS.txt`.
