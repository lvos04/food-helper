//! HTTP-laag: accounts, API v1, webbeheer en gezondheid.
use crate::db::{self, changed};
use crate::domain::{catalog::{self, ALLERGENS}, planner, pricing, schedule, text, *};
use crate::events::{handle, Event};
use crate::service::*;
use crate::{ai, backup, invalid, jobs, not_found, prijsprofeet, sources, v3, ApiError, App, Res};
use argon2::{password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString}, Argon2};
use axum::extract::{ConnectInfo, DefaultBodyLimit, FromRequestParts, Path, Query, State};
use axum::http::{header, request::Parts, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Days, NaiveDate, Utc};
use rand::Rng;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::Row;
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use uuid::Uuid;

type J = Res<Json<Value>>;
type S = State<App>;

// ---------- Accounts ----------

#[derive(Debug, Clone)]
pub struct User {
    pub id: Uuid,
    pub hh: Uuid,
    pub name: String,
    pub admin: bool,
    pub kitchen: bool,
    pub eater: Option<Uuid>,
}
impl User {
    fn admin(&self) -> Res<()> {
        if self.admin { Ok(()) } else { Err(ApiError::new(403, "geen_rechten", "Alleen de beheerder kan dit wijzigen.")) }
    }
}

fn hash(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}
fn cookie(h: &HeaderMap) -> Option<&str> {
    h.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).find_map(|c| c.trim().strip_prefix("lfm="))
}

async fn authenticate(p: &Parts, app: &App) -> Res<User> {
    let no = || ApiError::new(401, "niet_aangemeld", "Meld je opnieuw aan.");
    let bearer = p.headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));
    let token = match bearer {
        Some(t) => t,
        None => {
            // Bescherming tegen verzoeken vanaf een andere site.
            if p.method != Method::GET && p.headers.get("x-lfm").is_none() {
                return Err(ApiError::new(403, "herkomst", "Verzoek geweigerd."));
            }
            cookie(&p.headers).ok_or_else(no)?
        }
    };
    let r = sqlx::query("select u.*, s.scope from sessions s join users u on u.id=s.user_id where s.token_hash=$1 and s.expires_at > now()").bind(hash(token)).fetch_optional(&app.db).await?.ok_or_else(no)?;
    Ok(User { id: r.get("id"), hh: r.get("household_id"), name: r.get("username"), admin: r.get::<String, _>("role") == "beheerder", kitchen: r.get::<String, _>("scope") == "keuken", eater: r.get("eater_id") })
}
impl FromRequestParts<App> for User {
    type Rejection = ApiError;
    async fn from_request_parts(p: &mut Parts, app: &App) -> Res<Self> {
        let u = authenticate(p, app).await?;
        if u.kitchen {
            return Err(ApiError::new(403, "alleen_keuken", "Dit scherm mag alleen het keukenoverzicht lezen."));
        }
        Ok(u)
    }
}
struct Kitchen(User);
impl FromRequestParts<App> for Kitchen {
    type Rejection = ApiError;
    async fn from_request_parts(p: &mut Parts, app: &App) -> Res<Self> {
        Ok(Kitchen(authenticate(p, app).await?))
    }
}

/// Vijf mislukte pogingen per naam of adres, daarna een kwartier wachten.
fn throttle(key: &str, failed: Option<bool>) -> Res<()> {
    static T: Mutex<Option<HashMap<String, (u32, Instant)>>> = Mutex::new(None);
    let mut g = T.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    m.retain(|_, v| v.1.elapsed() < Duration::from_secs(900));
    match failed {
        None if m.get(key).is_some_and(|v| v.0 >= 5) => return Err(ApiError::new(429, "te_vaak", "Te veel pogingen. Wacht een kwartier.")),
        Some(true) => {
            let e = m.entry(key.into()).or_insert((0, Instant::now()));
            *e = (e.0 + 1, Instant::now());
        }
        Some(false) => {
            m.remove(key);
        }
        _ => {}
    }
    Ok(())
}

async fn new_password(p: String) -> Res<String> {
    if p.chars().count() < 10 {
        return Err(invalid("password", "Kies een wachtwoord van minstens 10 tekens."));
    }
    tokio::task::spawn_blocking(move || Argon2::default().hash_password(p.as_bytes(), &SaltString::generate(&mut OsRng)).map(|h| h.to_string())).await.ok().and_then(Result::ok).ok_or_else(|| ApiError::new(500, "wachtwoord", "Wachtwoord niet opgeslagen."))
}
async fn check_password(stored: String, p: String) -> bool {
    tokio::task::spawn_blocking(move || PasswordHash::new(&stored).is_ok_and(|h| Argon2::default().verify_password(p.as_bytes(), &h).is_ok())).await.unwrap_or(false)
}
fn random(n: usize) -> String {
    // Zonder tekens die op elkaar lijken.
    let mut r = rand::rngs::OsRng;
    (0..n).map(|_| b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789"[r.gen_range(0..32)] as char).collect()
}
fn username(s: &str) -> Res<String> {
    let s = s.trim();
    if !(2..=40).contains(&s.chars().count()) {
        return Err(invalid("username", "Kies een naam van 2 tot 40 tekens."));
    }
    Ok(s.into())
}

async fn session(app: &App, user: Uuid, scope: &str, label: &str, days: f64) -> Res<String> {
    let t = random(40);
    sqlx::query("insert into sessions (token_hash, user_id, scope, label, expires_at) values ($1,$2,$3,$4, now() + $5 * interval '1 day')").bind(hash(&t)).bind(user).bind(scope).bind(label).bind(days).execute(&app.db).await?;
    Ok(t)
}
fn https(h: &HeaderMap) -> bool {
    h.get("x-forwarded-proto").is_some_and(|v| v == "https")
}
fn with_cookie(h: &HeaderMap, token: &str, body: Value) -> Response {
    let c = format!("lfm={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}{}", if token.is_empty() { 0 } else { 2_592_000 }, if https(h) { "; Secure" } else { "" });
    ([(header::SET_COOKIE, c)], Json(body)).into_response()
}

async fn new_code(app: &App, kind: &str, hh: Option<Uuid>, user: Option<Uuid>, minutes: i32) -> Res<String> {
    let c = random(8);
    sqlx::query("insert into codes (code_hash, kind, household_id, user_id, expires_at) values ($1,$2,$3,$4, now() + $5 * interval '1 minute')").bind(hash(&c)).bind(kind).bind(hh).bind(user).bind(minutes).execute(&app.db).await?;
    Ok(format!("{}-{}", &c[..4], &c[4..]))
}
async fn take_code(tx: &mut sqlx::PgConnection, kind: &str, code: &str) -> Res<(Option<Uuid>, Option<Uuid>)> {
    let c: String = code.to_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let r = sqlx::query("update codes set used_at=now() where code_hash=$1 and kind=$2 and used_at is null and expires_at > now() returning household_id, user_id").bind(hash(&c)).bind(kind).fetch_optional(tx).await?
        .ok_or_else(|| ApiError::new(403, "code_ongeldig", "Deze code klopt niet of is verlopen."))?;
    Ok((r.get(0), r.get(1)))
}

/// Eenmalige installatiecode voor een lege installatie; staat alleen in het lokale logboek en het databestand.
pub async fn setup_code(app: &App) -> Res<Option<String>> {
    if sqlx::query_scalar::<_, i64>("select count(*) from users").fetch_one(&app.db).await? > 0 {
        let _ = std::fs::remove_file(app.cfg.data_dir.join("config/installatiecode.txt"));
        return Ok(None);
    }
    sqlx::query("delete from codes where kind='installatie'").execute(&app.db).await?;
    let c = new_code(app, "installatie", None, None, 60 * 24 * 7).await?;
    let d = app.cfg.data_dir.join("config");
    if std::fs::create_dir_all(&d).and_then(|_| std::fs::write(d.join("installatiecode.txt"), format!("{c}\n"))).is_err() {
        tracing::warn!("installatiecode niet naar bestand geschreven");
    }
    Ok(Some(c))
}

async fn create_household(tx: &mut sqlx::PgConnection, name: &str) -> Res<Uuid> {
    let hh = Uuid::new_v4();
    let mut s = Settings::default();
    s.integrations.insert("checkjebon".into(), true);
    s.integrations.insert("prijsprofeet".into(), true);
    sqlx::query("insert into households (id, name, settings) values ($1,$2,$3)").bind(hh).bind(name).bind(serde_json::to_value(&s)?).execute(&mut *tx).await?;
    // Voorgesteld in de opdracht: twee eters. Dieetregels blijven onbevestigd.
    for n in ["Eter 1", "Eter 2"] {
        let e = Eater { id: Uuid::new_v4(), name: n.into(), portion_pct: 100, ..Default::default() };
        db::put_doc(tx, hh, "eter", e.id, &e, None).await?;
    }
    Ok(hh)
}
async fn create_user(tx: &mut sqlx::PgConnection, hh: Uuid, name: &str, pass: &str, role: &str, notify: bool) -> Res<Uuid> {
    let id = Uuid::new_v4();
    let n = sqlx::query("insert into users (id, household_id, username, pass_hash, role, notify) values ($1,$2,$3,$4,$5,$6) on conflict do nothing").bind(id).bind(hh).bind(name).bind(pass).bind(role).bind(notify).execute(tx).await?.rows_affected();
    if n == 0 {
        return Err(ApiError::new(409, "naam_bezet", "Deze gebruikersnaam bestaat al."));
    }
    Ok(id)
}

#[derive(Deserialize)]
struct Setup {
    code: String,
    username: String,
    password: String,
    #[serde(default)]
    household: String,
    #[serde(default)]
    client: String,
}
async fn setup_status(State(app): S) -> J {
    let n: i64 = sqlx::query_scalar("select count(*) from users").fetch_one(&app.db).await?;
    Ok(Json(json!({"needed": n == 0, "version": env!("CARGO_PKG_VERSION")})))
}
async fn setup(State(app): S, ConnectInfo(ip): ConnectInfo<std::net::SocketAddr>, h: HeaderMap, Json(b): Json<Setup>) -> Res<Response> {
    let k = format!("code:{}", ip.ip());
    throttle(&k, None)?;
    let name = username(&b.username)?;
    let pass = new_password(b.password).await?;
    let mut tx = app.db.begin().await?;
    if let Err(e) = take_code(&mut tx, "installatie", &b.code).await {
        throttle(&k, Some(true))?;
        return Err(e);
    }
    let hh = create_household(&mut tx, if b.household.trim().is_empty() { "Thuis" } else { b.household.trim() }).await?;
    let id = create_user(&mut tx, hh, &name, &pass, "beheerder", true).await?;
    tx.commit().await?;
    let _ = std::fs::remove_file(app.cfg.data_dir.join("config/installatiecode.txt"));
    finish_login(&app, &h, id, &b.client).await
}
async fn finish_login(app: &App, h: &HeaderMap, id: Uuid, client: &str) -> Res<Response> {
    if client == "android" {
        let t = session(app, id, "volledig", "android", 365.0).await?;
        return Ok(Json(json!({"token": t})).into_response());
    }
    let t = session(app, id, "volledig", "web", 30.0).await?;
    Ok(with_cookie(h, &t, json!({"ok": true})))
}
#[derive(Deserialize)]
struct Login {
    username: String,
    password: String,
    #[serde(default)]
    client: String,
}
async fn login(State(app): S, ConnectInfo(ip): ConnectInfo<std::net::SocketAddr>, h: HeaderMap, Json(b): Json<Login>) -> Res<Response> {
    let keys = [format!("naam:{}", b.username.trim().to_lowercase()), format!("ip:{}", ip.ip())];
    throttle(&keys[0], None)?;
    let r = sqlx::query("select id, pass_hash from users where lower(username)=lower($1)").bind(b.username.trim()).fetch_optional(&app.db).await?;
    // Ook zonder account evenveel werk doen, zodat namen niet te raden zijn.
    static DUMMY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let stored = match &r {
        Some(r) => r.get::<String, _>(1),
        None => match DUMMY.get() {
            Some(d) => d.clone(),
            None => {
                let d = new_password(random(20)).await?;
                DUMMY.get_or_init(|| d).clone()
            }
        },
    };
    let ok = check_password(stored, b.password).await;
    match (r, ok) {
        (Some(r), true) => {
            throttle(&keys[0], Some(false))?;
            finish_login(&app, &h, r.get(0), &b.client).await
        }
        _ => {
            throttle(&keys[0], Some(true))?;
            Err(ApiError::new(401, "aanmelden", "Naam of wachtwoord klopt niet."))
        }
    }
}
async fn logout(State(app): S, h: HeaderMap, u: User) -> Res<Response> {
    let t = h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).or(cookie(&h)).unwrap_or("");
    sqlx::query("delete from sessions where token_hash=$1 and user_id=$2").bind(hash(t)).bind(u.id).execute(&app.db).await?;
    Ok(with_cookie(&h, "", json!({"ok": true})))
}
async fn me(State(app): S, u: User) -> J {
    let r = sqlx::query("select h.name, u.notify, u.external_sub is not null as hub from users u join households h on h.id=u.household_id where u.id=$1").bind(u.id).fetch_one(&app.db).await?;
    Ok(Json(json!({"id": u.id, "username": u.name, "role": if u.admin { "beheerder" } else { "lid" }, "household": r.get::<String,_>(0), "notify": r.get::<bool,_>(1), "hub_linked": r.get::<bool,_>(2), "eater_id": u.eater, "version": env!("CARGO_PKG_VERSION"), "credit": prijsprofeet::credit(&db::settings(&app.db, u.hh).await?.0)})))
}
#[derive(Deserialize)]
struct PassChange {
    old: String,
    new: String,
}
async fn change_password(State(app): S, u: User, Json(b): Json<PassChange>) -> J {
    let k = format!("naam:{}", u.name.to_lowercase());
    throttle(&k, None)?;
    let stored: String = sqlx::query_scalar("select pass_hash from users where id=$1").bind(u.id).fetch_one(&app.db).await?;
    if !check_password(stored, b.old).await {
        throttle(&k, Some(true))?;
        return Err(invalid("old", "Het huidige wachtwoord klopt niet."));
    }
    let p = new_password(b.new).await?;
    sqlx::query("update users set pass_hash=$2 where id=$1").bind(u.id).bind(p).execute(&app.db).await?;
    sqlx::query("delete from sessions where user_id=$1").bind(u.id).execute(&app.db).await?;
    Ok(Json(json!({"ok": true, "message": "Meld je op alle apparaten opnieuw aan."})))
}
pub async fn reset_password(db: &sqlx::PgPool, name: &str, pass: &str) -> Res<String> {
    let h = new_password(pass.into()).await?;
    let id: Uuid = sqlx::query_scalar("update users set pass_hash=$2 where lower(username)=lower($1) returning id").bind(name).bind(h).fetch_optional(db).await?.ok_or_else(|| not_found("Gebruiker"))?;
    sqlx::query("delete from sessions where user_id=$1").bind(id).execute(db).await?;
    Ok("Wachtwoord aangepast; alle apparaten zijn afgemeld.".into())
}
async fn users(State(app): S, u: User) -> J {
    u.admin()?;
    let rows = sqlx::query("select id, username, role, notify, eater_id from users where household_id=$1 order by created_at").bind(u.hh).fetch_all(&app.db).await?;
    Ok(Json(json!(rows.iter().map(|r| json!({"id": r.get::<Uuid,_>(0), "username": r.get::<String,_>(1), "role": r.get::<String,_>(2), "notify": r.get::<bool,_>(3), "eater_id": r.get::<Option<Uuid>,_>(4)})).collect::<Vec<_>>())))
}
#[derive(Deserialize)]
struct UserEdit {
    notify: bool,
    eater_id: Option<Uuid>,
}
async fn edit_user(State(app): S, u: User, Path(id): Path<Uuid>, Json(b): Json<UserEdit>) -> J {
    // De koppeling met een eter geeft recht op diens dieetregels; alleen de beheerder legt die.
    if id != u.id || b.eater_id != u.eater {
        u.admin()?;
    }
    if let Some(e) = b.eater_id {
        db::get_doc::<Value>(&app.db, u.hh, "eter", e).await?;
    }
    let n = sqlx::query("update users set notify=$3, eater_id=$4 where id=$1 and household_id=$2").bind(id).bind(u.hh).bind(b.notify).bind(b.eater_id).execute(&app.db).await?.rows_affected();
    if n == 0 { Err(not_found("Gebruiker")) } else { Ok(Json(json!({"ok": true}))) }
}
async fn delete_user(State(app): S, u: User, Path(id): Path<Uuid>) -> J {
    u.admin()?;
    if id == u.id {
        return Err(ApiError::new(409, "eigen_account", "Je kunt je eigen beheeraccount niet verwijderen."));
    }
    let n = sqlx::query("delete from users where id=$1 and household_id=$2").bind(id).bind(u.hh).execute(&app.db).await?.rows_affected();
    if n == 0 { Err(not_found("Gebruiker")) } else { Ok(Json(json!({"ok": true}))) }
}
#[derive(Deserialize)]
struct PairReq {
    #[serde(default)]
    url: String,
    user_id: Option<Uuid>,
}
/// Kortlevende QR of handmatige code voor de Android-app.
async fn pair(State(app): S, u: User, Json(b): Json<PairReq>) -> J {
    let who = b.user_id.unwrap_or(u.id);
    if who != u.id {
        u.admin()?;
        sqlx::query("select 1 from users where id=$1 and household_id=$2").bind(who).bind(u.hh).fetch_optional(&app.db).await?.ok_or_else(|| not_found("Gebruiker"))?;
    }
    let code = new_code(&app, "koppel", Some(u.hh), Some(who), 10).await?;
    let enc: String = b.url.bytes().map(|c| if c.is_ascii_alphanumeric() || b"-._~".contains(&c) { (c as char).to_string() } else { format!("%{c:02X}") }).collect();
    let link = format!("lfm://pair?url={enc}&code={code}");
    let svg = qrcode::QrCode::new(link.as_bytes()).map(|q| q.render::<qrcode::render::svg::Color>().min_dimensions(240, 240).build()).unwrap_or_default();
    Ok(Json(json!({"code": code, "minutes": 10, "link": link, "svg": svg})))
}
#[derive(Deserialize)]
struct Claim {
    code: String,
}
async fn pair_claim(State(app): S, ConnectInfo(ip): ConnectInfo<std::net::SocketAddr>, Json(b): Json<Claim>) -> J {
    let k = format!("code:{}", ip.ip());
    throttle(&k, None)?;
    let mut c = app.db.acquire().await?;
    match take_code(&mut c, "koppel", &b.code).await {
        Ok((_, Some(id))) => Ok(Json(json!({"token": session(&app, id, "volledig", "android", 365.0).await?}))),
        Ok(_) => Err(not_found("Gebruiker")),
        Err(e) => {
            throttle(&k, Some(true))?;
            Err(e)
        }
    }
}
#[derive(Deserialize)]
struct Invite {
    #[serde(default)]
    new_household: bool,
}
async fn invite(State(app): S, u: User, Json(b): Json<Invite>) -> J {
    u.admin()?;
    let c = new_code(&app, "uitnodiging", (!b.new_household).then_some(u.hh), None, 60 * 48).await?;
    Ok(Json(json!({"code": c, "hours": 48})))
}
/// Een lid krijgt volledige, vrijwillige toegang en standaard geen meldingen. F081/F096
async fn invite_accept(State(app): S, ConnectInfo(ip): ConnectInfo<std::net::SocketAddr>, h: HeaderMap, Json(b): Json<Setup>) -> Res<Response> {
    let k = format!("code:{}", ip.ip());
    throttle(&k, None)?;
    let name = username(&b.username)?;
    let pass = new_password(b.password).await?;
    let mut tx = app.db.begin().await?;
    let hh = match take_code(&mut tx, "uitnodiging", &b.code).await {
        Ok(x) => x.0,
        Err(e) => {
            throttle(&k, Some(true))?;
            return Err(e);
        }
    };
    let id = match hh {
        Some(hh) => create_user(&mut tx, hh, &name, &pass, "lid", false).await?,
        None => {
            let hh = create_household(&mut tx, if b.household.trim().is_empty() { "Thuis" } else { b.household.trim() }).await?;
            create_user(&mut tx, hh, &name, &pass, "beheerder", true).await?
        }
    };
    tx.commit().await?;
    finish_login(&app, &h, id, &b.client).await
}

