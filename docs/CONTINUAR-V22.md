# Continuar Majestic Z

Para la IA que siga. Punto de guardado del 30 de diciembre de 2026. Antes: `CLAUDE.md` y las reglas del apartado 2 de
[CONTINUAR-V21.md](CONTINUAR-V21.md), que siguen valiendo todas. Cómo está hecho cada cosa: [CUARENTENA.md](CUARENTENA.md).

## 1. Qué ha pedido el dueño

1. Una sección **Mods** en el launcher con los 63 mods de su lista: instalar, activar y desactivar desde ahí, con lo que
   necesite cada uno. Sin errores y sin lag en el PC de su amigo, y que valga también para **los mods que vengan después**.
2. Que el juego **abra y cargue rápido**, con todos los hilos del equipo.
3. **Nombre, logo y launcher nuevos**: Majestic Z. Textos que vendan el motor, sin jerga ni cifras que caduquen.
4. **Reescalado y generación de fotogramas** según la tarjeta, con la etiqueta «Experimental».
5. **Perfiles de un clic**, más ajustes para equipos con años y el **menú de opciones del juego** reordenado.

6. **Un servidor propio** dentro del launcher: con mods, con todos los ajustes de una partida, que gaste poco y que se apague al
   cerrar el launcher o al pulsar «Apagar». Se entra con IP y puerto. Cómo está hecho: [SERVIDOR.md](SERVIDOR.md).
7. **Fluidez estable** corriendo, en coche, con hordas y con los 63 mods, sin depender de la generación de fotogramas.
8. En la página de mods, **«Solicitar»**: la petición llega al repositorio (`.github/workflows/sugerencias.yml`), y cada mod se
   revisa con el dueño antes de entrar en la lista.
9. **Servidores de los amigos** en la página «Servidor», con «Encendido» o «Apagado» y entrar de un clic, y descargar los mods que
   falten. Hecho en la 22: [SERVIDOR.md](SERVIDOR.md).
10. Que la actualización salga en **una ventana** y no se ponga sola (`launcher/src/ventana/novedad.rs`). Hecho en la 22.
11. **La 23**: en la consola del launcher y en la del servidor, un apartado de mods con nombre, milisegundos, tirones y si va bien
    o da lag; la niebla sin su carga; el menú y los tirones en el PC de su amigo; la resolución de su monitor; y lo que falló
    jugando la 22: el cristal de los coches, entrar por la ventana rota, lo que llevan los zombis muertos y el recuadro verde
    junto a las puertas del coche. Cómo está hecho cada uno, en [CUARENTENA.md](CUARENTENA.md) («versión 23»).

12. **La 24**: los parones con los 63 mods, el menú de acciones y el del coche, los asientos, la página «Servidor», los cortes de
    sonido y elegir con qué se dibuja. Hecho en `rendimiento`; cómo, en [CUARENTENA.md](CUARENTENA.md) («versión 24»).

**La 23 está publicada** (31 de diciembre de 2026), desde `main`, con todas las pruebas pasadas en Windows y Linux. Corrige lo que
el dueño y su amigo contaron de la 22. Lo que cuenten de la 23 se hace en la rama `rendimiento`; a `main` solo se lleva con
permiso del dueño, porque publica. **Falta un registro de unos minutos jugando** en el PC del amigo para saber qué le limita
dentro de la partida: el que mandó solo era del menú.

La actualización se prueba aquí con los archivos ya publicados: en una compilación de pruebas, `CUARENTENA_ORIGEN` dice de dónde
bajarlos (`python3 -m http.server` en su carpeta), y `CUARENTENA_NUMERO` se compila con uno menos.

## 2. La carga

De cero a dentro de una partida nueva, aquí (4 hilos de un Xeon a 2,1 GHz): 3,7 s sin mods y 6,8 s con los 63, con la carga
rápida hecha; 6,4 y 9,2 s sin ella. Imitando un Windows con antivirus: 7,1 y 12,0 s con ella.
Cómo se hace, en [CUARENTENA.md](CUARENTENA.md), «La carga».
Los 3 minutos que tardaba en el PC del dueño **no se han podido reproducir**: hace falta su `registros\ultimo.log`.

