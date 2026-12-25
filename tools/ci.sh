#!/bin/sh
# Spustí příkaz na GitHubu. Když selže, ukáže konec výpisu přímo u běhu, kde ho vidí každý
# i bez přihlášení.
log=$(mktemp)
{ "$@" 2>&1; echo $? >"$log.code"; } | tee "$log"
code=$(cat "$log.code")
if [ "$code" != 0 ]; then
    text=$(tail -n 60 "$log" | tail -c 3500 | sed 's/%/%25/g' | awk '{ printf "%s%%0A", $0 }')
    echo "::error::$text"
fi
exit "$code"
