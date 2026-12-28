# Back-up en herstel

Elke nacht na 03.00 uur schrijft de app één samenhangend exportbestand naar `exports/`: `lfm-<datum>.json.gz`, met een manifest en controlesom. De laatste veertien blijven bewaard. Via Beheer maak je er zelf een. Het bestand bevat accounts met versleutelde wachtwoorden en jullie dieetregels, dus behandel het als privé.

## Tweede kopie buiten de pool

Een back-up op dezelfde pool helpt niet als de pool kapotgaat. Zet daarom in de YAML de drie regels met `kopie` en `BACKUP` aan, met een map op een andere pool, en maak het wachtwoordbestand:

    openssl rand -hex 24 > /mnt/tank/food/config/backup_passphrase
    chown 568:568 /mnt/tank/food/config/backup_passphrase

Bewaar dat wachtwoord ook buiten de NAS. Zonder dat wachtwoord is de kopie onleesbaar. De app weigert een onversleutelde kopie weg te schrijven.

## Herstellen in een lege installatie

1. Maak nieuwe, lege datasets en installeer de app zoals beschreven, maar maak nog geen account aan.
2. Zet het back-upbestand in `exports/`.
3. Open de Shell van de app-container `app` en voer uit:

       leon-food-manager herstel /data/exports/lfm-JJJJMMDD-UUMMSS.json.gz

   Voor een versleutelde kopie eindigt de naam op `.lfmenc` en moet het wachtwoordbestand in `config/` staan.
4. Start de app opnieuw en meld je aan met je oude wachtwoord. Telefoons moeten opnieuw worden gekoppeld.

Herstel werkt alleen in een lege database en overschrijft dus nooit bestaande gegevens.

## Wachtwoord kwijt

    leon-food-manager wachtwoord <gebruikersnaam> <nieuw wachtwoord>

## Wat er niet in staat

De export bevat alle gegevens uit de database. Foto's worden niet bewaard, dus die ontbreken ook niet. De bestanden in `config/` (databasewachtwoord, sleutels voor slimme hulp en een eventuele koppeling met V3) staan er bewust niet in, omdat het geheimen zijn. Maak die bij een nieuwe installatie opnieuw aan of neem ze mee met een snapshot van de dataset.