## 3. Los mods

- **De dónde salen:** cada uno de su página oficial de Steam Workshop, con el SteamCMD de Valve y sin cuenta. No los subimos
  nosotros: muchos autores lo prohíben. Van a `taller/` dentro de la carpeta de partidas, y el motor los encuentra ahí o en las
  carpetas que diga `--workshop`.
- **Launcher:** `launcher/src/mods.rs` (instalados, activar, orden y lo que le falta a cada uno), `mods/catalogo.rs` (los 63),
  `mods/taller.rs` (descarga, con lo que necesiten) y `ventana/mods.rs` (la página).
- **Java:** solo dos lo traen, y como añadido que se puede quitar. «Exhaustive Power Rework» encuentra aquí su puente, hecho en
  Rust (`mod_natives.rs` y `pz-core/src/supply.rs`). Falta «Clean Layers» de «Surplus & Thrift».
- **Cómo se prueba uno:** sin ventana, con `mods/default.txt` en la carpeta de partidas y un guion que saca cada objeto y cada
  coche suyo, los usa, pulsa sus teclas y guarda. El registro tiene que decir `loading <id>`: si no, el mod no se cargó y la
  prueba no vale.

**Resultado:** uno por uno, 62 de los 63 pasan sin un error. El otro, «Hardwood's Swat Pack», avisa de que llama a
`Hardwood_OnCreateMaglight`, una función que su autor no incluyó: lo demás de ese mod va. Los 63 a la vez pasan la prueba
entera sin fallos: sus 3.404 objetos creados, puestos y mirados, sus 58 coches montados y abiertos, sus teclas, y guardar. Lo
que queda en el registro (`Missing ThumpSound`, `ContextMenu_InsertBulletsInMagazine`) lo dicen los datos del juego o del mod.

**Lo que cuestan**, los 63 juntos, en milisegundos de juego por fotograma y con 4 hilos de un Xeon a 2,1 GHz:

| | Sin mods | Con los 63 | Con los 63, antes de arreglarlo |
|---|---|---|---|
| 300 objetos encima | 2,5 | 10 | 340 |
| 4.750 zombis | 7 | 17,5 | 65 |

Un mod mira la mochila o la horda enteras en cada fotograma: en el original esas listas son del propio objeto y no cuestan, y
aquí se copiaban. Ahora `JavaList::with_peek` contesta sin copiarlas. **Si un mod nuevo va lento, se busca ahí primero:** una
lista «viva» (`JavaList::live`) sin `with_peek` que se pide mucho.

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

Un push a `main` compila en Windows, pasa Defender y publica la Release `majestic-z` (`.github/workflows/cuarentena.yml`).
El número de versión es `GITHUB_RUN_NUMBER + 19`: si otra compilación no llega a publicarse, hay que bajarlo uno más. Los
launchers viejos miran en el repositorio de antes: la 21 se baja a mano una vez, y desde ella ya se actualiza solo.

«Platform source checks» quedó en rojo en la 21 por una prueba que pedía un archivo con la otra barra de Windows
(`one_compiled_ahead_is_the_same_one`). No afecta al juego, que siempre pide con `/`, y está corregida en `rendimiento`.

## 6. Lo que queda por comprobar en un equipo de verdad

- Que un amigo entre al servidor desde otra casa: aquí solo se ha probado en la misma máquina.
- Los pasos, a la vez que la animación (`PZ_SOUND_TRACE=archivo.txt` lo apunta).
- La memoria del servidor tras un día entero con gente.
- DLSS: nadie lo ha visto encendido. Hace falta una NVIDIA RTX.
- Lo que cuestan FSR y la generación de fotogramas en una tarjeta de verdad.
- El PC del amigo: carga, fluidez y el perfil «PC modesto».
