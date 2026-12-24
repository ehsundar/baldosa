"""Make os/main/zones.inc from the time zone database: every country's zones, with their rules for summer time. And
os/test/changes.inc, when clocks really change by these rules, to test zone.c with.

uv run --no-project --with tzdata python board/zones.py

Run it when a country changes its rules (https://www.iana.org/time-zones). Devices get them with the next firmware.
"""
import importlib.metadata
import importlib.resources
import pathlib
from datetime import datetime, timezone
from zoneinfo import ZoneInfo

DATA = importlib.resources.files("tzdata") / "zoneinfo"
OUTPUT = pathlib.Path(__file__).resolve().parent.parent / "os/main/zones.inc"
# More than 50 rows on one page are no fun, so America is two regions
SOUTH = set("AR BO BR CL CO EC FK GF GS GY PE PY SR UY VE".split())


def rule(zone):
    """The last line of a zone's file is its rule from now on, as POSIX writes it: GMT0BST,M3.5.0/1,M10.5.0"""
    return (DATA / zone).read_bytes().rstrip(b"\n").rpartition(b"\n")[2].decode()


rows, seen, names = [], set(), {}
for line in (DATA / "zone.tab").read_text().splitlines():
    if line.startswith("#"):
        continue
    country, _, zone = line.split("\t")[:3]
    area, _, place = zone.partition("/")
    if area == "Antarctica" or (country, rule(zone)) in seen:
        continue  # the first one with this rule in a country is its largest
    seen.add((country, rule(zone)))
    names.setdefault(rule(zone), zone)
    region = {"America": "South America" if country in SOUTH else "North America", "Atlantic": "Atlantic Ocean",
              "Indian": "Indian Ocean", "Pacific": "Pacific Ocean", "Arctic": "Europe"}.get(area, area)
    rows.append((region, place.rpartition("/")[2].replace("_", " "), country, rule(zone)))

rows.sort()
OUTPUT.write_text(f"// Made by board/zones.py from tzdata {importlib.metadata.version('tzdata')}. Sorted by region, then by place\n"
                  + "".join('{"%s", "%s", "%s", "%s"},\n' % row for row in rows))
print(f"{len(rows)} zones, {len({row[3] for row in rows})} rules")


def offset(zone, at):
    return int(datetime.fromtimestamp(at, timezone.utc).astimezone(zone).utcoffset().total_seconds())


# For each rule, the offset at the start of 2028 and every change until 2033: "rule", time, offset. Before 2028, a country may
# still do something else once, which a rule cannot say. In tzdata 2026.6 that is Cuba, on summer time until November 2027.
START, END, STEP = 1830297600, 1988150400, 6 * 3600
changes = []
for text, name in sorted(names.items()):
    zone = ZoneInfo.from_file((DATA / name).open("rb"), key=name)
    last = offset(zone, START)
    changes.append((text, START, last))
    for at in range(START, END, STEP):
        if offset(zone, at + STEP) != last:
            low, high = at, at + STEP
            while high - low > 1:
                middle = (low + high) // 2
                low, high = (middle, high) if offset(zone, middle) == last else (low, middle)
            last = offset(zone, high)
            changes.append((text, high, last))
(OUTPUT.parent.parent / "test/changes.inc").write_text(
    "// Made by board/zones.py. A rule, a moment, and the offset from then on\n" + "".join('{"%s", %d, %d},\n' % c for c in changes))
print(f"{len(changes)} changes to test")
