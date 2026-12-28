//! Apparaatmutaties. Elke event_id wordt precies één keer verwerkt; een herhaling krijgt hetzelfde ontvangstbewijs.
use crate::db::{self, changed};
use crate::domain::{planner::{self, Line}, schedule, *};
use crate::service::{self, *};
use crate::{invalid, not_found, ApiError, App, Res};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{PgConnection, Row};
use uuid::Uuid;

#[derive(Debug, Deserialize, Clone)]
pub struct Event {
    pub event_id: Uuid,
    pub device_id: String,
    #[serde(default)]
    pub entity_id: Option<Uuid>,
    #[serde(default)]
    pub base_version: Option<i64>,
    pub operation: String,
    #[serde(default)]
    pub payload: Value,
}

pub async fn handle(app: &App, hh: Uuid, user: Uuid, e: &Event, now: DateTime<Utc>) -> Res<(u16, Value)> {
    if e.device_id.is_empty() || e.device_id.len() > 100 {
        return Err(invalid("device_id", "Apparaat-ID ontbreekt."));
    }
    // Lezen vóór de transactie; binnen de transactie is het huishouden vergrendeld.
    let (settings, _) = db::settings(&app.db, hh).await?;
    let day = today(&settings, now);
    let w = db::world(&app.db, hh, now, next_shop(&settings, day)).await?;
    let mut tx = app.db.begin().await?;
    sqlx::query("select 1 from households where id=$1 for update").bind(hh).execute(&mut *tx).await?;
    if let Some(r) = sqlx::query("select status, receipt from events where household_id=$1 and event_id=$2").bind(hh).bind(e.event_id).fetch_optional(&mut *tx).await? {
        return Ok((r.get::<i32, _>(0) as u16, r.get(1)));
    }
    let res = {
        // Een mislukte mutatie laat niets half achter, maar krijgt wel een vast bewijs.
        let mut sp = sqlx::Acquire::begin(&mut tx).await?;
        match apply(&mut sp, hh, user, e, &w, day).await {
            Ok(v) => {
                sp.commit().await?;
                (200u16, json!({"event_id": e.event_id, "status": "verwerkt", "result": v}))
            }
            Err(x) if x.status < 500 => {
                sp.rollback().await?;
                (x.status, json!({"event_id": e.event_id, "status": "geweigerd", "error": x.body()}))
            }
            Err(x) => return Err(x),
        }
    };
    sqlx::query("insert into events (event_id, household_id, device_id, user_id, operation, entity_id, payload, status, receipt) values ($1,$2,$3,$4,$5,$6,$7,$8,$9)")
        .bind(e.event_id).bind(hh).bind(&e.device_id).bind(user).bind(&e.operation).bind(e.entity_id.map(|i| i.to_string())).bind(&e.payload).bind(res.0 as i32).bind(&res.1)
        .execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(res)
}

fn field<T: serde::de::DeserializeOwned>(p: &Value, k: &str) -> Res<T> {
    serde_json::from_value(p[k].clone()).map_err(|_| invalid(k, format!("Veld '{k}' ontbreekt of klopt niet.")))
}

async fn item(db: &mut PgConnection, hh: Uuid, e: &Event) -> Res<(Uuid, Line, Item)> {
    let mut id = e.entity_id.ok_or_else(|| invalid("entity_id", "Regel ontbreekt."))?;
    // Een regel die een telefoon offline toevoegde, kent het apparaat alleen onder het eigen event-ID.
    if let Some(x) = sqlx::query_scalar::<_, Option<String>>("select receipt->'result'->0->>'id' from events where household_id=$1 and event_id=$2 and operation='toevoegen'").bind(hh).bind(id).fetch_optional(&mut *db).await?.flatten() {
        id = x.parse().map_err(|_| not_found("Regel"))?;
    }
    let r = sqlx::query("select i.*, t.status as ts from trip_items i join trips t on t.id=i.trip_id where i.household_id=$1 and i.id=$2 for update of i").bind(hh).bind(id).fetch_optional(&mut *db).await?.ok_or_else(|| not_found("Regel"))?;
    if r.get::<String, _>("ts") != "onderweg" {
        return Err(ApiError::new(409, "ronde_afgerond", "Deze winkelronde is al afgerond. Corrigeer de voorraad via Voorraad."));
    }
    let line: Line = serde_json::from_value(r.get("line"))?;
    Ok((r.get("trip_id"), line.clone(), Item { id, line, count: r.get("count"), state: r.get("state"), done_by: r.get("done_by"), version: r.get("version") }))
}

