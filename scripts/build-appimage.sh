#!/bin/bash
# Empaqueta el release de Linux como AppImage (el formato que se distribuye siempre en Linux).
# Necesita `appimagetool` en el PATH, o su ruta en APPIMAGETOOL.
cd "$(dirname "$0")/.." || exit 1
set -e

cargo build --release

tool="${APPIMAGETOOL:-appimagetool}"
command -v "$tool" >/dev/null 2>&1 || {
    echo "Falta appimagetool (descárgalo de https://github.com/AppImage/appimagetool/releases/tag/continuous o pon APPIMAGETOOL=/ruta)" >&2
    exit 1
}

appdir=$(mktemp -d)
chmod 755 "$appdir"
trap 'rm -rf "$appdir"' EXIT

mkdir -p "$appdir/usr/bin"
cp target/release/rustbeat "$appdir/usr/bin/"
cp assets/rustbeat.png "$appdir/rustbeat.png"

cat > "$appdir/rustbeat.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Rustbeat
Comment=DAW nativo en Rust
Exec=rustbeat
Icon=rustbeat
Categories=AudioVideo;Audio;Music;AudioVideoEditing;
Terminal=false
EOF

cat > "$appdir/AppRun" <<'EOF'
#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
exec "$here/usr/bin/rustbeat" "$@"
EOF
chmod +x "$appdir/AppRun"

mkdir -p dist
rm -f dist/Rustbeat-x86_64.AppImage
ARCH=x86_64 "$tool" "$appdir" dist/Rustbeat-x86_64.AppImage
echo "Generado dist/Rustbeat-x86_64.AppImage"
