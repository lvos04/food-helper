//! Geplande taken. Iedere taak heeft een unieke sleutel, dus een herstart of klokwissel geeft geen dubbele uitvoering.
use crate::domain::{planner, schedule, *};
use crate::service::{self, *};
use crate::{db, sources, App, Res};
use chrono::{DateTime, Days, Duration, NaiveDate, TimeZone, Utc};
use serde_json::{json, Value};
use std::future::Future;
use uuid::Uuid;

/// Voert een taak hooguit één keer uit per sleutel; een mislukte taak mag opnieuw.
pub async fn once<F: Future<Output = Res<Value>>>(app: &App, hh: Option<Uuid>, kind: &str, key: &str, f: impl FnOnce() -> F) -> Res<bool> {
    let id = Uuid::new_v4();
    let got: Option<Uuid> = sqlx::query_scalar(
        "insert into jobs (id, household_id, kind, dedupe, status) values ($1,$2,$3,$4,'bezig')
         on conflict (coalesce(household_id, '00000000-0000-0000-0000-000000000000'::uuid), kind, dedupe)
         do update set status='bezig', at=now(), error=null where jobs.status='mislukt' and jobs.at < now() - interval '10 minutes' or jobs.status='bezig' and jobs.at < now() - interval '30 minutes'
         returning id",
    )
    .bind(id).bind(hh).bind(kind).bind(key).fetch_optional(&app.db).await?;
    let Some(id) = got else { return Ok(false) };
    match f().await {
        Ok(v) => sqlx::query("update jobs set status='klaar', result=$2 where id=$1").bind(id).bind(v).execute(&app.db).await?,
        Err(e) => {
            tracing::warn!("taak {kind} mislukt: {}", e.message);
            sqlx::query("update jobs set status='mislukt', error=$2 where id=$1").bind(id).bind(&e.message).execute(&app.db).await?
        }
    };
    Ok(true)
}

/// Alleen accounts met meldingen aan. Leden staan standaard uit. F096
pub async fn notify(app: &App, hh: Uuid, key: &str, title: &str, body: &str, due: DateTime<Utc>) -> Res<()> {
    sqlx::query("insert into notifications (id, household_id, user_id, dedupe, title, body, due_at) select gen_random_uuid(), $1, id, $2, $3, $4, $5 from users where household_id=$1 and notify on conflict do nothing")
        .bind(hh).bind(key).bind(title).bind(body).bind(due).execute(&app.db).await?;
    Ok(())
}

pub async fn plan_notifications(app: &App, hh: Uuid, p: &Plan, now: DateTime<Utc>) -> Res<()> {
    if p.reason != "automatisch" || p.demo {
        return Ok(());
    }
    let (s, _) = db::settings(&app.db, hh).await?;
    let Some(c) = p.chosen() else { return Ok(()) };
    let tip = stock_tips(app, hh, now).await?.into_iter().find(|t| t.store_id == c.store_id).map(|t| format!(" Voorraadtip: {}x {} ({}% goedkoper).", t.count, t.name, t.percent)).unwrap_or_default();
    // F098: bij een probleem precies één aanbevolen oplossing.
    let (title, body) = if let Some(x) = &c.shortage {
        (format!("Boodschappen {} boven budget", fmt_eur(x.cents)), x.solution.clone().unwrap_or("Er is geen goedkopere week gevonden. Verhoog het bedrag of sla een dag over.".into()))
    } else if p.advice.winner.is_none() {
        ("Weekmenu klaar, prijzen controleren".into(), format!("{} De planning gaat door met {}.", p.advice.reason, c.store_name))
    } else {
        (format!("Weekmenu klaar: {}", c.store_name), format!("{} gerechten, verwacht {} op {}.{tip}", c.dinners.len(), fmt_eur(c.checkout_cents), planner::nl_date(p.shop_date)))
    };
    notify(app, hh, &format!("plan:{}", p.shop_date), &title, &body, schedule::after_quiet(&s, now)).await
}

