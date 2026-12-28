use crate::domain::{catalog::catalog, planner::World, *};
use crate::{not_found, ApiError, Res};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use sqlx::{PgConnection, PgExecutor, PgPool, Row};
use uuid::Uuid;

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!();

/// Vaste ID voor een dag, zodat een dagregel per datum uniek is.
pub fn day_id(d: NaiveDate) -> Uuid {
    use chrono::Datelike;
    Uuid::from_u128(0xda7e_0000_0000_4000_8000_0000_0000_0000 + d.num_days_from_ce() as u128)
}

pub async fn changed(db: impl PgExecutor<'_>, hh: Uuid, kind: &str, id: &str) -> Res<()> {
    sqlx::query("insert into changes (household_id, kind, entity_id) values ($1,$2,$3)").bind(hh).bind(kind).bind(id).execute(db).await?;
    Ok(())
}

pub async fn docs<T: DeserializeOwned>(db: impl PgExecutor<'_>, hh: Uuid, kind: &str) -> Res<Vec<T>> {
    let rows = sqlx::query("select data from docs where household_id=$1 and kind=$2 order by id").bind(hh).bind(kind).fetch_all(db).await?;
    rows.into_iter().map(|r| serde_json::from_value(r.get::<Value, _>(0)).map_err(Into::into)).collect()
}

/// Slaat op met versiecontrole: een verouderde base_version geeft 409 met beide versies.
pub async fn put_doc(db: &mut PgConnection, hh: Uuid, kind: &str, id: Uuid, data: &impl Serialize, base: Option<i64>) -> Res<i64> {
    let mut data = serde_json::to_value(data)?;
    if let Some(o) = data.as_object_mut() {
        o.insert("id".into(), json!(id));
    }
    let cur = sqlx::query("select data, version from docs where household_id=$1 and kind=$2 and id=$3 for update").bind(hh).bind(kind).bind(id).fetch_optional(&mut *db).await?;
    if let (Some(b), Some(c)) = (base, &cur) {
        let v: i64 = c.get(1);
        if v != b {
            return Err(ApiError::new(409, "conflict", "Iemand anders heeft dit net aangepast. Kies welke versie je wilt houden.")
                .with(json!({"huidig": c.get::<Value,_>(0), "jouw": data, "version": v})));
        }
    }
    let v: i64 = sqlx::query_scalar(
        "insert into docs (household_id, kind, id, data) values ($1,$2,$3,$4)
         on conflict (household_id, kind, id) do update set data=excluded.data, version=docs.version+1, updated_at=now() returning version",
    )
    .bind(hh).bind(kind).bind(id).bind(&data).fetch_one(&mut *db).await?;
    changed(&mut *db, hh, kind, &id.to_string()).await?;
    Ok(v)
}

pub async fn get_doc<T: DeserializeOwned>(db: impl PgExecutor<'_>, hh: Uuid, kind: &str, id: Uuid) -> Res<T> {
    let v: Option<Value> = sqlx::query_scalar("select data from docs where household_id=$1 and kind=$2 and id=$3").bind(hh).bind(kind).bind(id).fetch_optional(db).await?;
    Ok(serde_json::from_value(v.ok_or_else(|| not_found("Item"))?)?)
}

pub async fn del_doc(db: &mut PgConnection, hh: Uuid, kind: &str, id: Uuid) -> Res<()> {
    let n = sqlx::query("delete from docs where household_id=$1 and kind=$2 and id=$3").bind(hh).bind(kind).bind(id).execute(&mut *db).await?.rows_affected();
    if n == 0 {
        return Err(not_found("Item"));
    }
    changed(db, hh, kind, &id.to_string()).await
}

pub async fn settings(db: impl PgExecutor<'_>, hh: Uuid) -> Res<(Settings, i64)> {
    let r = sqlx::query("select settings, settings_version from households where id=$1").bind(hh).fetch_one(db).await?;
    Ok((serde_json::from_value(r.get(0))?, r.get(1)))
}

pub fn product_row(r: &sqlx::postgres::PgRow) -> Res<Product> {
    let mut p: Product = serde_json::from_value(r.get("data"))?;
    p.id = r.get("id");
    p.chain = r.get("chain");
    p.external_id = r.get("external_id");
    p.price_cents = r.get("price_cents");
    p.price_at = r.get("price_at");
    p.price_source = r.get("price_source");
    p.estimated = r.get("estimated");
    Ok(p)
}

pub async fn products(db: impl PgExecutor<'_>, hh: Uuid) -> Res<Vec<Product>> {
    let rows = sqlx::query("select * from products where household_id=$1 order by id").bind(hh).fetch_all(db).await?;
    rows.iter().map(product_row).collect()
}

