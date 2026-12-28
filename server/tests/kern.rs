//! Acceptatietests van de rekenkern. De naam begint met het F-nummer uit het register.
use chrono::{Days, NaiveDate, TimeZone, Utc};
use lfm::domain::{catalog::*, planner::*, pricing::*, schedule::*, text, *};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

fn d(s: &str) -> NaiveDate {
    s.parse().unwrap()
}
/// zondag
fn sun() -> NaiveDate {
    d("2027-01-03")
}
fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}
fn eater(n: u128, name: &str) -> Eater {
    Eater { id: id(n), name: name.into(), portion_pct: 100, ..Default::default() }
}
fn store(n: u128, chain: &str) -> Store {
    Store { id: id(100 + n), chain: chain.into(), name: chain.to_uppercase(), active: true, ..Default::default() }
}
fn prod(n: u128, chain: &str, group: &str, size: i64, unit: Unit, cents: i64) -> Product {
    Product {
        id: id(1000 + n),
        chain: chain.into(),
        group: group.into(),
        name: format!("{group} {size} {chain} {n}"),
        size: size * 1000,
        unit,
        price_cents: Some(cents),
        price_at: Some(Utc.with_ymd_and_hms(2027, 1, 2, 6, 0, 0).unwrap()),
        price_source: "test".into(),
        allergens: Some(catalog().ingredients.get(group).map(|i| i.allergens.clone()).unwrap_or_default()),
        category: catalog().ingredients.get(group).map(|i| i.category.clone()).unwrap_or_default(),
        ..Default::default()
    }
}
/// Elk ingrediënt heeft bij beide winkels één pak van een vaste maat.
fn world() -> World {
    let c = catalog();
    let mut products = vec![];
    for (k, i) in c.ingredients.values().enumerate() {
        for (j, ch) in ["ah", "jumbo"].iter().enumerate() {
            let size = if i.unit == Unit::Piece { if i.slug == "ei" { 10 } else { 1 } } else { 500 };
            products.push(prod((k * 2 + j) as u128, ch, &i.slug, size, i.unit, 100 + (k as i64 * 37) % 200 + j as i64 * 10));
        }
    }
    World {
        now: Utc.with_ymd_and_hms(2027, 1, 2, 8, 0, 0).unwrap(),
        eaters: vec![eater(1, "Leon"), eater(2, "Huisgenoot")],
        ings: c.ingredients.clone(),
        recipes: c.recipes.clone(),
        stores: vec![store(1, "ah"), store(2, "jumbo")],
        products,
        ..Default::default()
    }
}
fn no_dinners(w: &mut World) {
    for t in &mut w.settings.week_a {
        t.cook = false;
    }
}
fn fav(n: u128, group: &str, packs: i64) -> Favourite {
    Favourite { id: id(5000 + n), group: group.into(), name: format!("{group} regel {n}"), packs, required: true, ..Default::default() }
}
fn only(w: &mut World, chain: &str, group: &str, ps: Vec<Product>) {
    w.products.retain(|p| !(p.chain == chain && p.group == group));
    w.products.extend(ps);
}
fn plan(w: &World) -> StorePlan {
    plan_store(w, &w.stores[0], sun(), &[])
}
fn line<'a>(p: &'a StorePlan, g: &str) -> &'a Line {
    p.lines.iter().find(|l| l.group == g).unwrap_or_else(|| panic!("geen regel {g}: {:?}", p.lines.iter().map(|l| &l.group).collect::<Vec<_>>()))
}
fn has(p: &StorePlan, g: &str) -> bool {
    p.lines.iter().any(|l| l.group == g)
}
fn offer(p: &[Uuid], kind: OfferKind) -> Offer {
    Offer { id: id(9000), chain: "ah".into(), store_id: None, product_ids: p.to_vec(), kind, valid_from: sun(), valid_to: sun() + Days::new(6), needs_card: false, max_items: None, private_to: None, confirmed: true }
}
fn lot(n: u128, group: &str, qty: i64, unit: Unit) -> Lot {
    Lot { id: id(7000 + n), group: group.into(), name: group.into(), qty: qty * 1000, unit, pack_size: qty * 1000, certain: true, allergens: Some(vec![]), location: "kast".into(), ..Default::default() }
}

#[test]
fn f001_vrije_dag_en_basisschema_herhaalt() {
    let w = world();
    let mut o = BTreeMap::new();
    let wed = d("2027-01-06");
    o.insert(wed, DayTemplate { cook: false, ..Default::default() });
    assert!(!day(&w.settings, &o, wed).cook);
    assert!(day(&w.settings, &o, wed + Days::new(7)).cook, "volgende week weer het basisschema");
    let mut weekly = w.settings.clone();
    weekly.week_a[2].cook = false;
    assert!(!day(&weekly, &BTreeMap::new(), wed + Days::new(7)).cook, "wekelijks blijft uit");
}

#[test]
fn f002_twee_en_een_halve_portie_is_factor_1_25() {
    let w = world();
    let r = w.recipe("spaghetti-bolognese").unwrap().clone();
    let din = w.dinner(sun(), &DayTemplate { guests: vec![50], ..Default::default() }, &r);
    assert_eq!(din.pct(), 250);
    for a in &r.ingredients {
        let got = w.dinner_amounts(&din).iter().find(|x| x.slug == a.slug).unwrap().qty;
        assert_eq!(got * 4, a.qty * 5, "{}", a.slug);
    }
}

#[test]
fn f003_drukke_avond_sluit_25_minuten_uit() {
    let mut w = world();
    let mut r = w.recipe("omelet").unwrap().clone();
    r.id = "test-25".into();
    r.steps = vec![Step { kind: StepKind::Cook, minutes: 25, text: "x".into() }];
    w.recipes.push(r);
    let t = DayTemplate { busy: true, ..Default::default() };
    let c = w.candidates(sun(), &t);
    assert!(!c.is_empty() && c.iter().all(|r| r.total_minutes() <= 20));
    assert!(w.candidates(sun(), &DayTemplate { max_minutes: Some(25), ..Default::default() }).iter().any(|r| r.id == "test-25"));
}

#[test]
fn f004_geschrapte_dag_houdt_gekochte_groente_beschikbaar() {
    let mut w = world();
    w.recipes.retain(|r| r.id == "kip-kerrie" || r.kind != "dinner");
    no_dinners(&mut w);
    w.settings.week_a[2].cook = true; // woensdag
    w.lots = vec![lot(1, "broccoli", 300, Unit::G)];
    let p = plan(&w);
    assert_eq!(p.dinners.len(), 1);
    assert!(!has(&p, "broccoli"), "broccoli van dinsdag wordt woensdag gebruikt");
}

#[test]
fn f005_vergrendeld_gerecht_blijft_gelijk() {
    let mut w = world();
    let p = plan(&w);
    let mut fri = p.dinners.iter().find(|x| x.date == d("2027-01-08")).unwrap().clone();
    fri.locked = true;
    for x in &mut w.products {
        x.price_cents = x.price_cents.map(|c| 400 - c);
    }
    let q = plan_store(&w, &w.stores[0], sun(), std::slice::from_ref(&fri));
    let same = q.dinners.iter().find(|x| x.date == fri.date).unwrap();
    assert_eq!((&same.recipe_id, same.date, &same.shares), (&fri.recipe_id, fri.date, &fri.shares));
}

#[test]
fn f006_agenda_leest_alleen_bezette_tijd() {
    let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nSUMMARY:Tandarts geheim\r\nDTSTART;TZID=Europe/Amsterdam:20270105T170000\r\nDTEND;TZID=Europe/Amsterdam:20270105T193000\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nDTSTART:20270106T100000Z\r\nDTEND:20270106T110000Z\r\nTRANSP:TRANSPARENT\r\nEND:VEVENT\r\nEND:VCALENDAR";
    let b = parse_ics_busy(ics, chrono_tz::Europe::Amsterdam);
    assert_eq!(b, vec![(Utc.with_ymd_and_hms(2027, 1, 5, 16, 0, 0).unwrap(), Utc.with_ymd_and_hms(2027, 1, 5, 18, 30, 0).unwrap())]);
}

