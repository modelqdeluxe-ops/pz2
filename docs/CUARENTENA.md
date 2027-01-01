# Lo que añade Majestic Z a pz-rs

Hasta la versión 20 se llamaba Cuarentena; este documento y algún nombre de dentro (`CUARENTENA_*`, `cuarentena_mapa.txt`)
siguen como estaban.

Partimos de `main` de [H4ZM47/pz-rs](https://github.com/H4ZM47/pz-rs) en `1049195d`. Aquí está lo hecho encima, lo que
es aproximado y lo que falta. El estado de cada parte del motor original sigue en [STATUS.md](STATUS.md) y
[ENGINE-WIRING.md](ENGINE-WIRING.md) (en inglés, del autor); esos dos solo
cuentan una parte de lo que se fusionó después de `1049195d`.

## Rendimiento

| Qué | Antes | Después | Con qué se midió |
| --- | --- | --- | --- |
| Lua: llamadas a métodos | 201 ms | 117 ms | ejemplo `speed` de `pz-kahlua` |
| Lua: cuentas | 242 ms | 99 ms | ídem |
| Lua: listas | 278 ms | 185 ms | ídem |
| Lua: registros | 193 ms | 81 ms | ídem |
| Un fotograma de 20.000 piezas | 5,2–6,8 ms | 3,5 ms | ejemplo `frame_cost` de `pz-gpu` |
| Un fotograma de 2.000 piezas | 2,3 ms | 0,8 ms | ídem |

Son medidas en un contenedor de 4 núcleos con Vulkan por software. No dicen cuántos fotogramas da el juego en un PC:
eso hay que medirlo jugando.

Además: se pide la tarjeta gráfica dedicada, lo que queda fuera de la pantalla (cadáveres, objetos del suelo) no se
dibuja, y la versión publicada se compila con el perfil `dist`.

### Ciudades grandes

Una ciudad inventada, sin archivos del juego: 361 trozos de mapa cargados, 101.106 casillas y 140.208 objetos, con
edificios de tres a seis plantas. Es lo que tarda el **procesador** en cada fotograma; dibujarlo en la tarjeta va aparte.

| Qué | Antes | Ahora |
| --- | --- | --- |
| Cargar la ciudad | 119 s | 1,0 s |
| Un fotograma parado | 247 ms | 1,9 ms |
| Un fotograma corriendo | 278 ms | 2,6 ms |
| Un fotograma conduciendo | 525 ms | 4,9 ms |
| El peor tirón conduciendo | 717 ms | 12 ms |

Qué se cambió:

- **Nada recorre ya la ciudad entera en cada fotograma.** La luz, los edificios que se abren al acercarse, las
  chimeneas, los cadáveres, el agua y la memoria de Lua miraban todas las casillas cargadas. Ahora cada parte sabe en
  qué trozos hay algo suyo o qué ha cambiado.
- **El mapa se carga a ratos**: 3 ms por fotograma como mucho, trozo a trozo.
- **Lo que viene se prepara antes de llegar** (`pz-world/src/streamer/ahead.rs`). Otro hilo lee del disco las celdas y los
  trozos guardados de alrededor, y los trozos nuevos hacia donde va el jugador se montan en los fotogramas libres. Quieto
  no se prepara nada.
- **Guardar no para el juego**: lo que se deja atrás, los coches y el jugador los escribe otro hilo. Al guardar a mano y al
  salir se espera a que esté en el disco.
- **La luz va en su propio hilo y solo calcula lo que cambia.** Una pasada: quieto, de 21 ms a 0,01; andando, de 25 a 2,7;
  en coche, de 31 a 5,9. Un cambio de luz puede verse un par de fotogramas más tarde.
- Cada pasada de dibujo (agua, charcos, transparencias, niebla) mira solo las casillas que le tocan.
- **Lo que se dibuja por primera vez ya no para el juego**: cada clase de dibujo (el primer coche, el primer fuego) se
  compilaba en ese momento. Ahora las 38 habituales van en una lista dentro del programa y están listas antes del primer
  fotograma; las demás se apuntan en `pipelines.txt` y se compilan en segundo plano al arrancar.
- **La memoria la reparte [mimalloc](https://github.com/microsoft/mimalloc)** (Microsoft, MIT), no el sistema: el juego la pide
  miles de veces por fotograma. En Linux, alrededor de un 20 % menos por fotograma; en Windows no está medido.
- **Las tablas de Lua con cada casilla y objeto crecen por partes.** Con más de 200.000 anotados, cada vez que se llenaban se
  recolocaban enteras y el juego se paraba hasta 7 ms.
- **Sin electricidad ya no se repasan todos los interruptores por cada habitación** en cada fotograma: cada una tiene los suyos.
- De paso se arreglaron dos fallos: al entrar o salir de un edificio, algunos tejados no se volvían a dibujar; y lejos de
  donde se empezó la partida todo quedaba a oscuras, porque la luz no seguía al jugador.

`city_fingerprint` compara, orden a orden, lo que se dibuja en 140 fotogramas antes y después: solo cambia el trozo del
fallo de los tejados. La luz se comparó aparte, casilla a casilla, con la biblioteca de antes: 140 paseos al azar por una
ciudad inventada, todos iguales.

### Hordas

Zombis de prueba alrededor del jugador, con su inteligencia, su animación y su ropa. Se preparan para dibujar todos, los
vea el jugador o no:

| Zombis | Antes | Ahora |
| --- | --- | --- |
| 100 | 2,2 ms | 0,5 ms |
| 500 | 46 ms | 2,1 ms |
| 1.000 | 298 ms | 4,8 ms |
| 2.000 | 2.306 ms | 11,1 ms |

Aparte, dar las órdenes a la tarjeta cuesta unos 3 ms más por cada mil.

Las dos cosas a la vez, con solo dos núcleos: la ciudad de antes llena, y un disparo cada tres segundos que hace venir a
cientos por las calles:

| Zombis reales alrededor | Media | Peor fotograma |
| --- | --- | --- |
| 1.208 | 4,0 ms | 6 ms |
| 3.020 | 7,7 ms | 11 ms |

(Estos van sin ropa: la ciudad de prueba no tiene.) Conduciendo por ella con 8 zombis por trozo de mapa: 6,0 ms de media y
13 el peor; cuando los de cada calle nueva se creaban todos a la vez, 7,8 y 21.

- Los zombis que nadie ve, o que están lejos, se calculan por turnos (de 30 a 8 veces por segundo) y en su turno avanzan
  todo el tiempo que esperaron, como el juego original. Se apaga con la opción del juego de actualizar por niveles.
- **Buscar el camino va en su propio hilo**, 20 veces por segundo, como en el juego original: un zombi que no tiene por dónde
  llegar lo mira todo antes de rendirse. Y cuesta menos de la mitad: el peor caso, de 9,5 ms a 2,7, con los mismos caminos.
- **La población que aún no se ve, también** (los miles de zombis de una ciudad que andan más allá del mapa cargado). Su
  pasada, 10 veces por segundo, paraba el juego:

  | Zombis sin ver | Antes, de media | Antes, al oír un disparo | Ahora espera el juego |
  | --- | --- | --- | --- |
  | 5.000 | 0,8 ms | 14 ms | 0,1 ms |
  | 20.000 | 3,5 ms | 76 ms | 0,02 ms |
  | 60.000 | 9,0 ms | 180 ms | 0,01 ms |

  En su hilo, la pasada del disparo cuesta un tercio que antes. Con hilo o sin él, cada zombi acaba en el mismo sitio.
- **Los zombis de una calle que entra en el mapa se crean a ratos**, 1 ms por fotograma, y no todos en el mismo. Y cada uno
  cuesta una quinta parte: casi todo era montarle los iconos de estado del jugador, que ahora se copian ya hechos.
  En ese milisegundo entra también vestirlos: el motor mide lo que tarda en tu equipo y con la ropa del juego, y crea
  menos a la vez si hace falta.
- **Un zombi que anda ya no copia la ficha entera de cada objeto de su casilla**, dos veces por paso, para ver si pisa un
  arbusto: la lee donde está. Cuantas más cosas haya en el suelo, más ahorra.
- La horda ya no se repasa ocho veces por fotograma buscando quién está cerrando una ventana (solo pueden los
  jugadores), y la pared entre dos casillas pegadas se pregunta una vez.
- La lista de zombis que se le pasa a la población cada 5 segundos ya no se hace en cada fotograma.
- Se dibujan juntos en pocas órdenes si la tarjeta lo permite (casi cualquiera con Vulkan o DirectX 12). Si no, uno a uno.
- Los huesos de los que se van a ver se colocan entre todos los núcleos.
- La ropa se monta solo para los que están en pantalla, unos pocos por fotograma.

### La partida de verdad (versión 16)

Las medidas de arriba son con ciudades y hordas inventadas. Con el mapa y el Lua del juego (Louisville, 349 zombis
alrededor) salió un gasto que ahí no se veía, y casi la mitad del fotograma era copiar cosas:

- Cada zombi copiaba en cada fotograma la tabla entera de vallas dobladas (`bind_bent_fences.rs`): 3,4 ms.
- Los coches copiaban en cada fotograma la lista de todos los archivos del juego, y leían del disco otra vez la forma de
  cada uno (`world_vehicles.rs`, `ModelCache`): 4 ms y un tirón por coche.
- El contorno de cada coche se calculaba otra vez por cada zombi, y la ropa de cada zombi se comparaba prenda a prenda en
  todos los fotogramas; ahora, solo los coches que están cerca y uno de cada tres fotogramas.

De 21,4 a 12,4 ms por fotograma en la máquina de prueba (4 hilos, con la gráfica hecha por el procesador).

Para la versión siguiente: las animaciones de las personas y de los zombis (1538) se leen detrás de la pantalla de carga
(`WorldModels::read_ahead`). En la 16 el juego se para al cerrar la guía mientras las lee, 0,7 s aquí y más con un disco
lento.

### Veinte mil zombis juntos (versión 17)

La prueba de fuego: una horda entera alrededor del jugador (de 6 a 58 casillas) en Louisville, con el Lua del juego y sin
tarjeta gráfica (dibuja el procesador, 4 núcleos). El reloj del juego va a 60 FPS:

| Zombis | Versión 16 | Ahora |
| --- | --- | --- |
| 1 049 | 20,2 ms, 49 FPS | unos 14 ms, 70 FPS |
| 5 044 | 40,8 ms, 25 FPS | unos 18 ms, 54 FPS |
| 18 180 | 102 ms, 10 FPS | unos 33 ms, 30 FPS |

De una pasada a otra cambian hasta 2 ms. En la última fila, casi 5 son del guion de la prueba, que cuenta la horda desde
Lua cada 20 fotogramas; el del juego no lo hace.

En la versión 16 era una espiral: los turnos se reparten por tiempo, así que cuanto más lento va el juego, más zombis tocan en cada
fotograma y más lento va. De los 159 ms de un fotograma medio, unos 140 son turnos (pensar, moverse y animarse, unos 11 µs
cada uno), 7 la vista del jugador, 7 quitar trozos de mapa y 3 separar a los que se pisan. Dibujarlos casi no cuenta: en
pantalla caben unos cien.

Lo que cambia:

- `zombie_turns.rs`: la horda tiene un tiempo por fotograma (4 ms; `PZ_HORDE_MS` pone otro y 0 lo quita). Si no cabe, esperan
  más, por este orden, los que nadie ve (sobre todo los que están quietos) y luego los que se ven de lejos. Los que
  están a menos de 6 casillas no esperan nunca. Nadie pierde tiempo: en su turno avanzan todo lo esperado.
- `world_ragdolls.rs`, `world_models.rs`, `state/vars.rs`: el turno de un zombi que no hace nada especial es más corto
  (sin pasar por la física de muñecos, sin comparar su ropa cada vez, sin buscar cada variable por su nombre).
- `player/los.rs`: la vista del jugador solo mira a los que están en casillas que ve o podría ver.
- `zombie/places.rs`: cuando una fila de mapa queda atrás, sus zombis se buscan de una vez. Antes era la lista entera por
  cada trozo y otra vez por cada zombi: con la horda, un parón de hasta 0,9 s.
- `pz-jobs::boxes`: recorrer la horda entera es sobre todo esperar a la memoria de cada zombi. Se pide unos cuantos antes
  de que le toque (`GameCharacter::WHERE`, `UPDATE`…), y el índice por número se guarda de una fase a la siguiente
  (`character_index.rs`). El resultado es el mismo: de 37 a 33 ms.
- Memoria que no se devolvía: cada turno de cada zombi apuntaba una petición de chat que nadie leía (con 3 000 zombis, 11 MB
  por segundo), y las animaciones acabadas se quedaban en una lista. Ahora, tras 40 s con esos 3 000, la memoria no sube.

De paso, al repasar las peticiones del que camina solo (`path_mover.rs`): abre las puertas cerradas de su camino si no
están con llave, y se gira hacia la ventana o el coche; antes se pedía y nadie lo hacía.

### Repartir la horda y no pintar de más (versión 18)

La misma prueba, con los 18 180 zombis persiguiendo al jugador. Milisegundos de juego por fotograma, sin contar lo que tarda
el procesador en hacer de tarjeta gráfica (en un equipo de verdad lo hace la gráfica):

| Caso | Versión 17 | Versión 18 |
| --- | --- | --- |
| 18 180 persiguiendo | 33,2 ms | 13,8 ms |
| 18 180 quietos | unos 30 ms | 9,4 ms |
| Cruzar mapa nuevo sin parar, sin horda | 13,4 ms | 7,5 ms |
| Memoria del proceso, con la horda | 7,9 GB | 3,0 GB |

**Procesador**

- `pz-jobs` (`gather`, `change`, `gather_some`): lo que se hace con cada zombi de la lista (a quién le toca, quién se ve,
  quién roza a quién) va repartido entre los núcleos, siempre con el mismo resultado que uno por uno.
- `sight.rs`, `spot.rs`: lo que ve cada jugador se apunta una vez por fotograma en bits, y no se pregunta casilla a casilla.
- `zombie_turns.rs`: el que solo piensa (quieto y sin nadie a la vista) no pasa por la animación, y el que camina donde
  nadie lo ve sigue andando sin ella hasta 0,9 o 1,8 s.
- `effort.rs`: si el equipo no llega a su ritmo durante un rato, los menús se repintan menos y la horda espera algo más. En
  cuanto le sobra tiempo, vuelve a lo normal.
- Los menús se dibujan de nuevo solo si algo cambió (`KeptUi`).
- Quitar un trozo de mapa con la horda encima buscaba a cada zombi por toda la lista: ahora van todos de una vez
  (`remove_zombies`). El guardado automático reparte el mapa y lo demás en momentos distintos.

**Gráfica**. Se midió qué se pintaba en cada pasada, y en una pantalla de 0,92 millones de píxeles se tocaban unos 16,5:

- `drawn.rs`: cada trozo de mapa es una imagen de 1024 × 1024 casi vacía, y se ponen unas treinta por fotograma. Se
  apunta dónde hay algo y solo se pinta eso: de 6,7 a 1,5 millones de píxeles.
- `Wipe`: los siete borrados de pantalla entera los hace la gráfica al empezar la pasada, sin pintar nada.
- `vispoly.wgsl`: el oscurecido de lo que no se ve leía 25 texeles por píxel de una textura sin transparencia, y la suma
  siempre daba 1. Fuera.
- `screen.wgsl`: el grano de la imagen (un tercio de un nivel de color, de 256) pide un seno por píxel en vez de doce. Con las
  gafas de visión nocturna, donde sí se ve, es el de siempre.
- Las copias pequeñas de cada trozo se hacen cuando la cámara está lo bastante lejos para usarlas; antes, diez por trozo
  siempre.

Cruzando mapa nuevo, un fotograma con todo (dibujado por el procesador) pasa de 135 a 76 ms.

**Memoria**

- Los mapas de profundidad van en un canal en vez de cuatro, y lo que casi todos los zombis tienen igual se guarda una vez
  (`Alike`).
- Las texturas destruidas (el mapa del mundo, los vídeos) no se borraban de la tarjeta. Un coche cuya textura llegaba tarde
  se quedaba sin ella.
- Cuatro listas de la parte de Lua crecían sin fin (los mensajes del chat, los marcadores del mundo, los ejes del editor y
  los golpes).
- Comprobado con dos partidas de unos diez minutos, una yendo y viniendo por el mapa y otra con 34 oleadas de 1500 zombis:
  la memoria, los archivos abiertos y los hilos se quedan donde estaban.

**Auditoría**

- La [sonda](SONDA.md) llama a todos los métodos de lectura (`get…`, `is…`, `has…`, `can…`) de un objeto de cada clase que
  hay en una partida, y de lo que esos devuelven: 264 clases. Encuentra los métodos que no aceptan a su propio objeto.
- Así salieron: `getOwner` de los recipientes (barriles, fregaderos, botellas), roto desde la 16 por los bancos de trabajo; las
  listas de habitaciones, zonas y edificios del mapa, que no se podían ni contar; y las posiciones de los asientos de los
  coches leídas desde su guion. Cuando una clase tiene dos clases de objeto, el segundo registro va con `method_unless`.
- Los charcos en calidad baja leían los píxeles de una textura que ya solo estaba en la tarjeta.

### Fotogramas parejos (versión 22)

El dueño notaba tirones al correr y conducir por la ciudad, y con los 63 mods. La media era buena: fallaba el reparto, porque
muchas cosas caían en el mismo fotograma. Ahora cada una tiene su turno:

- **La interfaz** (`pz-ui/src/turns.rs`, `UIManager::render_in_turns`): cada ventana se dibuja a su ritmo y en un fotograma
  suyo; entre medias se enseña como estaba. La que se arrastra, se abre o se cierra no espera. Una ventana cara y sin el ratón
  encima baja a 30 veces por segundo. Los `update` de Lua (10 por segundo) también van repartidos.
- **Los mods** (`pz-lua-api/src/events/paced.rs`): lo que un mod deja en `OnTick` u `OnPlayerUpdate` se llama 60 veces por
  segundo como mucho, que es como lo probó su autor, y no 240; el reloj que ve (`getMultiplier`, `getTimeDelta`) incluye todo el
  tiempo desde su última llamada. Lo de cada minuto de juego se reparte entre los fotogramas siguientes. **Va en todos los
  fotogramas** lo que lo necesita: quien mira si una tecla se acaba de pulsar, mueve o gira a alguien, resalta algo o dibuja. Eso
  se descubre solo, por las funciones que llama (`events::frame_by_frame`): si una función nueva del motor vale para un solo
  fotograma, tiene que llamarla. El código del propio juego no cambia de ritmo.
- **El mapa nuevo** (`world_activation.rs`): poner un trozo de mapa se puede dejar a medias y seguir en el fotograma siguiente,
  salvo que esté a menos de tres trozos de un jugador.
- **Las texturas de los objetos del suelo** (`ui_models.rs`) se leen en dos hilos aparte. Leerlas al vuelo paraba el juego hasta
  medio segundo al entrar en una calle.
- **La horda** (`zombie_turns.rs`, `effort.rs`): lo que se le da depende de lo que dura el fotograma.
- **Los zombis que llegan** (`new_bodies.rs`): vestir a cada uno y hacer su cuerpo es lo caro. Se hacen unos pocos por
  fotograma, los más cercanos primero; los que esperan no se mueven hasta tenerlo.
- **Las historias de las casas** (`stories/rooms.rs`): el desorden de una casa se pone casilla a casilla y se para cuando se
  acaba su tiempo. Una casa grande entera costaba más de 20 ms.
- **El mapa que se va** (`bind_process_items.rs::remove_items_of`): lo que había en los trozos que se quitan se busca una sola
  vez para todos.
- **Los mods que recorren casas** (`bind_world_object.rs::object_value`): lo que se le acaba de dar a un mod no se vuelve a
  apuntar para la limpieza de memoria. `getLightSwitches` mira las casillas sin pasar por Lua.
- **La memoria de Lua** (`pz-kahlua/src/gc/listed.rs`): la lista de lo que hay vivo ya no se repasa entera cada cierto tiempo.
- **Un bote común por fotograma** (`effort.rs`, `Work`): el mapa, el botín, las historias, los cuerpos, los zombis y los mods
  sacan su tiempo del mismo sitio. Si uno gasta mucho, los demás esperan al fotograma siguiente en vez de sumarse.
- **Apuntar lo nuevo para la limpieza** (`component_gc.rs`) se deja para el final del fotograma y se reparte.
- **Guardar sobre la marcha** (`world_update.rs::writes_rooms`, `pz-world/src/meta_save.rs::CellsWriting`): las habitaciones de
  todo el mapa se escriben 0,3 ms por fotograma y no de golpe. Guardar la partida entera tira lo que hubiera a medias.
- **Los programas de la gráfica** que hacen falta para dibujar coches y objetos se preparan antes de pedirse
  (`pz-gpu/src/combiner.rs`).

Para buscar tirones: el registro del juego dice cada 30 segundos cómo ha ido (`ritmo: …`), con lo que tardó de más en los
fotogramas malos. Sin ventana, `PZ_HEADLESS_LONG=20` cuenta cada fotograma de más de 20 ms y `PZ_LUA_PROFILE=<archivo>` apunta
en qué línea de qué mod se va el tiempo. En un servidor, `registros/servidor.log` cuenta cada vuelta de más de 50 ms y en qué
se fue.

### Una gráfica de hace diez años (versión 23)

Un amigo del dueño juega en un i5-3470 con Intel HD 2500 (OpenGL 4.0, sin copias directas a la memoria de la tarjeta). Aquí ese
camino se imita con la gráfica simulada: sirve para comparar antes y después, no para saber sus FPS.

- **El menú** iba a la mitad porque el vídeo del fondo paraba el juego en cada fotograma. Ahora no espera
  (29,2 → 16,6 ms, que es el tope de 60), y pasar el vídeo a color va con SSE2.
- **Un tirón por segundo en la partida**: el cielo que se refleja en el agua y los coches se dibujaba entero de una vez. Va en 16
  franjas, una por fotograma, y el resultado es el mismo (`pz-gpu/src/lib.rs`, `SKY_STRIPS`). En 30 segundos, de 30 tirones a
  ninguno; el 1 % peor, de 58 a 31 ms. **La media no cambia** (unos 23 ms en la tarjeta simulada).
- **La niebla** hace lo mismo con mucho menos trabajo de la tarjeta (`fog.wgsl`).
- El registro dice cuánto tardan la tarjeta y su controlador (`pz-gpu/src/cost.rs`), también en OpenGL 3.3 o más.
- **La resolución del monitor**: los ajustes del launcher y los del juego enseñan las que el monitor ofrece, con sus hercios
  (`launcher/src/pantalla.rs`, `screen_mode.rs`).

### Equipos con poca memoria

- **Texturas**: van comprimidas (DXT5, como en el juego original): 5,3 MB por hoja en vez de 21,3. Se preparan en otros
  hilos cuando el trozo de mapa entra en memoria; antes el juego se paraba unos 100 ms por hoja.
- **Animaciones**: se guardan una vez para todos los cuerpos y sin repetir lo que no cambia. Con 400 de prueba, de 121 MB
  por cuerpo a 24 MB en total.
- **Gráficas antiguas**: sin Vulkan ni DirectX 12, el mundo se dibuja con OpenGL. DLSS no va ahí.
  Con un OpenGL anterior al 4.2 (el de los Intel de 2012, HD 2500 y HD 4000) wgpu reserva mal las texturas comprimidas y el
  mundo salía negro sin ningún error: las reserva `old_gl.rs`. Y si el controlador anuncia sombreadores de cómputo como
  extensión, wgpu no le daba a cada textura su sitio y todas leían la primera (el mundo con agujeros y nadie a la vista):
  lo arregla la copia de `third_party/wgpu-hal`. Para probar ese caso en Linux, con el juego o con las pruebas de `pz-gpu`:

```bash
export VK_ICD_FILENAMES=/nada.json VK_DRIVER_FILES=/nada.json MESA_GL_VERSION_OVERRIDE=4.0 MESA_GLSL_VERSION_OVERRIDE=400
```

  Las pruebas de `pz-gpu` pasan así, menos las siete de DLSS.
- La memoria máxima usada se apunta en el registro al salir.

### Medir

```bash
cargo run --release -p pz-kahlua --example speed
```

```bash
cargo run --release -p pz-gpu --example frame_cost
```

La ciudad y las hordas:

```bash
cargo test --release -p pz-engine --lib city_measure -- --ignored --nocapture
```

```bash
cargo test --release -p pz-engine --lib horde_cost_per_phase -- --ignored --nocapture
```

La ciudad llena (`CITY_ZOMBIES`, zombis por trozo de mapa), paseando y a tiros:

```bash
CITY_ZOMBIES=8 cargo test --release -p pz-engine --lib city_measure -- --ignored --nocapture
```

```bash
CITY_ZOMBIES=8 cargo test --release -p pz-engine --lib city_shot -- --ignored --nocapture
```

Los caminos y la población que no se ve:

```bash
cargo test --release -p pz-engine --lib city_paths -- --ignored --nocapture
```

```bash
cargo test --release -p pz-popman --test manager a_city -- --ignored --nocapture
```

Jugando: `--show-fps` pone en el título los fotogramas vistos, los dibujados y los peores, y al cerrar el motor escribe
el resumen (`frame rate: …`). El launcher lo enseña abajo.

## Perfiles y ajustes

Cinco perfiles de un clic, de «PC modesto» a «Ultra», en el launcher y en el menú del juego. Lo que pone cada uno está en
una tabla, `crates/pz-core/src/profiles.txt`; el launcher elige uno la primera vez según la tarjeta, y al tocar un ajuste
suelto el perfil pasa a «personalizado».

Los ajustes del motor se guardan en `majestic.ini`, en la carpeta de partidas. Lo leen y lo escriben los dos programas con
el mismo código (`pz-core/src/majestic/settings.rs`): lo que se cambia en uno se ve en el otro. Casi todo cambia sobre la
marcha; DLSS desde apagado y el tamaño de las texturas, al volver a abrir. Los argumentos (`--world-scale`, `--fsr`…)
mandan sobre el archivo: son para probar.

Lo que hay para equipos con años, además de lo que ya traía el juego:

| Ajuste | Qué hace |
|---|---|
| `shadows` off, near, all | Sombras de personajes y zombis: ninguna, a menos de 12 casillas o todas |
| `horde` auto, high, most | Los zombis lejanos se animan menos veces. Los cercanos, igual |
| `smoothing` off, fxaa, taa | FXAA va hasta con OpenGL. `taa` es DLAA en una RTX y FSR a tamaño completo en las demás |
| `idle_fps` | Fotogramas con otra ventana delante |
| Objetos del suelo en 3D | Apagado, son iconos planos |
| Tamaño de las texturas | Se reducen al leerlas: menos memoria, sobre todo con mods de coches |

**El menú de opciones del juego** se ordena en apartados, con una ayuda en cada ajuste (`pz-engine/src/settings_menu.txt`).
El menú original crea sus opciones como siempre y aquí solo se colocan: las que añada un mod salen en su apartado. No se
enseñan las que no hacen nada en este motor. Si algo falla, queda el menú original y el registro dice por qué.
`PZ_HEADLESS_MENU=<archivo>` lo lee de fuera, para probar cambios sin compilar.

Lo que se nota el perfil «PC modesto», con 5.000 zombis y 4 hilos: el procesador pasa de 7,5 a 6,3 ms por fotograma frente a
«Equilibrado». Lo que ahorra la tarjeta gráfica no se ha podido medir aquí.

## Generación de fotogramas

`--frame-gen N` (1 a 4) enseña N imágenes por cada una dibujada; `auto`, dos si la tarjeta es dedicada y ninguna de más si
es integrada. El launcher la trae apagada y con la etiqueta «Experimental». Tope: ×4 en las RTX de la serie 50 y ×2 en
todas las demás (`Card::most_images`, `pz-gpu/src/card.rs`).

Es nuestra (`pz-gpu/src/frame_gen.rs`) y va en cualquier tarjeta. **No estira ni mezcla dos imágenes**: vuelve a dibujar la
escena en el momento de en medio, con la cámara y con todo lo que se mueve (zombis, personajes, coches, sombras, niebla,
contornos) a medio camino. Por eso no deforma texturas ni deja dobles. Lo único que no se puede saber es la tira del borde
por la que entra terreno nuevo, y ahí se rellena con la imagen de antes. La interfaz se dibuja aparte.

Comparada con la imagen de en medio de verdad: iguales dentro de la pantalla; en la tira del borde (un 2 %), aproximada. El
detalle es el 99 % del de una imagen dibujada; mezclando las dos se queda en el 82 %.

Le ahorra trabajo al procesador, no a la tarjeta: cada imagen de más es otra pasada de dibujo. Enseña la imagen un fotograma
más tarde; con menos de 30 dibujados por segundo ese retraso se nota.

**Sin cortes.** Sin vsync la imagen se partía al moverse, porque se pedía a la pantalla en cualquier momento (`Immediate`).
Ahora se pide `Mailbox`, que enseña siempre una imagen entera sin esperar (`presenter.rs`); donde no lo hay, `Fifo`. Con
OpenGL no se puede elegir: ahí, si se ve partida, «Imagen sin cortes» en los ajustes.

## Resolución del mundo

`--world-scale N` (50 a 100) dibuja el mundo con el N % de los píxeles de cada lado y lo amplía; al 67 % son menos de la
mitad de los píxeles. La interfaz se dibuja encima, a la resolución de la pantalla. Va en cualquier tarjeta
(`Gpu::set_world_scale`, filtro en `pz-gpu/src/screen.wgsl`).

`--dynamic-scale on` (por defecto) lo hace solo: baja la resolución del mundo cuando la tarjeta no llega a los fotogramas
pedidos y la devuelve cuando sobra. Lo decide lo que tarda la propia tarjeta; `--world-scale` es entonces el máximo.

Solo ayuda si el límite es la tarjeta gráfica. Un fotograma de prueba de 1920×1080, con Vulkan
por software: 52 ms completo, 45 ms al 83 %, 39 ms al 67 % y 32 ms al 50 %. En una tarjeta de verdad las cifras serán
otras: hay que medirlo.

Lo mismo en tu tarjeta:

```bash
cargo run --release -p pz-gpu --example world_scale -- 2560 1440
```

## FSR 3.1

La superresolución de AMD, para las tarjetas que no son NVIDIA RTX: el mundo se dibuja con menos píxeles y los demás salen
de las imágenes anteriores. Va en `--fsr quality|balanced|performance|ultra|native` (`off` por defecto). Es una traducción a
WGSL de los programas del [FidelityFX SDK](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK) 1.1.4, que es MIT: el
aviso de AMD va en la cabecera de `pz-gpu/src/fsr.wgsl` y de ahí sale para `LICENCIAS.txt`. El orden de las pasadas está en
`fsr.rs`; en qué se aparta del original, en los comentarios de los dos.

- Pide sombreadores de cómputo: con OpenGL (Intel de 2012) no va, y el launcher no lo ofrece.
- Error medio frente a la imagen entera (0 a 255), con «solo ampliar» entre paréntesis: calidad 5,5 (12,5), equilibrado 6,0
  (17,4), rendimiento 8,3 (16,0). En ultra rendimiento apenas gana (15,3 contra 16,0).
- Detrás de quien camina queda un resto de un 1 % pegado al borde durante dos o tres fotogramas.
- Sin tarjeta de verdad a mano: el coste en una AMD o una Intel está sin medir.

## Qué se ofrece en cada tarjeta

`pz-client --card` dice qué tarjeta usará el juego y qué puede hacer. El launcher lo pregunta al abrir (`tarjeta.rs`) y en
«Rendimiento» solo enseña lo que vale:

| Tarjeta | Reescalado | Generación de fotogramas |
|---|---|---|
| RTX 50 | DLSS | hasta ×4 |
| RTX 20, 30, 40 | DLSS | ×2 |
| AMD, Intel, GTX con Vulkan o DirectX 12 | FSR 3.1 | ×2 |
| Antiguas (OpenGL) | «Nitidez del mundo» | no |

El motor aplica los mismos topes aunque se le pida otra cosa. Si DLSS no se puede encender, sigue con FSR.

## DLSS

La superresolución de NVIDIA: el mundo se dibuja con menos píxeles y la tarjeta pone los demás a partir de las imágenes
anteriores. Va en `--dlss quality|balanced|performance|ultra|native` (`off` por defecto) y en «Rendimiento» del launcher.
Si no se puede encender, el juego arranca igual y la consola dice por qué (`DLSS: off, …`).

- **Hace falta una NVIDIA RTX** y Vulkan. **Nadie lo ha visto funcionar todavía**: ni el contenedor ni GitHub Actions
  tienen una. Lo comprobado: compila y enlaza con el SDK de NVIDIA, y todo lo demás del camino (dibujar pequeño, mover la
  cámara menos de un píxel, vectores de movimiento, ampliar) pasa las pruebas con un ampliador nuestro en su lugar.
- Libera la tarjeta, no el procesador.
- Cada zombi y cada coche le dice a DLSS cuánto se ha movido entero, no cada brazo o rueda: ahí puede dejar algo de
  estela.
- La generación de fotogramas de NVIDIA (DLSS-G) no está: pide Streamline y una RTX 40. La nuestra va con DLSS.

El código está en `pz-gpu/src/temporal.rs` y `dlss.rs`, detrás de la opción `dlss` de Cargo. Para compilarlo hacen falta
el [SDK de DLSS](https://github.com/NVIDIA/DLSS) y las
[cabeceras de Vulkan](https://github.com/KhronosGroup/Vulkan-Headers), fuera del repositorio:

```bash
DLSS_SDK=/ruta/DLSS VULKAN_SDK=/ruta/Vulkan-Headers cargo build --profile dist -p pz-client --features dlss
```

**Licencia.** El SDK es de NVIDIA, no MIT ([su licencia](https://github.com/NVIDIA/DLSS/blob/main/LICENSE.txt)). Su DLL solo
puede repartirse dentro del programa: nunca se sube suelta, ni al repositorio ni a la Release. Sus avisos van en
`LICENCIAS.txt`. Antes de vender algo con DLSS hay que avisar a NVIDIA.

## Lo que se recuperó de las ramas del autor

De las ramas sin fusionar del autor revisamos unas 70. Entraron 55. Compilan juntas y pasan las pruebas, pero **nadie las ha jugado
con el juego instalado**: cajas y mapas de alijos, reparación de objetos, comida que se pudre y se cocina, ensaladas,
guisos y demás platos con ingredientes a elegir, generadores,
compost y hornos, fuego, bancos y sillas, caídas, reaparición del botín, marcadores del mundo, contornos, cadáveres que
se pudren y reviven, objetos dibujados en el suelo, dormir, moscas, sonidos, la cámara al apuntar, y muchas funciones de
Lua que los menús del juego llaman.

Son aproximaciones, no copias fieles, y hay que compararlas con el original antes de fiarse:

- **Peces**: la fórmula de los bancos.
- **Cadáveres**: a qué horas cambian de aspecto.
- **Generadores**: el desgaste y el gasto de gasolina.
- **Compost**: la velocidad.
- **Platos**: cuánto mejora la comida el nivel de cocina.

No entraron:

- Las repetidas o casi vacías (`object-outlines`, `stash-system`, `loot-respawn-engine` y otras seis): `main` u otra rama
  ya lo hacía mejor.
- **Animales vivos** (`animal-population`, `animal-host-behavior`): grandes y sin dibujar. Se hicieron aparte en la
  versión 15.

Al juntarlas, unas pisaban funciones de otras en Lua: las opciones del juego perdían su nombre y las estaciones dejaban
de responder. `pz-lua-api/src/expose_clash_tests.rs` lo vigila.

## La versión del juego

El motor nació con las 42.21 y 42.22 y **lee del juego instalado** todo lo que puede, también lo que el juego lleva escrito
en su código (`projectzomboid.jar`): opciones de partida, teclas, trucos, listas de nombres. La 42.23 cambió la forma de
varias de esas clases y con la versión 12 el menú se quedaba en negro. Ahora:

- **Las opciones de partida** se leen siguiendo el código del constructor, no buscando una forma fija
  (`pz-sandbox/src/defs.rs`). La que aun así no se entienda sale en el registro y se completa con lo que dice
  `Sandbox/Apocalypse.lua` (`complete.rs`): sus límites son entonces aproximados.
- **Las teclas, los trucos y las constantes nuevas** de cada lista salen de la versión instalada
  (`bind_core/keybind_ids.rs`, `bind_cheat_type.rs`, `stand_ins.rs`).
- **`GameFile` y `ModStorage`**, los ficheros para Lua que estrena la 42.23, están en `bind_game_file.rs`. La carpeta de
  `ModStorage` es nuestra (`Zomboid-rs/Lua/ModStorage/<mod>`): la del juego no está documentada.
- **La versión** que ven los mods y el menú es la instalada. Antes el motor cargaba los mods como si fuera la 42.0.
- **`iter(lista)`**, la función nueva con la que el Lua de la 42.23 recorre listas de Java (`loadKeys` la usa para leer las
  teclas, y sin ella la versión 13 no llegaba al menú), está en `bind_java_util/walk.rs`. No sale en las listas públicas
  de la API; que cuente desde 1, como `ipairs`, es suposición nuestra.
- **Un fallo no tira la pantalla entera** (`pz-kahlua/src/forgive.rs`). En los menús y mientras se carga la partida, llamar a
  algo que no existe no devuelve nada y una función de Lua que falla devuelve el control a quien la llamó. Lo que va dentro
  de un `pcall` falla como siempre, y jugando también: ahí seguir a medias podría estropear la partida.
- **El registro dice por su nombre lo que falta**: cada función a la que Lua llama y no está
  (`Majestic Z: Lua llama a X, que no existe (Fichero.lua:línea)`) y, al llegar al menú, la lista de todo lo que usa el Lua
  instalado y el motor no tiene (`Majestic Z: falta (...)`, `lua_census.rs`). Es una lista para mirar, no de errores.
- **Si aun así el menú no se puede abrir, lo dice en pantalla**, con el error y la línea de Lua.

Las pruebas usan `tests/juego-falso`: clases propias compiladas con `javac` que imitan esas formas. **Con la 42.23 de verdad
no se ha comprobado aquí**, porque no tenemos sus ficheros. Lo que la 42.23 añade al juego en sí (por ejemplo, las
escaleras de mano) todavía no está.

## Entrar al mapa, el personaje y el sonido (versión 15)

El primer registro de una partida empezada con la 42.23 traía tres fallos:

- **Se cerraba al entrar al mapa** (`RefCell already borrowed`). Lua preguntaba por el mundo desde dentro de otra pregunta
  y la segunda lo pedía para escribir. Ahora `bind_world.rs` tiene `look_at_world` para leer, que se puede anidar, y
  `with_world` queda para cambiar cosas. Además, **un fallo del motor dentro de una función de Lua ya no cierra el
  juego**: `exec.rs` lo convierte en un error de esa llamada y el registro lo cuenta (`Majestic Z: fallo del motor en X`).
- **El personaje parpadeaba** en los menús: cada cambio de ropa o de pose tiraba el modelo y se quedaba sin dibujar hasta
  tener el nuevo. `ui_models.rs` guarda el que se ve hasta que el siguiente está listo.
- **No sonaba nada**: nadie avisaba de que los guiones de sonido ya estaban leídos, así que ningún nombre llevaba a un
  sonido (`sound.rs::scripts_loaded`). De paso, los volúmenes de las opciones llegan a cada canal y el registro dice
  cuántos sonidos nombran algo que los bancos instalados no traen.

Y lo que se añadió en la misma versión:

- **Animales vivos**: población del mapa, comportamiento, dibujo, correa, corral, gallinero, comedero y guardado
  (`pz-lua-api/src/live_animals`, `pz-engine/src/world_animals`). Los animales que no se ven, cuánto comen y cuánto
  crecen son aproximaciones nuestras.
- **Golpes a las cosas** (`pz-world-states/src/swing.rs`): puertas, ventanas, barricadas, lo construido y los árboles.
  Antes un hacha los atravesaba y talar no hacía nada. Cuántas ramas deja un árbol es aproximado.
- **Experiencia de combate y avisos de Lua**: `OnWeaponHitCharacter`, `OnWeaponHitXp`, `OnWeaponHitTree`, `OnZombieDead` y
  `OnCharacterDeath`. Los zombis no viven como objetos de Lua: `zombies_at_hand.rs` les presta uno mientras dura el aviso.
- **Una red de seguridad por fotograma** (`pz-engine/src/guard.rs`): jugando en ventana, si una parte falla (un zombi, los
  coches, el sonido, el dibujo), se corta esa parte, se apunta las tres primeras veces y el juego sigue. Quien estuviera
  prestado a otra lista vuelve a su sitio (`IsoWorld::call_back_lent`). Un dibujo que la gráfica no acepta pierde su
  fotograma en vez de cerrar el programa. En las pruebas y sin ventana todo se para al primer fallo, como siempre. Los
  fallos al cargar la partida o al guardar siguen siendo graves a propósito.
- **Más de 300 funciones de Lua que faltaban**, de objetos, casillas, personaje, cadáveres, sprites y vehículos. De cada una
  se sabe la forma por las listas públicas de la API; lo que hacen por dentro lo hemos escrito nosotros.

## El mapa, la cámara, el sonido y las cosas del mundo (versión 16)

Con la 15 se entraba al mapa, pero no se podía jugar. Lo que había detrás de cada queja:

- **Se cerraba al entrar en un mundo normal**: la población del mapa pedía el mundo mientras otro lo tenía (`population.rs`).
  También se cerraba al soltar un objeto con el mundo prestado y cuando un coche pasaba de un trozo del mapa a otro.
- **El mapa era un bosque**: el tutorial cargaba los mapas normales y rellenaba lo demás con terreno generado. Ahora carga
  los suyos (`doTutorial`). Los árboles salían de otoño en julio porque la partida no empezaba en la fecha de las opciones
  (`iso_world.rs::apply_start`).
- **Todo se movía al girar la cámara**: los modelos y los árboles se dibujaban alrededor del personaje y las casillas
  desde la cámara desplazada. Ahora salen del mismo sitio (`pz-iso-render`, `ModelCamera`), y las marcas de movimiento que
  usan DLSS y las imágenes generadas también.
- **Al personaje le faltaban trozos**: su dibujo se comparaba en profundidad con el de antes (`ui_model.rs` la limpia).
- **Andaba a saltos o no llegaba**: a quien sigue un camino, jugador o zombi, nadie le decía cuánto avanza su animación
  (`do_deferred_movement`), y varios estados del jugador no existían (`states/everyday.rs`: tropezar, saltar una valla,
  abrir una ventana, sentarse…).
- **Solo sonaba distorsión**: la mezcla se cortaba a tope de volumen. Ahora hay compresor, limitador y ecualizador
  (`pz-audio/src/dsp`, hechos por nosotros a partir de los parámetros públicos) y la mezcla va en su propio hilo con un
  colchón, para que un tirón del juego no la corte. El registro dice qué música suena (`music:`) y cada tanto cuántas
  voces hay y a qué volumen (`audio:`).
- **La pantalla de carga se quedaba quieta**: quitar los comentarios de un guion costaba el cuadrado de su tamaño, y
  `tileGeometry.txt` tiene 22 080. De 43 segundos a unos 10 desde que se abre el programa hasta estar en el mundo, con la
  barra y las frases moviéndose (`pz-script-parser`, `pz-gpu/src/loading.rs`, `IsoWorld::prepare_renderer`).

Y lo que antes no hacía nada:

- **Menús del mundo** (`world_menu_logic/`), clic izquierdo sobre puertas, ventanas, luces y cajas, y los menús de los
  objetos.
- **Fabricar** (`bind_craft_recipe_manager/`) y **construir**: la ventana, el cursor con la pieza transparente
  (`ghost_tiles.rs`), las piezas de varias casillas (`master_object.rs`) y los bancos de trabajo
  (`bind_loose_ends/benches.rs`).
- **Colocar, recoger, girar y desmontar muebles**: las cocinas, lavadoras, barbacoas y lámparas de pie se creaban sin
  dibujo ni cajón, y puertas, ventanas, neveras o fregaderos no se podían quitar (`bind_world_object/making.rs`,
  `floor_world/tile_hooks.rs`). Lo que llevan dentro va con ellos (`map_entity.rs`).
- **Los pozos y los dispensadores del mapa tienen agua**, y sus bancos de trabajo funcionan: al cargar cada trozo se les da
  lo que dice su guion. Los suelos y paredes, que solo dicen cómo se construyen, se saltan para no gastar memoria.
- **Los muebles que tapan al personaje se transparentan** (`obscuring` en `world_render.rs`), y el retrato de la ventana de
  información sale vestido (`bind_ui3d.rs`).
- **Un clic o una tecla más corta que un fotograma** ya no se pierde (`pz-input`): con pocos fps los botones no hacían caso.
- **Forrajear, el mapa con notas y calles** (las notas se guardan en `cuarentena_mapa.txt`, dentro de la partida),
  cargadores de batería, lámparas, barriles y generadores.
- **Más nombres de Lua**. A lo que sigue sin estar, `stand_ins.rs` contesta algo neutro y lo apunta una vez en el registro
  (`Majestic Z: Lua ha llamado a X.y, que aun no esta hecho`): esa lista dice qué falta por hacer.

## El sonido, la guía y los menús (versión 17)

El registro de la 16 en un equipo con el juego instalado explicaba casi todo con un solo fallo:

- **Sin sonidos, sin poder andar ni pulsar los menús, y corriendo a trompicones**: el hilo que mezcla se rompía al entrar
  al mundo (`studio.rs`: buscaba un sonido que acababa de terminar) y dejaba el candado del sonido inservible. Desde ahí,
  cada paso, cada clic y cada ventana que quería sonar fallaba, y con ella lo que estuviera haciendo. Ya no se rompe, y
  si algún día lo hace, el candado se recupera (`recover`), el hilo sigue y nadie más se entera.
- **La música sigue sus órdenes**: los eventos de FMOD mandan sobre otros (empezar, parar, cambiar un parámetro), saltan de
  un punto a otro de la canción al compás, esperan en un punto y eligen de una lista. Antes se ignoraba, y la música de
  la carga quedaba en silencio. El formato está en `crates/pz-audio/FORMAT.md`. Faltan los moduladores y las
  instantáneas de mezcla.
- **Cerrar la guía paraba el juego unos 20 segundos**: es el primer momento sin pausa, y ahí se abrían unos 11 000 archivos
  pequeños de animaciones, alguno 313 veces. En Windows, con el antivirus mirando cada uno, son segundos. Ahora se leen
  una vez, entre todos los núcleos, detrás de la pantalla de carga (`pz-anim/src/xml.rs::at_hand`,
  `world_update.rs::read_characters_ahead`). Las cabeceras del mapa y la ropa se leen igual, y los `.pack` se abren una
  vez.
- **Con DLSS, los programas de la gráfica se tiraban y se hacían otra vez al entrar al mundo.** Ahora se preparan en el
  menú con la nitidez y las marcas que van a tener (`pz-gpu/src/warm.rs`), y si falta uno, ese dibujo espera y el juego
  no.
- **El registro** pone los segundos delante de cada línea, dice qué fotogramas pasan de 200 ms y en qué se fueron
  (`a frame took`), y qué evento suena, por dónde va y con qué volumen (`audio:`).

## Los sonidos de la partida, los golpes y el zoom (versión 19)

El registro de la 18 decía que la música del menú seguía en el mundo, que no sonaba nada más, que no se podía empujar ni
golpear y que la rueda no movía la cámara.

- **La música.** Los bancos del juego llevan toda la música en un solo evento y eligen con el parámetro `MusicState`.
  Nadie lo cambiaba. Ahora sigue al juego: menú, carga y partida (`pz-sound`).
- **Los zombis** no tenían voz, ni pasos, ni golpes en las puertas. `pz-engine/src/zombie_sounds.rs` reparte 20 voces
  entre los más cercanos (12 en equipos de 4 hilos o menos), con preferencia para el que persigue a alguien, y como mucho
  12 pasos, 10 golpes y 12 ruidos más a la vez. Con 18 000 zombis cuesta lo mismo que con 50.
- **Las cosas del mundo** tampoco sonaban. `pz-engine/src/object_sounds.rs` hace lo que `ObjectAmbientEmitters`: neveras,
  farolas, letreros, máquinas, relojes, goteras, árboles, tiendas de campaña, y puertas y ventanas entre dentro y fuera. Se mira un trozo del mapa por
  fotograma y suenan como mucho 10 a la vez (6 con 4 hilos o menos).
- **Golpear y empujar.** Faltaban el arma de las manos vacías (`Base.BareHands`), el silbido del arma, el golpe en la
  cabeza o el cuerpo, el de las armaduras, y el tiempo que un zombi tarda en reponerse.
- **Pisar y rematar en el suelo.** El golpe empieza después de moverse, y en ese momento el motor no le enseñaba los
  zombis al jugador: con uno caído a los pies la animación era la del pisotón, pero el golpe se quedaba en un empujón al
  aire. Lo mismo con el bate. Lo vigila `a_player_stomps_on_who_is_on_the_floor` (`pz-engine/src/horde_tests.rs`).
- **Las puertas.** Un zombi que va hacia un ruido se paraba delante de una puerta cerrada, porque al chocar con ella no
  sabía adónde iba. Ahora la golpea, igual que el que persigue a alguien. Lo vigila
  `a_zombie_after_a_noise_hits_the_door_in_its_way`.
- **Los zombis que guarda Lua.** Un guion que se quedaba con un zombi de un fotograma para otro (el tutorial y muchos
  mods) lo encontraba muerto al siguiente. Ahora, al usarlo, vuelve a ser él (`pz-lua-api/src/zombies_at_hand.rs`).
- **Correr.** Las medias vueltas daban vuelta y media: al esqueleto de las personas le faltaban los huesos que giran el
  tronco y los que cambian de padre. Un paso dicho a la vez por dos animaciones mezcladas sonaba dos veces.
- **El zoom** iba a su destino de golpe o no iba. Ahora la rueda pide un nivel y la cámara llega en una quinta de segundo.
- **Mezclar cuesta la mitad.** Lo que nadie oye, por lejos o a volumen cero, no se mezcla, y los filtros llevan los dos
  oídos y varias bandas a la vez: 40 sonidos con sus cuatro capas, de 4,5 a 2,3 ms por bloque de 21 ms.
- **OpenGL 4.0** (Intel HD 2500 y 4000 en Windows). El mundo salía casi negro, porque allí las texturas
  comprimidas se quedaban vacías (`pz-gpu/src/old_gl.rs`). Y preguntar a la gráfica cuánto tardó paraba al procesador hasta que terminaba, en cada fotograma; ahora
  se le pregunta cuatro fotogramas después (`pz-gpu/src/dynamic.rs`).

## Lo que contaron jugando la 27 (versión 28)

- **Dormir.** Tres fallos distintos. Quien llegaba por los pies de la cama se quedaba de pie dentro del colchón: la animación
  que trae el juego para eso no existe. Ahora va a un lado, y solo si los dos están tapados se sienta en los pies y se echa
  hacia atrás. Empezaba a acostarse sin haberse girado y acababa atravesado: ahora gira antes. Y la pantalla no se ponía en
  negro porque el fundido de cada jugador se contaba pero no se dibujaba (`pz-ui/src/manager.rs`, `darken_player`). Despierte
  por lo que despierte, la imagen vuelve (`sleepers_see_again`).
- **Llenar.** Solo salían los recipientes cuyo guion dice que guardan agua: dos de los trece que se probaron. Ahora, como en
  el original, todo lo que tiene sitio para ese líquido, con «Fill One» y «Fill All» por tipo (`world_menu_logic/objects.rs`,
  `fill`), y verter lo que se lleva en cualquier recipiente del mundo (`pour_into`). El menú de los surtidores de gasolina fallaba por pasarle otra cosa.
- **Romper un cristal del coche.** Solo se rompía ese, pero los daños que el coche ya tenía no se dibujaban hasta el primer
  golpe y aparecían todos juntos. Ahora se ven desde el principio.
- **Piezas de las armas.** `canAttach` no miraba en qué armas va cada pieza. `getMountOn` y `setMountOn`, que usa Hardpoint.
- **Tirón cada diez minutos del juego.** Los cultivos de todo el mapa se ponían al día en un fotograma (8 a 21 ms). Van en
  trozos de un milisegundo (`pz-engine/src/crops.txt`).
- **Sonidos pedidos en cada fotograma.** El juego deja sonar a la vez dos motores y cuatro techos con lluvia, los más cercanos;
  los demás coches volvían a pedirlo en cada fotograma (hasta 3.000 veces en 30 segundos). Ahora esperan entre una vez y otra
  (`world_vehicles/sounds.rs`).
- **Launcher.** Cada mod sale con su imagen de Steam, que se baja al abrir la página y se guarda (`mods/imagenes.rs`). Entran
  «Brita’s Weapon Pack [B42]» y «Hardpoint». Fuera «Solicitar», y con él el flujo que escribía las peticiones aquí.

## Lo que contaron jugando la 26 (versión 27)

- **Lavar.** El menú de los fregaderos solo ofrecía ropa, bolsos y armas: las vendas y los trapos sucios no salían, ni
  «todas las vendas». Ahora salen los cuatro grupos, cada cosa suelta, y el jabón y el agua que piden
  (`world_menu_logic/objects.rs`, `wash`). Comprobado en el juego: dos vendas y un trapo sucios acaban limpios.
- **Dormir.** El original deja al personaje de pie y funde a negro, aunque trae las animaciones de acostarse. Ahora se mete
  en la cama por el lado más cercano, se tumba en medio de su lado y a la altura del colchón, y entonces duerme; en un sofá
  se sienta, y sin nada se sienta en el suelo. Al despertar se levanta por donde entró. Con zombis cerca, en un coche o si no
  hay camino, como el original. Está en `pz-engine/src/lies_down.txt`; la altura es `bed_height` y solo cuenta al dibujar.
- **El cuerpo parado al llevar en la mano lo que también cuelga de la espalda.** El motor tomaba el objeto dos veces, fallaba
  en cada fotograma («get item ModData» en el registro) y el personaje no se ponía al día. Arreglado en `world_models.rs`.
- **Grupos abiertos del inventario.** Faltaba `getMeltingTime` y la lista se dejaba de dibujar a medias.
- **Tirones al correr.** Los muebles de los trozos pegados al jugador se llenaban todos en un fotograma (92 ms en el
  registro): ahora 5 ms por fotograma, los primeros. Leer el mapa muy atrasado no tenía límite (80 ms): ahora 10 ms.
- **El tirón del reloj.** Lo que el propio juego hace cada minuto, cada diez y cada hora caía en un fotograma (hasta 22 ms).
  Va repartido, una función por fotograma, como ya iban las de los mods.
  Lo que pase de 8 ms él solo (una de esas funciones, los muebles de una casilla, un trozo del mapa) sale en el registro
  como «un tirón: …».

## Lo que contaron jugando la 25 (versión 26)

- **El capó no enseñaba el estado del coche.** La ventana de mecánica busca el
  coche entre las cosas que se mueven de la casilla (`getMovingObjects`), y ahí
  no estaban los coches.
- **Coches con la carrocería de otro.** A partir de la segunda partida sin
  cerrar el programa, los modelos de coches volvían a numerarse desde el
  principio y la tarjeta tenía guardados los de la partida anterior. Ahora cada
  modelo lleva un número que no se repite (`pz-vehicle-render`, `NEXT_MESH`).
  La máscara de los coches ya no se comprime: necesita los colores exactos.
- **Hojas enteras encima de los coches y árboles negros.** Con DLSS, FSR o TAA,
  la marca de lo que se mueve borraba la del círculo donde los árboles se ven a
  través. Y un árbol cuya casilla no ha visto nadie toma la luz de las de al
  lado en vez de dibujarse negro.
- **Tirones al conducir rápido.** Dentro del fotograma se hacían de golpe:
  leer y descomprimir la imagen de biomas de cada zona nueva (ahora la lee otro
  hilo antes de llegar); reabrir los archivos del mapa en el borde de una zona
  (quedan abiertos los cuatro últimos); generar los cuatro trozos de un bloque
  (ahora uno por fotograma); y escribir en el disco las regiones y los zombis
  del mapa, a los que el juego esperaba (los escribe el hilo de los guardados).
- El registro dice por separado lo que cuesta cada parte de cargar el mapa, del
  reloj y de guardar la partida. `PZ_HEADLESS_DRAW=n` dibuja uno de cada n
  fotogramas en las pruebas sin ventana.
- La versión se llama como el número de la publicación. Si alguna tiene que
  llamarse de otra forma (26.5), se escribe en `launcher/VERSION`; el número
  que compara el launcher sigue siendo el de la publicación.

## Lo que contaron jugando la 24 (versión 25)

- **El sonido se callaba un segundo entero.** Hay grabaciones con menos audio del que dicen: leer más allá tiraba el hilo de la
  mezcla y con él todo lo que sonaba, hasta que otro lo volvía a levantar (`pz-audio/src/voice.rs`). Además, los sonidos largos (motor, ambiente,
  música) esperaban en fila a que se descomprimieran los demás: ahora van por trozos, en hilos con prioridad y lo urgente primero.
- **El coche sonaba siempre igual.** Cada grabación del motor corre más o menos deprisa según las revoluciones; ese dato se leía del
  banco y no se usaba. Y al frenar vuelven a chirriar las ruedas.
- **El mapa del mundo** enseñaba los nombres de lo que nadie ha pisado, porque iban por encima de lo que lo tapa. Y al abrirlo se leía
  entero: ahora se lee por detrás al entrar en la partida (`pz-worldmap/src/ahead.rs`).
- **De lejos, menos fotogramas en un equipo modesto.** Con cada paso cambia la luz de muchas casillas, y todos los trozos de suelo que
  la tienen se volvían a grabar en el mismo fotograma. Ahora se reparten en tres, los cercanos primero, y lo que cambia de golpe en
  todas partes (un rayo) sigue siendo al instante (`ChunkCache::sort_out`). Cuando de cada dos puntos solo se ve uno, se graban con la
  mitad de ancho y de alto. Ojo: ahí la profundidad de un borde se toma solo de los puntos que la tienen (`map_depth`), o se abren
  líneas entre los trozos.
- **La gráfica de hace diez años, en los menús y al llegar texturas.** Su controlador dice que sabe escribir en la memoria de la tarjeta sin
  parar, pero cada vez hay que pedirle el turno: 74 veces por fotograma. Por debajo de OpenGL 4.4 se escribe desde la memoria del
  procesador (`third_party/wgpu-hal/src/gles/adapter.rs`), y son 3.
- **El pasto parpadeaba con «PC modesto».** Con el mundo a menos tamaño, cada paso movía el suelo una fracción de punto. Ahora se mueve de
  punto en punto y la fracción se pone al ampliar la imagen (`off_grid`). La resolución automática decide cada medio segundo y no cada
  treinta fotogramas, que en una pantalla de 240 Hz era cuatro veces más a menudo.
- **Lo que llega tarde no para el juego.** Mientras se juega, lo que aún no tiene su imagen o su modelo se deja de dibujar hasta que
  llega, y las imágenes se suben a la tarjeta unas pocas por fotograma. Las imágenes sueltas de los mods se preparan de antemano.
- **El zombi de más.** Un golpe de frente contaba como por la espalda desde el segundo, y el zombi cambiaba de reacción a medias; también
  sumaba probabilidad de crítico. Se miraba hacia dónde mira el jugador y no el zombi.
- **Las cintas, los discos y los casetes** daban un error al ponerles el ratón encima: faltaba saber si el personaje ya los conoce
  enteros (`hasBeenSeen`, `hasBeenHeard`).

Lo que cuesta, en ms, compilado para probar, en 4 hilos de un Xeon a 2,1 GHz:

| | 24 | 25 |
|---|---|---|
| Conducir con los 63 mods, el fotograma más largo | 213 | 29 |
| Abrir el mapa del mundo | 1.190 | 18 |
| Correr con el zoom al 175 %, el fotograma más largo | 40 | 18 |
| Veces que se le pide el turno a una gráfica de OpenGL 4.0 en el menú, por fotograma | 73 | 3 |

## Lo que contaron jugando la 23 (versión 24)

- **La página «Servidor» del launcher, a trompicones.** Para saber si se puede jugar comprobaba que el motor es el suyo, y para eso
  lo leía entero (más de cien megas) y calculaba su huella con cada repaso de la ventana: 100 a 155 ms aquí por cada movimiento del
  ratón. Ahora la huella se recuerda mientras el archivo no cambie (`motor.rs`, `huella_de`) y se calcula aparte al abrir. Además,
  los mods se miran en otro hilo, del registro se dibujan las últimas 150 líneas, y abrir un mundo va por detrás de lo demás.
  Ojo al medir: con `CUARENTENA_MOTOR_RUTA` no se comprueba la huella, y esto no se ve.
- **Los asientos del coche** no salían: faltaba el `Vector3f` que pide la ventana para saber dónde va cada uno.
- **El menú de acciones y el del coche** iban a 30 por segundo como toda la interfaz. Lo que está bajo el ratón, o se mueve solo, va
  en cada fotograma, y lo que cuesta y nadie toca espera (`pz-ui/src/turns.rs`).
- **Los mods.** Cada llamada de un mod al motor buscaba la función por su nombre: ahora se recuerda (`pz-kahlua/src/methods.rs`).
  Pedir los objetos de una casilla ya no apunta cada uno para limpiar la memoria, solo los que se quedan. Y a los nombres que faltaban
  se les ha puesto su función: uno de ellos fallaba miles de veces por partida.
- **El dibujo de cada fotograma se escribe en su propio hilo** (`pz-gpu/src/apart.rs`): el juego deja la lista y sigue. Con reescalado
  y generación de fotogramas eran 2,5 ms por fotograma del hilo del juego.
- **El sonido se callaba medio segundo.** La biblioteca pide prioridad para el hilo que alimenta los altavoces, pero en Windows le da
  el número del hilo y no su asa, y Windows no hace caso. Ahora la pide el propio hilo (`pz_jobs::raise_priority`), y el registro dice
  si alguna vez llegó tarde. **No se ha podido comprobar en un Windows de verdad.**
- **Con qué se dibuja** (`--graphics auto|vulkan|dx12|opengl`, `graphics` en `majestic.ini`, `pz-gpu/src/api.rs`). El launcher enseña
  solo lo que el equipo tiene. En automático: Vulkan, si no DirectX 12, si no OpenGL. DLSS solo va con Vulkan; FSR y la generación de
  fotogramas, con Vulkan y DirectX 12.
- **Muebles que se traspasan.** Es del original: una mesa o un sofá pegado a una ventana o a una valla baja deja pasar, o no se
  llegaría a la ventana (`IsoGridSquare.isAdjacentToWindow`). Empujando contra 280 muebles de tres casas, de frente y en diagonal,
  todos los demás frenan.
- **La memoria crecía al recorrer el mapa**, tanto en el juego como en el servidor. Un objeto apunta a su casilla y la casilla a sus
  objetos, así que al salir del mapa se sujetaban entre ellos y no se iban nunca: el original se lo deja al recolector de Java, que
  para el juego para buscarlos. Aquí cada casilla se deshace ella sola una vez guardada, unas pocas en cada fotograma
  (`pz-engine/src/left_behind.rs`). Las que tienen contenedores o cosas en el suelo, que también se sujetan entre sí, se miran por
  grupos (`pz_kahlua::gc::collect_among`), y la que un mod tiene en la mano se queda entera y se vuelve a mirar más tarde.
  Un contenedor abierto guarda su mueble tal cual y no dentro de un valor de Lua (`OfObject`), que el recolector no ve por dentro.
- **Otras tres cosas que no se iban nunca**, y que en un servidor encendido todo el día se notan: las copias que se hacen de lo
  que hay en los contenedores para guardarlo (una mochila y su interior se sujetan entre ellos; `pz-inventory/src/made.rs` los
  repasa todos poco a poco), la lista de textos que cada animal pedía en cada vuelta y nadie recogía, y los personajes de los
  animales y de los jugadores que se van (`pz-lua-api/src/gone_characters.rs`).
- **Salir al menú dejaba la partida entera en la memoria.** El recolector no veía dentro de una ventana (`pz-ui/src/element.rs`), los
  eventos del Lua viejo se sujetaban entre sí (`LuaManager::retire`), y las láminas de profundidad de cada mundo no se devolvían. Con
  todos los mods eran unos 300 MB por cada partida a la que se entraba sin cerrar el juego; ahora son unos 13 (medido sin mods).
- **La segunda partida usaba los coches de la primera.** La lista de funciones de los coches no se vaciaba al cambiar de partida, como
  hace el original: con otros mods u otros ajustes, los coches seguían con lo de antes (`pz-vehicles/src/lua.rs`).

Lo que cuesta, en ms por fotograma en 4 hilos de un Xeon a 2,1 GHz, compilado para probar, con los 63 mods y lo que necesitan:

| | 23 | 24 |
|---|---|---|
| 1920×1080, reescalado y dos imágenes por fotograma | 9,3 | 6,6 |
| Lo mismo, el fotograma más largo | 16 | 12 |
| Abrir la ventana de los asientos, el fotograma más largo | 147 | 17 |

La memoria, ida y vuelta en coche por el mismo tramo de 400 casillas con todos los mods, sin contar la de la gráfica:

| | 1 min | 5 min |
|---|---|---|
| Antes | 1,8 GB | sube unos 140 MB por minuto |
| 24 | 1,8 GB | 1,8 GB |

Y la del servidor con todos los mods y un invitado que no para de viajar (en Linux, sin las páginas de 2 MB, que ahí hacen que
parezca que sube; Windows no las usa):

| | 1 min | 4 min | 7 min | 9 min |
|---|---|---|---|---|
| Al empezar a mirarlo | | sube unos 25 MB por minuto | | |
| 24 | 740 MB | 758 MB | 762 MB | 767 MB |

## Lo que contaron jugando la 22 (versión 23)

- **Romper la ventana de un coche** fallaba a la mitad: sin el cristal, el coche recalcula sus ruedas mirando el suelo, y el mapa
  estaba prestado a quien daba el golpe. El fallo se recogía y la partida seguía, pero sin el sonido. Ahora ese cálculo espera
  (`VehicleWorld::free`, `bullet_stats_later`). Suena el cristal del coche, no el de una casa, y los zombis cercanos lo oyen.
- **Entrar por la ventana rota**: quien no tiene la llave abre la puerta desde fuera si su ventana está rota, abierta o quitada
  (`bind_vehicles/seats.rs`, `can`).
- **Coger lo que lleva un zombi muerto**: a un cuerpo se le preguntaba si deja sacar sus cosas y contestaba la respuesta de
  relleno, que es «no» (`stand_ins.rs`, `answers_for_who_moves`). Lo que contesta igual cualquier objeto lo contesta un cuerpo.
- **El recuadro verde** del suelo junto a la puerta, el capó o el depósito que se tiene a mano (`BaseVehicle::useable_area`,
  `world_extras.rs`).

## El juego entero y con amigos (versión 21)

Lo que falló en la 19, y qué era:

- **OpenGL 4.0, otra vez** (Intel HD 2500 y 4000): agujeros por todo el mundo y personas invisibles donde el controlador
  trae sombreadores de cómputo como extensión (`third_party/wgpu-hal`). Las 101 pruebas de dibujo que hay sin DLSS pasan
  por ese camino en Linux; falta verlo en una Intel de verdad.
- **No se hacía de noche** si no pasaba nada más (una lámpara, una puerta, un trozo de mapa nuevo): la luz del cielo
  cambiaba, pero nadie mandaba recalcular la del suelo. Ahora cada cambio del cielo lo pide, como en el original
  (`pz-world-render/src/lighting.rs`). Anochecer cuesta lo mismo que antes: 4,3 ms de media y 10 el fotograma más largo.
- Los árboles que tapan al jugador no se veían a través: en un bosque, con el cono de visión, no se veía ni al personaje.
  Ahora hacen lo del original: se desvanecen en un óvalo alrededor del jugador (y del cursor al apuntar) dejando el
  contorno de las hojas, y los muy grandes ceden enteros, tronco aparte, junto a una casa, al apuntar o delante del coche.
  Se mueven al pasar por ellos y, con la opción «doWindSpriteEffects» del menú, con el viento (solo los árboles: los
  arbustos y la hierba van en la textura del trozo de mapa, y los pegados a una casa se mueven también).
- **El sonido salía roto.** Los sonidos de cuatro y seis canales se leían como si fueran de dos, y la suma de muchos pasaba
  del máximo y se recortaba. Ahora se pliegan bien a dos y un limitador que mira 5 ms por delante la contiene.
- **Velocidades.** El personaje y los zombis andan, corren y esprintan lo mismo que en el juego original, también los
  zombis lejanos, que dan menos pasos pero más largos.
- **El HUD desaparecía y los clics no llegaban.** Un fallo de una función de Lua dejaba la interfaz a medias. Ahora cada
  fallo se queda en la parte del fotograma donde ocurre (`crate::guard`).
- **Casas que se veían mal al cargar**, el clic derecho del inventario que movía la cámara, la niebla a cuadros y los
  iconos de muebles y botellas.
- **Las granjas del mapa estaban vacías.** Al ver una casilla se daban por visitadas todas las zonas de ese punto, y la
  granja o la historia que hubiera debajo ya no se llenaba. Ahora se marca una sola, como en el original.
- **Los letreros de neón, las farolas, las lámparas y las máquinas encendidas no brillaban**, y los relojes de pared no
  tenían agujas. Ahora lo encendido se ve a plena luz mientras hay corriente (`pz-iso-render/src/lit.rs`,
  `pz-engine/src/world_lit.rs`), y los relojes dan la hora.
- La sábana colgada en una puerta con cristal no se dibujaba, y la silueta de lo que se construye o se gira salía
  desplazada (`door_sheet.rs`, `markers.rs`).
- **El fuego estaba a medio conectar.** Lo que prende el juego (hogueras, la cocina, bombas, trampas, generadores) no
  avanzaba ni se propagaba, las llamas no se dibujaban y nadie se quemaba al pisarlas. Ahora hay una sola lista de fuegos
  (`pz-world/src/fire/manager.rs`): se propagan, queman muebles, paredes, cadáveres y a quien los pisa, y se apagan; las
  hogueras alumbran y calientan. Un turno de quien no arde ni está sobre un fuego no cuesta nada
  (`fire::character::turn`). A un invitado los fuegos le llegan de quien hospeda.
- **Dejar algo en el suelo de una granja daba error**, y si ardía un gallinero se perdían sus gallinas y sus huevos. Lo
  del suelo se apunta en la zona (`pz-lua-api/src/live_animals/farm.rs`) y deja de contar cuando alguien lo recoge.
- **La vista** es la del juego: el cono, y los personajes que aparecen y se van poco a poco.

Lo que faltaba del juego y ya está: el botín con sus reglas, las cosas que cambian solas (comida, calor, secado),
los líquidos, las trampas y las bombas, los cadáveres que se arrastran y se guardan, los maniquíes vestidos, los animales
vivos con sus granjas, los secaderos y el cuero, la pesca con sus bancos, las escaleras de mano, forzar puertas, los
choques de los coches, los golpes y tiros a coches, puertas, ventanas y árboles, y las historias al azar de casas,
carreteras y claros. También los despertadores que suenan y despiertan, las vallas altas que una multitud dobla y acaba
tumbando, las zonas de bosque donde se busca comida y las sendas por las que pasan los animales salvajes
(`pz-worldgen/src/zone_generator.rs`), que ahora se ponen antes de repartirlos y por eso los hay; los parches de la ropa
que protegen y la ropa que se ensucia de verdad y se lava, a mano o en la lavadora; el remolque de ganado; los zombis que
no se pisan y van en grupos; subir, bajar y cambiarse de
asiento con sus gestos y la tecla E, y mirar, apuntar y disparar desde el coche; los zooms de 25 % y 250 %; y las heridas
que deja cada arma en el cuerpo.

Tras morir se puede seguir en el mismo mundo con otro personaje, y al cambiar de mods, de idioma o de tamaño de letra el
programa se cierra y se vuelve a abrir solo donde estaba.

**Los mods** ponen también sus baldosas y muebles (`tiledef`), modelos, animaciones, mapas y habilidades (`perks.txt`):
lo que trae el último mod ocupa el sitio de lo que traen el juego y los anteriores. Lo que no se mezcla son los
`actiongroups`: el original tampoco lo hace, lee los de una sola carpeta. De cada mod se leen además sus opciones de partida
(`sandbox-options.txt`, en `pz-sandbox/src/custom.rs`) y sus etiquetas, rasgos, profesiones y partes del cuerpo
(`registries.lua`, en `pz-lua-api/src/mod_registries.rs`).

- **Los coches del Workshop** traen su propio programa de dibujo para la tarjeta. No se usa: `VehicleShader::of_mod`
  (`pz-render/src/model.rs`) mira qué hace y elige uno de los nuestros, que pone óxido, golpes, sangre, faros y reflejos.
  Cada pieza se mueve con los huesos de su malla, y un movimiento solo toca los huesos que dice el guion del modelo: sin
  eso las puertas salían abiertas y los cristales fuera del coche.
- **Un modelo con sus movimientos dentro** (`animationsMesh` con `keepMeshAnimations`, los perros y gatos) usa esos y no los
  de la carpeta de animaciones (`MeshAnims`, en `pz-engine/src/ui_models.rs`).
- **La nieve sobre la ropa y los coches** («Immersive Snow») también trae programas suyos, y también la ponen los nuestros
  (`snow`, en el mismo archivo).
- **Los activados antes de la primera partida se conservan.** El original vacía `mods/default.txt` la primera vez que se abre
  en una carpeta de partidas nueva, y lo apunta en `mods/reset-mods-42_00.txt`. El launcher deja ya puesto ese archivo.
- **Lo que un mod hace mal no estropea la partida:** un objeto sin dibujo cae al suelo con un interrogante, y con más de 127
  prendas puestas la partida se guarda igual (el original perdía el guardado). Si llama a algo del original que aquí no está,
  el registro lo dice una vez, con su nombre: `Lua ha llamado a …, que aun no esta hecho`.

**Lo que cuelga del cuerpo** (el rifle a la espalda, el martillo al cinturón, las alforjas de un animal) se dibuja en el
sitio que dice el modelo de ese cuerpo, también en el retrato y en los cadáveres.

**Compilación.** El motor se compila para `x86-64-v2` (SSE4.2 y POPCNT), que Windows 11 ya exige y el i5-3470 tiene.

**Jugar con amigos** (hasta cuatro) está en [MULTIJUGADOR.md](MULTIJUGADOR.md).

### Lo que no es exactamente como el original

Se sabe y se ha dejado así:

- Un zombi lejano que da un paso largo suena una vez. Cuando el equipo no da abasto, los más lejanos dejan de dibujarse,
  como hace el original, y nunca los que están a menos de 8 casillas.
- La comida se mira una vez por minuto del juego. Los cadáveres se repasan una vez por minuto. El sitio de los
  peces se recalcula una vez por minuto o cuando cambia el mapa.
- Las historias se cuentan de una en una, una parte por fotograma, y las casas quemadas se queman poco a poco mientras
  están lejos. Un coche de una historia que no cabe se queda fuera.
- Los edificios sin luz se oscurecen un fotograma después de abrirse a la vista.
- Lo que brilla y los relojes se repasan por turnos: unas ocho veces por segundo en pantalla, menos fuera de ella. Un
  surtidor vacío sigue iluminado mientras haya corriente.
- Entre más de mil zombis, los animales se guían por dónde estaba cada uno hace unos cuatro fotogramas, y los cuentan dos
  veces por segundo.
- Una casa que deja de verse se apaga de golpe, sin el fundido del original.
- El jukebox y la luz de una cocina usan dibujos cercanos a los suyos.
- Una explosión no mueve los cuerpos con física. Un objeto lanzado rebota en lo que cierra el paso y en lo macizo.
- La suciedad y la salud de un gallinero cambian lo que cabe esperar por hora, sin azar.
- La sangre de una pared guarda las últimas 32 manchas.
- Las zonas de bosque se hacen para una celda entera (256 casillas) al acercarse a ella.
- El sonido de un despertador sale de la casilla donde está, no de la mano que lo lleva.
- Un zombi, un cadáver o un objeto cuyo modelo no se había leído aparece unos fotogramas después, mientras se lee.
- Los grupos de zombis se repasan por partes, una vuelta por segundo, y dan como mucho 30 órdenes por segundo. Los
  empujones entre personajes solo se calculan a menos de 60 casillas de un jugador.
- Una partida guardada antes de la 21 no recibe animales salvajes en las celdas que ya se habían visitado.
- Las mecánicas del original que solo corren con su modo de depuración no están.
- `GameTime.getHoursSurvived` siempre responde 0.
- Los guardados de versiones hasta la 19 se abren; las piezas de los coches que guardaron se hacen de nuevo.

### Probarlo sin el juego

El servidor dedicado oficial de Project Zomboid se baja gratis y trae los mapas, los guiones y el Lua, pero no el arte ni
el sonido. Con él en `local/` (que git no mira), `tools/arte_de_prueba.py` inventa el arte que falta: cuadros de color con
el tamaño correcto. No es bonito, pero se juega entero.

- `pz-client --headless-frames N --png x.png --new-game a1 --game-mode Apocalypse` juega sin ventana. `PZ_HEADLESS_MS` es
  lo que dura cada fotograma, `PZ_HEADLESS_LUA` un guion que hace de jugador, `PZ_HEADLESS_INPUT` teclas y ratón, y
  `PZ_HEADLESS_TRACE` apunta la posición. `PZ_HEADLESS_UPSCALE` y `PZ_HEADLESS_IMAGES` dibujan como con DLSS y con imágenes
  generadas.
- `PZ_HEADLESS_PIPELINES=<archivo>` apunta qué piezas de la gráfica usa la partida. Las que no estén en
  `crates/pz-gpu/src/usual_pipelines.txt` se construyen la primera vez que se ven, y eso es un tirón: se añaden ahí (menos
  las que acaban en `0`, que son de la ventana).
- `PZ_HEADLESS_TIMES=60` cuenta desde el fotograma 60 lo que tarda cada parte y lo escribe al final (`frame parts:`). La
  ventana de verdad lo apunta siempre al cerrar: en `registros\ultimo.log` se ve qué le cuesta a cada equipo.
- Con `Xvfb` y `xdotool` se prueba la ventana de verdad, desde el menú hasta el mundo.
- El sonido real no se puede oír así: faltan los bancos. Sus reglas se prueban con bancos inventados (`pz-audio`).
  `PZ_SOUND_TRACE=archivo.txt` escribe qué sonaría: qué evento empieza, a qué distancia, con qué parámetros y cuándo para
  (`pz-sound/src/trace_backend.rs`).
  `PZ_SOUND_WAV=archivo.wav` graba lo que suena de verdad: lleva sonidos del juego, así que no se sube a ningún sitio.
- `PZ_NET_TRACE=1` escribe lo que cruza entre dos copias que juegan juntas. Con `--host` en una y `--join 127.0.0.1` en la
  otra, cada una con su `--cache-dir`, se prueba el multijugador en un solo equipo.
- Para mirar el camino de OpenGL 4.0 (el de la Intel HD 2500) en Linux: `VK_ICD_FILENAMES=/nada.json`,
  `VK_DRIVER_FILES=/nada.json`, `MESA_GL_VERSION_OVERRIDE=4.0` y `MESA_GLSL_VERSION_OVERRIDE=400`.
- En `PZ_HEADLESS_INPUT`, cada línea es un fotograma y una acción: `40 mouse 640 100`, `60 button 1 down`, `90 57 down`
  (una tecla por su número), `208 wheel -1` o `300 png x.png`.

## La carga (versión 21)

De cero a dentro de una partida nueva, aquí, con 4 hilos de un Xeon a 2,1 GHz y sin ventana:

| | Antes | Primera vez | Con la carga rápida hecha |
|---|---|---|---|
| Sin mods | 9,1 s | 6,4 s | 3,7 s |
| Con los 63 mods | 34,4 s | 9,2 s | 6,8 s |

Preparar la carga rápida con los 63 mods tarda 10 s. Imitando un Windows con antivirus, donde abrir cada archivo cuesta 4 ms
y cada pregunta 0,1: 7,1 s sin mods (antes, de 16 a 19) y 12,0 s con los 63; con los 63 y sin carga rápida, 45 s. Jugando, los
63 a la vez añaden unos 2 ms de procesador por fotograma, y lo que cueste dibujar las ventanas que tengan abiertas.
Cómo se consigue:

- **Lo que se saca de cada archivo se guarda** de una vez para otra en `arranque/juntos.*`, al lado de las partidas
  (`pz-jobs/src/kept.rs`: `made`/`keep_made`, con el tamaño y la fecha del original): el Lua ya compilado
  (`pz-kahlua/src/pack.rs`), el índice de los paquetes de texturas (`pz-fs/src/pack.rs`) y las láminas de profundidad sin
  comprimir (`pz-render/src/tile_depth/texture.rs`). Al cambiar una de esas formas hay que cambiarle el nombre (`FORM`).
- **Lo que se va a pedir se adelanta** en los hilos que no tienen nada que hacer (`pz-jobs/src/ahead.rs`): quien lo pide
  encuentra el resultado, o espera a que acabe, y si nadie lo empezó lo hace él. Lo que toca el azar o el orden de los mods
  se junta después, en su orden: con la misma semilla sale el mismo mundo.
- **Cada carpeta se mira una vez** (`pz_fs::entries`, `is_file`, `media_files`): un arranque con los 63 mods hacía 62.000
  preguntas al disco, y en Windows el antivirus mira cada una.
- **La carga rápida incluye los mods** encendidos (`pz-client/src/prepare.rs`): hace un arranque y una partida que nadie ve,
  con las listas y las opciones del jugador. Si se corta a medias, lo hecho hasta ahí sirve.

Para medirlo: `PZ_HEADLESS_TRACE=1` pone los pasos, y `PZ_HEADLESS_EVENTS=15` dice qué función de Lua, del juego o de un mod,
tarda más de esos milisegundos en un aviso.

### Jugar con muchos mods

- **Una lista del juego no se copia para mirar un dato** (`JavaList::with_peek` en `pz-lua-api/src/bind_java_util.rs`): los
  objetos de un inventario, los zombis (`zombies_at_hand::whole_list`), la ropa de un zombi y lo que se ve en un cuerpo.
- **Un zombi se encuentra por su número** (`zombies_at_hand::by_id`) sin recorrer la horda, y lo puesto, dentro de la mochila
  (`CharacterItems::item`), sin recorrerla.
- **Los modelos de un coche se leen en otros hilos** (`MediaVehicleModels::ready`): se ve cuando están, como en el original, y
  el juego no se para. Antes cada coche nuevo eran 0,2 s de tirón. Al abrir un mundo sí se les espera.
- **Lo que un mod cambia en el aspecto de alguien se ve** (`zombie_clothes::changed`): la nieve, las heridas, el vello. Antes
  cambiaba una copia.

Lo que cuestan los 63 juntos está en [CONTINUAR-V22.md](CONTINUAR-V22.md).

## El launcher

Vive en `launcher/`, con su propio `Cargo.toml`, y usa GPUI. No comparte código con el motor: lo arranca como otro
programa con sus opciones (`pz-client --help`). Solo comparte un archivo, el de los ajustes (`majestic/settings.rs`).

- `steam.rs` busca el juego; `partidas.rs`, las partidas; `ajustes.rs`, los perfiles y los argumentos.
- `motor.rs` busca el motor: al lado del launcher, como viene en el `.zip`, o en `%LOCALAPPDATA%\MajesticZ\motor`. Solo
  arranca el que tenga la huella (SHA-256) del que se compiló con él. Lo que dice queda en `registros\ultimo.log`.
- `novedades.rs` mira `version.json` en la Release `majestic-z`, baja el `.zip` nuevo, lo comprueba con su SHA-256 y cambia
  el launcher y el motor. Si al launcher le falta su motor, ofrece bajarlo igual. Solo funciona con el repositorio público:
  GitHub no deja bajar de una Release privada sin cuenta.
- `ventana.rs` es la ventana: `ventana/marco.rs` (menú de la izquierda y barra de arriba), `inicio.rs`, `mods.rs` y `ajustes.rs`.
  Los colores, las letras y los botones están en `estilo.rs`. La distribución es la del launcher Majestic de Minecraft, que es
  del mismo dueño: se miró cómo es y se escribió aquí de nuevo, sin copiar su código (es LGPL).
- `precarga.rs` arranca el motor con `--prepare`, sin ventana y cediendo el paso, y recuerda para qué motor, qué juego y qué
  mods se hizo. Pasa solo al abrir el launcher si algo de eso ha cambiado, salvo que se apague en los ajustes. Jugar la corta.
- «Partidas» no hace mundos por su cuenta: arranca el motor con `--choose-mode`, y `chosen_mode.rs` pulsa en el menú del juego
  los mismos botones que el jugador. Los dibujos de los modos y el logo de Project Zomboid se leen de la copia del juego.
- `--max-fps monitor`, lo normal, dibuja lo que enseña el monitor: con generación, la mitad y el resto se calcula, nunca menos
  de 60 (`for_monitor`, en `game_window.rs`).
- Los textos dicen qué gana el jugador, sin jerga ni cifras que caduquen: lo pidió el dueño.
- El logo, el nombre, el icono y el fondo se dibujan con `launcher/herramientas/marca.py` y `fondo.py`; no son del juego.

- **La consola de mods** (`consumo.rs`, `ventana/consumo.rs`): en «Consola» y en el registro de un servidor. Con `--tell-mods` el
  motor cuenta cada 5 segundos los milisegundos, el peor, los tirones y el estado de cada mod (`pz-engine/src/guard/mods.rs`), en
  líneas `@mod` que no van al registro. Se mide mirando cada 2 ms de qué mod es lo que corre (`pz-kahlua/src/profile.rs`): vale
  para comparar mods entre sí, no para contar microsegundos.
- **«Servidor»** (`servidor.rs`, `ventana/servidor/`): crea la partida, la enciende con el mismo motor sin ventana y la lleva
  desde ahí. Se apaga con «Apagar» o al cerrar el launcher, que pregunta antes (`ventana/cierre.rs`). Cómo funciona por dentro,
  en [SERVIDOR.md](SERVIDOR.md).

Para probarlo sin tocar nada tuyo: `CUARENTENA_CASA` y `CUARENTENA_DATOS` cambian sus carpetas, `CUARENTENA_MOTOR_RUTA`
usa otro motor, y `CUARENTENA_PAGINA` y `CUARENTENA_APARTADO` abren en otra página.

### Windows marcó la 19 como virus (versión 20)

El Defender de un jugador cortó la descarga de `Cuarentena.exe` de la 19: «Caballo de Troya», sin decir el nombre. Lo que
se comprobó:

- La 17, la 18 y la 19, con su motor y la DLL de NVIDIA, analizadas con un Defender con las firmas del mismo día
  (1.467.203.0): nada. La 19, además, con ClamAV y pasada por Defender como la baja un navegador: tampoco.
- La DLL de dentro es, byte a byte, la del SDK oficial. Entre la 18 y la 19 no cambió nada del launcher ni entró ninguna
  biblioteca nueva.

No se sabe qué le molestó. Sí se quitó lo que más se parece a un virus: hasta la 19 el `.exe` llevaba dentro otro
programa y una DLL comprimidos, los sacaba al disco y los abría. Desde la 20 son un `.zip` con cada archivo a la vista, y
el motor lleva su nombre y su versión. La compilación pasa Defender por todo antes de publicar
(`launcher/herramientas/defender.ps1`), y antes comprueba que detecta el archivo de prueba EICAR; si marca algo, no se
publica. El flujo «Antivirus» hace lo mismo con una compilación ya hecha. Eso no garantiza que no
vuelva a pasar; lo que más ayudaría es firmar el programa, que se paga.

Los launchers hasta la 20 buscan las novedades en otro repositorio: la primera Majestic Z se baja una vez a mano. La Release
lleva también `MajesticZ.exe`, el launcher solo, que al abrirse ofrece bajar el motor.

## Lo siguiente

1. **Jugarlo en Windows con el juego instalado** y mandar `registros\ultimo.log` entero: el arte y el sonido de verdad solo
   están ahí.
2. Arreglar lo que salga, empezando por lo que impida jugar.
3. El editor de escenas y las herramientas de depuración del juego, los roles de administrador y la ventana de
   intercambio entre jugadores.

El equipo de referencia es uno de 4 núcleos y 4 hilos, 16 GB de DDR3 y gráficos integrados: ahí tiene que ir fluido.
