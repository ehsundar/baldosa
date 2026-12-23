#!/usr/bin/env bash
# icon.sh APP ICON: make apps/APP/icon.png from a Phosphor icon (MIT, https://phosphoricons.com). Needs node and uv.
set -euo pipefail
target=$1/icon.png
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
(cd "$work" && npm pack --silent @phosphor-icons/web@2.1.2 >/dev/null && tar xzf ./*.tgz)
uv run --quiet --no-project --with pillow python - "$work/package/src/fill" "$2" "$target" <<'PY'
import re
import sys
from PIL import Image, ImageDraw, ImageFont

folder, name, target = sys.argv[1:]
code = re.search(rf"\.ph-{re.escape(name)}:before \{{\s*content: \"\\(\w+)\"", open(f"{folder}/style.css").read())
if not code:
    sys.exit(f"no icon called '{name}', see https://phosphoricons.com")
image = Image.new("RGBA", (64, 64), (255, 255, 255, 0))
ImageDraw.Draw(image).text((32, 32), chr(int(code[1], 16)), "white",
                           ImageFont.truetype(f"{folder}/Phosphor-Fill.ttf", 60), anchor="mm")
image.save(target)
print(f"Saved {target}")
PY