fn local(s: &Settings, d: NaiveDate, hm: &str) -> Option<DateTime<Utc>> {
    let t = chrono::NaiveTime::parse_from_str(hm, "%H:%M").ok()?;
    tz(s).from_local_datetime(&d.and_time(t)).earliest().map(|x| x.with_timezone(&Utc))
}

/// Wat een dag eerder uit de vriezer moet: een ingevroren portie, of vlees, vis en vega dat alleen in de vriezer ligt.
fn thaw(w: &planner::World, d: &planner::Dinner) -> Option<String> {
    let frozen = |g: &str| { let l: Vec<&Lot> = w.lots.iter().filter(|l| l.group == g && l.qty > 0).collect(); !l.is_empty() && l.iter().all(|l| l.location == "vriezer") };
    if d.from_stock {
        return w.lots.iter().any(|l| l.location == "vriezer" && l.qty > 0 && (l.group == format!("portie:{}", d.recipe_id) || l.name.contains(&d.name))).then(|| "Haal de ingevroren porties uit de vriezer en laat ze in de koelkast ontdooien.".into());
    }
    let names: Vec<String> = w.recipe(&d.recipe_id)?.ingredients.iter().map(|a| w.ing(&a.slug)).filter(|i| ["vlees", "vis", "vega"].contains(&i.category.as_str()) && frozen(&i.slug)).map(|i| i.name.to_lowercase()).collect();
    (!names.is_empty()).then(|| format!("Haal {} uit de vriezer en laat het in de koelkast ontdooien.", names.join(" en ")))
}

/// F080 en aanvullende eis: vooraf ontdooien en 'nu beginnen met koken'.
async fn reminders(app: &App, hh: Uuid, s: &Settings, now: DateTime<Utc>) -> Res<()> {
    let day = today(s, now);
    let Some(p) = current_plan(app, hh, day).await?.filter(|p| !p.demo) else { return Ok(()) };
    let Some(c) = p.chosen() else { return Ok(()) };
    let w = db::world(&app.db, hh, now, p.shop_date).await?;
    let mut keep: Vec<String> = vec![];
    for d in c.dinners.iter().filter(|d| d.date == day || d.date == day + Days::new(1)) {
        let start = d.shares.iter().filter_map(|x| x.start_cooking.clone()).min();
        if d.date == day {
            if let Some(at) = start.as_ref().and_then(|t| local(s, day, t)) {
                if at > now - Duration::minutes(30) {
                    keep.push(format!("koken:{}:{}:{}", d.date, d.recipe_id, start.as_deref().unwrap_or("")));
                    notify(app, hh, keep.last().unwrap(), &format!("Begin met koken: {}", d.name), &format!("{} minuten.", d.minutes), at).await?;
                }
            }
        }
        let ahead = w.recipe(&d.recipe_id).and_then(|r| r.prep_ahead.clone()).or_else(|| thaw(&w, d));
        if let Some(x) = ahead {
            let at = local(s, d.date - Days::new(1), "20:00").unwrap_or(now);
            if at <= now + Duration::hours(24) && at > now - Duration::hours(12) {
                keep.push(format!("vooraf:{}:{}", d.date, d.recipe_id));
                notify(app, hh, keep.last().unwrap(), &format!("Voor {}: {}", planner::nl_date(d.date), d.name), x.trim_start_matches("vooraf:"), schedule::after_quiet(s, at)).await?;
            }
        }
    }
    // Is het gerecht verplaatst of gewisseld, dan vervalt de oude herinnering.
    sqlx::query("delete from notifications where household_id=$1 and delivered_at is null and due_at > $2 and (dedupe like 'koken:%' or dedupe like 'vooraf:%') and not dedupe = any($3)")
        .bind(hh).bind(now).bind(&keep).execute(&app.db).await?;
    Ok(())
}

/// Na nieuwe prijzen: hetzelfde menu herprijzen en echte aanbiedingen melden. F031
pub async fn after_prices(app: &App, hh: Uuid, now: DateTime<Utc>) -> Res<()> {
    let (s, _) = db::settings(&app.db, hh).await?;
    let shop = coming_shop(&app.db, hh, &s, today(&s, now)).await?;
    if let Some(p) = plan_for(app, hh, shop).await? {
        if service::open_trip(app, hh).await?.is_none() {
            reprice(app, hh, &p, now, "nieuwe prijzen", |_, _| Ok(())).await?;
        }
    }
    offer_alerts(app, hh, &s, shop, now).await
}

