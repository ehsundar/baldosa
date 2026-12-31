#!/usr/bin/env python3
"""Sends a recording to a local scribe as a device would, a second at a time, and prints the answers.

    afconvert -f WAVE -d LEI16@22050 -c 1 meeting.m4a meeting.wav
    scribe/tools/send.py meeting.wav <user id> [--fast] [--record]

With --record the server keeps the sound as well. At the end the session is stopped, as on the device.

It calls the app itself (127.0.0.1:8094), past the gateway, so only a development server can be reached this way.
"""

import datetime
import json
import sys
import time
import urllib.request
import uuid
import wave

RATE = 22_050


def mu_law(sample):
    sign = 0x80 if sample < 0 else 0
    sample = min(abs(sample), 32_635) + 132
    exponent = sample.bit_length() - 8
    return ~(sign | exponent << 4 | (sample >> (exponent + 3) & 0x0F)) & 0xFF


def post(path, user, body=b""):
    request = urllib.request.Request(
        f"http://127.0.0.1:8094/v1/device/sound/{path}",
        data=body,
        headers={
            "Content-Type": "audio/basic",
            "X-Auth-User-Id": user,
            "X-Auth-Email": "desk@example.test",
            "X-Auth-Permissions": "scribe.device.*",
        },
    )
    with urllib.request.urlopen(request) as answer:
        return answer.read()


def main():
    path, user = sys.argv[1:3]
    with wave.open(path) as w:
        assert (w.getnchannels(), w.getsampwidth(), w.getframerate()) == (1, 2, RATE), "16 bits, mono, 22050 Hz"
        frames = memoryview(w.readframes(w.getnframes())).cast("h")
    session, start, slowest = uuid.uuid4(), time.time(), 0
    fast = "--fast" in sys.argv
    said = start - (len(frames) / RATE if fast else 0)  # fast: as if it had just ended
    pieces = [bytes(map(mu_law, frames[i : i + RATE])) for i in range(0, len(frames), RATE)]
    for i, piece in enumerate(pieces):
        about = f"seq={i + 1}&at={int(said * 1000) + i * 1000}&day={datetime.date.today()}"
        about += "&fresh=true" * (i == 0) + "&end=true" * (i + 1 == len(pieces)) + "&record=true" * ("--record" in sys.argv)
        before = time.time()
        heard = json.loads(post(f"{session}?{about}", user, piece))
        took = time.time() - before
        slowest = max(slowest, took)
        for line in heard["lines"]:
            print(f"  {line['at']} {line['lang']}  {line['text']}")
        print(f"{i + 1:>4} {took * 1000:4.0f} ms  … {heard['open']}")
        if not fast:
            time.sleep(max(0, start + i + 1 - time.time()))
    post(f"{session}/end", user)
    print(f"slowest answer: {slowest * 1000:.0f} ms; sound: {len(frames) / RATE:.0f} s, all in {time.time() - start:.0f} s")


main()
