//! Optionele koppelingen met V3. Elk los aan en uit; de app werkt volledig zonder. F113, F119
//! Gebouwd tegen platformcontract 1.4; nog niet tegen de echte Hub of Gateway uitgevoerd.
use crate::{db, ApiError, App, Res};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use chrono::{DateTime, Utc};
use ed25519_dalek::{Signature, SigningKey, Verifier, VerifyingKey};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::time::Duration;

pub const APP_ID: &str = "leon-food-manager";

fn file(app: &App) -> PathBuf {
    app.cfg.data_dir.join("config").join("hub-link.json")
}
/// Onleesbaar bestand = geen vertrouwen.
pub fn link(app: &App) -> Value {
    match std::fs::read(file(app)) {
        Err(_) => json!({"state": "nooit_gekoppeld"}),
        Ok(b) => serde_json::from_slice::<Value>(&b).ok().filter(|v| v["schema_version"].as_str().is_some_and(|s| s.starts_with("1."))).unwrap_or(json!({"state": "onleesbaar"})),
    }
}
fn save(app: &App, v: &Value) -> Res<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let e = |x: std::io::Error| ApiError::new(500, "opslag", format!("Koppeling niet opgeslagen: {x}"));
    let f = file(app);
    std::fs::create_dir_all(f.parent().unwrap()).map_err(e)?;
    let tmp = f.with_extension("tmp");
    let mut o = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp).map_err(e)?;
    o.write_all(v.to_string().as_bytes()).and_then(|_| o.sync_all()).map_err(e)?;
    std::fs::rename(tmp, f).map_err(e)
}