// ---------- Instellingen en documenten ----------

async fn get_settings(State(app): S, u: User) -> J {
    let (s, v) = db::settings(&app.db, u.hh).await?;
    Ok(Json(json!({"data": s, "version": v})))
}
#[derive(Deserialize)]
struct Doc {
    data: Value,
    base_version: Option<i64>,
}
async fn put_settings(State(app): S, u: User, Json(b): Json<Doc>) -> J {
    u.admin()?;
    let mut n: Settings = serde_json::from_value(b.data)?;
    let hm = |f: &str, s: &str| chrono::NaiveTime::parse_from_str(s, "%H:%M").map(|_| ()).map_err(|_| invalid(f, "Vul een tijd in als UU:MM."));
    for (f, s) in [("plan_time", &n.plan_time), ("quiet_from", &n.quiet_from), ("quiet_to", &n.quiet_to), ("dinner_time", &n.dinner_time)] {
        hm(f, s)?;
    }
    if n.week_a.len() != 7 || n.week_b.as_ref().is_some_and(|w| w.len() != 7) {
        return Err(invalid("week_a", "Een weekschema heeft zeven dagen."));
    }
    if n.plan_weekday > 6 || n.shop_weekday > 6 {
        return Err(invalid("shop_weekday", "Onbekende weekdag."));
    }
    if n.timezone.parse::<chrono_tz::Tz>().is_err() {
        return Err(invalid("timezone", "Onbekende tijdzone."));
    }
    for (f, c) in [("budget_cents", n.budget_cents), ("month_budget_cents", n.month_budget_cents), ("stock_budget_cents", Some(n.stock_budget_cents)), ("surprise_cents", Some(n.surprise_cents)), ("ai.budget_cents", Some(n.ai.budget_cents)), ("second_store_min_cents", Some(n.second_store_min_cents)), ("stock_tip_max_packs", Some(n.stock_tip_max_packs)), ("stock_tip_pct", Some(n.stock_tip_pct))] {
        if c.is_some_and(|c| !(0..=10_000_000).contains(&c)) {
            return Err(invalid(f, "Dit bedrag of aantal kan niet."));
        }
    }
    if !["automatisch", "akkoord", "voorstellen"].contains(&n.publish_mode.as_str()) {
        return Err(invalid("publish_mode", "Onbekende keuze."));
    }
    let mut tx = app.db.begin().await?;
    let r = sqlx::query("select settings, settings_version from households where id=$1 for update").bind(u.hh).fetch_one(&mut *tx).await?;
    let old: Settings = serde_json::from_value(r.get(0))?;
    if b.base_version.is_some_and(|v| v != r.get::<i64, _>(1)) {
        return Err(ApiError::new(409, "conflict", "De instellingen zijn intussen aangepast.").with(json!({"huidig": old, "jouw": n, "version": r.get::<i64,_>(1)})));
    }
    // Alleen via de aparte bevestiging.
    n.hard_rules_confirmed = old.hard_rules_confirmed;
    if !n.calendar_consent {
        sqlx::query("delete from busy_times where household_id=$1").bind(u.hh).execute(&mut *tx).await?;
    }
    let v: i64 = sqlx::query_scalar("update households set settings=$2, settings_version=settings_version+1 where id=$1 returning settings_version").bind(u.hh).bind(serde_json::to_value(&n)?).fetch_one(&mut *tx).await?;
    changed(&mut *tx, u.hh, "instellingen", "").await?;
    tx.commit().await?;
    if *old.integrations.get("hub").unwrap_or(&false) && !*n.integrations.get("hub").unwrap_or(&false) {
        v3::drop_sessions(&app).await?;
    }
    if prijsprofeet::on(&old) != prijsprofeet::on(&n) {
        prijsprofeet::apply(&app, u.hh, Utc::now()).await?;
    }
    // Eet er op een dag iemand anders mee, dan gelden ook andere dieetregels.
    if old.week_a != n.week_a || old.week_b != n.week_b {
        recheck(&app, u.hh, Utc::now()).await?;
    }
    Ok(Json(json!({"version": v})))
}

/// Eén bewuste bevestiging van de harde regels van iedereen. 'Geen' is een keuze, geen standaard. F032
#[derive(Deserialize)]
struct Confirm {
    eaters: Vec<ConfirmEater>,
}
#[derive(Deserialize)]
struct ConfirmEater {
    id: Uuid,
    allergies: Vec<String>,
    diets: Vec<String>,
}
async fn confirm_rules(State(app): S, u: User, Json(b): Json<Confirm>) -> J {
    u.admin()?;
    let e: Vec<Eater> = db::docs(&app.db, u.hh, "eter").await?;
    let set = |v: &[String]| v.iter().cloned().collect::<std::collections::BTreeSet<_>>();
    if e.is_empty() || e.len() != b.eaters.len() || !e.iter().all(|x| b.eaters.iter().any(|y| y.id == x.id && set(&y.allergies) == set(&x.allergies) && set(&y.diets) == set(&x.diets))) {
        return Err(ApiError::new(409, "regels_gewijzigd", "De dieetregels zijn intussen anders. Controleer ze opnieuw."));
    }
    set_confirmed(&app, u.hh, true).await?;
    recheck(&app, u.hh, Utc::now()).await?;
    replan_quietly(&app, u.hh, "dieetregels bevestigd").await;
    Ok(Json(json!({"ok": true})))
}
async fn set_confirmed(app: &App, hh: Uuid, v: bool) -> Res<()> {
    sqlx::query("update households set settings = settings || jsonb_build_object('hard_rules_confirmed', $2::bool), settings_version=settings_version+1 where id=$1").bind(hh).bind(v).execute(&app.db).await?;
    changed(&app.db, hh, "instellingen", "").await
}
/// Herplannen na een wijziging. Lukt dat niet, dan blijft de wijziging zelf bewaard.
async fn replan_quietly(app: &App, hh: Uuid, reason: &str) {
    let r = async {
        let (s, _) = db::settings(&app.db, hh).await?;
        let shop = coming_shop(&app.db, hh, &s, today(&s, Utc::now())).await?;
        make_plan(app, hh, shop, Utc::now(), reason).await
    };
    if let Err(e) = r.await {
        tracing::info!("nog niet herpland: {}", e.message);
    }
}
async fn reprice_quietly(app: &App, hh: Uuid, reason: &str) {
    let r = async {
        let (s, _) = db::settings(&app.db, hh).await?;
        let shop = coming_shop(&app.db, hh, &s, today(&s, Utc::now())).await?;
        if open_trip(app, hh).await?.is_none() {
            if let Some(p) = plan_for(app, hh, shop).await? {
                reprice(app, hh, &p, Utc::now(), reason, |_, _| Ok(())).await?;
            }
        }
        Ok::<_, ApiError>(())
    };
    if let Err(e) = r.await {
        tracing::info!("nog niet herprijsd: {}", e.message);
    }
}

