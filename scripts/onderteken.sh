#!/usr/bin/env bash
# Ondertekent een APK die GitHub ongetekend heeft gebouwd. De sleutel blijft op deze computer.
# Gebruik: onderteken.sh ongetekend.apk versienaam versiecode sleutel.jks wachtwoordbestand uitvoermap
set -euo pipefail
in=$1; naam=$2; code=$3; sleutel=$4; ww=$5; uit=$6
mkdir -p "$uit"; apk="$uit/leon-food-manager.apk"
zipalign -f -p 4 "$in" "$apk.tmp"
apksigner sign --ks "$sleutel" --ks-key-alias food --ks-pass "file:$ww" --key-pass "file:$ww" --out "$apk" "$apk.tmp"
rm -f "$apk.tmp" "$apk.idsig"
apksigner verify --min-sdk-version 26 --print-certs "$apk" | grep SHA-256
som=$(sha256sum "$apk" | cut -d' ' -f1)
printf '{"versionCode": %d, "versionName": "%s", "sha256": "%s"}\n' "$code" "$naam" "$som" > "$uit/latest.json"
echo "$som  leon-food-manager.apk" > "$uit/leon-food-manager.apk.sha256"
