# El servidor propio (versión 22)

Un mundo encendido para jugar en línea, juegue su dueño o no. Se apaga, guardando el mundo, cuando su dueño pulsa «Apagar» o
cierra el launcher; minimizarlo o salir del juego no lo apaga. No es otro programa: es el mismo motor, sin ventana, sin gráfica, sin sonido y sin jugador propio.

## Las piezas

| Pieza | Dónde | Qué hace |
| --- | --- | --- |
| El vigilante | `crates/pz-keeper` | Encendido hasta que se apaga o se cierra el launcher. Guarda el puerto, abre el mundo cuando llama alguien, lo cierra cuando lleva un rato vacío, lo vuelve a abrir si se cae, hace las copias y le habla al router |
| El mundo | `crates/pz-engine/src/served.rs` | El motor con ese mundo. Solo existe mientras hace falta |
| La pestaña «Servidor» | `launcher/src/servidor.rs`, `launcher/src/ventana/servidor/` | Crear, encender, apagar y cambiarlo todo |

El launcher comparte con el vigilante dos archivos de código (`plan.rs` y `control.rs`), para que los dos entiendan lo mismo.

## Órdenes del motor

| Orden | Qué hace |
| --- | --- |
| `pz-client --serve-with-launcher CARPETA` | La que da el launcher. Enciende el servidor de esa carpeta, y lo apaga, guardando, cuando se cierra su entrada: es lo que pasa cuando el launcher se cierra o se cae |
| `pz-client --serve CARPETA` | Igual, pero encendido hasta que se le diga. Para quien lo quiera en un ordenador aparte, sin launcher |
| `pz-client --serve-at-rest CARPETA` | Lo enciende sin abrir el mundo: espera a que llame alguien |
| `pz-client --serve-world CARPETA` | Solo el mundo. La da el vigilante |
| `pz-client --describe-server CARPETA` | Deja en `opciones.txt` todas las reglas que se pueden elegir, las del juego y las de los mods de ese servidor |

## Su carpeta

`<launcher>/servidores/<nombre>/`:

- `servidor.ini`: nombre, puerto, contraseña, jugadores, copias, y lo demás de `plan.rs`.
- `reglas.ini`: solo las reglas que se han tocado. Las otras son las del modo elegido.
- `datos/`: lo que el motor toma por la carpeta de un jugador (el mundo y la lista de mods).
- `copias/`, `registros/`.
- `permitidos.txt`, `vetados.txt`, `administradores.txt`: un nombre por línea.
- `opciones.txt`, `control.txt`: de uso propio.

Mientras se crea vive en `servidores/.nuevo`: si se cancela, no queda nada.

## Cómo gasta tan poco

- Vacío, el mundo se guarda y se cierra a los diez minutos: queda solo el vigilante, que no hace nada hasta que llega un saludo
  por su puerto.
- Abierto y sin nadie, está en pausa: cinco vueltas por segundo. Con gente, veinte.
- «El tiempo corre aunque no haya nadie» lo cambia: entonces no se cierra nunca.

## Lo que hay que saber

- El ordenador tiene que seguir encendido y despierto, y el launcher abierto (vale minimizado). Si se va a cerrar con un
  servidor encendido, lo pregunta antes.
- Se entra con la IP y el puerto (`85.12.34.56:16261`) y la contraseña, si la hay. El código corto es esa misma IP y ese
  puerto, escritos con letras.
- Para entrar desde otra casa hace falta que el router deje pasar. Se le pide solo (UPnP y NAT-PMP). Si no quiere, se abre el
  puerto UDP a mano; y si la compañía de internet comparte la dirección entre varias casas, hace falta una IP pública o una red
  privada (Radmin VPN, Tailscale). La página dice en cuál de los casos se está.
- Quien entra necesita los mismos mods y la misma versión del motor.
- Al actualizar el launcher, los servidores encendidos se guardan, se apagan y los vuelve a encender el launcher nuevo.