#[test]
fn f007_week_a_en_b_over_de_jaargrens() {
    let mut s = Settings { ab_anchor: Some(d("2026-12-21")), ..Default::default() };
    s.week_b = Some(vec![DayTemplate { cook: false, ..Default::default() }; 7]);
    let e = BTreeMap::new();
    let got: Vec<bool> = ["2026-12-21", "2026-12-28", "2027-01-01", "2027-01-04", "2027-01-11"].iter().map(|x| day(&s, &e, d(x)).cook).collect();
    assert_eq!(got, [true, false, false, true, false]);
}

#[test]
fn f008_geen_maaltijden_tijdens_vakantie() {
    let mut w = world();
    w.settings.vacation = Some(Vacation { from: d("2027-01-01"), to: d("2027-01-20"), return_list_day: d("2027-01-21"), items: vec!["melk".into()] });
    w.eaters[0].breakfast_days = (0..7).collect();
    let p = plan(&w);
    assert!(p.dinners.is_empty() && p.lines.is_empty());
}

#[test]
fn f009_eigen_portie_en_bereidingstijd() {
    let w = world();
    let r = w.recipe("omelet").unwrap();
    let times = BTreeMap::from([(id(1), "18:00".to_string()), (id(2), "20:00".to_string())]);
    let x = w.dinner(sun(), &DayTemplate { times, ..Default::default() }, r);
    assert_eq!(x.shares.len(), 2);
    assert_eq!(x.shares.iter().map(|s| s.start_cooking.clone().unwrap()).collect::<Vec<_>>(), ["17:44", "19:44"]);
}

#[test]
fn f010_elke_avond_een_volledig_recept() {
    let w = world();
    let p = plan(&w);
    assert_eq!(p.dinners.len(), 5);
    for x in &p.dinners {
        let r = w.recipe(&x.recipe_id).unwrap();
        assert!(!r.steps.is_empty() && !w.dinner_amounts(x).is_empty() && r.total_minutes() > 0);
        assert!(r.total_minutes() <= 25);
    }
    let ids: BTreeSet<_> = p.dinners.iter().map(|x| &x.recipe_id).collect();
    assert_eq!(ids.len(), 5, "geen herhaling binnen de week");
}

#[test]
fn f011_vaste_snack_en_drank_zonder_recept() {
    let mut w = world();
    no_dinners(&mut w);
    w.favs = vec![fav(1, "cola", 1), fav(2, "chips", 2)];
    let p = plan(&w);
    assert_eq!((line(&p, "cola").count, line(&p, "chips").count), (1, 2));
    assert_eq!(p.checkout_cents, line(&p, "cola").total() + line(&p, "chips").total());
    assert!(p.checkout_cents > 0);
}

#[test]
fn f012_ontbijt_voor_een_eter() {
    let mut w = world();
    no_dinners(&mut w);
    w.eaters[0].breakfast_days = vec![0, 1, 2];
    let p = plan(&w);
    assert_eq!(line(&p, "havermout").needed, 3 * 45_000);
    w.eaters[1].breakfast_days = vec![0];
    assert_eq!(line(&plan(&w), "havermout").needed, 4 * 45_000);
}

#[test]
fn f013_lunchportie_verhoogt_alleen_die_avond() {
    let w = world();
    let r = w.recipe("chili-sin-carne").unwrap();
    let a = w.dinner(sun(), &DayTemplate::default(), r);
    let b = w.dinner(sun(), &DayTemplate { lunchbox: 1, ..Default::default() }, r);
    assert_eq!((a.pct(), b.pct()), (200, 300));
}

#[test]
fn f014_drie_fruitmomenten_en_twee_toetjes() {
    let mut w = world();
    no_dinners(&mut w);
    w.settings.fruit_moments = 3;
    w.settings.desserts = 2;
    let p = plan(&w);
    let labels: BTreeSet<_> = p.lines.iter().flat_map(|l| l.uses.iter().map(|u| (u.label.clone(), u.date))).collect();
    assert_eq!(labels.len(), 5, "vijf porties: {labels:?}");
}

#[test]
fn f015_koffie_aanvullen_bij_minimum() {
    let mut w = world();
    no_dinners(&mut w);
    w.favs = vec![Favourite { mode: FavMode::LowStock, min_stock: 2, ..fav(1, "koffie", 1) }];
    w.lots = vec![lot(1, "koffie", 500, Unit::G)];
    assert_eq!(line(&plan(&w), "koffie").count, 1);
    w.lots.push(lot(2, "koffie", 500, Unit::G));
    assert!(!has(&plan(&w), "koffie"));
}

#[test]
fn f016_wasmiddel_telt_in_mand_niet_in_voeding() {
    let mut w = world();
    no_dinners(&mut w);
    w.favs = vec![fav(1, "wasmiddel", 1)];
    let p = plan(&w);
    assert_eq!(p.categories["huishouden"], p.checkout_cents);
    assert!(w.ings["wasmiddel"].kcal_100.is_none());
}

#[test]
fn f017_eigen_herhaaltermijn() {
    let mut w = world();
    no_dinners(&mut w);
    let f = |n, g: &str, weeks, last: &str| Favourite { mode: FavMode::Occasional, pause_weeks: weeks, last_bought: Some(d(last)), ..fav(n, g, 1) };
    w.favs = vec![f(1, "tandpasta", 6, "2026-12-20"), f(2, "dierenvoer", 2, "2026-12-20")];
    let p = plan(&w);
    assert!(has(&p, "dierenvoer") && !has(&p, "tandpasta"));
}

#[test]
fn f018_barbecue_blijft_na_herplanning_en_alleen_deze_week() {
    let mut w = world();
    let ui = |w: &World| plan(w).lines.iter().find(|l| l.group == "ui").map(|l| l.needed);
    let base = ui(&w);
    w.extras = vec![ExtraNeed { group: "ui".into(), name: "Barbecue voor 6".into(), qty: 600_000, ..Default::default() }];
    assert!(line(&plan(&w), "ui").uses.iter().any(|u| u.label == "Barbecue voor 6" && u.qty == 600_000));
    assert_eq!(plan(&w), plan(&w), "herplannen telt niet dubbel");
    w.extras.clear();
    assert_eq!(ui(&w), base);
}

#[test]
fn f019_gedeeld_telt_een_keer_eigen_porties_apart() {
    let mut w = world();
    no_dinners(&mut w);
    w.favs = vec![fav(1, "chips", 1), fav(2, "chips", 1)];
    assert_eq!(line(&plan(&w), "chips").count, 1);
    w.favs[0].eater = Some(id(1));
    w.favs[1].eater = Some(id(2));
    assert_eq!(line(&plan(&w), "chips").count, 2);
}

#[test]
fn f021_vier_standen_met_en_zonder_korting_en_voorraad() {
    let mut w = world();
    no_dinners(&mut w);
    let chips = w.products.iter().find(|p| p.chain == "ah" && p.group == "chips").unwrap().id;
    let run = |w: &World, mode, stock: bool, deal: bool, last: Option<&str>| {
        let mut w = w.clone();
        w.favs = vec![Favourite { mode, min_stock: 1, pause_weeks: 2, last_bought: last.map(d), ..fav(1, "chips", 1) }];
        if stock {
            w.lots = vec![lot(1, "chips", 500, Unit::G)];
        }
        if deal {
            w.offers = vec![offer(&[chips], OfferKind::PercentOff { pct: 25 })];
        }
        has(&plan(&w), "chips")
    };
    use FavMode::*;
    assert!(run(&w, Always, false, false, None) && run(&w, Always, true, true, None));
    assert!(run(&w, LowStock, false, false, None) && !run(&w, LowStock, true, false, None) && !run(&w, LowStock, true, true, None));
    assert!(!run(&w, OfferOnly, false, false, None) && run(&w, OfferOnly, false, true, None));
    assert!(!run(&w, Occasional, false, true, Some("2026-12-27")) && run(&w, Occasional, false, false, Some("2026-12-20")));
}

#[test]
fn f022_alleen_naturel_150_gram() {
    let mut w = world();
    no_dinners(&mut w);
    let mk = |n, fl: &str, size, c| Product { flavour: fl.into(), ..prod(n, "ah", "chips", size, Unit::G, c) };
    only(&mut w, "ah", "chips", vec![mk(801, "naturel", 150, 199), mk(802, "paprika", 150, 99), mk(803, "naturel", 300, 149)]);
    w.favs = vec![Favourite { variants: vec![VariantRule { flavour: Some("naturel".into()), size: Some(150_000), ..Default::default() }], ..fav(1, "chips", 1) }];
    assert_eq!(line(&plan(&w), "chips").product_id, Some(id(1801)));
}

