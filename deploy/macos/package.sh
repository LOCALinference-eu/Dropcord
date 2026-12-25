#!/bin/sh
# Zabalí hotové programy pro Mac do dist/. Jeden balíček je pro procesory Apple i Intel.
# Spouští se na Macu:
#
#   export MACOSX_DEPLOYMENT_TARGET=11.0
#   cargo build --release -p dropcord-desktop -p dropcord-cli \
#     --target aarch64-apple-darwin --target x86_64-apple-darwin
#   sh deploy/macos/package.sh
set -eu
cd "$(dirname "$0")/../.."
arm=aarch64-apple-darwin
intel=x86_64-apple-darwin
built=${CARGO_TARGET_DIR:-target}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
files=dist/macos
app=$files/Dropcord.app/Contents
rm -rf "$files"
mkdir -p "$app/MacOS" "$app/Resources"
for program in dropcord-desktop dropcord; do
    lipo -create "$built/$arm/release/$program" "$built/$intel/release/$program" -output "$app/MacOS/$program"
    lipo "$app/MacOS/$program" -verify_arch arm64 x86_64
done
cp crates/dropcord-desktop/icons/icon.icns LICENSE "$app/Resources/"
node tools/licenses.mjs $arm,$intel "$app/Resources/THIRD-PARTY-LICENSES.txt"
sed "s/VERSION/$version/" deploy/macos/Info.plist >"$app/Info.plist"
plutil -lint "$app/Info.plist"
# Podpis bez účtu u Applu. Procesor Apple nepodepsaný program nespustí, varování u stažené
# aplikace ale nezmizí, k tomu je potřeba placený certifikát.
codesign --force --sign - "$app/MacOS/dropcord"
codesign --force --sign - "$files/Dropcord.app"
codesign --verify --deep --strict "$files/Dropcord.app"
ln -s /Applications "$files/Applications"
output=dist/Dropcord-$version-macos.dmg
hdiutil create -volname Dropcord -srcfolder "$files" -ov -format UDZO "$output" >/dev/null
ls -l "$output"
