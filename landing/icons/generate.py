"""Draws the site's icons (no dependencies): python3 -I landing/icons/generate.py

The mark is four rounded tiles in a 2 x 2 grid on dark ink: Baldosa's cobalt, the CMS's teal, the coin
saffron and white, i.e. several apps on one site. Geometry is in a 512 x 512 box, the same as icon.svg.
Writes, next to this file: icon-192.png, icon-512.png (rounded, purpose "any"), maskable-512.png and
apple-touch-icon.png (full bleed: the platform rounds them), and ../favicon.ico (16 + 32 px).
"""

import struct
import sys
import zlib
from pathlib import Path

INK = (0x18, 0x18, 0x1B)
TILES = [
    ((128, 128), (0x2B, 0x4F, 0xD8)),  # cobalt (Baldosa)
    ((268, 128), (0x14, 0xB8, 0xA6)),  # teal (the CMS)
    ((128, 268), (0xF5, 0xA5, 0x24)),  # saffron (coins)
    ((268, 268), (0xFA, 0xFA, 0xFA)),  # white
]
TILE, TILE_R = 116, 28
BG_R = 112  # corner radius of the "any" icon's background
SAMPLES = 4  # supersampling per axis


def in_rounded(px, py, x, y, w, h, r):
    if px < x or py < y or px > x + w or py > y + h:
        return False
    cx = min(max(px, x + r), x + w - r)
    cy = min(max(py, y + r), y + h - r)
    return (px - cx) ** 2 + (py - cy) ** 2 <= r * r


def colour_at(px, py, rounded):
    for (x, y), c in TILES:
        if in_rounded(px, py, x, y, TILE, TILE, TILE_R):
            return c + (255,)
    if rounded and not in_rounded(px, py, 0, 0, 512, 512, BG_R):
        return (0, 0, 0, 0)
    return INK + (255,)


def render(size, rounded):
    scale = 512 / size
    rows = []
    step = 1 / SAMPLES
    for j in range(size):
        row = bytearray([0])  # PNG filter: none
        for i in range(size):
            acc = [0, 0, 0, 0]
            for sj in range(SAMPLES):
                for si in range(SAMPLES):
                    c = colour_at((i + (si + 0.5) * step) * scale, (j + (sj + 0.5) * step) * scale, rounded)
                    a = c[3]
                    acc[0] += c[0] * a
                    acc[1] += c[1] * a
                    acc[2] += c[2] * a
                    acc[3] += a
            n = SAMPLES * SAMPLES
            alpha = acc[3] / n
            if acc[3]:
                row += bytes(round(acc[k] / acc[3]) for k in range(3))
            else:
                row += b"\0\0\0"
            row.append(round(alpha))
        rows.append(bytes(row))
    return png(size, b"".join(rows))


def png(size, raw):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    ihdr = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)  # 8-bit RGBA
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")


def ico(images):
    """An ICO holding PNG images (supported by every current browser)."""
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries, blobs = b"", b""
    for size, data in images:
        entries += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), offset)
        blobs += data
        offset += len(data)
    return header + entries + blobs


def main():
    here = Path(__file__).resolve().parent
    (here / "icon-192.png").write_bytes(render(192, True))
    (here / "icon-512.png").write_bytes(render(512, True))
    (here / "maskable-512.png").write_bytes(render(512, False))
    (here / "apple-touch-icon.png").write_bytes(render(180, False))
    (here.parent / "favicon.ico").write_bytes(ico([(16, render(16, True)), (32, render(32, True))]))
    print("icons written", file=sys.stderr)


if __name__ == "__main__":
    main()
