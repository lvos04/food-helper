//! Prijsbronnen: CSV-import en Checkjebon. Een mislukte import laat de vorige prijsversie staan. F114/F117
use crate::domain::{catalog::*, text, *};
use crate::{db, invalid, ApiError, App, Res};
use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use uuid::Uuid;

pub const CHAINS: [(&str, &str); 13] = [
    ("ah", "Albert Heijn"), ("jumbo", "Jumbo"), ("lidl", "Lidl"), ("aldi", "Aldi"), ("dirk", "Dirk"), ("hoogvliet", "Hoogvliet"),
    ("plus", "PLUS"), ("picnic", "Picnic"), ("dekamarkt", "DekaMarkt"), ("vomar", "Vomar"), ("nettorama", "Nettorama"),
    ("poiesz", "Poiesz"), ("spar", "SPAR"),
];

/// Artikelcode van de keten uit een code of link, gelijk in alle bronnen. Alleen waar dat met echte gegevens is nagegaan.
pub fn pkey(chain: &str, ext: &str) -> Option<String> {
    let last = ext.trim_end_matches('/').rsplit('/').next()?;
    let k = match chain {
        "ah" => ext.split('/').find(|s| s.len() > 2 && s.starts_with("wi") && s[2..].bytes().all(|b| b.is_ascii_digit()))?,
        "jumbo" => last.rsplit('-').next().filter(|k| k.len() > 4 && k.as_bytes()[0].is_ascii_digit() && k.bytes().all(|b| b.is_ascii_alphanumeric()))?,
        "plus" => last.rsplit('-').next().filter(|k| k.len() > 3 && k.bytes().all(|b| b.is_ascii_digit()))?,
        "dirk" => Some(last).filter(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()))?,
        _ => return None,
    };
    Some(k.to_lowercase())
}

pub fn source_id(name: &str) -> Uuid {
    use sha2::{Digest, Sha256};
    Uuid::from_slice(&Sha256::digest(name.as_bytes())[..16]).unwrap()
}

/// Status per bron; de laatste succesvolle update blijft staan na een fout.
pub async fn status(app: &App, hh: Uuid, name: &str, ok: Result<Value, String>) -> Res<()> {
    let id = source_id(name);
    let mut c = app.db.acquire().await?;
    let mut d: Value = db::get_doc(&mut *c, hh, "bron", id).await.unwrap_or_else(|_| json!({"name": name}));
    d["last_attempt"] = json!(Utc::now());
    match ok {
        Ok(v) => {
            d["last_success"] = json!(Utc::now());
            d["error"] = Value::Null;
            d["coverage"] = v;
        }
        Err(e) => d["error"] = json!(e),
    }
    db::put_doc(&mut c, hh, "bron", id, &d, None).await?;
    Ok(())
}

fn parse_when(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s).map(|d| d.with_timezone(&Utc)).ok().or_else(|| s.parse::<NaiveDate>().ok().map(|d| d.and_hms_opt(12, 0, 0).unwrap().and_utc()))
}

pub struct CsvResult {
    pub rows: Vec<Product>,
    pub warnings: Vec<String>,
}

