#!/bin/bash
# Run from the repository root on a Mac after cargo build --locked --release.
set -euo pipefail
version=$(awk -F'"' '/^version = /{print $2;exit}' Cargo.toml)
arch=$(uname -m)
build=target/release
if [[ "${CARGO_BUILD_TARGET:-}" == aarch64-apple-darwin ]]; then
    arch=arm64
    build=target/aarch64-apple-darwin/release
fi
app=dist/QueryDesk.app
image="dist/QueryDesk-$version-macOS-$arch.dmg"
mkdir -p dist
stage=$(mktemp -d "$PWD/dist/stage.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
test ! -e "$app"
mkdir -p "$stage/QueryDesk.app/Contents/"{MacOS,Resources}
contents="$stage/QueryDesk.app/Contents"
install -m 755 "$build/querydesk" "$contents/MacOS/querydesk"
lipo "$contents/MacOS/querydesk" -verify_arch "$arch"
cp LICENSE NOTICE "$contents/Resources/"
cat >"$contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>io.github.yidashi.QueryDesk</string>
<key>CFBundleName</key><string>QueryDesk</string>
<key>CFBundleExecutable</key><string>querydesk</string>
<key>CFBundleIconFile</key><string>QueryDesk.icns</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>${MACOSX_DEPLOYMENT_TARGET:-12.0}</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$contents/Info.plist"
# Encode the native 64px application icon as an ic12 (32pt @2x) resource.
python3 - "$contents/Resources/QueryDesk.icns" "$build" <<'PY'
import pathlib, struct, sys, zlib
def u32(i):
    return struct.pack(">I", i)
def chunk(kind, data):
    return u32(len(data)) + kind + data + u32(zlib.crc32(kind + data))
pixels = max(pathlib.Path(sys.argv[2], "build").glob("querydesk-*/out/logo.rgba"),key=lambda p:p.stat().st_mtime).read_bytes()
assert len(pixels) == 64 * 64 * 4
rows = b"".join(b"\0" + pixels[i:i+256] for i in range(0, len(pixels), 256))
png = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", u32(64)+u32(64)+bytes([8,6,0,0,0]))
       + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))
pathlib.Path(sys.argv[1]).write_bytes(b"icns"+u32(len(png)+16)+b"ic12"+u32(len(png)+8)+png)
PY
codesign --force --sign - --timestamp=none "$stage/QueryDesk.app"
codesign --verify --strict --verbose "$stage/QueryDesk.app"
ln -s /Applications "$stage/Applications"
hdiutil create -volname QueryDesk -srcfolder "$stage" -format UDZO -fs HFS+ "$image"
hdiutil verify "$image"
shasum -a 256 "$image"
mv "$stage/QueryDesk.app" "$app"
