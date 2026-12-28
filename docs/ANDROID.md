# Android-app

Voor Android 8 en nieuwer.

## Installeren

1. Open op je telefoon het adres van de server en ga naar Instellingen, of gebruik het bestand `leon-food-manager.apk` uit het installatiepakket.
2. Android vraagt of je browser apps mag installeren. Sta dat toe en kies Installeren.
3. Maak op de computer een koppelcode via Instellingen, Telefoon koppelen. Scan hem in de app, of typ adres en code over. De code werkt één keer en tien minuten.

De controlesom (SHA-256) van de APK staat naast het bestand in het installatiepakket.

## Bijwerken

Kies Meer, Zoek naar update. De app controleert de controlesom en of de update dezelfde ondertekenaar heeft. Wachtende wijzigingen, lijst en timers blijven bewaard. Elke uitgave heeft een hogere `versionCode`; Android weigert een oudere.

## Wat werkt zonder verbinding

Vandaag, week, recepten, kookstand, timers, de vastgelegde winkelronde met afvinken, aantallen, vervangers en totaalbedrag, voorraad aanpassen en boodschappen toevoegen. Bovenaan staat hoeveel wijzigingen nog wachten. Opnieuw plannen, een gerecht wisselen en prijzen inlezen vragen verbinding, omdat de server dan prijzen en dieetregels controleert.

## Toestemmingen

Meldingen vraagt de app alleen als je account meldingen aan heeft. Scannen en foto's maken gaat via het scherm van Android zelf; de tekst op een foto wordt op de telefoon gelezen en de gemaakte foto daarna gewist. Spraak gebruikt de spraakdienst van je telefoon. Alles kan ook met knoppen.

## Ondertekening

De ondertekeningssleutel staat niet in deze repository en niet bij GitHub. GitHub bouwt een ongetekende APK; ondertekenen gebeurt daarna met `scripts/onderteken.sh`. Raakt de sleutel kwijt, dan kan een bestaande installatie niet meer worden bijgewerkt en moet de app opnieuw worden geïnstalleerd. Bewaar hem dus op twee plaatsen.