/// Eerst alles controleren in tijdelijk geheugen, dan pas publiceren.
pub fn parse_csv(csv_text: &str, known: &[Product], ings: &text::Ings, chains: &[String], now: DateTime<Utc>) -> Result<CsvResult, Vec<String>> {
    let sep = if csv_text.lines().next().unwrap_or("").matches(';').count() > 3 { b';' } else { b',' };
    let mut r = csv::ReaderBuilder::new().delimiter(sep).trim(csv::Trim::All).flexible(false).from_reader(csv_text.trim_start_matches('\u{feff}').as_bytes());
    let head = r.headers().map_err(|e| vec![e.to_string()])?.clone();
    let need = ["store_id", "channel", "sku", "name", "amount", "unit", "cents", "valid_from", "valid_until", "source", "observed_at"];
    let gone: Vec<_> = need.iter().filter(|n| !head.iter().any(|h| h == **n)).map(|n| format!("Kolom '{n}' ontbreekt.")).collect();
    if !gone.is_empty() {
        return Err(gone);
    }
    let by_key: HashMap<(&str, &str), &Product> = known.iter().filter_map(|p| Some(((p.chain.as_str(), p.external_id.as_deref()?), p))).collect();
    let (mut rows, mut err, mut warnings) = (vec![], vec![], vec![]);
    let mut seen = std::collections::HashSet::new();
    for (i, rec) in r.records().enumerate() {
        let n = i + 2;
        let rec = match rec {
            Ok(r) => r,
            Err(e) => {
                err.push(format!("Regel {n}: {e}"));
                continue;
            }
        };
        let g = |k: &str| head.iter().position(|h| h == k).and_then(|i| rec.get(i)).unwrap_or("");
        let mut bad = |m: String| err.push(format!("Regel {n}: {m}"));
        let chain = g("store_id").to_lowercase();
        if !chains.contains(&chain) {
            bad(format!("winkel '{chain}' is niet ingesteld"));
            continue;
        }
        if g("sku").is_empty() || g("name").is_empty() {
            bad("sku en naam zijn verplicht".into());
            continue;
        }
        if !seen.insert((chain.clone(), g("sku").to_string())) {
            bad(format!("sku '{}' staat er twee keer in", g("sku")));
        }
        let cents = match g("cents").parse::<i64>() {
            Ok(c) if c >= 0 => c,
            Ok(_) => {
                bad("negatieve prijs".into());
                continue;
            }
            Err(_) => {
                bad(format!("prijs '{}' is geen heel aantal centen", g("cents")));
                continue;
            }
        };
        // Alleen de omrekening kg→g en l→ml is toegestaan.
        let (f, unit) = match g("unit").to_lowercase().as_str() {
            "kg" => (1000.0, Some(Unit::G)),
            "l" | "liter" => (1000.0, Some(Unit::Ml)),
            u => (1.0, Unit::parse(u)),
        };
        let Some(unit) = unit else {
            bad(format!("onbekende eenheid '{}'", g("unit")));
            continue;
        };
        let size = match g("amount").replace(',', ".").parse::<f64>() {
            Ok(a) if a > 0.0 && a < 1e6 => (a * f * 1000.0).round() as i64,
            _ => {
                bad(format!("hoeveelheid '{}' klopt niet", g("amount")));
                continue;
            }
        };
        let date = |s: &str| if s.is_empty() { Ok(None) } else { s.parse::<NaiveDate>().map(Some).map_err(|_| format!("datum '{s}' is ongeldig")) };
        let (from, to) = match (date(g("valid_from")), date(g("valid_until"))) {
            (Ok(a), Ok(b)) => (a, b),
            (a, b) => {
                bad(a.err().or(b.err()).unwrap());
                continue;
            }
        };
        if matches!((from, to), (Some(a), Some(b)) if a > b) {
            bad("einddatum ligt voor begindatum".into());
            continue;
        }
        let Some(at) = parse_when(g("observed_at")) else {
            bad(format!("observed_at '{}' is ongeldig", g("observed_at")));
            continue;
        };
        if at > now + chrono::Duration::hours(24) {
            bad("observed_at ligt in de toekomst".into());
            continue;
        }
        let old = by_key.get(&(chain.as_str(), g("sku"))).copied();
        if let Some(o) = old {
            if o.size > 0 && (o.unit != unit || size > o.size * 2 || size * 2 < o.size) {
                warnings.push(format!("Regel {n}: inhoud van {} wijkt sterk af ({} was {}).", g("name"), fmt_qty(size, unit), fmt_qty(o.size, o.unit)));
            }
        }
        let group = Some(g("group").to_string()).filter(|x| !x.is_empty()).or(old.map(|o| o.group.clone())).or_else(|| text::find_group(g("name"), ings)).unwrap_or_else(|| format!("eigen:{}", g("name").to_lowercase()));
        if group.starts_with("eigen:") && g("group").is_empty() {
            warnings.push(format!("Regel {n}: '{}' is niet aan een bekend ingrediënt gekoppeld.", g("name")));
        }
        let mut p = old.cloned().unwrap_or_else(|| Product { id: Uuid::new_v4(), ..Default::default() });
        let allergens = match g("allergens") {
            "" => p.allergens.clone(),
            "geen" => Some(vec![]),
            s => {
                let v: Vec<String> = s.split([';', '+', '|']).map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()).collect();
                if let Some(x) = v.iter().find(|x| !ALLERGENS.contains(&x.as_str())) {
                    bad(format!("onbekend allergeen '{x}'"));
                    continue;
                }
                Some(v)
            }
        };
        let ing = ings.get(&group);
        p.chain = chain;
        p.external_id = Some(g("sku").into());
        p.name = g("name").into();
        p.size = size;
        p.unit = unit;
        p.price_cents = Some(cents);
        p.price_at = Some(at);
        p.price_source = g("source").into();
        p.valid_from = from;
        p.valid_until = to;
        p.channel = g("channel").into();
        // Een bezorgprijs is geen kassaprijs en telt daarom als geschat.
        p.estimated = p.channel == "bezorging";
        p.allergens = allergens;
        if !g("ean").is_empty() {
            p.ean = Some(g("ean").into());
        }
        if !g("brand").is_empty() {
            p.brand = g("brand").into();
        }
        if !g("flavour").is_empty() {
            p.flavour = g("flavour").into();
        }
        if !g("deposit_cents").is_empty() {
            match g("deposit_cents").parse::<i64>() {
                Ok(c) if c >= 0 => p.deposit_cents = c,
                _ => {
                    bad("statiegeld klopt niet".into());
                    continue;
                }
            }
        }
        p.department = ing.map(|i| i.department.clone()).unwrap_or(p.department);
        p.category = ing.map(|i| i.category.clone()).unwrap_or(p.category);
        p.group = group;
        rows.push(p);
    }
    if rows.is_empty() && err.is_empty() {
        err.push("Het bestand bevat geen prijzen.".into());
    }
    if err.is_empty() { Ok(CsvResult { rows, warnings }) } else { Err(err) }
}