fn typed<T: serde::de::DeserializeOwned + serde::Serialize>(v: &Value) -> Res<(T, Value)> {
    let t: T = serde_json::from_value(v.clone())?;
    let v = serde_json::to_value(&t)?;
    Ok((t, v))
}
fn check_doc(kind: &str, v: &Value, w: &planner::World) -> Res<Value> {
    let neg = |f: &str, c: i64| if c < 0 { Err(invalid(f, "Dit kan niet negatief zijn.")) } else { Ok(()) };
    Ok(match kind {
        "eter" => {
            let (e, v) = typed::<Eater>(v)?;
            if e.name.trim().is_empty() {
                return Err(invalid("name", "Vul een naam in."));
            }
            if !(10..=400).contains(&e.portion_pct) {
                return Err(invalid("portion_pct", "Kies een portie van 10 tot 400 procent."));
            }
            if let Some(a) = e.allergies.iter().find(|a| !ALLERGENS.contains(&a.as_str())) {
                return Err(invalid("allergies", format!("Onbekend allergeen '{a}'.")));
            }
            if let Some(d) = e.diets.iter().find(|d| !["vegetarisch", "veganistisch", "pescotarisch", "halal"].contains(&d.as_str())) {
                return Err(invalid("diets", format!("Onbekende dieetregel '{d}'.")));
            }
            v
        }
        "winkel" => {
            let (s, v) = typed::<Store>(v)?;
            if s.chain.trim().is_empty() || s.name.trim().is_empty() {
                return Err(invalid("name", "Vul keten en naam in."));
            }
            neg("travel_cents", s.travel_cents.min(s.parking_cents).min(s.travel_minutes))?;
            if !s.opening.is_empty() && s.opening.len() != 7 {
                return Err(invalid("opening", "Vul zeven openingsdagen in of laat alles leeg."));
            }
            v
        }
        "favoriet" => {
            let (f, v) = typed::<Favourite>(v)?;
            if f.group.trim().is_empty() || f.name.trim().is_empty() {
                return Err(invalid("group", "Kies een product."));
            }
            if !(0..=50).contains(&f.packs) {
                return Err(invalid("packs", "Kies 0 tot 50 verpakkingen."));
            }
            neg("min_stock", f.min_stock.min(f.max_stock.unwrap_or(0)).min(f.pause_weeks).min(f.max_price.as_ref().map_or(0, |m| m.cents)))?;
            if f.eater.is_some_and(|e| w.eater(e).is_none()) {
                return Err(not_found("Eter"));
            }
            v
        }
        "actie" => {
            let (o, v) = typed::<Offer>(v)?;
            if o.valid_to < o.valid_from {
                return Err(invalid("valid_to", "De einddatum ligt vóór de begindatum."));
            }
            if o.product_ids.is_empty() || !o.product_ids.iter().all(|p| w.products.iter().any(|x| x.id == *p && x.chain == o.chain)) {
                return Err(invalid("product_ids", "Kies producten van deze winkel."));
            }
            let ok = match o.kind {
                OfferKind::UnitPrice { cents } => cents >= 0,
                OfferKind::PercentOff { pct } => (1..=100).contains(&pct),
                OfferKind::NForPrice { n, cents } => (1..=50).contains(&n) && cents >= 0,
                OfferKind::BuyNPayM { n, m } => m >= 0 && n > m && n <= 50,
                OfferKind::SecondHalf => true,
            };
            if !ok || o.max_items.is_some_and(|m| m <= 0) {
                return Err(invalid("kind", "Deze korting klopt niet."));
            }
            v
        }
        "recept" => {
            let (mut r, _) = typed::<Recipe>(&v["recipe"])?;
            let st = v["status"].as_str().unwrap_or("concept");
            if st == "actief" {
                catalog::lay_out(&mut r);
                catalog::validate(&r, &w.ings).map_err(|e| invalid("recipe", e))?;
            }
            if r.id.is_empty() || catalog::catalog().recipes.iter().any(|x| x.id == r.id) {
                r.id = format!("eigen-{}", Uuid::new_v4().simple());
            }
            json!({"status": if st == "actief" { "actief" } else { "concept" }, "recipe": r, "unclear": v["unclear"]})
        }
        "artikel" => {
            let (i, v) = typed::<Ingredient>(v)?;
            if i.slug.trim().is_empty() || i.name.trim().is_empty() {
                return Err(invalid("name", "Vul een naam in."));
            }
            if catalog::catalog().ingredients.contains_key(&i.slug) {
                return Err(ApiError::new(409, "bestaat_al", "Dit artikel bestaat al."));
            }
            v
        }
        "extra" => {
            let (x, mut o) = typed::<ExtraNeed>(v)?;
            neg("qty", x.qty.min(x.packs))?;
            let d: NaiveDate = serde_json::from_value(v["shop_date"].clone()).map_err(|_| invalid("shop_date", "Kies een aankoopdag."))?;
            o["shop_date"] = json!(d);
            o
        }
        "dag" => {
            let d: NaiveDate = serde_json::from_value(v["date"].clone()).map_err(|_| invalid("date", "Kies een datum."))?;
            check_date(d)?;
            let (t, _) = typed::<DayTemplate>(&v["day"])?;
            if t.guests.iter().any(|g| !(10..=400).contains(g)) || t.guests.len() > 40 || t.lunchbox > 20 || t.freeze > 40 {
                return Err(invalid("guests", "Kies maximaal 40 gasten met porties van 10 tot 400 procent."));
            }
            json!({"date": d, "day": t})
        }
        "suggestie" => {
            let t = v["text"].as_str().unwrap_or("").trim().to_string();
            if t.is_empty() || t.len() > 500 {
                return Err(invalid("text", "Schrijf een korte suggestie."));
            }
            json!({"text": t, "recipe_id": v["recipe_id"], "by": v["by"], "favourite": v["favourite"]})
        }
        _ => return Err(not_found("Soort")),
    })
}
async fn list_docs(State(app): S, u: User, Path(kind): Path<String>) -> J {
    let rows = sqlx::query("select data, version, id from docs where household_id=$1 and kind=$2 order by data->>'name', updated_at, id").bind(u.hh).bind(&kind).fetch_all(&app.db).await?;
    Ok(Json(json!(rows.iter().map(|r| json!({"id": r.get::<Uuid,_>(2), "data": r.get::<Value,_>(0), "version": r.get::<i64,_>(1)})).collect::<Vec<_>>())))
}
fn may_edit(u: &User, kind: &str, id: Uuid) -> Res<()> {
    match kind {
        "winkel" => u.admin(),
        "eter" if u.eater != Some(id) => u.admin(),
        _ => Ok(()),
    }
}
async fn world_now(app: &App, hh: Uuid) -> Res<planner::World> {
    let (s, _) = db::settings(&app.db, hh).await?;
    let now = Utc::now();
    let shop = coming_shop(&app.db, hh, &s, today(&s, now)).await?;
    db::world(&app.db, hh, now, shop).await
}
/// Elk eigen recept heeft een eigen nummer, en een onduidelijk ingrediënt moet eerst zijn opgelost.
async fn own_recipe(app: &App, hh: Uuid, id: Uuid, sent: &Value, v: &mut Value) -> Res<()> {
    let old: Option<Value> = sqlx::query_scalar("select data from docs where household_id=$1 and kind='recept' and id=$2").bind(hh).bind(id).fetch_optional(&app.db).await?;
    if sent.get("unclear").is_none_or(Value::is_null) {
        v["unclear"] = old.map_or(Value::Null, |o| o["unclear"].clone());
    }
    if let (true, Some(x)) = (v["status"] == "actief", v["unclear"].as_array().and_then(|l| l.first())) {
        return Err(invalid("unclear", format!("Los dit eerst op: {}", x.as_str().unwrap_or("onduidelijke regel"))));
    }
    let taken: bool = sqlx::query_scalar("select exists(select 1 from docs where household_id=$1 and kind='recept' and id<>$2 and data->'recipe'->>'id'=$3)").bind(hh).bind(id).bind(v["recipe"]["id"].as_str()).fetch_one(&app.db).await?;
    if taken {
        v["recipe"]["id"] = json!(format!("eigen-{}", Uuid::new_v4().simple()));
    }
    Ok(())
}
async fn put_doc(State(app): S, u: User, Path((kind, id)): Path<(String, Uuid)>, Json(b): Json<Doc>) -> J {
    may_edit(&u, &kind, id)?;
    let w = world_now(&app, u.hh).await?;
    let mut v = check_doc(&kind, &b.data, &w)?;
    let id = if kind == "dag" { db::day_id(serde_json::from_value(v["date"].clone())?) } else { id };
    if kind == "suggestie" {
        v["by"] = json!(u.name);
    }
    if kind == "recept" {
        own_recipe(&app, u.hh, id, &b.data, &mut v).await?;
    }
    let hard_before = w.eater(id).map(|e| (e.allergies.clone(), e.diets.clone(), e.excluded.clone()));
    let mut tx = app.db.begin().await?;
    let ver = db::put_doc(&mut tx, u.hh, &kind, id, &v, b.base_version).await?;
    tx.commit().await?;
    match kind.as_str() {
        "eter" => {
            let e: Eater = serde_json::from_value(v)?;
            // Een nieuwe eter of gewijzigde harde regel vraagt opnieuw om bevestiging.
            if hard_before != Some((e.allergies, e.diets, e.excluded)) {
                set_confirmed(&app, u.hh, false).await?;
                recheck(&app, u.hh, Utc::now()).await?;
            }
            replan_quietly(&app, u.hh, "eter gewijzigd").await;
        }
        "winkel" => {
            if w.settings.integrations.get("checkjebon") == Some(&true) {
                sources::apply_checkjebon(&app, u.hh, Utc::now()).await?;
            }
            if prijsprofeet::on(&w.settings) {
                prijsprofeet::apply(&app, u.hh, Utc::now()).await?;
            }
            replan_quietly(&app, u.hh, "winkel gewijzigd").await
        }
        "favoriet" | "actie" | "extra" | "artikel" => reprice_quietly(&app, u.hh, "lijst gewijzigd").await,
        "dag" => {
            let d: NaiveDate = serde_json::from_value(v["date"].clone())?;
            day_changed(&app, u.hh, d).await?;
        }
        _ => {}
    }
    Ok(Json(json!({"id": id, "version": ver})))
}
async fn delete_doc(State(app): S, u: User, Path((kind, id)): Path<(String, Uuid)>) -> J {
    may_edit(&u, &kind, id)?;
    if kind == "eter" {
        u.admin()?;
    }
    if kind == "bron" {
        return Err(not_found("Soort"));
    }
    let old: Value = db::get_doc(&app.db, u.hh, &kind, id).await?;
    let mut tx = app.db.begin().await?;
    db::del_doc(&mut tx, u.hh, &kind, id).await?;
    tx.commit().await?;
    match kind.as_str() {
        "eter" => {
            recheck(&app, u.hh, Utc::now()).await?;
            replan_quietly(&app, u.hh, "eter verwijderd").await
        }
        "winkel" => replan_quietly(&app, u.hh, "gewijzigd").await,
        "favoriet" | "actie" | "extra" => reprice_quietly(&app, u.hh, "lijst gewijzigd").await,
        "dag" => day_changed(&app, u.hh, serde_json::from_value(old["date"].clone())?).await?,
        _ => {}
    }
    Ok(Json(json!({"ok": true})))
}
/// Alleen de gewijzigde dag krijgt een ander gerecht.
async fn day_changed(app: &App, hh: Uuid, d: NaiveDate) -> Res<()> {
    let r = sqlx::query_scalar::<_, NaiveDate>("select shop_date from plans where household_id=$1 and status='actief' and shop_date <= $2 and shop_date > $2 - 7 order by shop_date desc limit 1").bind(hh).bind(d).fetch_optional(&app.db).await?;
    if let Some(shop) = r {
        if let Err(e) = plan_days(app, hh, shop, Utc::now(), "dag gewijzigd", Some(&[d]), false).await {
            tracing::info!("dag niet herpland: {}", e.message);
        }
    }
    Ok(())
}

// ---------- Week en planning ----------

