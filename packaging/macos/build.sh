#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
version=$(cargo metadata --locked --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["packages"][0]["version"])')
export MACOSX_DEPLOYMENT_TARGET=12.0
cargo build --locked --release
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
volume="$work/image"
app="$volume/NanoVNA-F Studio.app"
icons="$work/Studio.iconset"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$icons" dist
for size in 16 32 128 256 512; do
    cp "assets/studio-$size.png" "$icons/icon_${size}x${size}.png"
    cp "assets/studio-$((size * 2)).png" "$icons/icon_${size}x${size}@2x.png"
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/Studio.icns"
install -m 755 "${CARGO_TARGET_DIR:-target}/release/nanovna-desktop" "$app/Contents/MacOS/NanoVNA-F-Studio"
cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>io.github.nanovna-f-studio</string>
<key>CFBundleName</key><string>NanoVNA-F Studio</string>
<key>CFBundleIconFile</key><string>Studio.icns</string>
<key>CFBundleExecutable</key><string>NanoVNA-F-Studio</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
EOF
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
ln -s /Applications "$volume/Applications"
dmg="dist/NanoVNA-F-Studio-$version-macOS-$(uname -m).dmg"
hdiutil create -ov -format UDZO -volname "NanoVNA-F Studio" -srcfolder "$volume" "$dmg"
hdiutil verify "$dmg"
mkdir "$work/mounted"
hdiutil attach -readonly -nobrowse -mountpoint "$work/mounted" "$dmg"
ditto "$work/mounted/NanoVNA-F Studio.app" "$work/installed.app"
hdiutil detach "$work/mounted"
codesign --verify --strict "$work/installed.app"
"$work/installed.app/Contents/MacOS/NanoVNA-F-Studio" --demo &
pid=$!
sleep 6
kill -0 "$pid"
kill "$pid"
wait "$pid" || true
