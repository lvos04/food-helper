//! Planning, winkelronde en aankoop.
use crate::db::{self, changed};
use crate::domain::{planner::*, pricing, *};
use crate::{invalid, not_found, ApiError, App, Res};
use chrono::{DateTime, Datelike, Days, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, Row};
use uuid::Uuid;

pub fn tz(s: &Settings) -> chrono_tz::Tz {
    s.timezone.parse().unwrap_or(chrono_tz::Europe::Amsterdam)
}
pub fn today(s: &Settings, now: DateTime<Utc>) -> NaiveDate {
    now.with_timezone(&tz(s)).date_naive()
}
/// Eerstvolgende aankoopdag, vandaag inbegrepen.
pub fn next_shop(s: &Settings, from: NaiveDate) -> NaiveDate {
    let d = (s.shop_weekday as i64 - from.weekday().num_days_from_monday() as i64).rem_euclid(7);
    from + Days::new(d as u64)
}
/// Als `next_shop`, maar een al afgeronde aankoopdag telt niet meer mee.
pub async fn coming_shop(db: impl sqlx::PgExecutor<'_>, hh: Uuid, s: &Settings, day: NaiveDate) -> Res<NaiveDate> {
    let d = next_shop(s, day);
    let done: bool = sqlx::query_scalar("select exists(select 1 from trips where household_id=$1 and shop_date=$2 and status='afgerond')").bind(hh).bind(d).fetch_one(db).await?;
    Ok(if done { d + Days::new(7) } else { d })
}
/// Het moment waarop voor deze aankoopdag gepland wordt.
pub fn plan_moment(s: &Settings, shop: NaiveDate) -> DateTime<Utc> {
    let back = (shop.weekday().num_days_from_monday() as i64 - s.plan_weekday as i64).rem_euclid(7);
    let day = shop - Days::new(back as u64);
    let t = chrono::NaiveTime::parse_from_str(&s.plan_time, "%H:%M").unwrap_or(chrono::NaiveTime::from_hms_opt(9, 0, 0).unwrap());
    let z = tz(s);
    z.from_local_datetime(&day.and_time(t)).earliest().map(|d| d.with_timezone(&Utc)).unwrap_or_else(|| Utc.from_utc_datetime(&day.and_time(t)))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plan {
    pub id: Uuid,
    pub shop_date: NaiveDate,
    pub revision: i32,
    pub status: String,
    pub store_id: Option<Uuid>,
    pub advice: Advice,
    pub reason: String,
    pub demo: bool,
    pub created_at: DateTime<Utc>,
}
impl Plan {
    pub fn chosen(&self) -> Option<&StorePlan> {
        self.advice.plans.iter().find(|p| Some(p.store_id) == self.store_id)
    }
    fn from_row(r: &sqlx::postgres::PgRow) -> Res<Plan> {
        Ok(Plan {
            id: r.get("id"),
            shop_date: r.get("shop_date"),
            revision: r.get("revision"),
            status: r.get("status"),
            store_id: r.get("store_id"),
            advice: serde_json::from_value(r.get("advice"))?,
            reason: r.get("reason"),
            demo: r.get("demo"),
            created_at: r.get("created_at"),
        })
    }
}

/// De week die nu geldt: de laatste aankoopdag tot en met vandaag, of anders de komende.
pub async fn current_plan(app: &App, hh: Uuid, day: NaiveDate) -> Res<Option<Plan>> {
    let r = sqlx::query(
        "select * from plans where household_id=$1 and status='actief'
         order by (shop_date <= $2 and shop_date > $2 - 7) desc, (shop_date > $2) desc, abs(shop_date - $2) limit 1",
    )
    .bind(hh).bind(day).fetch_optional(&app.db).await?;
    r.as_ref().map(Plan::from_row).transpose()
}
pub async fn plan_for(app: &App, hh: Uuid, shop: NaiveDate) -> Res<Option<Plan>> {
    let r = sqlx::query("select * from plans where household_id=$1 and status='actief' and shop_date=$2").bind(hh).bind(shop).fetch_optional(&app.db).await?;
    r.as_ref().map(Plan::from_row).transpose()
}
pub async fn plan_by_id(app: &App, hh: Uuid, id: Uuid) -> Res<Plan> {
    let r = sqlx::query("select * from plans where household_id=$1 and id=$2").bind(hh).bind(id).fetch_optional(&app.db).await?.ok_or_else(|| not_found("Plan"))?;
    Plan::from_row(&r)
}

fn pick_store(w: &World, a: &Advice) -> Option<Uuid> {
    a.winner.or_else(|| {
        // Geen betrouwbaar advies: toon een indicatie bij de vaste winkel of de volledigste mand.
        let home = w.settings.home_chain.as_ref().and_then(|h| a.plans.iter().find(|p| &p.chain == h && p.missing.is_empty()));
        home.or(a.plans.first()).map(|p| p.store_id)
    })
}

#[derive(Clone, Copy, PartialEq)]
pub enum Publish {
    Active,
    Proposal,
    /// Een onveilig gerecht wordt altijd vervangen, ook tijdens een winkelronde.
    Safety,
}
/// Bewaart een nieuwe, onveranderlijke planversie. Gelijktijdig publiceren is geblokkeerd.
pub async fn publish(app: &App, hh: Uuid, shop: NaiveDate, advice: Advice, store: Option<Uuid>, reason: &str, w: &World, mode: Publish) -> Res<Plan> {
    let id = Uuid::new_v4();
    let adv = serde_json::to_value(&advice)?;
    let hash = hex::encode(Sha256::digest(adv.to_string().as_bytes()));
    let mut tx = app.db.begin().await?;
    sqlx::query("select 1 from households where id=$1 for update").bind(hh).execute(&mut *tx).await?;
    let onderweg: Option<Uuid> = sqlx::query_scalar("select id from trips where household_id=$1 and shop_date=$2 and status='onderweg'").bind(hh).bind(shop).fetch_optional(&mut *tx).await?;
    // F087: na vertrek wordt een nieuwe berekening alleen een voorstel.
    let status = if mode == Publish::Proposal || (onderweg.is_some() && mode != Publish::Safety) { "voorstel" } else { "actief" };
    let rev: i32 = sqlx::query_scalar("select coalesce(max(revision),0)+1 from plans where household_id=$1 and shop_date=$2").bind(hh).bind(shop).fetch_one(&mut *tx).await?;
    if status == "actief" {
        sqlx::query("update plans set status='vervangen' where household_id=$1 and shop_date=$2 and status='actief'").bind(hh).bind(shop).execute(&mut *tx).await?;
    }
    sqlx::query("insert into plans (id, household_id, shop_date, revision, status, store_id, advice, input_hash, reason, demo) values ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)")
        .bind(id).bind(hh).bind(shop).bind(rev).bind(status).bind(store).bind(adv).bind(hash).bind(reason).bind(!w.settings.hard_rules_confirmed)
        .execute(&mut *tx).await?;
    changed(&mut *tx, hh, "plan", &id.to_string()).await?;
    tx.commit().await?;
    plan_by_id(app, hh, id).await
}

/// Volledige (her)planning. Vergrendelde en al gekookte dagen blijven staan.
pub async fn make_plan(app: &App, hh: Uuid, shop: NaiveDate, now: DateTime<Utc>, reason: &str) -> Res<Plan> {
    plan_days(app, hh, shop, now, reason, None, false).await
}
/// Na een gewijzigde dieetregel: geen enkel lopend weekplan houdt een gerecht of product dat niet meer mag.
pub async fn recheck(app: &App, hh: Uuid, now: DateTime<Utc>) -> Res<()> {
    let (s, _) = db::settings(&app.db, hh).await?;
    let day = today(&s, now);
    let shops: Vec<NaiveDate> = sqlx::query_scalar("select shop_date from plans where household_id=$1 and status='actief' and shop_date > $2 - 7").bind(hh).bind(day).fetch_all(&app.db).await?;
    for shop in shops {
        match plan_days(app, hh, shop, now, "dieetregels gewijzigd", Some(&[]), true).await {
            Ok(p) => fix_trip(app, hh, &p, now).await?,
            // De wijziging zelf is al bewaard. Een plan dat niet meer te controleren is, mag niet actief blijven.
            Err(e) if e.status < 500 => {
                tracing::warn!("plan van {shop} ingetrokken: {}", e.message);
                sqlx::query("update plans set status='vervangen' where household_id=$1 and shop_date=$2 and status='actief'").bind(hh).bind(shop).execute(&app.db).await?;
                changed(&app.db, hh, "plan", "").await?;
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
pub const UNSAFE: &str = "dieet";
/// Gewijzigde dieetregels tijdens een winkelronde: onveilige producten gaan van de lijst en het vervangende gerecht komt erbij.
async fn fix_trip(app: &App, hh: Uuid, plan: &Plan, now: DateTime<Utc>) -> Res<()> {
    let Some(t) = open_trip(app, hh).await?.filter(|t| t.shop_date == plan.shop_date) else { return Ok(()) };
    let w = db::world(&app.db, hh, now, plan.shop_date).await?;
    let day = today(&w.settings, now);
    let mut items = t.items.clone();
    let mut tx = app.db.begin().await?;
    for i in items.iter_mut() {
        let bad = |u: &planner::Use| u.kind == "recept" && u.date.is_some_and(|d| w.recipes.iter().find(|r| r.name == u.label).is_some_and(|r| w.all_may(r, d).is_err()));
        let had = i.line.uses.len();
        i.line.uses.retain(|u| !bad(u));
        if !w.line_ok(&i.line) || (had > 0 && i.line.uses.is_empty()) {
            i.line.quality = UNSAFE.into();
            i.state = "uitverkocht".into();
        } else if i.line.uses.len() == had {
            continue;
        }
        sqlx::query("update trip_items set line=$2, state=$3, version=version+1 where id=$1").bind(i.id).bind(serde_json::to_value(&i.line)?).bind(&i.state).execute(&mut *tx).await?;
    }
    let fresh: Vec<Dinner> = plan.chosen().map(|c| c.dinners.clone()).unwrap_or_default().into_iter()
        .filter(|d| d.date >= day && !items.iter().any(|i| i.line.uses.iter().any(|u| u.date == Some(d.date) && u.label == d.name))).collect();
    if !fresh.is_empty() {
        let mut w2 = w.clone();
        only_dinners(&mut w2);
        let (store, shop) = (t.store.clone(), t.shop_date);
        let sp = tokio::task::spawn_blocking(move || price_menu(&w2, &store, shop, &fresh)).await.map_err(|e| ApiError::new(500, "planner", e.to_string()))?;
        for l in &sp.lines {
            sqlx::query("insert into trip_items (id, household_id, trip_id, line, count) values ($1,$2,$3,$4,$5)")
                .bind(Uuid::new_v4()).bind(hh).bind(t.id).bind(serde_json::to_value(l)?).bind(l.count.max(i64::from(l.quality == "ontbreekt"))).execute(&mut *tx).await?;
        }
    }
    changed(&mut *tx, hh, "ronde", &t.id.to_string()).await?;
    tx.commit().await?;
    Ok(())
}
/// Alleen de avondmaaltijden rekenen, zonder vaste producten, losse boodschappen, ontbijt en lunch.
pub fn only_dinners(w: &mut World) {
    w.extras.clear();
    w.favs.clear();
    w.settings.surprise_cents = 0;
    w.settings.fruit_moments = 0;
    w.settings.desserts = 0;
    w.eaters.iter_mut().for_each(|e| {
        e.breakfast_days.clear();
        e.lunch_days.clear();
    });
}
/// Na een afgeronde ronde zijn toetjes, fruit en verrassing voor deze week al gekozen.
async fn bought(app: &App, hh: Uuid, shop: NaiveDate, w: &mut World) -> Res<bool> {
    let done: bool = sqlx::query_scalar("select exists(select 1 from trips where household_id=$1 and shop_date=$2 and status='afgerond')").bind(hh).bind(shop).fetch_one(&app.db).await?;
    if done {
        w.settings.surprise_cents = 0;
        w.settings.fruit_moments = 0;
        w.settings.desserts = 0;
    }
    Ok(done)
}
/// Na het afronden: is het menu tijdens de ronde gewijzigd, reken dan opnieuw met wat er nu in huis is.
pub async fn after_purchase(app: &App, hh: Uuid, trip: Uuid, now: DateTime<Utc>) -> Res<()> {
    let (shop, old): (NaiveDate, Uuid) = sqlx::query_as("select shop_date, plan_id from trips where household_id=$1 and id=$2").bind(hh).bind(trip).fetch_one(&app.db).await?;
    if let Some(p) = plan_for(app, hh, shop).await?.filter(|p| p.id != old) {
        reprice(app, hh, &p, now, "na de aankoop", |_, _| Ok(())).await?;
    }
    Ok(())
}
/// Met `only` worden alleen die dagen opnieuw gekozen; de rest van de week blijft exact gelijk. F004/F005
pub async fn plan_days(app: &App, hh: Uuid, shop: NaiveDate, now: DateTime<Utc>, reason: &str, only: Option<&[NaiveDate]>, safety: bool) -> Res<Plan> {
    let mut w = db::world(&app.db, hh, now, shop).await?;
    let bought = bought(app, hh, shop, &mut w).await?;
    if !w.stores.iter().any(|s| s.active) {
        return Err(ApiError::new(409, "geen_winkels", "Stel eerst minstens één winkel in."));
    }
    if w.eaters.is_empty() {
        return Err(ApiError::new(409, "geen_eters", "Voeg eerst een eter toe."));
    }
    let day = today(&w.settings, now);
    let old = plan_for(app, hh, shop).await?;
    let fixed: Vec<Dinner> = old
        .as_ref()
        .and_then(|p| p.chosen())
        .map(|p| p.dinners.iter().filter_map(|d| {
            if d.date < day {
                w.recipe(&d.recipe_id).map(|_| d.clone())
            } else if d.locked || only.is_some_and(|o| !o.contains(&d.date)) {
                w.refreshed(d)
            } else {
                None
            }
        }).collect())
        .unwrap_or_default();
    let w2 = w.clone();
    let mut advice = tokio::task::spawn_blocking(move || advise(&w2, shop, &fixed)).await.map_err(|e| ApiError::new(500, "planner", e.to_string()))?;
    if !w.settings.hard_rules_confirmed {
        advice.reason = format!("Voorbeeld. Bevestig eerst de dieetregels van alle eters. {}", advice.reason);
    }
    // Een dieetwijziging verandert niets aan de zelfgekozen winkel.
    let keep = old.as_ref().and_then(|p| p.store_id).filter(|id| safety && advice.plans.iter().any(|p| p.store_id == *id));
    let store = keep.or_else(|| pick_store(&w, &advice));
    // Na de aankoop is een volledig nieuw menu alleen een voorstel; de boodschappen zijn al in huis.
    let mode = if safety {
        Publish::Safety
    } else if only.is_none() && old.is_some() && (bought || w.settings.publish_mode != "automatisch") {
        Publish::Proposal
    } else {
        Publish::Active
    };
    let plan = publish(app, hh, shop, advice, store, reason, &w, mode).await?;
    crate::jobs::plan_notifications(app, hh, &plan, now).await?;
    Ok(plan)
}

/// Zelfde menu, opnieuw geprijsd bij alle winkels (losse boodschap, andere winkel, andere dag).
pub async fn reprice(app: &App, hh: Uuid, plan: &Plan, now: DateTime<Utc>, reason: &str, edit: impl FnOnce(&World, &mut Vec<Dinner>) -> Res<()>) -> Res<Plan> {
    let mut w = db::world(&app.db, hh, now, plan.shop_date).await?;
    bought(app, hh, plan.shop_date, &mut w).await?;
    let mut mine = plan.chosen().map(|p| p.dinners.clone()).unwrap_or_default();
    edit(&w, &mut mine)?;
    let shop = plan.shop_date;
    let (w2, keep, old) = (w.clone(), plan.store_id, plan.advice.clone());
    let advice = tokio::task::spawn_blocking(move || {
        let plans = w2
            .stores
            .iter()
            .filter(|s| s.active)
            .map(|s| {
                // De gekozen winkel volgt de wijziging; andere winkels houden hun eigen menu, met de gewijzigde dagen erin.
                let dinners = if Some(s.id) == keep {
                    mine.clone()
                } else {
                    let before = old.plans.iter().find(|p| Some(p.store_id) == keep).map(|p| p.dinners.clone()).unwrap_or_default();
                    let changed: Vec<Dinner> = mine.iter().filter(|d| !before.contains(d)).cloned().collect();
                    let gone: Vec<NaiveDate> = before.iter().map(|d| d.date).filter(|d| !mine.iter().any(|m| m.date == *d)).collect();
                    let mut o = old.plans.iter().find(|p| p.store_id == s.id).map(|p| p.dinners.clone()).unwrap_or_else(|| mine.clone());
                    o.retain(|d| !gone.contains(&d.date) && !changed.iter().any(|c| c.date == d.date));
                    o.extend(changed);
                    o.sort_by_key(|d| d.date);
                    o
                };
                reprice_menu(&w2, s, shop, &dinners)
            })
            .collect();
        rank(&w2, plans)
    })
    .await
    .map_err(|e| ApiError::new(500, "planner", e.to_string()))?;
    let store = plan.store_id.filter(|id| advice.plans.iter().any(|p| p.store_id == *id)).or_else(|| pick_store(&w, &advice));
    let p = publish(app, hh, shop, advice, store, reason, &w, Publish::Active).await?;
    crate::jobs::plan_notifications(app, hh, &p, now).await?;
    Ok(p)
}

// ---------- Winkelronde ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Item {
    pub id: Uuid,
    pub line: Line,
    pub count: i64,
    pub state: String,
    pub done_by: Option<Uuid>,
    pub version: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Trip {
    pub id: Uuid,
    pub plan_id: Uuid,
    pub shop_date: NaiveDate,
    pub store: Store,
    pub offers: Vec<Offer>,
    pub status: String,
    pub items: Vec<Item>,
    pub taken_cents: Cents,
    pub expected_cents: Cents,
}

/// Bedrag van de opgegeven aantallen, met de bij vertrek vastgelegde prijzen en acties. F092
pub fn total(items: &[(&Line, i64)], offers: &[Offer], store: &Store, date: NaiveDate) -> pricing::Priced {
    let ps: Vec<(Product, i64)> = items
        .iter()
        .filter_map(|(l, n)| {
            let id = l.product_id?;
            let dep = if l.count > 0 { l.deposit_cents / l.count } else { 0 };
            Some((Product { id, chain: store.chain.clone(), price_cents: Some(l.unit_cents), deposit_cents: dep, ..Default::default() }, *n))
        })
        .collect();
    let refs: Vec<(&Product, i64)> = ps.iter().map(|(p, n)| (p, *n)).collect();
    // Kaart en profiel zijn bij vertrek al gecontroleerd.
    let cards = [store.chain.clone()].into();
    let profiles: Vec<Uuid> = offers.iter().filter_map(|o| o.private_to).collect();
    pricing::price_basket(&refs, offers, &pricing::Ctx { date, store, cards: &cards, profiles: &profiles })
}

pub async fn load_trip(db: &mut PgConnection, hh: Uuid, id: Uuid) -> Res<Trip> {
    let r = sqlx::query("select * from trips where household_id=$1 and id=$2").bind(hh).bind(id).fetch_optional(&mut *db).await?.ok_or_else(|| not_found("Winkelronde"))?;
    let rows = sqlx::query("select * from trip_items where household_id=$1 and trip_id=$2 order by line->>'department', line->>'name', id").bind(hh).bind(id).fetch_all(&mut *db).await?;
    let items = rows
        .iter()
        .map(|r| {
            Ok(Item { id: r.get("id"), line: serde_json::from_value(r.get("line"))?, count: r.get("count"), state: r.get("state"), done_by: r.get("done_by"), version: r.get("version") })
        })
        .collect::<Res<Vec<_>>>()?;
    let store: Store = serde_json::from_value(r.get("store"))?;
    let offers: Vec<Offer> = serde_json::from_value(r.get("offers"))?;
    let shop_date = r.get("shop_date");
    let sum = |f: &dyn Fn(&Item) -> bool| total(&items.iter().filter(|i| f(i)).map(|i| (&i.line, i.count)).collect::<Vec<_>>(), &offers, &store, shop_date).total();
    Ok(Trip {
        id,
        plan_id: r.get("plan_id"),
        shop_date,
        status: r.get("status"),
        taken_cents: sum(&|i| i.state == "gepakt"),
        expected_cents: sum(&|i| i.state != "uitverkocht"),
        store,
        offers,
        items,
    })
}

pub async fn open_trip(app: &App, hh: Uuid) -> Res<Option<Trip>> {
    let mut c = app.db.acquire().await?;
    let id: Option<Uuid> = sqlx::query_scalar("select id from trips where household_id=$1 and status='onderweg'").bind(hh).fetch_optional(&mut *c).await?;
    match id {
        Some(id) => Ok(Some(load_trip(&mut c, hh, id).await?)),
        None => Ok(None),
    }
}

/// F087: 'Vertrek' bevriest lijst, prijzen en acties. Twee keer vertrekken geeft dezelfde ronde.
pub async fn start_trip(app: &App, hh: Uuid, plan_id: Uuid) -> Res<Trip> {
    let plan = plan_by_id(app, hh, plan_id).await?;
    if plan.demo {
        return Err(ApiError::new(409, "dieetregels", "Bevestig eerst de dieetregels van alle eters. Dit is nog een voorbeeldweek."));
    }
    if plan.status != "actief" {
        return Err(ApiError::new(409, "verouderd_plan", "Er is een nieuwer plan. Ververs de week en vertrek daarna."));
    }
    let sp = plan.chosen().ok_or_else(|| not_found("Winkelplan"))?;
    let w = db::world(&app.db, hh, Utc::now(), plan.shop_date).await?;
    if !w.settings.hard_rules_confirmed {
        return Err(ApiError::new(409, "dieetregels", "De dieetregels zijn gewijzigd. Bevestig ze eerst opnieuw."));
    }
    // Wat al voorbij is, houdt het winkelen niet tegen.
    let day = today(&w.settings, Utc::now());
    if sp.dinners.iter().any(|d| d.date >= day && !w.safe_now(d)) || !sp.lines.iter().all(|l| w.line_ok(l)) {
        return Err(ApiError::new(409, "verouderd_plan", "Een gerecht of product past niet meer bij de dieetregels. Bereken de week opnieuw."));
    }
    let store = w.stores.iter().find(|s| s.id == sp.store_id).ok_or_else(|| not_found("Winkel"))?;
    let profiles: Vec<Uuid> = w.eaters.iter().map(|e| e.id).collect();
    let ctx = pricing::Ctx { date: plan.shop_date, store, cards: &w.settings.cards, profiles: &profiles };
    let offers: Vec<&Offer> = w.offers.iter().filter(|o| pricing::applies(o, &ctx)).collect();
    let mut tx = app.db.begin().await?;
    sqlx::query("select 1 from households where id=$1 for update").bind(hh).execute(&mut *tx).await?;
    if let Some(r) = sqlx::query("select id, plan_id from trips where household_id=$1 and status='onderweg'").bind(hh).fetch_optional(&mut *tx).await? {
        if r.get::<Uuid, _>(1) != plan_id {
            return Err(ApiError::new(409, "ronde_open", "Er loopt al een winkelronde. Rond die eerst af."));
        }
        return load_trip(&mut tx, hh, r.get(0)).await;
    }
    if let Some(id) = sqlx::query_scalar::<_, Uuid>("select id from trips where household_id=$1 and plan_id=$2").bind(hh).bind(plan_id).fetch_optional(&mut *tx).await? {
        return load_trip(&mut tx, hh, id).await;
    }
    let id = Uuid::new_v4();
    sqlx::query("insert into trips (id, household_id, plan_id, shop_date, store, offers, status) values ($1,$2,$3,$4,$5,$6,'onderweg')")
        .bind(id).bind(hh).bind(plan_id).bind(plan.shop_date).bind(serde_json::to_value(store)?).bind(serde_json::to_value(offers)?).execute(&mut *tx).await?;
    for l in &sp.lines {
        sqlx::query("insert into trip_items (id, household_id, trip_id, line, count) values ($1,$2,$3,$4,$5)")
            .bind(Uuid::new_v4()).bind(hh).bind(id).bind(serde_json::to_value(l)?).bind(l.count.max(i64::from(l.quality == "ontbreekt"))).execute(&mut *tx).await?;
    }
    changed(&mut *tx, hh, "ronde", &id.to_string()).await?;
    let t = load_trip(&mut tx, hh, id).await?;
    tx.commit().await?;
    Ok(t)
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct PurchaseReceipt {
    pub purchase_id: Uuid,
    pub trip_id: Uuid,
    pub expected_cents: Cents,
    pub booked_lines: usize,
}

/// Atomair en eenmalig per winkelronde. Alleen meegenomen artikelen komen in de voorraad. F062
pub async fn purchase(db: &mut PgConnection, hh: Uuid, trip_id: Uuid, paid: Option<Cents>) -> Res<PurchaseReceipt> {
    sqlx::query("select 1 from trips where household_id=$1 and id=$2 for update").bind(hh).bind(trip_id).fetch_optional(&mut *db).await?.ok_or_else(|| not_found("Winkelronde"))?;
    if let Some(r) = sqlx::query("select id, expected_cents, (data->>'lines')::bigint as n from purchases where trip_id=$1").bind(trip_id).fetch_optional(&mut *db).await? {
        return Ok(PurchaseReceipt { purchase_id: r.get(0), trip_id, expected_cents: r.get(1), booked_lines: r.get::<i64, _>(2) as usize });
    }
    let t = load_trip(db, hh, trip_id).await?;
    let id = Uuid::new_v4();
    let taken: Vec<&Item> = t.items.iter().filter(|i| i.state == "gepakt" && i.count > 0).collect();
    let pot: Cents = sqlx::query_scalar("select coalesce((select (p->>'stock_pot_cents')::bigint from plans, jsonb_array_elements(advice->'plans') p where id=$1 and p->>'store_id' = $2::text),0)")
        .bind(t.plan_id).bind(t.store.id.to_string()).fetch_one(&mut *db).await?;
    sqlx::query("insert into purchases (id, household_id, trip_id, shop_date, chain, expected_cents, paid_cents, stock_pot_cents, data) values ($1,$2,$3,$4,$5,$6,$7,$8,$9)")
        .bind(id).bind(hh).bind(trip_id).bind(t.shop_date).bind(&t.store.chain).bind(t.taken_cents).bind(paid).bind(pot).bind(json!({ "lines": taken.len() }))
        .execute(&mut *db).await?;
    let products = db::products(&mut *db, hh).await?;
    for i in &taken {
        let l = &i.line;
        let known = l.product_id.and_then(|p| products.iter().find(|x| x.id == p));
        let lot = Lot {
            id: i.id,
            group: l.group.clone(),
            name: l.name.clone(),
            product_id: l.product_id,
            qty: l.size.max(1000) * i.count,
            unit: l.unit,
            pack_size: l.size.max(1000),
            location: match l.category.as_str() {
                "vlees" | "vis" | "vega" | "zuivel" | "groente" | "toetje" => "koelkast",
                _ => "voorraadkast",
            }
            .into(),
            certain: true,
            allergens: known.and_then(|p| p.allergens.clone()),
            ..Default::default()
        };
        db::add_lot(db, hh, &lot, "gekocht", &trip_id.to_string()).await?;
        if let Some(p) = known {
            for mut f in db::docs::<Favourite>(&mut *db, hh, "favoriet").await? {
                if variant_ok(&f, p) {
                    f.last_bought = Some(t.shop_date);
                    f.last_product = Some(p.id);
                    db::put_doc(db, hh, "favoriet", f.id, &f, None).await?;
                }
            }
        }
    }
    // Losse boodschappen die gekocht zijn, hoeven niet nog eens op de lijst.
    let got: Vec<&str> = taken.iter().flat_map(|i| &i.line.uses).filter(|u| u.kind == "extra").map(|u| u.label.as_str()).collect();
    for r in sqlx::query("select id, data->>'name' as name from docs where household_id=$1 and kind='extra' and data->>'shop_date'=$2").bind(hh).bind(t.shop_date.to_string()).fetch_all(&mut *db).await? {
        if r.get::<Option<String>, _>("name").is_some_and(|n| got.contains(&n.as_str())) {
            db::del_doc(&mut *db, hh, "extra", r.get("id")).await?;
        }
    }
    sqlx::query("update trips set status='afgerond' where id=$1").bind(trip_id).execute(&mut *db).await?;
    changed(&mut *db, hh, "ronde", &trip_id.to_string()).await?;
    Ok(PurchaseReceipt { purchase_id: id, trip_id, expected_cents: t.taken_cents, booked_lines: taken.len() })
}

/// F064: verbruikt eerst de vroegst houdbare partij en boekt wat er ontbreekt terug als melding.
pub async fn consume(db: &mut PgConnection, hh: Uuid, group: &str, qty: Milli, ings: &World, reference: &str) -> Res<Milli> {
    let mut left = qty;
    let ing = ings.ing(group);
    let mut lots = db::lots(&mut *db, hh).await?;
    lots.retain(|l| l.group == group && l.certain);
    lots.sort_by_key(|l| (l.expires.unwrap_or(NaiveDate::MAX), !l.opened, l.id));
    for l in lots {
        if left == 0 {
            break;
        }
        let Some(have) = catalog::to_base(l.qty, l.unit, &ing) else { continue };
        let take = have.min(left);
        let own = if l.unit == ing.unit { take } else { (l.qty * take + have - 1) / have.max(1) };
        if db::move_lot(db, hh, l.id, group, -own.min(l.qty), "verbruikt", reference).await? && own < l.qty {
            sqlx::query("update lots set data = data || '{\"opened\":true}' where id=$1").bind(l.id).execute(&mut *db).await?;
        }
        left -= take;
    }
    Ok(left)
}

/// F057: resterend maandbedrag en bedrag per overgebleven aankoopdag.
pub async fn month_budget(app: &App, hh: Uuid, s: &Settings, day: NaiveDate) -> Res<Option<Value>> {
    let Some(b) = s.month_budget_cents else { return Ok(None) };
    let first = day.with_day(1).unwrap();
    let next = first + chrono::Months::new(1);
    let spent: i64 = sqlx::query_scalar("select coalesce(sum(coalesce(paid_cents, expected_cents) - stock_pot_cents),0)::bigint from purchases where household_id=$1 and shop_date >= $2 and shop_date < $3")
        .bind(hh).bind(first).bind(next).fetch_one(&app.db).await?;
    let done: bool = sqlx::query_scalar("select exists(select 1 from purchases where household_id=$1 and shop_date=$2)").bind(hh).bind(day).fetch_one(&app.db).await?;
    let mut d = next_shop(s, if done { day + Days::new(1) } else { day });
    let mut n = 0;
    while d < next {
        n += 1;
        d = d + Days::new(7);
    }
    Ok(Some(json!({"budget_cents": b, "spent_cents": spent, "left_cents": b - spent, "shop_days_left": n, "per_shop_day_cents": if n > 0 { Some((b - spent).max(0) / n) } else { None }})))
}

/// F059: verwacht tegenover betaald per bonregel.
pub fn compare_receipt(lines: &[Line], r: &text::Receipt, ings: &text::Ings) -> Vec<Value> {
    let words = |s: &str| -> Vec<String> { s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() >= 3).map(Into::into).collect() };
    let mut used = vec![false; r.lines.len()];
    let mut out = vec![];
    for l in lines.iter().filter(|l| l.product_id.is_some()) {
        let mut paid = 0;
        let mut hit = false;
        for (i, x) in r.lines.iter().enumerate() {
            let same = text::find_group(&x.name, ings).as_ref() == Some(&l.group) || {
                let (a, b) = (words(&x.name), words(&l.name));
                a.iter().filter(|w| b.iter().any(|y| y.starts_with(w.as_str()) || w.starts_with(y.as_str()))).count() >= 2
            };
            if !used[i] && same {
                used[i] = true;
                paid += x.cents;
                hit |= !x.discount;
            }
        }
        let expected = l.total();
        let why = if !hit {
            "niet op de bon gevonden"
        } else if paid == expected {
            "klopt"
        } else if l.discount_cents > 0 && paid - expected == l.discount_cents {
            "korting gemist"
        } else {
            "andere prijs of ander aantal"
        };
        out.push(json!({"name": l.name, "expected_cents": expected, "paid_cents": if hit { Some(paid) } else { None }, "difference_cents": if hit { Some(paid - expected) } else { None }, "why": why}));
    }
    for (x, _) in r.lines.iter().zip(&used).filter(|x| !x.1) {
        out.push(json!({"name": x.name, "expected_cents": 0, "paid_cents": x.cents, "difference_cents": x.cents, "why": x.uncertain.clone().unwrap_or("stond niet op de lijst".into())}));
    }
    out
}

pub fn check_date(d: NaiveDate) -> Res<()> {
    if !(2020..2100).contains(&d.year()) {
        return Err(invalid("datum", "Ongeldige datum."));
    }
    Ok(())
}
