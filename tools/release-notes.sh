#!/bin/sh
# Vypíše popis vydání na GitHubu: novinky verze z CHANGELOG.md a pod nimi stálý text.
#
#   sh tools/release-notes.sh 0.2.0
#
# Skončí chybou, když verze nemá novinky nebo datum vydání.
set -eu
version=$1
cd "$(dirname "$0")/.."
news=$(tr -d '\r' <CHANGELOG.md | awk -v wanted="## $version (" '
    /^## / { inside = index($0, wanted) == 1; next }
    inside { print }')
[ -n "$news" ] || { echo "CHANGELOG.md nemá verzi $version s datem, například: ## $version ($(date +%F))" >&2; exit 1; }
printf '## What is new\n%s\n\n' "$news"
tr -d '\r' <deploy/github/notes.md | sed "s/{version}/$version/g"
