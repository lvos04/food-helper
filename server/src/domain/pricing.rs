use super::types::*;
use chrono::{DateTime, NaiveDate, Utc};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// Alles wat bepaalt of een actie op dit moment voor deze koper geldt.
pub struct Ctx<'a> {
    pub date: NaiveDate,
    pub store: &'a Store,
    pub cards: &'a BTreeSet<String>,
    pub profiles: &'a [Uuid],
}

/// F043/F044/F050
pub fn applies(o: &Offer, c: &Ctx) -> bool {
    o.confirmed
        && o.chain == c.store.chain
        && o.store_id.is_none_or(|s| s == c.store.id)
        && c.date >= o.valid_from
        && c.date <= o.valid_to
        && (!o.needs_card || c.cards.contains(&o.chain))
        && o.private_to.is_none_or(|p| c.profiles.contains(&p))
}

/// Korting op een verzameling eenheidsprijzen. Elke eenheid telt in hooguit één actiegroep.
pub fn discount(kind: &OfferKind, max_items: Option<i64>, units: &[Cents]) -> Cents {
    let mut u = units.to_vec();
    u.sort_unstable_by(|a, b| b.cmp(a));
    if let Some(m) = max_items {
        u.truncate(m.max(0) as usize);
    }
    match kind {
        OfferKind::UnitPrice { cents } => u.iter().map(|p| (p - cents).max(0)).sum(),
        OfferKind::PercentOff { pct } => u.iter().map(|p| p * (*pct).clamp(0, 100) / 100).sum(),
        OfferKind::NForPrice { n, cents } if *n > 0 => {
            u.chunks_exact(*n as usize).map(|g| (g.iter().sum::<i64>() - cents).max(0)).sum()
        }
        OfferKind::BuyNPayM { n, m } if *n > *m && *m >= 0 => {
            u.chunks_exact(*n as usize).map(|g| g[*m as usize..].iter().sum::<i64>()).sum()
        }
        OfferKind::SecondHalf => u.chunks_exact(2).map(|g| g[1] / 2).sum(),
        _ => 0,
    }
}

pub fn describe(k: &OfferKind) -> String {
    match k {
        OfferKind::UnitPrice { cents } => format!("voor {}", fmt_eur(*cents)),
        OfferKind::PercentOff { pct } => format!("{pct}% korting"),
        OfferKind::NForPrice { n, cents } => format!("{n} voor {}", fmt_eur(*cents)),
        OfferKind::BuyNPayM { n, m } => format!("{m}+{} gratis", n - m),
        OfferKind::SecondHalf => "2e halve prijs".into(),
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Priced {
    pub goods: Cents,
    pub discount: Cents,
    pub deposit: Cents,
    /// product -> (korting, omschrijving)
    pub per_product: BTreeMap<Uuid, (Cents, String)>,
}
impl Priced {
    pub fn total(&self) -> Cents {
        self.goods - self.discount + self.deposit
    }
}

/// Een actieprijs zonder bekende gewone prijs is al de korting; alleen een nog lagere vaste prijs mag eroverheen.
fn fits(o: &Offer, p: &Product) -> bool {
    o.product_ids.contains(&p.id) && (matches!(o.kind, OfferKind::UnitPrice { .. }) || p.price_source != crate::prijsprofeet::DEAL_PRICE)
}

/// Prijst een mand. Acties stapelen nooit: de voordeligste actie claimt eerst haar artikelen.
pub fn price_basket(items: &[(&Product, i64)], offers: &[Offer], c: &Ctx) -> Priced {
    let mut out = Priced::default();
    let mut left: Vec<(&Product, i64, Cents)> = vec![];
    for (p, n) in items {
        let u = p.price_cents.unwrap_or(0);
        out.goods += u * n;
        out.deposit += p.deposit_cents * n;
        left.push((p, *n, u));
    }
    let mut open: Vec<&Offer> = offers.iter().filter(|o| applies(o, c) && left.iter().any(|l| fits(o, l.0))).collect();
    loop {
        let best = open
            .iter()
            .enumerate()
            .map(|(i, o)| {
                let units: Vec<Cents> =
                    left.iter().filter(|l| fits(o, l.0)).flat_map(|l| std::iter::repeat_n(l.2, l.1 as usize)).collect();
                (discount(&o.kind, o.max_items, &units), i)
            })
            .max_by_key(|x| (x.0, std::cmp::Reverse(x.1)));
        let Some((d, i)) = best else { break };
        if d <= 0 {
            break;
        }
        let o = open.remove(i);
        out.discount += d;
        let mine: Vec<usize> = (0..left.len()).filter(|&k| left[k].1 > 0 && fits(o, left[k].0)).collect();
        let value: Cents = mine.iter().map(|&k| left[k].1 * left[k].2).sum();
        let mut rest = d;
        for (j, &k) in mine.iter().enumerate() {
            let part = if j + 1 == mine.len() { rest } else { d * left[k].1 * left[k].2 / value.max(1) };
            rest -= part;
            let limit = o.max_items.map(|m| format!(", max. {m}")).unwrap_or_default();
            let card = if o.needs_card { ", klantenkaart" } else { "" };
            out.per_product.insert(left[k].0.id, (part, format!("{}{limit}{card}", describe(&o.kind))));
            left[k].1 = 0;
        }
    }
    out
}

/// Controle van een maximumprijs op de werkelijk te betalen regel. F023/F103.
pub fn within_max(m: &MaxPrice, line_cents: Cents, count: i64, size: Milli, unit: Unit) -> bool {
    // line/(count*size) <= cents/per, uitgeschreven zonder afronding
    let (lhs, rhs) = match (m.per, unit) {
        (PerUnit::Piece, _) => (line_cents, m.cents * count),
        (PerUnit::Kg, Unit::G) | (PerUnit::Liter, Unit::Ml) => (line_cents * 1_000_000, m.cents * count * size),
        _ => return false, // niet te vergelijken: weigeren in plaats van gokken
    };
    if m.strict { lhs < rhs } else { lhs <= rhs }
}

/// Mediaan prijs per 1000 basiseenheden (kg, l, of duizend stuks) over 28 dagen. F052
pub fn median_regular(history: &[(DateTime<Utc>, Cents, bool)], now: DateTime<Utc>) -> Option<Cents> {
    let mut v: Vec<Cents> =
        history.iter().filter(|(t, _, regular)| *regular && *t <= now && (now - *t).num_days() <= 28).map(|x| x.1).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_unstable();
    let n = v.len();
    Some(if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2 })
}
