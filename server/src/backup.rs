//! Consistente export van alle tabellen en herstel naar een lege database. F115
use crate::{ApiError, App, Res};
use aes_gcm::{aead::{Aead, KeyInit}, Aes256Gcm, Nonce};
use chrono::{DateTime, Utc};
use rand::RngCore;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Volgorde volgt de verwijzingen. Sessies en de openbare catalogus blijven bewust weg.
const TABLES: [&str; 20] = [
    "households", "users", "docs", "products", "prices", "ratings", "plans", "trips", "trip_items", "events", "purchases", "lots", "movements",
    "cooked", "jobs", "notifications", "busy_times", "ai_usage", "changes", "links",
];
const KEEP: usize = 14;

fn io(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(500, "backup", format!("Back-up mislukt: {e}"))
}

pub async fn export(db: &PgPool) -> Res<Vec<u8>> {
    let mut tx = db.begin().await?;
    sqlx::query("set transaction isolation level repeatable read read only").execute(&mut *tx).await?;
    let mut t = serde_json::Map::new();
    for name in TABLES {
        let v: Value = sqlx::query_scalar(&format!("select coalesce(jsonb_agg(to_jsonb(x)), '[]') from {name} x")).fetch_one(&mut *tx).await?;
        t.insert(name.into(), v);
    }
    let schema: i64 = sqlx::query_scalar("select max(version) from _sqlx_migrations").fetch_one(&mut *tx).await?;
    let data = serde_json::to_vec(&t)?;
    let head = json!({"app": "leon-food-manager", "version": env!("CARGO_PKG_VERSION"), "schema": schema, "created_at": Utc::now(), "sha256": hex::encode(Sha256::digest(&data))});
    let mut z = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
    z.write_all(head.to_string().as_bytes()).and_then(|_| z.write_all(b"\n")).and_then(|_| z.write_all(&data)).map_err(io)?;
    z.finish().map_err(io)
}

fn key(pass: &str, salt: &[u8]) -> Res<[u8; 32]> {
    let mut k = [0u8; 32];
    argon2::Argon2::default().hash_password_into(pass.as_bytes(), salt, &mut k).map_err(io)?;
    Ok(k)
}
pub fn encrypt(pass: &str, data: &[u8]) -> Res<Vec<u8>> {
    let mut s = [0u8; 28];
    rand::rngs::OsRng.fill_bytes(&mut s);
    let c = Aes256Gcm::new_from_slice(&key(pass, &s[..16])?).unwrap().encrypt(Nonce::from_slice(&s[16..]), data).map_err(io)?;
    Ok([b"LFM1".as_slice(), &s, &c].concat())
}
pub fn decrypt(pass: &str, d: &[u8]) -> Res<Vec<u8>> {
    if d.len() < 32 || &d[..4] != b"LFM1" {
        return Err(io("geen versleutelde back-up"));
    }
    Aes256Gcm::new_from_slice(&key(pass, &d[4..20])?).unwrap().decrypt(Nonce::from_slice(&d[20..32]), &d[32..]).map_err(|_| io("verkeerd wachtwoord of beschadigd bestand"))
}

fn write_atomic(path: &Path, data: &[u8]) -> Res<()> {
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp).map_err(io)?;
    // Bevat accountgegevens: niet leesbaar voor andere gebruikers.
    f.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o640)).map_err(io)?;
    f.write_all(data).and_then(|_| f.sync_all()).map_err(io)?;
    std::fs::rename(&tmp, path).map_err(io)
}
fn prune(dir: &Path) {
    let mut v: Vec<PathBuf> = list(dir);
    v.sort();
    for p in v.iter().take(v.len().saturating_sub(KEEP)) {
        let _ = std::fs::remove_file(p);
    }
}
fn list(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("lfm-") && (n.ends_with(".json.gz") || n.ends_with(".lfmenc")))).collect()
}