pub async fn import_csv(app: &App, hh: Uuid, csv_text: &str, now: DateTime<Utc>) -> Res<Value> {
    let w = db::world(&app.db, hh, now, now.date_naive()).await?;
    let mut chains: Vec<String> = CHAINS.iter().map(|c| c.0.to_string()).collect();
    chains.extend(w.stores.iter().map(|s| s.chain.clone()));
    match parse_csv(csv_text, &w.products, &w.ings, &chains, now) {
        Err(e) => {
            status(app, hh, "CSV-import", Err(format!("Import geweigerd, vorige prijzen blijven gelden: {}", e.first().cloned().unwrap_or_default()))).await?;
            Err(invalid("csv", "Import geweigerd. De vorige prijzen blijven gelden.").with(json!({"veld": "csv", "fouten": e.into_iter().take(50).collect::<Vec<_>>()})))
        }
        Ok(r) => {
            let mut tx = app.db.begin().await?;
            for p in &r.rows {
                db::save_product(&mut tx, hh, p, true).await?;
            }
            db::changed(&mut *tx, hh, "prijzen", "csv").await?;
            tx.commit().await?;
            let mut per: BTreeMap<&str, usize> = BTreeMap::new();
            r.rows.iter().for_each(|p| *per.entry(&p.chain).or_default() += 1);
            let v = json!({"products": r.rows.len(), "per_chain": per});
            status(app, hh, "CSV-import", Ok(v.clone())).await?;
            crate::jobs::after_prices(app, hh, now).await?;
            Ok(json!({"imported": r.rows.len(), "per_chain": per, "warnings": r.warnings}))
        }
    }
}

const CHECKJEBON: &str = "Checkjebon (webprijs)";

#[derive(Debug, Clone)]
pub struct CatItem {
    pub chain: String,
    pub ext: String,
    pub name: String,
    pub size: String,
    pub cents: i64,
}

pub fn parse_checkjebon(v: &Value) -> Vec<CatItem> {
    let mut out = vec![];
    for c in v.as_array().into_iter().flatten() {
        let chain = c["n"].as_str().unwrap_or("").to_lowercase();
        for d in c["d"].as_array().into_iter().flatten() {
            let (Some(name), Some(p)) = (d["n"].as_str(), d["p"].as_f64()) else { continue };
            let cents = (p * 100.0).round() as i64;
            if chain.is_empty() || cents <= 0 || name.is_empty() {
                continue;
            }
            let ext = d["l"].as_str().filter(|s| !s.is_empty()).unwrap_or(name).to_string();
            out.push(CatItem { chain: chain.clone(), ext, name: name.into(), size: d["s"].as_str().unwrap_or("").into(), cents });
        }
    }
    out
}

