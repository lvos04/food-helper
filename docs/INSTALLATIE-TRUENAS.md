# Installeren op TrueNAS

Nodig: TrueNAS SCALE 24.10 of nieuwer met Apps ingeschakeld, ongeveer 1 GB vrij geheugen en 5 GB ruimte. De app gebruikt eigen datasets, een eigen database en een eigen netwerk, en verandert niets aan andere apps.

## 1. Datasets

Maak onder Datasets een dataset `food` met daarin `db`, `media`, `config` en `exports`. Zet bij elk van deze vijf onder Permissions de gebruiker en groep op `apps` (568) met volledige rechten, en geen rechten voor anderen.

## 2. Wachtwoord voor de database

Open System, Shell en voer uit, met `tank` vervangen door de naam van je pool:

    openssl rand -hex 24 > /mnt/tank/food/config/db_password
    chown 568:568 /mnt/tank/food/config/db_password
    chmod 640 /mnt/tank/food/config/db_password

Dit wachtwoord hoef je nergens in te vullen. Bewaar het bestand wel: zonder dit bestand kan de app niet bij de database.

## 3. Server-image laden

Zolang er geen release op GitHub staat, laad je de image uit het meegeleverde bestand:

1. Zet `leon-food-manager-server-0.1.1.tar.gz` op de NAS, bijvoorbeeld in `/mnt/tank/food/exports`.
2. Voer in de Shell uit: `docker load -i /mnt/tank/food/exports/leon-food-manager-server-0.1.1.tar.gz`
3. Zet bij stap 4 in de YAML onder de regel `image: ghcr.io/lvos04/food-helper:0.1.1` deze regel met dezelfde inspringing: `pull_policy: never`

Wil je dat de NAS de image zelf ophaalt, maak dan op GitHub een release met het label `v0.1.1` en voeg `leon-food-manager.apk` en `latest.json` toe. GitHub bouwt en plaatst de image daarna vanzelf. Zet het pakket daar op openbaar, anders kan de NAS het niet ophalen.

## 4. App toevoegen

1. Ga naar Apps, Discover Apps, het menu met de drie puntjes en kies **Install via YAML**.
2. Geef als naam `leon-food-manager` op.
3. Plak de inhoud van [`deploy/compose.yaml`](../deploy/compose.yaml) en vervang overal `/mnt/tank/food` door jouw pad.
4. Kies Save. Na ongeveer een minuut staat de app op Running.
5. Open `http://<adres van de NAS>:30480` en ga verder met de [snelstart](SNELSTART.md).

Is poort 30480 al in gebruik, wijzig dan alleen het eerste getal bij `ports`.

## 5. Beveiligde verbinding (aanbevolen)

Binnen je eigen netwerk werkt de app zonder https. De Android-app staat onversleuteld verkeer alleen toe naar privéadressen. Voor gebruik buitenshuis kies je zelf een van deze wegen; de app verandert nooit iets aan je router:

- een VPN naar huis, zoals WireGuard of Tailscale, met hetzelfde adres;
- een reverse proxy die je al hebt, met een vertrouwd certificaat, doorgestuurd naar poort 30480.

## Bijwerken

Wijzig het versienummer bij `image` en sla op. De app maakt databasewijzigingen één keer en in de juiste volgorde. Maak vooraf een back-up via Beheer. Teruggaan naar een oudere versie kan alleen met de back-up van vóór de update, zie [Herstel](HERSTEL.md).

## Als het niet start

| Melding in het logboek | Oplossing |
|---|---|
| datamap niet schrijfbaar | Controleer dat de datasets van gebruiker 568 zijn. |
| password authentication failed | `db_password` is gewijzigd nadat de database is gemaakt. Zet het oude bestand terug. |
| port is already allocated | Kies een andere eerste poort. |
