#!/bin/sh
# Zabalí hotové programy pro Windows: instalátor a ZIP bez instalace.
#
#   sh tools/package-windows.sh <x64|arm64> <složka se sestavenými programy>
#
# Potřebuje Node.js 22, cargo a Docker. Ve Windows se spouští z Git Bash.
set -eu
cpu=$1
built=$2
cd "$(dirname "$0")/.."
case $cpu in
    x64) target=x86_64-pc-windows-gnullvm ;;
    arm64) target=aarch64-pc-windows-gnullvm ;;
    *) echo "neznámý procesor $cpu" >&2; exit 2 ;;
esac
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
name=Dropcord-$version-windows-$cpu
files=dist/windows/$cpu
rm -rf "$files"
mkdir -p "$files"
cp "$built/dropcord-desktop.exe" "$built/dropcord.exe" "$built/WebView2Loader.dll" "$files/"
cp LICENSE "$files/LICENSE.txt"
node tools/licenses.mjs $target "$files/THIRD-PARTY-LICENSES.txt"
size=$(du -sk "$files" | cut -f1)

docker build -q -t dropcord-nsis deploy/windows >/dev/null
MSYS_NO_PATHCONV=1 docker run --rm -v "$(pwd -W 2>/dev/null || pwd):/src" -w /src dropcord-nsis -V2 \
    -DVERSION="$version" -DSIZE_KB="$size" -DFILES="/src/$files" \
    -DICON=/src/crates/dropcord-desktop/icons/icon.ico -DOUTPUT="/src/dist/$name-setup.exe" \
    deploy/windows/installer.nsi
"$(command -v python || echo python3)" - "$files" "dist/$name.zip" <<'PY'
import pathlib, sys, zipfile
folder, output = pathlib.Path(sys.argv[1]), sys.argv[2]
with zipfile.ZipFile(output, "w", zipfile.ZIP_DEFLATED) as archive:
    for file in sorted(folder.iterdir()):
        archive.write(file, f"Dropcord/{file.name}")
PY
ls -l "dist/$name-setup.exe" "dist/$name.zip"
