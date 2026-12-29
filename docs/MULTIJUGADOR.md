# Multijugador de «Cuarentena» (versión 21)

Cómo se juega entre varios con nuestro motor, y en qué orden se hace. Se
marca aquí cada parte al terminarla.

## Qué es

Una partida la **hospeda** uno de los jugadores, que juega en ella como
siempre, y los demás **se unen** a la suya con su dirección y su contraseña.
Cada uno necesita su propia copia del juego: por la red no viaja nada del
juego (ni mapas, ni imágenes, ni sonidos), solo lo que pasa en la partida.

No sirve para entrar en servidores oficiales ni para que entren en la nuestra
copias que no sean «Cuarentena» de la misma versión.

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
| `sendClientCommand` de los guiones | el que hospeda | se le manda a él en vez de hacerlo aquí |
| `sendServerCommand` y los sistemas de cultivos, trampas, hogueras… | el que hospeda | se les manda a todos |
| Hora, tiempo, luz, agua, opciones | el que hospeda | cada segundo |
| Coches | el que conduce; si no, el que hospeda | 10 veces por segundo |
| Lo que se dice | cada uno | al momento |

Consecuencias, para saberlas: si dos cogen lo mismo en la misma décima de
segundo, los dos se lo llevan; la partida no se para con el menú abierto; y
quien se une tiene que llevar los mismos mods.

## Partes

- [x] 1. Conexión: hospedar en un puerto, unirse, contraseña, latido, salir, echar (`pz-network/src/{host,link}.rs`).
- [ ] 2. Entrar: comprobar versión y mods; opciones de la partida, semilla, hora; personaje.
- [ ] 3. Trozos de mapa: pedirlos, mandarlos, montarlos.
- [ ] 4. Ver a los demás jugadores.
- [ ] 5. Zombis: crear, mover, golpear, morir.
- [ ] 6. Casillas que cambian.
- [ ] 7. Órdenes de los guiones y sistemas del que hospeda.
- [ ] 8. Hora, tiempo, luz y agua; sin pausa; dormir entre varios.
- [ ] 9. Coches y animales.
- [ ] 10. Hablar, lista de jugadores, curar a otro.
- [ ] 11. Menús «Hospedar» y «Unirse» del propio juego.
- [ ] 12. Guardar a los que se han unido y volver a entrar.
