# Koppelingen met V3

De app werkt volledig zonder V3. Elke koppeling staat standaard uit en is los aan en uit te zetten bij Beheer. Uitzetten laat lokale accounts en gegevens staan. De V3-code is alleen gelezen; aan V3, de lopende proeven en productie is niets veranderd.

| Koppeling | Gevonden in V3 | In deze app | Status |
|---|---|---|---|
| Universeel account en portaal | Aanmeldproces voor diensten met sleutelcontrole en rollen | Gebouwd volgens dat contract: aanmelden, rollen, uitloggen, intrekken | Alleen getest met een nagebootst portaal |
| Gateway | Aanmelding van lokale diensten | Gebouwd als aanvraag; het portaal beslist | Alleen getest met een nagebootst portaal |
| Status en beheer | Gezondheid en meldingen per dienst | Gebouwd, alleen lezen | Alleen getest met een nagebootst portaal |
| App Store | Laat apps met één image toe | Niet passend: deze app gebruikt een apart PostgreSQL, zoals het bouwplan eist | Extern geblokkeerd: V3 moet een app met twee containers toestaan |
| Android-updates | Geen koppelvlak gevonden | Eigen updatebron met controlesom en ondertekenaar | Eigen bron werkt; koppeling extern geblokkeerd |
| Smart Home | Geen koppelvlak gevonden voor een keukenpaneel | Eigen keukenscherm op `/keuken`, alleen lezen | Eigen scherm werkt; koppeling extern geblokkeerd |
| AI Studio | Geen tekst-API gevonden | Instelbaar adres voor een lokale taalserver | Alleen getest met een nagebootste server |

Voor een proef met het echte portaal zijn `HUB_URL`, `HUB_ENROLLMENT_TOKEN` en `HUB_KEY_FINGERPRINT` nodig, in een aparte V3-testomgeving. Koppelen aan productie gebeurt alleen na uitdrukkelijke toestemming.
