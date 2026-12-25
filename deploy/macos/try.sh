#!/bin/sh
# Nainstaluje sestavený balíček, spustí ho a uloží snímky obrazovky do dist/zkouska.
# Jen pro stroj, na kterém Dropcord nikdo nepoužívá: přepíše /Applications/Dropcord.app.
set -eu
cd "$(dirname "$0")/../.."
shots=$PWD/dist/zkouska
data=$(mktemp -d)
app=/Applications/Dropcord.app
program=$app/Contents/MacOS/dropcord-desktop
mkdir -p "$shots"

fail() {
    echo "CHYBA: $1"
    screencapture -x "$shots/chyba.png" || true
    exit 1
}
# Foreground je aplikace s oknem v Docku, UIElement jen ikona v liště.
kind() { lsappinfo info -only ApplicationType "$(lsappinfo find bundleid=app.dropcord.desktop)" | cut -d= -f2 | tr -d '"'; }
expect() {
    for _ in $(seq 40); do
        [ "$(kind)" = "$1" ] && echo "OK $2" && return
        sleep 0.5
    done
    fail "$2: $(kind)"
}
running() { pgrep -xq dropcord-desktop; }
start() { open --env DROPCORD_DATA_DIR="$data" --stderr "$shots/chyby.txt" "$app" "$@"; }
quit() {
    DROPCORD_DATA_DIR=$data "$program" --quit || fail "--quit skončilo s kódem $?"
    for _ in $(seq 40); do running || { echo "OK ukončení"; return; }; sleep 0.5; done
    fail "aplikace po --quit běží dál"
}

volume=$(mktemp -d)
hdiutil attach -nobrowse -readonly -mountpoint "$volume" dist/Dropcord-*-macos.dmg >/dev/null
rm -rf "$app"
cp -R "$volume/Dropcord.app" /Applications/
hdiutil detach "$volume" >/dev/null
codesign --verify --deep --strict "$app" && echo "OK podpis"

start
expect Foreground "okno po spuštění"
sleep 5
screencapture -x "$shots/okno.png"
quit
start --args --hidden
expect UIElement "spuštění na pozadí jen s ikonou v liště"
open "$app"
expect Foreground "další otevření ukáže okno"
sleep 3
screencapture -x "$shots/znovu.png"
quit

echo "procesor $(uname -m), macOS $(sw_vers -productVersion)"
command=$app/Contents/MacOS/dropcord
"$command" --version
"$command" relays
"$command" status --json --data-dir "$data"
[ ! -s "$shots/chyby.txt" ] || { echo "--- chybový výstup"; cat "$shots/chyby.txt"; }
