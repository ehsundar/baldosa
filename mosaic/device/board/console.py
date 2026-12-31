"""Send commands to the running app without restarting it. Used by ./dev.

console.py PORT CMD [CMD...]   run commands in order. Handled here instead of on the board:
    shot FILE.png    save what is on the screen
    time             set the board's clock to this computer's local time
    sleep SECONDS    wait
    push FILE.app    install a package
    screen FILE.json show a Baldosa UI (BUI) document
    fixtures FOLDER  show every BUI fixture. Fails if one does not open or the board crashes
    logs SECONDS     show what the board prints. Exits with 1 if it crashes
    wifi load FILE   save the networks listed in a JSON file on the board
    wifi add         ask for a Wi-Fi network and save it on the board
"""
import calendar
import getpass
import json
import struct
import sys
import time
import zlib

import serial

from logs import CRASH_MARKERS


CORNER = 70  # pixels: the radius of the visible screen, measured from a photo (docs/hardware.md)


def covered(x, y, width, height):
    dx = max(CORNER - x, x - (width - 1 - CORNER), 0)
    dy = max(CORNER - y, y - (height - 1 - CORNER), 0)
    return dx * dx + dy * dy > CORNER * CORNER


def png(width, height, pixels):
    rows = bytearray()
    for y in range(height):
        rows.append(0)
        for x, (value,) in enumerate(struct.iter_unpack("<H", pixels[y * width * 2:(y + 1) * width * 2])):
            if covered(x, y, width, height):
                rows += b"\x60\x60\x60"
                continue
            rows += bytes(((value >> 11) * 255 // 31, (value >> 5 & 63) * 255 // 63, (value & 31) * 255 // 31))

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")


def wifi_add(network, password):
    return f"wifi_add {network.encode().hex()} {password.encode().hex()}"


def show_logs(link, seconds):
    output = b""
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        line = link.readline()
        output += line
        sys.stdout.buffer.write(line)
        sys.stdout.buffer.flush()
    if any(marker in output for marker in CRASH_MARKERS):
        sys.exit("CRASH detected in the log above")


def command(link, text):
    name, _, args = text.partition(" ")
    package = b""
    if text.startswith("wifi load "):
        with open(text[10:]) as file:
            networks = json.load(file)
        for network in networks:
            command(link, wifi_add(network["name"], network["password"]))
        print(f"Saved {len(networks)} Wi-Fi network(s) on the board")
        return
    if name == "sleep":
        time.sleep(float(args))
        return
    if name == "logs":
        link.timeout = 0.2
        show_logs(link, float(args))
        link.timeout = 10
        return
    if name == "fixtures":
        with open(f"{args}/index.json") as file:
            index = json.load(file)
        screens = [entry for entry in index["fixtures"] if entry["kind"] == "screen"]
        for entry in screens:
            print(entry["name"])
            command(link, f"screen {args}/{entry['file']}")
            time.sleep(0.4)  # until it has slid in and is drawn
        command(link, "info")
        command(link, "home")
        print(f"All {len(screens)} fixtures opened")
        return
    if name in ("push", "screen"):
        with open(args, "rb") as file:
            package = file.read()
        text = f"{name} {len(package)}"
    elif text == "wifi add":
        network = input("Network name: ")
        password = getpass.getpass("Password (not shown): ")
        text = wifi_add(network, password)
    elif name == "shot":
        text = "shot"
    elif text == "time":
        text = f"time {calendar.timegm(time.localtime())}"
    link.write(text.encode() + b"\n")
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        line = link.readline().rstrip()
        # The log may be cut off in the middle of a line, with the answer right after it
        log, answer, rest = line.partition(b"#SHOT ")
        if log and answer:
            print(log.decode(errors="replace"))
            line = answer + rest
        if line == b"#OK":
            return
        if line.startswith(b"#ERROR"):
            sys.exit(f"{name}: {line[1:].decode()}")
        if line.startswith(b"#FAILED"):
            sys.exit(f"{name}: {line[8:].decode()}")
        if line == b"#MORE":
            link.write(package[:1024])
            package = package[1024:]
            continue
        if line.startswith(b"#SHOT"):
            width, height = map(int, line.split()[1:])
            data = link.read(width * height * 2)
            if len(data) != width * height * 2:
                sys.exit("screenshot was cut off, try again")
            with open(args or "screen.png", "wb") as file:
                file.write(png(width, height, data))
            print(f"Saved {args or 'screen.png'}")
        elif line:
            print(line.decode(errors="replace"))
            if any(marker in line for marker in CRASH_MARKERS):
                show_logs(link, 1)
                sys.exit(f"{name}: the board crashed")
    sys.exit(f"{name}: no answer. Is the mosaic system running? Try ./dev run os")


port, *commands = sys.argv[1:]
link = serial.Serial(timeout=10)
link.port = port
link.dtr = link.rts = True  # any other combination can restart the board
link.open()
with link:
    for text in commands:
        command(link, text)