#[test]
fn f023_prijsgrens_per_kilo() {
    let m = |strict| MaxPrice { cents: 1000, per: PerUnit::Kg, strict };
    assert!(!within_max(&m(false), 210, 1, 200_000, Unit::G));
    assert!(within_max(&m(false), 200, 1, 200_000, Unit::G));
    assert!(!within_max(&m(true), 200, 1, 200_000, Unit::G));
    assert!(!within_max(&m(false), 100, 1, 200_000, Unit::Ml), "massa en volume mengen niet");
    let mut w = world();
    no_dinners(&mut w);
    only(&mut w, "ah", "chips", vec![prod(801, "ah", "chips", 200, Unit::G, 210)]);
    w.favs = vec![Favourite { max_price: Some(m(false)), required: false, ..fav(1, "chips", 1) }];
    assert!(!has(&plan(&w), "chips"));
}

#[test]
fn f024_voorraadgrens_wint_van_een_plus_een() {
    let mut w = world();
    no_dinners(&mut w);
    let c = w.products.iter().find(|p| p.chain == "ah" && p.group == "chips").unwrap().id;
    w.offers = vec![offer(&[c], OfferKind::BuyNPayM { n: 2, m: 1 })];
    w.favs = vec![Favourite { max_stock: Some(2), ..fav(1, "chips", 1) }];
    assert_eq!(line(&plan(&w), "chips").count, 2, "gratis tweede past");
    w.lots = vec![Lot { product_id: Some(c), ..lot(1, "chips", 500, Unit::G) }];
    assert_eq!(line(&plan(&w), "chips").count, 1, "twee extra is uitgesloten");
}

#[test]
fn f025_precies_een_van_drie_smaken() {
    let mut w = world();
    no_dinners(&mut w);
    let mk = |n, fl: &str, c| Product { flavour: fl.into(), ..prod(n, "ah", "chips", 200, Unit::G, c) };
    only(&mut w, "ah", "chips", vec![mk(801, "naturel", 199), mk(802, "paprika", 189), mk(803, "ui", 149), mk(804, "truffel", 99)]);
    let v = |f: &str| VariantRule { flavour: Some(f.into()), ..Default::default() };
    w.favs = vec![Favourite { variants: vec![v("naturel"), v("paprika"), v("ui")], ..fav(1, "chips", 1) }];
    let p = plan(&w);
    let l: Vec<_> = p.lines.iter().filter(|l| l.group == "chips").collect();
    assert_eq!((l.len(), l[0].count, l[0].product_id), (1, 1, Some(id(1803))));
}

/// Rekenproef van pagina 6: A = 24 + 7, B = 26 + 3, splitsen kost 3 extra.
#[test]
fn f026_favorieten_bepalen_mee_de_goedkoopste_winkel() {
    let mut w = world();
    no_dinners(&mut w);
    w.products = vec![prod(1, "ah", "ui", 500, Unit::G, 2400), prod(2, "ah", "chips", 200, Unit::G, 700), prod(3, "jumbo", "ui", 500, Unit::G, 2600), prod(4, "jumbo", "chips", 200, Unit::G, 300)];
    w.extras = vec![ExtraNeed { group: "ui".into(), packs: 1, ..Default::default() }];
    w.favs = vec![fav(1, "chips", 1)];
    for s in &mut w.stores {
        s.travel_cents = 0;
    }
    let a = advise(&w, sun(), &[]);
    assert_eq!((a.winner, a.plans[0].checkout_cents, a.plans[1].checkout_cents), (Some(id(102)), 2900, 3100));
    w.settings.second_store_min_cents = 1;
    w.stores[0].travel_cents = 300; // extra stop bij A: 24+3+3 = 30 > 29
    assert_eq!(advise(&w, sun(), &[]).second_stop, None);
    w.products.retain(|p| p.id != id(1004));
    let a = advise(&w, sun(), &[]);
    assert_eq!(a.winner, Some(id(101)));
    assert!(a.reason.contains("enige winkel met een volledige"));
}

#[test]
fn f027_eerst_optellen_dan_afronden() {
    let mut w = world();
    no_dinners(&mut w);
    only(&mut w, "ah", "noten", vec![prod(801, "ah", "noten", 200, Unit::G, 250)]);
    w.extras = vec![ExtraNeed { group: "noten".into(), qty: 100_000, ..Default::default() }];
    w.favs = vec![Favourite { qty: Some(100_000), ..fav(1, "noten", 1) }];
    let p = plan(&w);
    assert_eq!(p.lines.iter().map(|l| l.count).sum::<i64>(), 1, "100 + 100 g past in één zak");
    w.favs.push(Favourite { qty: Some(100_000), ..fav(2, "noten", 1) });
    assert_eq!(plan(&w).lines.iter().map(|l| l.count).sum::<i64>(), 1, "gedeelde portie telt één keer");
}

#[test]
fn f028_minst_recent_gekochte_krijgt_voorrang() {
    let mut w = world();
    no_dinners(&mut w);
    only(&mut w, "ah", "chips", (801..804).map(|n| prod(n, "ah", "chips", 200, Unit::G, 199)).collect());
    w.favs = vec![Favourite { rotate: true, ..fav(1, "chips", 1) }];
    let first = line(&plan(&w), "chips").product_id;
    w.favs[0].last_product = first;
    assert_ne!(line(&plan(&w), "chips").product_id, first);
}

#[test]
fn f029_verrassing_blijft_binnen_bedrag() {
    let mut w = world();
    no_dinners(&mut w);
    w.products = vec![prod(801, "ah", "chips", 200, Unit::G, 160)];
    w.settings.surprise_cents = 150;
    assert!(plan(&w).lines.is_empty());
    w.settings.surprise_cents = 160;
    assert_eq!(plan(&w).lines.len(), 1);
}

#[test]
fn f030_een_week_overslaan() {
    let mut w = world();
    no_dinners(&mut w);
    w.favs = vec![Favourite { skip_until: Some(sun() + Days::new(7)), ..fav(1, "chips", 1) }];
    assert!(!has(&plan(&w), "chips"));
    assert!(has(&plan_store(&w, &w.stores[0], sun() + Days::new(7), &[]), "chips"));
}

#[test]
fn f032_harde_uitsluiting_blijft_na_goede_beoordeling() {
    let mut w = world();
    w.eaters[1].excluded = vec!["kipfilet".into()];
    w.ratings = vec![(id(2), "kip-kerrie".into(), Rating::Lekker), (id(1), "kip-kerrie".into(), Rating::Lekker)];
    assert!(plan(&w).dinners.iter().all(|x| x.recipe_id != "kip-kerrie"));
    assert!(w.fits(w.recipe("kip-kerrie").unwrap(), &w.eaters[1]).is_err());
}

#[test]
fn f033_onbekend_allergeen_blokkeert_ook_vervanging() {
    let mut w = world();
    no_dinners(&mut w);
    w.eaters[0].allergies = vec!["pinda".into()];
    let mut unknown = prod(801, "ah", "chips", 200, Unit::G, 99);
    unknown.allergens = None;
    only(&mut w, "ah", "chips", vec![unknown, prod(802, "ah", "chips", 200, Unit::G, 299)]);
    w.favs = vec![fav(1, "chips", 1)];
    let p = plan(&w);
    assert_eq!(line(&p, "chips").product_id, Some(id(1802)));
    assert!(alternatives(&w, &w.stores[0], sun(), line(&p, "chips")).is_empty(), "onbekend is ook als vervanger uitgesloten");
    w.eaters[0].allergies.clear();
    assert_eq!(line(&plan(&w), "chips").product_id, Some(id(1801)));
}

#[test]
fn f034_basis_een_keer_varianten_per_persoon() {
    let mut w = world();
    w.eaters[1].diets = vec!["vegetarisch".into()];
    let r = w.recipe("wraps").unwrap();
    let x = w.dinner(sun(), &DayTemplate::default(), r);
    let a = w.dinner_amounts(&x);
    let q = |s: &str| a.iter().filter(|x| x.slug == s).map(|x| x.qty).collect::<Vec<_>>();
    assert_eq!((q("wraps"), q("kipfilet"), q("kidneybonen")), (vec![4000], vec![125_000], vec![200_000]));
}

