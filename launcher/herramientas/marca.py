"""La marca de Majestic Z: la M de Majestic (el launcher de Minecraft del mismo dueño), infectada. Escribe, a partir del
mismo dibujo:
- assets/icono.ico, el icono del .exe y de la ventana
- assets/marca*.webp y assets/nombre*.webp, para la ventana del launcher
- ../crates/pz-gpu/src/marca.img, lo que pintan las pantallas de carga del motor (con su transparencia)
Uso: python3 herramientas/marca.py   (con una carpeta detrás, deja ahí muestras en vez de escribirlo)"""
import random
import sys
from pathlib import Path
from PIL import Image, ImageChops, ImageDraw, ImageFilter

AQUI = Path(__file__).resolve().parent.parent
MOTOR = AQUI.parent / "crates" / "pz-gpu" / "src"
MUESTRA = Path(sys.argv[1]) if len(sys.argv) > 1 else None

# La M, en una cuadrícula de 421 x 271: dos cintas que se cruzan y la V de debajo.
IZQUIERDA = [(0, 0), (264, 157), (210, 194), (62, 97), (62, 211), (0, 259)]
DERECHA = [(217, 119), (421, 0), (421, 259), (358, 211), (358, 97), (272, 152)]
UVE = [(92, 150), (210, 227), (328, 150), (328, 195), (210, 271), (92, 195)]
# Lo que le ha pasado: un mordisco en la punta derecha, zarpazos en la izquierda y sangre que cae (x, desde, largo, grueso).
MORDISCO = [(430, 62, 24), (414, 84, 20), (411, 108, 17), (428, 126, 20), (424, 90, 26)]
ZARPAZOS = [[(28, 96), (35, 93), (118, 6), (112, 12)], [(48, 112), (56, 108), (158, 22), (150, 28)], [(74, 124), (82, 119), (188, 46), (180, 51)]]
GOTAS = [(118, 200, 34, 9), (146, 218, 62, 11), (178, 238, 30, 8), (210, 258, 74, 13), (243, 238, 40, 9), (276, 217, 24, 8), (302, 201, 48, 10)]

VERDE = ((201, 255, 74), (58, 176, 30))
SOMBRA = ((74, 158, 28), (14, 74, 22))
SANGRE = ((226, 26, 32), (112, 4, 12))


def degradado(tam, de, a, inclinado=0.35):
    """De arriba a abajo y algo hacia la derecha."""
    w, h = tam
    vertical = Image.linear_gradient("L").resize(tam)
    lado = Image.linear_gradient("L").rotate(90).resize(tam)
    m = Image.blend(vertical, lado, inclinado)
    return Image.composite(Image.new("RGB", tam, a), Image.new("RGB", tam, de), m)


