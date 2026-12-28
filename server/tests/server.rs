//! Integratietests tegen een echte PostgreSQL 16 en een echte HTTP-poort. Elke test heeft een eigen lege database.
//! Adres via TEST_DATABASE_URL, standaard postgres://postgres@localhost:5499/postgres
use chrono::{DateTime, Datelike, Days, Duration, NaiveDate, Utc};
use lfm::{api, backup, db, jobs, service, sources, v3, App, Config};
use reqwest::Client;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

struct Srv {
    app: App,
    url: String,
    dir: std::path::PathBuf,
}
#[derive(Clone)]
struct Dev {
    url: String,
    token: String,
    name: String,
}

async fn fresh_db() -> sqlx::PgPool {
    let base = std::env::var("TEST_DATABASE_URL").unwrap_or("postgres://postgres@localhost:5499/postgres".into());
    let admin = sqlx::PgPool::connect(&base).await.expect("PostgreSQL voor de tests");
    let name = format!("t{}", Uuid::new_v4().simple());
    sqlx::query(&format!("create database {name}")).execute(&admin).await.unwrap();
    admin.close().await;
    let (b, _) = base.rsplit_once('/').unwrap();
    sqlx::postgres::PgPoolOptions::new().max_connections(8).connect(&format!("{b}/{name}")).await.unwrap()
}
async fn start(edit: impl FnOnce(&mut Config)) -> Srv {
    let pool = fresh_db().await;
    db::MIGRATOR.run(&pool).await.unwrap();
    let dir = std::env::temp_dir().join(format!("lfm-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut cfg = Config::from_env();
    cfg.data_dir = dir.clone();
    edit(&mut cfg);
    let app = App { db: pool, cfg: Arc::new(cfg), http: Client::builder().no_proxy().build().unwrap() };
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let r = api::router(app.clone()).into_make_service_with_connect_info::<std::net::SocketAddr>();
    tokio::spawn(async move { axum::serve(l, r).await.unwrap() });
    Srv { app, url, dir }
}
fn http() -> Client {
    Client::builder().no_proxy().build().unwrap()
}
impl Dev {
    async fn call(&self, m: &str, p: &str, b: Option<Value>) -> (u16, Value) {
        let mut r = http().request(m.parse().unwrap(), format!("{}/api/v1{p}", self.url)).bearer_auth(&self.token);
        if let Some(b) = b {
            r = r.json(&b);
        }
        let r = r.send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
    }
    async fn get(&self, p: &str) -> Value {
        let (s, v) = self.call("GET", p, None).await;
        assert_eq!(s, 200, "GET {p}: {v}");
        v
    }
    async fn post(&self, p: &str, b: Value) -> Value {
        let (s, v) = self.call("POST", p, Some(b)).await;
        assert!(s < 300, "POST {p}: {s} {v}");
        v
    }
    async fn put(&self, p: &str, b: Value) -> Value {
        let (s, v) = self.call("PUT", p, Some(b)).await;
        assert_eq!(s, 200, "PUT {p}: {v}");
        v
    }
    fn ev(&self, op: &str, entity: Option<&Value>, payload: Value) -> Value {
        json!({"event_id": Uuid::new_v4(), "device_id": self.name, "entity_id": entity, "operation": op, "payload": payload})
    }
    async fn settings(&self, f: impl FnOnce(&mut Value)) {
        let mut s = self.get("/settings").await;
        f(&mut s["data"]);
        self.put("/settings", json!({"data": s["data"], "base_version": s["version"]})).await;
    }
    async fn hh(&self, app: &App) -> Uuid {
        let me = self.get("/me").await;
        sqlx::query_scalar("select household_id from users where id=$1").bind(me["id"].as_str().unwrap().parse::<Uuid>().unwrap()).fetch_one(&app.db).await.unwrap()
    }
    async fn plan(&self) -> Value {
        let j = self.post("/plans", json!({})).await["job_id"].as_str().unwrap().to_string();
        for _ in 0..600 {
            let s = self.get(&format!("/jobs/{j}")).await;
            if s["status"] != "bezig" {
                assert_eq!(s["status"], "klaar", "{s}");
                return self.get("/week").await;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        panic!("planning duurt te lang")
    }
}
async fn first_user(s: &Srv) -> Dev {
    let code = api::setup_code(&s.app).await.unwrap().unwrap();
    let r: Value = http().post(format!("{}/api/v1/setup", s.url)).json(&json!({"code": code, "username": "Leon", "password": "testwachtwoord1", "client": "android"})).send().await.unwrap().json().await.unwrap();
    let d = Dev { url: s.url.clone(), token: r["token"].as_str().unwrap_or_else(|| panic!("{r}")).into(), name: "telefoon-a".into() };
    d.settings(|x| x["integrations"] = json!({"checkjebon": false, "prijsprofeet": false})).await;
    d
}
async fn member(s: &Srv, admin: &Dev, name: &str) -> Dev {
    let c = admin.post("/invite", json!({})).await;
    let r: Value = http().post(format!("{}/api/v1/invite/accept", s.url)).json(&json!({"code": c["code"], "username": name, "password": "testwachtwoord2", "client": "android"})).send().await.unwrap().json().await.unwrap();
    Dev { url: s.url.clone(), token: r["token"].as_str().unwrap_or_else(|| panic!("{r}")).into(), name: "telefoon-b".into() }
}
/// Testprijzen: elk ingrediënt bij beide winkels één pak. Duidelijk gemerkt als test.
fn csv(factor: i64, day: NaiveDate) -> String {
    let mut o = "store_id,channel,sku,name,amount,unit,cents,valid_from,valid_until,source,observed_at,group,allergens\n".to_string();
    for (k, i) in lfm::domain::catalog::catalog().ingredients.values().enumerate() {
        for (j, c) in ["ah", "jumbo"].iter().enumerate() {
            let (a, u) = match i.unit { lfm::domain::Unit::G => (500, "g"), lfm::domain::Unit::Ml => (1000, "ml"), _ => (6, "stuk") };
            let al = if i.allergens.is_empty() { "geen".into() } else { i.allergens.join("+") };
            o += &format!("{c},winkel,{c}-{k},{},{a},{u},{},,,test,{day},{},{al}\n", i.name, (100 + (k as i64 * 37) % 200 + j as i64 * 15) * factor, i.slug);
        }
    }
    o
}
async fn import(d: &Dev, body: String) -> (u16, Value) {
    let r = http().post(format!("{}/api/v1/import/prices", d.url)).bearer_auth(&d.token).body(body).send().await.unwrap();
    (r.status().as_u16(), r.json().await.unwrap())
}
async fn stores(d: &Dev) -> Vec<Uuid> {
    let mut v = vec![];
    for (c, n) in [("ah", "Albert Heijn"), ("jumbo", "Jumbo")] {
        let id = Uuid::new_v4();
        d.put(&format!("/docs/winkel/{id}"), json!({"data": {"chain": c, "name": n, "active": true}})).await;
        v.push(id);
    }
    v
}
async fn confirm(d: &Dev) {
    let e = d.get("/docs/eter").await;
    let l: Vec<Value> = e.as_array().unwrap().iter().map(|x| json!({"id": x["data"]["id"], "allergies": x["data"]["allergies"], "diets": x["data"]["diets"]})).collect();
    d.post("/rules/confirm", json!({ "eaters": l })).await;
}
/// Volledige proefroute tot en met een actief weekplan.
async fn ready() -> (Srv, Dev) {
    let s = start(|_| {}).await;
    let d = first_user(&s).await;
    stores(&d).await;
    let (st, v) = import(&d, csv(1, Utc::now().date_naive())).await;
    assert_eq!(st, 200, "{v}");
    confirm(&d).await;
    (s, d)
}
fn chosen(w: &Value) -> Value {
    w["plan"]["advice"]["plans"].as_array().unwrap().iter().find(|p| p["store_id"] == w["plan"]["store_id"]).unwrap().clone()
}

#[tokio::test]
async fn f112_eerste_installatie_en_lokaal_beheer() {
    let s = start(|_| {}).await;
    let u = format!("{}/api/v1", s.url);
    assert_eq!(http().get(format!("{}/health/ready", s.url)).send().await.unwrap().status(), 200);
    assert_eq!(http().get(format!("{u}/week")).send().await.unwrap().status(), 401);
    let code = api::setup_code(&s.app).await.unwrap().unwrap();
    let body = |c: &str, p: &str| json!({"code": c, "username": "Leon", "password": p});
    let send = |b: Value| { let r = http().post(format!("{u}/setup")).json(&b); async move { r.send().await.unwrap() } };
    assert_eq!(send(body("FOUT-CODE", "testwachtwoord1")).await.status(), 403);
    assert_eq!(send(body(&code, "kort")).await.status(), 422);
    let r = send(body(&code, "testwachtwoord1")).await;
    assert_eq!(r.status(), 200);
    let c = r.headers()["set-cookie"].to_str().unwrap().to_string();
    assert!(c.contains("HttpOnly") && c.contains("SameSite=Strict"));
    let c = c.split(';').next().unwrap().to_string();
    // De code werkt precies één keer.
    assert_eq!(send(body(&code, "testwachtwoord1")).await.status(), 403);
    assert!(api::setup_code(&s.app).await.unwrap().is_none());
    // Een wijziging vanaf een andere site mist de kop en wordt geweigerd.
    let p = |h: bool| { let r = http().post(format!("{u}/plans")).header("cookie", &c).json(&json!({})); if h { r.header("x-lfm", "1") } else { r } };
    assert_eq!(p(false).send().await.unwrap().status(), 403);
    assert_eq!(p(true).send().await.unwrap().status(), 202);
    // Vijf foute wachtwoorden, dan wachten.
    for i in 0..6 {
        let st = http().post(format!("{u}/login")).json(&json!({"username": "leon", "password": "verkeerd-wachtwoord"})).send().await.unwrap().status();
        assert_eq!(st, if i < 5 { 401 } else { 429 });
    }
}

#[tokio::test]
async fn f082_proefroute_van_prijzen_tot_weekoverzicht() {
    let s = start(|_| {}).await;
    let d = first_user(&s).await;
    stores(&d).await;
    let (_, v) = import(&d, csv(1, Utc::now().date_naive())).await;
    assert!(v["imported"].as_i64().unwrap() > 100);
    // Zonder bevestigde dieetregels is het een voorbeeld en kan niemand vertrekken. F032
    let w = d.plan().await;
    assert_eq!(w["plan"]["demo"], true);
    let (st, e) = d.call("POST", "/trips", Some(json!({"plan_id": w["plan"]["id"]}))).await;
    assert_eq!((st, e["code"].as_str().unwrap()), (409, "dieetregels"));
    confirm(&d).await;
    let w = d.get("/week").await;
    let c = chosen(&w);
    assert_eq!(w["plan"]["demo"], false);
    assert_eq!(c["dinners"].as_array().unwrap().len(), 5);
    assert!(c["checkout_cents"].as_i64().unwrap() > 0 && w["plan"]["advice"]["winner"].is_string(), "{}", w["plan"]["advice"]["reason"]);
    // F083: recepten met hoeveelheden gaan mee voor offline gebruik.
    assert_eq!(w["recipes"].as_object().unwrap().len(), 5);
    assert!(w["recipes"].as_object().unwrap().values().all(|r| !r["steps"][0]["text"].as_str().unwrap().contains('{')));
}

#[tokio::test]
async fn f083_f084_twee_telefoons_offline_dubbel_en_herstart() {
    let (s, a) = ready().await;
    let b = member(&s, &a, "Huisgenoot").await;
    a.post("/events", a.ev("toevoegen", None, json!({"text": "melk"}))).await;
    let w = a.get("/week").await;
    let t = a.post("/trips", json!({"plan_id": w["plan"]["id"]})).await;
    // Twee keer op Vertrek geeft dezelfde ronde.
    assert_eq!(b.post("/trips", json!({"plan_id": w["plan"]["id"]})).await["id"], t["id"]);
    let milk = t["items"].as_array().unwrap().iter().find(|i| i["line"]["group"] == "melk").unwrap()["id"].clone();
    // A vinkt melk offline af; B voegt brood toe en vinkt melk ook af.
    let queued = a.ev("afvinken", Some(&milk), json!({}));
    b.post("/events", b.ev("toevoegen", None, json!({"text": "brood"}))).await;
    b.post("/events", b.ev("afvinken", Some(&milk), json!({}))).await;
    let r1 = a.post("/events", queued.clone()).await;
    let r2 = a.post("/events", queued.clone()).await;
    assert_eq!(r1, r2, "zelfde ontvangstbewijs");
    let t2 = a.get(&format!("/trips/{}", t["id"].as_str().unwrap())).await;
    let n = |g: &str| t2["items"].as_array().unwrap().iter().filter(|i| i["line"]["group"] == g).count();
    assert_eq!((n("melk"), n("brood")), (1, 1));
    assert_eq!(t2["items"].as_array().unwrap().iter().filter(|i| i["state"] == "gepakt").count(), 1);
    // Tegelijk hetzelfde event: nog steeds één bewijs.
    let e = a.ev("terugzetten", Some(&milk), json!({}));
    let v = tokio::join!(a.post("/events", e.clone()), b.post("/events", e.clone()), a.post("/events", e.clone()));
    assert!(v.0 == v.1 && v.1 == v.2);
}

#[tokio::test]
async fn f083_offline_toegevoegde_regel_kan_meteen_worden_afgevinkt() {
    let (_s, a) = ready().await;
    let w = a.get("/week").await;
    let t = a.post("/trips", json!({"plan_id": w["plan"]["id"]})).await;
    let add = a.ev("toevoegen", None, json!({"text": "tandpasta"}));
    a.post("/events", add.clone()).await;
    a.post("/events", a.ev("afvinken", Some(&add["event_id"]), json!({}))).await;
    let t = a.get(&format!("/trips/{}", t["id"].as_str().unwrap())).await;
    let x = t["items"].as_array().unwrap().iter().find(|i| i["line"]["group"] == "tandpasta").unwrap();
    assert_eq!(x["state"], "gepakt");
}

/// Dezelfde voorbeelden draaien in de Android-tests, zodat het bedrag zonder verbinding gelijk is. F092
#[test]
fn f092_gedeelde_rekenvoorbeelden_voor_android() {
    use lfm::domain::{pricing, *};
    let kinds = [OfferKind::UnitPrice { cents: 99 }, OfferKind::PercentOff { pct: 25 }, OfferKind::NForPrice { n: 2, cents: 300 }, OfferKind::BuyNPayM { n: 2, m: 1 }, OfferKind::BuyNPayM { n: 3, m: 2 }, OfferKind::SecondHalf];
    let (mut seed, mut out) = (7u64, vec![]);
    let mut rnd = |n: u64| { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (seed >> 33) % n };
    let store = Store { chain: "ah".into(), ..Default::default() };
    for _ in 0..60 {
        let ps: Vec<Product> = (0..1 + rnd(4)).map(|i| Product { id: Uuid::from_u128(i as u128 + 1), chain: "ah".into(), price_cents: Some(50 + rnd(400) as i64), deposit_cents: if rnd(4) == 0 { 15 } else { 0 }, ..Default::default() }).collect();
        let items: Vec<(&Product, i64)> = ps.iter().map(|p| (p, 1 + rnd(5) as i64)).collect();
        let day: NaiveDate = "2027-01-03".parse().unwrap();
        let offers: Vec<Offer> = (0..rnd(4)).map(|i| Offer { id: Uuid::from_u128(100 + i as u128), chain: "ah".into(), store_id: None, product_ids: ps.iter().filter(|_| rnd(2) == 0).map(|p| p.id).collect(), kind: kinds[rnd(6) as usize].clone(), valid_from: day, valid_to: day, needs_card: false, max_items: (rnd(3) == 0).then(|| 1 + rnd(4) as i64), private_to: None, confirmed: true }).collect();
        let t = lfm::domain::pricing::price_basket(&items, &offers, &lfm::domain::pricing::Ctx { date: day, store: &store, cards: &Default::default(), profiles: &[] });
        out.push(json!({"items": items.iter().map(|(p, n)| json!({"product_id": p.id, "unit_cents": p.price_cents, "deposit_each": p.deposit_cents, "count": n})).collect::<Vec<_>>(), "offers": offers, "total": t.total()}));
    }
    let f = concat!(env!("CARGO_MANIFEST_DIR"), "/../testdata/mand.json");
    let new = serde_json::to_string_pretty(&out).unwrap() + "\n";
    if std::env::var("LFM_VERNIEUW").is_ok() {
        std::fs::write(f, &new).unwrap();
    }
    assert_eq!(std::fs::read_to_string(f).unwrap(), new, "draai met LFM_VERNIEUW=1 na een bewuste wijziging");
}

#[tokio::test]
async fn f084_tegenstrijdig_aantal_geeft_409_en_ongeldig_veld_422() {
    let (_s, a) = ready().await;
    let w = a.get("/week").await;
    let t = a.post("/trips", json!({"plan_id": w["plan"]["id"]})).await;
    let i = &t["items"][0];
    let mut e = a.ev("aantal", Some(&i["id"]), json!({"count": 7}));
    e["base_version"] = i["version"].clone();
    a.post("/events", e).await;
    let mut e = a.ev("aantal", Some(&i["id"]), json!({"count": 9}));
    e["base_version"] = i["version"].clone();
    let (st, v) = a.call("POST", "/events", Some(e.clone())).await;
    let x = &v["error"]["details"];
    assert_eq!((st, x["huidig"].as_i64(), x["jouw"].as_i64()), (409, Some(7), Some(9)));
    assert_eq!(a.call("POST", "/events", Some(e)).await, (st, v), "ook een weigering is idempotent");
    let (st, v) = a.call("POST", "/events", Some(a.ev("aantal", Some(&i["id"]), json!({"count": -1})))).await;
    assert_eq!((st, v["error"]["details"]["veld"].as_str()), (422, Some("count")));
}

#[tokio::test]
async fn f062_f064_alleen_gekocht_wordt_voorraad_en_koken_verbruikt() {
    let (_s, a) = ready().await;
    let w = a.get("/week").await;
    let t = a.post("/trips", json!({"plan_id": w["plan"]["id"]})).await;
    let items = t["items"].as_array().unwrap();
    let skipped = items[0]["line"]["group"].as_str().unwrap().to_string();
    for i in &items[1..] {
        a.post("/events", a.ev("afvinken", Some(&i["id"]), json!({}))).await;
    }
    // F092: het mandbedrag volgt de vinkjes.
    let now = a.get(&format!("/trips/{}", t["id"].as_str().unwrap())).await;
    assert_eq!(now["taken_cents"].as_i64().unwrap() + items[0]["line"]["goods_cents"].as_i64().unwrap() - items[0]["line"]["discount_cents"].as_i64().unwrap(), now["expected_cents"].as_i64().unwrap());
    // Twee telefoons ronden tegelijk af: één aankoop.
    let (x, y) = tokio::join!(a.post("/purchases", a.ev("aankoop", Some(&t["id"]), json!({}))), a.post("/purchases", a.ev("aankoop", Some(&t["id"]), json!({}))));
    assert_eq!(x["result"]["purchase_id"], y["result"]["purchase_id"]);
    let st = a.get("/stock").await;
    let lots = st["lots"].as_array().unwrap();
    assert_eq!(lots.len(), items.len() - 1);
    assert!(!lots.iter().any(|l| l["lot"]["group"] == skipped.as_str()));
    // Na afronden is de lijst dicht.
    assert_eq!(a.call("POST", "/events", Some(a.ev("afvinken", Some(&items[0]["id"]), json!({})))).await.0, 409);
    let din = &chosen(&w)["dinners"][0];
    let sum = |v: &Value| v["lots"].as_array().unwrap().iter().map(|l| l["lot"]["qty"].as_i64().unwrap()).sum::<i64>();
    let cook = || a.ev("gekookt", None, json!({"date": din["date"], "recipe_id": din["recipe_id"]}));
    a.post("/events", cook()).await;
    let after = sum(&a.get("/stock").await);
    assert!(after < sum(&st));
    a.post("/events", cook()).await;
    assert_eq!(sum(&a.get("/stock").await), after, "twee keer gekookt telt één keer");
}

#[tokio::test]
async fn f087_na_vertrek_verandert_niets_stil() {
    let (s, a) = ready().await;
    let w = a.get("/week").await;
    let t = a.post("/trips", json!({"plan_id": w["plan"]["id"]})).await;
    assert_eq!(import(&a, csv(2, Utc::now().date_naive())).await.0, 200);
    let p = a.plan().await;
    assert_eq!(p["plan"]["id"], w["plan"]["id"], "actief plan blijft");
    let t2 = a.get(&format!("/trips/{}", t["id"].as_str().unwrap())).await;
    assert_eq!(t2["items"], t["items"]);
    let n: i64 = sqlx::query_scalar("select count(*) from plans where status='voorstel'").fetch_one(&s.app.db).await.unwrap();
    assert_eq!(n, 1);
}

#[tokio::test]
async fn f046_f117_foute_import_laat_vorige_prijzen_staan() {
    let (_s, a) = ready().await;
    let before = a.get("/products?q=ui").await;
    let head = "store_id,channel,sku,name,amount,unit,cents,valid_from,valid_until,source,observed_at\n";
    for (row, why) in [("ah,winkel,x,Ui,1,kg,-5,,,t,2026-12-28", "negatieve"), ("ah,winkel,x,Ui,1,kg,99,2026-13-01,,t,2026-12-28", "datum"), ("ah,winkel,x,Ui,1,bos,99,,,t,2026-12-28", "eenheid"), ("ah,winkel,x,Ui,1,kg,9.5,,,t,2026-12-28", "centen"), ("xx,winkel,x,Ui,1,kg,99,,,t,2026-12-28", "winkel")] {
        let (st, v) = import(&a, format!("{head}ah,winkel,ah-1,Goed,1,kg,1,,,t,2026-12-28\n{row}\n")).await;
        assert_eq!(st, 422);
        assert!(v["details"]["fouten"][0].as_str().unwrap().contains(why), "{v}");
    }
    assert_eq!(a.get("/products?q=ui").await, before);
    let src = a.get("/sources").await;
    let c = src["sources"].as_array().unwrap().iter().find(|x| x["name"] == "CSV-import").unwrap();
    assert!(c["error"].is_string() && c["last_success"].is_string());
    assert_eq!(src["coverage"][0]["fresh"], src["coverage"][0]["needed"]);
}

#[tokio::test]
async fn f115_backup_herstelt_exact_in_lege_database() {
    let copy = std::env::temp_dir().join(format!("kopie-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&copy).unwrap();
    let c2 = copy.clone();
    let s = start(|c| { c.backup_copy_dir = Some(c2); c.backup_passphrase = Some("proef-zin".into()); }).await;
    let a = first_user(&s).await;
    stores(&a).await;
    import(&a, csv(1, Utc::now().date_naive())).await;
    confirm(&a).await;
    let w = a.get("/week").await;
    let t = a.post("/trips", json!({"plan_id": w["plan"]["id"]})).await;
    a.post("/events", a.ev("afvinken", Some(&t["items"][0]["id"]), json!({}))).await;
    a.post("/purchases", a.ev("aankoop", Some(&t["id"]), json!({}))).await;
    let r = backup::run(&s.app, false).await.unwrap();
    let enc = std::fs::read(copy.join(r["encrypted_copy"].as_str().unwrap())).unwrap();
    assert!(backup::decrypt("fout", &enc).is_err());
    let gz = backup::decrypt("proef-zin", &enc).unwrap();
    assert_eq!(gz, std::fs::read(s.dir.join("exports").join(r["file"].as_str().unwrap())).unwrap());
    let want = backup::table_counts(&s.app.db).await.unwrap();
    let new = fresh_db().await;
    db::MIGRATOR.run(&new).await.unwrap();
    backup::restore(&new, &gz).await.unwrap();
    assert_eq!(backup::table_counts(&new).await.unwrap(), want, "elke rij gelijk");
    assert_eq!(backup::restore(&new, &gz).await.unwrap_err().status, 409, "nooit over bestaande gegevens heen");
    let mut bad = gz.clone();
    let n = bad.len();
    bad[n / 2] ^= 1;
    assert!(backup::verify(&bad).is_err());
    // De herstelde database werkt door: nieuwe wijziging krijgt een hoger volgnummer.
    let hh: Uuid = sqlx::query_scalar("select id from households").fetch_one(&new).await.unwrap();
    db::changed(&new, hh, "x", "y").await.unwrap();
}

#[tokio::test]
async fn f112_migratie_leeg_bestaand_en_gelijktijdig() {
    let p = fresh_db().await;
    let (a, b) = tokio::join!(db::MIGRATOR.run(&p), db::MIGRATOR.run(&p));
    a.unwrap();
    b.unwrap();
    db::MIGRATOR.run(&p).await.unwrap();
    let n: i64 = sqlx::query_scalar("select count(*) from _sqlx_migrations").fetch_one(&p).await.unwrap();
    assert_eq!(n as usize, db::MIGRATOR.iter().count());
}

#[tokio::test]
async fn f121_huishoudens_zijn_strikt_gescheiden() {
    let (s, a) = ready().await;
    let c = a.post("/invite", json!({"new_household": true})).await;
    let r: Value = http().post(format!("{}/api/v1/invite/accept", s.url)).json(&json!({"code": c["code"], "username": "Buren", "password": "testwachtwoord3", "client": "android"})).send().await.unwrap().json().await.unwrap();
    let b = Dev { url: s.url.clone(), token: r["token"].as_str().unwrap().into(), name: "buren".into() };
    let w = a.get("/week").await;
    let t = a.post("/trips", json!({"plan_id": w["plan"]["id"]})).await;
    let product = chosen(&w)["lines"][0]["product_id"].as_str().unwrap().to_string();
    let eater = a.get("/docs/eter").await[0]["data"]["id"].as_str().unwrap().to_string();
    let me = a.get("/me").await["id"].as_str().unwrap().to_string();
    let bw = b.get("/week").await;
    assert!(bw["plan"].is_null() && bw["trip"].is_null() && bw["stores"].as_array().unwrap().is_empty());
    assert_eq!(b.get("/docs/winkel").await, json!([]));
    assert_eq!(b.get("/products?q=ui").await["products"], json!([]));
    assert_eq!(b.get("/users").await.as_array().unwrap().len(), 1);
    for (m, p, body) in [
        ("GET", format!("/plans/{}", w["plan"]["id"].as_str().unwrap()), None),
        ("GET", format!("/trips/{}", t["id"].as_str().unwrap()), None),
        ("POST", "/trips".into(), Some(json!({"plan_id": w["plan"]["id"]}))),
        ("DELETE", format!("/docs/eter/{eater}"), None),
        ("DELETE", format!("/products/{product}"), None),
        ("DELETE", format!("/users/{me}"), None),
        ("PUT", format!("/users/{me}"), Some(json!({"notify": false, "eater_id": null}))),
        ("POST", "/pair".into(), Some(json!({"user_id": me}))),
        ("POST", "/events".into(), Some(b.ev("afvinken", Some(&t["items"][0]["id"]), json!({})))),
        ("POST", "/purchases".into(), Some(b.ev("aankoop", Some(&t["id"]), json!({})))),
        ("PUT", format!("/products/{product}"), Some(json!({"chain": "ah", "group": "ui", "name": "Gekaapt", "size": 1000, "price_cents": 1}))),
    ] {
        let (st, v) = b.call(m, &p, body).await;
        assert_eq!(st, 404, "{m} {p}: {v}");
    }
    let t2 = a.get(&format!("/trips/{}", t["id"].as_str().unwrap())).await;
    assert_eq!(t2["items"], t["items"]);
    let seq = b.get("/changes?cursor=0").await;
    assert!(seq["changes"].as_array().unwrap().iter().all(|x| x["id"] != t["id"]));
}

#[tokio::test]
async fn f081_f096_huisgenoot_volledige_toegang_zonder_taken_of_meldingen() {
    let (s, a) = ready().await;
    let j = member(&s, &a, "Huisgenoot").await;
    let me = j.get("/me").await;
    assert_eq!((me["role"].as_str(), me["notify"].as_bool()), (Some("lid"), Some(false)));
    let hh = a.hh(&s.app).await;
    jobs::notify(&s.app, hh, "x", "Titel", "Tekst", Utc::now()).await.unwrap();
    jobs::notify(&s.app, hh, "x", "Titel", "Tekst", Utc::now()).await.unwrap();
    assert_eq!(j.get("/notifications").await, json!([]));
    assert_eq!(a.get("/notifications").await.as_array().unwrap().len(), 1);
    assert_eq!(a.get("/notifications").await, json!([]), "elke melding één keer");
    // F100: vrijwillig voorstellen kan; beheer en andermans dieet niet.
    j.put(&format!("/docs/suggestie/{}", Uuid::new_v4()), json!({"data": {"text": "Weer eens curry?"}})).await;
    assert_eq!(a.get("/docs/suggestie").await[0]["data"]["by"], "Huisgenoot");
    let e = a.get("/docs/eter").await[0]["data"].clone();
    assert_eq!(j.call("PUT", &format!("/docs/eter/{}", e["id"].as_str().unwrap()), Some(json!({"data": e}))).await.0, 403);
    for p in ["/users", "/backups", "/ai", "/integrations"] {
        assert_eq!(j.call("GET", p, None).await.0, 403, "{p}");
    }
}

#[tokio::test]
async fn f031_alleen_melden_als_de_eenheidsprijs_echt_lager_is() {
    let (s, a) = ready().await;
    let hh = a.hh(&s.app).await;
    let w = a.get("/week").await;
    let shop = w["plan"]["shop_date"].clone();
    let p = a.get("/products?group=chips&chain=ah").await["products"][0].clone();
    let price = p["price_cents"].as_i64().unwrap();
    for k in 1..6 {
        sqlx::query("insert into prices (id, household_id, product_id, cents, observed_at, source, regular) values (gen_random_uuid(),$1,$2,$3,$4,'test',true)").bind(hh).bind(p["id"].as_str().unwrap().parse::<Uuid>().unwrap()).bind(price).bind(Utc::now() - Duration::days(k * 3)).execute(&s.app.db).await.unwrap();
    }
    let f = Uuid::new_v4();
    a.put(&format!("/docs/favoriet/{f}"), json!({"data": {"id": f, "group": "chips", "name": "Chips", "mode": "always", "packs": 1}})).await;
    let offer = |cents: i64| { let i = Uuid::new_v4(); (i, json!({"data": {"id": i, "chain": "ah", "product_ids": [p["id"]], "kind": {"type": "unit_price", "cents": cents}, "valid_from": shop, "valid_to": shop}})) };
    let alerts = || async { sqlx::query_scalar::<_, i64>("select count(*) from notifications where title='Favoriet echt goedkoper'").fetch_one(&s.app.db).await.unwrap() };
    let (i, b) = offer(price);
    a.put(&format!("/docs/actie/{i}"), b).await;
    jobs::after_prices(&s.app, hh, Utc::now()).await.unwrap();
    assert_eq!(alerts().await, 0, "zelfde prijs per stuk is geen aanbieding");
    let (i, b) = offer(price - 40);
    a.put(&format!("/docs/actie/{i}"), b).await;
    jobs::after_prices(&s.app, hh, Utc::now()).await.unwrap();
    jobs::after_prices(&s.app, hh, Utc::now()).await.unwrap();
    assert_eq!(alerts().await, 1);
}

#[tokio::test]
async fn f037_voedingsdoel_toont_onbekend_als_onbekend() {
    let (_s, a) = ready().await;
    let mut e = a.get("/docs/eter").await[0].clone();
    e["data"]["protein_goal"] = json!(30);
    a.put(&format!("/docs/eter/{}", e["data"]["id"].as_str().unwrap()), json!({"data": e["data"], "base_version": e["version"]})).await;
    let n = a.get("/week").await["nutrition"].clone();
    assert_eq!(n.as_array().unwrap().len(), 1);
    assert_eq!(n[0]["protein_g"]["goal"], 30);
    assert!(n[0]["protein_g"]["planned"].as_i64().is_none_or(|x| x > 0), "nooit nul: {n}");
    assert_eq!(n[0]["source"], "schatting per ingrediënt");
    // Haal bij één ingrediënt de voedingswaarde weg: het totaal wordt onbekend, niet lager.
    let mut c = lfm::domain::catalog::catalog().ingredients.clone();
    let r = lfm::domain::catalog::catalog().recipes[0].clone();
    let w = |ings| lfm::domain::planner::World { ings, recipes: vec![r.clone()], ..Default::default() };
    assert!(api::recipe_view(&w(c.clone()), &r, None)["per_portion"]["kcal"].is_i64());
    c.get_mut(&r.ingredients[0].slug).unwrap().kcal_100 = None;
    assert!(api::recipe_view(&w(c), &r, None)["per_portion"]["kcal"].is_null());
}

#[tokio::test]
async fn f061_f066_f068_f070_voorraad_knoppen_plaats_foto_en_verbruik() {
    let (s, a) = ready().await;
    let hh = a.hh(&s.app).await;
    let lots = || async { a.get("/stock").await["lots"].as_array().unwrap().iter().map(|x| x["lot"].clone()).collect::<Vec<_>>() };
    // Foto: alleen een voorstel.
    let v = a.post("/stock/shelf", json!({"text": "HOLLANDSE PENNE 500 G\nonleesbaar"})).await;
    assert!(v["suggestions"].as_array().unwrap().iter().any(|x| x["group"] == "penne"));
    assert!(lots().await.is_empty(), "een voorstel wijzigt geen voorraad");
    a.post("/events", a.ev("partij_toevoegen", None, json!({"group": "penne", "name": "Penne", "qty": 500000, "unit": "g", "location": "voorraadkast"}))).await;
    // Eén deel naar de vriezer: totaal gelijk.
    let id = lots().await[0]["id"].clone();
    a.post("/events", a.ev("partij", Some(&id), json!({"location": "vriezer", "move_qty": 200000}))).await;
    let l = lots().await;
    assert_eq!(l.len(), 2);
    assert_eq!(l.iter().map(|x| x["qty"].as_i64().unwrap()).sum::<i64>(), 500000);
    // Bijna op: alleen een passende aanvulregel reageert.
    assert_eq!(a.post("/events", a.ev("voorraad", None, json!({"group": "penne", "level": "bijna_op"}))).await["result"]["rules"], 0);
    let f = Uuid::new_v4();
    a.put(&format!("/docs/favoriet/{f}"), json!({"data": {"id": f, "group": "penne", "name": "Penne", "mode": "low_stock", "packs": 1}})).await;
    assert_eq!(a.post("/events", a.ev("voorraad", None, json!({"group": "penne", "level": "bijna_op"}))).await["result"]["rules"], 1);
    a.post("/events", a.ev("voorraad", None, json!({"group": "penne", "level": "op"}))).await;
    assert_eq!(lots().await.iter().map(|x| x["qty"].as_i64().unwrap()).sum::<i64>(), 0);
    // Verbruik: drie aankopen met een week ertussen geven een voorstel; een eigen vaste regel vervangt de schatting.
    a.post("/events", a.ev("partij_toevoegen", None, json!({"group": "koffie", "name": "Koffie", "qty": 500000, "unit": "g", "location": "voorraadkast"}))).await;
    for k in 0..3i64 {
        sqlx::query("insert into movements (id, household_id, lot_id, product_group, delta, reason, ref, at) values (gen_random_uuid(),$1,(select id from lots where household_id=$1 and data->>'group'='koffie'),'koffie',500000,'gekocht',$2,$3)").bind(hh).bind(format!("r{k}")).bind(Utc::now() - Duration::days(7 * k)).execute(&s.app.db).await.unwrap();
    }
    assert_eq!(a.get("/stock").await["learned"][0]["every_days"], 7);
    let f = Uuid::new_v4();
    a.put(&format!("/docs/favoriet/{f}"), json!({"data": {"id": f, "group": "koffie", "name": "Koffie", "mode": "always", "packs": 1}})).await;
    assert_eq!(a.get("/stock").await["learned"], json!([]));
}

#[tokio::test]
async fn f080_ontdooiherinnering_verhuist_mee() {
    let (s, a) = ready().await;
    let w = a.get("/week").await;
    let ings = &lfm::domain::catalog::catalog().ingredients;
    let recipes = &lfm::domain::catalog::catalog().recipes;
    // Zet vlees, vis of vega voor het eerste passende gerecht in de vriezer.
    let ds = chosen(&w)["dinners"].as_array().unwrap().clone();
    let (d, slug) = ds.iter().find_map(|d| { let r = recipes.iter().find(|r| d["recipe_id"] == json!(r.id))?; let g = r.ingredients.iter().find(|x| ["vlees", "vis", "vega"].contains(&ings[&x.slug].category.as_str()))?; Some((d.clone(), g.slug.clone())) }).expect("gerecht om te ontdooien");
    a.post("/events", a.ev("partij_toevoegen", None, json!({"group": slug, "name": "Vriesproduct", "qty": 900000, "unit": ings[&slug].unit, "location": "vriezer"}))).await;
    let from: NaiveDate = d["date"].as_str().unwrap().parse().unwrap();
    let to: NaiveDate = ds.iter().rev().find(|x| x["date"] != d["date"]).unwrap()["date"].as_str().unwrap().parse().unwrap();
    let open = |id: String| { let db = s.app.db.clone(); async move { sqlx::query_scalar::<_, String>("select dedupe from notifications where delivered_at is null and dedupe like 'vooraf:%' and dedupe like $1 order by 1").bind(format!("%{id}")).fetch_all(&db).await.unwrap() } };
    let at = |x: NaiveDate| (x - Days::new(1)).and_hms_opt(10, 0, 0).unwrap().and_utc();
    let id = d["recipe_id"].as_str().unwrap().to_string();
    jobs::tick(&s.app, at(from)).await.unwrap();
    assert_eq!(open(id.clone()).await, vec![format!("vooraf:{from}:{id}")]);
    a.post("/plan/move", json!({"from": from, "to": to})).await;
    let (first, last) = if from < to { (from, to) } else { (to, from) };
    jobs::tick(&s.app, at(first) + Duration::minutes(1)).await.unwrap();
    if from == first { assert_eq!(open(id.clone()).await, Vec::<String>::new(), "oude herinnering vervalt"); }
    jobs::tick(&s.app, at(last)).await.unwrap();
    jobs::tick(&s.app, at(last) + Duration::minutes(1)).await.unwrap();
    assert_eq!(open(id.clone()).await, vec![format!("vooraf:{to}:{id}")]);
}

#[tokio::test]
async fn f085_f088_f089_f094_f102_lijst_looproute_export_en_delen() {
    let (_s, a) = ready().await;
    let st = a.get("/docs/winkel").await;
    for (k, x) in st.as_array().unwrap().iter().enumerate() {
        let mut d = x["data"].clone();
        d["departments"] = json!(if k == 0 { ["Zuivel", "Brood"] } else { ["Brood", "Zuivel"] });
        a.put(&format!("/docs/winkel/{}", d["id"].as_str().unwrap()), json!({"data": d, "base_version": x["version"]})).await;
    }
    let before = chosen(&a.get("/week").await);
    for l in before["lines"].as_array().unwrap() {
        assert!(l["count"].as_i64().unwrap() > 0 && l["size"].as_i64().unwrap() > 0 && !l["department"].as_str().unwrap().is_empty() && l["unit_cents"].as_i64().unwrap() > 0);
    }
    a.post("/events", a.ev("toevoegen", None, json!({"text": "2 pakken melk"}))).await;
    let w = a.get("/week").await;
    let c = chosen(&w);
    let milk: Vec<&Value> = c["lines"].as_array().unwrap().iter().filter(|l| l["group"] == "melk").collect();
    assert_eq!(milk.len(), 1, "gelijke behoefte is één regel");
    assert!(milk[0]["count"].as_i64().unwrap() >= 2);
    assert!(c["checkout_cents"].as_i64() > before["checkout_cents"].as_i64());
    // Elke winkel houdt zijn eigen route, ook in de bevroren ronde.
    for x in a.get("/docs/winkel").await.as_array().unwrap() {
        a.post("/plan/store", json!({"store_id": x["data"]["id"]})).await;
        let w = a.get("/week").await;
        let s = w["stores"].as_array().unwrap().iter().find(|s| s["id"] == w["plan"]["store_id"]).unwrap();
        assert_eq!(s["departments"], x["data"]["departments"]);
    }
    let w = a.get("/week").await;
    let c = chosen(&w);
    let cart = a.get("/plan/cart").await;
    assert_eq!(cart["csv"].as_str().unwrap().lines().count(), c["lines"].as_array().unwrap().len() + 1);
    assert!(cart["note"].as_str().unwrap().contains("bestelt en betaalt niets"));
    let t = a.get("/plan/share").await["text"].as_str().unwrap().to_lowercase();
    assert!(t.contains(&c["store_name"].as_str().unwrap().to_lowercase()));
    for private in ["allerg", "dieet", "leon", "token"] {
        assert!(!t.contains(private), "{private} in {t}");
    }
}

#[tokio::test]
async fn f098_een_oplossing_die_met_een_tik_wordt_toegepast() {
    let (_s, a) = ready().await;
    let f = Uuid::new_v4();
    a.put(&format!("/docs/favoriet/{f}"), json!({"data": {"id": f, "group": "chips", "name": "Chips", "mode": "always", "packs": 6, "required": false}})).await;
    let w = a.plan().await;
    let full = chosen(&w)["checkout_cents"].as_i64().unwrap();
    // Verlaag het bedrag tot het hele menu niet meer past.
    let mut found = None;
    for step in 1..12 {
        a.settings(|x| x["budget_cents"] = json!(full - 80 * step)).await;
        let c = chosen(&a.plan().await);
        if c["shortage"]["solution"].is_string() {
            found = Some((c, full - 80 * step));
            break;
        }
    }
    let (c, budget) = found.expect("een week met tekort en oplossing");
    let promised = c["shortage"]["new_total"].as_i64().unwrap();
    assert_eq!(c["shortage"]["cents"].as_i64().unwrap(), c["checkout_cents"].as_i64().unwrap() - budget);
    a.post("/plan/fix", json!({})).await;
    let c = chosen(&a.get("/week").await);
    assert_eq!(c["checkout_cents"].as_i64().unwrap(), promised, "precies het beloofde totaal");
    assert!(promised <= budget && c["shortage"].is_null());
}

#[tokio::test]
async fn f104_f106_aanpassing_en_alternatief_blijven_binnen_de_regels() {
    let (_s, a) = ready().await;
    let mut e = a.get("/docs/eter").await[0].clone();
    e["data"]["diets"] = json!(["vegetarisch"]);
    a.put(&format!("/docs/eter/{}", e["data"]["id"].as_str().unwrap()), json!({"data": e["data"], "base_version": e["version"]})).await;
    confirm(&a).await;
    let w = a.plan().await;
    let id = chosen(&w)["dinners"][0]["recipe_id"].clone();
    let (st, v) = a.call("POST", "/recipes/adapt", Some(json!({"recipe_id": id, "wish": "gebruik kipfilet"}))).await;
    assert!(st == 422 || v["view"]["ingredients"].as_array().unwrap().iter().all(|i| i["slug"] != "kipfilet"), "{st} {v}");
    let t = a.post("/trips", json!({"plan_id": w["plan"]["id"]})).await;
    let i = &t["items"][0];
    let other = a.get("/products?group=wasmiddel").await["products"][0]["id"].clone();
    a.post("/events", a.ev("uitverkocht", Some(&i["id"]), json!({}))).await;
    let (st, _) = a.call("POST", "/events", Some(a.ev("vervangen", Some(&i["id"]), json!({"product_id": other})))).await;
    assert_eq!(st, 422, "buiten de productgroep wordt lokaal geweigerd");
}

#[tokio::test]
async fn f116_f117_zonder_internet_blijft_plannen_werken_en_storing_zichtbaar() {
    let s = start(|c| c.checkjebon_url = "http://127.0.0.1:9/dicht".into()).await;
    let a = first_user(&s).await;
    stores(&a).await;
    import(&a, csv(1, Utc::now().date_naive())).await;
    confirm(&a).await;
    a.settings(|x| x["integrations"]["checkjebon"] = json!(true)).await;
    jobs::tick(&s.app, Utc::now()).await.unwrap();
    let w = a.plan().await;
    let c = chosen(&w);
    assert_eq!(c["dinners"].as_array().unwrap().len(), 5);
    assert!(c["lines"].as_array().unwrap().iter().all(|l| l["price_at"].is_string()), "peildatum zichtbaar: {}", c["lines"][0]);
    let src = a.get("/sources").await.to_string();
    assert!(src.contains("Checkjebon") && src.contains("error"), "{src}");
}

#[tokio::test]
async fn f097_f101_automatisch_plannen_een_keer_ook_na_gemiste_tijd() {
    let (s, a) = ready().await;
    let hh = a.hh(&s.app).await;
    sqlx::query("delete from plans").execute(&s.app.db).await.unwrap();
    let (set, _) = db::settings(&s.app.db, hh).await.unwrap();
    let shop = service::next_shop(&set, Utc::now().date_naive() + Days::new(7));
    let due = service::plan_moment(&set, shop);
    assert_eq!(due.with_timezone(&chrono_tz::Europe::Amsterdam).format("%u %H:%M").to_string(), "6 09:00");
    let fresh = |t: DateTime<Utc>| csv(1, t.date_naive());
    // De import kijkt naar nu; daarom de prijsdatum rechtstreeks meenemen.
    let _ = fresh;
    sqlx::query("update products set price_at=$1").bind(due - Duration::hours(1)).execute(&s.app.db).await.unwrap();
    jobs::tick(&s.app, due - Duration::minutes(5)).await.unwrap();
    let count = || async { sqlx::query_scalar::<_, i64>("select count(*) from plans where shop_date=$1").bind(shop).fetch_one(&s.app.db).await.unwrap() };
    assert_eq!(count().await, 0);
    // Server stond uit om 09:00; drie uur later wordt de taak alsnog en maar één keer gedaan.
    for m in [180, 181, 182] {
        jobs::tick(&s.app, due + Duration::minutes(m)).await.unwrap();
    }
    assert_eq!(count().await, 1);
    let n: i64 = sqlx::query_scalar("select count(*) from notifications where dedupe like 'plan:%'").fetch_one(&s.app.db).await.unwrap();
    assert_eq!(n, 1);
}

#[tokio::test]
async fn f101_zomertijd_geeft_geen_dubbele_planning() {
    let s = lfm::domain::Settings::default();
    // 28 maart 2027 gaat de klok vooruit, 31 oktober 2027 terug; beide zijn zondag.
    for (d, utc) in [("2027-03-21", "08:00"), ("2027-03-28", "08:00"), ("2027-04-04", "07:00"), ("2027-10-31", "07:00"), ("2027-11-07", "08:00")] {
        let t = service::plan_moment(&s, d.parse().unwrap());
        assert_eq!(t.format("%H:%M").to_string(), utc, "{d}");
        assert_eq!(service::next_shop(&s, t.date_naive()).to_string(), d);
    }
}

#[tokio::test]
async fn f004_f005_f099_verplaatsen_vastzetten_en_iets_anders() {
    let (_s, a) = ready().await;
    let w = a.get("/week").await;
    let ds = chosen(&w)["dinners"].as_array().unwrap().clone();
    let lock = a.post("/plan/lock", json!({"date": ds[0]["date"], "locked": true})).await;
    let _ = lock;
    let w2 = a.plan().await;
    assert_eq!(chosen(&w2)["dinners"][0]["recipe_id"], ds[0]["recipe_id"]);
    a.post("/plan/swap", json!({"date": ds[1]["date"]})).await;
    let w3 = a.get("/week").await;
    let (x, y) = (chosen(&w2), chosen(&w3));
    assert_ne!(x["dinners"][1]["recipe_id"], y["dinners"][1]["recipe_id"]);
    for i in [0, 2, 3, 4] {
        assert_eq!(x["dinners"][i]["recipe_id"], y["dinners"][i]["recipe_id"], "andere dagen blijven");
    }
    let opt = a.get(&format!("/plan/options?date={}", ds[2]["date"].as_str().unwrap())).await;
    assert!(opt.as_array().unwrap().len() >= 2 && opt[0]["difference_cents"].is_i64());
    let sat = ds[4]["date"].as_str().unwrap().parse::<NaiveDate>().unwrap() + Days::new(1);
    a.post("/plan/move", json!({"from": ds[4]["date"], "to": sat})).await;
    let z = chosen(&a.get("/week").await);
    assert_eq!(z["dinners"][4]["date"], json!(sat));
    assert_eq!(z["dinners"][4]["recipe_id"], y["dinners"][4]["recipe_id"]);
    assert_eq!(z["dinners"].as_array().unwrap().len(), 5);
}

#[tokio::test]
async fn f002_f009_dagwijziging_past_alleen_die_dag_aan_en_rekent_starttijd_opnieuw() {
    let (_s, a) = ready().await;
    let w = a.get("/week").await;
    let c = chosen(&w);
    let date = c["dinners"][1]["date"].clone();
    let e = w["eaters"].as_array().unwrap();
    a.put(&format!("/docs/dag/{}", Uuid::new_v4()), json!({"data": {"date": date, "day": {"cook": true, "guests": [100, 50], "times": {e[0]["id"].as_str().unwrap(): "17:30", e[1]["id"].as_str().unwrap(): "19:00"}}}})).await;
    let n = chosen(&a.get("/week").await);
    let d = &n["dinners"][1];
    assert_eq!(d["shares"].as_array().unwrap().len(), 4);
    let start: Vec<_> = d["shares"].as_array().unwrap()[..2].iter().map(|s| s["start_cooking"].as_str().unwrap().to_string()).collect();
    let m = d["minutes"].as_i64().unwrap();
    let hm = |t: i64| format!("{:02}:{:02}", t / 60, t % 60);
    assert_eq!(start, [hm(17 * 60 + 30 - m), hm(19 * 60 - m)]);
    assert_eq!(n["dinners"][0]["recipe_id"], c["dinners"][0]["recipe_id"]);
}

#[tokio::test]
async fn f099_akkoordstand_publiceert_pas_na_een_akkoord() {
    let (_s, a) = ready().await;
    a.settings(|s| s["publish_mode"] = json!("akkoord")).await;
    let old = a.get("/week").await["plan"]["id"].clone();
    let w = a.plan().await;
    assert_eq!(w["plan"]["id"], old);
    let p = a.post(&format!("/plans/{}/accept", w["proposal"].as_str().unwrap()), json!({})).await;
    assert_eq!(p["status"], "actief");
    assert!(a.get("/week").await["proposal"].is_null());
}

#[tokio::test]
async fn f020_f033_eigen_product_met_barcode_en_onbekende_allergenen() {
    let (_s, a) = ready().await;
    assert_eq!(a.call("GET", "/products/barcode/8710000000001", None).await.0, 404);
    let id = Uuid::new_v4();
    let p = a.put(&format!("/products/{id}"), json!({"chain": "ah", "group": "chips", "name": "Paprikachips", "brand": "Test", "flavour": "paprika", "size": 200000, "unit": "g", "ean": "8710000000001", "price_cents": 149})).await;
    assert_eq!((p["price_source"].as_str(), p["allergens"].is_null()), (Some("handmatig"), true));
    assert_eq!(a.get("/products/barcode/8710000000001").await[0]["name"], "Paprikachips");
    let (st, v) = a.call("PUT", &format!("/products/{}", Uuid::new_v4()), Some(json!({"chain": "ah", "group": "chips", "name": "x", "size": 1000, "price_cents": -1}))).await;
    assert_eq!((st, v["details"]["veld"].as_str()), (422, Some("price_cents")));
}

#[tokio::test]
async fn f059_f069_bon_vergelijken_en_nooit_dubbel() {
    let (_s, a) = ready().await;
    let w = a.get("/week").await;
    let t = a.post("/trips", json!({"plan_id": w["plan"]["id"]})).await;
    let mut bon = String::from("ALBERT HEIJN\n");
    let mut sum = 0;
    for (k, i) in t["items"].as_array().unwrap().iter().enumerate() {
        a.post("/events", a.ev("afvinken", Some(&i["id"]), json!({}))).await;
        let c = i["line"]["goods_cents"].as_i64().unwrap() - i["line"]["discount_cents"].as_i64().unwrap() + if k == 0 { 25 } else { 0 };
        sum += c;
        bon += &format!("{} {},{:02}\n", i["line"]["name"].as_str().unwrap(), c / 100, c % 100);
    }
    bon += &format!("TOTAAL {},{:02}\n", sum / 100, sum % 100);
    a.post("/purchases", a.ev("aankoop", Some(&t["id"]), json!({}))).await;
    let r = a.post("/receipts", json!({"text": bon, "confirm": true})).await;
    assert_eq!(r["receipt"]["total"].as_i64(), Some(sum));
    assert!(r["comparison"].as_array().unwrap().iter().any(|c| c["difference_cents"] == 25), "{}", r["comparison"]);
    assert_eq!(a.post("/receipts", json!({"text": bon, "confirm": true})).await["already_used"], true);
    let s = a.get("/stats").await;
    assert_eq!((s["purchases"].as_array().unwrap().len(), s["purchases"][0]["paid_cents"].as_i64()), (1, Some(sum)));
}

#[tokio::test]
async fn f057_f060_maandbudget_en_besparing_tegen_vaste_winkel() {
    let (_s, a) = ready().await;
    a.settings(|s| { s["month_budget_cents"] = json!(40000); s["home_chain"] = json!("jumbo"); }).await;
    let w = a.get("/week").await;
    let ah = w["stores"].as_array().unwrap().iter().find(|s| s["chain"] == "ah").unwrap()["id"].clone();
    let p = a.post("/plan/store", json!({"store_id": ah})).await;
    let t = a.post("/trips", json!({"plan_id": p["id"]})).await;
    for i in t["items"].as_array().unwrap() {
        a.post("/events", a.ev("afvinken", Some(&i["id"]), json!({}))).await;
    }
    a.post("/purchases", a.ev("aankoop", Some(&t["id"]), json!({"paid_cents": 3000}))).await;
    let s = a.get("/stats").await;
    let x = &s["purchases"][0];
    assert!(x["home_cents"].as_i64().unwrap() > 0, "{x}");
    assert_eq!(x["saving_cents"].as_i64().unwrap(), x["home_cents"].as_i64().unwrap() - 3000);
    let shop: NaiveDate = x["shop_date"].as_str().unwrap().parse().unwrap();
    if shop.month() == Utc::now().date_naive().month() {
        assert_eq!(s["month"]["left_cents"], 37000);
    }
}

#[tokio::test]
async fn f006_agenda_bewaart_alleen_tijden_en_alleen_met_toestemming() {
    let (s, a) = ready().await;
    let post = |b: String| { let r = http().post(format!("{}/api/v1/calendar", a.url)).bearer_auth(&a.token).body(b); async { let r = r.send().await.unwrap(); (r.status().as_u16(), r.json::<Value>().await.unwrap()) } };
    let w = a.get("/week").await;
    let day = chosen(&w)["dinners"][2]["date"].as_str().unwrap().replace('-', "");
    let ics = format!("BEGIN:VCALENDAR\nBEGIN:VEVENT\nSUMMARY:Geheime afspraak\nDTSTART;TZID=Europe/Amsterdam:{day}T170000\nDTEND;TZID=Europe/Amsterdam:{day}T190000\nEND:VEVENT\nEND:VCALENDAR\n");
    assert_eq!(post(ics.clone()).await.0, 403);
    a.settings(|s| s["calendar_consent"] = json!(true)).await;
    let (st, v) = post(ics).await;
    assert_eq!((st, v["busy"].as_i64()), (200, Some(1)));
    let dump = serde_json::to_string(&backup::verify(&backup::export(&s.app.db).await.unwrap()).unwrap().1).unwrap();
    assert!(!dump.contains("Geheime"));
    a.settings(|s| s["calendar_consent"] = json!(false)).await;
    let n: i64 = sqlx::query_scalar("select count(*) from busy_times").fetch_one(&s.app.db).await.unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn f078_eigen_recept_blijft_concept_tot_controle() {
    let (_s, a) = ready().await;
    let r = a.post("/recipes/import", json!({"text": "Oma's pasta\n2 personen\n- 200 g spaghetti\n- 1 ui\n- 3 el olie\n- 2 snufjes toverstof\nSnijd de ui in 5 minuten.\nKook de pasta 10 minuten en meng alles."})).await;
    assert_eq!((r["status"].as_str(), r["recipe"]["ingredients"].as_array().unwrap().len()), (Some("concept"), 3));
    assert!(!a.get("/recipes").await["recipes"].as_array().unwrap().iter().any(|x| x["name"] == "Oma's pasta"));
    for bad in ["http://example.com/x", "https://127.0.0.1/x", "https://localhost/x", "file:///etc/passwd", "https://[::1]/"] {
        assert_eq!(a.call("POST", "/recipes/import", Some(json!({"url": bad}))).await.0, 422, "{bad}");
    }
    let j = api::jsonld_recipe(r#"<script type="application/ld+json">{"@graph":[{"@type":["Recipe"],"name":"Soep","recipeYield":"4 personen","recipeIngredient":["500 g wortel"],"recipeInstructions":[{"@type":"HowToStep","text":"Kook 20 minuten."}]}]}</script>"#).unwrap();
    assert_eq!(j, "Soep\n4 personen\n- 500 g wortel\nKook 20 minuten.");
}

#[tokio::test]
async fn f119_keukenscherm_is_alleen_lezen_en_uit_te_zetten() {
    let (_s, a) = ready().await;
    assert_eq!(a.call("POST", "/kitchen/token", Some(json!({}))).await.0, 409);
    a.settings(|s| s["integrations"]["smart_home"] = json!(true)).await;
    let t = a.post("/kitchen/token", json!({})).await;
    let k = Dev { token: t["token"].as_str().unwrap().into(), ..a.clone() };
    let v = k.get("/kitchen").await;
    assert_eq!(v["week"].as_array().unwrap().len(), 5);
    assert!(!v.to_string().contains("cents"));
    assert_eq!(k.call("GET", "/week", None).await.0, 403);
    assert_eq!(k.call("POST", "/events", Some(k.ev("toevoegen", None, json!({"text": "x"})))).await.0, 403);
    a.settings(|s| s["integrations"]["smart_home"] = json!(false)).await;
    assert_eq!(k.call("GET", "/kitchen", None).await.0, 403);
}

#[tokio::test]
async fn a06_voorraadtip_overnemen_telt_mee_op_de_lijst() {
    let (_s, a) = ready().await;
    let w = a.get("/week").await;
    let pasta = a.get("/products?group=penne&chain=ah").await["products"][0].clone();
    let shop = w["plan"]["shop_date"].clone();
    a.put(&format!("/docs/actie/{}", Uuid::new_v4()), json!({"data": {"id": Uuid::nil(), "chain": "ah", "product_ids": [pasta["id"]], "kind": {"type": "buy_n_pay_m", "n": 2, "m": 1}, "valid_from": shop, "valid_to": shop}})).await;
    let tip = a.get("/week").await["stock_tips"].as_array().unwrap().iter().find(|t| t["group"] == "penne").cloned().expect("tip voor penne");
    assert_eq!((tip["percent"].as_i64(), tip["place"].as_str()), (Some(50), Some("voorraadkast")));
    a.post("/events", a.ev("voorraadtip", None, json!({"product_id": tip["product_id"], "count": tip["count"]}))).await;
    let w = a.get("/week").await;
    let ah = w["plan"]["advice"]["plans"].as_array().unwrap().iter().find(|p| p["chain"] == "ah").unwrap().clone();
    let l = ah["lines"].as_array().unwrap().iter().find(|l| l["group"] == "penne").unwrap();
    assert!(l["count"].as_i64().unwrap() >= tip["count"].as_i64().unwrap());
    assert!(!w["stock_tips"].as_array().unwrap().iter().any(|t| t["group"] == "penne"), "niet nog eens aanraden");
}

#[tokio::test]
async fn a01_kookhulp_houdt_rekening_met_allergie() {
    let (_s, a) = ready().await;
    let e = a.get("/docs/eter").await[0].clone();
    let mut d = e["data"].clone();
    d["allergies"] = json!(["melk"]);
    a.put(&format!("/docs/eter/{}", d["id"].as_str().unwrap()), json!({"data": d})).await;
    assert_eq!(a.get("/week").await["confirmed"], false, "nieuwe harde regel vraagt nieuwe bevestiging");
    a.post("/events", a.ev("partij_toevoegen", None, json!({"group": "yoghurt", "name": "Yoghurt", "qty": 500000, "unit": "g", "certain": true, "location": "koelkast"}))).await;
    let id = a.get("/recipes").await["recipes"][0]["id"].clone();
    let h = a.post("/cook-help", json!({"recipe_id": id, "problem": "te_pittig"})).await;
    assert!(!h.to_string().contains("yoghurt"), "{h}");
}

#[tokio::test]
async fn f095_openapi_beschrijft_elke_route_en_elke_route_vraagt_aanmelden() {
    let s = start(|_| {}).await;
    let spec: Value = http().get(format!("{}/api/v1/openapi.json", s.url)).send().await.unwrap().json().await.unwrap();
    for (m, p, _, auth) in api::ROUTES {
        assert!(spec["paths"][p][m.to_lowercase()].is_object());
        let u = p.replace("{kind}", "eter").replace("{ean}", "1");
        let u = regex::Regex::new(r"\{\w+\}").unwrap().replace_all(&u, Uuid::nil().to_string()).to_string();
        let st = http().request(m.parse().unwrap(), format!("{}/api/v1{u}", s.url)).header("x-lfm", "1").json(&json!({})).send().await.unwrap().status().as_u16();
        assert_ne!(st, 405, "{m} {p}");
        if *auth {
            assert_eq!(st, 401, "{m} {p}");
        }
    }
}

#[tokio::test]
async fn f114_checkjebon_matcht_en_blijft_zonder_datum_verouderd() {
    let (s, a) = ready().await;
    let hh = a.hh(&s.app).await;
    let v = json!([{"n": "ah", "d": [{"n": "AH Spaghetti", "l": "wi1", "p": 0.89, "s": "500 g"}, {"n": "AH Volkoren tandpasta", "l": "wi2", "p": 9.0, "s": ""}]}]);
    let items = sources::parse_checkjebon(&v);
    assert_eq!(items[0].cents, 89);
    sources::store_catalog(&s.app, &items, &Default::default()).await.unwrap();
    sources::apply_checkjebon(&s.app, hh, Utc::now()).await.unwrap();
    let p = a.get("/products?group=spaghetti&chain=ah").await;
    let x = p["products"].as_array().unwrap().iter().find(|p| p["external_id"] == "wi1").unwrap().clone();
    assert_eq!((x["price_cents"].as_i64(), x["price_at"].is_null(), x["allergens"].is_null()), (Some(89), true, true));
}

// ---------- V3, met een nagebouwde Hub (simulatie) ----------

struct FakeHub {
    key: ed25519_dalek::SigningKey,
    url: String,
}
fn b64(b: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}
async fn fake_hub(tamper: bool) -> FakeHub {
    let key = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
    let x = b64(key.verifying_key().as_bytes());
    let fp = if tamper { "AAAA-AAAA-AAAA-AAAA".to_string() } else { v3::fingerprint(&[x.clone()], &[x.clone()]) };
    let r = axum::Router::new()
        .route("/api/v1/services/enroll", axum::routing::post(move |axum::Json(b): axum::Json<Value>| async move {
            assert_eq!(b["app_id"], "leon-food-manager");
            axum::Json(json!({"service_id": Uuid::new_v4(), "service_token": format!("svc_{}", "a".repeat(43)), "jwks": {"keys": [{"kty": "OKP", "crv": "Ed25519", "x": x}]}, "policy_public_key": {"kty": "OKP", "crv": "Ed25519", "x": x}, "keyset_fingerprint": fp, "rotation_sequence": 0}))
        }))
        .route("/api/v1/services/self", axum::routing::get(|| async { axum::Json(json!({})) }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, r).await.unwrap() });
    FakeHub { key, url }
}
impl FakeHub {
    fn jwt(&self, edit: impl FnOnce(&mut Value)) -> String {
        use ed25519_dalek::Signer;
        let x = b64(self.key.verifying_key().as_bytes());
        let n = Utc::now().timestamp();
        let mut c = json!({"iss": "hub", "aud": "leon-food-manager", "sub": "11111111-1111-4111-8111-111111111111", "token_use": "user", "roles": ["admin"], "iat": n, "exp": n + 120, "jti": Uuid::new_v4()});
        edit(&mut c);
        let m = format!("{}.{}", b64(json!({"alg": "EdDSA", "kid": v3::thumbprint(&x)}).to_string().as_bytes()), b64(c.to_string().as_bytes()));
        format!("{m}.{}", b64(&self.key.sign(m.as_bytes()).to_bytes()))
    }
}

#[tokio::test]
async fn f113_simulatie_hub_koppelen_rollen_herhaling_en_uitzetten() {
    assert_eq!(v3::fingerprint(&["11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo".into()], &["A6EHv_POEL4dcN0Y50vAmWfk1jCbpQ1fHdyGZBJVMbg".into()]), "MEGG-8GFG-2E4Y-K2RQ");
    let hub = fake_hub(false).await;
    let url = hub.url.clone();
    let s = start(|c| { c.hub_url = Some(url); c.hub_token = Some(format!("enr_{}", "b".repeat(43))); }).await;
    let a = first_user(&s).await;
    let con = |t: String, p: &'static str| { let u = format!("{}/connector/v1/{p}", s.url); async move { http().get(u).bearer_auth(t).send().await.unwrap().status().as_u16() } };
    assert_eq!(con(hub.jwt(|_| {}), "discover").await, 401, "uit = geen toegang");
    a.settings(|x| x["integrations"]["hub"] = json!(true)).await;
    a.post("/integrations/hub/enroll", json!({})).await;
    let st = a.get("/integrations").await.to_string();
    assert!(!st.contains("svc_"), "token lekt niet");
    assert_eq!(con(hub.jwt(|_| {}), "health").await, 200);
    assert_eq!(con(hub.jwt(|c| c["roles"] = json!(["admin", "kind"])), "health").await, 403);
    for f in [(|c: &mut Value| c["aud"] = json!("andere-app")) as fn(&mut Value), |c| c["exp"] = json!(1), |c| c["exp"] = json!(Utc::now().timestamp() + 900), |c| c["token_use"] = json!("x"), |c| { c.as_object_mut().unwrap().remove("jti"); }] {
        assert_eq!(con(hub.jwt(f), "health").await, 401);
    }
    let mut forged = hub.jwt(|_| {});
    forged.replace_range(forged.len() - 6.., "AAAAAA");
    assert_eq!(con(forged, "health").await, 401);
    // Aanmelden lukt pas na bewuste koppeling van het lokale account.
    let login = |t: String| { let u = format!("{}/api/v1/login/hub", s.url); async move { http().post(u).json(&json!({"token": t})).send().await.unwrap() } };
    assert_eq!(login(hub.jwt(|_| {})).await.status(), 403);
    a.post("/me/hub", json!({"token": hub.jwt(|_| {})})).await;
    let t = hub.jwt(|_| {});
    let r = login(t.clone()).await;
    assert_eq!(r.status(), 200);
    let c = r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    assert_eq!(login(t).await.status(), 401, "herhaald bewijs");
    let me = |c: String| { let u = format!("{}/api/v1/me", s.url); async move { http().get(u).header("cookie", c).send().await.unwrap().status().as_u16() } };
    assert_eq!(me(c.clone()).await, 200);
    // Uitzetten stopt Hub-sessies; het lokale account werkt door.
    a.settings(|x| x["integrations"]["hub"] = json!(false)).await;
    assert_eq!(me(c).await, 401);
    a.get("/week").await;
}

#[tokio::test]
async fn f113_simulatie_hub_met_verkeerde_vingerafdruk_wordt_geweigerd() {
    let hub = fake_hub(true).await;
    let s = start(|c| { c.hub_url = Some(hub.url.clone()); c.hub_token = Some("enr_x".into()); }).await;
    let a = first_user(&s).await;
    assert_eq!(a.call("POST", "/integrations/hub/enroll", Some(json!({}))).await.0, 502);
    assert_eq!(v3::link(&s.app)["state"], "nooit_gekoppeld");
}

// ---------- Aanbieders, met een nagebouwde server (simulatie, geen betaalde aanroep) ----------

type Log = Arc<Mutex<Vec<(String, Value)>>>;
async fn fake_ai(answer: Value, status: u16) -> (String, Log) {
    let log: Log = Default::default();
    let l2 = log.clone();
    let r = axum::Router::new().fallback(move |u: axum::http::Uri, axum::Json(b): axum::Json<Value>| {
        let (a, l) = (answer.clone(), l2.clone());
        async move {
            let path = u.path().to_string();
            l.lock().unwrap().push((path.clone(), b));
            let t = a.to_string();
            let v = if path.contains("messages") {
                json!({"id": "msg_1", "type": "message", "role": "assistant", "model": "proef", "content": [{"type": "text", "text": t}], "stop_reason": "end_turn", "stop_sequence": null, "usage": {"input_tokens": 1000, "output_tokens": 100}})
            } else {
                json!({"choices": [{"finish_reason": "stop", "message": {"content": t}}], "usage": {"prompt_tokens": 1000, "completion_tokens": 100}, "message": {"content": t}})
            };
            (axum::http::StatusCode::from_u16(status).unwrap(), axum::Json(v))
        }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, r).await.unwrap() });
    (url, log)
}
async fn ai_server(url: String) -> (Srv, Dev) {
    let s = start(|c| {
        c.openai_key = Some("proef".into());
        c.openai_model = Some("proef".into());
        c.openai_url = url.clone();
        c.openai_price = Some((100_000, 400_000));
        c.anthropic_key = Some("proef".into());
        c.anthropic_model = Some("proef".into());
        c.anthropic_url = url.clone();
        c.anthropic_price = Some((100_000, 400_000));
        c.ai_studio_url = Some(url);
    }).await;
    let a = first_user(&s).await;
    (s, a)
}
fn draft(product: &str) -> Value {
    json!({"product": product, "aantal": 2, "wanneer": "always", "smaak": "", "max_cent": null, "per": "piece", "onder": false, "max_voorraad": null, "min_voorraad": null, "onduidelijk": []})
}

#[tokio::test]
async fn f111_plafond_nul_betekent_geen_enkele_aanroep() {
    let (url, log) = fake_ai(draft("chips"), 200).await;
    let (_s, a) = ai_server(url).await;
    for p in ["openai", "claude"] {
        a.settings(|x| x["ai"] = json!({"provider": p, "budget_cents": 0, "enabled_functions": ["regels"]})).await;
        assert_eq!(a.post("/parse/rule", json!({"text": "iets knapperigs"})).await["by"], "lokaal");
    }
    assert!(log.lock().unwrap().is_empty());
}

#[tokio::test]
async fn f110_f111_simulatie_twee_aanbieders_gedeeld_budget_en_lokale_controle() {
    let (url, log) = fake_ai(draft("chips"), 200).await;
    let (_s, a) = ai_server(url).await;
    for (p, path) in [("openai", "/v1/chat/completions"), ("claude", "/v1/messages")] {
        a.settings(|x| x["ai"] = json!({"provider": p, "budget_cents": 500, "enabled_functions": ["regels"]})).await;
        let v = a.post("/parse/rule", json!({"text": "iets knapperigs"})).await;
        assert_eq!((v["by"].as_str(), v["draft"]["group"].as_str()), (Some(p), Some("chips")), "{v}");
        let l = log.lock().unwrap();
        let (u, b) = l.last().unwrap();
        assert_eq!(u, path);
        // Geen namen van eters of huishouden naar buiten.
        assert!(!b.to_string().contains("Leon") && !b.to_string().contains("Eter 1"));
    }
    // 1000 in + 100 uit = 0,14 cent per aanroep, samen 0,28 cent onder één plafond.
    let r = a.get("/ai").await;
    assert_eq!(r["spent_microcents"], 280_000);
    // Niet ingeschakelde functie: lokaal.
    assert_eq!(a.post("/parse/speech", json!({"text": "iets knapperigs"})).await["by"], "lokaal");
}

#[tokio::test]
async fn f103_simulatie_onbekend_product_en_storing_vallen_terug_op_lokaal() {
    for (ans, st) in [(draft("zelfbedacht"), 200), (json!("geen object"), 200), (json!({}), 400)] {
        let (url, log) = fake_ai(ans, st).await;
        let (_s, a) = ai_server(url).await;
        a.settings(|x| x["ai"] = json!({"provider": "openai", "budget_cents": 500, "enabled_functions": ["regels"]})).await;
        assert_eq!(a.post("/parse/rule", json!({"text": "iets knapperigs"})).await["by"], "lokaal");
        assert_eq!(log.lock().unwrap().len(), 1);
    }
    // Onduidelijke afrekening: de reservering blijft staan en blokkeert vervolgkosten.
    for p in ["openai", "claude"] {
        let (url, log) = fake_ai(json!({}), 500).await;
        let (_s, a) = ai_server(url).await;
        a.settings(|x| x["ai"] = json!({"provider": p, "budget_cents": 3, "enabled_functions": ["regels"]})).await;
        for _ in 0..3 {
            assert_eq!(a.post("/parse/rule", json!({"text": "iets knapperigs"})).await["by"], "lokaal");
        }
        let used = a.get("/ai").await["spent_microcents"].as_i64().unwrap();
        assert!(used > 0 && used <= 3_000_000);
        assert_eq!(log.lock().unwrap().len() as i64, a.get("/ai").await["usage"][0]["unclear_billing"].as_i64().unwrap(), "geen verborgen herhaling");
    }
}

#[tokio::test]
async fn f120_simulatie_ai_studio_alleen_na_inschakelen() {
    let (url, log) = fake_ai(draft("chips"), 200).await;
    let (_s, a) = ai_server(url).await;
    let ai = json!({"provider": "ai_studio", "budget_cents": 0, "enabled_functions": ["regels"]});
    a.settings(|x| x["ai"] = ai.clone()).await;
    assert_eq!(a.post("/parse/rule", json!({"text": "iets knapperigs"})).await["by"], "lokaal");
    assert!(log.lock().unwrap().is_empty());
    a.settings(|x| x["integrations"]["ai_studio"] = json!(true)).await;
    assert_eq!(a.post("/parse/rule", json!({"text": "iets knapperigs"})).await["by"], "ai_studio");
}

#[test]
fn f111_minstens_dertig_meetgevallen_per_functie_zonder_harde_fouten() {
    for s in lfm::ai::eval::scores() {
        assert!(s.cases >= 30, "{}: {}", s.function, s.cases);
        assert_eq!(s.hard, 0, "{}", s.function);
    }
}

#[tokio::test]
async fn f118_updatebron_geeft_versie_en_bestand() {
    let s = start(|_| {}).await;
    let u = format!("{}/api/v1/updates/android", s.url);
    assert_eq!(http().get(&u).send().await.unwrap().status(), 404);
    let d = s.dir.join("media/android");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("latest.json"), json!({"versionCode": 2, "versionName": "0.1.1", "sha256": "x"}).to_string()).unwrap();
    std::fs::write(d.join("leon-food-manager.apk"), b"apk").unwrap();
    assert_eq!(http().get(&u).send().await.unwrap().json::<Value>().await.unwrap()["versionCode"], 2);
    assert_eq!(http().get(format!("{u}/apk")).send().await.unwrap().bytes().await.unwrap().as_ref(), b"apk");
}

// ---------- Bevindingen uit de onafhankelijke beoordeling ----------

fn hard_allergens(recipe: &str) -> Vec<String> {
    let c = lfm::domain::catalog::catalog();
    let r = c.recipes.iter().find(|r| r.id == recipe).unwrap();
    r.ingredients.iter().flat_map(|a| c.ingredients[&a.slug].allergens.clone()).collect::<std::collections::BTreeSet<_>>().into_iter().collect()
}
fn menu(w: &Value) -> Vec<(String, String)> {
    chosen(w)["dinners"].as_array().unwrap().iter().map(|d| (d["date"].as_str().unwrap().into(), d["recipe_id"].as_str().unwrap().into())).collect()
}
async fn allergic(d: &Dev, n: usize, a: &[String]) {
    let e = d.get("/docs/eter").await[n].clone();
    let mut v = e["data"].clone();
    v["allergies"] = json!(a);
    d.put(&format!("/docs/eter/{}", e["id"].as_str().unwrap()), json!({"data": v, "base_version": e["version"]})).await;
}

#[test]
fn f016_allergenen_in_web_en_server_zijn_gelijk() {
    let js = include_str!("../web/app.js");
    let line = js.lines().find(|l| l.starts_with("const ALLERGENS")).unwrap();
    let web: std::collections::BTreeSet<String> = regex::Regex::new(r#"\["([a-z]+)", "#).unwrap().captures_iter(line).map(|c| c[1].to_string()).collect();
    assert_eq!(web, lfm::domain::catalog::ALLERGENS.iter().map(|s| s.to_string()).collect());
}

#[tokio::test]
async fn f016_nieuwe_allergie_verwijdert_ook_vastgezet_gerecht() {
    let (s, a) = ready().await;
    let w = a.get("/week").await;
    let (date, id) = menu(&w).into_iter().find(|d| !hard_allergens(&d.1).is_empty()).unwrap();
    let al = hard_allergens(&id);
    a.post("/plan/lock", json!({"date": date, "locked": true})).await;
    // Ook in de stand waarin nieuwe weekmenu's eerst akkoord nodig hebben.
    a.settings(|x| x["publish_mode"] = json!("akkoord")).await;
    allergic(&a, 1, &al).await;
    let w = a.get("/week").await;
    assert!(menu(&w).iter().all(|d| !hard_allergens(&d.1).iter().any(|x| al.contains(x))), "{al:?} {:?}", menu(&w));
    let (st, v) = a.call("POST", "/trips", Some(json!({"plan_id": w["plan"]["id"]}))).await;
    assert_eq!((st, v["code"].as_str()), (409, Some("dieetregels")));
    confirm(&a).await;
    let w = a.get("/week").await;
    assert_eq!(w["plan"]["demo"], false);
    a.post("/trips", json!({"plan_id": w["plan"]["id"]})).await;
    // Zelfs onderweg blijft een onveilig gerecht niet op het menu staan.
    let next = menu(&w).into_iter().find(|d| !hard_allergens(&d.1).is_empty());
    if let Some((_, id)) = next {
        let all: Vec<String> = al.iter().cloned().chain(hard_allergens(&id)).collect();
        allergic(&a, 1, &all).await;
        assert!(menu(&a.get("/week").await).iter().all(|d| !hard_allergens(&d.1).iter().any(|x| all.contains(x))));
    }
    drop(s);
}

#[tokio::test]
async fn f004_verplaatsen_kan_dieetregels_niet_omzeilen() {
    let (_s, a) = ready().await;
    let ds = menu(&a.get("/week").await);
    let i = (0..ds.len()).find(|i| !hard_allergens(&ds[*i].1).is_empty()).unwrap();
    let j = usize::from(i == 0);
    let al = hard_allergens(&ds[i].1);
    let e = a.get("/docs/eter").await;
    a.post("/plan/lock", json!({"date": ds[i].0, "locked": true})).await;
    for (k, n) in [(i, 0), (j, 1)] {
        a.put(&format!("/docs/dag/{}", Uuid::new_v4()), json!({"data": {"date": ds[k].0, "day": {"cook": true, "eaters": [e[n]["data"]["id"]]}}})).await;
        a.post("/plan/lock", json!({"date": ds[i].0, "locked": true})).await;
    }
    allergic(&a, 1, &al).await;
    confirm(&a).await;
    let before = menu(&a.get("/week").await);
    // Kies zelf het gerecht dat eter 2 niet mag, op de dag van eter 1.
    let from = before.iter().find(|d| d.0 == ds[i].0).unwrap();
    if hard_allergens(&from.1).iter().any(|x| al.contains(x)) {
        let (st, v) = a.call("POST", "/plan/move", Some(json!({"from": ds[i].0, "to": ds[j].0}))).await;
        assert_eq!(st, 422, "{v}");
        assert_eq!(menu(&a.get("/week").await), before);
    } else {
        panic!("proef dekt het geval niet: {before:?}");
    }
}

#[tokio::test]
async fn f023_vaste_snacks_van_twee_eters_houden_elk_hun_allergie() {
    let (_s, a) = ready().await;
    allergic(&a, 1, &["pinda".into()]).await;
    confirm(&a).await;
    let day = Utc::now().date_naive();
    let mut o = "store_id,channel,sku,name,amount,unit,cents,valid_from,valid_until,source,observed_at,group,allergens\n".to_string();
    for c in ["ah", "jumbo"] {
        o += &format!("{c},winkel,{c}-p1,Pindachips,500,g,10,,,test,{day},chips,pinda\n{c},winkel,{c}-p2,Veilige chips,500,g,90,,,test,{day},chips,geen\n");
    }
    assert_eq!(import(&a, o).await.0, 200);
    let e = a.get("/docs/eter").await;
    for (n, name) in [(1, "Chips B"), (0, "Chips A")] {
        let id = Uuid::new_v4();
        a.put(&format!("/docs/favoriet/{id}"), json!({"data": {"id": id, "group": "chips", "name": name, "mode": "always", "packs": 1, "eater": e[n]["data"]["id"]}})).await;
    }
    let w = a.plan().await;
    let c = chosen(&w);
    let lines: Vec<&Value> = c["lines"].as_array().unwrap().iter().filter(|l| l["uses"].as_array().unwrap().iter().any(|u| u["label"] == "Chips B")).collect();
    assert!(!lines.is_empty() && lines.iter().all(|l| l["name"] != "Pindachips"), "{lines:?}");
}

#[tokio::test]
async fn f078_onduidelijk_ingredient_blokkeert_en_elk_recept_heeft_eigen_nummer() {
    let (_s, a) = ready().await;
    let r = a.post("/recipes/import", json!({"text": "Nasi\n2 personen\n- 200 g rijst\n- 100 g wonderpoeder\nKook de rijst 10 minuten."})).await;
    let id = r["id"].as_str().unwrap().to_string();
    let draft = a.get("/recipes").await["drafts"][0].clone();
    assert_eq!(draft["id"], json!(id), "concept wijst naar zijn eigen document");
    let p = format!("/docs/recept/{id}");
    for unclear in [Value::Null, r["unclear"].clone()] {
        assert_eq!(a.call("PUT", &p, Some(json!({"data": {"status": "actief", "recipe": r["recipe"], "unclear": unclear}}))).await.0, 422);
    }
    a.put(&p, json!({"data": {"status": "actief", "recipe": r["recipe"], "unclear": []}})).await;
    let own = a.get("/recipes").await["recipes"].as_array().unwrap().iter().find(|x| x["name"] == "Nasi").unwrap().clone();
    assert!(own["steps"][0]["text"].as_str().unwrap().contains("200 g"), "{own}");
    let mut copy = r["recipe"].clone();
    copy["name"] = json!("Nasi zonder ei");
    a.put(&format!("/docs/recept/{}", Uuid::new_v4()), json!({"data": {"status": "actief", "recipe": copy}})).await;
    let l = a.get("/recipes").await;
    let ids: Vec<&Value> = l["recipes"].as_array().unwrap().iter().filter(|x| x["name"].as_str().unwrap().starts_with("Nasi")).map(|x| &x["id"]).collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
}

#[tokio::test]
async fn f004_f088_na_de_aankoop_blijft_het_menu_aanpasbaar_en_telt_melk_voor_de_volgende_keer() {
    let (s, a) = ready().await;
    // De aankoopdag is vandaag.
    let today: NaiveDate = a.get("/week").await["today"].as_str().unwrap().parse().unwrap();
    a.settings(|x| x["shop_weekday"] = json!(today.weekday().num_days_from_monday())).await;
    let w = a.plan().await;
    assert_eq!(w["plan"]["shop_date"], json!(today));
    let t = a.post("/trips", json!({"plan_id": w["plan"]["id"]})).await;
    a.post("/events", a.ev("aankoop", Some(&t["id"]), json!({"paid_cents": 1000}))).await;
    let b = menu(&a.get("/week").await);
    a.post("/plan/swap", json!({"date": b[1].0})).await;
    let n = menu(&a.get("/week").await);
    assert_ne!(n[1], b[1]);
    assert_eq!((&n[0], &n[2..]), (&b[0], &b[2..]), "de andere dagen blijven gelijk");
    a.put(&format!("/docs/dag/{}", Uuid::new_v4()), json!({"data": {"date": b[1].0, "day": {"cook": false}}})).await;
    assert!(!menu(&a.get("/week").await).iter().any(|d| d.0 == b[1].0));
    a.post("/events", a.ev("toevoegen", None, json!({"text": "melk"}))).await;
    let x: String = sqlx::query_scalar("select data->>'shop_date' from docs where kind='extra'").fetch_one(&s.app.db).await.unwrap();
    assert_eq!(x, (today + Days::new(7)).to_string());
}

#[tokio::test]
async fn f053_budgetmelding_blijft_na_een_kleine_wijziging() {
    let (_s, a) = ready().await;
    a.settings(|x| x["budget_cents"] = json!(100)).await;
    let w = a.plan().await;
    assert!(chosen(&w)["shortage"].is_object());
    a.post("/plan/lock", json!({"date": menu(&w)[0].0, "locked": true})).await;
    a.post("/events", a.ev("toevoegen", None, json!({"text": "melk"}))).await;
    assert!(chosen(&a.get("/week").await)["shortage"].is_object());
}

#[tokio::test]
async fn f081_lid_kan_dieetregels_van_een_ander_niet_wijzigen() {
    let (s, a) = ready().await;
    let b = member(&s, &a, "huisgenoot").await;
    let e = a.get("/docs/eter").await;
    let me = b.get("/me").await["id"].as_str().unwrap().to_string();
    let p = format!("/users/{me}");
    assert_eq!(b.call("PUT", &p, Some(json!({"notify": true, "eater_id": e[0]["id"]}))).await.0, 403);
    a.put(&p, json!({"notify": false, "eater_id": e[1]["id"]})).await;
    b.put(&p, json!({"notify": true, "eater_id": e[1]["id"]})).await;
    assert_eq!(b.call("DELETE", &format!("/docs/eter/{}", e[1]["id"].as_str().unwrap()), None).await.0, 403);
}

#[tokio::test]
async fn f115_mislukte_kopie_verdringt_geen_oudere_dagen() {
    let s = start(|c| { c.backup_copy_dir = Some(c.data_dir.join("bestaat-niet")); c.backup_passphrase = None; }).await;
    first_user(&s).await;
    let dir = s.dir.join("exports");
    std::fs::create_dir_all(&dir).unwrap();
    for d in 1..=13 { std::fs::write(dir.join(format!("lfm-202001{d:02}-000000.json.gz")), b"x").unwrap(); }
    for _ in 0..5 { assert!(backup::run(&s.app, true).await.is_err()); }
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 14);
}

#[tokio::test]
async fn f086_gekochte_vervanger_gaat_bij_koken_van_de_voorraad_af() {
    let (s, a) = ready().await;
    let hh = a.hh(&s.app).await;
    let c = lfm::domain::catalog::catalog();
    let w = a.get("/week").await;
    // Zoek een regel in het plan waarvoor een veilige vervanger uit een andere groep bestaat.
    let found = chosen(&w)["lines"].as_array().unwrap().iter().filter(|l| l["from_stock"] == 0).find_map(|l| {
        let g = l["group"].as_str()?;
        let u = l["uses"].as_array()?.iter().find(|u| u["kind"] == "recept")?;
        let sub = c.ingredients[g].subs.iter().find(|x| c.ingredients[*x].unit == c.ingredients[g].unit)?;
        Some((l.clone(), u.clone(), g.to_string(), sub.clone()))
    });
    let Some((_, u, _, sub)) = found else { panic!("geen vervangbaar artikel in dit plan") };
    let t = a.post("/trips", json!({"plan_id": w["plan"]["id"]})).await;
    let it = t["items"].as_array().unwrap().iter().find(|i| i["line"]["uses"].as_array().unwrap().contains(&u) && c.ingredients[i["line"]["group"].as_str().unwrap()].subs.contains(&sub)).unwrap().clone();
    let alts = a.get(&format!("/trips/{}/items/{}/alternatives", t["id"].as_str().unwrap(), it["id"].as_str().unwrap())).await;
    let alt = alts["alternatives"].as_array().unwrap().iter().find(|x| x["group"] == json!(sub)).unwrap().clone();
    a.post("/events", a.ev("vervangen", Some(&it["id"]), json!({"product_id": alt["product_id"]}))).await;
    a.post("/events", a.ev("afvinken", Some(&it["id"]), json!({}))).await;
    a.post("/events", a.ev("aankoop", Some(&t["id"]), json!({"paid_cents": 500}))).await;
    let sum = || async { let l: Vec<lfm::domain::Lot> = db::lots(&s.app.db, hh).await.unwrap(); l.iter().filter(|l| l.group == sub).map(|l| l.qty).sum::<i64>() };
    let before = sum().await;
    let day = chosen(&w)["dinners"].as_array().unwrap().iter().find(|d| d["date"] == u["date"] && d["name"] == u["label"]).unwrap().clone();
    a.post("/events", a.ev("gekookt", None, json!({"date": day["date"], "recipe_id": day["recipe_id"]}))).await;
    assert!(sum().await < before, "vervanger blijft ten onrechte op voorraad: {before}");
}

// ---------- Tweede beoordelingsronde ----------
async fn shop_today(d: &Dev) -> Value {
    let today = Utc::now().with_timezone(&chrono_tz::Europe::Amsterdam).date_naive();
    d.settings(|x| x["shop_weekday"] = json!(today.weekday().num_days_from_monday())).await;
    d.plan().await
}
fn has_allergen(group: &str, al: &[String]) -> bool {
    lfm::domain::catalog::catalog().ingredients.get(group).is_some_and(|g| g.allergens.iter().any(|x| al.contains(x)))
}
async fn favourite(d: &Dev, group: &str, name: &str) {
    let id = Uuid::new_v4();
    d.put(&format!("/docs/favoriet/{id}"), json!({"data": {"id": id, "group": group, "name": name, "mode": "always", "packs": 1}})).await;
}

#[tokio::test]
async fn f032_nieuwe_allergie_haalt_producten_van_de_open_lijst() {
    let (_s, d) = ready().await;
    let w = d.plan().await;
    let t = d.post("/trips", json!({"plan_id": w["plan"]["id"]})).await;
    let al = menu(&w).iter().map(|x| hard_allergens(&x.1)).find(|a| !a.is_empty()).unwrap();
    let unsafe_open = |t: &Value| t["items"].as_array().unwrap().iter().filter(|i| i["state"] == "open" && has_allergen(i["line"]["group"].as_str().unwrap(), &al)).count();
    assert!(unsafe_open(&t) > 0);
    allergic(&d, 1, &al).await;
    let w = d.get("/week").await;
    assert_eq!(unsafe_open(&w["trip"]), 0);
    // Elk gerecht van het nieuwe menu heeft zijn spullen op de lijst of in huis.
    for (date, r) in menu(&w) {
        let name = lfm::domain::catalog::catalog().recipes.iter().find(|x| x.id == r).unwrap().name.clone();
        assert!(w["trip"]["items"].as_array().unwrap().iter().any(|i| i["line"]["uses"].as_array().unwrap().iter().any(|u| u["label"] == json!(name) && u["date"] == json!(date))), "{date} {name}");
    }
    let bad = w["trip"]["items"].as_array().unwrap().iter().find(|i| i["line"]["quality"] == "dieet").unwrap().clone();
    let (st, v) = d.call("POST", "/events", Some(d.ev("afvinken", Some(&bad["id"]), json!({})))).await;
    assert_eq!(st, 422, "{v}");
    // Na de aankoop staat er niets dubbel op de lijst.
    confirm(&d).await;
    let mut got = vec![];
    for i in w["trip"]["items"].as_array().unwrap().iter().filter(|i| i["state"] == "open") {
        d.post("/events", d.ev("afvinken", Some(&i["id"]), json!({}))).await;
        got.push(i["line"]["product_id"].clone());
    }
    d.post("/events", d.ev("aankoop", Some(&t["id"]), json!({"paid_cents": 1000}))).await;
    let left: Vec<String> = chosen(&d.get("/week").await)["lines"].as_array().unwrap().iter().filter(|l| !l["product_id"].is_null() && got.contains(&l["product_id"]) && l["uses"].as_array().unwrap().iter().any(|u| u["kind"] == "recept")).map(|l| l["name"].to_string()).collect();
    assert!(left.is_empty(), "{left:?}");
}

#[tokio::test]
async fn f032_andere_eters_op_de_aankoopdag_en_in_het_weekschema() {
    let c = lfm::domain::catalog::catalog();
    for via_settings in [false, true] {
        let (_s, d) = ready().await;
        let e = d.get("/docs/eter").await;
        let first = e[0]["data"]["id"].clone();
        let soon = (Utc::now().date_naive().weekday().num_days_from_monday() + 2) % 7;
        d.settings(|x| {
            x["shop_weekday"] = json!(soon);
            for t in x["week_a"].as_array_mut().unwrap() {
                t["cook"] = json!(true);
                t["eaters"] = json!([first]);
            }
        }).await;
        let w = d.plan().await;
        let day = menu(&w)[0].clone();
        assert_eq!(json!(day.0), w["plan"]["shop_date"]);
        d.post("/plan/lock", json!({"date": day.0, "locked": true})).await;
        let g = c.recipes.iter().find(|r| r.id == day.1).unwrap().ingredients[0].slug.clone();
        let x = d.get("/docs/eter").await[1].clone();
        let mut v = x["data"].clone();
        v["excluded"] = json!([g]);
        d.put(&format!("/docs/eter/{}", x["id"].as_str().unwrap()), json!({"data": v})).await;
        confirm(&d).await;
        if via_settings {
            d.settings(|x| x["week_a"].as_array_mut().unwrap().iter_mut().for_each(|t| t["eaters"] = Value::Null)).await;
        } else {
            d.put(&format!("/docs/dag/{}", Uuid::new_v4()), json!({"data": {"date": day.0, "day": {"cook": true}}})).await;
        }
        let now = menu(&d.get("/week").await).into_iter().find(|x| x.0 == day.0);
        assert!(!now.is_some_and(|x| c.recipes.iter().find(|r| r.id == x.1).unwrap().ingredients.iter().any(|i| i.slug == g)), "{via_settings}");
    }
}

#[tokio::test]
async fn f006_verouderd_voorstel_is_niet_over_te_nemen() {
    let (_s, d) = ready().await;
    let day = Utc::now().date_naive();
    let mut o = "store_id,channel,sku,name,amount,unit,cents,valid_from,valid_until,source,observed_at,group,allergens\n".to_string();
    for c in ["ah", "jumbo"] {
        o += &format!("{c},winkel,{c}-p1,Pindachips,500,g,10,,,test,{day},chips,pinda\n{c},winkel,{c}-p2,Veilige chips,500,g,90,,,test,{day},chips,geen\n");
    }
    import(&d, o).await;
    favourite(&d, "chips", "Chips").await;
    d.plan().await;
    d.settings(|x| x["publish_mode"] = json!("akkoord")).await;
    let p = d.plan().await["proposal"].clone();
    allergic(&d, 1, &["pinda".into()]).await;
    confirm(&d).await;
    let (st, v) = d.call("POST", &format!("/plans/{}/accept", p.as_str().unwrap()), Some(json!({}))).await;
    assert_eq!(st, 409, "{v}");
    let w = d.get("/week").await;
    let t = d.post("/trips", json!({"plan_id": w["plan"]["id"]})).await;
    let names: Vec<_> = t["items"].as_array().unwrap().iter().map(|i| i["line"]["name"].clone()).collect();
    assert!(names.contains(&json!("Veilige chips")) && !names.contains(&json!("Pindachips")), "{names:?}");
}

#[tokio::test]
async fn f004_geweigerde_verplaatsing_verandert_niets() {
    let (_s, d) = ready().await;
    let e = d.get("/docs/eter").await;
    let ds = menu(&d.plan().await);
    let i = (1..ds.len()).find(|i| !hard_allergens(&ds[*i].1).is_empty()).unwrap();
    let j = (1..ds.len()).find(|j| *j != i).unwrap();
    d.put(&format!("/docs/dag/{}", Uuid::new_v4()), json!({"data": {"date": ds[i].0, "day": {"cook": true, "eaters": [e[0]["data"]["id"]]}}})).await;
    d.post("/plan/swap", json!({"date": ds[i].0, "recipe_id": ds[i].1})).await;
    d.put(&format!("/docs/dag/{}", Uuid::new_v4()), json!({"data": {"date": ds[j].0, "day": {"cook": false}}})).await;
    allergic(&d, 1, &hard_allergens(&ds[i].1)).await;
    confirm(&d).await;
    d.post("/plan/swap", json!({"date": ds[i].0, "recipe_id": ds[i].1})).await;
    let before = d.get("/docs/dag").await;
    let (st, v) = d.call("POST", "/plan/move", Some(json!({"from": ds[i].0, "to": ds[j].0}))).await;
    assert_eq!(st, 422, "{v}");
    assert_eq!(before, d.get("/docs/dag").await);
}

#[tokio::test]
async fn f056_kleine_wijziging_na_de_aankoop_zet_niets_terug_op_de_lijst() {
    let (_s, d) = ready().await;
    shop_today(&d).await;
    favourite(&d, "chips", "Chips").await;
    d.post("/events", d.ev("toevoegen", None, json!({"text": "2 pakken wc-papier"}))).await;
    let w = d.get("/week").await;
    let t = d.post("/trips", json!({"plan_id": w["plan"]["id"]})).await;
    for i in t["items"].as_array().unwrap() {
        d.post("/events", d.ev("afvinken", Some(&i["id"]), json!({}))).await;
    }
    d.post("/events", d.ev("aankoop", Some(&t["id"]), json!({"paid_cents": 1000}))).await;
    let day = menu(&d.get("/week").await)[1].0.clone();
    d.post("/plan/lock", json!({"date": day, "locked": true})).await;
    let left: Vec<_> = chosen(&d.get("/week").await)["lines"].as_array().unwrap().iter().map(|l| l["name"].clone()).collect();
    assert!(left.is_empty(), "{left:?}");
}

#[tokio::test]
async fn f006_een_dag_te_laat_winkelen_kan() {
    let (_s, d) = ready().await;
    let y = Utc::now().with_timezone(&chrono_tz::Europe::Amsterdam).date_naive() - Days::new(1);
    d.settings(|x| {
        x["shop_weekday"] = json!(y.weekday().num_days_from_monday());
        x["week_a"].as_array_mut().unwrap().iter_mut().for_each(|t| t["cook"] = json!(true));
    }).await;
    let j = d.post("/plans", json!({"shop_date": y})).await["job_id"].as_str().unwrap().to_string();
    while d.get(&format!("/jobs/{j}")).await["status"] == "bezig" {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let past = menu(&d.get("/week").await)[0].clone();
    assert_eq!(past.0, y.to_string());
    let g = lfm::domain::catalog::catalog().recipes.iter().find(|r| r.id == past.1).unwrap().ingredients[0].slug.clone();
    let x = d.get("/docs/eter").await[1].clone();
    let mut v = x["data"].clone();
    v["excluded"] = json!([g]);
    d.put(&format!("/docs/eter/{}", x["id"].as_str().unwrap()), json!({"data": v})).await;
    confirm(&d).await;
    let w = d.get("/week").await;
    let (st, v) = d.call("POST", "/trips", Some(json!({"plan_id": w["plan"]["id"]}))).await;
    assert_eq!(st, 200, "{v}");
}

#[tokio::test]
async fn f032_dieetwijziging_wordt_bewaard_ook_als_plannen_niet_kan() {
    let (_s, d) = ready().await;
    d.plan().await;
    for x in d.get("/docs/winkel").await.as_array().unwrap() {
        let mut v = x["data"].clone();
        v["active"] = json!(false);
        d.put(&format!("/docs/winkel/{}", x["id"].as_str().unwrap()), json!({"data": v})).await;
    }
    allergic(&d, 1, &["gluten".into()]).await;
    assert!(d.get("/week").await["plan"].is_null());
    let (_s, d) = ready().await;
    d.plan().await;
    for x in d.get("/docs/eter").await.as_array().unwrap() {
        let (st, v) = d.call("DELETE", &format!("/docs/eter/{}", x["id"].as_str().unwrap()), None).await;
        assert_eq!(st, 200, "{v}");
    }
    assert!(d.get("/week").await["plan"].is_null());
}

#[tokio::test]
async fn f048_dieetwijziging_houdt_de_gekozen_winkel() {
    let (_s, d) = ready().await;
    let w = d.plan().await;
    let other = w["plan"]["advice"]["plans"].as_array().unwrap().iter().find(|p| p["store_id"] != w["plan"]["store_id"]).unwrap()["store_id"].clone();
    d.post("/plan/store", json!({"store_id": other})).await;
    let w = d.get("/week").await;
    d.post("/trips", json!({"plan_id": w["plan"]["id"]})).await;
    allergic(&d, 1, &["lupine".into()]).await;
    assert_eq!(d.get("/week").await["plan"]["store_id"], other);
}

// ---------- Automatische prijzen: rijen zoals PrijsProfeet ze op 28 december 2026 gaf, met verschoven dagen ----------

fn promo(edit: Value) -> Value {
    let d = Utc::now().date_naive();
    let mut v = json!({"product_id": "ah_wi900001_x", "base_product_id": "ah_wi900001", "name": "AH Spaghetti", "brand": "AH", "ean": "8710400000001", "price": 0.60, "original_price": 1.20, "multi_buy_quantity": 2, "multi_buy_price": 1.20,
        "quantity": "500 g", "unit": "kg", "unit_price": 1.2, "product_url": "https://www.ah.nl/producten/product/wi900001/ah-spaghetti", "retailer": "albert_heijn", "promotion_type": "one_plus_one", "promotion_status": "active",
        "promotional_keywords": ["1 + 1 gratis"], "valid_from": d - Days::new(1), "valid_until": d + Days::new(9), "valid_until_estimated": null, "online_only": false, "loyalty_price": null, "card_required": "Bonuskaart", "max_per_customer": null, "deposit": null,
        "extracted_at": format!("{}T00:00:20.838000", d)});
    v.as_object_mut().unwrap().extend(edit.as_object().unwrap().clone());
    v
}
fn deal(chain: &str, edit: Value) -> Option<lfm::prijsprofeet::Deal> {
    lfm::prijsprofeet::deal(chain, &serde_json::from_value(promo(edit)).unwrap())
}

#[test]
fn a07_alleen_zekere_aanbiedingen_worden_een_korting() {
    use lfm::domain::OfferKind::*;
    let k = |e: Value| deal("ah", e).map(|d| d.kinds);
    assert_eq!(k(json!({})), Some(vec![(BuyNPayM { n: 2, m: 1 }, true)]));
    let d = deal("ah", json!({})).unwrap();
    assert_eq!((d.regular, d.single, d.ext.as_str()), (Some(120), None, "wi900001/ah-spaghetti"), "de stuksprijs bij 1+1 is geen prijs voor één pak");
    assert_eq!(k(json!({"price": 1.0, "multi_buy_price": 1.99, "unit_price": 2.0, "promotional_keywords": ["2 VOOR 1.99"]})), Some(vec![(NForPrice { n: 2, cents: 199 }, true)]));
    assert_eq!(k(json!({"price": 0.9, "multi_buy_price": 1.80, "unit_price": 1.8, "promotional_keywords": ["2e halve prijs"]})), Some(vec![(SecondHalf, true)]));
    assert_eq!(k(json!({"price": 1.0, "multi_buy_price": 2.0, "unit_price": 2.0})), Some(vec![(NForPrice { n: 2, cents: 200 }, true)]), "label en bedrag spreken elkaar tegen: het bedrag telt");
    let single = json!({"multi_buy_quantity": null, "multi_buy_price": null, "card_required": null, "promotional_keywords": []});
    let with = |e: Value| { let mut s = single.clone(); s.as_object_mut().unwrap().extend(e.as_object().unwrap().clone()); s };
    assert_eq!(k(with(json!({}))), Some(vec![(UnitPrice { cents: 60 }, false)]));
    // Ledenprijs aan de kassa vraagt de kaart; tegoed achteraf telt niet.
    assert_eq!(k(with(json!({"loyalty_price": 0.5, "loyalty_benefit": "checkout_price"}))), Some(vec![(UnitPrice { cents: 60 }, false), (UnitPrice { cents: 50 }, true)]));
    assert_eq!(k(with(json!({"loyalty_price": 0.5, "loyalty_benefit": "card_credit"}))), Some(vec![(UnitPrice { cents: 60 }, false)]));
    assert_eq!(deal("ah", json!({"max_per_customer": 4})).unwrap().max_items, Some(8), "vier keer twee stuks");
    for (e, why) in [
        (json!({"online_only": true}), "alleen online"), (json!({"valid_until": null}), "geen einddatum"), (json!({"promotion_status": "historical"}), "oude prijs"), (json!({"promotion_status": null}), "onbekende status"),
        (json!({"promotion_type": "starting"}), "vanaf-prijs"), (json!({"quantity": "Alle zakken van 175 - 260 gram", "unit_price": null, "unit": null}), "meerdere maten"), (json!({"quantity": "100-150 gram"}), "bereik"),
        (json!({"quantity": "5 kg"}), "maat past niet bij de prijs per kilo"), (json!({"quantity": null}), "maat onbekend"), (json!({"price": 0.01}), "geen echte prijs"), (json!({"multi_buy_price": 2.40}), "geen korting"), (json!({"extracted_at": ""}), "peildatum onbekend"),
    ] {
        assert!(deal("ah", e).is_none(), "{why}");
    }
}

#[test]
fn a07_artikelcode_is_gelijk_in_beide_bronnen() {
    let k = |c, e| sources::pkey(c, e);
    assert_eq!(k("ah", "wi900001/ah-spaghetti"), Some("wi900001".into()));
    assert_eq!(k("jumbo", "honig-mix-41-g-528660DS"), Some("528660ds".into()));
    assert_eq!(k("plus", "x-tube-75-ml-335074"), Some("335074".into()));
    assert_eq!(k("dirk", "127993"), Some("127993".into()));
    // DekaMarkt gebruikt in elke bron andere nummers.
    assert_eq!((k("dekamarkt", "465517"), k("ah", "pp:ah_wi1"), k("jumbo", "melk")), (None, None, None));
}

type Rows = Arc<Mutex<(Vec<Value>, u16, Vec<String>)>>;
async fn fake_prices(rows: Vec<Value>) -> (Rows, String) {
    let st: Rows = Arc::new(Mutex::new((rows, 200, vec![])));
    let s2 = st.clone();
    let r = axum::Router::new().route("/api/v1/products/promotional/all", axum::routing::get(move |u: axum::http::Uri| async move {
        let mut g = s2.lock().unwrap();
        g.2.push(u.query().unwrap_or("").to_string());
        let q: std::collections::HashMap<_, _> = u.query().unwrap().split('&').filter_map(|x| x.split_once('=')).collect();
        let all: Vec<Value> = g.0.iter().filter(|r| r["retailer"] == q["retailer"]).cloned().collect();
        let p: usize = q["page"].parse().unwrap();
        let v = json!({"total": all.len(), "page": p, "page_size": 100, "products": all.chunks(100).nth(p - 1).unwrap_or(&[]), "retailer_filter": null});
        (axum::http::StatusCode::from_u16(g.1).unwrap(), axum::Json(v))
    }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, r).await.unwrap() });
    (st, url)
}

#[tokio::test]
async fn a07_aanbiedingen_ophalen_toepassen_verlopen_en_uitzetten() {
    let mut rows = vec![promo(json!({})), promo(json!({"product_id": "j1", "base_product_id": "jumbo_900002DS", "name": "Jumbo Penne 500 g", "ean": null, "retailer": "jumbo", "card_required": null, "product_url": "https://www.jumbo.com/producten/jumbo-penne-500-g-900002DS"}))];
    // Meer dan één bladzijde, zodat bladeren echt getest is.
    rows.extend((0..130).map(|i| promo(json!({"product_id": format!("z{i}"), "base_product_id": format!("z{i}"), "name": format!("Speelgoed {i}"), "product_url": null, "ean": null}))));
    let (st, url) = fake_prices(rows).await;
    let s = start(|c| { c.prijsprofeet_url = url; c.prijsprofeet_pause_ms = 0; }).await;
    let a = first_user(&s).await;
    stores(&a).await;
    let hh = a.hh(&s.app).await;
    let own = Uuid::new_v4();
    let day = Utc::now().date_naive();
    let (st0, v) = import(&a, format!("store_id,channel,sku,name,amount,unit,cents,valid_from,valid_until,source,observed_at,group,allergens\nah,winkel,eigen1,Eigen chips,200,g,150,,,test,{day},chips,\n")).await;
    assert_eq!(st0, 200, "{v}");
    let pid = a.get("/products?group=chips&chain=ah").await["products"][0]["id"].clone();
    a.put(&format!("/docs/actie/{own}"), json!({"data": {"id": own, "chain": "ah", "product_ids": [pid], "kind": {"type": "percent_off", "pct": 10}, "valid_from": day, "valid_to": day}})).await;
    let now = Utc::now();
    lfm::prijsprofeet::tick(&s.app, now).await.unwrap();
    assert!(st.lock().unwrap().2.is_empty(), "uit is uit: er gaat niets naar buiten");
    assert!(a.get("/week").await["credit"].is_null());

    a.settings(|x| x["integrations"]["prijsprofeet"] = json!(true)).await;
    lfm::prijsprofeet::tick(&s.app, now).await.unwrap();
    let asked = st.lock().unwrap().2.clone();
    assert_eq!(asked.len(), 3, "twee bladzijden AH, één Jumbo: {asked:?}");
    assert_eq!(a.get("/week").await["credit"]["url"], "https://www.prijsprofeet.nl");
    let find = |v: Value, e: &str| v["products"].as_array().unwrap().iter().find(|p| p["external_id"].as_str().is_some_and(|x| x.starts_with(e))).cloned();
    let p = find(a.get("/products?group=spaghetti&chain=ah").await, "wi900001").expect("spaghetti uit de actie");
    assert_eq!((p["price_cents"].as_i64(), p["price_source"].as_str(), p["estimated"].as_bool(), p["allergens"].is_null()), (Some(120), Some("PrijsProfeet"), Some(false), true), "gewone prijs, allergenen blijven onbekend");
    let acts = || async { a.get("/docs/actie").await.as_array().unwrap().iter().map(|d| d["data"].clone()).collect::<Vec<_>>() };
    let v = acts().await;
    assert_eq!(v.len(), 3, "{v:?}");
    let o = v.iter().find(|o| o["product_ids"][0] == p["id"]).unwrap();
    assert_eq!((o["kind"]["type"].as_str(), o["needs_card"].as_bool(), o["valid_to"].clone()), (Some("buy_n_pay_m"), Some(true), json!(day + Days::new(9))));

    // Dezelfde ronde nog eens: niets dubbel en geen nieuw verzoek.
    lfm::prijsprofeet::tick(&s.app, now + Duration::minutes(1)).await.unwrap();
    assert_eq!((st.lock().unwrap().2.len(), acts().await.len()), (3, 3));

    // Storing: de aanbiedingen blijven tot 24 uur staan en de fout is zichtbaar.
    st.lock().unwrap().1 = 500;
    lfm::prijsprofeet::tick(&s.app, now + Duration::hours(13)).await.unwrap();
    assert_eq!(acts().await.len(), 3);
    assert!(a.get("/sources").await["sources"].to_string().contains("foutcode 500"));
    lfm::prijsprofeet::tick(&s.app, now + Duration::hours(25)).await.unwrap();
    let v = acts().await;
    assert_eq!((v.len(), v[0]["id"].clone()), (1, json!(own)), "alleen de eigen actie blijft");
    assert_eq!(find(a.get("/products?group=spaghetti&chain=ah").await, "wi900001").unwrap()["estimated"], true, "niet meer bevestigd is een schatting");

    // Herstel, en daarna uitzetten.
    st.lock().unwrap().1 = 200;
    lfm::prijsprofeet::tick(&s.app, now + Duration::hours(26)).await.unwrap();
    assert_eq!(acts().await.len(), 3);
    a.settings(|x| x["integrations"]["prijsprofeet"] = json!(false)).await;
    assert_eq!(acts().await.len(), 1);
    let _ = hh;
}

#[tokio::test]
async fn a07_halve_lijst_of_onbekende_keten_vervangt_niets() {
    let (st, url) = fake_prices(vec![promo(json!({}))]).await;
    let s = start(|c| { c.prijsprofeet_url = url; c.prijsprofeet_pause_ms = 0; }).await;
    let a = first_user(&s).await;
    stores(&a).await;
    a.settings(|x| x["integrations"]["prijsprofeet"] = json!(true)).await;
    let now = Utc::now();
    lfm::prijsprofeet::tick(&s.app, now).await.unwrap();
    // Honderd keer dezelfde rij: het aantal klopt, de inhoud niet.
    st.lock().unwrap().0 = (0..100).map(|_| promo(json!({"name": "AH Penne"}))).collect();
    lfm::prijsprofeet::tick(&s.app, now + Duration::hours(13)).await.unwrap();
    assert!(a.get("/sources").await["sources"].to_string().contains("Onvolledig: 1 van 100"));
    assert_eq!(a.get("/docs/actie").await.as_array().unwrap().len(), 1);
    assert!(a.get("/products?group=spaghetti&chain=ah").await.to_string().contains("AH Spaghetti"));
}

#[tokio::test]
async fn a07_stilstaande_keten_telt_niet_als_actueel() {
    // Bestand van vandaag en een versie van tien dagen eerder: Jumbo beweegt, AH staat stil.
    let file = |j: f64| json!([
        {"n": "ah", "d": (0..60).map(|i| json!({"n": "AH Spaghetti", "l": format!("wi{}/x", 1000 + i), "p": 1.0, "s": "500 g"})).collect::<Vec<_>>()},
        {"n": "jumbo", "d": (0..60).map(|i| json!({"n": "Jumbo Spaghetti", "l": format!("x-{}DS", 100000 + i), "p": j, "s": "500 g"})).collect::<Vec<_>>()}]);
    let (new, old) = ("a".repeat(40), "b".repeat(40));
    let now = Utc::now();
    let feed = format!("<feed><updated>x</updated><entry><id>tag:github.com,2008:Grit::Commit/{new}</id><updated>{}</updated></entry><entry><id>tag:github.com,2008:Grit::Commit/{old}</id><updated>{}</updated></entry></feed>", now.to_rfc3339(), (now - Duration::days(10)).to_rfc3339());
    let r = axum::Router::new()
        .route("/feed", axum::routing::get(move || async move { feed }))
        .route("/x/{rev}/data.json", axum::routing::get(move |axum::extract::Path(rev): axum::extract::Path<String>| async move { axum::Json(file(if rev == "main" { 1.1 } else { 1.0 })) }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, r).await.unwrap() });
    let s = start(|c| { c.checkjebon_url = format!("{url}/x/main/data.json"); c.checkjebon_atom_url = format!("{url}/feed"); }).await;
    let a = first_user(&s).await;
    stores(&a).await;
    let v = a.post("/import/checkjebon", json!({})).await;
    let age = |c: &str| (now - v["per_chain"][c]["observed_at"].as_str().unwrap().parse::<DateTime<Utc>>().unwrap()).num_days();
    assert!(v["per_chain"]["ah"]["observed_at"].is_null() && age("jumbo") == 0, "{v}");
    let v = a.post("/import/checkjebon", json!({})).await;
    assert!(v["per_chain"]["ah"]["observed_at"].is_null() && age("jumbo") == 0, "blijft zo zonder wijziging: {v}");
    let p = a.get("/products?group=spaghetti&chain=ah").await;
    assert!(p["products"].as_array().unwrap().iter().any(|p| p["price_cents"] == 100 && p["price_at"].is_null()), "wel te zien, niet actueel");
}

#[tokio::test]
async fn a07_verse_prijs_gaat_voor_oude_lage_prijs() {
    let (s, a) = ready().await;
    let hh = a.hh(&s.app).await;
    let known = db::products(&s.app.db, hh).await.unwrap();
    let mut c = s.app.db.acquire().await.unwrap();
    for p in known.iter().filter(|p| p.chain == "ah") {
        let old = lfm::domain::Product { id: Uuid::new_v4(), external_id: Some(format!("oud-{}", p.id)), price_cents: Some(1), price_at: Some(Utc::now() - Duration::days(30)), ..p.clone() };
        db::save_product(&mut c, hh, &old, true).await.unwrap();
    }
    drop(c);
    let w = a.plan().await;
    let plan = w["plan"]["advice"]["plans"].as_array().unwrap().iter().find(|p| p["chain"] == "ah" || p["store_name"] == "Albert Heijn").unwrap();
    assert!(plan["stale"].as_array().unwrap().is_empty(), "{}", plan["stale"]);
}

#[test]
fn a07_schatting_kaartprijs_en_onzin_uit_de_bron() {
    let d = Utc::now().date_naive();
    // PLUS noemt geen einddatum; de bron schat die. Alleen de dag van de laatste controle is dan zeker.
    assert_eq!(deal("ah", json!({"valid_until_estimated": true})).unwrap().to, d);
    assert!(deal("ah", json!({"valid_until_estimated": true, "promotion_status": "upcoming", "valid_from": d + Days::new(2)})).is_none());
    assert!(deal("ah", json!({})).unwrap().card);
    for e in [json!({"original_price": 1e17}), json!({"price": 1e300}), json!({"max_per_customer": i64::MAX}), json!({"deposit": -1.0}), json!({"loyalty_price": 1e12})] {
        assert!(deal("ah", e.clone()).is_none(), "{e}");
    }
}

/// Eén pak voor 60 cent zonder van-prijs.
fn single(edit: Value) -> Value {
    let mut v = promo(json!({"multi_buy_quantity": null, "multi_buy_price": null, "card_required": null, "original_price": null, "promotional_keywords": []}));
    v.as_object_mut().unwrap().extend(edit.as_object().unwrap().clone());
    v
}
async fn offers_on(rows: Vec<Value>) -> (Rows, Srv, Dev) {
    let (st, url) = fake_prices(rows).await;
    let s = start(|c| { c.prijsprofeet_url = url; c.prijsprofeet_pause_ms = 0; }).await;
    let a = first_user(&s).await;
    stores(&a).await;
    a.settings(|x| x["integrations"]["prijsprofeet"] = json!(true)).await;
    (st, s, a)
}
async fn spaghetti(a: &Dev) -> Vec<Value> {
    a.get("/products?group=spaghetti&chain=ah").await["products"].as_array().unwrap().clone()
}
async fn auto_offers(a: &Dev) -> Vec<Value> {
    a.get("/docs/actie").await.as_array().unwrap().iter().map(|d| d["data"].clone()).filter(|d| d["source"] == "PrijsProfeet").collect()
}

#[tokio::test]
async fn a07_kaartprijs_zonder_gewone_prijs_geldt_niet_voor_iedereen() {
    let (_, s, a) = offers_on(vec![single(json!({"card_required": "Bonuskaart"}))]).await;
    lfm::prijsprofeet::tick(&s.app, Utc::now()).await.unwrap();
    assert!(spaghetti(&a).await.is_empty() && auto_offers(&a).await.is_empty());
}

#[tokio::test]
async fn a07_eigen_nieuwere_prijs_blijft_en_korting_telt_niet_dubbel() {
    let (_, s, a) = offers_on(vec![single(json!({}))]).await;
    let d = Utc::now().date_naive();
    let (c, v) = import(&a, format!("store_id,channel,sku,name,amount,unit,cents,valid_from,valid_until,source,observed_at,group,allergens\nah,winkel,wi900001/ah-spaghetti,AH Spaghetti,500,g,120,{d},{},test,{},spaghetti,\n", d + Days::new(5), Utc::now().to_rfc3339())).await;
    assert_eq!(c, 200, "{v}");
    lfm::prijsprofeet::tick(&s.app, Utc::now()).await.unwrap();
    assert_eq!(spaghetti(&a).await[0]["price_cents"], 120);

    let st = lfm::domain::Store { id: Uuid::new_v4(), chain: "ah".into(), ..Default::default() };
    let p = lfm::domain::Product { id: Uuid::new_v4(), chain: "ah".into(), price_cents: Some(60), price_source: lfm::prijsprofeet::DEAL_PRICE.into(), ..Default::default() };
    let o = |k: Value| serde_json::from_value::<lfm::domain::Offer>(json!({"id": Uuid::new_v4(), "chain": "ah", "store_id": null, "product_ids": [p.id], "kind": k, "valid_from": d, "valid_to": d, "needs_card": false, "max_items": null, "private_to": null, "confirmed": true})).unwrap();
    let cards = Default::default();
    let ctx = lfm::domain::pricing::Ctx { date: d, store: &st, cards: &cards, profiles: &[] };
    assert_eq!(lfm::domain::pricing::price_basket(&[(&p, 1)], &[o(json!({"type": "percent_off", "pct": 50}))], &ctx).total(), 60);
    assert_eq!(lfm::domain::pricing::price_basket(&[(&p, 1)], &[o(json!({"type": "unit_price", "cents": 50}))], &ctx).total(), 50);
}

#[tokio::test]
async fn a07_lege_lijst_of_rare_tekens_houden_de_rest_niet_tegen() {
    let jumbo = |n: &str| promo(json!({"product_id": "j1", "base_product_id": "jumbo_900002DS", "name": n, "ean": null, "retailer": "jumbo", "card_required": null, "product_url": "https://www.jumbo.com/producten/jumbo-penne-500-g-900002DS"}));
    let (st, s, a) = offers_on(vec![promo(json!({"brand": "A\u{0}H"})), jumbo("Jumbo Penne 500 g")]).await;
    let now = Utc::now();
    lfm::prijsprofeet::tick(&s.app, now).await.unwrap();
    assert_eq!(auto_offers(&a).await.len(), 2, "een nulteken breekt de ronde niet af");
    st.lock().unwrap().0.clear();
    lfm::prijsprofeet::tick(&s.app, now + Duration::hours(13)).await.unwrap();
    assert_eq!(auto_offers(&a).await.len(), 2, "een lege lijst wist niets");
    assert!(a.get("/sources").await["sources"].to_string().contains("lege lijst"));
}

#[tokio::test]
async fn a07_uitzetten_of_winkel_weg_ruimt_alles_op() {
    let (_, s, a) = offers_on(vec![promo(json!({}))]).await;
    let hh = a.hh(&s.app).await;
    let now = Utc::now();
    let day = |n| now - Duration::days(n);
    let item = sources::CatItem { chain: "ah".into(), ext: "wi900001/ah-spaghetti".into(), name: "AH Spaghetti".into(), size: "500 g".into(), cents: 110 };
    sources::store_catalog(&s.app, &[item], &[("ah".to_string(), day(2))].into()).await.unwrap();
    sources::apply_checkjebon(&s.app, hh, now).await.unwrap();
    lfm::prijsprofeet::tick(&s.app, now).await.unwrap();
    assert_eq!(spaghetti(&a).await[0]["price_cents"], 120);
    a.settings(|x| { x["integrations"]["prijsprofeet"] = json!(false); x["integrations"]["checkjebon"] = json!(true); }).await;
    let p = spaghetti(&a).await;
    assert_eq!((p.len(), p[0]["price_cents"].as_i64(), p[0]["price_source"].as_str(), p[0]["estimated"].as_bool()), (1, Some(110), Some("Checkjebon (webprijs)"), Some(false)), "de andere bron neemt het over");
    let left: i64 = sqlx::query_scalar("select count(*) from prices where household_id=$1 and source like 'PrijsProfeet%'").bind(hh).fetch_one(&s.app.db).await.unwrap();
    assert_eq!(left, 0);

    a.settings(|x| x["integrations"]["prijsprofeet"] = json!(true)).await;
    assert_eq!(auto_offers(&a).await.len(), 1, "opnieuw aan");
    for d in a.get("/docs/winkel").await.as_array().unwrap() {
        a.call("DELETE", &format!("/docs/winkel/{}", d["id"].as_str().or(d["data"]["id"].as_str()).unwrap()), None).await;
    }
    assert!(auto_offers(&a).await.is_empty(), "zonder winkel geen aanbiedingen");
}

#[tokio::test]
async fn a07_na_24_uur_weg_ook_als_de_bron_blijft_hangen() {
    let (st, s, a) = offers_on(vec![promo(json!({}))]).await;
    let now = Utc::now();
    lfm::prijsprofeet::tick(&s.app, now).await.unwrap();
    assert_eq!(auto_offers(&a).await.len(), 1);
    st.lock().unwrap().1 = 503;
    // De bron vraagt om te wachten; ondertussen moet het oude al weg zijn.
    let app = s.app.clone();
    let t = tokio::spawn(async move { lfm::prijsprofeet::tick(&app, now + Duration::hours(24)).await });
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    assert!(!t.is_finished() && auto_offers(&a).await.is_empty());
    t.abort();
}

#[tokio::test]
async fn a07_verkeerd_ingedeelde_producten_van_vroeger_verdwijnen_uit_de_soort() {
    let s = start(|_| {}).await;
    let a = first_user(&s).await;
    stores(&a).await;
    let hh = a.hh(&s.app).await;
    let now = Utc::now();
    let mut c = s.app.db.acquire().await.unwrap();
    // Zo stond het er na 0.1.0: vleeswaren bij de kruiden, met de datum van het bestand.
    let old = |ext: &str, name: &str, group: &str| lfm::domain::Product { id: Uuid::new_v4(), chain: "ah".into(), external_id: Some(ext.into()), name: name.into(), group: group.into(), size: 100_000, price_cents: Some(50), price_at: Some(now), price_source: "Checkjebon (webprijs)".into(), ..Default::default() };
    for p in [old("wi1/x", "AH Kipfilet Italiaanse kruiden", "italiaanse-kruiden"), old("wi2/x", "Verdwenen spaghetti", "spaghetti")] {
        db::save_product(&mut c, hh, &p, true).await.unwrap();
    }
    drop(c);
    let item = |e: &str, n: &str| sources::CatItem { chain: "ah".into(), ext: e.into(), name: n.into(), size: "100 g".into(), cents: 75 };
    sources::store_catalog(&s.app, &[item("wi1/x", "AH Kipfilet Italiaanse kruiden"), item("wi3/x", "AH Italiaanse kruiden")], &Default::default()).await.unwrap();
    sources::apply_checkjebon(&s.app, hh, now).await.unwrap();
    let ps = db::products(&s.app.db, hh).await.unwrap();
    let find = |e: &str| ps.iter().find(|p| p.external_id.as_deref() == Some(e)).unwrap();
    assert_eq!((find("wi1/x").group.as_str(), find("wi1/x").price_at), ("", None));
    assert_eq!((find("wi3/x").group.as_str(), find("wi3/x").price_at), ("italiaanse-kruiden", None));
    assert!(find("wi2/x").estimated);
}
