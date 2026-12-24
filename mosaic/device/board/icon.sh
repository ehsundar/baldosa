#!/usr/bin/env bash
# icon.sh FILE.svg...                   turn drawings into 124 x 124 PNGs next to them. Needs uv.
# icon.sh --new NAME COLOUR FILE.svg    make a simple drawing from a Phosphor icon (MIT, https://phosphoricons.com)
set -euo pipefail

if [ "$1" = --new ]; then
    name=$2 color=$3 target=$4
    [ ! -e "$target" ] || { echo "error: $target already exists. Delete it first to replace it" >&2; exit 1; }
    picture=$(curl -fsS "https://unpkg.com/@phosphor-icons/core@2.1.1/assets/fill/$name-fill.svg") \
        || { echo "error: no icon called '$name', see https://phosphoricons.com" >&2; exit 1; }
    path=$(sed -E 's/^<svg[^>]*>//; s/<\/svg>.*$//' <<<"$picture")
    cat >"$target" <<SVG
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 124 124">
  <rect width="124" height="124" fill="$color"/>
  <g transform="translate(20 20) scale(0.328)" fill="#0B1310">$path</g>
</svg>
SVG
    echo "Created $target"
    exit
fi

uv run --quiet --no-project --with resvg-py==0.5.0 python - "$@" <<'PY'
import pathlib
import sys
import resvg_py

for name in sys.argv[1:]:
    source = pathlib.Path(name)
    target = source.with_suffix(".png")
    target.write_bytes(bytes(resvg_py.svg_to_bytes(svg_string=source.read_text(), width=124, height=124)))
    print(f"Saved {target}")
PY