async fn week(State(app): S, u: User) -> J {
    let now = Utc::now();
    let (s, sv) = db::settings(&app.db, u.hh).await?;
    let day = today(&s, now);
    let plan = current_plan(&app, u.hh, day).await?;
    let trip = open_trip(&app, u.hh).await?;
    let shop = coming_shop(&app.db, u.hh, &s, day).await?;
    let proposal = sqlx::query_scalar::<_, Uuid>("select p.id from plans p where household_id=$1 and status='voorstel' and shop_date >= $2 and not exists(select 1 from trips t where t.household_id=$1 and t.shop_date=p.shop_date and t.status='onderweg') and revision = (select max(revision) from plans q where q.household_id=$1 and q.shop_date=p.shop_date) order by shop_date limit 1").bind(u.hh).bind(day).fetch_optional(&app.db).await?;
    let cooked: Vec<(NaiveDate, String)> = sqlx::query_as("select date, recipe_id from cooked where household_id=$1 and date > $2 - 14").bind(u.hh).bind(day).fetch_all(&app.db).await?;
    let cursor: i64 = sqlx::query_scalar("select coalesce(max(seq),0) from changes where household_id=$1").bind(u.hh).fetch_one(&app.db).await?;
    let w = db::world(&app.db, u.hh, now, plan.as_ref().map_or(shop, |p| p.shop_date)).await?;
    // Recepten en vervangers gaan mee, zodat de telefoon ook zonder verbinding verder kan.
    let mut recipes = serde_json::Map::new();
    let mut subs = serde_json::Map::new();
    if let Some(c) = plan.as_ref().and_then(|p| p.chosen()) {
        for d in &c.dinners {
            if let Some(r) = w.recipe(&d.recipe_id) {
                recipes.insert(d.date.to_string(), recipe_view(&w, r, Some(d)));
            }
        }
        if let Some(st) = w.stores.iter().find(|x| x.id == c.store_id) {
            for l in &c.lines {
                subs.insert(l.key.clone(), json!(planner::alternatives(&w, st, c.shop_date, l).into_iter().take(3).collect::<Vec<_>>()));
            }
        }
    }
    let tips = jobs::stock_tips(&app, u.hh, now).await?;
    let nutrition = plan.as_ref().and_then(|p| p.chosen()).map(|c| nutrition(&w, c)).unwrap_or_default();
    Ok(Json(json!({
        "nutrition": nutrition, "today": day, "now": now, "next_shop": shop, "plan_at": plan_moment(&s, shop), "plan": plan, "proposal": proposal, "trip": trip, "cooked": cooked, "recipes": recipes, "substitutes": subs,
        "month": month_budget(&app, u.hh, &s, day).await?, "stock_tips": tips, "confirmed": s.hard_rules_confirmed, "budget_cents": s.budget_cents, "settings_version": sv, "cursor": cursor,
        "eaters": w.eaters.iter().map(|e| json!({"id": e.id, "name": e.name})).collect::<Vec<_>>(), "stores": w.stores, "credit": prijsprofeet::credit(&s),
    })))
}
/// F037: gemiddelde per avondmaaltijd naast het eigen doel. Bron: schatting per ingrediënt; ontbreekt er één waarde, dan is de uitkomst onbekend.
pub fn nutrition(w: &planner::World, c: &planner::StorePlan) -> Vec<Value> {
    w.eaters.iter().filter(|e| e.kcal_goal.is_some() || e.protein_goal.is_some() || e.veg_goal_g.is_some()).map(|e| {
        let meals: Vec<(Value, i64)> = c.dinners.iter().filter_map(|d| {
            let s = d.shares.iter().find(|s| s.eater == Some(e.id))?;
            Some((recipe_view(w, w.recipe(&d.recipe_id)?, None)["per_portion"].clone(), s.pct as i64))
        }).collect();
        let avg = |k: &str| -> Option<i64> { if meals.is_empty() { return None; } let t = meals.iter().map(|(v, pct)| v[k].as_i64().map(|x| x * pct / 100)).sum::<Option<i64>>()?; Some(t / meals.len() as i64) };
        json!({"name": e.name, "meals": meals.len(), "source": "schatting per ingrediënt",
            "kcal": {"goal": e.kcal_goal, "planned": avg("kcal")}, "protein_g": {"goal": e.protein_goal, "planned": avg("protein_g")}, "vegetables_g": {"goal": e.veg_goal_g, "planned": avg("vegetables_g")}})
    }).collect()
}
#[derive(Deserialize, Default)]
struct PlanReq {
    shop_date: Option<NaiveDate>,
}
async fn plans(State(app): S, u: User, Json(b): Json<PlanReq>) -> Res<Response> {
    let (s, _) = db::settings(&app.db, u.hh).await?;
    let shop = match b.shop_date {
        Some(d) => d,
        None => coming_shop(&app.db, u.hh, &s, today(&s, Utc::now())).await?,
    };
    check_date(shop)?;
    let id = Uuid::new_v4();
    sqlx::query("insert into jobs (id, household_id, kind, dedupe, status) values ($1,$2,'plan-hand',$3,'bezig')").bind(id).bind(u.hh).bind(id.to_string()).execute(&app.db).await?;
    tokio::spawn(async move {
        let r = make_plan(&app, u.hh, shop, Utc::now(), "handmatig").await;
        let q = match r {
            Ok(p) => sqlx::query("update jobs set status='klaar', result=$2 where id=$1").bind(id).bind(json!({"plan_id": p.id, "status": p.status})),
            // Handmatige pogingen tellen niet als storing van de app.
            Err(e) => sqlx::query("update jobs set status='mislukt', error=$2 where id=$1").bind(id).bind(json!(e.message)),
        };
        if let Err(e) = q.execute(&app.db).await {
            tracing::error!("taakstatus: {e}");
        }
    });
    Ok((StatusCode::ACCEPTED, Json(json!({ "job_id": id }))).into_response())
}
async fn job(State(app): S, u: User, Path(id): Path<Uuid>) -> J {
    let r = sqlx::query("select status, result, error from jobs where id=$1 and household_id=$2").bind(id).bind(u.hh).fetch_optional(&app.db).await?.ok_or_else(|| not_found("Taak"))?;
    Ok(Json(json!({"id": id, "status": r.get::<String,_>(0), "result": r.get::<Option<Value>,_>(1), "error": r.get::<Option<String>,_>(2)})))
}
async fn plan_get(State(app): S, u: User, Path(id): Path<Uuid>) -> J {
    Ok(Json(json!(plan_by_id(&app, u.hh, id).await?)))
}
/// Voorstel overnemen. Eén akkoord is genoeg.
async fn plan_accept(State(app): S, u: User, Path(id): Path<Uuid>) -> J {
    let p = plan_by_id(&app, u.hh, id).await?;
    if p.status != "voorstel" {
        return Err(ApiError::new(409, "geen_voorstel", "Dit is geen open voorstel meer."));
    }
    let mut tx = app.db.begin().await?;
    sqlx::query("select 1 from households where id=$1 for update").bind(u.hh).execute(&mut *tx).await?;
    if sqlx::query("select 1 from trips where household_id=$1 and shop_date=$2 and status='onderweg'").bind(u.hh).bind(p.shop_date).fetch_optional(&mut *tx).await?.is_some() {
        return Err(ApiError::new(409, "al_vertrokken", "De lijst ligt vast sinds vertrek."));
    }
    let newest: i32 = sqlx::query_scalar("select max(revision) from plans where household_id=$1 and shop_date=$2").bind(u.hh).bind(p.shop_date).fetch_one(&mut *tx).await?;
    if p.revision != newest {
        return Err(ApiError::new(409, "verouderd_plan", "Dit voorstel is verouderd. Ververs de week."));
    }
    sqlx::query("update plans set status='vervangen' where household_id=$1 and shop_date=$2 and status='actief'").bind(u.hh).bind(p.shop_date).execute(&mut *tx).await?;
    sqlx::query("update plans set status='actief' where id=$1").bind(id).execute(&mut *tx).await?;
    changed(&mut *tx, u.hh, "plan", &id.to_string()).await?;
    tx.commit().await?;
    Ok(Json(json!(plan_by_id(&app, u.hh, id).await?)))
}
async fn my_plan(app: &App, u: &User) -> Res<Plan> {
    let (s, _) = db::settings(&app.db, u.hh).await?;
    current_plan(app, u.hh, today(&s, Utc::now())).await?.ok_or_else(|| ApiError::new(409, "geen_plan", "Er is nog geen weekplan."))
}
#[derive(Deserialize)]
struct Lock {
    date: NaiveDate,
    locked: bool,
}
async fn lock(State(app): S, u: User, Json(b): Json<Lock>) -> J {
    let p = my_plan(&app, &u).await?;
    let n = reprice(&app, u.hh, &p, Utc::now(), "vastgezet", |_, d| {
        d.iter_mut().find(|d| d.date == b.date).ok_or_else(|| not_found("Dag"))?.locked = b.locked;
        Ok(())
    })
    .await?;
    Ok(Json(json!(n)))
}
#[derive(Deserialize)]
struct DateQ {
    date: NaiveDate,
}
/// F099: ruilopties met prijsverschil.
async fn swap_list(State(app): S, u: User, Query(q): Query<DateQ>) -> J {
    let p = my_plan(&app, &u).await?;
    let c = p.chosen().ok_or_else(|| not_found("Winkelplan"))?.clone();
    let w = db::world(&app.db, u.hh, Utc::now(), p.shop_date).await?;
    let out = tokio::task::spawn_blocking(move || {
        let Some(st) = w.stores.iter().find(|s| s.id == c.store_id) else { return vec![] };
        planner::swap_options(&w, st, &c, q.date)
            .into_iter()
            .filter_map(|x| {
                let d = x.dinners.iter().find(|d| d.date == q.date)?;
                Some(json!({"recipe_id": d.recipe_id, "name": d.name, "minutes": d.minutes, "difference_cents": x.checkout_cents - c.checkout_cents, "missing": x.missing.len()}))
            })
            .take(6)
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|e| ApiError::new(500, "planner", e.to_string()))?;
    Ok(Json(json!(out)))
}
#[derive(Deserialize)]
struct Swap {
    date: NaiveDate,
    recipe_id: Option<String>,
}
async fn swap(State(app): S, u: User, Json(b): Json<Swap>) -> J {
    let p = my_plan(&app, &u).await?;
    let n = reprice(&app, u.hh, &p, Utc::now(), "ander gerecht", |w, ds| {
        let t = schedule::day(&w.settings, &w.overrides, b.date);
        let i = ds.iter().position(|d| d.date == b.date).ok_or_else(|| not_found("Dag"))?;
        let id = match &b.recipe_id {
            Some(r) => r.clone(),
            None => {
                let c = p.chosen().ok_or_else(|| not_found("Winkelplan"))?;
                let st = w.stores.iter().find(|s| s.id == c.store_id).ok_or_else(|| not_found("Winkel"))?;
                let o = planner::swap_options(w, st, c, b.date).into_iter().next().ok_or_else(|| ApiError::new(409, "geen_alternatief", "Er past geen ander gerecht binnen jullie regels."))?;
                o.dinners.iter().find(|d| d.date == b.date).unwrap().recipe_id.clone()
            }
        };
        // Harde regels gelden ook voor een eigen keuze.
        let r = w.candidates(b.date, &DayTemplate { max_minutes: None, busy: false, ..t.clone() }).into_iter().find(|r| r.id == id).ok_or_else(|| ApiError::new(422, "niet_toegestaan", "Dit gerecht past niet bij de regels van iedereen."))?;
        ds[i] = w.dinner(b.date, &t, r);
        Ok(())
    })
    .await?;
    Ok(Json(json!(n)))
}
/// F098: de ene aanbevolen oplossing toepassen, precies zoals getoond.
async fn fix(state: S, u: User) -> J {
    let p = my_plan(&state.0, &u).await?;
    let x = p.chosen().and_then(|c| c.shortage.clone()).ok_or_else(|| ApiError::new(409, "geen_oplossing", "Er is nu geen oplossing nodig."))?;
    if let Some((date, id)) = x.swap {
        return swap(state, u, Json(Swap { date, recipe_id: Some(id) })).await;
    }
    let id = x.drop_favourite.ok_or_else(|| ApiError::new(409, "geen_oplossing", "Er is geen oplossing gevonden. Verhoog het bedrag of sla een dag over."))?;
    let mut c = state.0.db.acquire().await?;
    let mut f: Favourite = db::docs(&mut *c, u.hh, "favoriet").await?.into_iter().find(|f: &Favourite| f.id == id).ok_or_else(|| not_found("Vast product"))?;
    f.skip_until = Some(p.shop_date + Days::new(1));
    db::put_doc(&mut c, u.hh, "favoriet", id, &f, None).await?;
    drop(c);
    let n = reprice(&state.0, u.hh, &p, Utc::now(), "oplossing toegepast", |_, _| Ok(())).await?;
    Ok(Json(json!(n)))
}
#[derive(Deserialize)]
struct Move {
    from: NaiveDate,
    to: NaiveDate,
}
/// F004: verplaats een gerecht; staat er al iets, dan ruilen de dagen.
async fn move_day(State(app): S, u: User, Json(b): Json<Move>) -> J {
    let p = my_plan(&app, &u).await?;
    let c = p.chosen().ok_or_else(|| not_found("Winkelplan"))?;
    if !c.dinners.iter().any(|d| d.date == b.from) {
        return Err(not_found("Dag"));
    }
    if b.to < p.shop_date || b.to >= p.shop_date + Days::new(7) {
        return Err(invalid("to", "Kies een dag in deze week."));
    }
    let two = c.dinners.iter().any(|d| d.date == b.to);
    let w = db::world(&app.db, u.hh, Utc::now(), p.shop_date).await?;
    // Eerst controleren, dan pas iets bewaren.
    for d in &c.dinners {
        let to = if d.date == b.from { b.to } else if d.date == b.to { b.from } else { continue };
        let r = w.recipe(&d.recipe_id).ok_or_else(|| not_found("Recept"))?;
        if let Err(e) = w.all_may(r, to) {
            return Err(invalid("to", format!("{} past niet bij de dieetregels van {e}, die op {} mee-eet.", r.name, planner::nl_date(to))));
        }
    }
    let mut tx = app.db.begin().await?;
    if !two {
        for (d, cook) in [(b.from, false), (b.to, true)] {
            let t = DayTemplate { cook, ..schedule::day(&w.settings, &w.overrides, d) };
            db::put_doc(&mut tx, u.hh, "dag", db::day_id(d), &json!({"date": d, "day": t}), None).await?;
        }
    }
    tx.commit().await?;
    let n = reprice(&app, u.hh, &p, Utc::now(), "verplaatst", |w, ds| {
        for d in ds.iter_mut() {
            let to = if d.date == b.from { b.to } else if d.date == b.to { b.from } else { continue };
            let r = w.recipe(&d.recipe_id).ok_or_else(|| not_found("Recept"))?;
            let locked = d.locked;
            let t = schedule::day(&w.settings, &w.overrides, to);
            *d = w.dinner(to, &t, r);
            d.locked = locked;
        }
        ds.sort_by_key(|d| d.date);
        Ok(())
    })
    .await?;
    Ok(Json(json!(n)))
}
#[derive(Deserialize)]
struct Choose {
    store_id: Uuid,
}
async fn choose_store(State(app): S, u: User, Json(b): Json<Choose>) -> J {
    let p = my_plan(&app, &u).await?;
    if !p.advice.plans.iter().any(|x| x.store_id == b.store_id) {
        return Err(not_found("Winkel"));
    }
    let w = db::world(&app.db, u.hh, Utc::now(), p.shop_date).await?;
    Ok(Json(json!(publish(&app, u.hh, p.shop_date, p.advice.clone(), Some(b.store_id), "andere winkel", &w, Publish::Active).await?)))
}
/// F042: exact dezelfde lijst bij alle winkels, plus bezorg- en afhaalscenario's. F051
async fn compare(State(app): S, u: User) -> J {
    let p = my_plan(&app, &u).await?;
    let c = p.chosen().ok_or_else(|| not_found("Winkelplan"))?.clone();
    let w = db::world(&app.db, u.hh, Utc::now(), p.shop_date).await?;
    let out = tokio::task::spawn_blocking(move || {
        w.stores.iter().filter(|s| s.active).map(|s| {
            let x = planner::price_menu(&w, s, c.shop_date, &c.dinners);
            let sc = |d: &Option<Delivery>| d.as_ref().map(|d| json!({"total_cents": planner::scenario(x.checkout_cents, x.goods_cents - x.discount_cents, d), "fee_cents": d.fee_cents, "minimum_cents": d.minimum_cents}));
            json!({"store_id": s.id, "store_name": s.name, "checkout_cents": x.checkout_cents, "all_in_cents": x.all_in(), "comparable": x.comparable, "open": x.open, "missing": x.missing, "stale": x.stale.len(), "estimated": x.estimated.len(), "travel_minutes": s.travel_minutes, "delivery": sc(&s.delivery), "pickup": sc(&s.pickup),
                "lines": x.lines.iter().map(|l| json!({"group": l.group, "name": l.name, "count": l.count, "cents": l.total(), "quality": l.quality})).collect::<Vec<_>>()})
        }).collect::<Vec<_>>()
    }).await.map_err(|e| ApiError::new(500, "planner", e.to_string()))?;
    Ok(Json(json!(out)))
}
/// F048: vergelijk de aankoopdag met de dag erna. Alleen als voor beide dagen acties of prijzen bekend zijn.
async fn compare_days(State(app): S, u: User) -> J {
    let p = my_plan(&app, &u).await?;
    let c = p.chosen().ok_or_else(|| not_found("Winkelplan"))?.clone();
    let w = db::world(&app.db, u.hh, Utc::now(), p.shop_date).await?;
    let st = w.stores.iter().find(|s| s.id == c.store_id).ok_or_else(|| not_found("Winkel"))?;
    let days: Vec<Value> = [p.shop_date, p.shop_date + Days::new(1)].iter().map(|d| {
        let x = planner::price_menu(&w, st, *d, &c.dinners);
        let known = w.offers.iter().any(|o| o.chain == st.chain && o.valid_from <= *d && *d <= o.valid_to);
        json!({"date": d, "label": planner::nl_date(*d), "checkout_cents": x.checkout_cents, "comparable": x.comparable, "offers_known": known})
    }).collect();
    let both = days.iter().all(|d| d["offers_known"] == true && d["comparable"] == true);
    Ok(Json(json!({"store": st.name, "days": days, "advice": if both { Value::Null } else { json!("Nog geen betrouwbaar dagadvies: de acties of prijzen van een van beide dagen zijn niet bekend.") }})))
}

// ---------- Recepten ----------

pub fn recipe_view(w: &planner::World, r: &Recipe, d: Option<&planner::Dinner>) -> Value {
    let am = d.map(|d| w.dinner_amounts(d)).unwrap_or_else(|| r.ingredients.clone());
    let kcal = |f: fn(&Ingredient) -> Option<i64>| -> Option<i64> {
        let mut t = 0;
        for a in &r.ingredients {
            let i = w.ing(&a.slug);
            let g = if i.unit == Unit::Piece { a.qty * i.g_per_piece? } else { a.qty };
            t += g * f(&i)? / 100_000;
        }
        Some(t / r.servings.max(1) as i64)
    };
    // Eén onbekend stukgewicht maakt het totaal onbekend, nooit nul. F037
    let veg: Option<i64> = r.ingredients.iter().filter(|a| w.ing(&a.slug).category == "groente").map(|a| { let i = w.ing(&a.slug); if i.unit == Unit::Piece { i.g_per_piece.map(|g| a.qty * g / 1000) } else { Some(a.qty / 1000) } }).sum::<Option<i64>>().map(|t| t / r.servings.max(1) as i64);
    json!({"id": r.id, "name": r.name, "cuisine": r.cuisine, "spice": r.spice, "kind": r.kind, "prep_minutes": r.prep_minutes(), "total_minutes": r.total_minutes(), "prep_ahead": r.prep_ahead, "tools": r.tools, "note": r.note, "servings": r.servings,
        "variants": r.variants.iter().map(|v| json!({"id": v.id, "name": v.name})).collect::<Vec<_>>(),
        "ingredients": am.iter().map(|a| { let i = w.ing(&a.slug); json!({"slug": a.slug, "name": i.name, "qty": a.qty, "text": fmt_qty(a.qty, i.unit), "allergens": i.allergens}) }).collect::<Vec<_>>(),
        "steps": r.steps.iter().map(|s| json!({"kind": s.kind, "minutes": s.minutes, "text": catalog::step_text(&s.text, &am, &w.ings)})).collect::<Vec<_>>(),
        "per_portion": {"kcal": kcal(|i| i.kcal_100), "protein_g": kcal(|i| i.protein_100), "vegetables_g": veg}})
}
async fn recipes(State(app): S, u: User) -> J {
    let w = world_now(&app, u.hh).await?;
    let own: Vec<Value> = sqlx::query_scalar("select data || jsonb_build_object('id', id) from docs where household_id=$1 and kind='recept' order by updated_at, id").bind(u.hh).fetch_all(&app.db).await?;
    Ok(Json(json!({"recipes": w.recipes.iter().map(|r| {
        let mut v = recipe_view(&w, r, None);
        v["blocked"] = json!(w.eaters.iter().filter_map(|e| w.fits(r, e).err()).collect::<Vec<_>>());
        v["ratings"] = json!(w.ratings.iter().filter(|x| x.1 == r.id).map(|x| json!({"eater_id": x.0, "rating": x.2})).collect::<Vec<_>>());
        v
    }).collect::<Vec<_>>(), "drafts": own.into_iter().filter(|v| v["status"] != "actief").collect::<Vec<_>>()})))
}
#[derive(Deserialize)]
struct RecipeQ {
    portions: Option<u32>,
    date: Option<NaiveDate>,
}
async fn recipe(State(app): S, u: User, Path(id): Path<String>, Query(q): Query<RecipeQ>) -> J {
    let w = world_now(&app, u.hh).await?;
    let r = w.recipe(&id).ok_or_else(|| not_found("Recept"))?;
    if let Some(d) = q.date {
        return Ok(Json(recipe_view(&w, r, Some(&w.dinner(d, &schedule::day(&w.settings, &w.overrides, d), r)))));
    }
    let mut x = r.clone();
    if let Some(p) = q.portions.filter(|p| (1..=50).contains(p)) {
        x.ingredients = catalog::scale(&r.ingredients, r.servings, p * 100);
        x.servings = p;
    }
    Ok(Json(recipe_view(&w, &x, None)))
}
#[derive(Deserialize)]
struct Import {
    #[serde(default)]
    text: String,
    #[serde(default)]
    url: String,
}
/// F078: een eigen recept komt altijd eerst als concept binnen.
async fn recipe_import(State(app): S, u: User, Json(b): Json<Import>) -> J {
    let w = world_now(&app, u.hh).await?;
    let t = if b.url.is_empty() { b.text } else { fetch_recipe(&b.url).await? };
    let (r, unclear) = text_recipe(&t, &w.ings)?;
    let id = Uuid::new_v4();
    let v = check_doc("recept", &json!({"status": "concept", "recipe": r, "unclear": unclear}), &w)?;
    let mut tx = app.db.begin().await?;
    db::put_doc(&mut tx, u.hh, "recept", id, &v, None).await?;
    tx.commit().await?;
    let mut v = v;
    v["id"] = json!(id);
    Ok(Json(v))
}
pub fn text_recipe(t: &str, ings: &text::Ings) -> Res<(Recipe, Vec<String>)> {
    let mut r = Recipe { servings: 2, kind: "dinner".into(), cuisine: "eigen".into(), ..Default::default() };
    let mut unclear = vec![];
    let portions = regex::Regex::new(r"(?i)\b(\d{1,2})\s*(personen|porties|pers)").unwrap();
    let minutes = regex::Regex::new(r"(?i)(\d{1,3})\s*(minuten|minuut|min)\b").unwrap();
    let amount = regex::Regex::new(r"(?i)^[-*•]?\s*(\d+(?:[.,]\d+)?|½|¼|halve|een|twee|drie|vier)\s*(kg|g|gram|ml|l|liter|dl|el|tl|eetlepels?|theelepels?|stuks?|teentjes?|blikjes?|blik|pak|zakjes?)?\b\.?\s+(.{2,60})$").unwrap();
    for l in t.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(c) = portions.captures(l) {
            r.servings = c[1].parse::<u32>().unwrap_or(2).clamp(1, 20);
            if l.len() < 30 {
                continue;
            }
        }
        if r.name.is_empty() {
            r.name = l.chars().take(80).collect();
            continue;
        }
        if ["ingrediënten", "ingredienten", "bereiding", "bereidingswijze", "stappen"].contains(&l.trim_end_matches(':').to_lowercase().as_str()) {
            continue;
        }
        if let (Some(c), true) = (amount.captures(l), l.split_whitespace().count() <= 9) {
            let n = match &c[1] { "½" | "halve" => 0.5, "¼" => 0.25, x => text::number(x).unwrap_or(1.0) };
            let Some(slug) = text::find_group(&c[3], ings) else {
                unclear.push(format!("Ingrediënt niet herkend: {l}"));
                continue;
            };
            let ing = &ings[&slug];
            let unit = c.get(2).map_or(String::new(), |m| m.as_str().to_lowercase());
            let raw = |f: f64, un: Unit| catalog::to_base((n * f * 1000.0).round() as i64, un, ing);
            let q = match unit.as_str() {
                "kg" => raw(1000.0, Unit::G),
                "g" | "gram" => raw(1.0, Unit::G),
                "l" | "liter" => raw(1000.0, Unit::Ml),
                "dl" => raw(100.0, Unit::Ml),
                "ml" => raw(1.0, Unit::Ml),
                x if x == "el" || x.starts_with("eetl") => raw(15.0, Unit::Ml).or(Some((n * 15000.0) as i64)),
                x if x == "tl" || x.starts_with("theel") => raw(5.0, Unit::Ml).or(Some((n * 5000.0) as i64)),
                x if x.starts_with("teen") => Some((n * 5000.0) as i64),
                _ => raw(1.0, Unit::Piece),
            };
            match q {
                Some(q) if q > 0 => r.ingredients.push(Amount { slug, qty: q }),
                _ => unclear.push(format!("Hoeveelheid onduidelijk: {l}")),
            }
            continue;
        }
        let l = l.trim_start_matches(|c: char| c.is_ascii_digit() || ".)-*• ".contains(c));
        if l.len() > 8 {
            let m = minutes.captures(l).and_then(|c| c[1].parse().ok());
            if m.is_none() {
                unclear.push(format!("Tijd van stap geschat op 5 minuten: {}", l.chars().take(40).collect::<String>()));
            }
            r.steps.push(Step { kind: if r.steps.is_empty() { StepKind::Prep } else { StepKind::Cook }, minutes: m.unwrap_or(5), text: l.into() });
        }
    }
    if r.name.is_empty() || (r.ingredients.is_empty() && r.steps.is_empty()) {
        return Err(invalid("text", "Hier is geen recept in te herkennen. Zet de naam bovenaan en elk ingrediënt op een eigen regel."));
    }
    r.id = format!("eigen-{}", Uuid::new_v4().simple());
    Ok((r, unclear))
}
/// Alleen openbare webadressen; het thuisnetwerk is via een receptlink niet bereikbaar.
async fn fetch_recipe(url: &str) -> Res<String> {
    let bad = |m: &str| invalid("url", m);
    let u = reqwest::Url::parse(url).map_err(|_| bad("Dit is geen geldig webadres."))?;
    let host = u.host_str().ok_or_else(|| bad("Dit is geen geldig webadres."))?.to_string();
    if u.scheme() != "https" || u.port().is_some() || host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[') {
        return Err(bad("Gebruik een gewone https-link naar een receptpagina."));
    }
    let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host.as_str(), 443)).await.map_err(|_| bad("Deze website is niet bereikbaar."))?.collect();
    if addrs.is_empty() || !addrs.iter().all(|a| public_ip(a.ip())) {
        return Err(bad("Dit adres hoort niet bij een openbare website."));
    }
    // Vastgezet op het gecontroleerde adres en zonder doorverwijzingen.
    let c = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).resolve_to_addrs(&host, &addrs).no_proxy().timeout(Duration::from_secs(15)).build().map_err(|_| bad("Ophalen lukt niet."))?;
    let mut r = c.get(u).send().await.and_then(|r| r.error_for_status()).map_err(|_| bad("De receptpagina gaf geen antwoord. Plak de tekst dan zelf."))?;
    let mut b = vec![];
    while let Ok(Some(x)) = r.chunk().await {
        b.extend_from_slice(&x);
        if b.len() > 3_000_000 {
            return Err(bad("Deze pagina is te groot."));
        }
    }
    jsonld_recipe(&String::from_utf8_lossy(&b)).ok_or_else(|| bad("Op deze pagina staat geen leesbaar recept. Plak de tekst dan zelf."))
}
fn public_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(a) => !(a.is_private() || a.is_loopback() || a.is_link_local() || a.is_unspecified() || a.is_multicast() || a.is_broadcast() || a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64 || a.octets()[0] == 0),
        std::net::IpAddr::V6(a) => a.to_ipv4_mapped().map_or(a.segments()[0] & 0xe000 == 0x2000, |v| public_ip(v.into())),
    }
}
pub fn jsonld_recipe(html: &str) -> Option<String> {
    let re = regex::Regex::new(r#"(?is)<script[^>]*application/ld\+json[^>]*>(.*?)</script>"#).unwrap();
    fn find(v: &Value) -> Option<&Value> {
        match v {
            Value::Array(a) => a.iter().find_map(find),
            Value::Object(o) => {
                let t = &o.get("@type").cloned().unwrap_or_default();
                if t == "Recipe" || t.as_array().is_some_and(|a| a.iter().any(|x| x == "Recipe")) { Some(v) } else { o.get("@graph").and_then(find) }
            }
            _ => None,
        }
    }
    let docs: Vec<Value> = re.captures_iter(html).filter_map(|c| serde_json::from_str(c[1].trim()).ok()).collect();
    let r = docs.iter().find_map(find)?;
    let mut out = vec![r["name"].as_str()?.to_string()];
    let y = match &r["recipeYield"] { Value::Array(a) => a.first().cloned().unwrap_or_default(), v => v.clone() };
    if let Some(n) = y.as_i64().or_else(|| y.as_str().and_then(|s| s.split_whitespace().find_map(|w| w.parse().ok()))) {
        out.push(format!("{n} personen"));
    }
    out.extend(r["recipeIngredient"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(|s| format!("- {}", s.trim()))));
    fn steps(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) => out.extend(s.lines().map(Into::into)),
            Value::Array(a) => a.iter().for_each(|x| steps(x, out)),
            Value::Object(o) => match o.get("itemListElement") { Some(x) => steps(x, out), None => { if let Some(s) = o.get("text").and_then(|t| t.as_str()) { out.push(s.into()) } } },
            _ => {}
        }
    }
    steps(&r["recipeInstructions"], &mut out);
    let tags = regex::Regex::new(r"<[^>]+>").unwrap();
    Some(tags.replace_all(&out.join("\n"), "").replace("&nbsp;", " ").replace("&amp;", "&"))
}
#[derive(Deserialize)]
struct Adapt {
    recipe_id: String,
    #[serde(default)]
    wish: String,
}
async fn adapt(State(app): S, u: User, Json(b): Json<Adapt>) -> J {
    let w = world_now(&app, u.hh).await?;
    let r = w.recipe(&b.recipe_id).ok_or_else(|| not_found("Recept"))?.clone();
    let mut v = ai::adapt(&app, u.hh, &w, &r, &b.wish).await?;
    let n: Recipe = serde_json::from_value(v["recipe"].clone())?;
    v["view"] = recipe_view(&w, &n, None);
    Ok(Json(v))
}
async fn simplify(State(app): S, u: User, Json(b): Json<Adapt>) -> J {
    let w = world_now(&app, u.hh).await?;
    let r = w.recipe(&b.recipe_id).ok_or_else(|| not_found("Recept"))?;
    let steps: Vec<String> = r.steps.iter().map(|s| catalog::step_text(&s.text, &r.ingredients, &w.ings)).collect();
    Ok(Json(ai::simplify(&app, u.hh, &w, &steps).await?))
}
async fn emergency(State(app): S, u: User) -> J {
    let w = world_now(&app, u.hh).await?;
    let d = today(&w.settings, Utc::now());
    Ok(Json(json!(planner::emergency(&w, d).into_iter().take(4).map(|(r, m)| json!({"recipe": recipe_view(&w, &r, Some(&w.dinner(d, &schedule::day(&w.settings, &w.overrides, d), &r))), "missing": m})).collect::<Vec<_>>())))
}
#[derive(Deserialize)]
struct Help {
    recipe_id: String,
    #[serde(default)]
    step: usize,
    problem: String,
}
/// Aanvullende eis A01: hulp als het koken misgaat, met noodgerecht als uitweg.
async fn cook_help(State(app): S, u: User, Json(b): Json<Help>) -> J {
    let w = world_now(&app, u.hh).await?;
    let r = w.recipe(&b.recipe_id).ok_or_else(|| not_found("Recept"))?;
    let have = |s: &str| w.lots.iter().any(|l| l.group == s && l.certain && l.qty > 0);
    let (fix, discard): (Vec<String>, bool) = match b.problem.as_str() {
        "aangebrand" => (vec!["Haal de pan direct van het vuur en roer niet.".into(), "Schep het bovenste, niet verbrande deel over in een schone pan.".into(), "Proef. Smaakt het bitter, gooi het dan weg en kies het noodgerecht.".into()], true),
        "te_zout" => (vec![if have("aardappelen") { "Kook een rauwe aardappel in stukken 10 minuten mee en haal hem eruit.".into() } else { "Verdun met water of ongezouten vocht en laat even zacht koken.".to_string() }, "Voeg geen bouillon of sojasaus meer toe.".into()], false),
        "te_pittig" => (vec![[("yoghurt", "Roer er een paar lepels yoghurt door, van het vuur af."), ("kookroom", "Roer er een scheut kookroom door."), ("kokosmelk", "Roer er een scheut kokosmelk door.")].iter().find(|x| have(x.0) && w.eaters.iter().all(|e| planner::diet_ok(&w.ing(x.0), e))).map_or("Serveer met extra rijst, brood of komkommer.", |x| x.1).to_string()], false),
        "te_dun" => (vec!["Laat zonder deksel 5 tot 10 minuten zacht doorkoken.".into()], false),
        "te_droog" => (vec!["Voeg per keer een halve kop warm water toe en roer.".into()], false),
        "niet_gaar" => (vec!["Laat afgedekt op laag vuur doorgaren en controleer elke 3 minuten.".into(), "Kip, gehakt en andere gemalen producten moeten helemaal gaar zijn, zonder roze.".into()], false),
        "ontbreekt" => {
            let v: Vec<String> = r.ingredients.iter().filter(|a| !have(&a.slug)).filter_map(|a| { let i = w.ing(&a.slug); i.subs.iter().find(|s| have(s) && w.eaters.iter().all(|e| planner::diet_ok(&w.ing(s), e))).map(|s| format!("Gebruik {} in plaats van {}.", w.ing(s).name.to_lowercase(), i.name.to_lowercase())) }).collect();
            (if v.is_empty() { vec!["Er ligt geen veilige vervanger in de bevestigde voorraad.".into()] } else { v }, false)
        }
        _ => return Err(invalid("problem", "Kies wat er misgaat.")),
    };
    let d = today(&w.settings, Utc::now());
    let em = planner::emergency(&w, d).into_iter().find(|(x, m)| x.id != r.id && m.is_empty());
    Ok(Json(json!({"recipe": r.name, "step": b.step, "fix": fix, "may_need_new_meal": discard, "emergency": em.map(|(x, _)| json!({"id": x.id, "name": x.name, "minutes": x.total_minutes()}))})))
}

