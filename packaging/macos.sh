#!/usr/bin/env bash
# Packs a build for Apple's own chips into dist/sonavelt-aarch64-macos.zip, which holds Sonavelt.app. Runs on a Mac, an
# Intel one too. Run `cargo build --release --target aarch64-apple-darwin` first. Signed without an Apple account (ad hoc), so macOS asks before opening it the first time.
set -euo pipefail
cd "$(dirname "$0")/.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

app="$work/Sonavelt.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$work/icon.iconset"
install -m755 "${1:-target/aarch64-apple-darwin/release/sonavelt}" "$app/Contents/MacOS/sonavelt"
install -m644 LICENSE "$app/Contents/Resources/LICENSE"
for size in 16 32 128 256 512; do
    sips -z $size $size packaging/macos-icon.png --out "$work/icon.iconset/icon_${size}x$size.png" >/dev/null
    sips -z $((size * 2)) $((size * 2)) packaging/macos-icon.png --out "$work/icon.iconset/icon_${size}x$size@2x.png" >/dev/null
done
iconutil -c icns "$work/icon.iconset" -o "$app/Contents/Resources/icon.icns"
cat > "$app/Contents/Info.plist" <<EOF2
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Sonavelt</string>
    <key>CFBundleDisplayName</key><string>Sonavelt</string>
    <key>CFBundleIdentifier</key><string>org.sonavelt.Sonavelt</string>
    <key>CFBundleExecutable</key><string>sonavelt</string>
    <key>CFBundleIconFile</key><string>icon</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSMinimumSystemVersion</key><string>12.0</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.music</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSLocalNetworkUsageDescription</key><string>To play from a music server on your own network, if you connect one.</string>
</dict>
</plist>
EOF2
codesign --force --sign - "$app"
codesign --verify --strict "$app"

mkdir -p dist
rm -f dist/sonavelt-aarch64-macos.zip
ditto -ck --keepParent "$app" dist/sonavelt-aarch64-macos.zip
