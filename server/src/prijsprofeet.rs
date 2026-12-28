//! Aanbiedingen en van-prijzen via de openbare REST-API van PrijsProfeet (gratis, met verplichte bronvermelding). F114/F117
//! Alleen ketennamen gaan naar buiten. Voorwaarden: https://www.prijsprofeet.nl/api-voorwaarden
use crate::domain::{catalog::*, *};
use crate::service::today;
use crate::sources::{self, pkey, CatItem};
use crate::{db, App, Res};
use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;
use uuid::Uuid;

pub const SOURCE: &str = "PrijsProfeet";
/// Een actieprijs zonder bekende gewone prijs. Hier gaat geen tweede korting overheen.
pub const DEAL_PRICE: &str = "PrijsProfeet (actieprijs)";
pub const CREDIT: &str = "Aanbiedingen via PrijsProfeet";
/// Eigen ketencode en die van PrijsProfeet. Picnic heeft er geen.
const KEYS: [(&str, &str); 12] = [
    ("ah", "albert_heijn"), ("jumbo", "jumbo"), ("lidl", "lidl"), ("aldi", "aldi"), ("dirk", "dirk"), ("hoogvliet", "hoogvliet"), ("plus", "plus"),
    ("dekamarkt", "dekamarkt"), ("vomar", "vomar"), ("nettorama", "nettorama"), ("poiesz", "poiesz"), ("spar", "spar"),
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Promo {
    pub product_id: String,
    pub base_product_id: String,
    pub name: String,
    pub brand: Option<String>,
    pub ean: Option<String>,
    pub price: f64,
    pub original_price: Option<f64>,
    pub multi_buy_quantity: Option<i64>,
    pub multi_buy_price: Option<f64>,
    pub quantity: Option<String>,
    pub unit: Option<String>,
    pub unit_price: Option<f64>,
    pub product_url: Option<String>,
    pub promotion_type: Option<String>,
    pub promotion_status: Option<String>,
    pub promotional_keywords: Vec<String>,
    pub valid_from: Option<String>,
    pub valid_until: Option<String>,
    pub valid_until_estimated: Option<bool>,
    pub online_only: Option<bool>,
    pub loyalty_price: Option<f64>,
    pub loyalty_benefit: Option<String>,
    pub card_required: Option<String>,
    pub max_per_customer: Option<i64>,
    pub deposit: Option<f64>,
    pub extracted_at: String,
}

/// Wat er na controle van een aanbieding overblijft.
#[derive(Debug, Clone)]
pub struct Deal {
    pub ext: String,
    pub base: String,
    pub name: String,
    pub brand: String,
    pub ean: Option<String>,
    pub size: String,
    /// Van-prijs; leeg als de keten die niet noemt.
    pub regular: Option<Cents>,
    /// Prijs van één stuk tijdens de actie; leeg als de actie pas vanaf meer stuks geldt.
    pub single: Option<Cents>,
    pub kinds: Vec<(OfferKind, bool)>,
    /// De actieprijs geldt alleen met klantenkaart.
    pub card: bool,
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub max_items: Option<i64>,
    pub deposit: Option<Cents>,
    pub at: DateTime<Utc>,
    pub active: bool,
}

fn cents(v: f64) -> Cents {
    (v * 100.0).round() as Cents
}

/// Eén leesbare maat die bij de prijs per eenheid past. "Alle zakken van 175 - 260 gram" is geen maat.
fn clean_size(p: &Promo) -> Option<String> {
    static BAD: OnceLock<Regex> = OnceLock::new();
    let q = p.quantity.as_deref()?.trim();
    let bad = BAD.get_or_init(|| Regex::new(r"(?i)\balle\b|\bof\b|vanaf|\bper\s+\d|\d\s*[-/]\s*\d|\bt/m\b|\bdiverse\b").unwrap());
    if bad.is_match(q) {
        return None;
    }
    let (size, unit) = parse_size(q, "").filter(|s| s.0 <= 1_000_000_000)?;
    match (p.unit_price, p.unit.as_deref()) {
        (Some(u), Some(k)) if u > 0.0 => {
            let ok_unit = matches!((unit, k), (Unit::G, "kg") | (Unit::Ml, "L") | (Unit::Piece, "stuk"));
            let per = size as f64 / if unit == Unit::Piece { 1e3 } else { 1e6 };
            let calc = p.price / per;
            (ok_unit && (calc - u).abs() <= (u * 0.05).max(0.011)).then(|| q.to_string())
        }
        // Zonder controleprijs alleen losse stuks.
        _ => (unit == Unit::Piece).then(|| q.to_string()),
    }
}

/// Het mechanisme uit het actielabel, mits het op het genoemde bedrag uitkomt; anders het genoemde bedrag zelf.
fn bundle(p: &Promo, regular: Option<Cents>, n: i64, total: Cents) -> OfferKind {
    static FREE: OnceLock<Regex> = OnceLock::new();
    let plain = OfferKind::NForPrice { n, cents: total };
    let Some(r) = regular else { return plain };
    let label = p.promotional_keywords.join(" ").to_lowercase();
    let named = if label.contains("2e halve prijs") || label.contains("tweede halve prijs") {
        Some(OfferKind::SecondHalf)
    } else {
        FREE.get_or_init(|| Regex::new(r"(\d+)\s*\+\s*(\d+)\s*gratis").unwrap()).captures(&label).and_then(|c| {
            let (a, b): (i64, i64) = (c[1].parse().ok()?, c[2].parse().ok()?);
            (a > 0 && b > 0 && a + b <= 50).then_some(OfferKind::BuyNPayM { n: a + b, m: a })
        })
    };
    named.filter(|k| (r * n - pricing::discount(k, None, &vec![r; n as usize]) - total).abs() <= 1).unwrap_or(plain)
}

/// Geeft None bij alles wat niet zeker genoeg is: liever een aanbieding missen dan een prijs verzinnen.
pub fn deal(chain: &str, p: &Promo) -> Option<Deal> {
    let day = |s: &Option<String>| s.as_deref().and_then(|s| s.get(..10)?.parse::<NaiveDate>().ok());
    let (from, to) = (day(&p.valid_from)?, day(&p.valid_until)?);
    let status = p.promotion_status.as_deref()?;
    if to < from || !matches!(status, "active" | "upcoming") || p.online_only == Some(true) || p.promotion_type.as_deref() == Some("starting") || p.price < 0.05 || p.name.trim().is_empty() {
        return None;
    }
    let at = NaiveDateTime::parse_from_str(p.extracted_at.trim_end_matches('Z'), "%Y-%m-%dT%H:%M:%S%.f").ok()?.and_utc();
    // Bedragen buiten elk redelijk bereik zijn een fout in de bron.
    if [Some(p.price), p.original_price, p.multi_buy_price, p.loyalty_price, p.deposit].into_iter().flatten().any(|v| !(0.0..=10_000.0).contains(&v)) || p.max_per_customer.is_some_and(|m| m > 1000) {
        return None;
    }
    // Een geschatte einddatum is geen zekerheid: dan telt alleen de dag waarop de bron de actie nog zag.
    let to = if p.valid_until_estimated == Some(true) { to.min(at.with_timezone(&chrono_tz::Europe::Amsterdam).date_naive()) } else { to };
    if to < from {
        return None;
    }
    let price = cents(p.price);
    let regular = p.original_price.map(cents).filter(|o| *o > 0 && *o >= price);
    let size = clean_size(p)?;
    let card = p.card_required.is_some();
    let (mut kinds, mut single, mut n) = (vec![], None, 1);
    if let Some(q) = p.multi_buy_quantity.filter(|q| *q > 1) {
        let total = cents(p.multi_buy_price?);
        if q > 50 || total <= 0 || regular.is_some_and(|r| total >= r * q) {
            return None;
        }
        n = q;
        kinds.push((bundle(p, regular, q, total), card));
    } else {
        single = Some(price);
        if regular.is_some_and(|r| r > price) {
            kinds.push((OfferKind::UnitPrice { cents: price }, card));
        }
    }
    // Een tegoed achteraf op de kaart is geen lagere kassaprijs.
    if let Some(l) = p.loyalty_price.map(cents).filter(|l| *l > 0 && *l < price && p.loyalty_benefit.as_deref() == Some("checkout_price")) {
        kinds.push((OfferKind::UnitPrice { cents: l }, true));
    }
    // De winkelcode uit de link, zodat dit hetzelfde product is als in de andere bron.
    let url = p.product_url.as_deref().unwrap_or("").trim_end_matches('/');
    let ext = match chain {
        "ah" => url.split("/product/").nth(1),
        "jumbo" | "plus" | "dirk" => url.rsplit('/').next(),
        _ => None,
    }
    .filter(|e| pkey(chain, e).is_some())
    .map_or_else(|| format!("pp:{}", p.base_product_id), String::from);
    Some(Deal {
        ext,
        base: p.base_product_id.clone(),
        name: p.name.trim().into(),
        brand: p.brand.clone().unwrap_or_default(),
        ean: p.ean.clone(),
        size,
        regular,
        single,
        kinds,
        card,
        from,
        to,
        max_items: p.max_per_customer.filter(|m| *m > 0).map(|m| m * n),
        deposit: p.deposit.map(cents).filter(|d| *d >= 0),
        at,
        active: status == "active",
    })
}

pub fn on(s: &Settings) -> bool {
    s.integrations.get("prijsprofeet") == Some(&true)
}

/// Verplicht zolang de gegevens in beeld kunnen zijn.
pub fn credit(s: &Settings) -> Option<Value> {
    on(s).then(|| json!({"text": CREDIT, "url": "https://www.prijsprofeet.nl"}))
}

/// Alle lopende en komende aanbiedingen van één keten, bladzijde voor bladzijde binnen de limiet.
async fn fetch(app: &App, chain: &str) -> Result<Vec<Value>, String> {
    let key = KEYS.iter().find(|k| k.0 == chain).ok_or("Deze keten zit niet in de bron")?.1;
    let pause = |ms: u64| tokio::time::sleep(std::time::Duration::from_millis(ms));
    let (mut out, mut seen, mut page, mut tries): (Vec<Value>, HashSet<String>, u64, u32) = (vec![], HashSet::new(), 1, 0);
    loop {
        // Geen omleidingen volgen: de sleutel en de vraag gaan alleen naar het ingestelde adres.
        static HTTP: OnceLock<reqwest::Client> = OnceLock::new();
        let http = HTTP.get_or_init(|| reqwest::Client::builder().connect_timeout(std::time::Duration::from_secs(10)).redirect(reqwest::redirect::Policy::none()).build().expect("http"));
        let mut q = http.get(format!("{}/api/v1/products/promotional/all", app.cfg.prijsprofeet_url.trim_end_matches('/')))
            .query(&[("retailer", key), ("page_size", "100"), ("page", &page.to_string())])
            .header("user-agent", "FoodManager/1.0").timeout(std::time::Duration::from_secs(40));
        if let Some(k) = &app.cfg.prijsprofeet_key {
            q = q.header("x-api-key", k);
        }
        let mut r = q.send().await.map_err(|e| e.without_url().to_string())?;
        let st = r.status().as_u16();
        if matches!(st, 429 | 502 | 503 | 504) && tries < 3 {
            tries += 1;
            let wait = r.headers().get("retry-after").and_then(|v| v.to_str().ok()?.parse::<u64>().ok()).unwrap_or(30).min(120);
            pause(wait * 1000).await;
            continue;
        }
        if st != 200 {
            return Err(format!("De bron gaf foutcode {st}"));
        }
        let mut body = vec![];
        while let Some(b) = r.chunk().await.map_err(|e| e.without_url().to_string())? {
            body.extend_from_slice(&b);
            if body.len() > 10_000_000 {
                return Err("Antwoord is te groot".into());
            }
        }
        // Een nulteken is geldige JSON, maar de database weigert het.
        let text = String::from_utf8(body).map_err(|_| "Antwoord is geen geldige tekst".to_string())?.replace("\\u0000", " ");
        let v: Value = serde_json::from_str(&text).map_err(|_| "Antwoord is geen geldige JSON".to_string())?;
        // Een onbekende keten geeft alles of niets terug: dan klopt de lijst niet meer.
        if !v["retailer_filter"].is_null() {
            return Err("De bron kent deze keten niet meer".into());
        }
        let (total, items) = (v["total"].as_u64().ok_or("Onverwacht antwoord")?, v["products"].as_array().ok_or("Onverwacht antwoord")?);
        if total == 0 {
            return Err("De bron gaf een lege lijst".into());
        }
        for i in items.iter().filter(|i| i["retailer"] == key) {
            if i["product_id"].as_str().is_some_and(|p| seen.insert(p.into())) {
                out.push(i.clone());
            }
        }
        if items.is_empty() || page * 100 >= total || page >= 100 {
            // Tijdens het bladeren kan er iets verschuiven, maar een halve lijst telt niet.
            return if (out.len() as u64) * 100 >= total * 95 { Ok(out) } else { Err(format!("Onvolledig: {} van {total}", out.len())) };
        }
        page += 1;
        pause(app.cfg.prijsprofeet_pause_ms).await;
    }
}

async fn store(app: &App, chain: &str, items: &[Value], now: DateTime<Utc>) -> Res<()> {
    let mut tx = app.db.begin().await?;
    sqlx::query("delete from promo_items where chain=$1").bind(chain).execute(&mut *tx).await?;
    sqlx::query("insert into promo_items (chain, ext_id, data) select $1, d->>'product_id', d from unnest($2::jsonb[]) as t(d)").bind(chain).bind(items).execute(&mut *tx).await?;
    sqlx::query("update promo_chains set fetched_at=$2, items=$3, error=null, due=false where chain=$1").bind(chain).bind(now).bind(items.len() as i32).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

/// Laatste ophaalmoment dat al geweest is: 6:30 en 18:30, na de nachtelijke verversing van de bron.
fn slot(now: DateTime<Utc>) -> DateTime<Utc> {
    let l = now.with_timezone(&chrono_tz::Europe::Amsterdam);
    let at = |d: NaiveDate, h| d.and_hms_opt(h, 30, 0).unwrap().and_local_timezone(chrono_tz::Europe::Amsterdam).earliest().unwrap().with_timezone(&Utc);
    let d = l.date_naive();
    [at(d, 18), at(d, 6)].into_iter().find(|t| *t <= now).unwrap_or_else(|| at(d.pred_opt().unwrap(), 18))
}

/// Wat een huishouden nu in beeld hoort te hebben. Wijkt dat af van de laatste keer toepassen, dan moet het opnieuw.
async fn stamp(app: &App, chains: &[String]) -> Res<String> {
    Ok(sqlx::query_scalar::<_, Option<String>>("select string_agg(concat_ws('|', chain, fetched_at, items, error), ';' order by chain) from promo_chains where chain = any($1)").bind(chains).fetch_one(&app.db).await?.unwrap_or_default())
}

/// Actieve ketens van een huishouden; leeg als de bron uit staat.
async fn wanted(app: &App, hh: Uuid) -> Res<Vec<String>> {
    if !on(&db::settings(&app.db, hh).await?.0) {
        return Ok(vec![]);
    }
    let c: std::collections::BTreeSet<String> = db::docs::<Store>(&app.db, hh, "winkel").await?.into_iter().filter(|s| s.active).map(|s| s.chain).collect();
    Ok(c.into_iter().collect())
}

/// Voorwaarden van de bron: een aanbieding staat hooguit 24 uur na ophalen in beeld. Een uur marge, omdat ophalen even duurt.
async fn purge(app: &App, now: DateTime<Utc>) -> Res<bool> {
    let n = sqlx::query("with o as (update promo_chains set items=0 where fetched_at < $1 and items > 0 returning chain) delete from promo_items where chain in (select chain from o)").bind(now - Duration::hours(23)).execute(&app.db).await?;
    Ok(n.rows_affected() > 0)
}

/// Past toe bij elk huishouden waar iets veranderde, ook als dat eerder mislukte. Eén huishouden houdt de rest niet op.
async fn apply_changed(app: &App, now: DateTime<Utc>) -> Res<()> {
    let mut failed = None;
    for (hh, last) in sqlx::query_as::<_, (Uuid, String)>("select id, coalesce((select stamp from promo_applied where household_id = id), '') from households").fetch_all(&app.db).await? {
        let r = async {
            if stamp(app, &wanted(app, hh).await?).await? != last {
                apply(app, hh, now).await?;
            }
            Ok(())
        };
        if let Err(e) = r.await {
            failed = Some(e);
        }
    }
    failed.map_or(Ok(()), Err)
}

/// Eén ronde: ruimt op wat te oud is en haalt op wat aan de beurt is.
pub async fn tick(app: &App, now: DateTime<Utc>) -> Res<()> {
    let start = std::time::Instant::now();
    let clock = || now + Duration::from_std(start.elapsed()).unwrap_or_default();
    purge(app, now).await?;
    apply_changed(app, now).await?;
    let mut chains: std::collections::BTreeSet<String> = Default::default();
    for hh in sqlx::query_scalar::<_, Uuid>("select id from households").fetch_all(&app.db).await? {
        chains.extend(wanted(app, hh).await?.into_iter().filter(|c| KEYS.iter().any(|k| k.0 == c)));
    }
    for chain in &chains {
        // Eén proces tegelijk pakt een keten; na een fout een half uur wachten.
        let mine: Option<String> = sqlx::query_scalar(
            "insert into promo_chains (chain, tried_at) values ($1,$2) on conflict (chain) do update set tried_at=$2
             where (promo_chains.fetched_at is null or promo_chains.fetched_at < $3 or promo_chains.due) and (promo_chains.tried_at is null or promo_chains.tried_at < $2 - interval '30 minutes') returning chain")
            .bind(chain).bind(now).bind(slot(now)).fetch_optional(&app.db).await?;
        if mine.is_none() {
            continue;
        }
        let r = match fetch(app, chain).await {
            Ok(items) => store(app, chain, &items, now).await.map_err(|e| format!("Opslaan mislukt: {}", e.message)),
            Err(e) => Err(e),
        };
        if let Err(e) = r {
            tracing::warn!("aanbiedingen {chain}: {e}");
            sqlx::query("update promo_chains set error=$2 where chain=$1").bind(chain).bind(&e).execute(&app.db).await?;
        }
        if purge(app, clock()).await? {
            apply_changed(app, clock()).await?;
        }
    }
    apply_changed(app, clock()).await
}

/// Nu ophalen in plaats van bij het volgende moment.
pub async fn refresh(app: &App) -> Res<()> {
    sqlx::query("update promo_chains set due=true, tried_at=null where tried_at < now() - interval '5 minutes'").execute(&app.db).await?;
    Ok(())
}

/// Zet de aanbiedingen over naar één huishouden. Eigen acties, etiketcontroles en nieuwere prijzen blijven staan.
pub async fn apply(app: &App, hh: Uuid, now: DateTime<Utc>) -> Res<()> {
    let (settings, _) = db::settings(&app.db, hh).await?;
    let chains = wanted(app, hh).await?;
    // Vóór het lezen vastleggen: komt er intussen iets nieuws, dan volgt nog een ronde.
    let mark = stamp(app, &chains).await?;
    let rows: Vec<(String, Value)> = sqlx::query_as("select chain, data from promo_items where chain = any($1) order by chain, ext_id").bind(&chains).fetch_all(&app.db).await?;
    let mut total: BTreeMap<String, usize> = BTreeMap::new();
    let mut deals: Vec<(String, Deal)> = vec![];
    for (c, v) in rows {
        *total.entry(c.clone()).or_default() += 1;
        if let Some(d) = serde_json::from_value(v).ok().and_then(|p| deal(&c, &p)).filter(|d| d.to >= today(&settings, now)) {
            deals.push((c, d));
        }
    }
    // Komende acties eerst: de lopende bepaalt daarna de prijs van nu.
    deals.sort_by(|a, b| (a.1.active, &a.0, &a.1.base).cmp(&(b.1.active, &b.0, &b.1.base)));
    let items: Vec<CatItem> = deals.iter().enumerate().map(|(i, (c, d))| CatItem { chain: c.clone(), ext: i.to_string(), name: d.name.clone(), size: d.size.clone(), cents: best_price(d) }).collect();
    let hits = tokio::task::spawn_blocking(move || sources::match_catalog(&items, 8)).await.map_err(|e| crate::ApiError::new(500, "bron", e.to_string()))?;
    let group: HashMap<usize, (String, Milli, Unit)> = hits.into_iter().rev().map(|h| (h.3.ext.parse().unwrap(), (h.0, h.1, h.2))).collect();

    let known = db::products(&app.db, hh).await?;
    let mut mine: HashMap<Uuid, Product> = known.iter().map(|p| (p.id, p.clone())).collect();
    let mut by_ext: HashMap<(String, String), Uuid> = HashMap::new();
    let mut by_ean: HashMap<(String, String, Milli), Uuid> = HashMap::new();
    for p in &known {
        if let Some(e) = &p.external_id {
            by_ext.insert((p.chain.clone(), pkey(&p.chain, e).unwrap_or_else(|| e.clone())), p.id);
        }
        if let Some(e) = &p.ean {
            by_ean.insert((p.chain.clone(), e.clone(), p.size), p.id);
        }
    }
    let c = catalog();
    let (mut offers, mut changed, mut used): (Vec<Value>, HashMap<Uuid, bool>, BTreeMap<String, usize>) = Default::default();
    let mut groups: BTreeMap<String, std::collections::BTreeSet<String>> = BTreeMap::new();
    for (i, (chain, d)) in deals.iter().enumerate() {
        let Some((size, unit)) = parse_size(&d.size, "") else { continue };
        let k = pkey(chain, &d.ext).unwrap_or_else(|| d.ext.clone());
        // Een barcode kan ook op een los blikje en een sixpack staan; daarom telt de maat mee.
        let old = by_ext.get(&(chain.clone(), k.clone())).or_else(|| by_ean.get(&(chain.clone(), d.ean.clone()?, size))).copied();
        let mut p = match (old, group.get(&i)) {
            (Some(id), _) => mine[&id].clone(),
            (None, Some((g, size, unit))) => {
                let ing = &c.ingredients[g];
                Product { id: Uuid::new_v4(), chain: chain.clone(), external_id: Some(d.ext.clone()), group: g.clone(), name: d.name.clone(), brand: d.brand.clone(), ean: d.ean.clone(), size: *size, unit: *unit, department: ing.department.clone(), category: ing.category.clone(), channel: "winkel".into(), ..Default::default() }
            }
            _ => continue,
        };
        if old.is_some() && (p.size, p.unit) != (size, unit) {
            continue;
        }
        let ours = p.price_source.starts_with(SOURCE);
        let newer = p.price_cents.is_none() || ours || p.price_at.is_none_or(|t| t < d.at);
        // Is er een gewone prijs uit een andere bron, dan is de actieprijs daar een korting op.
        let base = p.price_cents.filter(|_| !ours && p.valid_until.is_none() && p.price_at.is_some_and(|t| (now - t).num_days() <= settings.max_price_age_days));
        let mut kinds = d.kinds.clone();
        match (d.regular, d.single) {
            (Some(r), _) if newer => set(&mut p, r, d.at, None, SOURCE),
            (Some(_), _) => {}
            (None, Some(s)) => match base {
                Some(b) if b > s => kinds.push((OfferKind::UnitPrice { cents: s }, d.card)),
                Some(_) => {}
                None if newer && !d.card => set(&mut p, s, d.at, Some((d.from, d.to)), DEAL_PRICE),
                // Een nieuwere eigen prijs blijft staan, en een kaartprijs is geen prijs voor iedereen.
                None => continue,
            },
            // Alleen een bedrag voor meer stuks: zonder gewone prijs valt er niets te rekenen.
            (None, None) if base.is_none() => continue,
            (None, None) => {}
        }
        if let Some(x) = d.deposit {
            p.deposit_cents = x;
        }
        for (n, (kind, card)) in kinds.into_iter().enumerate() {
            let id = sources::source_id(&format!("{SOURCE}:{hh}:{chain}:{}:{}:{n}", d.base, d.from));
            let o = Offer { id, chain: chain.clone(), store_id: None, product_ids: vec![p.id], kind, valid_from: d.from, valid_to: d.to, needs_card: card, max_items: d.max_items, private_to: None, confirmed: true };
            let mut v = serde_json::to_value(o)?;
            v["source"] = json!(SOURCE);
            v["name"] = json!(p.name);
            offers.push(v);
        }
        *used.entry(chain.clone()).or_default() += 1;
        groups.entry(chain.clone()).or_default().insert(p.group.clone());
        by_ext.insert((chain.clone(), k), p.id);
        changed.insert(p.id, d.regular.is_some());
        mine.insert(p.id, p);
    }
    offers.sort_by_key(|v| v["id"].to_string());
    offers.dedup_by_key(|v| v["id"].to_string());

    let mut tx = app.db.begin().await?;
    // Wat deze ronde niet terugkomt, is niet meer bevestigd en telt als schatting.
    sqlx::query("update products set estimated=true where household_id=$1 and starts_with(price_source, $2)").bind(hh).bind(SOURCE).execute(&mut *tx).await?;
    if !on(&settings) {
        // Uit is uit: ook de prijzen uit deze bron verdwijnen.
        sqlx::query("delete from prices where household_id=$1 and starts_with(source, $2)").bind(hh).bind(SOURCE).execute(&mut *tx).await?;
        sqlx::query("update products set price_cents=null, price_at=null, price_source='', data = data || '{\"valid_from\":null,\"valid_until\":null}' where household_id=$1 and starts_with(price_source, $2)").bind(hh).bind(SOURCE).execute(&mut *tx).await?;
    }
    for (id, regular) in &changed {
        let p = &mine[id];
        if p.price_source.starts_with(SOURCE) {
            db::save_product(&mut tx, hh, p, *regular).await?;
        }
    }
    sqlx::query("delete from docs where household_id=$1 and kind='actie' and data->>'source'=$2").bind(hh).bind(SOURCE).execute(&mut *tx).await?;
    sqlx::query("insert into docs (household_id, kind, id, data) select $1, 'actie', (d->>'id')::uuid, d from unnest($2::jsonb[]) as t(d) on conflict do nothing").bind(hh).bind(&offers).execute(&mut *tx).await?;
    sqlx::query("insert into promo_applied values ($1,$2) on conflict (household_id) do update set stamp=excluded.stamp").bind(hh).bind(&mark).execute(&mut *tx).await?;
    db::changed(&mut *tx, hh, "prijzen", "prijsprofeet").await?;
    tx.commit().await?;

    if on(&settings) {
        let st: Vec<(String, Option<DateTime<Utc>>, Option<String>)> = sqlx::query_as("select chain, fetched_at, error from promo_chains where chain = any($1) order by chain").bind(&chains).fetch_all(&app.db).await?;
        let of = c.ingredients.len();
        let per: serde_json::Map<String, Value> = st.iter().map(|(c, at, _)| (c.clone(), json!({"found": groups.get(c).map_or(0, |g| g.len()), "of": of, "offers": total.get(c).unwrap_or(&0), "used": used.get(c).unwrap_or(&0), "observed_at": at}))).collect();
        let missing: Vec<&str> = chains.iter().filter(|c| !KEYS.iter().any(|k| k.0 == **c)).map(|c| c.as_str()).collect();
        let mut note = "Aanbiedingen met geldigheidsdagen en de normale prijs van die producten. Alleen wat in de actie is, niet het hele assortiment.".to_string();
        if !missing.is_empty() {
            note += &format!(" Niet beschikbaar voor {}.", missing.join(", "));
        }
        let cov = json!({"products": changed.len(), "offers": offers.len(), "observed_at": st.iter().filter_map(|s| s.1).min(), "note": note, "per_chain": per});
        let errors: Vec<String> = st.iter().filter_map(|(c, _, e)| Some(format!("{c}: {}.", e.as_ref()?))).collect();
        if errors.len() < st.len() || st.is_empty() {
            sources::status(app, hh, SOURCE, Ok(cov)).await?;
        }
        if !errors.is_empty() {
            sources::status(app, hh, SOURCE, Err(errors.join(" "))).await?;
        }
    }
    // Wat hier wegviel, kan in de andere bron nog een goede prijs hebben.
    if settings.integrations.get("checkjebon") == Some(&true) {
        return sources::apply_checkjebon(app, hh, now).await.map(|_| ());
    }
    crate::jobs::after_prices(app, hh, now).await
}

fn set(p: &mut Product, c: Cents, at: DateTime<Utc>, period: Option<(NaiveDate, NaiveDate)>, source: &str) {
    p.price_cents = Some(c);
    p.price_at = Some(at);
    p.price_source = source.into();
    p.valid_from = period.map(|x| x.0);
    p.valid_until = period.map(|x| x.1);
    p.estimated = false;
}

/// Laagste stuksprijs die met de actie haalbaar is, om de voordeligste te kiezen.
fn best_price(d: &Deal) -> Cents {
    let r = d.regular.unwrap_or(0);
    d.kinds.iter().map(|(k, _)| match k {
        OfferKind::UnitPrice { cents } => *cents,
        OfferKind::NForPrice { n, cents } => cents / n,
        OfferKind::BuyNPayM { n, m } => r * m / n,
        OfferKind::SecondHalf => r * 3 / 4,
        OfferKind::PercentOff { pct } => r * (100 - pct) / 100,
    }).chain(d.single).min().unwrap_or(r)
}
