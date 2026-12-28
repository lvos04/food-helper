#!/usr/bin/env bash
# Praktijkproef op een emulator: schone installatie, offline afvinken, update met wachtende acties, tweede telefoon, synchroniseren.
set -euo pipefail
S=http://127.0.0.1:8080
mkdir -p beelden
trap 'adb logcat -d > beelden/logcat.txt; cp server.log beelden/ || true' EXIT
proef() { # draait één test in een eigen proces
  local o; o=$(adb shell am instrument -w -e class "nl.leon.food.PhoneTest#$1" nl.leon.food.test/androidx.test.runner.AndroidJUnitRunner); echo "$o"
  grep -q '^OK (1 test)' <<<"$o" || {
    adb exec-out screencap -p > "beelden/fout-$1.png"
    adb pull /sdcard/Android/data/nl.leon.food/files/gemist.png "beelden/fout-$1-gemist.png" || true
    echo "--- server"; tail -20 server.log; echo "--- telefoon"; adb logcat -d | grep -E "Actie mislukt|AndroidRuntime|ANR in" | tail -30
    echo "MISLUKT: $1"; exit 1; }
}
beeld() { sleep 2; adb exec-out screencap -p > "beelden/$1.png"; }
net() { adb shell svc wifi "$1"; adb shell svc data "$1"; sleep 5; }

adb install uit/v1.apk && adb install uit/test.apk
[ "$(adb shell getprop ro.build.version.sdk | tr -d '\r')" -ge 33 ] && adb shell pm grant nl.leon.food android.permission.POST_NOTIFICATIONS
# Een pas gestarte emulator heeft soms nog geen netwerk. Wacht tot de server vanaf het toestel bereikbaar is.
for i in $(seq 60); do
  timeout 8 adb shell '(printf "GET /health/ready HTTP/1.0\r\n\r\n"; sleep 2) | nc -w 3 10.0.2.2 8080' </dev/null | grep -q '"ok"' && break
  echo "netwerk nog niet klaar ($i)"; sleep 2
done
proef aanmelden
proef schermen
proef koken
adb pull /sdcard/Android/data/nl.leon.food/files/koken.png beelden/licht-koken.png || true
net disable
proef offlineAfvinken
adb shell am force-stop nl.leon.food
adb install -r uit/v2.apk
proef naUpdateAllesBewaard
python3 scripts/tweede_telefoon.py $S actie
net enable
proef synchroniseren
python3 scripts/tweede_telefoon.py $S controle

for stand in licht donker groot liggend; do
  case $stand in
    donker) adb shell cmd uimode night yes || true;;
    groot) adb shell cmd uimode night no || true; adb shell settings put system font_scale 1.5;;
    liggend) adb shell settings put system font_scale 1.0; adb shell settings put system accelerometer_rotation 0; adb shell settings put system user_rotation 1;;
  esac
  for tab in vandaag week lijst voorraad meer kook; do adb shell am start -W -n nl.leon.food/.MainActivity --es tab $tab >/dev/null; beeld "$stand-$tab"; done
done
adb shell pidof nl.leon.food
echo "Telefoonproef geslaagd"
