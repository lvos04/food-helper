# Leon Food Manager

Weekmenu, boodschappen en voorraad voor een huishouden, met een eigen server op TrueNAS en een Android-app. De app zoekt per winkel het voordeligste menu, vergelijkt alleen complete en actuele manden en tipt heel goedkope producten voor de voorraadkast of vriezer. Alles werkt zonder cloud, zonder AI en zonder andere apps.

- [Snelstart](docs/SNELSTART.md)
- [Installeren op TrueNAS](docs/INSTALLATIE-TRUENAS.md)
- [Android-app](docs/ANDROID.md)
- [Back-up en herstel](docs/HERSTEL.md)
- [Prijsbronnen en dekking](docs/PRIJSBRONNEN.md)
- [Slimme hulp (standaard uit)](docs/SLIMME-HULP.md)
- [Koppelingen met V3](docs/KOPPELINGEN.md)
- [Testrapport](docs/TESTRAPPORT.md), [eisenmatrix F001–F121](docs/EISENMATRIX.md) en [aanvullende eisen](docs/AANVULLENDE-EISEN.md)

## Ontwikkelen

`server/` is de Rust-server met het webbeheer in `server/web`, `android/` de app en `deploy/` het installatiepakket.

    # tests, met een PostgreSQL 16 op poort 5499
    cargo test --manifest-path server/Cargo.toml
    # eisenmatrix opnieuw maken
    python3 scripts/eisenmatrix.py

De API-beschrijving staat op `/api/v1/openapi.json`.
