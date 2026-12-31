#!/usr/bin/env python3
"""Checks and tests for what changed, and for whatever depends on it (`just check-changed`).

    just check-changed              everything since origin/main, with uncommitted and new files
    just check-changed HEAD         only what is not committed
    just check-changed --list       say what would run, and stop

It runs the same commands as `just check`, `just test` and `just build-web`, so the build files are shared
with them. `just ci` stays the full run. Cargo commands run one after another (they share a lock); the web
apps and the device's tests run at the same time as them.
"""

import functools
import json
import os
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PG = os.environ.get("DEV_PG", "localhost:55432")
APPS = ["identity", "tiles", "todos", "cms", "store", "messaging", "mosaic", "stats", "scribe"]
WEB = ["bui/web", "todos/web", "cms/web", "store/web", "admin/web", "mosaic/web", "scribe/web", "tiles/clients/web"]
DEVICE = "mosaic/device/"
# What a change to one of these can break is everything built from them.
ALL_RUST = ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "clippy.toml", ".cargo/")
ALL_WEB = ("package.json", "pnpm-lock.yaml", "pnpm-workspace.yaml")
# Files that a crate reads from outside its own folder.
READ_BY = {
    "scribe/tinyasr/": ["scribe"],
    "bui/contracts/": ["bui", "bui-server"],
    "tiles/contracts/": ["tiles", "tiles-core"],
    "messaging/server/copy/": ["cms"],
    "store/catalogue.json": ["store"],
    "mosaic/apps/": ["mosaic"],
    "mosaic/contracts/": ["mosaic"],
    "mosaic/device/components/box/include/": ["mosaic"],
    "mosaic/device/signing-key.pub.der": ["mosaic"],
    "config/": ["baldosa"],
    "platform/config/": ["baldosa"],
}


def out(*cmd):
    return subprocess.run(cmd, cwd=ROOT, check=True, capture_output=True, text=True).stdout


def changed_files(base):
    start = out("git", "merge-base", base, "HEAD").strip()
    # --no-renames: a moved file also counts where it was.
    names = out("git", "diff", "--name-only", "--no-renames", "-z", start)
    names += out("git", "ls-files", "--others", "--exclude-standard", "-z")
    return sorted({n for n in names.split("\0") if n})


@functools.cache
def workspace():
    return json.loads(out("cargo", "metadata", "--no-deps", "--offline", "--format-version", "1"))


def crates_to_test(files):
    meta = workspace()
    folder, uses = {}, {}
    for p in meta["packages"]:
        folder[p["name"]] = str(Path(p["manifest_path"]).parent.relative_to(ROOT.resolve())) + "/"
        uses[p["name"]] = {d["name"] for d in p["dependencies"] if d.get("path")}
    if any(f.startswith(ALL_RUST) for f in files):
        return set(folder), set(folder)
    direct = set()
    for f in files:
        # The innermost crate: bus/server is not a part of bus.
        # Texts count, since crates compile some in (cms/server/seed); documentation does not.
        owners = [c for c, d in folder.items() if f.startswith(d)]
        if owners and "/docs/" not in f and not f.endswith("README.md"):
            direct.add(max(owners, key=lambda c: len(folder[c])))
        for path, readers in READ_BY.items():
            if f.startswith(path):
                direct.update(readers)
    every = set(direct)
    while more := {c for c in folder if uses[c] & every} - every:
        every |= more
    return direct, every


def cargo_test(crate):
    cmd = ["cargo", "test", "-p", crate]
    if crate in ("bus", "bui-server"):
        cmd.append("--all-features")
    role = "bus" if crate in ("bus", "bus-app") else crate
    env = {}
    if role == "bus" or crate in APPS:
        env["DATABASE_URL"] = f"postgres://{role}_dev:{role}_dev@{PG}/baldosa_dev"
    return (f"cargo test -p {crate}", cmd, env)


def rust_steps(files):
    direct, crates = crates_to_test(files)
    if not crates:
        return []
    steps = [
        ("cargo fmt", ["cargo", "fmt", "--all", "--check"], {}),
        (
            "clippy, the whole workspace",
            "cargo clippy --workspace --all-targets --all-features -- -D warnings".split(),
            {"SQLX_OFFLINE": "true"},
        ),
    ]
    if "bus" in direct:
        url = f"postgres://bus_dev:bus_dev@{PG}/baldosa_dev"
        steps.append(("the bus's query cache", ["bus/prepare.sh", "--check"], {"BUS_DATABASE_URL": url}))
    if apps := [a for a in APPS if a in direct]:
        steps.append((f"query caches: {', '.join(apps)}", ["just", "sqlx-prepare", "--check", *apps], {}))
    if crates & {"bui", "tiles", "tiles-core"}:
        steps.append(("contracts are up to date", ["just", "gen-check"], {}))
    return steps + [cargo_test(c) for c in sorted(crates)]