pub async fn history(app: &App, hh: Uuid, product: Uuid) -> Res<Vec<(DateTime<Utc>, i64, bool)>> {
    Ok(sqlx::query_as("select observed_at, cents, regular from prices where household_id=$1 and product_id=$2 order by observed_at").bind(hh).bind(product).fetch_all(&app.db).await?)
}

pub async fn offer_alerts(app: &App, hh: Uuid, s: &Settings, shop: NaiveDate, now: DateTime<Utc>) -> Res<()> {
    let w = db::world(&app.db, hh, now, shop).await?;
    let profiles: Vec<Uuid> = w.eaters.iter().map(|e| e.id).collect();
    for f in &w.favs {
        for p in w.products.iter().filter(|p| planner::variant_ok(f, p)) {
            let Some(price) = p.price_cents else { continue };
            let Some(st) = w.stores.iter().find(|x| x.active && x.chain == p.chain) else { continue };
            let ctx = pricing::Ctx { date: shop, store: st, cards: &w.settings.cards, profiles: &profiles };
            for o in w.offers.iter().filter(|o| o.product_ids.contains(&p.id) && pricing::applies(o, &ctx)) {
                let n = match o.kind {
                    OfferKind::NForPrice { n, .. } | OfferKind::BuyNPayM { n, .. } => n,
                    OfferKind::SecondHalf => 2,
                    _ => 1,
                };
                let each = (price * n - pricing::discount(&o.kind, o.max_items, &vec![price; n as usize])) / n.max(1);
                let normal = pricing::median_regular(&history(app, hh, p.id).await?, now);
                if normal.is_some_and(|m| each < m) {
                    let body = format!("{} bij {}: {} per stuk, normaal {}.", p.name, st.name, fmt_eur(each), fmt_eur(normal.unwrap()));
                    notify(app, hh, &format!("actie:{}", o.id), "Favoriet echt goedkoper", &body, schedule::after_quiet(s, now)).await?;
                }
            }
        }
    }
    Ok(())
}

/// Normale prijs per product: mediaan van minstens vier waarnemingen in de laatste vier weken.
pub async fn normal_prices(app: &App, hh: Uuid, now: DateTime<Utc>) -> Res<std::collections::BTreeMap<Uuid, i64>> {
    let rows: Vec<(Uuid, i64)> = sqlx::query_as("select product_id, percentile_disc(0.5) within group (order by cents) from prices where household_id=$1 and regular and observed_at > $2 - interval '28 days' and observed_at <= $2 group by 1 having count(*) >= 4")
        .bind(hh).bind(now).fetch_all(&app.db).await?;
    Ok(rows.into_iter().collect())
}
pub async fn stock_tips(app: &App, hh: Uuid, now: DateTime<Utc>) -> Res<Vec<stock::StockTip>> {
    let (s, _) = db::settings(&app.db, hh).await?;
    let shop = coming_shop(&app.db, hh, &s, today(&s, now)).await?;
    let w = db::world(&app.db, hh, now, shop).await?;
    let normal = normal_prices(app, hh, now).await?;
    let bought: Vec<String> = sqlx::query_scalar("select distinct product_group from movements where household_id=$1 and reason='gekocht'").bind(hh).fetch_all(&app.db).await?;
    // Wat al als tip op de lijst staat, niet nog eens aanraden.
    let taken: Vec<String> = w.extras.iter().filter(|x| x.origin == "voorraadtip").map(|x| x.group.clone()).collect();
    let mut t = stock::tips(&w, shop, &normal, &bought.into_iter().collect(), 5);
    t.retain(|x| !taken.contains(&x.group));
    Ok(t)
}