pub fn thumbprint(x: &str) -> String {
    B64.encode(Sha256::digest(format!(r#"{{"crv":"Ed25519","kty":"OKP","x":"{x}"}}"#)))
}
pub fn fingerprint(jwt: &[String], policy: &[String]) -> String {
    let join = |v: &[String]| {
        let mut t: Vec<String> = v.iter().map(|x| thumbprint(x)).collect();
        t.sort();
        t.join(",")
    };
    let h = Sha256::digest(format!("jl-hub-keyset-v1\njwt:{}\npolicy:{}", join(jwt), join(policy)));
    let n = h[..10].iter().fold(0u128, |a, b| a << 8 | *b as u128);
    let s: String = (0..16).rev().map(|i| b"0123456789ABCDEFGHJKMNPQRSTVWXYZ"[(n >> (i * 5) & 31) as usize] as char).collect();
    s.as_bytes().chunks(4).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join("-")
}

/// Controleert een kortlevend Hub-bewijs met alleen gepinde sleutels. Geeft bij weigering de contractreden.
pub fn verify(link: &Value, token: &str, now: DateTime<Utc>) -> Result<Value, &'static str> {
    if link["state"] != "gekoppeld" {
        return Err("not_linked");
    }
    if token.starts_with("svc_") {
        return Err("service_token_not_accepted");
    }
    let p: Vec<&str> = token.split('.').collect();
    let part = |i: usize| p.get(i).and_then(|s| B64.decode(s).ok()).ok_or("invalid_token");
    if p.len() != 3 {
        return Err("invalid_token");
    }
    let head: Value = serde_json::from_slice(&part(0)?).map_err(|_| "invalid_token")?;
    if head["alg"] != "EdDSA" {
        return Err("invalid_token");
    }
    let x = link["pins"]["jwt"].as_array().into_iter().flatten().find(|k| k["kid"] == head["kid"]).and_then(|k| k["jwk"]["x"].as_str()).ok_or("unknown_key")?;
    let key: [u8; 32] = B64.decode(x).ok().and_then(|b| b.try_into().ok()).ok_or("unknown_key")?;
    let sig = Signature::from_slice(&part(2)?).map_err(|_| "invalid_token")?;
    VerifyingKey::from_bytes(&key).map_err(|_| "unknown_key")?.verify(format!("{}.{}", p[0], p[1]).as_bytes(), &sig).map_err(|_| "invalid_token")?;
    let c: Value = serde_json::from_slice(&part(1)?).map_err(|_| "invalid_token")?;
    let (Some(iat), Some(exp)) = (c["iat"].as_i64(), c["exp"].as_i64()) else { return Err("invalid_token") };
    let t = now.timestamp();
    if t > exp + 30 {
        return Err("token_expired");
    }
    if c["iss"] != "hub" || c["aud"] != APP_ID || iat > t + 30 || exp - iat > 120 {
        return Err("invalid_token");
    }
    if !["user", "hub_service"].contains(&c["token_use"].as_str().unwrap_or("")) {
        return Err("token_use_invalid");
    }
    if c["jti"].as_str().is_none_or(str::is_empty) {
        return Err("jti_missing");
    }
    if c["sub"].as_str().is_none_or(str::is_empty) {
        return Err("invalid_token");
    }
    Ok(c)
}
pub fn unauthorized(reason: &str) -> ApiError {
    ApiError::new(401, "unauthorized", "Niet toegestaan.").with(json!({ "reason": reason }))
}

async fn enabled(app: &App, name: &str) -> bool {
    sqlx::query_scalar::<_, bool>("select exists(select 1 from households where (settings->'integrations'->>$1)::bool)").bind(name).fetch_one(&app.db).await.unwrap_or(false)
}
/// Zoals `verify`, maar alleen met ingeschakelde koppeling en ieder bewijs hooguit één keer.
pub async fn accept(app: &App, token: &str, once: bool) -> Res<Value> {
    if !enabled(app, "hub").await {
        return Err(unauthorized("not_linked"));
    }
    let c = verify(&link(app), token, Utc::now()).map_err(unauthorized)?;
    if once {
        let name = format!("jti:{}", c["jti"].as_str().unwrap());
        sqlx::query("delete from links where name like 'jti:%' and (data->>'exp')::bigint < extract(epoch from now()) - 60").execute(&app.db).await?;
        let n = sqlx::query("insert into links (name, data) values ($1,$2) on conflict do nothing").bind(name).bind(json!({"exp": c["exp"]})).execute(&app.db).await?.rows_affected();
        if n == 0 {
            return Err(unauthorized("token_replayed"));
        }
    }
    Ok(c)
}

fn client() -> reqwest::Client {
    // Contract: geen redirects en geen proxy naar de Hub.
    reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).no_proxy().connect_timeout(Duration::from_secs(5)).timeout(Duration::from_secs(15)).build().expect("http-client")
}

pub async fn enroll(app: &App) -> Res<Value> {
    let bad = |m: String| ApiError::new(502, "koppeling", m);
    let (Some(url), Some(token)) = (&app.cfg.hub_url, &app.cfg.hub_token) else {
        return Err(ApiError::new(409, "niet_ingesteld", "Vul HUB_URL en HUB_ENROLLMENT_TOKEN in bij de app-instellingen in TrueNAS."));
    };
    let url = url.trim_end_matches('/');
    let key = SigningKey::generate(&mut rand::rngs::OsRng);
    let x = B64.encode(key.verifying_key().as_bytes());
    let body = json!({"app_id": APP_ID, "enrollment_token": token, "version": env!("CARGO_PKG_VERSION"), "base_url": null, "public_key_jwk": {"kty": "OKP", "crv": "Ed25519", "x": x, "kid": thumbprint(&x)}});
    let r = client().post(format!("{url}/api/v1/services/enroll")).json(&body).send().await.map_err(|e| bad(format!("Hub niet bereikbaar: {}", e.without_url())))?;
    let st = r.status();
    let v: Value = r.json().await.unwrap_or_default();
    if !st.is_success() {
        return Err(bad(format!("De Hub weigerde de koppeling ({}, {}).", st.as_u16(), v["code"].as_str().unwrap_or("geen code"))));
    }
    let xs = |v: &Value| -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|k| k["x"].as_str().map(Into::into)).collect() };
    let jwt = xs(&v["jwks"]["keys"]);
    let policy = match &v["policy_public_key"] {
        Value::Array(_) => xs(&v["policy_public_key"]),
        k => k["x"].as_str().map(|s| vec![s.to_string()]).unwrap_or_default(),
    };
    let fp = fingerprint(&jwt, &policy);
    if jwt.is_empty() || v["keyset_fingerprint"] != json!(fp) || app.cfg.hub_fingerprint.as_ref().is_some_and(|w| *w != fp) {
        return Err(bad("De sleutelvingerafdruk van de Hub klopt niet. Er is niets gekoppeld.".into()));
    }
    let svc = v["service_token"].as_str().filter(|s| s.starts_with("svc_")).ok_or_else(|| bad("Antwoord van de Hub is onvolledig.".into()))?;
    let me = client().get(format!("{url}/api/v1/services/self")).bearer_auth(svc).send().await.map_err(|e| bad(e.without_url().to_string()))?;
    if !me.status().is_success() {
        return Err(bad("De Hub bevestigde de koppeling niet.".into()));
    }
    let now = Utc::now();
    let pin = |v: &[String]| v.iter().map(|x| json!({"kid": thumbprint(x), "jwk": {"kty": "OKP", "crv": "Ed25519", "x": x}, "thumbprint": thumbprint(x), "pinned_at": now, "source": "enroll"})).collect::<Vec<_>>();
    let l = json!({"schema_version": "1.3", "state": "gekoppeld", "app_id": APP_ID, "hub_url": url, "service_id": v["service_id"], "via": "token", "first_linked_at": now, "linked_at": now, "confirmed_at": now,
        "service_token": svc, "service_token_last4": &svc[svc.len().saturating_sub(4)..], "pins": {"jwt": pin(&jwt), "policy": pin(&policy), "keyset_fingerprint": fp, "rotation_sequence": v["rotation_sequence"]}, "last_error": null});
    save(app, &l)?;
    Ok(public(&l))
}
/// Witte lijst: nooit het token zelf.
pub fn public(l: &Value) -> Value {
    json!({"state": l["state"], "hub_url": l["hub_url"], "linked_at": l["linked_at"], "service_token_last4": l["service_token_last4"], "keyset_fingerprint": l["pins"]["keyset_fingerprint"],
        "rotation_sequence": l["pins"]["rotation_sequence"], "pinned_kids": {"jwt": kids(&l["pins"]["jwt"]), "policy": kids(&l["pins"]["policy"])}})
}
fn kids(v: &Value) -> Vec<Value> {
    v.as_array().into_iter().flatten().map(|k| k["kid"].clone()).collect()
}
/// Lokale accounts en gegevens blijven staan; alleen Hub-sessies stoppen.
pub async fn unlink(app: &App) -> Res<Value> {
    let l = link(app);
    let n = json!({"schema_version": "1.3", "state": "ontkoppeld", "app_id": APP_ID, "first_linked_at": l["first_linked_at"], "unlinked_at": Utc::now()});
    save(app, &n)?;
    drop_sessions(app).await?;
    Ok(public(&n))
}
pub async fn drop_sessions(app: &App) -> Res<()> {
    sqlx::query("delete from sessions where label='hub'").execute(&app.db).await?;
    Ok(())
}

