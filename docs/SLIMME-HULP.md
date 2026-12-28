# Slimme hulp

Slimme hulp staat standaard uit en het gedeelde maandplafond is €0. Alle functies hebben een lokale versie. Prijzen, budget, voorraad, allergenen en kopen controleert altijd de server zelf; een model kan die nooit aanpassen.

## Aanzetten

1. Zet de sleutel in een bestand, bijvoorbeeld `config/anthropic_key` of `config/openai_key`, met eigenaar 568 en rechten 640. Plak een sleutel nooit in de YAML.
2. Haal in de YAML de `#` weg voor de bijbehorende regels en vul model en tarief in. `*_MICROCENT_PER_1K` is `invoer,uitvoer` in miljoenste centen per duizend tokens. Een tarief van €3 per miljoen invoer en €15 per miljoen uitvoer is `300000,1500000`.
3. Kies in het webbeheer onder Slimme hulp per functie wat mag, geef toestemming en kies een plafond: €0, €2, €5, €10, €20 of een eigen bedrag.

Zonder bekend tarief, zonder toestemming of met een vol plafond blijft een taak lokaal. Vóór elke aanroep reserveert de server de hoogst mogelijke kosten. Is onduidelijk of iets in rekening is gebracht, dan blijft de reservering staan.

## Wat er wordt verstuurd

Alleen de tekst die nodig is voor de taak, zonder namen, adres, klantenkaart of betaalgegevens. Foto's gaan nooit naar buiten; de telefoon leest zelf de tekst.

## Kwaliteit meten

`leon-food-manager meet` toont per functie de score van de lokale versie op vaste gevallen. Onder Slimme hulp staan daarnaast kosten, aantallen en wachttijd per aanbieder. Een model komt pas in aanmerking als het minstens 30 gevallen zonder overtreding doorstaat en minstens tien procentpunt beter is dan lokaal.

Lokale scores van deze versie:

| Functie | Goed | Gevallen |
|---|---:|---:|
| Regels in gewone taal | 32 | 32 |
| Gesproken boodschappen | 32 | 32 |
| Folders | 30 | 31 |
| Stappen eenvoudiger | 25 | 66 |
| Recept aanpassen | 28 | 48 |
| Vervangen | 82 | 92 |
| Voorkeuren afleiden | 148 | 148 |

Geen enkel geval brak een harde regel. **Er is nog geen meting met een echte aanbieder gedaan**, omdat daarvoor eerst een sleutel, tarief en plafond boven €0 nodig zijn.