fn chain_hashes(items: &[CatItem]) -> BTreeMap<String, String> {
    use sha2::{Digest, Sha256};
    let mut m: BTreeMap<String, Vec<(&str, i64)>> = BTreeMap::new();
    items.iter().for_each(|i| m.entry(i.chain.clone()).or_default().push((&i.ext, i.cents)));
    m.into_iter().map(|(c, mut v)| {
        v.sort_unstable();
        let mut h = Sha256::new();
        v.iter().for_each(|(e, p)| h.update(format!("{e}\0{p}\n")));
        (c, format!("{:x}", h.finalize()))
    }).collect()
}

/// (datum, versie) van de laatste wijzigingen van het bestand, nieuwste eerst.
fn parse_atom(t: &str) -> Vec<(DateTime<Utc>, String)> {
    t.split("<entry>").skip(1).filter_map(|e| {
        let sha: String = e.split("Commit/").nth(1)?.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
        Some((parse_when(e.split("<updated>").nth(1)?.split('<').next()?.trim())?, sha)).filter(|x| x.1.len() == 40)
    }).collect()
}

/// Haalt de openbare dataset op. Geeft (aantal, peildatum) terug.
/// Het bestand ververst dagelijks, maar de prijzen van sommige ketens staan daarin stil. De peildatum is daarom per keten
/// de dag waarop haar prijzen echt veranderden. Bij de eerste keer dient een versie van minstens een week eerder als vergelijking.
pub async fn fetch_checkjebon(app: &App) -> Result<(usize, Option<DateTime<Utc>>), String> {
    let get = |u: String| async move { app.http.get(u).timeout(std::time::Duration::from_secs(120)).send().await.and_then(|r| r.error_for_status()).map_err(|e| e.without_url().to_string()) };
    let v: Value = get(app.cfg.checkjebon_url.clone()).await?.json().await.map_err(|_| "Antwoord is geen geldige JSON".to_string())?;
    let items = parse_checkjebon(&v);
    if items.len() < 100 {
        return Err(format!("Verdacht klein bestand ({} artikelen); niet overgenomen", items.len()));
    }
    // De dataset noemt zelf geen peildatum. Zonder datum van de laatste wijziging geldt de prijs als verouderd.
    let log = match get(app.cfg.checkjebon_atom_url.clone()).await {
        Ok(r) => r.text().await.map(|t| parse_atom(&t)).unwrap_or_default(),
        Err(_) => vec![],
    };
    let at = log.first().map(|x| x.0);
    let now_hash = chain_hashes(&items);
    let known: BTreeMap<String, (String, Option<DateTime<Utc>>)> = sqlx::query_as::<_, (String, String, Option<DateTime<Utc>>)>("select * from catalog_chains").fetch_all(&app.db).await.map_err(|e| e.to_string())?.into_iter().map(|r| (r.0, (r.1, r.2))).collect();
    let mut then: Option<BTreeMap<String, String>> = None;
    if now_hash.keys().any(|c| !known.contains_key(c)) {
        if let Some((_, sha)) = at.and_then(|a| log.iter().find(|x| (a - x.0).num_days() >= 7)).filter(|_| app.cfg.checkjebon_url.contains("/main/")) {
            if let Ok(r) = get(app.cfg.checkjebon_url.replace("/main/", &format!("/{sha}/"))).await {
                then = r.json::<Value>().await.ok().map(|v| chain_hashes(&parse_checkjebon(&v)));
            }
        }
    }
    let mut dates: BTreeMap<String, DateTime<Utc>> = BTreeMap::new();
    for (c, h) in &now_hash {
        let d = match (known.get(c), &then) {
            (Some((old, d)), _) => if old == h { *d } else { at },
            // Al minstens een week gelijk: hoe oud de prijs is, weet niemand. Dan telt hij niet als actueel.
            (None, Some(old)) => at.filter(|_| old.get(c).is_some_and(|o| o != h)),
            _ => None,
        };
        if let Some(d) = d {
            dates.insert(c.clone(), d);
        }
        sqlx::query("insert into catalog_chains values ($1,$2,$3) on conflict (chain) do update set hash=excluded.hash, changed_at=excluded.changed_at").bind(c).bind(h).bind(d).execute(&app.db).await.map_err(|e| e.to_string())?;
    }
    store_catalog(app, &items, &dates).await.map_err(|e| e.message)?;
    Ok((items.len(), at))
}

