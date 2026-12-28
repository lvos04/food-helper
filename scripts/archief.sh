#!/usr/bin/env bash
# Eén archief per versie: bron, installatiepakket, handleidingen, testrapport en bewijs.
# Gebruik: archief.sh versie map-met-ondertekende-apk map-met-bewijs uitvoermap
set -euo pipefail
v=$1; apk=$(realpath "$2"); bewijs=$(realpath "$3"); mkdir -p "$4"; uit=$(realpath "$4")
cd "$(dirname "$0")/.."
git diff --quiet HEAD || { echo "Er staan niet-vastgelegde wijzigingen."; exit 1; }
n=leon-food-manager-$v; t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
mkdir -p "$t/$n/installatie"
git rev-parse HEAD > "$t/$n/COMMIT"
git archive --prefix="$n/bron/" HEAD | tar x -C "$t"
cp -r docs "$t/$n/handleidingen-en-testrapport"
cp deploy/compose.yaml deploy/voorbeeld-prijzen.csv "$apk"/{leon-food-manager.apk,latest.json,leon-food-manager.apk.sha256} "$t/$n/installatie/"
cp -r "$bewijs" "$t/$n/bewijs"
(cd "$t/$n" && find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS)
tar czf "$uit/$n.tar.gz" -C "$t" "$n"
sha256sum "$uit/$n.tar.gz"
