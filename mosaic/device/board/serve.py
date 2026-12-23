"""Serve the store folder to the board over the local network. Used by ./dev serve.

serve.py PORT     PORT is the board's USB port, or empty if it is not connected
"""
import functools
import http.server
import pathlib
import subprocess
import sys

HTTP_PORT = 8080
here = pathlib.Path(__file__).resolve().parent


def own_address():
    """The address in the local network. Skips VPNs, which the board cannot reach."""
    for name in subprocess.run(["ifconfig", "-l"], capture_output=True, text=True).stdout.split():
        if name.startswith("en"):
            found = subprocess.run(["ipconfig", "getifaddr", name], capture_output=True, text=True).stdout.strip()
            if found:
                return found
    sys.exit("this computer is not connected to a local network")


address = f"http://{own_address()}:{HTTP_PORT}"
handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=here.parent / "store")
with http.server.ThreadingHTTPServer(("", HTTP_PORT), handler) as server:
    print(f"Store at {address}. Everyone in this network can read it. Ctrl+C to stop", flush=True)
    if sys.argv[1]:
        subprocess.run([sys.executable, here / "console.py", sys.argv[1], f"store {address}"], check=False)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        print()
