# Testrapport 0.1.0

Stand: 28 december 2026. Prijzen en menu's in deze tests zijn verzonnen.

## Uitgevoerd

| Proef | Omgeving | Uitslag |
|---|---|---|
| Rekenregels, planner, recepten en tekstherkenning | `cargo test --test kern` | 81 van 81 goed |
| Server met echte PostgreSQL 16: proefroute, twee telefoons, rechten, gescheiden huishoudens, migraties, herstel, taken | `cargo test --test server` | @SERVER@ |
| Tweede controle van de planner: alle mogelijke weken doorrekenen en vergelijken | `a_referentie_…` | goed |
| Lokale rekenkern van de app gelijk aan de server | 60 gedeelde voorbeelden | goed |
| Webbeheer, alle schermen, 400 en 1100 pixels, licht en donker | Chromium | goed |
| Installatie met Docker Compose, map per dataset, gebruiker 568 | Docker 29 op Linux | goed |
| Back-up uit de ene installatie herstellen in een lege tweede | Docker 29 op Linux | goed: 148 producten, 6 plannen, account en instellingen gelijk |
| Telefoonproef: schone installatie, aanmelden, offline afvinken, update met wachtende wijziging, tweede telefoon, synchroniseren | Emulator met Android 9 en 15 | @TEL@ |

## Nog niet uitgevoerd

| Proef | Wat ervoor nodig is |
|---|---|
| Installatie op een echte TrueNAS | Toegang tot een NAS of iemand die de handleiding volgt |
| Echte telefoon: camera, spraak, meldingen, widget, deelmenu, installeren van een update | Een Android-telefoon |
| Twee volledige weken met echte prijzen | Actuele prijzen voor minstens twee winkels |
| 24 uur achtereen draaien | Een omgeving die blijft staan |
| Meting van OpenAI en Claude tegen de lokale versie | Sleutels, tarieven en een plafond boven €0 |
| Koppeling met het echte V3 | Een aparte V3-testomgeving met toegangscode |

Een overgeslagen of nagebootste proef telt niet als bewijs. De app is daarom een **proefversie**, geen definitieve uitgave.