/// Eén ronde van de planner. Gemiste taken worden na een herstart alsnog gedaan.
pub async fn tick(app: &App, now: DateTime<Utc>) -> Res<()> {
    let hhs: Vec<Uuid> = sqlx::query_scalar("select id from households").fetch_all(&app.db).await?;
    let day_key = now.with_timezone(&chrono_tz::Europe::Amsterdam).format("%Y-%m-%d").to_string();
    let mut wanted = vec![];
    for hh in &hhs {
        let (s, _) = db::settings(&app.db, *hh).await?;
        if *s.integrations.get("checkjebon").unwrap_or(&false) {
            wanted.push(*hh);
        }
    }
    if !wanted.is_empty() {
        once(app, None, "bron", &format!("checkjebon:{day_key}"), || async {
            match sources::fetch_checkjebon(app).await {
                Ok((n, at)) => {
                    for hh in &wanted {
                        sources::apply_checkjebon(app, *hh, now).await?;
                    }
                    Ok(json!({"items": n, "observed_at": at}))
                }
                Err(e) => {
                    for hh in &wanted {
                        sources::status(app, *hh, "Checkjebon", Err(e.clone())).await?;
                    }
                    Err(crate::ApiError::new(502, "bron", e))
                }
            }
        })
        .await?;
    }
    for hh in hhs {
        if let Err(e) = household(app, hh, now).await {
            tracing::error!("huishouden: {}", e.message);
        }
    }
    let h: u32 = now.with_timezone(&chrono_tz::Europe::Amsterdam).format("%H").to_string().parse().unwrap_or(0);
    // Een lege installatie heeft niets te bewaren.
    if h >= 3 && sqlx::query_scalar::<_, bool>("select exists(select 1 from users)").fetch_one(&app.db).await? {
        once(app, None, "backup", &day_key, || async { crate::backup::run(app, true).await }).await?;
    }
    sqlx::query("delete from sessions where expires_at < now()").execute(&app.db).await?;
    sqlx::query("delete from codes where expires_at < now() - interval '1 day'").execute(&app.db).await?;
    Ok(())
}

async fn household(app: &App, hh: Uuid, now: DateTime<Utc>) -> Res<()> {
    let (s, _) = db::settings(&app.db, hh).await?;
    let day = today(&s, now);
    let shop = next_shop(&s, day);
    // F097: zonder reactie gaat de planning door met de bekende voorkeuren.
    let ready: bool = sqlx::query_scalar("select exists(select 1 from docs where household_id=$1 and kind='winkel' and (data->>'active')::bool) and exists(select 1 from docs where household_id=$1 and kind='eter')").bind(hh).fetch_one(&app.db).await?;
    if ready && now >= plan_moment(&s, shop) {
        once(app, Some(hh), "plan", &shop.to_string(), || async {
            let p = make_plan(app, hh, shop, now, "automatisch").await?;
            Ok(json!({"plan_id": p.id}))
        })
        .await?;
    }
    if let Some(v) = s.vacation.as_ref().filter(|v| v.return_list_day == day && !v.items.is_empty()) {
        let at = schedule::after_quiet(&s, now);
        notify(app, hh, &format!("thuis:{}", v.to), "Lijst voor thuiskomst", &v.items.join(", "), at).await?;
    }
    if !schedule::on_vacation(&s, day) {
        reminders(app, hh, &s, now).await?;
    }
    if *s.integrations.get("hub").unwrap_or(&false) {
        crate::v3::heartbeat(app, now).await;
    }
    Ok(())
}

pub async fn run(app: App) {
    let mut t = tokio::time::interval(std::time::Duration::from_secs(60));
    t.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        t.tick().await;
        if let Err(e) = tick(&app, Utc::now()).await {
            tracing::error!("planner: {}", e.message);
        }
    }
}

/// Los van de planner, want bladeren door duizenden aanbiedingen duurt minuten en mag geen herinnering ophouden.
pub async fn run_offers(app: App) {
    let mut t = tokio::time::interval(std::time::Duration::from_secs(60));
    t.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        t.tick().await;
        if let Err(e) = crate::prijsprofeet::tick(&app, Utc::now()).await {
            tracing::error!("aanbiedingen: {}", e.message);
        }
    }
}
