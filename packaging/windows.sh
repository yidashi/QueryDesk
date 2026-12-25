#!/usr/bin/env bash
# Build on Linux with the MinGW-w64 Rust target, NSIS 3, zip, and a notices file.
set -euo pipefail
notices=${1:?Pass the path to THIRD-PARTY-NOTICES.txt}
test -s "$notices"
version=$(awk -F'"' '/^version = /{print $2;exit}' Cargo.toml)
target=x86_64-pc-windows-gnu
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
cargo build --locked --release --target "$target"
bin="$CARGO_TARGET_DIR/$target/release"
out="$PWD/dist/QueryDesk-$version-Windows-x64"
mkdir -p dist
stage=$(mktemp -d "$PWD/dist/stage.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
cp "$bin/querydesk.exe" "$stage/QueryDesk.exe"
cp LICENSE NOTICE "$stage/"
sed 's/$/\r/' packaging/QueryDesk-Software.cmd > "$stage/QueryDesk-Software.cmd"
cp "$notices" "$stage/THIRD-PARTY-NOTICES.txt"
icon=$(ls -t "$bin"/build/querydesk-*/out/querydesk.ico | head -1)
makensis -V2 "-DVERSION=$version" "-DAPPICON=$(realpath "$icon")" "-DPAYLOAD=$stage" \
    "-DOUTFILE=$out-Setup.exe" packaging/windows.nsi
(cd "$stage" && zip -q -9 portable.zip QueryDesk.exe QueryDesk-Software.cmd LICENSE NOTICE THIRD-PARTY-NOTICES.txt)
mv "$stage/portable.zip" "$out-Portable.zip"