/// Slaat een product op en bewaart elke waargenomen prijs in de geschiedenis.
pub async fn save_product(db: &mut PgConnection, hh: Uuid, p: &Product, regular: bool) -> Res<Uuid> {
    let mut data = serde_json::to_value(p)?;
    for k in ["price_cents", "price_at", "price_source", "estimated", "external_id", "id", "chain"] {
        data.as_object_mut().unwrap().remove(k);
    }
    let id: Uuid = sqlx::query_scalar(
        "insert into products (id, household_id, chain, external_id, data, price_cents, price_at, price_source, estimated)
         values ($1,$2,$3,$4,$5,$6,$7,$8,$9)
         on conflict (id) do update set chain=excluded.chain, external_id=excluded.external_id, data=excluded.data, price_cents=excluded.price_cents,
           price_at=excluded.price_at, price_source=excluded.price_source, estimated=excluded.estimated
         where products.household_id = excluded.household_id returning id",
    )
    .bind(p.id).bind(hh).bind(&p.chain).bind(&p.external_id).bind(data).bind(p.price_cents).bind(p.price_at).bind(&p.price_source).bind(p.estimated)
    .fetch_optional(&mut *db).await?.ok_or_else(|| not_found("Product"))?;
    if let (Some(c), Some(at)) = (p.price_cents, p.price_at) {
        sqlx::query("insert into prices (id, household_id, product_id, cents, observed_at, source, regular) values ($1,$2,$3,$4,$5,$6,$7)
                     on conflict (product_id, observed_at, source) do update set cents=excluded.cents")
            .bind(Uuid::new_v4()).bind(hh).bind(id).bind(c).bind(at).bind(&p.price_source).bind(regular).execute(&mut *db).await?;
    }
    Ok(id)
}

pub async fn lots(db: impl PgExecutor<'_>, hh: Uuid) -> Res<Vec<Lot>> {
    let rows = sqlx::query("select id, data, qty from lots where household_id=$1 and qty > 0 order by id").bind(hh).fetch_all(db).await?;
    rows.iter()
        .map(|r| {
            let mut l: Lot = serde_json::from_value(r.get(1))?;
            l.id = r.get(0);
            l.qty = r.get(2);
            Ok(l)
        })
        .collect()
}

/// Boekt een voorraadmutatie. Een herhaling met dezelfde referentie telt niet nog eens.
pub async fn move_lot(db: &mut PgConnection, hh: Uuid, lot: Uuid, group: &str, delta: i64, reason: &str, reference: &str) -> Res<bool> {
    let n = sqlx::query("insert into movements (id, household_id, lot_id, product_group, delta, reason, ref) values ($1,$2,$3,$4,$5,$6,$7) on conflict do nothing")
        .bind(Uuid::new_v4()).bind(hh).bind(lot).bind(group).bind(delta).bind(reason).bind(reference).execute(&mut *db).await?.rows_affected();
    if n == 0 {
        return Ok(false);
    }
    sqlx::query("update lots set qty = qty + $3, version = version + 1 where id=$1 and household_id=$2").bind(lot).bind(hh).bind(delta).execute(&mut *db).await?;
    changed(db, hh, "voorraad", &lot.to_string()).await?;
    Ok(true)
}

pub async fn add_lot(db: &mut PgConnection, hh: Uuid, l: &Lot, reason: &str, reference: &str) -> Res<()> {
    let mut d = serde_json::to_value(l)?;
    d.as_object_mut().unwrap().remove("qty");
    let n = sqlx::query("insert into lots (id, household_id, data, qty) values ($1,$2,$3,0) on conflict do nothing").bind(l.id).bind(hh).bind(d).execute(&mut *db).await?.rows_affected();
    if n == 1 {
        move_lot(db, hh, l.id, &l.group, l.qty, reason, reference).await?;
    }
    Ok(())
}

pub async fn world(db: &PgPool, hh: Uuid, now: DateTime<Utc>, shop: NaiveDate) -> Res<World> {
    let (settings, _) = settings(db, hh).await?;
    let c = catalog();
    let mut ings = c.ingredients.clone();
    for a in docs::<Ingredient>(db, hh, "artikel").await? {
        ings.insert(a.slug.clone(), a);
    }
    let mut recipes = c.recipes.clone();
    for v in docs::<Value>(db, hh, "recept").await? {
        if v["status"] == "actief" {
            recipes.push(serde_json::from_value(v["recipe"].clone())?);
        }
    }
    let ratings = sqlx::query_as::<_, (Uuid, String, String)>("select eater_id, recipe_id, rating from ratings where household_id=$1").bind(hh).fetch_all(db).await?;
    let cooked = sqlx::query_as::<_, (String, NaiveDate)>("select recipe_id, max(date) from cooked where household_id=$1 group by 1").bind(hh).fetch_all(db).await?;
    let extras = docs::<Value>(db, hh, "extra").await?;
    let days = docs::<Value>(db, hh, "dag").await?;
    Ok(World {
        now,
        settings,
        eaters: docs(db, hh, "eter").await?,
        ings,
        recipes,
        stores: docs(db, hh, "winkel").await?,
        products: products(db, hh).await?,
        offers: docs(db, hh, "actie").await?,
        favs: docs(db, hh, "favoriet").await?,
        lots: lots(db, hh).await?,
        extras: extras.into_iter().filter(|e| e["shop_date"] == json!(shop)).map(serde_json::from_value).collect::<Result<_, _>>()?,
        ratings: ratings.into_iter().filter_map(|(e, r, v)| Some((e, r, serde_json::from_value(json!(v)).ok()?))).collect(),
        last_cooked: cooked.into_iter().collect(),
        overrides: days.into_iter().filter_map(|d| Some((serde_json::from_value(d["date"].clone()).ok()?, serde_json::from_value(d["day"].clone()).ok()?))).collect(),
    })
}
