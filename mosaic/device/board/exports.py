"""Generate the table of functions and variables that apps can use. Called by os/main/CMakeLists.txt.

exports.py NM LVGL_LIBRARY LVGL_FOLDER UI_HEADER BOX_HEADER LIST OUTPUT
"""
import pathlib
import re
import subprocess
import sys

nm, library, lvgl, ui_header, box_header, list_file, output = sys.argv[1:]


def words(path):
    text = re.sub(r"//.*|/\*.*?\*/", "", pathlib.Path(path).read_text(errors="replace"))
    return set(re.findall(r"\w+", text))


def functions(path, prefix):
    code = re.sub(r"//.*", "", pathlib.Path(path).read_text())
    return set(re.findall(rf"\b({prefix}\w+)\(", code)) | set(re.findall(r"LV_FONT_DECLARE\((\w+)\)", code))


# Of LVGL, everything that is compiled in and declared in a public header.
public = set()
for header in pathlib.Path(lvgl, "include/lvgl").rglob("*.h"):
    public |= words(header)
symbols = subprocess.run([nm, "--defined-only", "--extern-only", library], check=True, capture_output=True,
                         text=True).stdout
defined = {fields[2] for fields in map(str.split, symbols.splitlines()) if len(fields) == 3 and fields[1] in "TDRB"}

names = {name for name in defined & public if name.startswith("lv_")}
names |= functions(ui_header, "ui_") | functions(box_header, "box_")
for line in pathlib.Path(list_file).read_text().splitlines():
    names |= set(line.partition("#")[0].split())
names -= {"ui_nav_home", "ui_init"}  # for the system only

# Sorted by name, because loader.c uses a binary search. In assembly, because C would need each type.
lines = [".section .rodata.exports,\"a\"", ".align 4", ".global exports", "exports:"]
names = sorted(names, key=str.encode)
lines += [f".word name_{i}, {name}" for i, name in enumerate(names)]
lines += [".global export_count", "export_count:", f".word {len(names)}"]
lines += [f'name_{i}: .asciz "{name}"' for i, name in enumerate(names)]
pathlib.Path(output).write_text("\n".join(lines) + "\n")
