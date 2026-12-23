"""Send commands to the running app without restarting it. Used by ./dev.

console.py PORT CMD [CMD...]   run commands in order. Handled here instead of on the board:
    shot FILE.png    save what is on the screen
    time             set the board's clock to this computer's local time
    sleep SECONDS    wait
"""
import calendar
import struct
import sys
import time
import zlib

import serial


def png(width, height, pixels):
    rows = bytearray()
    for y in range(height):
        rows.append(0)
        for (value,) in struct.iter_unpack("<H", pixels[y * width * 2:(y + 1) * width * 2]):
            rows += bytes(((value >> 11) * 255 // 31, (value >> 5 & 63) * 255 // 63, (value & 31) * 255 // 31))

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")


def command(link, text):
    name, _, args = text.partition(" ")
    if name == "sleep":
        time.sleep(float(args))
        return
    if name == "shot":
        text = "shot"
    elif text == "time":
        text = f"time {calendar.timegm(time.localtime())}"
    link.write(text.encode() + b"\n")
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        line = link.readline().rstrip()
        if line == b"#OK":
            return
        if line.startswith(b"#ERROR"):
            sys.exit(f"{text}: {line[1:].decode()}")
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
    sys.exit(f"{text}: no answer. Is an app using components/box running?")


port, *commands = sys.argv[1:]
link = serial.Serial(timeout=10)
link.port = port
link.dtr = link.rts = True  # any other combination can restart the board
link.open()
with link:
    for text in commands:
        command(link, text)