#[test]
fn f035_nooit_meer_tot_teruggedraaid() {
    let mut w = world();
    let r = w.recipe("omelet").unwrap().clone();
    w.ratings = vec![(id(1), "omelet".into(), Rating::NooitMeer)];
    assert!(w.fits(&r, &w.eaters[0]).is_err() && w.fits(&r, &w.eaters[1]).is_ok());
    w.ratings.clear();
    assert!(w.fits(&r, &w.eaters[0]).is_ok());
}

#[test]
fn f036_gewenste_keuken_wint_bij_gelijke_prijs() {
    let mut w = world();
    no_dinners(&mut w);
    w.settings.week_a[0].cook = true;
    let base = w.recipe("omelet").unwrap().clone();
    let mk = |id: &str, c: &str, spice| Recipe { id: id.into(), name: id.into(), cuisine: c.into(), spice, ..base.clone() };
    w.recipes = vec![mk("a", "nederlands", 0), mk("b", "thais", 1), mk("c", "thais", 3)];
    w.eaters[0].cuisines = vec!["thais".into()];
    w.eaters[0].max_spice = Some(1);
    assert_eq!(plan(&w).dinners[0].recipe_id, "b");
}

#[test]
fn f038_tekort_aan_vegetarische_dagen_wordt_gemeld() {
    let mut w = world();
    w.recipes.retain(|r| ["omelet", "spaghetti-bolognese", "gehaktpan-prei", "kip-kerrie"].contains(&r.id.as_str()));
    w.settings.week_a.iter_mut().enumerate().for_each(|(i, t)| t.cook = i < 3);
    w.settings.vegetarian_days = Some(2);
    let p = plan(&w);
    assert!(p.notes.iter().any(|n| n.contains("Je vroeg 2 vegetarische dagen, er passen er 1")), "{:?}", p.notes);
}

#[test]
fn f039_rauwe_tomaat_nee_saus_ja_allergie_eerst() {
    let mut w = world();
    w.eaters[0].dislikes = vec![Dislike { slug: "tomaat".into(), form: Some("rauw".into()) }];
    assert!(w.fits(w.recipe("couscous-feta").unwrap(), &w.eaters[0]).is_err());
    assert!(w.fits(w.recipe("spaghetti-bolognese").unwrap(), &w.eaters[0]).is_ok());
    w.eaters[0].allergies = vec!["gluten".into()];
    assert!(w.fits(w.recipe("spaghetti-bolognese").unwrap(), &w.eaters[0]).is_err());
}

#[test]
fn f040_hooguit_een_nieuw_gerecht() {
    let mut w = world();
    for r in ["omelet", "chili-sin-carne", "linzensoep", "penne-spinazie", "spaghetti-bolognese", "gebakken-rijst"] {
        w.last_cooked.insert(r.into(), d("2026-11-01"));
    }
    w.settings.max_new_recipes = Some(1);
    let p = plan(&w);
    assert_eq!(p.dinners.len(), 5);
    assert!(p.dinners.iter().filter(|x| !w.last_cooked.contains_key(&x.recipe_id)).count() <= 1);
}

#[test]
fn f041_eigen_menu_per_winkel_met_gelijke_porties() {
    let mut w = world();
    w.favs = vec![fav(1, "chips", 1)];
    for p in w.products.iter_mut().filter(|p| p.chain == "jumbo" && ["rundergehakt", "zalmfilet"].contains(&p.group.as_str())) {
        p.price_cents = Some(1);
    }
    let a = advise(&w, sun(), &[]);
    assert_eq!(a.plans.len(), 2);
    let pct = |p: &StorePlan| p.dinners.iter().map(|x| (x.date, x.pct())).collect::<Vec<_>>();
    assert_eq!(pct(&a.plans[0]), pct(&a.plans[1]));
    assert!(a.plans.iter().all(|p| has(p, "chips") && p.comparable));
    assert_eq!(a.winner, Some(a.plans[0].store_id));
    assert!(a.plans[0].all_in() <= a.plans[1].all_in());
}

#[test]
fn f042_zelfde_lijst_zonder_valse_winnaar() {
    let mut w = world();
    let p = plan(&w);
    w.products.retain(|x| !(x.chain == "jumbo" && x.group == p.lines[0].group));
    let ing = w.ings.get_mut(&p.lines[0].group).unwrap();
    ing.subs.clear();
    let q: Vec<StorePlan> = w.stores.iter().map(|s| price_menu(&w, s, sun(), &p.dinners)).collect();
    assert_eq!(q[0].dinners.iter().map(|x| &x.recipe_id).collect::<Vec<_>>(), q[1].dinners.iter().map(|x| &x.recipe_id).collect::<Vec<_>>());
    assert!(!q[1].comparable && q[1].missing.len() == 1);
    assert_eq!(rank(&w, q).winner, Some(id(101)));
}

#[test]
fn f043_maandagactie_geldt_niet_op_zondag() {
    let mut w = world();
    no_dinners(&mut w);
    w.favs = vec![fav(1, "chips", 1)];
    let c = w.products.iter().find(|p| p.chain == "ah" && p.group == "chips").unwrap().id;
    let full = plan(&w).checkout_cents;
    let mon = sun() + Days::new(1);
    w.offers = vec![Offer { valid_from: mon, valid_to: mon + Days::new(6), ..offer(&[c], OfferKind::PercentOff { pct: 50 }) }];
    assert_eq!(plan(&w).checkout_cents, full);
    assert!(plan_store(&w, &w.stores[0], mon, &[]).checkout_cents < full);
    w.offers[0].store_id = Some(id(999));
    assert_eq!(plan_store(&w, &w.stores[0], mon, &[]).checkout_cents, full, "ander filiaal");
}

#[test]
fn f044_krat_met_statiegeld_kaart_en_limiet() {
    let krat = Product { deposit_cents: 390, ..prod(801, "ah", "cola", 7200, Unit::Ml, 1000) };
    let s = store(1, "ah");
    let o = Offer { needs_card: true, max_items: Some(1), ..offer(&[krat.id], OfferKind::PercentOff { pct: 30 }) };
    let card = BTreeSet::from(["ah".to_string()]);
    let none = BTreeSet::new();
    let c = |cards| Ctx { date: sun(), store: Box::leak(Box::new(s.clone())), cards, profiles: &[] };
    let with = price_basket(&[(&krat, 2)], std::slice::from_ref(&o), &c(&card));
    assert_eq!((with.goods, with.discount, with.deposit, with.total()), (2000, 300, 780, 2480));
    assert_eq!(price_basket(&[(&krat, 2)], std::slice::from_ref(&o), &c(&none)).discount, 0);
}

#[test]
fn f045_tweede_halve_prijs_zonder_stapeling() {
    assert_eq!(600 - discount(&OfferKind::SecondHalf, None, &[200, 200, 200]), 500);
    let p = prod(801, "ah", "chips", 200, Unit::G, 200);
    let s = store(1, "ah");
    let e = BTreeSet::new();
    let c = Ctx { date: sun(), store: &s, cards: &e, profiles: &[] };
    let both = [offer(&[p.id], OfferKind::SecondHalf), offer(&[p.id], OfferKind::PercentOff { pct: 20 })];
    assert_eq!(price_basket(&[(&p, 2)], &both, &c).total(), 300, "alleen de beste actie op hetzelfde paar");
    assert_eq!(discount(&OfferKind::NForPrice { n: 3, cents: 500 }, None, &[200; 5]), 100);
    assert_eq!(discount(&OfferKind::BuyNPayM { n: 2, m: 1 }, None, &[200, 150, 100]), 150);
}

#[test]
fn f046_ontbrekend_geschat_en_verouderd_sluiten_uit() {
    let mut w = world();
    no_dinners(&mut w);
    w.favs = vec![fav(1, "chips", 1), fav(2, "cola", 1), fav(3, "koffie", 1)];
    for p in w.products.iter_mut().filter(|p| p.chain == "ah") {
        match p.group.as_str() {
            "chips" => p.price_cents = None,
            "cola" => p.estimated = true,
            "koffie" => p.price_at = Some(Utc.with_ymd_and_hms(2026, 12, 12, 6, 0, 0).unwrap()),
            _ => {}
        }
    }
    let p = plan(&w);
    assert_eq!((p.missing.len(), p.estimated.len(), p.stale.len(), p.comparable), (1, 1, 1, false));
    assert_eq!((p.priced_lines, p.total_lines), (2, 3));
    assert_eq!(p.oldest_price, Some(Utc.with_ymd_and_hms(2026, 12, 12, 6, 0, 0).unwrap()));
    assert_eq!(advise(&w, sun(), &[]).winner, Some(id(102)));
}

