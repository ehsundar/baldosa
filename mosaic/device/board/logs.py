"""Reset the board, print its serial output for a fixed time, then exit.

Unlike `idf.py monitor` this needs no interactive terminal.
Exit code: 0 = fine, 1 = the firmware crashed, 2 = no output at all.
"""
import sys
import time

import serial

CRASH_MARKERS = (b"Guru Meditation", b"abort() was called", b"assert failed", b"Backtrace:", b"ESP_ERROR_CHECK failed",
                 b"stack overflow")


def main():
    port, seconds = sys.argv[1], float(sys.argv[2])
    output = b""
    with serial.Serial(port, 115200, timeout=0.1) as link:
        link.dtr = False
        link.rts = True  # hold in reset
        time.sleep(0.1)
        link.reset_input_buffer()
        link.rts = False
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            chunk = link.read(4096)
            output += chunk
            sys.stdout.buffer.write(chunk)
            sys.stdout.buffer.flush()

    print()
    if any(marker in output for marker in CRASH_MARKERS):
        sys.exit("CRASH detected in the log above")
    if not output:
        print("No output received", file=sys.stderr)
        sys.exit(2)


if __name__ == "__main__":
    main()
