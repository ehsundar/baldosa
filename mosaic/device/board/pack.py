"""Make a package from an app's folder: app.json with icon.png in it. The server does the same (package.rs).

pack.py FOLDER OUTPUT.json

Only `baldosa mosaic check FOLDER` tells whether the app is right: this checks nothing but the names.
"""
import base64
import json
import pathlib
import sys

folder, output = map(pathlib.Path, sys.argv[1:])
package = json.loads((folder / "app.json").read_text())
if package["id"] != folder.resolve().name:
    sys.exit(f"{folder}/app.json: the id must be the name of the folder")
package["icon"] = base64.b64encode((folder / "icon.png").read_bytes()).decode()
output.parent.mkdir(parents=True, exist_ok=True)
output.write_text(json.dumps(package, separators=(",", ":"), ensure_ascii=False))