// ---------- Winkelronde, mutaties, voorraad ----------

#[derive(Deserialize)]
struct TripReq {
    plan_id: Uuid,
}
async fn trip_start(State(app): S, u: User, Json(b): Json<TripReq>) -> J {
    Ok(Json(json!(start_trip(&app, u.hh, b.plan_id).await?)))
}
async fn trip_get(State(app): S, u: User, Path(id): Path<Uuid>) -> J {
    let mut c = app.db.acquire().await?;
    Ok(Json(json!(load_trip(&mut c, u.hh, id).await?)))
}
async fn trip_alternatives(State(app): S, u: User, Path((id, item)): Path<(Uuid, Uuid)>) -> J {
    let mut c = app.db.acquire().await?;
    let t = load_trip(&mut c, u.hh, id).await?;
    drop(c);
    let i = t.items.iter().find(|i| i.id == item).ok_or_else(|| not_found("Regel"))?;
    let w = db::world(&app.db, u.hh, Utc::now(), t.shop_date).await?;
    let (a, by) = ai::substitute(&app, u.hh, &w, &t.store, t.shop_date, &i.line).await?;
    Ok(Json(json!({"alternatives": a, "by": by})))
}
async fn event(State(app): S, u: User, Json(e): Json<Event>) -> Res<Response> {
    let (st, v) = handle(&app, u.hh, u.id, &e, Utc::now()).await?;
    if st == 200 && ["toevoegen", "voorraadtip", "voorraad", "partij", "partij_toevoegen"].contains(&e.operation.as_str()) {
        reprice_quietly(&app, u.hh, "lijst gewijzigd").await;
    }
    if st == 200 && e.operation == "aankoop" {
        if let Err(x) = after_purchase(&app, u.hh, e.entity_id.unwrap_or_default(), Utc::now()).await {
            tracing::warn!("menu na de aankoop niet herrekend: {}", x.message);
        }
        if let Err(x) = measure_saving(&app, u.hh, e.entity_id.unwrap_or_default()).await {
            tracing::info!("besparing niet gemeten: {}", x.message);
        }
    }
    Ok((StatusCode::from_u16(st).unwrap(), Json(v)).into_response())
}
async fn purchases(s: S, u: User, Json(mut e): Json<Event>) -> Res<Response> {
    e.operation = "aankoop".into();
    event(s, u, Json(e)).await
}
/// F060: dezelfde mand in de vaste winkel, alleen met volledige en actuele prijzen.
async fn measure_saving(app: &App, hh: Uuid, trip: Uuid) -> Res<()> {
    let mut c = app.db.acquire().await?;
    let t = load_trip(&mut c, hh, trip).await?;
    drop(c);
    let w = db::world(&app.db, hh, Utc::now(), t.shop_date).await?;
    let Some(home) = w.settings.home_chain.clone().and_then(|h| w.stores.iter().find(|s| s.chain == h && s.id != t.store.id).cloned()) else { return Ok(()) };
    let mut w2 = w.clone();
    w2.favs.clear();
    w2.lots.clear();
    w2.eaters.iter_mut().for_each(|e| { e.breakfast_days.clear(); e.lunch_days.clear(); });
    w2.settings = Settings { cards: w.settings.cards.clone(), max_price_age_days: w.settings.max_price_age_days, ..Default::default() };
    // Zelfde werkelijk gekochte hoeveelheden, zonder nieuwe menukeuze.
    w2.extras = t.items.iter().filter(|i| i.state == "gepakt").map(|i| { let q = catalog::to_base(i.line.size * i.count, i.line.unit, &w.ing(&i.line.group)).unwrap_or(0); ExtraNeed { group: i.line.group.clone(), name: i.line.name.clone(), qty: q, packs: if q == 0 { i.count } else { 0 }, origin: "vergelijking".into() } }).collect();
    let x = planner::price_menu(&w2, &home, t.shop_date, &[]);
    if x.comparable {
        sqlx::query("update purchases set data = data || $2 where trip_id=$1").bind(trip).bind(json!({"home_cents": x.checkout_cents, "home_store": home.name})).execute(&app.db).await?;
    }
    Ok(())
}
#[derive(Deserialize)]
struct Cursor {
    #[serde(default)]
    cursor: i64,
}
async fn changes(State(app): S, u: User, Query(q): Query<Cursor>) -> J {
    let r = sqlx::query("select seq, kind, entity_id from changes where household_id=$1 and seq > $2 order by seq limit 500").bind(u.hh).bind(q.cursor).fetch_all(&app.db).await?;
    let next = r.last().map_or(q.cursor, |x| x.get(0));
    Ok(Json(json!({"changes": r.iter().map(|x| json!({"seq": x.get::<i64,_>(0), "kind": x.get::<String,_>(1), "id": x.get::<String,_>(2)})).collect::<Vec<_>>(), "cursor": next, "more": r.len() == 500})))
}
async fn stock(State(app): S, u: User) -> J {
    let w = world_now(&app, u.hh).await?;
    let d = today(&w.settings, Utc::now());
    // F068: gemiddelde per week uit echte aankopen, alleen als voorstel.
    let usage: Vec<(String, i64, i64)> = sqlx::query_as("select product_group, count(distinct ref), greatest((max(at)::date - min(at)::date),1)::bigint from movements where household_id=$1 and reason='gekocht' group by 1 having count(distinct ref) >= 3").bind(u.hh).fetch_all(&app.db).await?;
    Ok(Json(json!({
        "lots": w.lots.iter().map(|l| json!({"lot": l, "text": fmt_qty(l.qty, l.unit), "days_left": l.expires.map(|e| (e - d).num_days())})).collect::<Vec<_>>(),
        "groups": w.ings.values().map(|i| json!({"slug": i.slug, "name": i.name, "unit": i.unit, "category": i.category})).collect::<Vec<_>>(),
        "tips": jobs::stock_tips(&app, u.hh, Utc::now()).await?,
        "learned": usage.into_iter().filter(|x| !w.favs.iter().any(|f| f.group == x.0)).map(|(g, n, days)| json!({"group": g, "name": w.ing(&g).name, "every_days": days / (n - 1).max(1), "text": format!("Jullie kopen {} ongeveer elke {} dagen. Vast product van maken?", w.ing(&g).name.to_lowercase(), days / (n - 1).max(1))})).collect::<Vec<_>>(),
    })))
}
#[derive(Deserialize)]
struct Text {
    text: String,
}
/// F070: tekst op verpakkingen (op de telefoon gelezen) wordt een voorstel, nooit direct voorraad.
async fn shelf(State(app): S, u: User, Json(b): Json<Text>) -> J {
    let w = world_now(&app, u.hh).await?;
    let mut seen = std::collections::BTreeSet::new();
    let v: Vec<Value> = b.text.lines().filter_map(|l| text::find_group(l, &w.ings).map(|g| (g, l))).filter(|x| seen.insert(x.0.clone())).map(|(g, l)| json!({"group": g, "name": w.ing(&g).name, "seen": l.trim()})).collect();
    Ok(Json(json!({"suggestions": v})))
}

