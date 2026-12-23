"""Convert an icon to the pixels the board shows. Also used by app.py.

icon.py ICON.png OUTPUT     write 124 x 124 pixels in RGB565, little-endian
"""
import pathlib
import struct
import sys
import zlib

SIZE = 124
# Spreads the rounding to 16-bit colour over neighbouring pixels, or gradients would show stripes
PATTERN = ((0, 8, 2, 10), (12, 4, 14, 6), (3, 11, 1, 9), (15, 7, 13, 5))


def read_icon(path):
    """Return the pixels of a 124 x 124 PNG. Transparent parts become black."""
    data = path.read_bytes()
    chunks, position = {}, 8
    while position < len(data):
        length, kind = struct.unpack(">I4s", data[position:position + 8])
        chunks[kind] = chunks.get(kind, b"") + data[position + 8:position + 8 + length]
        position += length + 12
    width, height, depth, color, _, _, interlaced = struct.unpack(">IIBBBBB", chunks[b"IHDR"])
    if (width, height, depth, interlaced) != (SIZE, SIZE, 8, 0) or color not in (2, 6):
        sys.exit(f"{path} must be a {SIZE} x {SIZE} PNG in colour (8 bits, no palette, not interlaced)")
    size = {2: 3, 6: 4}[color]
    rows, stride = zlib.decompress(chunks[b"IDAT"]), width * size
    previous, pixels = bytearray(stride), bytearray()
    for y in range(height):
        method, row = rows[y * (stride + 1)], bytearray(rows[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        for i in range(stride):
            left = row[i - size] if i >= size else 0
            corner = previous[i - size] if i >= size else 0
            up = previous[i]
            nearest = min((left, up, corner), key=lambda value: abs(left + up - corner - value))
            row[i] = (row[i] + (0, left, up, (left + up) // 2, nearest)[method]) & 255
        for x in range(width):
            opacity = row[x * size + 3] if size == 4 else 255
            shift = (PATTERN[y % 4][x % 4] + 0.5) / 16
            red, green, blue = (int(row[x * size + i] * opacity / 255 * limit / 255 + shift)
                                for i, limit in enumerate((31, 63, 31)))
            pixels += struct.pack("<H", red << 11 | green << 5 | blue)
        previous = row
    return bytes(pixels)


if __name__ == "__main__":
    source, target = map(pathlib.Path, sys.argv[1:])
    target.write_bytes(read_icon(source))
