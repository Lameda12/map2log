#!/bin/sh
# Packs one built program for release: scripts/package.sh <name> <program> <new-york.idx>
# Makes dist/<name>.zip with New York inside, and dist/<name>.tar.gz without it: install.sh
# downloads that map on its own, so the release holds it once for all systems.
set -eu
name=$1
map=$(cd "$(dirname -- "$3")" && pwd)/$(basename -- "$3")
cd "$(dirname -- "$0")/.."
work=dist/$name
mkdir -p dist
mkdir "$work" # stops here if this name was packed before
cp "$2" "$work/map2log"
chmod 755 "$work/map2log"
cp install.sh LICENSE README.md "$work/"
python3 scripts/notices.py > "$work/THIRD_PARTY.txt"
cd dist
tar -czf "$name.tar.gz" "$name"
cp "$map" "$name/new-york.idx"
zip -qr "$name.zip" "$name"
