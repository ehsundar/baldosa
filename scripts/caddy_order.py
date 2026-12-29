#!/usr/bin/env python3
"""Fails when a rule of the gateway can never be reached (`just caddy-check`).

    caddy adapt --config Caddyfile | scripts/caddy_order.py <name>

Among rules of which only the first match runs, one that comes after a wider path (`/mosaic/*` before
`/mosaic/api/*`) is dead: requests for an app's API then get the app's web page, with a 200.
"""

import json
import sys


def paths(route):
    return [p for m in route.get("match", []) for p in m.get("path", [])]


def hidden(routes):
    """(path, the wider path before it), at every depth."""
    found, before = [], {}
    for r in routes:
        seen = before.setdefault(r["group"], []) if r.get("group") else []
        for p in paths(r):
            found += [(p, wide) for wide in seen if wide.endswith("*") and p != wide and p.startswith(wide[:-1])]
        seen += paths(r)
        for h in r.get("handle", []):
            if h.get("handler") == "subroute":
                found += hidden(h["routes"])
    return found


def main():
    config = json.load(sys.stdin)
    found = [x for s in config["apps"]["http"]["servers"].values() for x in hidden(s.get("routes", []))]
    for path, wide in sorted(set(found)):
        print(f"{sys.argv[1]}: {path} is never reached, {wide} comes first")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
