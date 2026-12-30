# Multijugador de Majestic Z (versión 21)

Cómo se juega entre varios con nuestro motor, y en qué orden se hace. Se
marca aquí cada parte al terminarla.

## Qué es

Una partida la **hospeda** uno de los jugadores, que juega en ella como
siempre, y los demás **se unen** a la suya con su dirección y su contraseña.
Cada uno necesita su propia copia del juego: por la red no viaja nada del
juego (ni mapas, ni imágenes, ni sonidos), solo lo que pasa en la partida.

No sirve para entrar en servidores oficiales ni para que entren en la nuestra
copias que no sean Majestic Z de la misma versión.

## Cómo funciona

En el original, quien se conecta es una pantalla que pide permiso para todo y
el servidor hace el trabajo; eso son 61.000 líneas solo de red. Aquí cada
copia **juega de verdad**, con los guiones del juego en su modo de un
jugador, y lo que se copia de una a otra es el resultado:

- El motor sabe llevar cuatro jugadores en el mismo mundo. Quien se une es,
  para el que hospeda, uno más de esos: ocupa los puestos 1 a 3, sin ventana
  ni teclado, y carga el mapa a su alrededor. Por eso caben **cuatro**.
- `isClient()` e `isServer()` siguen contestando que no en todas las copias.
- Lo que solo puede pasar una vez lo hace el que hospeda: zombis, botín,
  historias, cultivos, trampas, fuego, tiempo, hora. En las demás copias eso
  está parado y llega hecho.

| Qué | Quién manda | Cómo viaja |
|---|---|---|
| Trozos de mapa | el que hospeda los carga o los inventa | al acercarse, enteros, con el formato de los guardados; quien se une los monta como si los leyera de su disco |
| Casillas que cambian (puertas, muebles y lo que hay dentro, construcciones, sangre, cuerpos) | quien la cambia | la casilla entera; el que hospeda la aplica y se la pasa a los demás |
| Zombis | el que hospeda | los cercanos a cada uno, 10 veces por segundo; en las demás copias son marionetas que siguen esos datos |
| Golpes a un zombi | quien lo da hace la cuenta | «a este, tanto daño, así»; lo aplica el que hospeda |
| Que un zombi te muerda | tu copia, sobre tu personaje | no hace falta mandarlo |
| Tu personaje: sitio, postura, animación | tú | 10 veces por segundo |
| Tu personaje entero: cosas, ropa, salud | tú | con el formato de los guardados, cuando cambia |
| `sendClientCommand` de los guiones | cada copia hace la suya | lo que cambian en el mapa viaja con las casillas |
| Los sistemas de cultivos, trampas, hogueras… | el que hospeda | con las casillas |
| Hora, tiempo, luz, agua, opciones | el que hospeda | cada segundo |
| Coches | el que conduce; si no, el que hospeda | 10 veces por segundo |
| Lo que se dice, y lo que se oye de cada uno | cada uno | al momento |

Consecuencias, para saberlas: si dos cogen lo mismo en la misma décima de
segundo, los dos se lo llevan; la partida no se para con el menú abierto; y
quien se une tiene que llevar los mismos mods.

## Cómo se juega

**Quien hospeda**: en el menú del juego, «Anfitrión». Escribe el puerto (16261
si no se toca), una contraseña y su nombre, y pulsa «Hospedar». La siguiente
partida que abra, nueva o guardada, queda abierta. Al empezar, una ventana
dice qué dirección tiene que dar a los demás.

**Quien se une**: en el menú, «Multijugador». Escribe la IP y el
puerto (`85.12.34.56:16261`), la contraseña y su nombre, y pulsa «Unirse». Si es la primera vez en esa partida,
crea su personaje; las siguientes sigue con el que tenía.

El puerto es UDP. El juego se lo pide al router (UPnP), que muchos conceden;
si no, hay que abrirlo a mano hacia el ordenador de quien hospeda. Algunas
compañías de internet ponen varias casas detrás de una misma dirección y
entonces nadie puede llamar desde fuera: hace falta una red privada (VPN)
entre los amigos. En la misma casa no hace falta nada de esto.

Con argumentos: `--host PUERTO --password P --name N` y
`--join DIRECCIÓN[:PUERTO] --password P --name N`.

`PZ_NET_TRACE=1` escribe en el registro lo que cruza de una copia a otra.

## Partes

- [x] 1. Conexión: hospedar en un puerto, unirse, contraseña, latido, salir (`pz-network/src/link.rs`).
- [x] 2. Entrar: versión, archivos de la partida, personaje (`net/{host,guest}.rs`).
- [x] 3. Trozos de mapa: pedirlos, mandarlos, montarlos.
- [x] 4. Ver a los demás jugadores (`net/people.rs`, `character/elsewhere.rs`).
- [x] 5. Zombis: mover, golpear, morder, morir (`net/horde.rs`).
- [x] 6. Casillas que cambian, bombas y fuego (`net/{squares,marks}.rs`).
- [x] 7. Lo que hacen los guiones: se hace en cada copia y viaja lo que cambia en el mapa.
- [x] 8. Hora, tiempo, truenos, helicóptero y lo que suena lejos; sin pausa (`net/sky.rs`).
- [x] 9. Coches, animales y zonas (`net/{cars,animals}.rs`).
- [x] 10. Hablar, quién está, curar a otro, oír a los demás (`net/{talk,wounds,sounds}.rs`).
- [x] 11. Menús «Anfitrión» y «Multijugador» del propio juego (`net/lobby.rs`), y el router (`pz-network/src/door.rs`).
- [x] 12. Guardar a los que se han unido y volver a entrar; personaje nuevo tras morir (`net/guest.rs`, `world_newcomer.rs`).

## Lo que hace distinto del original

- Caben cuatro. Los golpes entre jugadores no hacen nada.
- Las heridas de otro se ponen al día cada medio segundo, y solo de cerca.
- Un sonido que se repite en el mundo y que empezó otro no se oye.
- La ventana de charla tiene una sola pestaña, y no hay ventana de intercambio:
  se dejan las cosas en el suelo.
- El hambre, la leche y lo demás de un animal llegan a los demás a saltos.
- La bomba que deja en el suelo quien se ha unido estalla cuando lo dice quien
  hospeda.