pub async fn health(app: &App) -> Value {
    let now = Utc::now();
    let dbok = sqlx::query("select 1").execute(&app.db).await.is_ok();
    let failed: i64 = sqlx::query_scalar("select count(*) from jobs where status='mislukt' and at > now() - interval '1 day'").fetch_one(&app.db).await.unwrap_or(0);
    let busy: i64 = sqlx::query_scalar("select count(*) from jobs where status='bezig'").fetch_one(&app.db).await.unwrap_or(0);
    let st = if !dbok { "down" } else if failed > 0 { "degraded" } else { "healthy" };
    json!({"status": st, "observed_at": now, "reason_code": if !dbok { json!("database") } else if failed > 0 { json!("jobs_mislukt") } else { Value::Null },
        "checks": [{"name": "database", "status": if dbok { "healthy" } else { "down" }, "observed_at": now, "detail": {}},
                   {"name": "jobs", "status": if failed > 0 { "degraded" } else { "healthy" }, "observed_at": now, "detail": {"bezig": busy, "mislukt": failed}},
                   {"name": "hub_link", "status": if link(app)["state"] == "gekoppeld" { "healthy" } else { "unknown" }, "observed_at": now, "detail": {}}]})
}

pub async fn heartbeat(app: &App, now: DateTime<Utc>) {
    let l = link(app);
    let (Some(url), Some(tok)) = (l["hub_url"].as_str(), l["service_token"].as_str()) else { return };
    let h = health(app).await;
    let checks: Vec<Value> = h["checks"].as_array().into_iter().flatten().map(|c| json!({"name": c["name"], "status": c["status"], "detail": c["detail"].to_string()})).collect();
    // De check hub_link is onbekend vóór koppeling en hoort dan niet in een hartslag.
    let body = json!({"status": h["status"], "observed_at": now, "verwacht_interval_s": 120, "checks": checks});
    if let Err(e) = client().post(format!("{url}/api/v1/monitoring/heartbeat")).bearer_auth(tok).json(&body).send().await.and_then(|r| r.error_for_status()) {
        tracing::warn!("hartslag naar de Hub mislukt: {}", e.without_url());
    }
}

