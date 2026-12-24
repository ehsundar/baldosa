#!/usr/bin/env bash
# Regenerates the icon font and its table. Only needed when BUI gets new icons or docs/baldosa-logo changes.
# BUI's name = Phosphor's name: Baldosa's own font has the codes of Phosphor. Needs node.
set -euo pipefail
cd "$(dirname "$0")"
out=$PWD
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
(cd "$work" && npm pack --silent @phosphor-icons/web@2.1.2 >/dev/null && tar xzf ./*.tgz)
phosphor=$work/package/src

fill='admin=shield-star calendar=calendar clock=clock coin=coin colour=palette copy=copy delete=trash
 edit=pencil-simple error=x-circle flag=flag gift=gift grid=squares-four hide=eye-slash image=image info=info
 location=map-pin lock=lock mail=envelope phone=phone settings=gear-six share=share-network show=eye ticket=ticket
 user=user wallet=wallet warning=warning archive=archive filter=funnel folder=folder inbox=tray star=star tag=tag
 print=printer'
bold='add=plus back=caret-left check=check chevron_right=caret-right close=x external=arrow-square-out
 history=clock-counter-clockwise link=link menu=list refresh=arrows-clockwise search=magnifying-glass
 sign_in=sign-in sign_out=sign-out more=dots-three undo=arrow-u-up-left'

codes=
collect() { # weight, pairs
    codes=
    local pair code
    for pair in $2; do
        code=$(grep -A1 -E "^\.ph-$1\.ph-${pair#*=}:before|\.ph-$1\.ph-${pair#*=}:before" "$phosphor/$1/style.css" \
            | grep -oE '\\[0-9a-f]{4}' | head -1 | tr -d '\\')
        [ -n "$code" ] || { echo "error: no Phosphor icon '${pair#*=}'" >&2; exit 1; }
        codes+=",0x$code"
        echo "{\"${pair%%=*}\", \"\\u$code\"}," >> "$out/bui_icons.inc"
    done
    codes=${codes#,}
}
echo "// Made by generate.sh" > "$out/bui_icons.inc"
collect fill "$fill"; fill_codes=$codes
collect bold "$bold"; bold_codes=$codes
npx --yes lv_font_conv@1.5.3 --bpp 4 --size 32 --format lvgl --no-compress --lv-include lvgl.h \
    --lv-font-name bui_font_icons -o "$out/bui_font_icons.c" \
    --font "$out/../../../../../docs/baldosa-logo/icons/baldosa-icons.ttf" -r "$fill_codes,$bold_codes"