// ---------- Producten, prijzen, acties ----------

#[derive(Deserialize)]
struct Search {
    #[serde(default)]
    q: String,
    #[serde(default)]
    chain: String,
    #[serde(default)]
    group: String,
}
async fn products(State(app): S, u: User, Query(q): Query<Search>) -> J {
    let w = world_now(&app, u.hh).await?;
    let t = q.q.to_lowercase();
    let mine: Vec<&Product> = w.products.iter().filter(|p| (q.chain.is_empty() || p.chain == q.chain) && (q.group.is_empty() || p.group == q.group) && (t.is_empty() || p.name.to_lowercase().contains(&t) || p.group.contains(&t))).take(60).collect();
    let cat = if t.len() >= 2 {
        let chains: Vec<String> = w.stores.iter().map(|s| s.chain.clone()).filter(|c| q.chain.is_empty() || *c == q.chain).collect();
        let like = format!("%{}%", t.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        sqlx::query("select chain, ext_id, name, size, cents, observed_at from catalog_items where chain = any($1) and lower(name) like $2 order by length(name), name limit 30").bind(chains).bind(like).fetch_all(&app.db).await?
            .iter().map(|r| json!({"chain": r.get::<String,_>(0), "ext_id": r.get::<String,_>(1), "name": r.get::<String,_>(2), "size": r.get::<String,_>(3), "cents": r.get::<i64,_>(4), "observed_at": r.get::<Option<DateTime<Utc>>,_>(5)})).collect()
    } else {
        vec![]
    };
    let groups: Vec<Value> = w.ings.values().filter(|i| !t.is_empty() && i.name.to_lowercase().contains(&t)).take(10).map(|i| json!({"slug": i.slug, "name": i.name})).collect();
    Ok(Json(json!({"products": mine, "catalog": cat, "groups": groups})))
}
async fn barcode(State(app): S, u: User, Path(ean): Path<String>) -> J {
    let p: Vec<Product> = db::products(&app.db, u.hh).await?.into_iter().filter(|p| p.ean.as_deref() == Some(ean.as_str())).collect();
    if p.is_empty() {
        return Err(ApiError::new(404, "onbekende_barcode", "Deze barcode is nog niet bekend. Vul het product één keer zelf in."));
    }
    Ok(Json(json!(p)))
}
/// Handmatig product of correctie. Een eigen prijs krijgt altijd bron en tijdstip.
async fn put_product(State(app): S, u: User, Path(id): Path<Uuid>, Json(b): Json<Value>) -> J {
    let old = db::products(&app.db, u.hh).await?.into_iter().find(|p| p.id == id);
    let mut m = old.as_ref().map(serde_json::to_value).transpose()?.unwrap_or(json!({}));
    for (k, v) in b.as_object().ok_or_else(|| invalid("json", "Productgegevens ontbreken."))? {
        m[k] = v.clone();
    }
    let mut p: Product = serde_json::from_value(m)?;
    p.id = id;
    if p.name.trim().is_empty() || p.group.trim().is_empty() || p.chain.trim().is_empty() {
        return Err(invalid("name", "Vul winkel, naam en soort in."));
    }
    if p.size <= 0 {
        return Err(invalid("size", "Vul de inhoud van de verpakking in."));
    }
    if p.deposit_cents < 0 || p.price_cents.is_some_and(|c| c < 0) {
        return Err(invalid("price_cents", "Een prijs kan niet negatief zijn."));
    }
    if let Some(a) = p.allergens.iter().flatten().find(|a| !ALLERGENS.contains(&a.as_str())) {
        return Err(invalid("allergens", format!("Onbekend allergeen '{a}'.")));
    }
    if b.get("price_cents").is_some() && b.get("price_at").is_none() {
        p.price_at = Some(Utc::now());
        p.price_source = "handmatig".into();
        p.estimated = b["estimated"].as_bool().unwrap_or(false);
        p.valid_from = None;
        p.valid_until = None;
    }
    if p.external_id.is_none() {
        p.external_id = Some(format!("eigen-{}", p.id));
    }
    let ing = catalog::catalog().ingredients.get(&p.group);
    if p.department.is_empty() {
        p.department = ing.map(|i| i.department.clone()).unwrap_or("Overig".into());
        p.category = ing.map(|i| i.category.clone()).unwrap_or("overig".into());
    }
    let mut tx = app.db.begin().await?;
    db::save_product(&mut tx, u.hh, &p, true).await?;
    changed(&mut *tx, u.hh, "product", &id.to_string()).await?;
    tx.commit().await?;
    reprice_quietly(&app, u.hh, "product gewijzigd").await;
    Ok(Json(json!(p)))
}
async fn delete_product(State(app): S, u: User, Path(id): Path<Uuid>) -> J {
    let n = sqlx::query("delete from products where id=$1 and household_id=$2").bind(id).bind(u.hh).execute(&app.db).await?.rows_affected();
    if n == 0 {
        return Err(not_found("Product"));
    }
    reprice_quietly(&app, u.hh, "product verwijderd").await;
    Ok(Json(json!({"ok": true})))
}
async fn price_history(State(app): S, u: User, Path(id): Path<Uuid>) -> J {
    let h = jobs::history(&app, u.hh, id).await?;
    Ok(Json(json!({"history": h.iter().map(|x| json!({"at": x.0, "cents": x.1, "regular": x.2})).collect::<Vec<_>>(), "median_28d": pricing::median_regular(&h, Utc::now())})))
}
async fn import_csv(State(app): S, u: User, body: String) -> J {
    Ok(Json(sources::import_csv(&app, u.hh, &body, Utc::now()).await?))
}
async fn import_checkjebon(State(app): S, u: User) -> J {
    u.admin()?;
    match sources::fetch_checkjebon(&app).await {
        Ok(_) => Ok(Json(sources::apply_checkjebon(&app, u.hh, Utc::now()).await?)),
        Err(e) => {
            sources::status(&app, u.hh, "Checkjebon", Err(e.clone())).await?;
            Err(ApiError::new(502, "bron", format!("Prijzen ophalen mislukt: {e}. De vorige prijzen blijven gelden.")))
        }
    }
}
async fn import_offers(State(app): S, u: User) -> J {
    u.admin()?;
    if !prijsprofeet::on(&db::settings(&app.db, u.hh).await?.0) {
        return Err(invalid("prijsprofeet", "Zet aanbiedingen eerst aan bij Instellingen."));
    }
    prijsprofeet::refresh(&app).await?;
    Ok(Json(json!({"started": true})))
}
/// F117 en de foutmeldingen van F114.
async fn source_status(State(app): S, u: User) -> J {
    let w = world_now(&app, u.hh).await?;
    let src: Vec<Value> = db::docs(&app.db, u.hh, "bron").await?;
    let needed: std::collections::BTreeSet<&str> = w.recipes.iter().flat_map(|r| r.ingredients.iter().map(|a| a.slug.as_str())).collect();
    let fresh = |p: &&Product| p.price_at.is_some_and(|t| (Utc::now() - t).num_days() <= w.settings.max_price_age_days) && !p.estimated;
    let cover: Vec<Value> = w.stores.iter().filter(|s| s.active).map(|s| {
        let has = |f: bool| needed.iter().filter(|g| w.products.iter().filter(|p| p.chain == s.chain && p.group == **g && p.price_cents.is_some()).any(|p| !f || fresh(&p))).count();
        json!({"store": s.name, "chain": s.chain, "needed": needed.len(), "priced": has(false), "fresh": has(true), "allergens_known": w.products.iter().filter(|p| p.chain == s.chain && p.allergens.is_some()).count(), "products": w.products.iter().filter(|p| p.chain == s.chain).count()})
    }).collect();
    let errors = sqlx::query("select kind, error, at from jobs where (household_id=$1 or household_id is null) and status='mislukt' and at > now() - interval '7 days' order by at desc limit 20").bind(u.hh).fetch_all(&app.db).await?;
    let last: Option<DateTime<Utc>> = sqlx::query_scalar("select max(created_at) from plans where household_id=$1").bind(u.hh).fetch_one(&app.db).await?;
    let queue: i64 = sqlx::query_scalar("select count(*) from jobs where status='bezig'").fetch_one(&app.db).await?;
    Ok(Json(json!({"sources": src, "coverage": cover, "chains": sources::CHAINS.map(|c| json!({"id": c.0, "name": c.1})), "errors": errors.iter().map(|r| json!({"kind": r.get::<String,_>(0), "error": r.get::<Option<String>,_>(1), "at": r.get::<DateTime<Utc>,_>(2)})).collect::<Vec<_>>(),
        "last_plan": last, "queue": queue, "free_bytes": free_bytes(&app.cfg.data_dir), "backups": backup::overview(&app).into_iter().take(5).collect::<Vec<_>>()})))
}
fn free_bytes(p: &std::path::Path) -> Option<u64> {
    let o = std::process::Command::new("df").args(["-kP"]).arg(p).output().ok()?;
    String::from_utf8(o.stdout).ok()?.lines().nth(1)?.split_whitespace().nth(3)?.parse::<u64>().ok().map(|k| k * 1024)
}
async fn parse_rule(State(app): S, u: User, Json(b): Json<Text>) -> J {
    let w = world_now(&app, u.hh).await?;
    Ok(Json(ai::rule(&app, u.hh, &w, &b.text).await?))
}
async fn parse_speech(State(app): S, u: User, Json(b): Json<Text>) -> J {
    let w = world_now(&app, u.hh).await?;
    Ok(Json(ai::speech(&app, u.hh, &w, &b.text).await?))
}
async fn parse_folder(State(app): S, u: User, Json(b): Json<Text>) -> J {
    let w = world_now(&app, u.hh).await?;
    let mut v = ai::folder(&app, u.hh, &w, &b.text).await?;
    for o in v["offers"].as_array_mut().into_iter().flatten() {
        let hits: Vec<&Product> = w.products.iter().filter(|p| Some(p.group.as_str()) == o["group"].as_str() && Some(p.chain.as_str()) == o["chain"].as_str()).collect();
        o["products"] = json!(hits.iter().map(|p| json!({"id": p.id, "name": p.name})).collect::<Vec<_>>());
    }
    Ok(Json(v))
}

// ---------- Bonnen, cijfers, delen ----------

#[derive(Deserialize)]
struct ReceiptReq {
    text: String,
    purchase_id: Option<Uuid>,
    #[serde(default)]
    confirm: bool,
}
/// F059/F069: eerst tonen, pas na bevestiging bewaren. Een bon vult aan en boekt nooit dubbel.
async fn receipt(State(app): S, u: User, Json(b): Json<ReceiptReq>) -> J {
    let w = world_now(&app, u.hh).await?;
    let r = text::parse_receipt(&b.text);
    let row = sqlx::query("select id, trip_id, receipt_hash from purchases where household_id=$1 and ($2::uuid is null or id=$2) order by at desc limit 1").bind(u.hh).bind(b.purchase_id).fetch_optional(&app.db).await?;
    let used: Option<Uuid> = sqlx::query_scalar("select id from purchases where household_id=$1 and receipt_hash=$2").bind(u.hh).bind(&r.hash).fetch_optional(&app.db).await?;
    let mut cmp = vec![];
    if let Some(t) = row.as_ref().and_then(|x| x.get::<Option<Uuid>, _>(1)) {
        let mut c = app.db.acquire().await?;
        let t = load_trip(&mut c, u.hh, t).await?;
        let lines: Vec<planner::Line> = t.items.iter().filter(|i| i.state == "gepakt").map(|i| i.line.clone()).collect();
        cmp = compare_receipt(&lines, &r, &w.ings);
    }
    if b.confirm {
        if let Some(d) = used {
            return Ok(Json(json!({"receipt": r, "comparison": cmp, "already_used": true, "purchase_id": d})));
        }
        let id: Uuid = row.ok_or_else(|| ApiError::new(409, "geen_aankoop", "Rond eerst de winkelronde af."))?.get(0);
        let total = r.total.ok_or_else(|| invalid("text", "Het totaal van de bon is niet gelezen. Vul het betaalde bedrag zelf in."))?;
        sqlx::query("update purchases set paid_cents=$2, receipt_hash=$3 where id=$1").bind(id).bind(total).bind(&r.hash).execute(&app.db).await?;
        changed(&app.db, u.hh, "aankoop", &id.to_string()).await?;
    }
    Ok(Json(json!({"receipt": r, "comparison": cmp, "already_used": used.is_some()})))
}
async fn stats(State(app): S, u: User) -> J {
    let now = Utc::now();
    let (s, _) = db::settings(&app.db, u.hh).await?;
    let rows = sqlx::query("select id, shop_date, chain, expected_cents, paid_cents, stock_pot_cents, data from purchases where household_id=$1 order by shop_date desc limit 60").bind(u.hh).fetch_all(&app.db).await?;
    let list: Vec<Value> = rows.iter().map(|r| {
        let (e, p, d): (i64, Option<i64>, Value) = (r.get(3), r.get(4), r.get(6));
        let home = d["home_cents"].as_i64();
        json!({"id": r.get::<Uuid,_>(0), "shop_date": r.get::<NaiveDate,_>(1), "chain": r.get::<String,_>(2), "expected_cents": e, "paid_cents": p, "difference_cents": p.map(|p| p - e), "home_cents": home, "home_store": d["home_store"], "saving_cents": home.map(|h| h - p.unwrap_or(e))})
    }).collect();
    let saved: i64 = list.iter().filter_map(|x| x["saving_cents"].as_i64()).sum();
    Ok(Json(json!({"purchases": list, "saving_cents": saved, "measured": list.iter().filter(|x| !x["saving_cents"].is_null()).count(), "month": month_budget(&app, u.hh, &s, today(&s, now)).await?})))
}
async fn proposals(State(app): S, u: User) -> J {
    let w = world_now(&app, u.hh).await?;
    Ok(Json(json!(w.eaters.iter().flat_map(|e| text::infer_preferences(e, &w.ratings, &w.recipes, &w.ings)).collect::<Vec<_>>())))
}
/// F102: kort overzicht, zonder dieet- of accountgegevens.
async fn share(State(app): S, u: User) -> J {
    let p = my_plan(&app, &u).await?;
    let c = p.chosen().ok_or_else(|| not_found("Winkelplan"))?;
    let mut t = format!("Weekmenu vanaf {}\n", planner::nl_date(p.shop_date));
    for d in &c.dinners {
        t += &format!("{}: {}\n", planner::nl_date(d.date), d.name);
    }
    t += &format!("Boodschappen: {}, ongeveer {}", c.store_name, fmt_eur(c.checkout_cents));
    if prijsprofeet::on(&db::settings(&app.db, u.hh).await?.0) {
        t += &format!("\n{} (https://www.prijsprofeet.nl)", prijsprofeet::CREDIT);
    }
    Ok(Json(json!({ "text": t })))
}
/// F094: lijst voor een winkelmand; afrekenen doe je altijd zelf in de winkel-app.
async fn cart(State(app): S, u: User) -> J {
    let p = my_plan(&app, &u).await?;
    let c = p.chosen().ok_or_else(|| not_found("Winkelplan"))?;
    let known = db::products(&app.db, u.hh).await?;
    let ext = |l: &planner::Line| l.product_id.and_then(|i| known.iter().find(|p| p.id == i)).and_then(|p| p.external_id.clone()).filter(|e| !e.starts_with("eigen-"));
    let csv: String = std::iter::once("aantal;artikel;artikelcode".to_string()).chain(c.lines.iter().map(|l| format!("{};{};{}", l.count, l.name.replace(';', ","), ext(l).unwrap_or_default()))).collect::<Vec<_>>().join("\n");
    Ok(Json(json!({"store": c.store_name, "chain": c.chain, "text": c.lines.iter().map(|l| format!("{}x {}", l.count, l.name)).collect::<Vec<_>>().join("\n"), "csv": csv, "note": "Plak de lijst in de app of website van de winkel en controleer daar aantallen en prijzen. Leon Food Manager bestelt en betaalt niets."})))
}
async fn notifications(State(app): S, u: User) -> J {
    let r = sqlx::query("update notifications set delivered_at=now() where id in (select id from notifications where user_id=$1 and delivered_at is null and due_at <= now() order by due_at limit 20) and exists(select 1 from users where id=$1 and notify) returning id, title, body, due_at").bind(u.id).fetch_all(&app.db).await?;
    Ok(Json(json!(r.iter().map(|x| json!({"id": x.get::<Uuid,_>(0), "title": x.get::<String,_>(1), "body": x.get::<String,_>(2), "at": x.get::<DateTime<Utc>,_>(3)})).collect::<Vec<_>>())))
}
/// F006: alleen begin en einde worden bewaard; titels en deelnemers nooit.
async fn calendar(State(app): S, u: User, body: String) -> J {
    let (s, _) = db::settings(&app.db, u.hh).await?;
    if !s.calendar_consent {
        return Err(ApiError::new(403, "geen_toestemming", "Geef eerst toestemming voor de agenda bij Instellingen."));
    }
    let z = tz(&s);
    let now = Utc::now();
    let busy: Vec<_> = schedule::parse_ics_busy(&body, z).into_iter().filter(|b| b.1 > now && b.0 < now + chrono::Duration::days(21)).collect();
    let dinner = chrono::NaiveTime::parse_from_str(&s.dinner_time, "%H:%M").unwrap_or(chrono::NaiveTime::from_hms_opt(18, 0, 0).unwrap());
    let mut tx = app.db.begin().await?;
    sqlx::query("delete from busy_times where household_id=$1").bind(u.hh).execute(&mut *tx).await?;
    let mut days = std::collections::BTreeSet::new();
    for (a, b) in &busy {
        sqlx::query("insert into busy_times values ($1,$2,$3) on conflict do nothing").bind(u.hh).bind(a).bind(b).execute(&mut *tx).await?;
        let (la, lb) = (a.with_timezone(&z).naive_local(), b.with_timezone(&z).naive_local());
        let at = la.date().and_time(dinner);
        if la < at && lb > at - chrono::Duration::hours(1) {
            days.insert(la.date());
        }
    }
    let w = world_now(&app, u.hh).await?;
    for d in &days {
        let t = DayTemplate { busy: true, ..schedule::day(&w.settings, &w.overrides, *d) };
        db::put_doc(&mut tx, u.hh, "dag", db::day_id(*d), &json!({"date": d, "day": t}), None).await?;
    }
    tx.commit().await?;
    replan_quietly(&app, u.hh, "agenda").await;
    Ok(Json(json!({"busy": busy.len(), "quick_evenings": days})))
}

// ---------- Keuken, V3, updates, beheer ----------

async fn kitchen_token(State(app): S, u: User) -> J {
    u.admin()?;
    let (s, _) = db::settings(&app.db, u.hh).await?;
    if !*s.integrations.get("smart_home").unwrap_or(&false) {
        return Err(ApiError::new(409, "uitgeschakeld", "Zet het keukenoverzicht eerst aan."));
    }
    sqlx::query("delete from sessions s using users u where u.id=s.user_id and u.household_id=$1 and s.scope='keuken'").bind(u.hh).execute(&app.db).await?;
    Ok(Json(json!({"token": session(&app, u.id, "keuken", "keuken", 365.0).await?})))
}
/// F119: alleen-lezen, zonder dieet- of prijsgegevens.
async fn kitchen(State(app): S, Kitchen(u): Kitchen) -> J {
    let (s, _) = db::settings(&app.db, u.hh).await?;
    if u.kitchen && !*s.integrations.get("smart_home").unwrap_or(&false) {
        return Err(ApiError::new(403, "uitgeschakeld", "Het keukenoverzicht staat uit."));
    }
    let now = Utc::now();
    let d = today(&s, now);
    let p = current_plan(&app, u.hh, d).await?;
    let w = db::world(&app.db, u.hh, now, p.as_ref().map_or(d, |p| p.shop_date)).await?;
    let ds = p.as_ref().and_then(|p| p.chosen()).map(|c| c.dinners.clone()).unwrap_or_default();
    let t = ds.iter().find(|x| x.date == d);
    Ok(Json(json!({"date": d, "observed_at": now, "today": t.map(|t| json!({"name": t.name, "minutes": t.minutes, "start": t.shares.iter().filter_map(|s| s.start_cooking.clone()).min(), "recipe": w.recipe(&t.recipe_id).map(|r| recipe_view(&w, r, Some(t)))})),
        "week": ds.iter().map(|x| json!({"date": x.date, "name": x.name})).collect::<Vec<_>>(), "use_first": w.lots.iter().filter(|l| l.expires.is_some_and(|e| e <= d + Days::new(3))).map(|l| json!({"name": l.name, "expires": l.expires})).collect::<Vec<_>>()})))
}
async fn integrations(State(app): S, u: User) -> J {
    u.admin()?;
    Ok(Json(v3::status(&app).await))
}
async fn hub_enroll(State(app): S, u: User) -> J {
    u.admin()?;
    Ok(Json(v3::enroll(&app).await?))
}
async fn hub_unlink(State(app): S, u: User) -> J {
    u.admin()?;
    Ok(Json(v3::unlink(&app).await?))
}
async fn gateway_register(State(app): S, u: User) -> J {
    u.admin()?;
    let (s, _) = db::settings(&app.db, u.hh).await?;
    if !*s.integrations.get("gateway").unwrap_or(&false) {
        return Err(ApiError::new(409, "uitgeschakeld", "Zet de Gateway-koppeling eerst aan."));
    }
    Ok(Json(v3::gateway_register(&app, &u.name).await?))
}
#[derive(Deserialize)]
struct Token {
    token: String,
}
/// Koppelt een aangemeld lokaal account na bevestiging aan het stabiele Hub-ID, nooit op naam of e-mail.
async fn hub_account(State(app): S, u: User, Json(b): Json<Token>) -> J {
    let c = v3::accept(&app, &b.token, true).await?;
    if c["token_use"] != "user" {
        return Err(v3::unauthorized("token_use_invalid"));
    }
    let r = sqlx::query("update users set external_sub=$2 where id=$1 and not exists(select 1 from users where external_sub=$2 and id<>$1)").bind(u.id).bind(c["sub"].as_str()).execute(&app.db).await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::new(409, "al_gekoppeld", "Dit universele account hoort al bij een ander profiel."));
    }
    Ok(Json(json!({"linked": true})))
}
async fn hub_login(State(app): S, h: HeaderMap, Json(b): Json<Token>) -> Res<Response> {
    let c = v3::accept(&app, &b.token, true).await?;
    if c["token_use"] != "user" {
        return Err(v3::unauthorized("token_use_invalid"));
    }
    let id: Uuid = sqlx::query_scalar("select id from users where external_sub=$1").bind(c["sub"].as_str()).fetch_optional(&app.db).await?.ok_or_else(|| ApiError::new(403, "niet_gekoppeld", "Meld je eerst lokaal aan en koppel daar het universele account."))?;
    // Kort, zodat een ingetrokken Hub-account binnen een uur geen toegang meer heeft.
    let t = session(&app, id, "volledig", "hub", 1.0 / 24.0).await?;
    Ok(with_cookie(&h, &t, json!({"ok": true})))
}
async fn hub_auth(app: &App, h: &HeaderMap, roles: &[&str], once: bool) -> Res<Value> {
    let t = h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).ok_or_else(|| v3::unauthorized("invalid_token"))?;
    let c = v3::accept(app, t, once).await?;
    let has = c["roles"].as_array().into_iter().flatten().filter_map(|r| r.as_str()).collect::<Vec<_>>();
    if c["token_use"] == "hub_service" || (!has.contains(&"kind") && has.iter().any(|r| roles.contains(r))) { Ok(c) } else { Err(ApiError::new(403, "forbidden", "Geen rechten.")) }
}
async fn c_discover(State(app): S, h: HeaderMap) -> J {
    hub_auth(&app, &h, &["admin", "operator", "viewer"], false).await?;
    Ok(Json(json!({"app_id": v3::APP_ID, "source_version": env!("CARGO_PKG_VERSION"), "schema_version": "1.0", "capabilities": ["read"], "permissions": ["weekplan:read"], "limits": {"max_age_s": {"weekplan": 691200}}, "timestamp_utc": Utc::now()})))
}
async fn c_health(State(app): S, h: HeaderMap) -> J {
    hub_auth(&app, &h, &["admin", "operator", "viewer"], false).await?;
    Ok(Json(v3::health(&app).await))
}
async fn c_items(State(app): S, h: HeaderMap) -> J {
    hub_auth(&app, &h, &["admin", "operator"], false).await?;
    Ok(Json(v3::items(&app).await?))
}
async fn c_link(State(app): S, h: HeaderMap) -> J {
    hub_auth(&app, &h, &["admin", "operator", "viewer"], false).await?;
    Ok(Json(v3::public(&v3::link(&app))))
}
async fn c_unlink(State(app): S, h: HeaderMap) -> J {
    hub_auth(&app, &h, &["admin"], true).await?;
    if h.get("idempotency-key").and_then(|v| v.to_str().ok()).is_none_or(|v| v.parse::<Uuid>().is_err()) {
        return Err(ApiError::new(400, "idempotency_key_required", "Idempotency-Key ontbreekt."));
    }
    Ok(Json(v3::unlink(&app).await?))
}
async fn unavailable() -> ApiError {
    ApiError::new(501, "capability_unavailable", "Deze app voert geen wijzigingen uit via de koppeling.")
}
async fn ai_report(State(app): S, u: User) -> J {
    u.admin()?;
    Ok(Json(ai::report(&app, u.hh).await?))
}
async fn backups(State(app): S, u: User) -> J {
    u.admin()?;
    Ok(Json(json!({"files": backup::overview(&app), "encrypted_copy": app.cfg.backup_copy_dir.is_some()})))
}
async fn backup_now(State(app): S, u: User) -> J {
    u.admin()?;
    Ok(Json(backup::run(&app, false).await?))
}
fn apk_dir(app: &App) -> Option<std::path::PathBuf> {
    // Een nieuwere APK in de datamap gaat vóór de meegeleverde.
    [app.cfg.data_dir.join("media/android"), "/app/android".into()].into_iter().filter(|d| d.join("latest.json").exists() && d.join("leon-food-manager.apk").exists())
        .max_by_key(|d| std::fs::read(d.join("latest.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v["versionCode"].as_i64()).unwrap_or(0))
}
/// F118: eigen updatebron. De app vergelijkt versie, controlesom en ondertekenaar.
async fn apk_info(State(app): S) -> J {
    let d = apk_dir(&app).ok_or_else(|| ApiError::new(404, "geen_apk", "Er staat nog geen Android-app klaar op deze server."))?;
    Ok(Json(serde_json::from_slice(&std::fs::read(d.join("latest.json")).map_err(|_| not_found("APK"))?)?))
}
async fn apk_file(State(app): S) -> Res<Response> {
    let d = apk_dir(&app).ok_or_else(|| not_found("APK"))?;
    let b = tokio::fs::read(d.join("leon-food-manager.apk")).await.map_err(|_| not_found("APK"))?;
    Ok(([(header::CONTENT_TYPE, "application/vnd.android.package-archive"), (header::CONTENT_DISPOSITION, "attachment; filename=\"leon-food-manager.apk\"")], b).into_response())
}
async fn live() -> J {
    Ok(Json(json!({"status": "ok"})))
}
async fn ready(State(app): S) -> Response {
    let ok = tokio::time::timeout(Duration::from_secs(3), sqlx::query("select 1 from households limit 1").execute(&app.db)).await.is_ok_and(|r| r.is_ok());
    (if ok { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE }, Json(json!({"status": if ok { "ok" } else { "database niet bereikbaar" }, "version": env!("CARGO_PKG_VERSION")}))).into_response()
}

macro_rules! asset {
    ($f:literal, $t:literal) => {
        get(|| async { ([(header::CONTENT_TYPE, $t), (header::CACHE_CONTROL, "no-cache")], include_str!(concat!("../web/", $f))) })
    };
}

pub fn router(app: App) -> Router {
    let v1 = Router::new()
        .route("/setup", get(setup_status).post(setup))
        .route("/login", post(login))
        .route("/logout", post(logout))
        .route("/me", get(me))
        .route("/me/password", post(change_password))
        .route("/me/hub", post(hub_account))
        .route("/login/hub", post(hub_login))
        .route("/users", get(users))
        .route("/users/{id}", put(edit_user).delete(delete_user))
        .route("/pair", post(pair))
        .route("/pair/claim", post(pair_claim))
        .route("/invite", post(invite))
        .route("/invite/accept", post(invite_accept))
        .route("/settings", get(get_settings).put(put_settings))
        .route("/rules/confirm", post(confirm_rules))
        .route("/docs/{kind}", get(list_docs))
        .route("/docs/{kind}/{id}", put(put_doc).delete(delete_doc))
        .route("/week", get(week))
        .route("/stores", get(|s: S, u: User| list_docs(s, u, Path("winkel".into()))))
        .route("/plans", post(plans))
        .route("/plans/{id}", get(plan_get))
        .route("/plans/{id}/accept", post(plan_accept))
        .route("/jobs/{id}", get(job))
        .route("/plan/lock", post(lock))
        .route("/plan/options", get(swap_list))
        .route("/plan/swap", post(swap))
        .route("/plan/fix", post(fix))
        .route("/plan/move", post(move_day))
        .route("/plan/store", post(choose_store))
        .route("/plan/compare", get(compare))
        .route("/plan/days", get(compare_days))
        .route("/plan/share", get(share))
        .route("/plan/cart", get(cart))
        .route("/recipes", get(recipes))
        .route("/recipes/import", post(recipe_import))
        .route("/recipes/adapt", post(adapt))
        .route("/recipes/simplify", post(simplify))
        .route("/recipes/{id}", get(recipe))
        .route("/emergency", get(emergency))
        .route("/cook-help", post(cook_help))
        .route("/trips", post(trip_start))
        .route("/trips/{id}", get(trip_get))
        .route("/trips/{id}/items/{item}/alternatives", get(trip_alternatives))
        .route("/events", post(event))
        .route("/purchases", post(purchases))
        .route("/changes", get(changes))
        .route("/stock", get(stock))
        .route("/stock/shelf", post(shelf))
        .route("/products", get(products))
        .route("/products/barcode/{ean}", get(barcode))
        .route("/products/{id}", put(put_product).delete(delete_product))
        .route("/products/{id}/history", get(price_history))
        .route("/import/prices", post(import_csv))
        .route("/import/checkjebon", post(import_checkjebon))
        .route("/import/offers", post(import_offers))
        .route("/sources", get(source_status))
        .route("/parse/rule", post(parse_rule))
        .route("/parse/speech", post(parse_speech))
        .route("/parse/folder", post(parse_folder))
        .route("/receipts", post(receipt))
        .route("/stats", get(stats))
        .route("/proposals", get(proposals))
        .route("/notifications", get(notifications))
        .route("/calendar", post(calendar))
        .route("/kitchen", get(kitchen))
        .route("/kitchen/token", post(kitchen_token))
        .route("/integrations", get(integrations))
        .route("/integrations/hub/enroll", post(hub_enroll))
        .route("/integrations/hub/unlink", post(hub_unlink))
        .route("/integrations/gateway/register", post(gateway_register))
        .route("/ai", get(ai_report))
        .route("/backups", get(backups).post(backup_now))
        .route("/updates/android", get(apk_info))
        .route("/updates/android/apk", get(apk_file))
        .route("/openapi.json", get(|| async { Json(openapi()) }))
        .fallback(|| async { not_found("Pagina") });
    let connector = Router::new()
        .route("/discover", get(c_discover))
        .route("/health", get(c_health))
        .route("/items", get(c_items))
        .route("/events", get(|| async { Json(json!({"events": [], "next_cursor": null})) }))
        .route("/evidence/{id}", get(unavailable))
        .route("/propose", post(unavailable))
        .route("/apply", post(unavailable))
        .route("/rollback", post(unavailable))
        .route("/hub-link", get(c_link))
        .route("/hub-link/unlink", post(c_unlink));
    let hdr = |k: &'static str, v: &'static str| tower_http::set_header::SetResponseHeaderLayer::overriding(header::HeaderName::from_static(k), HeaderValue::from_static(v));
    Router::new()
        .nest("/api/v1", v1)
        .nest("/connector/v1", connector)
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .route("/healthz", get(live))
        .route("/readyz", get(ready))
        .route("/", asset!("index.html", "text/html; charset=utf-8"))
        .route("/keuken", asset!("keuken.html", "text/html; charset=utf-8"))
        .route("/app.js", asset!("app.js", "text/javascript; charset=utf-8"))
        .route("/keuken.js", asset!("keuken.js", "text/javascript; charset=utf-8"))
        .route("/app.css", asset!("app.css", "text/css; charset=utf-8"))
        .route("/manifest.webmanifest", asset!("manifest.webmanifest", "application/manifest+json"))
        .route("/icon.svg", asset!("icon.svg", "image/svg+xml"))
        .layer(DefaultBodyLimit::max(5 * 1024 * 1024))
        .layer(hdr("content-security-policy", "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; frame-ancestors 'self'; base-uri 'none'; form-action 'self'"))
        .layer(hdr("x-content-type-options", "nosniff"))
        .layer(hdr("referrer-policy", "no-referrer"))
        .layer(tower_http::compression::CompressionLayer::new())
        .with_state(app)
}

/// (methode, pad, omschrijving, aanmelden nodig). Een test vergelijkt deze lijst met de router.
pub const ROUTES: &[(&str, &str, &str, bool)] = &include!("routes.in");

pub fn openapi() -> Value {
    let mut paths: BTreeMap<String, Value> = BTreeMap::new();
    for (m, p, d, auth) in ROUTES {
        let params: Vec<Value> = p.split('/').filter(|s| s.starts_with('{')).map(|s| json!({"name": s.trim_matches(['{', '}']), "in": "path", "required": true, "schema": {"type": "string"}})).collect();
        let mut op = json!({"summary": d, "parameters": params, "responses": {"200": {"description": "Gelukt"}, "4XX": {"description": "Fout", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Fout"}}}}}});
        if *p == "/plans" {
            op["responses"]["202"] = json!({"description": "Taak gestart; volg /jobs/{id}"});
        }
        if ["/events", "/purchases"].contains(p) {
            op["requestBody"] = json!({"required": true, "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Event"}}}});
            op["responses"]["409"] = json!({"description": "Tegenstrijdig aantal; geeft huidige versie en beide keuzes"});
            op["responses"]["422"] = json!({"description": "Ongeldige waarde; noemt het veld"});
        }
        op["security"] = if *auth { json!([{"bearer": []}, {"cookie": []}]) } else { json!([]) };
        paths.entry(p.to_string()).or_insert(json!({}))[m.to_lowercase()] = op;
    }
    json!({"openapi": "3.1.0", "info": {"title": "Leon Food Manager", "version": env!("CARGO_PKG_VERSION"), "description": "Geld in hele centen, hoeveelheden in duizendsten van g, ml of stuk. Wijzigingen vanuit de browser vragen de kop X-LFM: 1."}, "servers": [{"url": "/api/v1"}], "paths": paths,
        "components": {"securitySchemes": {"bearer": {"type": "http", "scheme": "bearer"}, "cookie": {"type": "apiKey", "in": "cookie", "name": "lfm"}},
            "schemas": {"Fout": {"type": "object", "required": ["code", "message"], "properties": {"code": {"type": "string"}, "message": {"type": "string"}, "details": {}}},
                "Event": {"type": "object", "required": ["event_id", "device_id", "operation"], "properties": {"event_id": {"type": "string", "format": "uuid"}, "device_id": {"type": "string"}, "entity_id": {"type": ["string", "null"], "format": "uuid"}, "base_version": {"type": ["integer", "null"]},
                    "operation": {"type": "string", "enum": ["afvinken", "terugzetten", "aantal", "uitverkocht", "vervangen", "toevoegen", "voorraadtip", "aankoop", "voorraad", "partij", "partij_toevoegen", "gekookt", "portie_eten", "beoordelen"]}, "payload": {"type": "object"}}}}}})
}