/// Registreert de app bij de Gateway, uitsluitend op verzoek van de beheerder en alleen voor het thuisnetwerk.
pub async fn gateway_register(app: &App, actor: &str) -> Res<Value> {
    let (Some(url), Some(up), Some(key)) = (&app.cfg.gateway_url, &app.cfg.gateway_upstream, &app.cfg.gateway_proxy_key) else {
        return Err(ApiError::new(409, "niet_ingesteld", "Vul GATEWAY_URL, GATEWAY_UPSTREAM en GATEWAY_PROXY_KEY in bij de app-instellingen."));
    };
    let r = client().post(format!("{}/api/v1/integrations/register", url.trim_end_matches('/'))).header("X-Gateway-Proxy-Key", key).header("X-Actor", actor).header("X-Role", "admin")
        .json(&json!({"schema_version": 1, "name": "werkapp-food", "upstream": up, "access_mode": "local_only"})).send().await.map_err(|e| ApiError::new(502, "gateway", format!("Gateway niet bereikbaar: {}", e.without_url())))?;
    if !r.status().is_success() {
        return Err(ApiError::new(502, "gateway", format!("Gateway weigerde de registratie ({}).", r.status().as_u16())));
    }
    Ok(json!({"registered": true, "access_mode": "local_only"}))
}

pub async fn status(app: &App) -> Value {
    json!({"hub": {"enabled": enabled(app, "hub").await, "configured": app.cfg.hub_url.is_some(), "link": public(&link(app))},
        "gateway": {"enabled": enabled(app, "gateway").await, "configured": app.cfg.gateway_url.is_some() && app.cfg.gateway_upstream.is_some() && app.cfg.gateway_proxy_key.is_some()},
        "ai_studio": {"enabled": enabled(app, "ai_studio").await, "configured": app.cfg.ai_studio_url.is_some()},
        "smart_home": {"enabled": enabled(app, "smart_home").await, "note": "Alleen-lezen keukenoverzicht op /keuken"}})
}

pub async fn items(app: &App) -> Res<Value> {
    // Alleen aantallen: geen namen, menu's of dieetgegevens naar buiten.
    let hhs: Vec<uuid::Uuid> = sqlx::query_scalar("select id from households order by created_at").fetch_all(&app.db).await?;
    let mut out = vec![];
    for (i, hh) in hhs.iter().enumerate() {
        let (s, _) = db::settings(&app.db, *hh).await?;
        let p = crate::service::current_plan(app, *hh, crate::service::today(&s, Utc::now())).await?;
        out.push(json!({"id": format!("huishouden-{}", i + 1), "type": "weekplan", "observed_at": p.as_ref().map(|p| p.created_at), "status": p.map(|p| p.status)}));
    }
    Ok(json!({"items": out, "next_cursor": null}))
}