def web_steps(files):
    everything = any(f in ALL_WEB for f in files) or any(f.startswith("bui/web/") for f in files)
    steps = []
    for app in WEB:
        mine = any(f.startswith(app + "/") for f in files)
        mine |= app == "bui/web" and any(f.startswith("bui/contracts/") for f in files)
        mine |= app == "tiles/clients/web" and any(f.startswith(("bui/contracts/", "tiles/contracts/")) for f in files)
        if not (mine or everything):
            continue
        scripts = json.loads((ROOT / app / "package.json").read_text())["scripts"]
        run = [s for s in ("lint", "gen:check", "test", "build") if s in scripts]  # build checks the types too
        steps.append((f"{app}: {', '.join(run)}", ["bash", "-ec", "; ".join(f"pnpm -C {app} {s}" for s in run)], {}))
    if everything:
        steps.append(("print check", ["just", "print-check", "--if-chrome"], {}))
    return steps


@functools.cache
def device_tests():
    return [t.removesuffix("/test/test.c") for t in out("git", "ls-files", f"{DEVICE}*/test/test.c").split()]


def device_steps(files):
    tests = device_tests()
    shared = (DEVICE + "components/", DEVICE + "os/", DEVICE + "dev", "mosaic/contracts/", "bui/contracts/", "tiles/contracts/")
    everything = any(f.startswith(shared) for f in files)
    names = [Path(t).name for t in tests if everything or any(f.startswith(t + "/") for f in files)]
    steps = [(f"device test: {n}", ["just", "device", "test", n], {}) for n in names]
    packages = {f.split("/")[2] for f in files if f.startswith("mosaic/apps/") and f.count("/") > 2}
    packages = sorted(p for p in packages if (ROOT / "mosaic/apps" / p / "app.json").exists())
    return steps, [(f"mosaic app: {p}", ["just", "run", "mosaic", "check", f"mosaic/apps/{p}"], {}) for p in packages]


def other_steps(files):
    steps = []
    if any(f.startswith("platform/caddy/") for f in files):
        steps.append(("the gateway's configuration", ["just", "caddy-check"], {}))
    for f in files:
        if f.endswith(".sh") and (ROOT / f).exists():
            steps.append((f"bash -n {f}", ["bash", "-n", f], {}))
    if "justfile" in files:
        steps.append(("the justfile can be read", ["just", "--list"], {}))
    if any(f.startswith(("scripts/", ".claude/hooks/")) for f in files):
        steps.append(("scripts' tests", ["python3", "scripts/test_scripts.py"], {}))
    return steps


def uncovered(files):
    """Changed files that select no check by themselves, documentation left out."""
    def selects(f):
        device, packages = device_steps([f])
        return rust_steps([f]) or web_steps([f]) or device or packages or other_steps([f])

    return [f for f in files if not f.endswith(".md") and "/docs/" not in f and not f.startswith("docs/") and not selects(f)]


def run(step):
    name, cmd, env = step
    began = time.time()
    with tempfile.TemporaryFile("w+") as log:
        code = subprocess.run(cmd, cwd=ROOT, env={**os.environ, **env}, stdout=log, stderr=subprocess.STDOUT).returncode
        log.seek(0)
        text = log.read()
    print(f"{'ok  ' if code == 0 else 'FAIL'} {name} ({time.time() - began:.0f} s)", flush=True)
    return name, code, text


def main():
    args = [a for a in sys.argv[1:] if a != "--list"]
    base = args[0] if args else "origin/main"
    files = changed_files(base)
    if not files:
        print(f"Nothing changed since {base}.")
        return 0
    device, packages = device_steps(files)
    notes = []
    if device and not (ROOT / DEVICE / "os/managed_components").exists():
        # ESP-IDF's component manager fetches it; a machine that never built the device's system has none.
        notes.append(f"NOT RUN: {len(device)} device tests; `just device build os` fetches what they need.")
        if any(f.startswith(DEVICE) for f in files):
            print(f"FAIL the device's code changed. {notes[0]}")
            return 1
        device = []
    if unknown := uncovered(files):
        notes.append("No check covers: " + ", ".join(unknown))
    cargo = rust_steps(files) + packages  # one after another
    side = web_steps(files) + device + other_steps(files)  # at the same time
    print(f"{len(files)} files changed since {base}; {len(cargo) + len(side)} checks.", flush=True)
    if "--list" in sys.argv:
        print("\n".join([f"  {name}" for name, *_ in cargo + side] + notes))
        return 0
    with ThreadPoolExecutor(max_workers=3) as pool:
        beside = [pool.submit(run, s) for s in side]
        results = [run(s) for s in cargo] + [b.result() for b in beside]
    failed = [(n, t) for n, code, t in results if code != 0]
    for name, text in failed:
        print(f"\n--- {name}\n" + "\n".join(text.splitlines()[-60:]))
    print(f"\n{len(failed)} of {len(results)} failed." if failed else f"\nAll {len(results)} passed." if results else "")
    print("\n".join(notes))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