#[test]
fn f047_ontbrekende_groente_wordt_vervangen() {
    let mut w = world();
    w.recipes.retain(|r| r.id == "kip-kerrie");
    no_dinners(&mut w);
    w.settings.week_a[0].cook = true;
    let before = plan(&w);
    w.products.retain(|p| p.group != "broccoli");
    let p = plan(&w);
    let l = line(&p, "sperziebonen");
    assert_eq!((l.needed, l.replaces.as_deref()), (300_000, Some("Broccoli")));
    assert!(p.missing.is_empty());
    assert_ne!(before.dinners[0].cost_cents, p.dinners[0].cost_cents, "receptprijs is herberekend");
}

#[test]
fn f048_zondag_en_maandag_apart() {
    let mut w = world();
    no_dinners(&mut w);
    w.favs = vec![fav(1, "chips", 1)];
    let c = w.products.iter().find(|p| p.chain == "ah" && p.group == "chips").unwrap().id;
    let mon = sun() + Days::new(1);
    w.offers = vec![Offer { valid_from: mon, valid_to: mon, ..offer(&[c], OfferKind::PercentOff { pct: 50 }) }];
    let t = |x| plan_store(&w, &w.stores[0], x, &[]).checkout_cents;
    assert!(t(mon) < t(sun()));
}

#[test]
fn f049_gesloten_filiaal_en_netto_reisvoordeel() {
    let mut w = world();
    no_dinners(&mut w);
    w.products = vec![prod(1, "ah", "ui", 500, Unit::G, 1000), prod(2, "ah", "chips", 200, Unit::G, 900), prod(3, "jumbo", "ui", 500, Unit::G, 1100), prod(4, "jumbo", "chips", 200, Unit::G, 500)];
    w.extras = vec![ExtraNeed { group: "ui".into(), packs: 3, ..Default::default() }, ExtraNeed { group: "chips".into(), packs: 1, ..Default::default() }];
    w.settings.second_store_min_cents = 1;
    w.stores[1].travel_cents = 500;
    let a = advise(&w, sun(), &[]);
    assert_eq!((a.winner, a.second_stop), (Some(id(101)), None), "4 voordeel min 5 reis");
    w.stores[1].travel_cents = 350;
    assert!(advise(&w, sun(), &[]).second_stop.unwrap().contains("€0,50"));
    w.stores[1].opening = vec!["08:00-20:00".into(); 6].into_iter().chain(["".into()]).collect();
    let a = advise(&w, sun(), &[]);
    assert!(!a.plans.iter().find(|p| p.chain == "jumbo").unwrap().comparable && a.second_stop.is_none());
}

#[test]
fn f050_prive_actie_alleen_bevestigd_en_juiste_profiel() {
    let s = store(1, "ah");
    let e = BTreeSet::new();
    let base = Offer { private_to: Some(id(1)), ..offer(&[id(1)], OfferKind::SecondHalf) };
    let ok = |o: &Offer, who: &[Uuid], day| applies(o, &Ctx { date: day, store: &s, cards: &e, profiles: who });
    assert!(ok(&base, &[id(1)], sun()));
    assert!(!ok(&base, &[id(2)], sun()));
    assert!(!ok(&Offer { confirmed: false, ..base.clone() }, &[id(1)], sun()));
    assert!(!ok(&base, &[id(1)], sun() + Days::new(9)));
}

#[test]
fn f051_minimum_en_toeslag_per_scenario() {
    let del = Delivery { fee_cents: 495, minimum_cents: 5000 };
    assert_eq!(scenario(4900, 4900, &del), None);
    assert_eq!(scenario(5100, 5100, &del), Some(5595));
}

#[test]
fn f052_mediaan_van_reguliere_prijzen_in_28_dagen() {
    let now = Utc.with_ymd_and_hms(2027, 1, 2, 0, 0, 0).unwrap();
    let h = |days: i64, c, reg| (now - chrono::Duration::days(days), c, reg);
    assert_eq!(median_regular(&[h(1, 100, true), h(5, 300, true), h(9, 200, true), h(2, 10, false), h(40, 900, true)], now), Some(200));
    assert_eq!(median_regular(&[h(40, 900, true)], now), None);
}

#[test]
fn f053_vaste_lasten_eerst() {
    let mut w = world();
    w.settings.budget_cents = Some(5000);
    only(&mut w, "ah", "koffie", vec![prod(801, "ah", "koffie", 500, Unit::G, 1200)]);
    w.favs = vec![fav(1, "koffie", 1)];
    let p = plan(&w);
    assert_eq!(p.fixed_cents, 1200);
    assert_eq!(5000 - p.fixed_cents, 3800);
}

#[test]
fn f054_rubrieken_sluiten_aan_op_de_kassa() {
    let mut w = world();
    w.favs = vec![fav(1, "cola", 2), fav(2, "chips", 2)];
    for p in w.products.iter_mut().filter(|p| p.group == "cola") {
        p.deposit_cents = 15;
    }
    let c = w.products.iter().find(|p| p.chain == "ah" && p.group == "chips").unwrap().id;
    w.offers = vec![offer(&[c], OfferKind::SecondHalf)];
    let p = plan(&w);
    assert!(p.discount_cents > 0 && p.categories["statiegeld"] == 30);
    assert_eq!(p.categories.values().sum::<i64>(), p.checkout_cents);
    assert_eq!(p.lines.iter().map(|l| l.total()).sum::<i64>(), p.checkout_cents);
}

#[test]
fn f055_verbruik_en_kassabedrag() {
    assert_eq!(used_value(400, 1_000_000, 250_000), 100);
    let p = plan(&world());
    assert!(p.dinners.iter().all(|x| x.cost_per_portion > 0));
    assert!(p.dinners.iter().map(|x| x.cost_cents).sum::<i64>() <= p.checkout_cents);
}

#[test]
fn f056_exact_tekort_met_een_oplossing() {
    let mut w = world();
    no_dinners(&mut w);
    w.products = vec![prod(1, "ah", "koffie", 500, Unit::G, 3900), prod(2, "ah", "chips", 200, Unit::G, 400)];
    w.settings.budget_cents = Some(4000);
    w.favs = vec![fav(1, "koffie", 1), Favourite { required: false, ..fav(2, "chips", 1) }];
    let s = plan(&w).shortage.unwrap();
    assert_eq!((s.cents, s.new_total, s.drop_favourite), (300, Some(3900), Some(id(5002))));
    w.favs[1].required = true;
    let s = plan(&w).shortage.unwrap();
    assert_eq!((s.cents, s.solution), (300, None));
}

#[test]
fn f058_extra_voorraad_uit_eigen_potje() {
    let mut w = world();
    no_dinners(&mut w);
    let k = prod(801, "ah", "koffie", 500, Unit::G, 600);
    w.offers = vec![offer(&[k.id], OfferKind::PercentOff { pct: 50 })];
    only(&mut w, "ah", "koffie", vec![k]);
    w.favs = vec![fav(1, "koffie", 1)];
    let base = plan(&w).checkout_cents;
    w.settings.stock_budget_cents = 300;
    let p = plan(&w);
    assert_eq!((line(&p, "koffie").count, p.stock_pot_cents, p.checkout_cents), (2, 300, base + 300));
    w.settings.stock_budget_cents = 299;
    assert_eq!(plan(&w).checkout_cents, base);
}

#[test]
fn f063_twee_recepten_delen_een_verpakking() {
    let mut w = world();
    no_dinners(&mut w);
    w.extras = vec![ExtraNeed { group: "rijst".into(), qty: 300_000, ..Default::default() }, ExtraNeed { group: "rijst".into(), qty: 200_000, ..Default::default() }];
    assert_eq!(line(&plan(&w), "rijst").count, 1);
}

#[test]
fn f065_onzekere_voorraad_telt_pas_na_bevestiging() {
    let mut w = world();
    no_dinners(&mut w);
    w.extras = vec![ExtraNeed { group: "olie".into(), qty: 100_000, ..Default::default() }];
    w.favs = vec![Favourite { mode: FavMode::LowStock, min_stock: 1, ..fav(1, "cola", 1) }];
    w.lots = vec![Lot { certain: false, ..lot(1, "cola", 1500, Unit::Ml) }];
    assert!(has(&plan(&w), "cola"));
    w.lots[0].certain = true;
    assert!(!has(&plan(&w), "cola"));
}

