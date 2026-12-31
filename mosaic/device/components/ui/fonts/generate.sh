#!/usr/bin/env bash
# Regenerates the .c fonts in this folder. Only needed to change sizes, characters or icons.
# Text: Inter (OFL-1.1), and Vazirmatn (OFL-1.1) for Persian. Icons: Baldosa's own (docs/baldosa-logo), and Phosphor (MIT) for what those lack. Needs node and uv.
set -euo pipefail
out=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
cd "$work"

npm pack --silent @fontsource/inter@5.3.2 @phosphor-icons/web@2.1.2 vazirmatn@33.0.3 >/dev/null
mkdir inter phosphor vazirmatn
tar xzf vazirmatn-*.tgz -C vazirmatn
tar xzf fontsource-inter-*.tgz -C inter
tar xzf phosphor-icons-web-*.tgz -C phosphor
inter=inter/package/files/inter-latin
phosphor=phosphor/package/src

# Digits get their fixed-width variants, otherwise a running clock jitters.
cat > tabular.py <<'PY'
import sys
from fontTools.ttLib import TTFont

font = TTFont(sys.argv[1])
swaps = {}
gsub = font["GSUB"].table
for record in gsub.FeatureList.FeatureRecord:
    if record.FeatureTag == "tnum":
        for index in record.Feature.LookupListIndex:
            for table in gsub.LookupList.Lookup[index].SubTable:
                swaps.update(getattr(table, "ExtSubTable", table).mapping)
assert swaps, "font has no tabular digits"
for cmap in font["cmap"].tables:
    for code in range(ord("0"), ord("9") + 1):
        cmap.cmap[code] = swaps.get(cmap.cmap[code], cmap.cmap[code])
font.flavor = None
font.save(sys.argv[2])
PY
uv run --quiet --no-project --with fonttools python tabular.py "$inter-600-normal.woff" digits.ttf

convert() { # name size, then font arguments
    local name=$1 size=$2; shift 2
    npx --yes lv_font_conv@1.5.3 --bpp 4 --size "$size" --format lvgl --no-compress \
        --lv-include lvgl.h --lv-font-name "$name" -o "$name.c" "$@"
    mv "$name.c" "$out/"
}

text=(-r '0x20-0x7E,0xA0-0xFF,0x2013,0x2014,0x2018,0x2019,0x201C,0x201D,0x2022,0x2026')
convert ui_font_caption  24 --font "$inter-500-normal.woff" "${text[@]}"
convert ui_font_body     30 --lv-fallback ui_font_persian --font "$inter-400-normal.woff" "${text[@]}"
convert ui_font_headline 30 --font "$inter-600-normal.woff" "${text[@]}"
convert ui_font_title    38 --font "$inter-700-normal.woff" "${text[@]}"
convert ui_font_number   64 --font digits.ttf -r '0x20,0x25,0x2B-0x3A,0x68,0x6D,0x73'
convert ui_font_display 116 --font digits.ttf -r '0x20,0x2D,0x2E,0x30-0x3A'

# What body text falls back to. LVGL joins the letters by choosing their presentation forms (FB56 to FEFC), so those are what
# has to be there, next to punctuation, vowel marks, digits and the half-space.
persian='0x060C,0x061B,0x061F,0x0621,0x0640,0x064B-0x0652,0x0654,0x066A-0x066C,0x06D4,0x06F0-0x06F9,0x200C,0xFB56-0xFB59,0xFB7A-0xFB7D,0xFB8A-0xFB8B,0xFB8E-0xFB95,0xFBFC-0xFBFF,0xFE80-0xFEFC'
convert ui_font_persian  30 --font vazirmatn/package/fonts/ttf/Vazirmatn-Regular.ttf -r "$persian"

# Codes are listed in ../include/ui_icons.h. Of Phosphor, solid shapes come from Fill, line shapes from Bold.
own='0xE3D0,0xE39E,0xE272,0xE44A,0xE472,0xE0CE,0xE19A,0xE138,0xE13A,0xE182,0xE4F6,0xE3D4,0xE32A'
fill='0xE5A6,0xE46C,0xE150,0xE45A,0xE2DE,0xE0C2,0xE330,0xE470,0xE0AE,0xE52E,0xE1B6'
bold='0xE038,0xE4EA'
for size in 32 48; do
    convert "ui_font_icons_$size" "$size" --font "$out/../../../../../docs/baldosa-logo/icons/baldosa-icons.ttf" -r "$own" --font "$phosphor/fill/Phosphor-Fill.ttf" -r "$fill" \
        --font "$phosphor/bold/Phosphor-Bold.ttf" -r "$bold"
done

cp inter/package/LICENSE "$out/LICENSE.inter"
cp phosphor/package/LICENSE "$out/LICENSE.phosphor"
cp vazirmatn/package/OFL.txt "$out/LICENSE.vazirmatn"
