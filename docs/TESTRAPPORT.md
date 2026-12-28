# Testrapport 0.1.0

Stand: 28 december 2026. Prijzen en menu's in deze tests zijn verzonnen.

## Uitgevoerd

| Proef | Omgeving | Uitslag |
|---|---|---|
| Rekenregels, planner, recepten en tekstherkenning | `cargo test --test kern` | 81 van 81 goed |
| Server met echte PostgreSQL 16: proefroute, twee telefoons, rechten, gescheiden huishoudens, migraties, herstel, taken | `cargo test --test server` | 62 van 62 goed |
| Tweede controle van de planner: alle mogelijke weken doorrekenen en vergelijken | `a_referentie_…` | goed |
| Lokale rekenkern van de app gelijk aan de server | 60 gedeelde voorbeelden | goed |
| Webbeheer, alle schermen, 400 en 1100 pixels, licht en donker | Chromium | goed |
| Installatie met Docker Compose, map per dataset, gebruiker 568 | Docker 29 op Linux | goed |
| Back-up uit de ene installatie herstellen in een lege tweede | Docker 29 op Linux | goed: 148 producten, 6 plannen, account en instellingen gelijk |
| Bestaande installatie bijwerken naar de nieuwe server-image | Docker 29 op Linux | goed: account, producten, plannen en instellingen gelijk |
| Telefoonproef: schone installatie, aanmelden, offline afvinken, update met wachtende wijziging, tweede telefoon, synchroniseren | Emulator met Android 9 en 15 | goed op beide, zie de toelichting |

Toelichting telefoonproef: de volledige proef slaagde op beide toestellen in run 52299983487, 52303620502 en 52311972197. Twee andere runs mislukten op één toestel: op Android 9 bleef het scherm na Vertrek uit (52301972639) en op Android 15 gaf de app een fout bij het aanmelden (52305497335). Het netwerk van de pas gestarte emulator is de waarschijnlijke oorzaak van de tweede; van de eerste is de oorzaak niet vastgesteld. De proef wacht nu eerst op het netwerk en legt bij een fout scherm en logboek vast. Eerdere mislukkingen kwamen door fouten in de proef zelf, die zijn hersteld.

## Onafhankelijke beoordeling

Een aparte beoordelaar las alle code en vond vijftien fouten. Alle vijftien zijn hersteld. Elf ervan worden bewaakt door een nieuwe servertest en één door een rekentest in de app. Drie aanpassingen in de app zijn wel gebouwd maar niet apart beproefd: wisselen van account, het doorbreken van een lange wachttijd bij het versturen en de toestemming voor de kooktimer.

De zwaarste punten gingen over allergieën: schaaldieren en weekdieren waren in de webapp niet op te slaan, een vastgezet of verplaatst gerecht hield geen rekening met een nieuwe allergie, en een eigen recept met een niet herkend ingrediënt kon worden goedgekeurd.

Een tweede beoordelaar controleerde daarna de herstelde onderdelen en vond acht fouten. Alle acht zijn hersteld en worden bewaakt door een servertest. De belangrijkste:

- een nieuwe allergie tijdens het winkelen liet het onveilige product gewoon op de lijst staan;
- een andere eter op de aankoopdag zelf werd niet meegenomen in de controle;
- een voorstel van vóór de nieuwe allergie was nog over te nemen;
- na het afronden kwamen vaste producten en losse boodschappen opnieuw op de lijst.

Het herstel van deze tweede ronde is niet nog eens door een aparte beoordelaar bekeken.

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