async fn set_item(db: &mut PgConnection, hh: Uuid, i: &Item) -> Res<Value> {
    sqlx::query("update trip_items set line=$2, count=$3, state=$4, done_by=$5, version=version+1 where id=$1")
        .bind(i.id).bind(serde_json::to_value(&i.line)?).bind(i.count).bind(&i.state).bind(i.done_by).execute(&mut *db).await?;
    changed(db, hh, "regel", &i.id.to_string()).await?;
    Ok(json!({"id": i.id, "state": i.state, "count": i.count, "version": i.version + 1}))
}

async fn apply(db: &mut PgConnection, hh: Uuid, user: Uuid, e: &Event, w: &planner::World, day: NaiveDate) -> Res<Value> {
    let p = &e.payload;
    match e.operation.as_str() {
        // Twee keer meegenomen is één toestand. F084
        "afvinken" | "terugzetten" => {
            let (_, _, mut i) = item(db, hh, e).await?;
            let want = if e.operation == "afvinken" { "gepakt" } else { "open" };
            if i.state == want {
                return Ok(json!({"id": i.id, "state": i.state, "count": i.count, "version": i.version}));
            }
            if want == "gepakt" && i.line.quality == service::UNSAFE {
                return Err(ApiError::new(422, "dieetregels", format!("{} past niet meer bij de dieetregels. Kies een vervanger of laat het liggen.", i.line.name)));
            }
            i.state = want.into();
            i.done_by = (want == "gepakt").then_some(user);
            set_item(db, hh, &i).await
        }
        "aantal" => {
            let (_, _, mut i) = item(db, hh, e).await?;
            let n: i64 = field(p, "count")?;
            if !(0..=99).contains(&n) {
                return Err(invalid("count", "Kies een aantal van 0 tot 99."));
            }
            if e.base_version.is_some_and(|b| b != i.version) && n != i.count {
                return Err(ApiError::new(409, "conflict", "Het aantal is intussen aangepast.").with(json!({"huidig": i.count, "jouw": n, "version": i.version})));
            }
            i.count = n;
            set_item(db, hh, &i).await
        }
        "uitverkocht" => {
            let (_, _, mut i) = item(db, hh, e).await?;
            i.state = "uitverkocht".into();
            set_item(db, hh, &i).await
        }
        // F086: alleen een lokaal toegestaan alternatief wordt overgenomen.
        "vervangen" => {
            let (trip, line, mut i) = item(db, hh, e).await?;
            let id: Uuid = field(p, "product_id")?;
            let t = load_trip(db, hh, trip).await?;
            let alt = planner::alternatives(w, &t.store, t.shop_date, &line)
                .into_iter()
                .find(|a| a.product_id == Some(id))
                .ok_or_else(|| ApiError::new(422, "niet_toegestaan", "Dit product valt buiten jullie regels voor dit artikel.").with(json!({"veld": "product_id"})))?;
            i.count = alt.count;
            i.line = alt;
            i.state = "open".into();
            set_item(db, hh, &i).await
        }
        // F088
        "toevoegen" => {
            let text: String = field(p, "text")?;
            let shop: Option<NaiveDate> = serde_json::from_value(p["shop_date"].clone()).unwrap_or(None);
            let trip: Option<Uuid> = sqlx::query_scalar("select id from trips where household_id=$1 and status='onderweg'").bind(hh).fetch_optional(&mut *db).await?;
            let found = text::parse_groceries(&text, &w.ings);
            if found.is_empty() {
                return Err(invalid("text", "Typ wat je wilt toevoegen."));
            }
            let mut out = vec![];
            for (k, s) in found.into_iter().enumerate() {
                let group = s.group.clone().unwrap_or_else(|| format!("eigen:{}", s.text.to_lowercase()));
                let (qty, packs) = if s.qty == 0 && s.packs == 0 { (0, 1) } else { (s.qty, s.packs) };
                let x = ExtraNeed { group: group.clone(), name: s.name.clone(), qty, packs, origin: "handmatig".into() };
                if let Some(t) = trip {
                    out.push(add_to_trip(db, hh, t, &x, w).await?);
                } else {
                    let mut v = serde_json::to_value(&x)?;
                    v["shop_date"] = json!(match shop {
                        Some(d) => d,
                        None => service::coming_shop(&mut *db, hh, &w.settings, day).await?,
                    });
                    let id = Uuid::from_u128(e.event_id.as_u128().wrapping_add(k as u128));
                    db::put_doc(db, hh, "extra", id, &v, None).await?;
                    out.push(json!({"id": id, "name": x.name}));
                }
                if let Some(u) = s.unclear {
                    out.last_mut().unwrap()["unclear"] = json!(u);
                }
            }
            Ok(json!(out))
        }
        // Aanvullende eis A06: tip overnemen met precies het aanbevolen aantal.
        "voorraadtip" => {
            let id: Uuid = field(p, "product_id")?;
            let n: i64 = field(p, "count")?;
            let x = w.products.iter().find(|x| x.id == id).ok_or_else(|| not_found("Product"))?;
            if !(1..=20).contains(&n) {
                return Err(invalid("count", "Kies een aantal van 1 tot 20."));
            }
            let qty = catalog::to_base(x.size * n, x.unit, &w.ing(&x.group)).unwrap_or(0);
            let need = ExtraNeed { group: x.group.clone(), name: x.name.clone(), qty, packs: if qty == 0 { n } else { 0 }, origin: "voorraadtip".into() };
            if let Some(t) = sqlx::query_scalar::<_, Uuid>("select id from trips where household_id=$1 and status='onderweg'").bind(hh).fetch_optional(&mut *db).await? {
                return add_to_trip(db, hh, t, &need, w).await;
            }
            let mut v = serde_json::to_value(&need)?;
            v["shop_date"] = json!(service::coming_shop(&mut *db, hh, &w.settings, day).await?);
            db::put_doc(db, hh, "extra", e.event_id, &v, None).await?;
            Ok(json!({"id": e.event_id, "name": x.name}))
        }
        "aankoop" => {
            let id = e.entity_id.ok_or_else(|| invalid("entity_id", "Winkelronde ontbreekt."))?;
            let paid: Option<i64> = serde_json::from_value(p["paid_cents"].clone()).unwrap_or(None);
            if paid.is_some_and(|c| c < 0) {
                return Err(invalid("paid_cents", "Een betaald bedrag kan niet negatief zijn."));
            }
            Ok(serde_json::to_value(purchase(db, hh, id, paid).await?)?)
        }
        // F061
        "voorraad" => {
            let group: String = field(p, "group")?;
            let level: String = field(p, "level")?;
            let refr = e.event_id.to_string();
            match level.as_str() {
                "op" => {
                    for l in db::lots(&mut *db, hh).await?.into_iter().filter(|l| l.group == group) {
                        db::move_lot(db, hh, l.id, &group, -l.qty, "op", &refr).await?;
                    }
                }
                "bijna_op" => {
                    // Alleen een passende aanvulregel wordt actief; er ontstaat geen nieuwe favoriet.
                    let mut n = 0;
                    for mut f in db::docs::<Favourite>(&mut *db, hh, "favoriet").await? {
                        if f.group == group && f.mode == FavMode::LowStock {
                            let have = db::lots(&mut *db, hh).await?.iter().filter(|l| l.group == group && l.certain).count() as i64;
                            f.min_stock = f.min_stock.max(have + 1);
                            db::put_doc(db, hh, "favoriet", f.id, &f, None).await?;
                            n += 1;
                        }
                    }
                    return Ok(json!({"rules": n}));
                }
                "genoeg" => {
                    sqlx::query("update lots set data = data || '{\"certain\":true}', version=version+1 where household_id=$1 and data->>'group'=$2").bind(hh).bind(&group).execute(&mut *db).await?;
                    changed(&mut *db, hh, "voorraad", &group).await?;
                }
                _ => return Err(invalid("level", "Kies op, bijna_op of genoeg.")),
            }
            Ok(json!({"group": group, "level": level}))
        }
        // F065, F066, F067 en correcties
        "partij" => {
            let id = e.entity_id.ok_or_else(|| invalid("entity_id", "Partij ontbreekt."))?;
            let mut l = db::lots(&mut *db, hh).await?.into_iter().find(|l| l.id == id).ok_or_else(|| not_found("Partij"))?;
            let before = l.qty;
            if let Some(q) = p["qty"].as_i64() {
                if q < 0 {
                    return Err(invalid("qty", "Een hoeveelheid kan niet negatief zijn."));
                }
                db::move_lot(db, hh, id, &l.group, q - before, "correctie", &e.event_id.to_string()).await?;
            }
            if let Some(to) = p["location"].as_str() {
                if !["koelkast", "vriezer", "voorraadkast"].contains(&to) {
                    return Err(invalid("location", "Kies koelkast, vriezer of voorraadkast."));
                }
                let part = p["move_qty"].as_i64().unwrap_or(l.qty);
                if part <= 0 || part > l.qty {
                    return Err(invalid("move_qty", "Zoveel is er niet."));
                }
                if part < l.qty {
                    let r = e.event_id.to_string();
                    db::move_lot(db, hh, id, &l.group, -part, "verplaatst", &r).await?;
                    db::add_lot(db, hh, &Lot { id: Uuid::new_v4(), qty: part, location: to.into(), ..l.clone() }, "verplaatst", &r).await?;
                    return Ok(json!({"moved": part}));
                }
                l.location = to.into();
            }
            if !p["expires"].is_null() {
                l.expires = Some(field(p, "expires")?);
            }
            if let Some(c) = p["certain"].as_bool() {
                l.certain = c;
            }
            let mut d = serde_json::to_value(&l)?;
            d.as_object_mut().unwrap().remove("qty");
            sqlx::query("update lots set data=$2, version=version+1 where id=$1").bind(id).bind(d).execute(&mut *db).await?;
            changed(db, hh, "voorraad", &id.to_string()).await?;
            Ok(json!({"id": id}))
        }
        "partij_toevoegen" => {
            let mut l: Lot = serde_json::from_value(p.clone())?;
            if l.qty <= 0 {
                return Err(invalid("qty", "Vul een hoeveelheid in."));
            }
            if l.group.is_empty() {
                return Err(invalid("group", "Kies een product."));
            }
            l.id = e.event_id;
            if l.pack_size == 0 {
                l.pack_size = l.qty;
            }
            db::add_lot(db, hh, &l, "handmatig", &e.event_id.to_string()).await?;
            Ok(json!({"id": l.id}))
        }
        // F064, F013, F077: koken verbruikt voorraad en legt bakjes apart weg.
        "gekookt" => {
            let date: NaiveDate = field(p, "date")?;
            let rid: String = field(p, "recipe_id")?;
            let r = w.recipe(&rid).ok_or_else(|| not_found("Recept"))?.clone();
            let mut d = w.dinner(date, &schedule::day(&w.settings, &w.overrides, date), &r);
            let from_plan = sqlx::query_scalar::<_, Value>("select d from plans, jsonb_array_elements(advice->'plans') sp, jsonb_array_elements(sp->'dinners') d where household_id=$1 and status='actief' and (sp->>'store_id')::uuid = store_id and d->>'date' = $2 and d->>'recipe_id' = $3 limit 1")
                .bind(hh).bind(date.to_string()).bind(&rid).fetch_optional(&mut *db).await?;
            if let Some(v) = from_plan {
                d = serde_json::from_value(v)?;
            }
            let key = format!("gekookt:{date}:{rid}");
            let n = sqlx::query("insert into cooked (household_id, recipe_id, date) values ($1,$2,$3) on conflict do nothing").bind(hh).bind(&rid).bind(date).execute(&mut *db).await?.rows_affected();
            if n == 0 {
                return Ok(json!({"al_geboekt": true}));
            }
            let mut short = vec![];
            // Een vervanger die voor dit gerecht is gepland of gekocht, gaat in plaats van het origineel van de voorraad af.
            let used: Vec<String> = sqlx::query_scalar(
                "select l->>'group' from (
                   select jsonb_array_elements(sp->'lines') l from plans, jsonb_array_elements(advice->'plans') sp where household_id=$1 and status='actief' and (sp->>'store_id')::uuid = store_id and shop_date > $2 - 8 and shop_date <= $2
                   union all select i.line from trip_items i join trips t on t.id=i.trip_id where i.household_id=$1 and t.shop_date > $2 - 8 and t.shop_date <= $2) x
                 where exists(select 1 from jsonb_array_elements(l->'uses') y where y->>'date' = $2::text and y->>'label' = $3)")
                .bind(hh).bind(date).bind(&d.name).fetch_all(&mut *db).await?;
            for a in w.dinner_amounts(&d) {
                let mut left = service::consume(db, hh, &a.slug, a.qty, w, &key).await?;
                let ing = w.ing(&a.slug);
                for g in ing.subs.iter().filter(|g| used.contains(g) && w.ing(g).unit == ing.unit) {
                    if left > 0 {
                        left = service::consume(db, hh, g, left, w, &key).await?;
                    }
                }
                if left > 0 {
                    short.push(json!({"group": a.slug, "qty": left}));
                }
            }
            for (n, loc, what) in [(d.lunchbox, "koelkast", "Lunch"), (d.freeze, "vriezer", "Ingevroren")] {
                if n > 0 {
                    let l = Lot {
                        id: Uuid::new_v4(),
                        group: format!("portie:{rid}"),
                        name: format!("{what}: {}", r.name),
                        qty: n as i64 * 1000,
                        unit: Unit::Piece,
                        pack_size: 1000,
                        location: loc.into(),
                        certain: true,
                        expires: Some(date + chrono::Days::new(if loc == "vriezer" { 90 } else { 2 })),
                        ..Default::default()
                    };
                    db::add_lot(db, hh, &l, "gekookt", &key).await?;
                }
            }
            Ok(json!({"tekort": short}))
        }
        "portie_eten" => {
            let id = e.entity_id.ok_or_else(|| invalid("entity_id", "Portie ontbreekt."))?;
            let l = db::lots(&mut *db, hh).await?.into_iter().find(|l| l.id == id && l.group.starts_with("portie:")).ok_or_else(|| ApiError::new(409, "portie_op", "Deze portie is al gebruikt."))?;
            db::move_lot(db, hh, id, &l.group, -1000, "gegeten", &e.event_id.to_string()).await?;
            Ok(json!({"left": l.qty - 1000}))
        }
        "beoordelen" => {
            let eater: Uuid = field(p, "eater_id")?;
            let rid: String = field(p, "recipe_id")?;
            if w.eater(eater).is_none() {
                return Err(not_found("Eter"));
            }
            if p["rating"].is_null() {
                sqlx::query("delete from ratings where household_id=$1 and eater_id=$2 and recipe_id=$3").bind(hh).bind(eater).bind(&rid).execute(&mut *db).await?;
            } else {
                let _: Rating = field(p, "rating")?;
                sqlx::query("insert into ratings values ($1,$2,$3,$4) on conflict (household_id, eater_id, recipe_id) do update set rating=excluded.rating").bind(hh).bind(eater).bind(&rid).bind(p["rating"].as_str()).execute(&mut *db).await?;
            }
            changed(db, hh, "beoordeling", &rid).await?;
            Ok(json!({}))
        }
        x => Err(invalid("operation", format!("Onbekende bewerking '{x}'."))),
    }
}