#[test]
fn f067_vroegste_bruikbare_partij_eerst() {
    let mut w = world();
    w.recipes.retain(|r| r.id == "kip-kerrie");
    no_dinners(&mut w);
    w.settings.week_a[2].cook = true;
    let mk = |n, exp: &str| Lot { expires: Some(d(exp)), ..lot(n, "broccoli", 200, Unit::G) };
    w.lots = vec![mk(1, "2027-01-20"), mk(2, "2027-01-07"), mk(3, "2027-01-04")];
    // Nodig 300: 200 uit partij 2 en 100 uit partij 1; partij 3 is woensdag verlopen.
    assert!(!has(&plan(&w), "broccoli"));
    w.lots.remove(0);
    assert_eq!(line(&plan(&w), "broccoli").needed, 100_000);
}

#[test]
fn f071_alle_recepten_zijn_uitvoerbaar() {
    let c = catalog();
    let din: Vec<_> = c.recipes.iter().filter(|r| r.kind == "dinner").collect();
    assert!(din.len() >= 14, "{}", din.len());
    for r in &c.recipes {
        validate(r, &c.ingredients).unwrap();
        assert!(r.steps.iter().all(|s| s.minutes > 0));
    }
    let mut bad = din[0].clone();
    bad.ingredients.push(Amount { slug: "citroen".into(), qty: 1000 });
    assert!(validate(&bad, &c.ingredients).is_err(), "ongebruikt ingrediënt wordt gemeld");
}

#[test]
fn f072_voorbereiding_plus_garen_en_voorverwarmen() {
    let s = |kind, minutes| Step { kind, minutes, text: "x".into() };
    let r = Recipe { steps: vec![s(StepKind::Prep, 10), s(StepKind::Cook, 20), s(StepKind::Parallel, 12)], ..Default::default() };
    assert_eq!((r.prep_minutes(), r.total_minutes()), (10, 30));
    let oven = catalog().recipes.iter().find(|r| r.id == "ovenkip-aardappel").unwrap();
    assert!(oven.steps[0].text.contains("voor op 200 °C (10 minuten)"));
    assert_eq!(oven.total_minutes(), 50);
}

#[test]
fn f074_hoeveelheid_per_stap_verdubbelt() {
    let c = catalog();
    let a = vec![Amount { slug: "rijst".into(), qty: 50_000 }];
    let t = |pct| step_text("Kook {rijst}.", &scale(&a, 1, pct), &c.ingredients);
    assert_eq!((t(100).as_str(), t(200).as_str()), ("Kook 50 g witte rijst.", "Kook 100 g witte rijst."));
    let half = step_text("Verhit {olie*0.5}.", &[Amount { slug: "olie".into(), qty: 20_000 }], &c.ingredients);
    assert_eq!(half, "Verhit 10 ml olie.");
}

#[test]
fn f075_noodgerecht_uit_voorraad_of_tekortlijst() {
    let mut w = world();
    w.lots = vec![lot(1, "ei", 5, Unit::Piece), lot(2, "champignons", 200, Unit::G), lot(3, "prei", 150, Unit::G), lot(4, "kaas", 50, Unit::G), lot(5, "brood", 140, Unit::G), lot(6, "olie", 15, Unit::Ml)];
    let e = emergency(&w, sun());
    assert_eq!((e[0].0.id.as_str(), e[0].1.len()), ("omelet", 0));
    w.lots.remove(0);
    assert_eq!(emergency(&w, sun()).iter().find(|x| x.0.id == "omelet").unwrap().1, ["5 stuks eieren"]);
}

#[test]
fn f076_open_verpakking_krijgt_voorrang() {
    let mut w = world();
    no_dinners(&mut w);
    w.settings.week_a[0].cook = true;
    let base = Recipe { servings: 2, kind: "dinner".into(), steps: vec![Step { kind: StepKind::Cook, minutes: 10, text: "x".into() }], ..Default::default() };
    let mk = |id: &str, s: &str| Recipe { id: id.into(), name: id.into(), ingredients: vec![Amount { slug: s.into(), qty: 100_000 }], ..base.clone() };
    w.recipes = vec![mk("a", "rijst"), mk("b", "couscous")];
    let l = |n, s| Lot { opened: false, ..lot(n, s, 100, Unit::G) };
    w.lots = vec![l(1, "rijst"), l(2, "couscous")];
    assert_eq!(plan(&w).dinners[0].recipe_id, "a");
    w.lots[1].opened = true;
    assert_eq!(plan(&w).dinners[0].recipe_id, "b");
}

#[test]
fn f077_ingevroren_portie_geeft_geen_koopregel() {
    let mut w = world();
    no_dinners(&mut w);
    let r = w.recipe("chili-sin-carne").unwrap().clone();
    let mut a = w.dinner(sun(), &DayTemplate { freeze: 2, ..Default::default() }, &r);
    assert_eq!(a.pct(), 400);
    let one = price_menu(&w, &w.stores[0], sun(), std::slice::from_ref(&a));
    a.locked = true;
    let later = Dinner { date: sun() + Days::new(3), from_stock: true, freeze: 0, ..a.clone() };
    assert_eq!(price_menu(&w, &w.stores[0], sun(), &[a, later]).checkout_cents, one.checkout_cents);
}

#[test]
fn f078_onbekende_hoeveelheid_blokkeert_opname() {
    let c = catalog();
    let ok = "@ mijn | Mijn rijst | eigen | 0 | 2 | dinner\ni rijst 150, ei 2\nk 12 | Kook {rijst} en bak {ei}.";
    assert_eq!(parse_recipes(ok, &c.ingredients).unwrap()[0].ingredients.len(), 2);
    assert!(parse_recipes(&ok.replace("ei 2", "ei"), &c.ingredients).unwrap_err().contains("hoeveelheid ontbreekt"));
    assert!(parse_recipes(&ok.replace("ei 2", "ei naar smaak"), &c.ingredients).is_err());
}

#[test]
fn f086_alternatief_binnen_toegestane_productgroep() {
    let mut w = world();
    no_dinners(&mut w);
    let mk = |n, fl: &str, c| Product { flavour: fl.into(), ..prod(n, "ah", "chips", 200, Unit::G, c) };
    only(&mut w, "ah", "chips", vec![mk(801, "naturel", 150), mk(802, "naturel", 180), mk(803, "paprika", 99)]);
    w.favs = vec![Favourite { variants: vec![VariantRule { flavour: Some("naturel".into()), ..Default::default() }], ..fav(1, "chips", 1) }];
    let p = plan(&w);
    let l = line(&p, "chips");
    let a = alternatives(&w, &w.stores[0], sun(), l);
    assert_eq!(a.iter().map(|x| (x.product_id, x.total() - l.total())).collect::<Vec<_>>(), [(Some(id(1802)), 30)]);
}

#[test]
fn f092_tweede_actieartikel_verandert_subtotaal() {
    let p = prod(801, "ah", "chips", 200, Unit::G, 200);
    let s = store(1, "ah");
    let e = BTreeSet::new();
    let o = [offer(&[p.id], OfferKind::BuyNPayM { n: 2, m: 1 })];
    let t = |n| price_basket(&[(&p, n)], &o, &Ctx { date: sun(), store: &s, cards: &e, profiles: &[] }).total();
    assert_eq!((t(1), t(2), t(1)), (200, 200, 200));
}

#[test]
fn f099_wissel_een_maaltijd_behoudt_de_rest() {
    let mut w = world();
    w.favs = vec![fav(1, "chips", 1)];
    let p = plan(&w);
    let day = p.dinners[2].date;
    let o = swap_options(&w, &w.stores[0], &p, day);
    assert!(o.len() > 2);
    assert_ne!(o[0].dinners[2].recipe_id, p.dinners[2].recipe_id);
    for (i, x) in p.dinners.iter().enumerate().filter(|x| x.0 != 2) {
        assert_eq!((&x.recipe_id, &x.shares), (&o[0].dinners[i].recipe_id, &o[0].dinners[i].shares));
    }
    assert!(has(&o[0], "chips"));
}

