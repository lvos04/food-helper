use super::catalog::{scale, to_base};
use super::pricing::{self, price_basket, within_max, Ctx};
use super::schedule;
use super::types::*;
use chrono::{DateTime, Datelike, Days, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use uuid::Uuid;

const BEAM: usize = 10;

#[derive(Clone, Default)]
pub struct World {
    pub now: DateTime<Utc>,
    pub settings: Settings,
    pub eaters: Vec<Eater>,
    pub ings: BTreeMap<String, Ingredient>,
    pub recipes: Vec<Recipe>,
    pub stores: Vec<Store>,
    pub products: Vec<Product>,
    pub offers: Vec<Offer>,
    pub favs: Vec<Favourite>,
    pub lots: Vec<Lot>,
    pub extras: Vec<ExtraNeed>,
    pub ratings: Vec<(Uuid, String, Rating)>,
    pub last_cooked: BTreeMap<String, NaiveDate>,
    pub overrides: BTreeMap<NaiveDate, DayTemplate>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct Share {
    pub eater: Option<Uuid>,
    pub name: String,
    pub pct: u32,
    pub variant: Option<String>,
    pub time: Option<String>,
    pub start_cooking: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct Dinner {
    pub date: NaiveDate,
    pub recipe_id: String,
    pub name: String,
    pub minutes: u32,
    pub shares: Vec<Share>,
    pub lunchbox: u32,
    pub freeze: u32,
    pub locked: bool,
    /// Komt uit de vriezer of een gereserveerd bakje, dus zonder koopregel
    pub from_stock: bool,
    pub cost_cents: Cents,
    pub cost_per_portion: Cents,
}

impl Dinner {
    pub fn pct(&self) -> u32 {
        self.shares.iter().map(|s| s.pct).sum::<u32>() + (self.lunchbox + self.freeze) * 100
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct Use {
    pub label: String,
    pub date: Option<NaiveDate>,
    pub qty: Milli,
    /// recept, favoriet, extra
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct Line {
    pub key: String,
    pub group: String,
    pub product_id: Option<Uuid>,
    pub name: String,
    pub department: String,
    pub category: String,
    pub count: i64,
    pub size: Milli,
    pub unit: Unit,
    pub unit_cents: Cents,
    pub goods_cents: Cents,
    pub discount_cents: Cents,
    pub deposit_cents: Cents,
    pub offer: Option<String>,
    pub needed: Milli,
    pub from_stock: Milli,
    pub uses: Vec<Use>,
    /// ok, ontbreekt, geschat, verouderd
    pub quality: String,
    pub price_at: Option<DateTime<Utc>>,
    pub price_source: String,
    pub replaces: Option<String>,
    pub required: bool,
    pub from_stock_pot: bool,
}

impl Line {
    pub fn total(&self) -> Cents {
        self.goods_cents - self.discount_cents + self.deposit_cents
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct StorePlan {
    pub store_id: Uuid,
    pub chain: String,
    pub store_name: String,
    pub shop_date: NaiveDate,
    pub dinners: Vec<Dinner>,
    pub lines: Vec<Line>,
    pub goods_cents: Cents,
    pub discount_cents: Cents,
    pub deposit_cents: Cents,
    pub checkout_cents: Cents,
    pub travel_cents: Cents,
    pub fixed_cents: Cents,
    pub stock_pot_cents: Cents,
    pub categories: BTreeMap<String, Cents>,
    pub priced_lines: usize,
    pub total_lines: usize,
    pub missing: Vec<String>,
    pub stale: Vec<String>,
    pub estimated: Vec<String>,
    pub open: bool,
    /// Volledig, actueel, niet geschat en open: alleen dan telt de mand mee in het advies
    pub comparable: bool,
    pub notes: Vec<String>,
    pub oldest_price: Option<DateTime<Utc>>,
    pub shortage: Option<Shortage>,
}

impl StorePlan {
    pub fn all_in(&self) -> Cents {
        self.checkout_cents + self.travel_cents
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Shortage {
    pub cents: Cents,
    pub solution: Option<String>,
    pub new_total: Option<Cents>,
    pub swap: Option<(NaiveDate, String)>,
    pub drop_favourite: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Advice {
    pub winner: Option<Uuid>,
    pub reason: String,
    pub plans: Vec<StorePlan>,
    pub second_stop: Option<String>,
}

// ---------- Harde regels ----------

pub fn diet_ok(ing: &Ingredient, e: &Eater) -> bool {
    if e.excluded.contains(&ing.slug) || ing.allergens.iter().any(|a| e.allergies.contains(a)) {
        return false;
    }
    e.diets.iter().all(|d| match d.as_str() {
        "veganistisch" => ing.protein == Protein::Vegan,
        "vegetarisch" => matches!(ing.protein, Protein::Vegan | Protein::Vegetarian),
        // Halal-slacht is niet uit onze gegevens te bewijzen; dan alleen vis en vegetarisch.
        "pescotarisch" | "halal" => ing.protein != Protein::Meat,
        _ => false, // onbekende harde regel: niet gokken
    })
}

/// F033: onbekend blokkeert zodra een relevant allergeen meespeelt.
pub fn product_safe(allergens: &Option<Vec<String>>, relevant: &BTreeSet<String>) -> bool {
    relevant.is_empty() || allergens.as_ref().is_some_and(|a| a.iter().all(|x| !relevant.contains(x)))
}

impl World {
    pub fn ing(&self, group: &str) -> Ingredient {
        self.ings.get(group).cloned().unwrap_or_else(|| {
            let p = self.products.iter().find(|p| p.group == group);
            Ingredient {
                slug: group.into(),
                name: p.map(|p| p.name.clone()).unwrap_or_else(|| group.into()),
                unit: p.map(|p| p.unit).unwrap_or(Unit::Piece),
                category: p.map(|p| p.category.clone()).unwrap_or_else(|| "overig".into()),
                department: p.map(|p| p.department.clone()).unwrap_or_else(|| "Overig".into()),
                // Geen kennis over dierlijke herkomst: voor een dieet de strengste aanname.
                protein: Protein::Meat,
                ..Default::default()
            }
        })
    }
    pub fn recipe(&self, id: &str) -> Option<&Recipe> {
        self.recipes.iter().find(|r| r.id == id)
    }
    pub fn eater(&self, id: Uuid) -> Option<&Eater> {
        self.eaters.iter().find(|e| e.id == id)
    }
    fn all_allergies(&self) -> BTreeSet<String> {
        self.eaters.iter().flat_map(|e| e.allergies.clone()).collect()
    }

    /// Geeft de variant voor deze eter, of een reden waarom het recept niet mag.
    pub fn fits(&self, r: &Recipe, e: &Eater) -> Result<Option<String>, String> {
        let check = |a: &Amount| -> Result<(), String> {
            let i = self.ing(&a.slug);
            if !diet_ok(&i, e) {
                return Err(format!("{} past niet bij de harde regels van {}", i.name, e.name));
            }
            if let Some(d) = e.dislikes.iter().find(|d| d.slug == a.slug) {
                let raw = r.raw.contains(&a.slug);
                if d.form.as_deref().is_none_or(|f| f != "rauw" || raw) {
                    return Err(format!("{} lust geen {}", e.name, i.name.to_lowercase()));
                }
            }
            Ok(())
        };
        if self.ratings.iter().any(|(who, id, v)| *who == e.id && *id == r.id && *v == Rating::NooitMeer) {
            return Err(format!("{} wil dit nooit meer", e.name));
        }
        if e.max_spice.is_some_and(|m| r.spice > m) {
            return Err(format!("te pittig voor {}", e.name));
        }
        r.ingredients.iter().try_for_each(check)?;
        if r.variants.is_empty() {
            return Ok(None);
        }
        r.variants
            .iter()
            .find(|v| v.ingredients.iter().try_for_each(check).is_ok())
            .map(|v| Some(v.id.clone()))
            .ok_or_else(|| format!("geen variant past bij {}", e.name))
    }

    /// Variant die binnen de harde regels van deze eter past, los van smaak. Err: geen enkele.
    pub fn hard_variant(&self, r: &Recipe, e: &Eater) -> Result<Option<String>, ()> {
        let ok = |l: &[Amount]| l.iter().all(|a| diet_ok(&self.ing(&a.slug), e));
        if !ok(&r.ingredients) {
            return Err(());
        }
        if r.variants.is_empty() {
            return Ok(None);
        }
        r.variants.iter().find(|v| ok(&v.ingredients)).map(|v| Some(v.id.clone())).ok_or(())
    }
    /// Past dit geplande gerecht nog bij de harde regels van iedereen die mee-eet?
    pub fn safe(&self, d: &Dinner) -> bool {
        let Some(r) = self.recipe(&d.recipe_id) else { return false };
        d.shares.iter().filter_map(|s| Some((s, self.eater(s.eater?)?))).all(|(s, e)| {
            let own = r.variants.iter().filter(|v| s.variant.as_ref() == Some(&v.id)).flat_map(|v| &v.ingredients);
            (r.variants.is_empty() || s.variant.is_some()) && r.ingredients.iter().chain(own).all(|a| diet_ok(&self.ing(&a.slug), e))
        })
    }
    /// Als `safe`, maar ook voor wie er op die dag nu mee-eet volgens het schema.
    pub fn safe_now(&self, d: &Dinner) -> bool {
        self.safe(d) && self.recipe(&d.recipe_id).is_some_and(|r| self.all_may(r, d.date).is_ok())
    }
    /// Mag iedereen die op deze dag mee-eet dit recept? Err: de eter bij wie het niet past.
    pub fn all_may(&self, r: &Recipe, date: NaiveDate) -> Result<(), String> {
        match self.day_eaters(&schedule::day(&self.settings, &self.overrides, date)).into_iter().find(|e| self.hard_variant(r, e).is_err()) {
            Some(e) => Err(e.name.clone()),
            None => Ok(()),
        }
    }
    /// Past het product van deze regel nog bij de allergieën van wie het eet?
    pub fn line_ok(&self, l: &Line) -> bool {
        let Some(p) = l.product_id.and_then(|id| self.products.iter().find(|p| p.id == id)) else { return true };
        // Een eigen snack hoeft alleen bij de eter zelf te passen.
        let own: Option<Vec<Uuid>> = l.uses.iter().map(|u| (u.kind == "favoriet").then(|| self.favs.iter().find(|f| f.name == u.label && f.group == l.group)?.eater).flatten()).collect();
        let relevant: BTreeSet<String> = match own {
            Some(ids) if !ids.is_empty() => self.eaters.iter().filter(|e| ids.contains(&e.id)).flat_map(|e| e.allergies.clone()).collect(),
            _ => self.all_allergies(),
        };
        product_safe(&p.allergens, &relevant)
    }

    /// Een gepland gerecht dat mag blijven staan, zo nodig met andere variant of eters. None: niet meer veilig.
    pub fn refreshed(&self, d: &Dinner) -> Option<Dinner> {
        let r = self.recipe(&d.recipe_id)?;
        let t = schedule::day(&self.settings, &self.overrides, d.date);
        let now: BTreeSet<Uuid> = self.day_eaters(&t).iter().map(|e| e.id).collect();
        let old: BTreeSet<Uuid> = d.shares.iter().filter_map(|s| s.eater).collect();
        if self.safe(d) && (now == old || now.is_empty()) {
            return Some(d.clone());
        }
        if !self.day_eaters(&t).iter().all(|e| self.hard_variant(r, e).is_ok()) {
            return None;
        }
        Some(Dinner { locked: d.locked, from_stock: d.from_stock, ..self.dinner(d.date, &t, r) })
    }

    pub fn candidates(&self, date: NaiveDate, d: &DayTemplate) -> Vec<&Recipe> {
        let limit = schedule::max_minutes(&self.settings, d);
        let eaters = self.day_eaters(d);
        self.recipes
            .iter()
            .filter(|r| r.kind == "dinner")
            .filter(|r| limit.is_none_or(|m| r.total_minutes() <= m))
            .filter(|r| !r.tools.iter().any(|t| self.settings.missing_tools.contains(t)))
            .filter(|r| eaters.iter().all(|e| self.fits(r, e).is_ok()))
            .filter(|_| date.year() > 2000)
            .collect()
    }

    pub fn day_eaters(&self, d: &DayTemplate) -> Vec<&Eater> {
        self.eaters.iter().filter(|e| d.eaters.as_ref().is_none_or(|l| l.contains(&e.id))).collect()
    }

    pub fn dinner(&self, date: NaiveDate, d: &DayTemplate, r: &Recipe) -> Dinner {
        let t = |e: Uuid| d.times.get(&e).cloned().unwrap_or_else(|| self.settings.dinner_time.clone());
        let mut shares: Vec<Share> = self
            .day_eaters(d)
            .iter()
            .map(|e| Share {
                eater: Some(e.id),
                name: e.name.clone(),
                pct: e.portion_pct,
                variant: self.fits(r, e).ok().flatten().or_else(|| self.hard_variant(r, e).ok().flatten()),
                start_cooking: start_time(&t(e.id), r.total_minutes()),
                time: Some(t(e.id)),
            })
            .collect();
        for (i, g) in d.guests.iter().enumerate() {
            shares.push(Share {
                name: format!("Gast {}", i + 1),
                pct: *g,
                variant: r.variants.first().map(|v| v.id.clone()),
                ..Default::default()
            });
        }
        Dinner {
            date,
            recipe_id: r.id.clone(),
            name: r.name.clone(),
            minutes: r.total_minutes(),
            shares,
            lunchbox: d.lunchbox,
            freeze: d.freeze,
            ..Default::default()
        }
    }

    pub fn dinner_amounts(&self, d: &Dinner) -> Vec<Amount> {
        let Some(r) = self.recipe(&d.recipe_id) else { return vec![] };
        let mut out = scale(&r.ingredients, r.servings, d.pct());
        for (i, v) in r.variants.iter().enumerate() {
            let mut pct: u32 = d.shares.iter().filter(|s| s.variant.as_ref() == Some(&v.id)).map(|s| s.pct).sum();
            if i == 0 {
                pct += (d.lunchbox + d.freeze) * 100;
            }
            if pct > 0 {
                out.extend(scale(&v.ingredients, r.servings, pct));
            }
        }
        out
    }
}

/// Starttijd = etenstijd min totale bereidingstijd.
pub fn start_time(eat: &str, minutes: u32) -> Option<String> {
    let t = chrono::NaiveTime::parse_from_str(eat, "%H:%M").ok()?;
    Some((t - chrono::Duration::minutes(minutes as i64)).format("%H:%M").to_string())
}

// ---------- Behoefte ----------

#[derive(Debug, Clone, Default)]
struct Need {
    qty: Milli,
    packs: i64,
    uses: Vec<Use>,
    allowed: Option<Vec<Uuid>>,
    max_packs: Option<i64>,
    max_price: Option<MaxPrice>,
    offer_only: bool,
    single: bool,
    required: bool,
    from_stock: Milli,
    replaces: Option<String>,
    relevant: BTreeSet<String>,
    rotate_after: Option<Uuid>,
}

pub fn variant_ok(f: &Favourite, p: &Product) -> bool {
    p.group == f.group
        && (f.variants.is_empty()
            || f.variants.iter().any(|v| {
                let eq = |a: &Option<String>, b: &str| a.as_ref().is_none_or(|x| x.trim().is_empty() || x.trim().eq_ignore_ascii_case(b.trim()));
                eq(&v.brand, &p.brand) && eq(&v.flavour, &p.flavour) && v.size.is_none_or(|s| s == p.size) && v.product_id.is_none_or(|i| i == p.id)
            }))
}

struct Search<'a> {
    w: &'a World,
    store: &'a Store,
    date: NaiveDate,
    profiles: Vec<Uuid>,
    /// Alleen acties die hier en nu gelden; honderden andere hoeven niet telkens mee.
    offers: Vec<Offer>,
    cache: RefCell<HashMap<String, Option<Vec<(usize, i64)>>>>,
}

impl<'a> Search<'a> {
    fn new(w: &'a World, store: &'a Store, date: NaiveDate) -> Self {
        let profiles: Vec<Uuid> = w.eaters.iter().map(|e| e.id).collect();
        let c = Ctx { date, store, cards: &w.settings.cards, profiles: &profiles };
        let offers = w.offers.iter().filter(|o| pricing::applies(o, &c)).cloned().collect();
        Search { w, store, date, offers, profiles, cache: Default::default() }
    }
    fn ctx(&self) -> Ctx<'_> {
        Ctx { date: self.date, store: self.store, cards: &self.w.settings.cards, profiles: &self.profiles }
    }
    fn stale(&self, p: &Product) -> bool {
        p.price_at.is_none_or(|t| (self.w.now - t).num_days() > self.w.settings.max_price_age_days)
            || p.valid_until.is_some_and(|d| d < self.date)
            || p.valid_from.is_some_and(|d| d > self.date)
    }

    fn products(&self, group: &str, n: &Need) -> Vec<(usize, Milli)> {
        let ing = self.w.ing(group);
        let mut v: Vec<(usize, Milli)> = self
            .w
            .products
            .iter()
            .enumerate()
            .filter(|(_, p)| p.chain == self.store.chain && p.group == group && !p.unavailable && p.price_cents.is_some())
            .filter(|(_, p)| n.allowed.as_ref().is_none_or(|a| a.contains(&p.id)))
            .filter(|(_, p)| product_safe(&p.allergens, &n.relevant))
            .filter_map(|(i, p)| to_base(p.size, p.unit, &ing).filter(|s| *s > 0).map(|s| (i, s)))
            .collect();
        // Een verse prijs gaat voor: een oude lage prijs mag geen winkel goedkoper laten lijken.
        let fresh = |i: usize| !self.w.products[i].estimated && !self.stale(&self.w.products[i]);
        if v.iter().any(|x| fresh(x.0)) {
            v.retain(|x| fresh(x.0));
        }
        // Vaste volgorde: laagste prijs per eenheid, dan naam.
        v.sort_by_key(|(i, s)| {
            let p = &self.w.products[*i];
            (p.price_cents.unwrap_or(0) * 1_000_000 / s, p.name.clone(), p.id)
        });
        v
    }

    fn cost(&self, sel: &[(usize, i64)]) -> pricing::Priced {
        let items: Vec<(&Product, i64)> = sel.iter().map(|(i, n)| (&self.w.products[*i], *n)).collect();
        price_basket(&items, &self.offers, &self.ctx())
    }

    /// Goedkoopste combinatie van hele verpakkingen (hooguit twee soorten per behoefte).
    fn pack(&self, group: &str, n: &Need) -> Option<Vec<(usize, i64)>> {
        let key = format!(
            "{group}|{}|{}|{:?}|{:?}|{:?}|{}|{}|{:?}|{:?}",
            n.qty, n.packs, n.allowed, n.max_packs, n.max_price, n.offer_only, n.single, n.relevant, n.rotate_after
        );
        if let Some(r) = self.cache.borrow().get(&key) {
            return r.clone();
        }
        let r = self.pack_uncached(group, n);
        self.cache.borrow_mut().insert(key, r.clone());
        r
    }

    fn pack_uncached(&self, group: &str, n: &Need) -> Option<Vec<(usize, i64)>> {
        let ps = self.products(group, n);
        // (kosten, vorige keuze, verspilling, soorten, volgorde)
        type Score = (Cents, u8, Milli, usize, usize);
        let mut best: Option<(Score, Vec<(usize, i64)>)> = None;
        let mut consider = |sel: Vec<(usize, i64)>, have: Milli, need: Milli, order: usize| {
            let total: i64 = sel.iter().map(|x| x.1).sum();
            if n.max_packs.is_some_and(|m| total > m) || total == 0 {
                return;
            }
            let c = self.cost(&sel);
            if n.offer_only && c.discount == 0 {
                return;
            }
            if let Some(m) = &n.max_price {
                let p = &self.w.products[sel[0].0];
                if sel.len() != 1 || !within_max(m, c.goods - c.discount, total, p.size, p.unit) {
                    return;
                }
            }
            // F028: bij gelijke prijs krijgt een andere favoriet dan de vorige voorrang.
            let again = u8::from(n.rotate_after.is_some_and(|last| sel.iter().any(|s| self.w.products[s.0].id == last)));
            let score: Score = (c.total(), again, have - need, sel.len(), order);
            if best.as_ref().is_none_or(|b| score < b.0) {
                best = Some((score, sel));
            }
        };
        for (o, &(i, s)) in ps.iter().enumerate() {
            let need = n.qty + n.packs * s;
            let base = (need + s - 1) / s;
            // Extra stuks proberen, want een actie kan meer goedkoper of gratis maken.
            for extra in 0..=2 {
                consider(vec![(i, base + extra)], (base + extra) * s, need, o);
            }
        }
        if !n.single && n.packs == 0 {
            let few: Vec<_> = ps.iter().take(7).collect();
            for (a, &&(i, si)) in few.iter().enumerate() {
                for &&(j, sj) in few.iter().skip(a + 1) {
                    let max_i = (n.qty + si - 1) / si;
                    for ci in 1..=max_i.min(20) {
                        let rest = n.qty - ci * si;
                        if rest <= 0 {
                            break;
                        }
                        let cj = (rest + sj - 1) / sj;
                        consider(vec![(i, ci), (j, cj)], ci * si + cj * sj, n.qty, 100 + a);
                    }
                }
            }
        }
        best.map(|b| b.1)
    }

    /// Bij 1+1 gratis mag het gratis exemplaar mee zolang de voorraadgrens dat toelaat.
    fn with_free(&self, sel: Vec<(usize, i64)>, n: &Need) -> Vec<(usize, i64)> {
        if n.packs == 0 || sel.len() != 1 {
            return sel;
        }
        let more = vec![(sel[0].0, sel[0].1 + 1)];
        if n.max_packs.is_none_or(|m| more[0].1 <= m) && self.cost(&more).total() <= self.cost(&sel).total() {
            return more;
        }
        sel
    }

    fn has(&self, group: &str, relevant: &BTreeSet<String>) -> bool {
        !self.products(group, &Need { relevant: relevant.clone(), ..Default::default() }).is_empty()
    }

    fn evaluate(&self, dinners: &[Dinner]) -> StorePlan {
        let w = self.w;
        let all = w.all_allergies();
        let mut stock: Vec<Lot> = w.lots.iter().filter(|l| l.certain && l.qty > 0).cloned().collect();
        stock.sort_by_key(|l| (l.expires.unwrap_or(NaiveDate::MAX), !l.opened, l.id));
        let mut free: BTreeMap<String, Need> = BTreeMap::new();
        let mut fixed: Vec<(String, Need)> = vec![];
        let mut notes = vec![];

        // Recepten, op datum zodat de vroegst houdbare partij eerst gaat. F067
        let mut wants: Vec<(String, Milli, Option<NaiveDate>, String, Option<String>)> = vec![];
        for d in dinners.iter().filter(|d| !d.from_stock) {
            for a in w.dinner_amounts(d) {
                let (slug, replaces) = self.resolve(&a.slug, d, &stock, a.qty);
                wants.push((slug, a.qty, Some(d.date), d.name.clone(), replaces));
            }
        }
        for (r, pct, date) in self.other_meals() {
            for a in scale(&r.ingredients, r.servings, pct) {
                wants.push((a.slug, a.qty, Some(date), r.name.clone(), None));
            }
        }
        for (group, qty, date, label, replaces) in wants {
            let n = free.entry(group.clone()).or_insert_with(|| Need { relevant: all.clone(), required: true, ..Default::default() });
            let mut left = qty;
            for l in stock.iter_mut().filter(|l| l.group == group && l.qty > 0) {
                if date.zip(l.expires).is_some_and(|(d, e)| e < d) || !product_safe(&l.allergens, &all) {
                    continue;
                }
                let ing = w.ing(&group);
                let Some(have) = to_base(l.qty, l.unit, &ing) else { continue };
                let take = have.min(left);
                l.qty -= if l.unit == ing.unit { take } else { (l.qty * take + have - 1) / have };
                left -= take;
                n.from_stock += take;
                if left == 0 {
                    break;
                }
            }
            n.qty += left;
            if replaces.is_some() {
                n.replaces = replaces;
            }
            n.uses.push(Use { label, date, qty, kind: "recept".into() });
        }
        for e in &w.extras {
            let ing = w.ing(&e.group);
            let n = free.entry(e.group.clone()).or_insert_with(|| Need { relevant: all.clone(), required: true, ..Default::default() });
            n.qty += e.qty;
            n.packs += e.packs;
            n.uses.push(Use { label: if e.name.is_empty() { ing.name } else { e.name.clone() }, qty: e.qty, kind: "extra".into(), date: None });
        }
        for (group, n) in self.favourites(&stock, &mut notes) {
            let combined = fixed.iter_mut().find(|(g, x)| *g == group && x.allowed == n.allowed && x.relevant == n.relevant && x.max_price == n.max_price && !x.offer_only && !n.offer_only);
            if let Some((_, x)) = combined {
                x.qty += n.qty;
                x.packs += n.packs;
                x.required |= n.required;
                x.max_packs = x.max_packs.zip(n.max_packs).map(|(a, b)| a.max(b));
                x.uses.extend(n.uses);
            } else {
                fixed.push((group, n));
            }
        }

        // F027: losse recept- en snackbehoefte samenvoegen vóór het afronden, als dat niet duurder is.
        for (group, f) in fixed.iter_mut() {
            let Some(r) = free.get(group.as_str()).filter(|r| r.qty > 0 || r.packs > 0) else { continue };
            let mut both = f.clone();
            both.qty += r.qty;
            both.packs += r.packs;
            both.relevant.extend(r.relevant.iter().cloned());
            both.max_packs = None;
            let price = |s: &Option<Vec<(usize, i64)>>| s.as_ref().map(|s| self.cost(s).total());
            let (a, b, c) = (price(&self.pack(group, f)), price(&self.pack(group, r)), price(&self.pack(group, &both)));
            if let Some(c) = c {
                if a.zip(b).is_none_or(|(a, b)| c <= a + b) {
                    both.uses.extend(r.uses.clone());
                    both.from_stock += r.from_stock;
                    both.required = true;
                    *f = both;
                    free.remove(group.as_str());
                }
            }
        }

        let mut plan = StorePlan {
            store_id: self.store.id,
            chain: self.store.chain.clone(),
            store_name: self.store.name.clone(),
            shop_date: self.date,
            dinners: dinners.to_vec(),
            open: is_open(self.store, self.date),
            travel_cents: self.store.travel_cents + self.store.parking_cents,
            ..Default::default()
        };
        let mut sel: Vec<(usize, i64)> = vec![];
        let mut origin: Vec<(String, Need)> = vec![];
        let needs = free.into_iter().chain(fixed);
        for (group, n) in needs {
            let ing = w.ing(&group);
            if n.qty == 0 && n.packs == 0 {
                continue;
            }
            match self.pack(&group, &n).map(|s| self.with_free(s, &n)) {
                Some(s) => {
                    for (i, c) in s {
                        if let Some(k) = sel.iter().position(|x| x.0 == i) {
                            sel[k].1 += c;
                            origin[k].1.qty += n.qty;
                            origin[k].1.packs += n.packs;
                            origin[k].1.uses.extend(n.uses.clone());
                            origin[k].1.required |= n.required;
                        } else {
                            sel.push((i, c));
                            origin.push((group.clone(), n.clone()));
                        }
                    }
                }
                None if !n.required => {
                    if !n.offer_only {
                        notes.push(format!("{} overgeslagen: geen toegestaan product binnen je grenzen.", ing.name));
                    }
                }
                None => {
                    plan.missing.push(ing.name.clone());
                    plan.lines.push(Line {
                        key: format!("ontbreekt:{group}"),
                        group,
                        name: ing.name,
                        department: ing.department,
                        category: ing.category,
                        needed: n.qty,
                        unit: ing.unit,
                        uses: n.uses,
                        quality: "ontbreekt".into(),
                        required: true,
                        ..Default::default()
                    });
                }
            }
        }
        self.surprise(&mut sel, &mut origin);
        let pot_from = sel.clone();
        let pot = self.stock_pot(&mut sel);
        let priced = self.cost(&sel);
        for (k, (i, count)) in sel.iter().enumerate() {
            let p = &w.products[*i];
            let (group, n) = &origin[k];
            let ing = w.ing(group);
            let (disc, offer) = priced.per_product.get(&p.id).cloned().map(|(d, o)| (d, Some(o))).unwrap_or((0, None));
            let quality = if p.estimated {
                plan.estimated.push(p.name.clone());
                "geschat"
            } else if self.stale(p) {
                plan.stale.push(p.name.clone());
                "verouderd"
            } else {
                "ok"
            };
            plan.oldest_price = match (plan.oldest_price, p.price_at) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            plan.lines.push(Line {
                key: p.id.to_string(),
                group: group.clone(),
                product_id: Some(p.id),
                name: p.name.clone(),
                department: if p.department.is_empty() { ing.department } else { p.department.clone() },
                category: if p.category.is_empty() { ing.category } else { p.category.clone() },
                count: *count,
                size: p.size,
                unit: p.unit,
                unit_cents: p.price_cents.unwrap_or(0),
                goods_cents: p.price_cents.unwrap_or(0) * count,
                discount_cents: disc,
                deposit_cents: p.deposit_cents * count,
                offer,
                needed: n.qty,
                from_stock: n.from_stock,
                uses: n.uses.clone(),
                quality: quality.into(),
                price_at: p.price_at,
                price_source: p.price_source.clone(),
                replaces: n.replaces.clone(),
                required: n.required,
                from_stock_pot: pot_from.get(k).is_some_and(|x| x.1 != *count),
            });
        }
        plan.stock_pot_cents = pot;
        plan.goods_cents = priced.goods;
        plan.discount_cents = priced.discount;
        plan.deposit_cents = priced.deposit;
        plan.checkout_cents = priced.total();
        for l in &plan.lines {
            *plan.categories.entry(l.category.clone()).or_default() += l.goods_cents - l.discount_cents;
            // Vaste lasten: verplichte regels die niet voor een gerecht zijn. F053
            if l.required && l.uses.iter().all(|u| u.kind != "recept") {
                plan.fixed_cents += l.total();
            }
        }
        if plan.deposit_cents > 0 {
            plan.categories.insert("statiegeld".into(), plan.deposit_cents);
        }
        plan.total_lines = plan.lines.len();
        plan.priced_lines = plan.lines.iter().filter(|l| l.quality != "ontbreekt").count();
        plan.comparable = plan.missing.is_empty() && plan.stale.is_empty() && plan.estimated.is_empty() && plan.open;
        if !plan.open {
            notes.push(format!("{} is dicht op {}.", self.store.name, self.date.format("%d-%m")));
        }
        plan.notes = notes;
        self.portion_costs(&mut plan);
        plan
    }

    /// F047: toegestane vervanger als deze winkel het ingrediënt niet heeft.
    fn resolve(&self, slug: &str, d: &Dinner, stock: &[Lot], qty: Milli) -> (String, Option<String>) {
        let rel = self.w.all_allergies();
        let in_stock = stock.iter().filter(|l| l.group == slug).map(|l| l.qty).sum::<i64>() >= qty;
        if in_stock || self.has(slug, &rel) {
            return (slug.into(), None);
        }
        let eaters: Vec<&Eater> = d.shares.iter().filter_map(|s| s.eater.and_then(|e| self.w.eater(e))).collect();
        let ing = self.w.ing(slug);
        for s in &ing.subs {
            let alt = self.w.ing(s);
            let ok = alt.unit == ing.unit && eaters.iter().all(|e| diet_ok(&alt, e) && !e.dislikes.iter().any(|x| x.slug == *s));
            if ok && self.has(s, &rel) {
                return (s.clone(), Some(ing.name));
            }
        }
        (slug.into(), None)
    }

    /// Ontbijt, lunch, fruit en toetjes. F012, F014
    fn other_meals(&self) -> Vec<(&Recipe, u32, NaiveDate)> {
        let w = self.w;
        let mut out = vec![];
        let pick = |kind: &str, n: usize, eaters: &[&Eater]| -> Option<&Recipe> {
            let ok: Vec<&Recipe> = w.recipes.iter().filter(|r| r.kind == kind && eaters.iter().all(|e| w.fits(r, e).is_ok())).collect();
            (!ok.is_empty()).then(|| ok[n % ok.len()])
        };
        for i in 0..7u64 {
            let date = self.date + Days::new(i);
            if schedule::on_vacation(&w.settings, date) {
                continue;
            }
            let wd = date.weekday().num_days_from_monday() as u8;
            for e in &w.eaters {
                for (kind, days) in [("breakfast", &e.breakfast_days), ("lunch", &e.lunch_days)] {
                    if days.contains(&wd) {
                        out.extend(pick(kind, 0, &[e]).map(|r| (r, e.portion_pct, date)));
                    }
                }
            }
        }
        let eaters: Vec<&Eater> = w.eaters.iter().collect();
        for (kind, n) in [("fruit", w.settings.fruit_moments), ("dessert", w.settings.desserts)] {
            for i in 0..n {
                out.extend(pick(kind, i as usize, &eaters).map(|r| (r, 100, self.date + Days::new((i % 7) as u64))));
            }
        }
        out
    }

    fn favourites(&self, stock: &[Lot], notes: &mut Vec<String>) -> Vec<(String, Need)> {
        let w = self.w;
        let mut seen: Vec<(String, String)> = vec![];
        let mut out = vec![];
        for f in &w.favs {
            if f.skip_until.is_some_and(|d| self.date < d) {
                continue;
            }
            // Al gekocht op deze aankoopdag: een kleine wijziging achteraf zet het niet opnieuw op de lijst.
            if f.last_bought == Some(self.date) {
                continue;
            }
            // F019: dezelfde gedeelde regel telt één keer, eigen porties blijven apart.
            if f.eater.is_none() {
                let id = (f.group.clone(), format!("{:?}", f.variants));
                if seen.contains(&id) {
                    continue;
                }
                seen.push(id);
            }
            let ing = w.ing(&f.group);
            let who: Vec<&Eater> = match f.eater {
                Some(e) => w.eater(e).into_iter().collect(),
                None => w.eaters.iter().collect(),
            };
            if !who.iter().all(|e| diet_ok(&ing, e)) {
                notes.push(format!("{} overgeslagen: past niet bij de harde regels.", f.name));
                continue;
            }
            let allowed: Vec<Uuid> = w.products.iter().filter(|p| variant_ok(f, p)).map(|p| p.id).collect();
            let packs_in_stock: i64 = stock
                .iter()
                .filter(|l| l.group == f.group && l.product_id.is_none_or(|p| allowed.contains(&p)))
                .map(|l| if l.pack_size > 0 { (l.qty + l.pack_size - 1) / l.pack_size } else { i64::from(l.qty > 0) })
                .sum();
            let want = match f.mode {
                FavMode::Always | FavMode::OfferOnly => f.packs,
                FavMode::LowStock => (f.min_stock.max(1) - packs_in_stock).max(0),
                FavMode::Occasional => {
                    let due = f.last_bought.is_none_or(|d| (self.date - d).num_days() >= f.pause_weeks.max(1) * 7);
                    if due { f.packs } else { 0 }
                }
            };
            let room = f.max_stock.map(|m| (m - packs_in_stock).max(0));
            let (packs, qty) = match f.qty {
                Some(q) if want > 0 || f.mode == FavMode::Always => (0, q),
                _ => (room.map_or(want, |r| want.min(r)), 0),
            };
            if (packs == 0 && qty == 0) || room == Some(0) {
                continue;
            }
            out.push((
                f.group.clone(),
                Need {
                    qty,
                    packs,
                    uses: vec![Use { label: f.name.clone(), qty, kind: "favoriet".into(), date: None }],
                    allowed: (!f.variants.is_empty()).then_some(allowed),
                    max_packs: room,
                    max_price: f.max_price.clone(),
                    offer_only: f.mode == FavMode::OfferOnly,
                    single: true,
                    // Zonder actie hoort een aanbiedingsregel niet in de mand; dat is geen ontbrekend artikel.
                    required: f.required && f.mode != FavMode::OfferOnly,
                    relevant: who.iter().flat_map(|e| e.allergies.clone()).collect(),
                    rotate_after: if f.rotate { f.last_product } else { None },
                    ..Default::default()
                },
            ));
        }
        out
    }

    /// F029: nooit boven het aparte bedrag.
    fn surprise(&self, sel: &mut Vec<(usize, i64)>, origin: &mut Vec<(String, Need)>) {
        let max = self.w.settings.surprise_cents;
        if max <= 0 {
            return;
        }
        let rel = self.w.all_allergies();
        let mut c: Vec<usize> = (0..self.w.products.len())
            .filter(|&i| {
                let p = &self.w.products[i];
                p.chain == self.store.chain
                    && p.category == "snacks"
                    && !p.unavailable
                    && p.price_cents.is_some_and(|x| x + p.deposit_cents <= max)
                    && product_safe(&p.allergens, &rel)
                    && self.w.eaters.iter().all(|e| diet_ok(&self.w.ing(&p.group), e))
                    && !sel.iter().any(|s| s.0 == i)
                    && !self.w.favs.iter().any(|f| variant_ok(f, p))
            })
            .collect();
        c.sort_by_key(|&i| self.w.products[i].id);
        if c.is_empty() {
            return;
        }
        let i = c[self.date.iso_week().week() as usize % c.len()];
        sel.push((i, 1));
        origin.push((
            self.w.products[i].group.clone(),
            Need { packs: 1, uses: vec![Use { label: "Verrassing".into(), kind: "extra".into(), ..Default::default() }], ..Default::default() },
        ));
    }

    /// F058: één extra houdbaar pak bij minstens 25% korting, binnen het voorraadpotje.
    fn stock_pot(&self, sel: &mut [(usize, i64)]) -> Cents {
        let budget = self.w.settings.stock_budget_cents;
        let mut spent = 0;
        if budget <= 0 {
            return 0;
        }
        for k in 0..sel.len() {
            let p = &self.w.products[sel[k].0];
            if !["kast", "drinken", "huishouden", "snacks", "verzorging"].contains(&p.category.as_str()) {
                continue;
            }
            let before = self.cost(sel);
            sel[k].1 += 1;
            let after = self.cost(sel);
            let extra = after.total() - before.total();
            let good = (extra - p.deposit_cents) * 4 <= p.price_cents.unwrap_or(0) * 3;
            if good && spent + extra <= budget {
                spent += extra;
            } else {
                sel[k].1 -= 1;
            }
        }
        spent
    }

    /// F055: verbruikte waarde per portie, los van wat je aan de kassa betaalt.
    fn portion_costs(&self, plan: &mut StorePlan) {
        for d in &mut plan.dinners {
            let mut c = 0;
            for l in &plan.lines {
                let ing = self.w.ing(&l.group);
                let Some(bought) = to_base(l.size * l.count, l.unit, &ing) else { continue };
                for u in l.uses.iter().filter(|u| u.date == Some(d.date) && u.label == d.name) {
                    c += used_value(l.goods_cents - l.discount_cents, bought, u.qty);
                }
            }
            d.cost_cents = c;
            let pct = d.pct().max(1) as i64;
            d.cost_per_portion = (c * 100 + pct / 2) / pct;
        }
    }

    fn score(&self, p: &StorePlan, dates: usize) -> (i64, i64, i64, Vec<String>) {
        let w = self.w;
        let mut soft = 0i64;
        let mut taste = 0i64;
        let mut seen = BTreeSet::new();
        let (mut veg, mut fish, mut meat, mut new) = (0u32, 0u32, 0u32, 0u32);
        for d in &p.dinners {
            if !seen.insert(d.recipe_id.clone()) {
                soft += 100_000;
            }
            match w.last_cooked.get(&d.recipe_id) {
                Some(l) if (d.date - *l).num_days() <= 14 && !d.locked => soft += 200,
                None => new += 1,
                _ => {}
            }
            if let Some(r) = w.recipe(&d.recipe_id) {
                match self.protein_of(d) {
                    Protein::Meat => meat += 1,
                    Protein::Fish => fish += 1,
                    _ => veg += 1,
                }
                for e in &w.eaters {
                    if e.cuisines.contains(&r.cuisine) {
                        taste -= 10;
                    }
                    match w.ratings.iter().find(|x| x.0 == e.id && x.1 == r.id).map(|x| x.2) {
                        Some(Rating::Lekker) => soft -= 40,
                        Some(Rating::Prima) => taste -= 1,
                        _ => {}
                    }
                }
            }
        }
        let left = dates as u32;
        for (want, have) in [(w.settings.vegetarian_days, veg), (w.settings.fish_days, fish), (w.settings.meat_days, meat)] {
            if let Some(n) = want {
                soft += 5_000 * n.saturating_sub(have + left) as i64;
            }
        }
        if let Some(m) = w.settings.max_new_recipes {
            soft += 20_000 * new.saturating_sub(m) as i64;
        }
        soft += p.missing.len() as i64 * 50_000;
        // F076: open verpakkingen eerst
        let opened = w.lots.iter().filter(|l| l.opened && l.certain && p.dinners.iter().any(|d| w.dinner_amounts(d).iter().any(|a| a.slug == l.group))).count() as i64;
        soft -= opened * 25;
        let waste: i64 = p
            .lines
            .iter()
            .filter(|l| ["groente", "fruit", "vlees", "vis", "zuivel", "vega"].contains(&l.category.as_str()))
            .map(|l| {
                let used: i64 = l.needed;
                let have = to_base(l.size * l.count, l.unit, &w.ing(&l.group)).unwrap_or(0);
                if have > 0 { l.goods_cents * (have - used).max(0) / have } else { 0 }
            })
            .sum();
        (p.checkout_cents + soft, waste, taste, p.dinners.iter().map(|d| d.recipe_id.clone()).collect())
    }

    fn protein_of(&self, d: &Dinner) -> Protein {
        let mut out = Protein::Vegan;
        for a in self.w.dinner_amounts(d) {
            let p = self.w.ing(&a.slug).protein;
            if p == Protein::Meat || (p == Protein::Fish && out != Protein::Meat && self.w.ing(&a.slug).category == "vis") {
                out = p;
            }
        }
        out
    }

    fn best_week(&self, fixed: &[Dinner]) -> StorePlan {
        let w = self.w;
        let mut open: Vec<(NaiveDate, DayTemplate)> = vec![];
        for i in 0..7u64 {
            let date = self.date + Days::new(i);
            let d = schedule::day(&w.settings, &w.overrides, date);
            if !d.cook || schedule::on_vacation(&w.settings, date) || fixed.iter().any(|f| f.date == date) {
                continue;
            }
            if w.day_eaters(&d).is_empty() && d.guests.is_empty() {
                continue;
            }
            open.push((date, d));
        }
        let mut beam: Vec<Vec<Dinner>> = vec![fixed.to_vec()];
        let mut unsolved = vec![];
        for (k, (date, d)) in open.iter().enumerate() {
            let cand = w.candidates(*date, d);
            if cand.is_empty() {
                unsolved.push(format!("Voor {} past geen enkel recept bij jullie regels en tijd.", nl_date(*date)));
                continue;
            }
            let mut next = vec![];
            for b in &beam {
                for r in &cand {
                    let mut x = b.clone();
                    x.push(w.dinner(*date, d, r));
                    x.sort_by_key(|d| d.date);
                    let p = self.evaluate(&x);
                    next.push((self.score(&p, open.len() - k - 1), x));
                }
            }
            next.sort_by(|a, b| a.0.cmp(&b.0));
            next.truncate(BEAM);
            beam = next.into_iter().map(|x| x.1).collect();
        }
        let mut plan = self.evaluate(beam.first().map(|v| v.as_slice()).unwrap_or(&[]));
        plan.notes.extend(unsolved);
        self.quota_notes(&mut plan);
        plan
    }

    fn quota_notes(&self, p: &mut StorePlan) {
        let s = &self.w.settings;
        let count = |f: fn(Protein) -> bool| p.dinners.iter().filter(|d| f(self.protein_of(d))).count() as u32;
        let veg = count(|x| matches!(x, Protein::Vegan | Protein::Vegetarian));
        let (fish, meat) = (count(|x| x == Protein::Fish), count(|x| x == Protein::Meat));
        let new = p.dinners.iter().filter(|d| !self.w.last_cooked.contains_key(&d.recipe_id)).count() as u32;
        for (want, have, label) in [(s.vegetarian_days, veg, "vegetarische"), (s.fish_days, fish, "vis"), (s.meat_days, meat, "vlees")] {
            if let Some(n) = want.filter(|n| *n > have) {
                p.notes.push(format!("Je vroeg {n} {label} dagen, er passen er {have}. Tekort: {}.", n - have));
            }
        }
        if let Some(m) = s.max_new_recipes.filter(|m| new > *m) {
            p.notes.push(format!("Er staan {new} nieuwe gerechten in deze week, je maximum is {m}."));
        }
    }

    /// F056: vervang eerst een gerecht, laat daarna één optionele extra vallen.
    fn solve_shortage(&self, p: &StorePlan, budget: Cents) -> Shortage {
        let mut s = Shortage { cents: p.checkout_cents - budget, ..Default::default() };
        let mut best: Option<(Cents, NaiveDate, &Recipe, String)> = None;
        for d in p.dinners.iter().filter(|d| !d.locked && !d.from_stock) {
            let t = schedule::day(&self.w.settings, &self.w.overrides, d.date);
            for r in self.w.candidates(d.date, &t) {
                if p.dinners.iter().any(|x| x.recipe_id == r.id) {
                    continue;
                }
                let x: Vec<Dinner> = p.dinners.iter().map(|o| if o.date == d.date { self.w.dinner(d.date, &t, r) } else { o.clone() }).collect();
                let q = self.evaluate(&x);
                if q.missing.is_empty() && q.checkout_cents <= budget && best.as_ref().is_none_or(|b| q.checkout_cents < b.0) {
                    best = Some((q.checkout_cents, d.date, r, d.name.clone()));
                }
            }
        }
        if let Some((total, date, r, old)) = best {
            s.solution = Some(format!("Vervang {old} op {} door {}. Nieuw totaal {}.", nl_date(date), r.name, fmt_eur(total)));
            s.new_total = Some(total);
            s.swap = Some((date, r.id.clone()));
            return s;
        }
        for f in self.w.favs.iter().filter(|f| !f.required) {
            let mut w2 = self.w.clone();
            w2.favs.retain(|x| x.id != f.id);
            let q = Search::new(&w2, self.store, self.date).evaluate(&p.dinners);
            if q.checkout_cents <= budget && s.new_total.is_none_or(|t| q.checkout_cents > t) {
                s.solution = Some(format!("Laat {} deze week weg. Nieuw totaal {}.", f.name, fmt_eur(q.checkout_cents)));
                s.new_total = Some(q.checkout_cents);
                s.drop_favourite = Some(f.id);
            }
        }
        s
    }
}

pub fn used_value(paid: Cents, bought: Milli, used: Milli) -> Cents {
    if bought <= 0 {
        return 0;
    }
    (paid * used.min(bought) + bought / 2) / bought
}

pub fn nl_date(d: NaiveDate) -> String {
    let n = ["maandag", "dinsdag", "woensdag", "donderdag", "vrijdag", "zaterdag", "zondag"];
    format!("{} {}", n[d.weekday().num_days_from_monday() as usize], d.format("%-d-%-m"))
}

pub fn is_open(s: &Store, d: NaiveDate) -> bool {
    s.opening.is_empty() || s.opening.get(d.weekday().num_days_from_monday() as usize).is_some_and(|o| !o.trim().is_empty())
}

// ---------- Publieke ingang ----------

/// Plan voor één winkel. `fixed` blijft exact behouden (datum, recept, porties). F005/F041
pub fn plan_store(w: &World, store: &Store, date: NaiveDate, fixed: &[Dinner]) -> StorePlan {
    let s = Search::new(w, store, date);
    let p = s.best_week(fixed);
    with_shortage(w, &s, p)
}
fn with_shortage(w: &World, s: &Search, mut p: StorePlan) -> StorePlan {
    if let Some(b) = w.settings.budget_cents.filter(|b| p.checkout_cents > *b) {
        p.shortage = Some(s.solve_shortage(&p, b));
    }
    p
}
/// Zelfde menu opnieuw geprijsd, met budgetwaarschuwing.
pub fn reprice_menu(w: &World, store: &Store, date: NaiveDate, dinners: &[Dinner]) -> StorePlan {
    let s = Search::new(w, store, date);
    let p = s.evaluate(dinners);
    with_shortage(w, &s, p)
}

/// Zelfde menu, zelfde behoefte: alleen prijzen. F042
pub fn price_menu(w: &World, store: &Store, date: NaiveDate, dinners: &[Dinner]) -> StorePlan {
    Search::new(w, store, date).evaluate(dinners)
}

pub fn advise(w: &World, date: NaiveDate, fixed: &[Dinner]) -> Advice {
    let plans: Vec<StorePlan> = w.stores.iter().filter(|s| s.active).map(|s| plan_store(w, s, date, fixed)).collect();
    rank(w, plans)
}

/// Alleen volledige, actuele manden mogen winnen.
pub fn rank(w: &World, mut plans: Vec<StorePlan>) -> Advice {
    let over = |p: &StorePlan| p.shortage.is_some();
    plans.sort_by_key(|p| (!p.comparable, p.missing.len(), over(p), p.all_in(), p.store_name.clone()));
    let ok: Vec<&StorePlan> = plans.iter().filter(|p| p.comparable).collect();
    let (winner, reason) = match ok.as_slice() {
        [] => (None, "Nog geen betrouwbaar winkeladvies: geen enkele mand is volledig en actueel. De bedragen zijn een indicatie.".to_string()),
        [one] if plans.len() > 1 => (
            Some(one.store_id),
            format!("{} is de enige winkel met een volledige, actuele mand ({}). Er is dus geen bewezen goedkoopste.", one.store_name, fmt_eur(one.all_in())),
        ),
        [one] => (Some(one.store_id), format!("{} is de enige ingestelde winkel ({}).", one.store_name, fmt_eur(one.all_in()))),
        [a, b, ..] => {
            let diff = b.all_in() - a.all_in();
            let why = if diff == 0 { "even duur als".to_string() } else { format!("{} goedkoper dan", fmt_eur(diff)) };
            (Some(a.store_id), format!("{} is de goedkoopste gevonden optie: {}, {why} {}.", a.store_name, fmt_eur(a.all_in()), b.store_name))
        }
    };
    let second_stop = winner.and_then(|id| second_stop(w, &plans, id));
    Advice { winner, reason, plans, second_stop }
}

/// F049: splitsen loont pas na aftrek van de extra reis.
pub fn second_stop(w: &World, plans: &[StorePlan], winner: Uuid) -> Option<String> {
    let base = plans.iter().find(|p| p.store_id == winner)?;
    let mut best: Option<(Cents, String)> = None;
    for s in w.stores.iter().filter(|s| s.active && s.id != winner && is_open(s, base.shop_date)) {
        let other = price_menu(w, s, base.shop_date, &base.dinners);
        let mut gain = 0;
        for l in base.lines.iter().filter(|l| l.quality == "ok") {
            let same: Vec<&Line> = base.lines.iter().filter(|x| x.group == l.group).collect();
            if same.len() != 1 {
                continue;
            }
            let o: Vec<&Line> = other.lines.iter().filter(|x| x.group == l.group).collect();
            if !o.is_empty() && o.iter().all(|x| x.quality == "ok") {
                gain += (l.total() - o.iter().map(|x| x.total()).sum::<i64>()).max(0);
            }
        }
        let net = gain - s.travel_cents - s.parking_cents;
        if net > 0 && net >= w.settings.second_store_min_cents && best.as_ref().is_none_or(|b| net > b.0) {
            best = Some((net, format!("Een tweede stop bij {} scheelt netto {} na reiskosten.", s.name, fmt_eur(net))));
        }
    }
    best.map(|b| b.1)
}

/// F051: scenario met toeslag; onder het minimum valt het scenario af.
pub fn scenario(checkout: Cents, goods: Cents, d: &Delivery) -> Option<Cents> {
    (goods >= d.minimum_cents).then_some(checkout + d.fee_cents)
}

/// F099: beste andere gerecht voor één dag, de rest blijft gelijk.
pub fn swap_options(w: &World, store: &Store, p: &StorePlan, date: NaiveDate) -> Vec<StorePlan> {
    let s = Search::new(w, store, p.shop_date);
    let t = schedule::day(&w.settings, &w.overrides, date);
    let mut out: Vec<_> = w
        .candidates(date, &t)
        .into_iter()
        .filter(|r| !p.dinners.iter().any(|d| d.recipe_id == r.id))
        .map(|r| {
            let x: Vec<Dinner> = p.dinners.iter().map(|o| if o.date == date { w.dinner(date, &t, r) } else { o.clone() }).collect();
            let q = s.evaluate(&x);
            (s.score(&q, 0), q)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.into_iter().map(|x| x.1).collect()
}

/// F086: toegestane alternatieven voor een uitverkocht product.
pub fn alternatives(w: &World, store: &Store, date: NaiveDate, line: &Line) -> Vec<Line> {
    let rel = w.all_allergies();
    let favs: Vec<&Favourite> = w.favs.iter().filter(|f| f.group == line.group && line.uses.iter().any(|u| u.kind == "favoriet" && u.label == f.name)).collect();
    let mut w2 = w.clone();
    w2.products.retain(|p| Some(p.id) != line.product_id && (favs.is_empty() || favs.iter().all(|f| variant_ok(f, p))));
    let mut groups = vec![line.group.clone()];
    if favs.is_empty() {
        groups.extend(w.ing(&line.group).subs);
    }
    let base = w.ing(&line.group);
    let mut out = vec![];
    for g in groups {
        let ing = w2.ing(&g);
        if ing.unit != base.unit || !w2.eaters.iter().all(|e| diet_ok(&ing, e)) {
            continue;
        }
        let s = Search::new(&w2, store, date);
        let n = Need { qty: line.needed, packs: if line.needed == 0 { line.count } else { 0 }, relevant: rel.clone(), ..Default::default() };
        for (i, size) in s.products(&g, &n).into_iter().take(3) {
            let count = if n.packs > 0 { n.packs } else { (line.needed + size - 1) / size };
            let p = &w2.products[i];
            if let Some(m) = favs.iter().find_map(|f| f.max_price.as_ref()) {
                let c = s.cost(&[(i, count)]);
                if !within_max(m, c.goods - c.discount, count, p.size, p.unit) {
                    continue;
                }
            }
            let c = s.cost(&[(i, count)]);
            out.push(Line {
                key: p.id.to_string(),
                group: g.clone(),
                product_id: Some(p.id),
                name: p.name.clone(),
                department: ing.department.clone(),
                category: ing.category.clone(),
                count,
                size: p.size,
                unit: p.unit,
                unit_cents: p.price_cents.unwrap_or(0),
                goods_cents: c.goods,
                discount_cents: c.discount,
                deposit_cents: c.deposit,
                offer: c.per_product.get(&p.id).map(|x| x.1.clone()),
                needed: line.needed,
                uses: line.uses.clone(),
                quality: "ok".into(),
                price_at: p.price_at,
                price_source: p.price_source.clone(),
                replaces: Some(line.name.clone()),
                required: line.required,
                ..Default::default()
            });
        }
    }
    out.sort_by_key(|l| (l.group != line.group, l.total()));
    out
}

/// F075: gerecht uit bevestigde voorraad, met tekortlijst als het net niet lukt.
pub fn emergency(w: &World, date: NaiveDate) -> Vec<(Recipe, Vec<String>)> {
    let d = schedule::day(&w.settings, &w.overrides, date);
    let rel = w.all_allergies();
    let day = DayTemplate { cook: true, max_minutes: None, busy: false, ..d };
    let mut v: Vec<(Recipe, Vec<String>)> = w
        .candidates(date, &day)
        .into_iter()
        .map(|r| {
            let din = w.dinner(date, &day, r);
            let mut miss = vec![];
            for a in w.dinner_amounts(&din) {
                let ing = w.ing(&a.slug);
                let have: i64 = w
                    .lots
                    .iter()
                    .filter(|l| l.group == a.slug && l.certain && l.expires.is_none_or(|e| e >= date) && product_safe(&l.allergens, &rel))
                    .filter_map(|l| to_base(l.qty, l.unit, &ing))
                    .sum();
                if have < a.qty {
                    miss.push(format!("{} {}", fmt_qty(a.qty - have, ing.unit), ing.name.to_lowercase()));
                }
            }
            (r.clone(), miss)
        })
        .collect();
    v.sort_by_key(|(r, m)| (m.len(), r.total_minutes(), r.id.clone()));
    v
}
