#!/bin/sh
# check-release.sh v1.0.0: the signed files in release/out belong together, to this source's version and to one of Rune's keys.
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[ "$1" = "v$version" ] || { echo "the tag says $1, the source $version"; exit 1; }
cd release/out
said() { python3 -c "import json;print(json.load(open('Rune-Update.json'))['$1'])"; }
[ "$(said version)" = "$version" ] && [ "$(said product)" = Rune ] || { echo "the manifest is another version's"; exit 1; }
[ "$(said sha256)" = "$(sha256sum Rune-Setup.exe | cut -d' ' -f1)" ] && [ "$(said size)" = "$(wc -c < Rune-Setup.exe | tr -d ' ')" ] || { echo "the setup is not the signed one"; exit 1; }
while read -r key; do
  [ -n "$key" ] && minisign -Vm Rune-Update.json -P "$key" && exit 0
done < "${KEYS:-../../crates/share/src/keys.txt}"
echo "no signature of Rune's"; exit 1