def podrido(mascara, fuerza, grano, semilla):
    """Los bordes comidos: un ruido suave que mueve por dónde se corta."""
    random.seed(semilla)
    w, h = mascara.size
    chico = Image.new("L", (max(w // grano, 2), max(h // grano, 2)))
    chico.putdata([random.randrange(256) for _ in range(chico.width * chico.height)])
    ruido = chico.resize((w, h), Image.BICUBIC)
    blanda = mascara.filter(ImageFilter.GaussianBlur(fuerza))
    suma = ImageChops.add(blanda, ruido.point(lambda v: v // 3), 1.0, -42)
    return ImageChops.darker(suma.point(lambda v: 255 if v > 128 else 0), mascara)


def emblema(ancho, detalle=True):
    """La marca en color, de `ancho` y tan alta como haga falta para la sangre."""
    k = ancho * 3 / 421
    w, h = ancho * 3, int(345 * k)
    f = lambda ps: [(x * k, y * k) for x, y in ps]
    capas = []
    for i, (forma, color) in enumerate([(DERECHA, SOMBRA), (UVE, SANGRE), (IZQUIERDA, VERDE)]):
        m = Image.new("L", (w, h), 0)
        d = ImageDraw.Draw(m)
        d.polygon(f(forma), fill=255)
        if detalle and forma is DERECHA:
            for x, y, r in MORDISCO:
                d.ellipse([(x - r) * k, (y - r) * k, (x + r) * k, (y + r) * k], fill=0)
        if detalle and forma is IZQUIERDA:
            for z in ZARPAZOS:
                d.polygon(f([z[0], z[1], z[2], z[3]]), fill=0)
        if detalle:
            m = podrido(m, k * 1.3, max(int(k * 5), 2), i + 3)
            d = ImageDraw.Draw(m)
        if forma is UVE:
            for x, y, largo, g in GOTAS if detalle else GOTAS[1:4:2] + GOTAS[6:]:
                # Un hilo que se estrecha y acaba en gota.
                d.polygon(f([(x - g * 0.9, y - 14), (x + g * 0.9, y - 14), (x + g * 0.28, y + largo - g), (x - g * 0.28, y + largo - g)]), fill=255)
                d.ellipse([(x - g * 0.5) * k, (y + largo - g * 1.5) * k, (x + g * 0.5) * k, (y + largo) * k], fill=255)
        capas.append((m, degradado((w, h), *color)))
    todo = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    for m, color in capas:
        todo.paste(color, (0, 0), m)
    return todo.resize((ancho, h // 3), Image.LANCZOS)


# El nombre, con la letra ancha y cortada de Majestic: cada letra, en 100 de alto.
A, B = 100, 34
LETRAS = {
    "M": (190, [[(0, 0), (34, 0), (96, 47), (158, 0), (190, 0), (190, 100), (157, 100), (157, 38), (96, 85), (34, 38), (34, 100), (0, 100)]]),
    "A": (197, [[(88, 0), (111, 0), (197, 100), (154, 100), (99, 30), (38, 100), (0, 100)]]),
    "J": (112, [[(78, 0), (112, 0), (112, 68), (108, 84), (97, 95), (80, 100), (0, 100), (0, 73), (68, 73), (75, 71), (78, 64)]]),
    "E": (130, [[(0, 0), (130, 0), (120, 26), (34, 26), (34, 38), (114, 38), (105, 62), (34, 62), (34, 74), (130, 74), (119, 100), (0, 100)]]),
    "S": (132, [[(28, 0), (128, 0), (118, 26), (40, 26), (35, 28), (33, 32), (35, 36), (40, 38), (104, 38), (120, 43), (130, 54), (132, 68), (129, 84), (119, 95), (104, 100), (0, 100), (11, 74), (92, 74), (98, 72), (100, 68), (98, 64), (92, 62), (28, 62), (13, 58), (4, 48), (1, 32), (4, 16), (13, 5)]]),
    "T": (128, [[(0, 0), (128, 0), (128, 26), (81, 26), (81, 100), (47, 100), (47, 26), (0, 26)]]),
    "I": (34, [[(0, 0), (34, 0), (34, 100), (0, 100)]]),
    "C": (122, [[(30, 0), (122, 0), (111, 26), (44, 26), (37, 29), (34, 36), (34, 64), (37, 71), (44, 74), (122, 74), (111, 100), (30, 100), (14, 95), (4, 84), (0, 68), (0, 32), (4, 16), (14, 5)]]),
    "Z": (142, [[(0, 0), (142, 0), (142, 27), (58, 74), (142, 74), (131, 100), (0, 100), (0, 73), (84, 26), (0, 26)]]),
}
HUECO = 24


def nombre(ancho):
    """MAJESTIC en hueso y la Z en verde, arañada."""
    total = sum(LETRAS[c][0] + HUECO for c in "MAJESTIC") + 26 + LETRAS["Z"][0]
    k = ancho * 4 / total
    w, h = ancho * 4, int(104 * k)
    todo, x = Image.new("RGBA", (w, h), (0, 0, 0, 0)), 0.0
    for c in "MAJESTIC Z":
        if c == " ":
            x += 26
            continue
        m = Image.new("L", (w, h), 0)
        d = ImageDraw.Draw(m)
        for trazo in LETRAS[c][1]:
            d.polygon([((x + a) * k, (b + 2) * k) for a, b in trazo], fill=255)
        color = Image.new("RGB", (w, h), (238, 236, 228))
        if c == "Z":
            for p in range(3):
                q = x + 52 + p * 22
                d.polygon([(q * k, 110 * k), ((q + 5) * k, 110 * k), ((q + 44) * k, -8 * k)], fill=0)
            color = degradado((w, h), *VERDE, 0.0)
        todo.paste(color, (0, 0), m)
        x += LETRAS[c][0] + HUECO
    return todo.resize((ancho, h // 4), Image.LANCZOS)


CIFRAS = {"0": "abcdef", "1": "bc", "2": "abged", "3": "abgcd", "4": "fgbc", "5": "afgcd", "6": "afgedc", "7": "abc", "8": "abcdefg", "9": "abfgcd"}


def cifra(c, w, h):
    """Las cifras de la barra, cortadas como las letras del nombre."""
    s = 4
    m = Image.new("L", (w * s, h * s), 0)
    d = ImageDraw.Draw(m)
    x0, x1, y0, y1, g = w * 0.14 * s, w * 0.86 * s, h * 0.14 * s, h * 0.86 * s, w * 0.17 * s
    ym = (y0 + y1) / 2
    caja = {
        "a": [x0, y0, x1, y0 + g], "g": [x0, ym - g / 2, x1, ym + g / 2], "d": [x0, y1 - g, x1, y1],
        "f": [x0, y0, x0 + g, ym], "b": [x1 - g, y0, x1, ym], "e": [x0, ym, x0 + g, y1], "c": [x1 - g, ym, x1, y1],
    }
    if c == "%":
        d.polygon([(x1 - g, y0), (x1, y0), (x0 + g, y1), (x0, y1)], fill=255)
        r = w * 0.30 * s
        for x, y in [(x0, y0), (x1 - r, y1 - r)]:
            d.rectangle([x, y, x + r, y + r], fill=255)
            d.rectangle([x + g * 0.55, y + g * 0.55, x + r - g * 0.55, y + r - g * 0.55], fill=0)
    for t in CIFRAS.get(c, ""):
        d.rectangle(caja[t], fill=255)
    return m.resize((w, h), Image.LANCZOS)


def lamina():
    """Lo que pinta el motor, en 1024 x 1024: la marca (0, 0, 800 x 656), el nombre (0, 700, 1024 x 100) y las cifras (celdas de 64 x 96 desde 860)."""
    todo = Image.new("RGBA", (1024, 1024), (0, 0, 0, 0))
    todo.alpha_composite(emblema(800), (0, 0))
    n = nombre(1000)
    assert n.height <= 100, n.size
    todo.alpha_composite(n, (12, 750 - n.height // 2))
    blanco = Image.new("RGBA", (64, 96), (255, 255, 255, 255))
    for i, c in enumerate("0123456789%"):
        todo.paste(blanco, (i * 64, 860), cifra(c, 64, 96))
    # Con el color ya multiplicado por lo que tapa: así no salen bordes negros al reducirla.
    alfa = todo.getchannel("A")
    return Image.merge("RGBA", [ImageChops.multiply(c, alfa) for c in todo.split()[:3]] + [alfa])


def icono(lado):
    s = 1024
    fondo = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    ImageDraw.Draw(fondo).rounded_rectangle([20, 20, s - 20, s - 20], radius=200, fill=(13, 17, 15, 255), outline=(92, 200, 40, 255), width=22)
    m = emblema(800, lado >= 48)
    fondo.alpha_composite(m, ((s - m.width) // 2, 222))
    return fondo.resize((lado, lado), Image.LANCZOS)


if MUESTRA:
    lamina().save(MUESTRA / "lamina.png")
    for n in (256, 48, 32, 16):
        icono(n).save(MUESTRA / f"icono{n}.png")
else:
    tamanos = (16, 24, 32, 48, 64, 128, 256)
    icono(256).save(AQUI / "assets/icono.ico", sizes=[(n, n) for n in tamanos], append_images=[icono(n) for n in tamanos[:-1]])
    # Al doble de como se ven: la ventana las reduce a la mitad justa, y no salen dentadas.
    nombre(776).save(AQUI / "assets/nombre.webp", lossless=True)
    nombre(284).save(AQUI / "assets/nombre-menu.webp", lossless=True)
    emblema(432).save(AQUI / "assets/marca.webp", lossless=True)
    emblema(96).save(AQUI / "assets/marca-menu.webp", lossless=True)
    lamina().save(MOTOR / "marca.img", format="PNG", optimize=True)