pub async fn store_catalog(app: &App, items: &[CatItem], dates: &BTreeMap<String, DateTime<Utc>>) -> Res<()> {
    let mut tx = app.db.begin().await?;
    sqlx::query("delete from catalog_items").execute(&mut *tx).await?;
    for c in items.chunks(5000) {
        sqlx::query("insert into catalog_items (chain, ext_id, name, size, cents, observed_at) select * from unnest($1::text[],$2::text[],$3::text[],$4::text[],$5::bigint[],$6::timestamptz[]) on conflict do nothing")
            .bind(c.iter().map(|i| i.chain.clone()).collect::<Vec<_>>())
            .bind(c.iter().map(|i| i.ext.clone()).collect::<Vec<_>>())
            .bind(c.iter().map(|i| i.name.clone()).collect::<Vec<_>>())
            .bind(c.iter().map(|i| i.size.clone()).collect::<Vec<_>>())
            .bind(c.iter().map(|i| i.cents).collect::<Vec<_>>())
            .bind(c.iter().map(|i| dates.get(&i.chain).copied()).collect::<Vec<_>>())
            .execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// De voordeligste passende verpakkingen per ingrediënt.
pub fn match_catalog(items: &[CatItem], most: usize) -> Vec<(String, Milli, Unit, CatItem)> {
    let c = catalog();
    let mut out = vec![];
    let mut chains: BTreeMap<&str, Vec<&CatItem>> = BTreeMap::new();
    items.iter().for_each(|i| chains.entry(&i.chain).or_default().push(i));
    for list in chains.values() {
        let list: Vec<(Plain, &CatItem)> = list.iter().map(|i| (plain(&i.name), *i)).collect();
        for (slug, m) in &c.matchers {
            let ing = &c.ingredients[slug];
            let mut hits: Vec<(f64, Milli, Unit, &CatItem)> = list
                .iter()
                .filter(|(n, _)| m.hit(n))
                .filter_map(|(_, i)| {
                    let (q, u) = parse_size(&i.size, &i.name).or((ing.unit == Unit::Piece).then_some((1000, Unit::Piece)))?;
                    let base = to_base(q, u, ing)?;
                    (base > 0 && base >= m.min).then(|| (i.cents as f64 / base as f64, q, u, *i))
                })
                .collect();
            hits.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.3.ext.cmp(&b.3.ext)));
            out.extend(hits.into_iter().take(most).map(|h| (slug.clone(), h.1, h.2, h.3.clone())));
        }
    }
    out
}

pub async fn load_catalog(app: &App, chains: &[String]) -> Res<(Vec<CatItem>, BTreeMap<String, DateTime<Utc>>)> {
    let rows = sqlx::query_as::<_, (String, String, String, String, i64, Option<DateTime<Utc>>)>("select * from catalog_items where chain = any($1)").bind(chains).fetch_all(&app.db).await?;
    let at = rows.iter().filter_map(|r| Some((r.0.clone(), r.5?))).collect();
    Ok((rows.into_iter().map(|r| CatItem { chain: r.0, ext: r.1, name: r.2, size: r.3, cents: r.4 }).collect(), at))
}

