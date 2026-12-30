#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
version=$(cargo metadata --locked --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["packages"][0]["version"])')
cargo build --release --locked
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
pkg="$work/pkg"
mkdir -p "$pkg/DEBIAN" "$pkg/usr/bin" "$pkg/usr/share/applications" "$work/debian" dist
install -m 755 "${CARGO_TARGET_DIR:-target}/release/nanovna-desktop" "$pkg/usr/bin/nanovna-f-studio"
for size in 16 32 64 128 256 512; do
    install -Dm644 "assets/studio-$size.png" "$pkg/usr/share/icons/hicolor/${size}x${size}/apps/nanovna-f-studio.png"
done
cat > "$pkg/usr/share/applications/nanovna-f-studio.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=NanoVNA-F Studio
Comment=Acquire and analyze vector network analyzer sweeps
Exec=nanovna-f-studio
Icon=nanovna-f-studio
Terminal=false
Categories=Science;Electronics;
EOF
touch "$work/debian/control"
deps=$(cd "$work" && dpkg-shlibdeps -O "$pkg/usr/bin/nanovna-f-studio" | sed 's/^shlibs:Depends=//')
arch=$(dpkg --print-architecture)
cat > "$pkg/DEBIAN/control" <<EOF
Package: nanovna-f-studio
Version: $version
Section: science
Priority: optional
Architecture: $arch
Maintainer: NanoVNA-F Studio <noreply@users.noreply.github.com>
Depends: $deps, libgl1, libegl1, libxkbcommon0, libxkbcommon-x11-0, libx11-6, libxcursor1, libxrandr2, libxi6, libwayland-client0
Recommends: xdg-desktop-portal
Description: Desktop sweep acquisition and analysis for the NanoVNA-F
EOF
dpkg-deb --root-owner-group --build "$pkg" "dist/nanovna-f-studio_${version}_${arch}.deb"
