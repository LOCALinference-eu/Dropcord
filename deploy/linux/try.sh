#!/bin/sh
# Nainstaluje sestavený balíček .deb nebo .rpm, otevře okno na virtuální obrazovce a zase ho
# odebere. Pouští se jako root a jen na stroji, na kterém Dropcord nikdo nepoužívá.
set -eu
cd "$(dirname "$0")/../.."
mkdir -p dist/zkouska
cpu=$(uname -m)
if command -v apt-get >/dev/null; then
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq
    apt-get install -y -qq "$(realpath dist/dropcord_*_"$(dpkg --print-architecture)".deb)" \
        xvfb openbox dbus-x11 imagemagick >/dev/null
    remove="apt-get purge -y -qq dropcord"
else
    dnf install -y -q --setopt=install_weak_deps=False dist/dropcord-*."$cpu".rpm \
        xorg-x11-server-Xvfb openbox dbus-x11 ImageMagick >/dev/null
    remove="dnf remove -y -q dropcord"
fi
. /etc/os-release
echo "$PRETTY_NAME, $cpu"

DROPCORD_DATA_DIR=$(mktemp -d)
export DROPCORD_DATA_DIR DISPLAY=:5
# Obrazovka nesmí přežít zkoušku ani držet její výpis, jinak by na ni GitHub čekal.
Xvfb :5 -screen 0 700x800x24 >/dev/null 2>&1 &
screen=$!
trap 'kill $screen' EXIT
sleep 2
openbox >/dev/null 2>&1 &
cat >/tmp/window.sh <<'END'
set -e
dropcord-desktop & app=$!
sleep 12
import -window root dist/zkouska/okno.png
# Prázdné okno má jen pár barev.
colors=$(identify -format %k dist/zkouska/okno.png)
[ "$colors" -gt 50 ] || { echo "CHYBA: okno je prázdné, barev $colors"; exit 1; }
echo "OK okno, barev $colors"
dropcord-desktop && echo "OK druhé spuštění"
dropcord-desktop --quit
wait $app && echo "OK ukončení"
END
timeout -k 5 90 dbus-run-session sh /tmp/window.sh
dropcord --version
dropcord relays
dropcord status --json
tar -xzf "dist/dropcord-linux-$cpu.tar.gz" -C /tmp
"/tmp/dropcord-linux-$cpu/dropcord" --version
$remove >/dev/null
[ ! -e /usr/bin/dropcord ] && [ ! -e /usr/bin/dropcord-desktop ] && echo "OK odebrání"
