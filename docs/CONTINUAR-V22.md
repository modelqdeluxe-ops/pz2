# Continuar la versión 22 de Cuarentena

Para la IA que siga. Punto de guardado del 29 de diciembre de 2026. Antes: `CLAUDE.md` y las reglas del apartado 2 de
[CONTINUAR-V21.md](CONTINUAR-V21.md), que siguen valiendo todas.

## 1. Qué ha pedido el dueño

1. Una sección **Mods** en el launcher con los 63 mods de su lista: instalar, activar y desactivar desde ahí. Nada de meterlos
   dentro del juego. Los que traen Java, resueltos en Rust. Sin errores y sin lag en el PC de su amigo.
2. Que valga también para **los mods que vengan después**, no solo para esos 63.
3. Que el juego **abra y cargue rápido**: tarda unos 3 minutos en su PC, al abrir y al entrar en la partida. Quiere tiempos.

## 2. La carga

Medido aquí (4 hilos de un Xeon a 2,1 GHz, disco en frío, sin ventana), de cero a dentro de una partida nueva: 12 a 14 s, la 19
igual que la 21. Los 3 minutos **no se han podido reproducir**: faltan los registros de su PC (`registros\ultimo.log`).

La causa más probable, por lo contado con `strace`: un arranque hacía 363.000 preguntas al disco (`statx`) y abría 27.000
archivos. En Windows cada una abre el archivo y pasa por el antivirus.

- **Hecho en la 21:** la lista de archivos del juego sale de leer cada carpeta una vez (`pz-fs`, `listing`). Quedan 59.000
  preguntas. En una copia de verdad la lista es idéntica (`the_list_of_a_real_copy`). En Linux el tiempo no cambia.
- **Por hacer:** los 25.000 archivos que se abren. Más de la mitad son mapas (`lotheader`, 4.065), ropa (1.860 archivos, cada
  uno dos veces), `AnimSets`, `actiongroups` (dos veces), texturas de ropa y animaciones `.x`. Idea: un solo archivo en la
  carpeta del jugador, hecho en su PC la primera vez con lo que se leyó, y válido mientras no cambien tamaños ni fechas.
- Después, el tiempo de procesador: guiones, `OnNewGame` (2,2 s) y animaciones (1,2 s).

## 3. Los mods

- **De dónde salen:** cada uno de su página oficial de Steam Workshop, con el SteamCMD de Valve y sin cuenta. No los subimos
  nosotros: muchos autores lo prohíben. Van a `taller/` dentro de la carpeta de partidas, y el motor los encuentra ahí o en las
  carpetas que diga `--workshop`.
- **Launcher:** `launcher/src/mods.rs` (instalados, activar, orden y lo que le falta a cada uno), `mods/catalogo.rs` (los 63),
  `mods/taller.rs` (descarga) y `ventana/mods.rs` (la página). Falta compilarlo, pasar sus pruebas y una captura.
- **Motor:** funciones que los mods llaman y no estaban: propiedades de sprites, emisores, edificios y zonas, recetas, ropa de
  los zombis (`zombie_clothes.rs`), vehículos, alarmas, dibujo suelto (`loose_draws.rs`).
- **Java:** solo dos lo traen, y como añadido que se puede quitar. «Exhaustive Power Rework» encuentra aquí su puente, hecho en
  Rust (`mod_natives.rs` y `pz-core/src/supply.rs`). Falta «Clean Layers» de «Surplus & Thrift».
- **Por hacer:** cargar cada mod solo y todos juntos sin ventana, mirar que el registro no diga «aun no esta» ni haya errores
  de Lua, y medir lo que cuestan con 4 hilos. De los 63 hay 40 bajados para probar; los otros 23 ocupan 1,2 GB.

## 4. La horda, 19 contra 21

Milisegundos de juego por fotograma, sin contar la gráfica, con 4 hilos de un Xeon a 2,1 GHz y la vista normal. Tres pasadas de
120 fotogramas de cada una; ningún fotograma pasó de 36 ms.

| Zombis | 19 | 21 | Memoria 21 |
|---|---|---|---|
| 1.000 | 11,0 | 11,0 | 2,5 GB |
| 5.000 | 11,2 | 11,3 | 2,7 GB |
| 10.000 | 12,0 | 12,5 | 2,9 GB |
| 20.000 | 18,7 | 20,5 (con más cosas en marcha); 16,9 a solas, contra 18,7 y 16,7 de la 19 | 3,3 GB |

## 5. Publicar

La 21 no salió a la primera: el guion que pasa Defender juntaba los cuatro archivos en un solo nombre y no analizaba ninguno.
Arreglado y probado. El número de versión es `GITHUB_RUN_NUMBER + 19` desde entonces: si otra compilación no llega a
publicarse, hay que bajarlo uno más.