/// Voegt een behoefte toe aan een lopende ronde; een open regel met hetzelfde product wordt opgehoogd.
async fn add_to_trip(db: &mut PgConnection, hh: Uuid, trip: Uuid, x: &ExtraNeed, w: &planner::World) -> Res<Value> {
    let t = load_trip(db, hh, trip).await?;
    let mut w2 = w.clone();
    service::only_dinners(&mut w2);
    w2.extras = vec![x.clone()];
    w2.lots.clear();
    let sp = planner::price_menu(&w2, &t.store, t.shop_date, &[]);
    let l = sp.lines.into_iter().next().ok_or_else(|| invalid("text", "Kon dit niet toevoegen."))?;
    if let Some(i) = t.items.iter().find(|i| i.line.product_id == l.product_id && l.product_id.is_some() && i.state == "open") {
        let mut i = i.clone();
        i.count += l.count;
        i.line.uses.extend(l.uses);
        return set_item(db, hh, &i).await;
    }
    let id = Uuid::new_v4();
    sqlx::query("insert into trip_items (id, household_id, trip_id, line, count) values ($1,$2,$3,$4,$5)").bind(id).bind(hh).bind(trip).bind(serde_json::to_value(&l)?).bind(l.count.max(1)).execute(&mut *db).await?;
    changed(db, hh, "regel", &id.to_string()).await?;
    Ok(json!({"id": id, "name": l.name, "quality": l.quality}))
}