/// Zet de passende artikelen over naar één huishouden. Eigen etiketcontroles en nieuwere eigen prijzen blijven staan.
pub async fn apply_checkjebon(app: &App, hh: Uuid, now: DateTime<Utc>) -> Res<Value> {
    let stores: Vec<Store> = db::docs(&app.db, hh, "winkel").await?;
    let mut chains: Vec<String> = stores.iter().filter(|s| s.active).map(|s| s.chain.clone()).collect();
    chains.sort();
    chains.dedup();
    let (items, dates) = load_catalog(app, &chains).await?;
    let max_age = db::settings(&app.db, hh).await?.0.max_price_age_days;
    let (hits, items) = tokio::task::spawn_blocking(move || (match_catalog(&items, 4), items)).await.map_err(|e| ApiError::new(500, "bron", e.to_string()))?;
    let key = |chain: &str, ext: &str| (chain.to_string(), pkey(chain, ext).unwrap_or_else(|| ext.to_string()));
    let known = db::products(&app.db, hh).await?;
    let known: Vec<Product> = known.into_iter().filter(|p| chains.contains(&p.chain)).collect();
    let mut kept: Vec<Product> = known.iter().filter(|p| p.price_source == CHECKJEBON).cloned().collect();
    let old: HashMap<(String, String), Product> = known.into_iter().filter_map(|p| Some((key(&p.chain, p.external_id.as_deref()?), p))).collect();
    let c = catalog();
    let mut per: BTreeMap<String, std::collections::BTreeSet<String>> = chains.iter().map(|c| (c.clone(), Default::default())).collect();
    let mut tx = app.db.begin().await?;
    // Producten van eerder die nu niet bij de voordeligste horen: wel de prijs bijwerken, maar niet meer bij een verkeerde soort laten staan.
    let now_at: HashMap<(String, String), &CatItem> = items.iter().map(|i| (key(&i.chain, &i.ext), i)).collect();
    let hit: std::collections::HashSet<(String, String)> = hits.iter().map(|h| key(&h.3.chain, &h.3.ext)).collect();
    for p in kept.iter_mut() {
        let k = key(&p.chain, p.external_id.as_deref().unwrap_or(""));
        if hit.contains(&k) {
            continue;
        }
        match now_at.get(&k) {
            Some(i) => (p.price_cents, p.price_at) = (Some(i.cents), dates.get(&p.chain).copied()),
            None => p.estimated = true,
        }
        let n = plain(&p.name);
        if p.allergens.is_none() && c.matchers.iter().any(|(g, m)| *g == p.group && !m.hit(&n)) {
            p.group = String::new();
        }
        db::save_product(&mut tx, hh, p, true).await?;
    }
    for (slug, size, unit, i) in &hits {
        per.entry(i.chain.clone()).or_default().insert(slug.clone());
        let ing = &c.ingredients[slug];
        let mut p = old.get(&key(&i.chain, &i.ext)).cloned().unwrap_or_else(|| Product { id: Uuid::new_v4(), ..Default::default() });
        let at = dates.get(&i.chain).copied();
        // Elke nieuwere prijs uit een andere bron wint: eigen invoer, bon, CSV of een aanbieding.
        // Een aanbieding die voorbij is, wint niet van een prijs die nog actueel is.
        let over = p.estimated && p.price_source.starts_with(crate::prijsprofeet::SOURCE) && at.is_some_and(|a| (now - a).num_days() <= max_age);
        if !over && p.price_cents.is_some() && p.price_source != CHECKJEBON && p.price_at.is_some() && (at.is_none() || p.price_at > at) {
            continue;
        }
        p.chain = i.chain.clone();
        p.external_id = p.external_id.or(Some(i.ext.clone()));
        p.group = slug.clone();
        p.name = i.name.clone();
        p.size = *size;
        p.unit = *unit;
        p.department = ing.department.clone();
        p.category = ing.category.clone();
        p.price_cents = Some(i.cents);
        p.price_at = at;
        p.price_source = CHECKJEBON.into();
        (p.valid_from, p.valid_until) = (None, None);
        p.channel = "winkel".into();
        p.estimated = false;
        db::save_product(&mut tx, hh, &p, true).await?;
    }
    db::changed(&mut *tx, hh, "prijzen", "checkjebon").await?;
    tx.commit().await?;
    let total = c.ingredients.len();
    let cov = json!({"products": hits.len(), "observed_at": dates.values().max(), "note": "Openbare webprijzen, zonder acties en allergenen. Filiaalprijzen kunnen afwijken. De datum per winkel is de laatste dag waarop haar prijzen echt veranderden.",
        "per_chain": per.iter().map(|(k, v)| (k.clone(), json!({"found": v.len(), "of": total, "observed_at": dates.get(k)}))).collect::<serde_json::Map<_, _>>()});
    status(app, hh, "Checkjebon", Ok(cov.clone())).await?;
    crate::jobs::after_prices(app, hh, now).await?;
    Ok(cov)
}
