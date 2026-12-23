"""Build an app into a package. Used by ./dev, needs an activated ESP-IDF and a built system.

app.py build APP       compile apps/APP into apps/APP/build/APP.app
app.py publish APP     copy that package into the store folder and list it in the catalogue

Apps are compiled with exactly the settings and headers of the system, and contain only their own
code. Everything else is filled in when the system loads them. The formats are in docs/apps.md.
"""
import base64
import concurrent.futures
import hashlib
import json
import pathlib
import re
import shlex
import struct
import subprocess
import sys
import zlib

ROOT = pathlib.Path(__file__).resolve().parent.parent
SYSTEM = ROOT / "os/build"
STORE = ROOT / "store"
ICON_SIZE = 64
TOOL = "xtensa-esp32s3-elf-"


def read_icon(path):
    """Return the opacity of every pixel of a 64 x 64 PNG with transparency."""
    data = path.read_bytes()
    chunks, position = {}, 8
    while position < len(data):
        length, kind = struct.unpack(">I4s", data[position:position + 8])
        chunks[kind] = chunks.get(kind, b"") + data[position + 8:position + 8 + length]
        position += length + 12
    width, height, depth, color, _, _, interlaced = struct.unpack(">IIBBBBB", chunks[b"IHDR"])
    if (width, height, depth, interlaced) != (ICON_SIZE, ICON_SIZE, 8, 0) or color not in (4, 6):
        sys.exit(f"{path} must be a {ICON_SIZE} x {ICON_SIZE} PNG with transparency (8 bits, not interlaced)")
    size = {4: 2, 6: 4}[color]
    rows, stride = zlib.decompress(chunks[b"IDAT"]), width * size
    previous, opacity = bytearray(stride), bytearray()
    for y in range(height):
        method, row = rows[y * (stride + 1)], bytearray(rows[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        for i in range(stride):
            left = row[i - size] if i >= size else 0
            corner = previous[i - size] if i >= size else 0
            up = previous[i]
            nearest = min((left, up, corner), key=lambda value: abs(left + up - corner - value))
            row[i] = (row[i] + (0, left, up, (left + up) // 2, nearest)[method]) & 255
        opacity += row[size - 1::size]
        previous = row
    return bytes(opacity)


def read_manifest(folder):
    manifest = json.loads((folder / "app.json").read_text())
    limits = {"name": 31, "summary": 255}
    if not re.fullmatch(r"[a-z][a-z0-9_]{0,14}", folder.name):
        sys.exit("app names use a-z, 0-9 and _, start with a letter and have at most 15 characters")
    for key, limit in limits.items():
        if not 0 < len(manifest.get(key, "").encode()) <= limit:
            sys.exit(f"app.json: '{key}' is missing or longer than {limit} bytes")
    if not re.fullmatch(r"#[0-9A-Fa-f]{6}", manifest.get("color", "")):
        sys.exit("app.json: 'color' must look like #FF453A")
    if not isinstance(manifest.get("version"), int) or manifest["version"] < 1:
        sys.exit("app.json: 'version' must be a whole number from 1")
    api = re.search(r"#define BOX_API\s+(\d+)", (ROOT / "components/box/include/box.h").read_text())
    return {"id": folder.name, **{key: manifest[key] for key in ("name", "summary", "version", "color")},
            "api": int(api[1]), "icon": base64.b64encode(read_icon(folder / "icon.png")).decode()}


def compiler_flags():
    """The command that compiled the system's main.c, without the parts about that file."""
    for entry in json.loads((SYSTEM / "compile_commands.json").read_text()):
        if entry["file"].endswith("os/main/main.c"):
            flags = shlex.split(entry["command"])
            break
    flags = flags[next(i for i, flag in enumerate(flags) if flag.endswith("gcc")) + 1:]
    kept = iter(flags)
    result = []
    for flag in kept:
        if flag in ("-o", "-c", "-MT", "-MF"):
            next(kept)
        elif flag != "-MD" and not flag.endswith("/os/main"):  # apps must not see the system's own headers
            result.append(flag)
    return result + ["-fPIC", "-fvisibility=hidden"]


def run(*command):
    result = subprocess.run([str(part) for part in command], capture_output=True, text=True)
    if result.stdout or result.stderr:
        print(result.stdout + result.stderr, file=sys.stderr, end="")
    if result.returncode:
        sys.exit(1)


def build(folder):
    manifest = read_manifest(folder)
    output = folder / "build"
    output.mkdir(exist_ok=True)
    flags = compiler_flags()
    sources = sorted((folder / "main").glob("*.c"))
    objects = [output / f"{source.stem}.o" for source in sources]
    with concurrent.futures.ThreadPoolExecutor() as pool:
        jobs = [pool.submit(run, TOOL + "gcc", *flags, f"-I{folder / 'main'}", "-c", source, "-o", target)
                for source, target in zip(sources, objects)]
        for job in jobs:
            job.result()

    # Keep one file with debug information, to look up the addresses in a crash log.
    debug, elf = output / f"{folder.name}.elf", output / f"{folder.name}.stripped.elf"
    run(TOOL + "gcc", "-nostartfiles", "-nostdlib", "-fPIC", "-shared", "-Wl,-e,app_main", "-Wl,--gc-sections",
        "-Wl,--strip-discarded", *objects, "-o", debug)
    run(TOOL + "strip", "--strip-unneeded", "--remove-section=.comment", "--remove-section=.dynamic",
        "--remove-section=.xt.lit", "--remove-section=.xt.prop", "--remove-section=.xtensa.info", debug, "-o", elf)

    symbols = subprocess.run([TOOL + "nm", "-D", "--undefined-only", debug], check=True, capture_output=True,
                             text=True).stdout
    exported = set(re.findall(r'\.asciz "(\w+)"', (SYSTEM / "esp-idf/main/exports.S").read_text()))
    missing = sorted({line.split()[-1] for line in symbols.splitlines()} - exported)
    if missing:
        sys.exit(f"apps cannot use: {', '.join(missing)}\nSee \"What apps can use\" in docs/apps.md")

    text = json.dumps(manifest, separators=(",", ":")).encode()
    header = b"MAPP" + struct.pack("<I", len(text)) + text
    package = output / f"{folder.name}.app"
    package.write_bytes(header + bytes(-len(header) % 4) + elf.read_bytes())
    print(f"Built {package.relative_to(ROOT)}, {package.stat().st_size / 1024:.1f} KB")
    return manifest, package


def publish(folder):
    manifest, package = build(folder)
    STORE.mkdir(exist_ok=True)
    catalog = STORE / "catalog.json"
    apps = json.loads(catalog.read_text())["apps"] if catalog.exists() else []
    old = next((app for app in apps if app["id"] == folder.name), None)
    data = package.read_bytes()
    entry = {**manifest, "size": len(data), "sha256": hashlib.sha256(data).hexdigest(),
             "file": f"{folder.name}-{manifest['version']}.app"}
    if old and old["version"] >= entry["version"] and old["sha256"] != entry["sha256"]:
        sys.exit(f"version {old['version']} is already in the store. Raise 'version' in app.json")
    (STORE / entry["file"]).write_bytes(data)
    apps = sorted([app for app in apps if app["id"] != folder.name] + [entry], key=lambda app: app["name"].lower())
    catalog.write_text(json.dumps({"apps": apps}, indent=1) + "\n")
    print(f"Published {manifest['name']}, version {manifest['version']}")


action, name = sys.argv[1:]
{"build": build, "publish": publish}[action](ROOT / "apps" / name)
