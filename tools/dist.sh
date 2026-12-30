#!/bin/sh
# Builds dist/Rune-Setup.exe on Linux (needs: rustup target x86_64-pc-windows-gnu, mingw-w64, nsis).
set -eu
cd "$(dirname "$0")/.."
target=x86_64-pc-windows-gnu
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cargo build --release --target $target -p rune-engine -p rune-app
rm -rf dist && mkdir -p dist/app/assets
out=target/$target/release
cp $out/RuneRecorder.exe $out/RuneStudio.exe dist/app/
# The compiler leaves some names in now and then.
x86_64-w64-mingw32-strip dist/app/*.exe
# Icons and the English words are inside the programs.
for d in brand lang sounds fonts uifonts models webview; do cp -r assets/$d dist/app/assets/; done
cp assets/app.ico dist/app/assets/
cp LICENSE dist/app/LICENSE.txt
cp THIRD-PARTY-NOTICES.md dist/app/
cp -r licenses dist/app/
(cd installer && makensis -V2 -DVERSION="$version" -DDIST=../dist/app -DOUT=../dist/Rune-Setup.exe rune.nsi)
ls -l dist/Rune-Setup.exe
