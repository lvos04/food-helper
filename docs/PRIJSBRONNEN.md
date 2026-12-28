# Prijsbronnen en dekking

Onderzocht op 28 december 2026. De app geeft alleen winkeladvies als elke prijs in de mand bekend en hooguit acht dagen oud is. Ontbrekende, geschatte en verouderde prijzen staan zichtbaar in beeld en sluiten een winkel uit van de vergelijking.

## Bronnen in deze versie

| Bron | Soort | Werkt echt? | Beperking |
|---|---|---|---|
| CSV-bestand | Zelf inlezen | Ja, getest | Je levert zelf de prijzen. Een fout bestand laat de vorige prijzen staan. |
| Handmatig en barcode | Zelf invoeren | Ja, getest | Eén product tegelijk. |
| Folder of screenshot | Tekst lezen op de telefoon, daarna zelf bevestigen | Tekstverwerking getest, foto's op een echte telefoon nog niet | Niets telt mee zonder bevestiging. |
| PrijsProfeet | Openbare gegevensdienst, gratis en zonder sleutel, automatisch twee keer per dag | Ja, met de echte dienst beproefd | Alleen producten die **in de aanbieding** zijn, met actieprijs, geldigheidsdagen en hun normale prijs. Niet het hele schap. Geen allergenen. |
| Checkjebon | Openbare prijslijst (MIT-licentie), automatisch per dag | Inlezen werkt met de echte lijst | Geen aanbiedingen en geen allergenen. Voor het laatst bijgewerkt op 12 december 2026 en telt daarom nu als **verouderd**. |

Beide automatische bronnen staan aan bij een nieuw huishouden en zijn uit te zetten bij Instellingen. Zet je PrijsProfeet uit, dan verdwijnen ook de prijzen en aanbiedingen daaruit. Een bestaand huishouden dat Checkjebon had uitgezet, houdt ook PrijsProfeet uit.

## Wat automatisch gaat en wat niet

- **Aanbiedingen: automatisch.** De server haalt ze op rond 6:30 en 18:30, alleen voor je eigen winkels. Elke actie heeft een begin- en einddatum en telt alleen mee op die dagen.
- **PLUS: alleen de dag zelf.** PLUS noemt geen einddatum en de bron schat die. De app telt zo'n actie daarom alleen mee op de dag van de laatste controle, niet voor een latere boodschappendag.
- **Normale prijs van producten in de actie: automatisch**, uit dezelfde bron.
- **Normale prijs van de rest van het schap: maar deels.** Dat hangt af van Checkjebon. Staat die stil, dan zijn de prijzen wel te zien, maar tellen ze niet als actueel.

Een volledige mand met alleen actuele prijzen lukt daarmee nu nog niet vanzelf. Vul aan met een kassabon, een CSV of handmatige invoer. Een prijs die je zelf invoert, wint van elke oudere automatische prijs.

### Stilstaande prijzen

Checkjebon zet elke dag een nieuwe datum op het bestand, ook als de prijzen van een winkel al maanden gelijk zijn. De app vergelijkt daarom per winkel de prijzen zelf. Verandert er in een week niets, dan telt die winkel niet als actueel.

Dit is nagemeten met de normale prijzen van PrijsProfeet voor dezelfde producten, op 28 december 2026:

| Winkel | Zelfde prijs in Checkjebon |
|---|---:|
| Jumbo | 81% |
| Albert Heijn | 38% |
| Dirk | 30% |
| PLUS | 14% |

In de geschiedenis van het bestand zijn Albert Heijn, Hoogvliet en PLUS al meer dan een jaar niet veranderd. Jumbo, Lidl, Poiesz en SPAR liepen mee tot 12 december.

### Voorwaarden van PrijsProfeet

- Een lijst met lopende aanbiedingen mag een paar keer per dag worden opgehaald. De app houdt zich aan de grens van 30 verzoeken per minuut.
- Een aanbieding wordt hooguit 24 uur na het ophalen getoond; de app ruimt na 23 uur op. Lukt ophalen langer niet, dan verdwijnen de aanbiedingen en zegt de app waarom.
- Op elk scherm staat een zichtbare verwijzing naar prijsprofeet.nl.
- De gegevens zijn voor eigen gebruik en worden niet doorgegeven.

Een gratis sleutel van PrijsProfeet verhoogt de grens. Zet hem in een bestand op de server en wijs dat aan met `LFM_PRIJSPROFEET_KEY_FILE`. Nodig is dat niet.

### Mogelijke uitbreiding: het hele schap

PrijsProfeet levert normale prijzen van het hele assortiment alleen in het betaalde Pro-abonnement: € 49 per maand, vanaf 1 januari 2027 € 59. Er is een proefperiode van 14 dagen. Dit is **niet gebouwd en niet geactiveerd**.

## Per winkel

Aantallen komen uit de echte bronnen van 28 december 2026. "Geen" betekent dat je voor die winkel CSV of handmatige invoer nodig hebt.

| Winkel | Lopende aanbiedingen (PrijsProfeet) | Producten in Checkjebon | Prijzen in Checkjebon |
|---|---:|---:|---|
| Albert Heijn | 2.607 | 16.173 | staan stil |
| Jumbo | 1.816 | 15.443 | tot 12 december |
| Lidl | 100 | 23.725, via een tussenbron | tot 12 december |
| Aldi | ongeveer 170 | geen | |
| Dirk | 442 | 7.438 | staan stil |
| Hoogvliet | 594 | 7.410 | staan stil |
| PLUS | 1.368 | 16.129 | staan stil |
| DekaMarkt | 693 | 10.728 | staan stil |
| Vomar | 149 | 887, onvolledig | staan stil |
| Nettorama | 105 | geen | |
| Poiesz | 617 | onvolledig | tot 12 december |
| SPAR | 52 | ja | tot 12 december |
| Picnic | geen | geen | |

Lang niet elke aanbieding past bij de recepten en vaste producten in de app. Veel acties gaan over drogisterij, snoep en drank. De app neemt alleen producten over waarvan naam, maat en voorwaarden duidelijk zijn. Acties voor alleen online, zonder datum of met een onduidelijke maat vallen af.

De eigen website van Albert Heijn weigert geautomatiseerd ophalen (foutcode 403) en Jumbo gaf geen antwoord. Die weigering wordt gerespecteerd en niet omzeild. Een rechtstreekse koppeling met een winkel is daarom niet gebouwd en ook niet nagebootst. Prijzen voor bezorging gelden niet als winkelprijs: `channel` houdt ze apart.

## CSV-indeling

    store_id,channel,sku,name,amount,unit,cents,valid_from,valid_until,source,observed_at

- `store_id`: `ah`, `jumbo`, `lidl`, `aldi`, `dirk`, `hoogvliet`, `plus`, `picnic`, `dekamarkt`, `vomar`, `nettorama`, `poiesz` of `spar`
- `channel`: `winkel` of `bezorging`
- `amount` en `unit`: bijvoorbeeld `500,g`, `1,l` of `6,stuk`
- `cents`: prijs in hele centen, nooit negatief
- datums als `2027-01-03`; `valid_from` en `valid_until` mogen leeg zijn
- extra kolommen `group` en `allergens` mogen, zodat de app het product meteen kan plaatsen. Zonder allergenen blijft een product geblokkeerd voor iedereen met een allergie.

Een voorbeeld staat in [`deploy/voorbeeld-prijzen.csv`](../deploy/voorbeeld-prijzen.csv).
