#!/usr/bin/env bash
# Regenerates os/main/wordmark.inc: the outlines of the name on the splash screen, as curves.
# Only needed to change the name or its font, Cormorant Garamond (OFL-1.1). Needs node and uv.
set -euo pipefail
out=$(cd "$(dirname "$0")/../os/main" && pwd)
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
cd "$work"

npm pack --silent @fontsource/cormorant-garamond@5.3.1 >/dev/null
tar xzf fontsource-cormorant-garamond-*.tgz

cat > outlines.py <<'PY'
import sys
from fontTools.pens.basePen import decomposeQuadraticSegment
from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.recordingPen import DecomposingRecordingPen
from fontTools.ttLib import TTFont

NAME = "Baldosa"
font = TTFont(sys.argv[1])
glyphs, names = font.getGlyphSet(), font.getBestCmap()
assert font["head"].unitsPerEm == 1000


def bounds(letter):
    pen = BoundsPen(glyphs)
    glyphs[names[ord(letter)]].draw(pen)
    return pen.bounds


top = max(bounds(letter)[3] for letter in NAME)
print("// Made by board/wordmark.sh from Cormorant Garamond SemiBold, see LICENSE.cormorant")
for letter in sorted(set(NAME)):
    pen = DecomposingRecordingPen(glyphs)
    glyphs[names[ord(letter)]].draw(pen)
    contours, last = [], None
    for command, points in pen.value:
        if command == "moveTo":
            start = last = points[0]
            contours.append([start])
            continue
        if command == "closePath":
            points = [start] if last != start else []
            command = "lineTo"
        if command == "lineTo":
            curves = [(point, point) for point in points]
        else:
            assert command == "qCurveTo" and points[-1] is not None
            curves = decomposeQuadraticSegment(points)
        for curve in curves:
            contours[-1] += curve
            last = curve[-1]
    print(f"static const int16_t outline_{letter}[] = {{")
    for contour in contours:
        numbers = [str(round(n)) for x, y in contour for n in (x, top - y)]
        print(f"    {len(contour) // 2}, {', '.join(numbers)},")
    print("    0,\n};")

print("static const struct {\n    const int16_t *outline;\n    int16_t x, left, right; // where it starts, and what it covers\n} letters[] = {")
x = -bounds(NAME[0])[0]
for letter in NAME:
    left, _, right, _ = bounds(letter)
    print(f"    {{outline_{letter}, {round(x)}, {round(x + left)}, {round(x + right)}}},")
    x += glyphs[names[ord(letter)]].width
print("};")
PY
uv run --quiet --no-project --with fonttools python outlines.py \
    package/files/cormorant-garamond-latin-600-normal.woff > "$out/wordmark.inc"
cp package/LICENSE "$out/LICENSE.cormorant"
