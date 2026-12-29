"""El fondo del launcher: oscuridad, la luz verde de la marca arriba a la derecha, un rescoldo de sangre abajo a la izquierda y,
muy tenues, los picos de la M y un zarpazo. Dibujado entero aquí. Uso: python3 herramientas/fondo.py [carpeta]"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

SALE = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent.parent / "assets"
W, H, S = 1920, 1200, 2
yy, xx = np.mgrid[0:H, 0:W].astype(np.float32)
u, v = xx / W, yy / H
col = lambda h: np.array([(h >> 16) & 255, (h >> 8) & 255, h & 255], np.float32) / 255


def halo(cx, cy, r, caida=1.6):
    d = np.hypot((u - cx) * W / H, v - cy) / r
    return np.clip(1 - d, 0, 1) ** caida


def trazos(dibuja, desenfoque=0.0):
    im = Image.new("L", (W * S, H * S), 0)
    dibuja(ImageDraw.Draw(im))
    im = im.resize((W, H), Image.LANCZOS)
    if desenfoque:
        im = im.filter(ImageFilter.GaussianBlur(desenfoque))
    return np.asarray(im, np.float32) / 255


img = np.broadcast_to(col(0x040604), (H, W, 3)).copy()
img += halo(0.80, 0.10, 0.95)[..., None] * col(0x1F5A17) * 0.44
img += halo(0.80, 0.10, 0.46)[..., None] * col(0x5FB32A) * 0.22
img += halo(0.10, 1.05, 0.62)[..., None] * col(0x7A0A14) * 0.42

# Los picos de la M: líneas finas que se repiten hacia abajo y se apagan lejos de la luz.
def picos(d):
    for i in range(9):
        y = 250 + i * 92
        pts = [(700, y - 330), (1480, y + 130), (2260, y - 330)]
        d.line([(x * S, b * S) for x, b in pts], fill=int(150 - i * 13), width=(3 if i % 3 else 5) * S // 2, joint="curve")

luz = np.clip(halo(0.77, 0.36, 0.95, 1.1), 0, 1)
img += (trazos(picos) * luz)[..., None] * col(0x9BE32F) * 0.085

# El zarpazo: cuatro tajos que se abren en medio y se afilan en las puntas.
def tajos(d):
    for i, (dx, largo) in enumerate([(0, 0.82), (118, 1.0), (240, 0.94), (356, 0.70)]):
        t = np.linspace(0, 1, 60)
        x = 1910 + dx * 1.0 - 620 * largo * t - 60 * t * (1 - t) - 90
        y = 150 + i * 26 + 760 * largo * t
        g = 15 * np.sin(np.pi * np.clip(t, 0, 1)) ** 0.8 * largo + 0.5
        g = g * (1 + 0.22 * np.sin(t * 37 + i * 2))
        izq, der = list(zip((x - g) * S, y * S)), list(zip((x + g) * S, y * S))
        d.polygon(izq + der[::-1], fill=255)

m, borde = trazos(tajos, 0.6), trazos(tajos, 3.5)
filo = np.clip(borde - m, 0, 1)
hondo = np.clip(halo(0.80, 0.22, 0.9, 1.0) * 1.2, 0, 1)
img = img * (1 - 0.42 * (m * hondo)[..., None])
img += (filo * hondo)[..., None] * col(0x8AD62C) * 0.13

# Un grano mínimo: sin él, un degradado tan oscuro sale a franjas.
img += np.random.default_rng(3).normal(0, 0.0055, (H, W, 1)).astype(np.float32)
Image.fromarray((np.clip(img, 0, 1) * 255 + 0.5).astype(np.uint8)).save(SALE / "fondo.jpg", quality=90, optimize=True)
