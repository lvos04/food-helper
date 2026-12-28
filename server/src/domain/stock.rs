//! Voorraadtips: houdbare producten die nu veel goedkoper zijn dan normaal. Aanvullende eis A06.
use super::planner::{diet_ok, is_open, product_safe, variant_ok, World};
use super::pricing::{self, Ctx};
use super::types::*;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StockTip {
    pub product_id: Uuid,
    pub store_id: Uuid,
    pub store_name: String,
    pub group: String,
    pub name: String,
    /// voorraadkast of vriezer
    pub place: String,
    pub count: i64,
    pub size: Milli,
    pub unit: Unit,
    pub total_cents: Cents,
    pub each_cents: Cents,
    pub normal_cents: Cents,
    pub saving_cents: Cents,
    pub percent: i64,
    pub offer: Option<String>,
    pub why: String,
}

/// Waar een product lang goed blijft; None = niet geschikt om in te slaan.
pub fn keeps(i: &Ingredient) -> Option<&'static str> {
    match i.category.as_str() {
        "diepvries" | "vlees" | "vis" | "vega" => Some("vriezer"),
        "kast" | "huishouden" | "verzorging" | "huisdier" => Some("voorraadkast"),
        "basis" if i.department == "Brood" || i.slug == "wraps" => Some("vriezer"),
        "basis" if i.department != "Groente & fruit" => Some("voorraadkast"),
        "drinken" if i.department == "Koffie & thee" => Some("voorraadkast"),
        _ => None,
    }
}

/// `normal` is de normale prijs per product uit de eigen prijsgeschiedenis. Zonder geschiedenis
/// telt alleen een geldige actie ten opzichte van de gewone schapprijs als bewijs.
pub fn tips(w: &World, date: NaiveDate, normal: &BTreeMap<Uuid, Cents>, bought: &BTreeSet<String>, limit: usize) -> Vec<StockTip> {
    let s = &w.settings;
    if s.stock_tip_pct <= 0 {
        return vec![];
    }
    let allergies: BTreeSet<String> = w.eaters.iter().flat_map(|e| e.allergies.iter().cloned()).collect();
    let profiles: Vec<Uuid> = w.eaters.iter().map(|e| e.id).collect();
    let mut best: BTreeMap<(Uuid, String), StockTip> = BTreeMap::new();
    for st in w.stores.iter().filter(|x| x.active && is_open(x, date)) {
        let ctx = Ctx { date, store: st, cards: &s.cards, profiles: &profiles };
        for p in w.products.iter().filter(|p| p.chain == st.chain && !p.unavailable && !p.estimated && p.size > 0) {
            let ing = w.ing(&p.group);
            let (Some(place), Some(price)) = (keeps(&ing), p.price_cents) else { continue };
            let current = p.price_at.is_some_and(|t| (w.now - t).num_days() <= s.max_price_age_days)
                && p.valid_until.is_none_or(|d| d >= date)
                && p.valid_from.is_none_or(|d| d <= date);
            let food = !matches!(ing.category.as_str(), "huishouden" | "verzorging" | "huisdier");
            let safe = !food || (w.eaters.iter().all(|e| diet_ok(&ing, e) && !e.dislikes.iter().any(|d| d.slug == p.group && d.form.is_none())) && product_safe(&p.allergens, &allergies));
            let favs: Vec<&Favourite> = w.favs.iter().filter(|f| f.group == p.group).collect();
            // Vast merk of vaste smaak blijft gelden; niet-voedsel alleen als jullie het gebruiken.
            let wanted = if favs.is_empty() { food && ing.slug != "koffie" && ing.slug != "thee" || bought.contains(&p.group) } else { favs.iter().any(|f| variant_ok(f, p) && f.skip_until.is_none_or(|d| d <= date)) };
            if !current || !safe || !wanted {
                continue;
            }
            let have = w.lots.iter().filter(|l| l.group == p.group && l.qty > 0).map(|l| (l.qty + l.pack_size.max(1) - 1) / l.pack_size.max(1)).sum::<i64>();
            let cap = favs.iter().filter_map(|f| f.max_stock).min().unwrap_or(s.stock_tip_max_packs);
            let room = cap - have;
            // Actieprijzen vergelijken met de hoogste betrouwbare normaalprijs is misleidend; neem de laagste.
            let usual = normal.get(&p.id).copied();
            let offers: Vec<Offer> = w.offers.iter().filter(|o| o.product_ids.contains(&p.id) && pricing::applies(o, &ctx)).cloned().collect();
            let base = usual.map_or(price, |u| if offers.is_empty() { u } else { u.min(price) });
            let mut top: Option<(i64, i64, pricing::Priced)> = None;
            for n in 1..=room {
                let c = pricing::price_basket(&[(p, n)], &offers, &ctx);
                let pay = c.goods - c.discount;
                let pct = if base > 0 { (base * n - pay) * 100 / (base * n) } else { 0 };
                // Meer pakken alleen als het percentage gelijk of beter blijft.
                if pct >= s.stock_tip_pct && top.as_ref().is_none_or(|t| pct >= t.1) {
                    top = Some((n, pct, c));
                }
            }
            let Some((n, pct, c)) = top else { continue };
            let pay = c.goods - c.discount;
            let offer = c.per_product.get(&p.id).map(|x| x.1.clone());
            let t = StockTip {
                product_id: p.id,
                store_id: st.id,
                store_name: st.name.clone(),
                group: p.group.clone(),
                name: p.name.clone(),
                place: place.into(),
                count: n,
                size: p.size,
                unit: p.unit,
                total_cents: pay + c.deposit,
                each_cents: (pay + n / 2) / n,
                normal_cents: base,
                saving_cents: base * n - pay,
                percent: pct,
                why: format!(
                    "{pct}% onder de {}. {}",
                    if usual.is_some() { "normale prijs van de laatste vier weken" } else { "gewone schapprijs" },
                    match (place, food) {
                        ("vriezer", _) if ing.category == "diepvries" => "Blijft lang goed in de vriezer.",
                        ("vriezer", _) => "Vries het in op de dag van aankoop.",
                        _ => "Blijft lang goed in de kast.",
                    }
                ),
                offer,
            };
            let per_base = |t: &StockTip| t.each_cents * 1_000_000 / t.size;
            let k = (st.id, p.group.clone());
            if best.get(&k).is_none_or(|o| per_base(&t) < per_base(o)) {
                best.insert(k, t);
            }
        }
    }
    let mut v: Vec<StockTip> = best.into_values().collect();
    v.sort_by_key(|t| (-t.percent, -t.saving_cents, t.name.clone()));
    let mut per: BTreeMap<Uuid, usize> = BTreeMap::new();
    v.retain(|t| {
        let n = per.entry(t.store_id).or_default();
        *n += 1;
        *n <= limit
    });
    v
}