#[test]
fn f101_stille_uren_ook_bij_wintertijd() {
    let s = Settings::default();
    let at = |x: &str| x.parse::<chrono::DateTime<Utc>>().unwrap();
    assert_eq!(after_quiet(&s, at("2027-01-05T22:00:00Z")), at("2027-01-06T07:00:00Z"), "23.00 lokaal wacht tot 08.00");
    assert_eq!(after_quiet(&s, at("2027-01-05T12:00:00Z")), at("2027-01-05T12:00:00Z"));
    assert_eq!(after_quiet(&s, at("2027-10-30T21:30:00Z")), at("2027-10-31T07:00:00Z"), "nacht van de wintertijd");
}

#[test]
fn f103_onder_twee_euro_weigert_exact_twee() {
    let i = &catalog().ingredients;
    let r = text::parse_rule("alleen mijn favoriete chips onder twee euro", i);
    assert_eq!(r.group.as_deref(), Some("chips"));
    let m = r.max_price.unwrap();
    assert!(!within_max(&m, 200, 1, 200_000, Unit::G) && within_max(&m, 199, 1, 200_000, Unit::G));
    let k = text::parse_rule("elke week twee zakken chips naturel van maximaal €10 per kilo", i);
    assert_eq!((k.packs, k.flavour.as_deref(), k.max_price), (2, Some("naturel"), Some(MaxPrice { cents: 1000, per: PerUnit::Kg, strict: false })));
    assert!(!text::parse_rule("iets lekkers", i).unclear.is_empty());
}

#[test]
fn f105_wijziging_van_getal_wordt_geweigerd() {
    let o = "Bak 200 g kip 7 minuten op 180 °C.";
    assert!(text::simplification_ok(o, "Leg 200 gram kip in de pan. Bak 7 min op 180 graden."));
    for bad in ["Bak 250 g kip 7 minuten op 180 °C.", "Bak 200 g kip 8 minuten op 180 °C.", "Bak 200 g kip op 180 °C.", ""] {
        assert!(!text::simplification_ok(o, bad), "{bad}");
    }
    for r in &catalog().recipes {
        for s in &r.steps {
            assert!(text::simplification_ok(&s.text, &text::simplify(&s.text)));
        }
    }
}

#[test]
fn f107_folder_is_concept_met_data_winkel_en_product() {
    let i = &catalog().ingredients;
    let v = text::parse_folder("JUMBO folder\nGeldig van 30-12 t/m 5-1\nJumbo chips naturel 250 g 2e halve prijs\nKoffie 500 g 1+1 gratis\nCola 25% korting", d("2026-12-28"), i);
    assert_eq!(v.len(), 3);
    assert_eq!((v[0].kind.clone(), v[0].valid_from, v[0].valid_to, v[0].chain.as_deref()), (Some(OfferKind::SecondHalf), Some(d("2026-12-30")), Some(d("2027-01-05")), Some("jumbo")));
    assert!(v.iter().all(|x| x.unclear.is_empty()), "{v:?}");
    assert!(!text::parse_folder("Chips 25% korting", d("2026-12-28"), i)[0].unclear.is_empty());
}

#[test]
fn f108_twee_pakken_melk() {
    let v = text::parse_groceries("twee pakken melk, 500 gram gehakt en wat uien", &catalog().ingredients);
    assert_eq!((v[0].group.as_deref(), v[0].packs, v[0].unclear.is_none()), (Some("melk"), 2, true));
    assert_eq!((v[1].group.as_deref(), v[1].qty), (Some("rundergehakt"), 500_000));
    assert!(v[2].unclear.is_some());
}

#[test]
fn f069_bon_vingerafdruk_en_onzekere_regels() {
    let t = "JUMBO\n27-12-2026\n2 HALFV MELK 1,46\nCHIPS NATUREL 0,85\nBONUS CHIPS -0,20\n?? 1,00\nTOTAAL 3,11\nPIN 3,11";
    let r = text::parse_receipt(t);
    assert_eq!((r.lines.len(), r.lines[0].count, r.total, r.matches_total), (4, 2, Some(311), true));
    assert!(r.lines[3].uncertain.is_some());
    assert_eq!(r.hash, text::parse_receipt(&t.to_lowercase().replace(' ', "  ")).hash);
}

#[test]
fn f109_voorkeur_pas_na_herhaalde_afwijzing_als_voorstel() {
    let c = catalog();
    let e = eater(1, "Leon");
    let r = |x: &str| (id(1), x.to_string(), Rating::NooitMeer);
    let two = vec![r("stamppot-spinazie"), r("penne-spinazie")];
    assert!(text::infer_preferences(&e, &two, &c.recipes, &c.ingredients).is_empty());
    let three = [two, vec![r("omelet"), r("gehaktpan-prei"), r("gebakken-rijst")]].concat();
    let p = text::infer_preferences(&e, &three, &c.recipes, &c.ingredients);
    assert!(p.iter().any(|x| x.dislike == "prei"), "{p:?}");
}

/// Onafhankelijke uitputtende referentie voor verpakkingen en acties (pagina 13).
#[test]
fn a_referentie_uitputtende_verpakkingskeuze() {
    use rand::{Rng, SeedableRng};
    let mut rng = rand::rngs::StdRng::seed_from_u64(20261228);
    for case in 0..300 {
        let mut w = world();
        no_dinners(&mut w);
        let ps: Vec<Product> = (0..3).map(|n| prod(801 + n, "ah", "rijst", rng.gen_range(1..=10) * 100, Unit::G, rng.gen_range(50..400))).collect();
        let kind = match rng.gen_range(0..4) {
            0 => OfferKind::SecondHalf,
            1 => OfferKind::BuyNPayM { n: 2, m: 1 },
            2 => OfferKind::PercentOff { pct: 30 },
            _ => OfferKind::NForPrice { n: 3, cents: 300 },
        };
        let lucky = rng.gen_range(0..3usize);
        w.offers = vec![offer(&[ps[lucky].id], kind.clone())];
        let need = rng.gen_range(1..=16) * 100;
        w.extras = vec![ExtraNeed { group: "rijst".into(), qty: need * 1000, ..Default::default() }];
        only(&mut w, "ah", "rijst", ps.clone());
        let mut best = i64::MAX;
        for a in 0..=18i64 {
            for b in 0..=18i64 {
                for c in 0..=18i64 {
                    let n = [a, b, c];
                    if n.iter().filter(|x| **x > 0).count() > 2 || (0..3).map(|k| n[k] * ps[k].size).sum::<i64>() < need * 1000 {
                        continue;
                    }
                    let cost: i64 = (0..3)
                        .map(|k| {
                            let u = ps[k].price_cents.unwrap();
                            let off = if k != lucky {
                                0
                            } else {
                                match kind {
                                    OfferKind::SecondHalf => (n[k] / 2) * (u / 2),
                                    OfferKind::BuyNPayM { .. } => (n[k] / 2) * u,
                                    OfferKind::PercentOff { .. } => n[k] * (u * 30 / 100),
                                    _ => (n[k] / 3) * (3 * u - 300).max(0),
                                }
                            };
                            n[k] * u - off
                        })
                        .sum();
                    best = best.min(cost);
                }
            }
        }
        assert_eq!(plan(&w).checkout_cents, best, "geval {case}: nodig {need} g, {kind:?} op {lucky}, {:?}", ps.iter().map(|p| (p.size / 1000, p.price_cents)).collect::<Vec<_>>());
    }
}

/// Kleine week waarbij alle combinaties zijn door te rekenen.
#[test]
fn a_referentie_uitputtende_weekkeuze() {
    let mut w = world();
    w.recipes.retain(|r| r.kind == "dinner");
    w.recipes.truncate(8);
    w.settings.week_a.iter_mut().enumerate().for_each(|(i, t)| {
        t.cook = i < 3;
        t.max_minutes = None;
    });
    let p = plan(&w);
    let days: Vec<_> = p.dinners.iter().map(|x| x.date).collect();
    let t = DayTemplate { cook: true, ..Default::default() };
    let mut best = i64::MAX;
    for a in &w.recipes {
        for b in &w.recipes {
            for c in &w.recipes {
                if a.id < b.id && b.id < c.id {
                    let x: Vec<Dinner> = days.iter().zip([a, b, c]).map(|(d, r)| w.dinner(*d, &t, r)).collect();
                    best = best.min(price_menu(&w, &w.stores[0], sun(), &x).checkout_cents);
                }
            }
        }
    }
    assert_eq!(p.checkout_cents, best);
}

