"""Build a native module into a package. Used by ./dev, needs an activated ESP-IDF and a built system.

app.py APP       compile apps/APP into apps/APP/build/APP.app

Apps are compiled with exactly the settings and headers of the system, and contain only their own
code. Everything else is filled in when the system loads them. The format is in docs/modules.md.
"""
import base64
import concurrent.futures
import json
import os
import pathlib
import re
import shlex
import struct
import subprocess
import sys

from icon import read_icon

ROOT = pathlib.Path(__file__).resolve().parent.parent
SYSTEM = ROOT / os.environ.get("MOSAIC_SYSTEM", "os/build")
TOOL = "xtensa-esp32s3-elf-"


def read_manifest(folder):
    manifest = json.loads((folder / "app.json").read_text())
    limits = {"name": 31, "summary": 255}
    if not re.fullmatch(r"[a-z][a-z0-9_]{0,14}", folder.name):
        sys.exit("app names use a-z, 0-9 and _, start with a letter and have at most 15 characters")
    for key, limit in limits.items():
        if not 0 < len(manifest.get(key, "").encode()) <= limit:
            sys.exit(f"app.json: '{key}' is missing or longer than {limit} bytes")
    if not isinstance(manifest.get("version"), int) or manifest["version"] < 1:
        sys.exit("app.json: 'version' must be a whole number from 1")
    api = re.search(r"#define BOX_API\s+(\d+)", (ROOT / "components/box/include/box.h").read_text())
    screens = {"screens": manifest["screens"]} if "screens" in manifest else {}
    return {"id": folder.name, **screens, **{key: manifest[key] for key in ("name", "summary", "version")},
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
        sys.exit(f"apps cannot use: {', '.join(missing)}\nSee \"What apps can use\" in docs/modules.md")

    text = json.dumps(manifest, separators=(",", ":")).encode()
    header = b"MAPP" + struct.pack("<I", len(text)) + text
    package = output / f"{folder.name}.app"
    contents = header + bytes(-len(header) % 4) + elf.read_bytes()
    # The device runs only what is signed with the key of its system
    signature = subprocess.run(["openssl", "dgst", "-sha256", "-sign", ROOT / "signing-key.pem"], input=contents,
                               check=True, capture_output=True).stdout
    package.write_bytes(contents + signature)
    print(f"Built {package.relative_to(ROOT)}, {package.stat().st_size / 1024:.1f} KB")


build(ROOT / "apps" / sys.argv[1])