/// De dagelijkse back-up heeft één naam per dag: opnieuw proberen verdringt dan geen oudere dagen.
pub async fn run(app: &App, daily: bool) -> Res<Value> {
    let data = export(&app.db).await?;
    verify(&data)?;
    let dir = app.cfg.data_dir.join("exports");
    std::fs::create_dir_all(&dir).map_err(io)?;
    let name = format!("lfm-{}", Utc::now().format(if daily { "%Y%m%d-000000" } else { "%Y%m%d-%H%M%S" }));
    let file = dir.join(format!("{name}.json.gz"));
    write_atomic(&file, &data)?;
    prune(&dir);
    let mut copy = Value::Null;
    if let Some(d) = &app.cfg.backup_copy_dir {
        let pass = app.cfg.backup_passphrase.as_deref().ok_or_else(|| io("LFM_BACKUP_COPY_DIR is ingesteld zonder LFM_BACKUP_PASSPHRASE; er gaat geen onversleutelde kopie weg"))?;
        let f = d.join(format!("{name}.lfmenc"));
        write_atomic(&f, &encrypt(pass, &data)?)?;
        prune(d);
        copy = json!(f.file_name().and_then(|n| n.to_str()));
    }
    Ok(json!({"file": file.file_name().and_then(|n| n.to_str()), "bytes": data.len(), "encrypted_copy": copy}))
}

pub fn overview(app: &App) -> Vec<Value> {
    let mut v = list(&app.cfg.data_dir.join("exports"));
    v.sort();
    v.reverse();
    v.iter()
        .filter_map(|p| {
            let m = p.metadata().ok()?;
            Some(json!({"file": p.file_name()?.to_str()?, "bytes": m.len(), "at": DateTime::<Utc>::from(m.modified().ok()?)}))
        })
        .collect()
}

/// Leest de back-up en controleert de checksum.
pub fn verify(gz: &[u8]) -> Res<(Value, serde_json::Map<String, Value>)> {
    let mut s = vec![];
    flate2::read::GzDecoder::new(gz).read_to_end(&mut s).map_err(io)?;
    let n = s.iter().position(|b| *b == b'\n').ok_or_else(|| io("manifest ontbreekt"))?;
    let head: Value = serde_json::from_slice(&s[..n])?;
    if head["app"] != "leon-food-manager" || head["sha256"] != json!(hex::encode(Sha256::digest(&s[n + 1..]))) {
        return Err(io("checksum klopt niet"));
    }
    Ok((head, serde_json::from_slice(&s[n + 1..])?))
}

/// Herstelt uitsluitend in een lege database, in één transactie.
pub async fn restore(db: &PgPool, gz: &[u8]) -> Res<Value> {
    let (head, tables) = verify(gz)?;
    let n: i64 = sqlx::query_scalar("select count(*) from households").fetch_one(db).await?;
    if n > 0 {
        return Err(ApiError::new(409, "niet_leeg", "Deze database is niet leeg. Herstel alleen naar een nieuwe, lege installatie."));
    }
    let schema: i64 = sqlx::query_scalar("select max(version) from _sqlx_migrations").fetch_one(db).await?;
    if head["schema"].as_i64().unwrap_or(i64::MAX) > schema {
        return Err(io("deze back-up komt uit een nieuwere versie van de app"));
    }
    let mut tx = db.begin().await?;
    sqlx::query("delete from codes").execute(&mut *tx).await?;
    sqlx::query("delete from jobs").execute(&mut *tx).await?;
    let mut counts = serde_json::Map::new();
    for name in TABLES {
        let rows = tables.get(name).cloned().unwrap_or(json!([]));
        let q = sqlx::query(&format!("insert into {name} select * from jsonb_populate_recordset(null::{name}, $1)")).bind(&rows).execute(&mut *tx).await?;
        if q.rows_affected() as usize != rows.as_array().map_or(0, Vec::len) {
            return Err(io(format!("tabel {name} is onvolledig hersteld")));
        }
        counts.insert(name.into(), json!(q.rows_affected()));
    }
    sqlx::query("select setval('changes_seq_seq', greatest((select coalesce(max(seq),0) from changes),1))").execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(json!({"manifest": head, "rows": counts}))
}

pub async fn table_counts(db: &PgPool) -> Res<Value> {
    let mut m = serde_json::Map::new();
    for t in TABLES {
        let r = sqlx::query(&format!("select count(*), md5(coalesce(string_agg(to_jsonb(x)::text, ',' order by to_jsonb(x)::text),'')) from {t} x")).fetch_one(db).await?;
        m.insert(t.into(), json!([r.get::<i64, _>(0), r.get::<String, _>(1)]));
    }
    Ok(json!(m))
}
