#!/bin/sh
# Lists every Rust package compiled into the programs with its licence, then each licence text (once per distinct text).
cd "$(dirname "$0")/.."
cargo metadata --format-version 1 --filter-platform x86_64-pc-windows-gnu | python3 -c '
import json, sys, glob, os
m = json.load(sys.stdin)
own = set(m["workspace_members"])
ps = sorted((p for p in m["packages"] if p["id"] not in own), key=lambda p: p["name"])
texts = {}
for p in ps:
    print("%s %s  [%s]  %s" % (p["name"], p["version"], p["license"] or "see its repository", p["repository"] or ""))
    d = os.path.dirname(p["manifest_path"])
    for f in sorted(glob.glob(d + "/LICEN[SC]E*") + glob.glob(d + "/COPYING*") + glob.glob(d + "/license-*")):
        if os.path.isfile(f):
            texts.setdefault(open(f, encoding="utf-8", errors="replace").read().strip(), []).append(p["name"])
for t, names in texts.items():
    print("\n" + "=" * 100 + "\n" + ", ".join(dict.fromkeys(names)) + "\n\n" + t)
' > licenses/rust-crates.txt
