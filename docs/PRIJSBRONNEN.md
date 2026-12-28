# Prijsbronnen en dekking

Onderzocht op 28 december 2026. De app geeft alleen winkeladvies als elke prijs in de mand bekend en hooguit acht dagen oud is. Ontbrekende, geschatte en verouderde prijzen staan zichtbaar in beeld en sluiten een winkel uit van de vergelijking.

## Bronnen in deze versie

| Bron | Soort | Werkt echt? | Beperking |
|---|---|---|---|
| CSV-bestand | Zelf inlezen | Ja, getest | Je levert zelf de prijzen. Een fout bestand laat de vorige prijzen staan. |
| Handmatig en barcode | Zelf invoeren | Ja, getest | Eén product tegelijk. |
| Folder of screenshot | Tekst lezen op de telefoon, daarna zelf bevestigen | Tekstverwerking getest, foto's op een echte telefoon nog niet | Niets telt mee zonder bevestiging. |
| Checkjebon | Openbare prijslijst (MIT-licentie), automatisch per dag | Inlezen werkt met de echte lijst | Geen peildatum per product, geen aanbiedingen en geen allergenen. De lijst is voor het laatst bijgewerkt op 12 december 2026 en telt daarom nu als **verouderd**. Dan geeft de app er geen winkeladvies op. |

## Per winkel

Aantallen komen uit de echte Checkjebon-lijst van 28 december 2026. "Geen" betekent dat je voor die winkel CSV of handmatige invoer nodig hebt.

| Winkel | Producten in Checkjebon | Aanbiedingen automatisch |
|---|---:|---|
| Albert Heijn | 16.173 | nee |
| Jumbo | 15.443 | nee |
| Lidl | 23.725, via een tussenbron | nee |
| Aldi | geen | nee |
| Dirk | 7.438 | nee |
| Hoogvliet | 7.410 | nee |
| PLUS | 16.129 | nee |
| Picnic | geen | nee |
| DekaMarkt | 10.728 | nee |
| Vomar | 887, onvolledig | nee |
| Nettorama | geen | nee |

Op 28 december 2026 zijn de eigen websites van de winkels geprobeerd. Albert Heijn weigert geautomatiseerd ophalen (foutcode 403) en Jumbo gaf geen antwoord. Die weigering wordt gerespecteerd en niet omzeild. Een rechtstreekse koppeling met Albert Heijn of Jumbo is daarom niet gebouwd en ook niet nagebootst. Prijzen voor bezorging gelden niet als winkelprijs: `channel` houdt ze apart.

## CSV-indeling

    store_id,channel,sku,name,amount,unit,cents,valid_from,valid_until,source,observed_at

- `store_id`: `ah`, `jumbo`, `lidl`, `aldi`, `dirk`, `hoogvliet`, `plus`, `picnic`, `dekamarkt`, `vomar` of `nettorama`
- `channel`: `winkel` of `bezorging`
- `amount` en `unit`: bijvoorbeeld `500,g`, `1,l` of `6,stuk`
- `cents`: prijs in hele centen, nooit negatief
- datums als `2027-01-03`; `valid_from` en `valid_until` mogen leeg zijn
- extra kolommen `group` en `allergens` mogen, zodat de app het product meteen kan plaatsen. Zonder allergenen blijft een product geblokkeerd voor iedereen met een allergie.

Een voorbeeld staat in [`deploy/voorbeeld-prijzen.csv`](../deploy/voorbeeld-prijzen.csv).
