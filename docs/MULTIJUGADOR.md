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

El motor ya sabe llevar cuatro jugadores en el mismo mundo (pantalla
partida), cada uno con su trozo de mapa cargado. Quien se une es, para el que
hospeda, un jugador más de esos: sin ventana y sin teclado, movido por lo que
llega de la red. Por eso caben **cuatro jugadores** en una partida.

| Qué | Quién manda | Cómo viaja |
|---|---|---|
| Mapa, objetos, puertas, lo que hay dentro de los muebles | el que hospeda | el trozo de mapa entero al acercarse, con el mismo formato de los guardados; después, cada casilla que cambia |
| Zombis | el que hospeda | los que están cerca de cada uno, 10 veces por segundo; quien se une los ve moverse entre un dato y el siguiente |
| Moverse, apuntar, postura, ropa a la vista | cada uno, su personaje | 10 veces por segundo, y la ropa cuando cambia |
| Golpes y disparos | quien los da dice a qué ha dado; el que hospeda hace el daño | al momento |
| Heridas, hambre, sed, pánico | el que hospeda para las mordeduras; cada uno lo suyo | al cambiar |
| Acciones (abrir, construir, coger, cocinar…) | se piden al que hospeda, que hace la acción del propio juego (`complete()`) y cuenta lo que ha cambiado | como el original: nombre de la acción y sus datos |
| Hora, tiempo, electricidad y agua, opciones de la partida | el que hospeda | cada pocos segundos |
| Coches | el que conduce mueve el suyo; el que hospeda, los demás | 10 veces por segundo |
| Chat y voces escritas | todos | al momento |

## Partes

- [ ] 1. Conexión: hospedar en un puerto, unirse, contraseña, versión, latido, salir, echar.
- [ ] 2. Entrar: opciones de la partida, hora, semilla, personaje nuevo o el guardado de esa persona.
- [ ] 3. Trozos de mapa: pedirlos, mandarlos, montarlos.
- [ ] 4. Ver a los demás jugadores: posición, animación, ropa, lo que llevan en la mano, nombre.
- [ ] 5. Zombis: crear, mover, golpear, morir.
- [ ] 6. Casillas que cambian y contenedores; pasar objetos.
- [ ] 7. Acciones pedidas al que hospeda, y las órdenes de los guiones (`sendClientCommand`, `sendServerCommand`).
- [ ] 8. Heridas y muerte de quien se une; curar a otro.
- [ ] 9. Hora, tiempo, luz y agua.
- [ ] 10. Coches y animales.
- [ ] 11. Chat, lista de jugadores, dormir entre varios, intercambiar.
- [ ] 12. Menús: «Hospedar» y «Unirse» del propio juego.
- [ ] 13. Guardar a los que se han unido y volver a entrar.