#[test]
fn a_apparaatfilter_en_starttijd() {
    let mut w = world();
    let t = DayTemplate { max_minutes: None, ..Default::default() };
    assert!(w.candidates(sun(), &t).iter().any(|r| r.id == "ovenkip-aardappel"));
    w.settings.missing_tools = vec!["oven".into()];
    assert!(!w.candidates(sun(), &t).iter().any(|r| r.id == "ovenkip-aardappel"));
    assert_eq!(start_time("18:00", 25).as_deref(), Some("17:35"));
    assert_eq!(start_time("19:30", 25).as_deref(), Some("19:05"));
}

#[test]
fn a_maten_uit_echte_bronnen() {
    for (s, n, want) in [
        ("6 x 250 ml", "", Some((1_500_000, Unit::Ml))),
        ("ca. 170 g", "", Some((170_000, Unit::G))),
        ("0,5 l", "", Some((500_000, Unit::Ml))),
        ("per stuk", "", Some((1000, Unit::Piece))),
        ("", "Jumbo Broccoli 500 g", Some((500_000, Unit::G))),
        ("1 KILO", "", Some((1_000_000, Unit::G))),
        ("", "Verse Knoflook", None),
        ("150 GRAM", "", Some((150_000, Unit::G))),
    ] {
        assert_eq!(parse_size(s, n), want, "{s} {n}");
    }
}

fn tips(w: &World) -> Vec<lfm::domain::stock::StockTip> {
    lfm::domain::stock::tips(w, sun(), &BTreeMap::new(), &BTreeSet::new(), 5)
}

#[test]
fn a06_voorraadtip_bij_heel_goedkope_pasta_en_vriesproduct() {
    let mut w = world();
    let pasta = prod(901, "ah", "spaghetti", 500, Unit::G, 200);
    let vis = prod(902, "ah", "vissticks", 450, Unit::G, 400);
    let sla = prod(903, "ah", "sla", 200, Unit::G, 100);
    w.offers = vec![
        offer(&[pasta.id], OfferKind::BuyNPayM { n: 2, m: 1 }),
        offer(&[vis.id], OfferKind::PercentOff { pct: 40 }),
        offer(&[sla.id], OfferKind::PercentOff { pct: 80 }),
    ];
    only(&mut w, "ah", "spaghetti", vec![pasta]);
    only(&mut w, "ah", "vissticks", vec![vis]);
    only(&mut w, "ah", "sla", vec![sla]);
    let t = tips(&w);
    let names: Vec<_> = t.iter().map(|x| (x.group.as_str(), x.place.as_str(), x.percent, x.count)).collect();
    // Sla bederft en krijgt dus nooit een voorraadtip.
    assert_eq!(names, [("spaghetti", "voorraadkast", 50, 4), ("vissticks", "vriezer", 40, 4)]);
    assert_eq!((t[0].total_cents, t[0].saving_cents, t[0].each_cents), (400, 400, 100));
}

#[test]
fn a06_voorraadtip_respecteert_voorraad_allergie_drempel_en_versheid() {
    let mut w = world();
    let mut p = prod(901, "ah", "spaghetti", 500, Unit::G, 200);
    w.offers = vec![offer(&[p.id], OfferKind::PercentOff { pct: 40 })];
    only(&mut w, "ah", "spaghetti", vec![p.clone()]);
    w.lots = vec![lot(1, "spaghetti", 500, Unit::G); 3];
    assert_eq!(tips(&w)[0].count, 1, "drie in huis, maximaal vier");
    w.lots.push(lot(2, "spaghetti", 500, Unit::G));
    assert!(tips(&w).is_empty(), "kast is vol");
    w.lots.clear();
    w.settings.stock_tip_pct = 41;
    assert!(tips(&w).is_empty());
    w.settings.stock_tip_pct = 30;
    w.eaters[0].allergies = vec!["gluten".into()];
    assert!(tips(&w).is_empty());
    w.eaters[0].allergies = vec!["pinda".into()];
    p.allergens = None;
    only(&mut w, "ah", "spaghetti", vec![p.clone()]);
    assert!(tips(&w).is_empty(), "onbekende allergenen");
    w.eaters[0].allergies.clear();
    assert_eq!(tips(&w).len(), 1);
    p.price_at = Some(Utc.with_ymd_and_hms(2026, 12, 1, 6, 0, 0).unwrap());
    only(&mut w, "ah", "spaghetti", vec![p]);
    assert!(tips(&w).is_empty(), "verouderde prijs");
}

#[test]
fn a06_voorraadtip_uit_eigen_prijsgeschiedenis() {
    let mut w = world();
    let p = prod(901, "ah", "penne", 500, Unit::G, 60);
    let normal = BTreeMap::from([(p.id, 120)]);
    only(&mut w, "ah", "penne", vec![p]);
    let t = lfm::domain::stock::tips(&w, sun(), &normal, &BTreeSet::new(), 5);
    assert_eq!((t[0].percent, t[0].count, t[0].saving_cents), (50, 4, 240));
    assert!(tips(&w).is_empty(), "zonder bewijs geen tip");
}

/// Echte namen uit openbare prijslijsten. Een gemiste naam kost een product; een foute naam geeft een verkeerd advies.
#[test]
fn a07_productnamen_worden_goed_herkend() {
    let c = lfm::domain::catalog::catalog();
    let of = |n: &str| {
        let p = lfm::domain::catalog::plain(n);
        c.matchers.iter().filter(|m| m.1.hit(&p)).map(|m| m.0.as_str()).collect::<Vec<_>>().join("+")
    };
    for (name, want) in [
        ("Honig Spaghetti origineel 550g", "spaghetti"), ("Grand'Italia Spaghetti Volkoren 500 g", "spaghetti"), ("Rummo Penne Rigate № 66 500 g", "penne"),
        ("G'woon Basmatirijst", "rijst"), ("Lassie Toverrijst Voordeelpak 750 g", "rijst"), ("Coca-Cola Zero sugar", "cola"), ("Pepsi Cola max", "cola"),
        ("Lay's Naturel Chips 100 gr", "chips"), ("Arla Biologisch milde halfvolle yoghurt", "yoghurt"), ("1 de Beste Uien", "ui"), ("Uien rood", "rode-ui"),
        ("Vleeschmeesters Rundergehakt 500 gram", "rundergehakt"), ("AH Terra Biologische tofu", "tofu"), ("Iglo Spinazie Fijn Gehakt", "diepvries-spinazie"),
        ("Jumbo Gewassen Spinazie 600 g", "spinazie"), ("Dr. Oetker Ristorante Pizza Mozzarella 355 g", "diepvries-pizza"), ("Mutti Polpa di Pomodoro", "tomatenblokjes"),
        ("Douwe Egberts Aroma Rood Filterkoffie 500 g", "koffie"), ("AH Rond volkoren heel", "brood"), ("Neutral Waspoeder parfumvrij wit 18 wasbeurten", "wasmiddel"),
        ("AH Groene pesto", ""), ("Dreft Afwasmiddel max power lemon", ""), ("AH Goudse komijn belegen 48+ plakken", ""), ("AH Kipfilet kerrie", ""),
        ("Honig Maaltijdmix voor Macaroni en Spaghetti 41 g", ""), ("AH Bloemkoolrijst", ""), ("Doritos Pure Paprika Tortilla Chips 170 gr", ""), ("Coca-Cola Cherry zero", ""),
        ("Page Puur vochtig toiletpapier", ""), ("Senseo Cappuccino koffiepads", ""), ("Campina Vanille yoghurt", ""), ("AH Jonge bladsla met rucola", ""),
        ("Jumbo's Dip met Feta 130 g", ""), ("Silvo Uienpoeder", ""), ("Iglo Spinazie à la crème", ""), ("Hak Spinazie 330 g", ""), ("Alesie Rijstolie 1L", ""),
        ("Ducros Knoflook", ""), ("Cesar 10+ Senior Kip & Rijst Hondenvoer", ""), ("Bananenchips", ""),
        // Vlees, vis en zuivel nooit door elkaar met plantaardig of vegetarisch.
        ("Pizza mozzarella salami", ""), ("Pizza margherita prosciutto", ""), ("Pizza mozzarella tonno", ""), ("Vivera Kipfilet reepjes", ""), ("Garden Gourmet Kipfiletreepjes", ""), ("Alpro Yoghurt naturel", ""),
    ] {
        assert_eq!(of(name), want, "{name}");
    }
}
