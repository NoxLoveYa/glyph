"""Draws icon.ico, and icon.png for the settings: a G on five by five cells that turns into a picture. Needs Pillow."""

from io import BytesIO
from pathlib import Path
from struct import pack

from PIL import Image, ImageDraw

TILE, EDGE, INK = "#211e1b", "#4d463e", (246, 243, 238)
# "#" is the letter, "o" the picture.
CELLS = [" ### ", "#    ", "# ooo", "#  oo", " oooo"]
SUNSET = [(255, 224, 168), (250, 184, 98), (238, 128, 66), (208, 78, 74), (134, 58, 92)]
# How wide the cells are, so that all their edges are on whole pixels.
WIDTHS = {16: [2] * 5, 20: [3, 2, 2, 2, 3], 24: [3, 3, 4, 3, 3], 32: [4] * 5, 48: [6] * 5, 64: [8] * 5, 128: [16] * 5, 256: [32] * 5}


def sunset(down):
    place = down * (len(SUNSET) - 1)
    first = min(int(place), len(SUNSET) - 2)
    return tuple(round(a + (b - a) * (place - first)) for a, b in zip(SUNSET[first], SUNSET[first + 1]))


def draw(size):
    big = Image.new("RGBA", (size * 8, size * 8))
    box = (0, 0, size * 8 - 1, size * 8 - 1)
    ImageDraw.Draw(big).rounded_rectangle(box, size * 1.75, TILE, EDGE, 8 * max(1, size // 64))
    icon = big.resize((size, size), Image.BOX)
    pen = ImageDraw.Draw(icon)
    edges = [(size - sum(WIDTHS[size])) // 2]
    for width in WIDTHS[size]:
        edges.append(edges[-1] + width)
    # Where there is room the picture has finer cells than the letter.
    parts = 1 if size < 32 else 2
    for y, row in enumerate(CELLS):
        for x, cell in enumerate(row):
            for i in range(parts * parts if cell == "o" else cell == "#"):
                split = parts if cell == "o" else 1
                width, height = (edges[x + 1] - edges[x]) // split, (edges[y + 1] - edges[y]) // split
                left, top = edges[x] + i % split * width, edges[y] + i // split * height
                along = (x + (i % split + 0.5) / split - 1) / 4 * 0.45 + (y + (i // split + 0.5) / split - 2) / 3 * 0.55
                pen.rectangle((left, top, left + width - 1, top + height - 1), INK if cell == "#" else sunset(along))
    return icon


def png(size):
    data = BytesIO()
    draw(size).save(data, "PNG", optimize=True)
    return data.getvalue()


here = Path(__file__).parent
sizes = [16, 20, 24, 32, 48, 64, 256]
pictures = [png(size) for size in sizes]
file, at = pack("<3H", 0, 1, len(sizes)), 6 + 16 * len(sizes)
for size, picture in zip(sizes, pictures):
    file += pack("<4B2H2I", size % 256, size % 256, 0, 0, 1, 32, len(picture), at)
    at += len(picture)
(here / "icon.ico").write_bytes(file + b"".join(pictures))
(here / "icon.png").write_bytes(png(128))
