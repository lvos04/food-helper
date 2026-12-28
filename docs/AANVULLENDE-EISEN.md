# Aanvullende eisen

Deze eisen staan niet in het register F001–F121. A01 tot en met A05 komen uit het bouwplan, A06 en A07 zijn op 28 december 2026 toegevoegd.

| Nr. | Eis | Ontwerp en implementatie | Test | Status |
|---|---|---|---|---|
| A01 | Hulp als er tijdens het koken iets misgaat | Vaste raad per probleem met eigen voorraad en allergieën, in web en app; zonder verbinding een korte algemene raad (`api.rs`, `Cook.kt`) | `a01_kookhulp_houdt_rekening_met_allergie` | geslaagd |
| A02 | Seintje wanneer het koken moet beginnen | Berekende begintijd, wekker op de telefoon, vervalt bij een ander gerecht (`jobs.rs`, `Work.kt`) | `a_apparaatfilter_en_starttijd`, `f002_f009_dagwijziging_past_alleen_die_dag_aan_en_rekent_starttijd_opnieuw` | gebouwd: de wekker is nog niet op een echte telefoon beproefd |
| A03 | Alleen recepten voor de apparaten die er zijn | Apparaten bij Instellingen, harde filter in de planner | `a_apparaatfilter_en_starttijd` | geslaagd |
| A04 | Eenmalige boodschappen | Toevoegen met tekst of spraak, telt mee in de mand en herhaalt niet | `f018_barbecue_blijft_na_herplanning_en_alleen_deze_week`, `f085_f088_f089_f094_f102_lijst_looproute_export_en_delen` | geslaagd |
| A05 | Persoonlijke alternatieven | Eigen vervangers per vast product en variant per persoon | `f022_alleen_naturel_150_gram`, `f034_basis_een_keer_varianten_per_persoon` | geslaagd |
| A06 | Heel goedkope producten voor de voorraadkast of vriezer actief aanraden | Vergelijkt met de eigen normale prijs, houdt rekening met voorraad, allergieën, houdbaarheid en een apart bedrag; toont reden, normale prijs en een zinnig aantal; staat op Vandaag, Week, Lijst en Voorraad en in de weekmelding (`domain/stock.rs`) | vier tests `a06_voorraadtip_…` en `a06_overgenomenTipVerdwijntEnStaatOpDeLijst` | geslaagd met verzonnen prijzen |
| A07 | Prijzen automatisch ophalen | Aanbiedingen van twaalf ketens via PrijsProfeet, normale prijzen waar Checkjebon nog leeft; stilstaande prijzen tellen niet als actueel; productnamen worden herkend zonder merk en maat (`prijsprofeet.rs`, `sources.rs`, `domain/catalog.rs`) | dertien servertests `a07_…`, `a07_productnamen_worden_goed_herkend` en een proef met de echte diensten | aanbiedingen geslaagd; normale prijzen van het hele schap **deels**, zie [Prijsbronnen](PRIJSBRONNEN.md) |
