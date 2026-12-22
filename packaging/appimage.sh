#!/usr/bin/env bash
# Packs target/release/sonavelt into dist/sonavelt-x86_64.AppImage. Run `cargo build --release` first.
# No libraries go in: the binary only needs glibc and what every desktop has (ALSA, OpenGL, Wayland or X11).
set -euo pipefail
cd "$(dirname "$0")/.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

fetch() { # url sha256 file
    curl -fsSL --retry 3 -o "$work/$3" "$1"
    echo "$2  $work/$3" | sha256sum -c --quiet
    chmod +x "$work/$3"
}
gh=https://github.com/AppImage
fetch $gh/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0 appimagetool
# the part that mounts the app when it starts; appimagetool would otherwise fetch whatever is newest
fetch $gh/type2-runtime/releases/download/20251108/runtime-x86_64 2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d runtime

app="$work/Sonavelt.AppDir"
install -Dm755 target/release/sonavelt "$app/usr/bin/sonavelt"
install -Dm644 LICENSE "$app/usr/share/licenses/sonavelt/LICENSE"
install -Dm644 docs/logo.png "$app/sonavelt.png"
ln -s sonavelt.png "$app/.DirIcon"
ln -s usr/bin/sonavelt "$app/AppRun"
cat > "$app/sonavelt.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Sonavelt
Comment=Music from YouTube, radio and your files
Exec=sonavelt
Icon=sonavelt
Categories=AudioVideo;Audio;Music;Player;
StartupWMClass=sonavelt
EOF

mkdir -p dist
# --appimage-extract-and-run: build machines often have no FUSE
ARCH=x86_64 "$work/appimagetool" --appimage-extract-and-run --no-appstream --runtime-file "$work/runtime" "$app" dist/sonavelt-x86_64.AppImage
