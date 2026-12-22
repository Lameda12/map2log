#!/usr/bin/env python3
"""Prints the notices of everything that ships inside the map2log program."""
import json, pathlib, subprocess

root = pathlib.Path(__file__).resolve().parent.parent
print("""map2log contains the work below, each under its own terms. The map2log license covers
only the rest.

Map files (new-york.idx and every city you install) are databases derived from OpenStreetMap,
(c) OpenStreetMap contributors, and are themselves available under the Open Database License
1.0: https://opendatacommons.org/licenses/odbl/1-0/ and https://www.openstreetmap.org/copyright.
`map2log import` makes the same file from the same extract. Extracts are made by BBBike.org
and Geofabrik. The background map is served by OpenFreeMap (c) OpenMapTiles.
""")


def show(title, files):
    print("=" * 80, title, "=" * 80, "", sep="\n")
    for f in files:
        print(f.read_text(errors="replace").strip(), "\n")


print("=" * 80, "musl 1.2, part of the Linux programs", "=" * 80, """
Copyright (c) 2005-2020 Rich Felker, et al.

Permission is hereby granted, free of charge, to any person obtaining
a copy of this software and associated documentation files (the
"Software"), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
""", sep="\n")

for d in sorted((root / "web/vendor").iterdir()):
    show(f"{d.name} (web page)", sorted(d.glob("LICENSE*")))

meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked"], cwd=root))
used = {n["id"] for n in meta["resolve"]["nodes"]}
for p in sorted(meta["packages"], key=lambda p: p["name"]):
    if p["source"] and p["id"] in used:
        here = pathlib.Path(p["manifest_path"]).parent
        files = sorted(f for f in here.iterdir() if f.is_file() and f.name.upper().startswith(("LICEN", "COPYING", "NOTICE", "UNLICENSE")))
        show(f"{p['name']} {p['version']}: {p['license']}\n{p['repository'] or ''}", files)
