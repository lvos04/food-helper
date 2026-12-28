use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// Geld altijd in hele centen, hoeveelheden in duizendsten van g, ml of stuk.
pub type Cents = i64;
pub type Milli = i64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord, Default)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    #[default]
    G,
    Ml,
    Piece,
}

impl Unit {
    pub fn parse(s: &str) -> Option<Unit> {
        Some(match s.trim().to_lowercase().as_str() {
            "g" | "gr" | "gram" => Unit::G,
            "ml" | "milliliter" => Unit::Ml,
            "piece" | "stuk" | "stuks" | "st" => Unit::Piece,
            _ => return None,
        })
    }
}

pub fn fmt_qty(milli: Milli, unit: Unit) -> String {
    let num = |v: i64| {
        let s = format!("{:.2}", v as f64 / 1000.0);
        s.trim_end_matches('0').trim_end_matches('.').replace('.', ",")
    };
    match unit {
        Unit::G if milli >= 1_000_000 => format!("{} kg", num(milli / 1000)),
        Unit::Ml if milli >= 1_000_000 => format!("{} l", num(milli / 1000)),
        Unit::G => format!("{} g", num(milli)),
        Unit::Ml => format!("{} ml", num(milli)),
        Unit::Piece if milli == 1000 => "1 stuk".into(),
        Unit::Piece => format!("{} stuks", num(milli)),
    }
}

pub fn fmt_eur(c: Cents) -> String {
    format!("{}€{},{:02}", if c < 0 { "-" } else { "" }, c.abs() / 100, c.abs() % 100)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Protein {
    #[default]
    Vegan,
    Vegetarian,
    Fish,
    Meat,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Ingredient {
    pub slug: String,
    pub name: String,
    pub unit: Unit,
    pub g_per_piece: Option<i64>,
    pub category: String,
    pub department: String,
    pub allergens: Vec<String>,
    pub protein: Protein,
    pub kcal_100: Option<i64>,
    pub protein_100: Option<i64>,
    pub subs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Amount {
    pub slug: String,
    pub qty: Milli,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    #[default]
    Prep,
    Cook,
    /// Loopt gelijktijdig met een andere stap en telt niet in de totale tijd.
    Parallel,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Step {
    pub kind: StepKind,
    pub minutes: u32,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Variant {
    pub id: String,
    pub name: String,
    pub ingredients: Vec<Amount>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Recipe {
    pub id: String,
    pub name: String,
    pub cuisine: String,
    pub spice: u8,
    pub servings: u32,
    /// dinner, breakfast, lunch, fruit, dessert
    pub kind: String,
    pub ingredients: Vec<Amount>,
    #[serde(default)]
    pub variants: Vec<Variant>,
    pub steps: Vec<Step>,
    /// Bijvoorbeeld "vooraf:Haal de vis uit de vriezer".
    #[serde(default)]
    pub prep_ahead: Option<String>,
    /// Ingrediënten die rauw blijven (F039)
    #[serde(default)]
    pub raw: Vec<String>,
    /// Benodigde apparaten, bijvoorbeeld "oven"
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub note: Option<String>,
}

impl Recipe {
    pub fn prep_minutes(&self) -> u32 {
        self.steps.iter().filter(|s| s.kind == StepKind::Prep).map(|s| s.minutes).sum()
    }
    pub fn total_minutes(&self) -> u32 {
        self.steps.iter().filter(|s| s.kind != StepKind::Parallel).map(|s| s.minutes).sum()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Dislike {
    pub slug: String,
    /// Leeg = elke vorm. "rauw" geldt alleen voor een recept waarin het ingrediënt rauw blijft.
    #[serde(default)]
    pub form: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Eater {
    pub id: Uuid,
    pub name: String,
    pub portion_pct: u32,
    /// Harde regels
    pub allergies: Vec<String>,
    /// vegetarisch, veganistisch, pescotarisch, halal (geen varken/alcohol)
    pub diets: Vec<String>,
    pub excluded: Vec<String>,
    /// Zachte regels
    pub dislikes: Vec<Dislike>,
    pub cuisines: Vec<String>,
    pub max_spice: Option<u8>,
    /// weekdagen 0=ma
    pub breakfast_days: Vec<u8>,
    pub lunch_days: Vec<u8>,
    pub kcal_goal: Option<i64>,
    pub protein_goal: Option<i64>,
    pub veg_goal_g: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rating {
    Lekker,
    Prima,
    NooitMeer,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Store {
    pub id: Uuid,
    pub chain: String,
    pub name: String,
    pub address: String,
    pub active: bool,
    /// per weekdag (0=ma) "08:00-21:00" of leeg = gesloten; ontbrekende lijst = onbekend
    pub opening: Vec<String>,
    pub travel_minutes: i64,
    pub travel_cents: Cents,
    pub parking_cents: Cents,
    pub delivery: Option<Delivery>,
    pub pickup: Option<Delivery>,
    pub departments: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Delivery {
    pub fee_cents: Cents,
    pub minimum_cents: Cents,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Product {
    pub id: Uuid,
    pub chain: String,
    /// ingrediënt- of artikelgroep, bijvoorbeeld "ui" of "chips"
    pub group: String,
    pub name: String,
    pub brand: String,
    pub flavour: String,
    pub ean: Option<String>,
    pub size: Milli,
    pub unit: Unit,
    pub deposit_cents: Cents,
    /// None = onbekend, Some([]) = gecontroleerd en vrij van allergenen
    pub allergens: Option<Vec<String>>,
    pub department: String,
    pub category: String,
    pub price_cents: Option<Cents>,
    pub price_at: Option<DateTime<Utc>>,
    pub price_source: String,
    pub estimated: bool,
    pub external_id: Option<String>,
    pub unavailable: bool,
    /// Laatste dag waarop de prijs volgens de bron geldt; leeg = niet opgegeven.
    pub valid_until: Option<NaiveDate>,
    pub valid_from: Option<NaiveDate>,
    /// winkel of bezorging; een bezorgprijs is geen kassaprijs.
    pub channel: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OfferKind {
    UnitPrice { cents: Cents },
    PercentOff { pct: i64 },
    NForPrice { n: i64, cents: Cents },
    BuyNPayM { n: i64, m: i64 },
    SecondHalf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Offer {
    pub id: Uuid,
    pub chain: String,
    /// Alleen bij dit filiaal, anders de hele keten.
    #[serde(default)]
    pub store_id: Option<Uuid>,
    pub product_ids: Vec<Uuid>,
    pub kind: OfferKind,
    pub valid_from: NaiveDate,
    pub valid_to: NaiveDate,
    #[serde(default)]
    pub needs_card: bool,
    /// Maximaal aantal artikelen waarop de actie geldt.
    #[serde(default)]
    pub max_items: Option<i64>,
    /// Persoonlijke actie van deze eter.
    #[serde(default)]
    pub private_to: Option<Uuid>,
    #[serde(default = "yes")]
    pub confirmed: bool,
}
fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FavMode {
    #[default]
    Always,
    LowStock,
    OfferOnly,
    Occasional,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct VariantRule {
    pub brand: Option<String>,
    pub flavour: Option<String>,
    pub size: Option<Milli>,
    pub product_id: Option<Uuid>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PerUnit {
    Piece,
    Kg,
    Liter,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MaxPrice {
    pub cents: Cents,
    pub per: PerUnit,
    /// "onder" in plaats van "tot en met"
    #[serde(default)]
    pub strict: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Favourite {
    pub id: Uuid,
    /// None = gedeeld door het huishouden
    pub eater: Option<Uuid>,
    pub name: String,
    pub group: String,
    /// Leeg = elk product in de groep
    pub variants: Vec<VariantRule>,
    pub mode: FavMode,
    /// Verpakkingen per week
    pub packs: i64,
    /// Alternatief: hoeveelheid in de basiseenheid, wordt met recepten samengeteld vóór afronding
    pub qty: Option<Milli>,
    pub min_stock: i64,
    pub max_stock: Option<i64>,
    pub max_price: Option<MaxPrice>,
    pub pause_weeks: i64,
    pub last_bought: Option<NaiveDate>,
    pub skip_until: Option<NaiveDate>,
    pub rotate: bool,
    /// Laatst gekochte product binnen deze regel, voor rouleren
    pub last_product: Option<Uuid>,
    pub required: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Lot {
    pub id: Uuid,
    pub group: String,
    pub name: String,
    pub product_id: Option<Uuid>,
    pub qty: Milli,
    pub unit: Unit,
    pub pack_size: Milli,
    pub location: String,
    pub expires: Option<NaiveDate>,
    pub opened: bool,
    pub certain: bool,
    pub allergens: Option<Vec<String>>,
}

/// Losse behoefte buiten recepten en favorieten (feestlijst, handmatig toegevoegd).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ExtraNeed {
    pub group: String,
    pub name: String,
    pub qty: Milli,
    pub packs: i64,
    pub origin: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub timezone: String,
    pub week_a: Vec<DayTemplate>,
    pub week_b: Option<Vec<DayTemplate>>,
    pub ab_anchor: Option<NaiveDate>,
    /// 0=ma; standaard zaterdag plannen voor zondag
    pub plan_weekday: u8,
    pub shop_weekday: u8,
    pub plan_time: String,
    pub hard_rules_confirmed: bool,
    pub budget_cents: Option<Cents>,
    pub month_budget_cents: Option<Cents>,
    pub stock_budget_cents: Cents,
    pub surprise_cents: Cents,
    /// Voorraadtips tonen vanaf dit percentage onder de normale prijs; 0 = uit.
    pub stock_tip_pct: i64,
    /// Hoogstens zoveel pakken van één houdbaar product in huis.
    pub stock_tip_max_packs: i64,
    pub cards: BTreeSet<String>,
    pub max_price_age_days: i64,
    pub quick_minutes: u32,
    pub vegetarian_days: Option<u32>,
    pub fish_days: Option<u32>,
    pub meat_days: Option<u32>,
    pub max_new_recipes: Option<u32>,
    pub fruit_moments: u32,
    pub desserts: u32,
    pub vacation: Option<Vacation>,
    pub quiet_from: String,
    pub quiet_to: String,
    pub home_chain: Option<String>,
    pub calendar_consent: bool,
    pub ai: AiSettings,
    pub integrations: BTreeMap<String, bool>,
    pub missing_tools: Vec<String>,
    /// automatisch, akkoord of voorstellen
    pub publish_mode: String,
    pub second_store_min_cents: Cents,
    /// Etenstijd als er per dag niets is ingevuld
    pub dinner_time: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AiSettings {
    /// "lokaal", "openai", "claude" of "ai_studio"
    pub provider: String,
    pub second_provider: Option<String>,
    pub second_opinion: bool,
    pub budget_cents: Cents,
    pub enabled_functions: BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Vacation {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub return_list_day: NaiveDate,
    pub items: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DayTemplate {
    pub cook: bool,
    /// None = iedereen
    pub eaters: Option<Vec<Uuid>>,
    /// Porties van gasten in procenten, 50 = halve portie
    pub guests: Vec<u32>,
    pub busy: bool,
    pub max_minutes: Option<u32>,
    pub times: BTreeMap<Uuid, String>,
    /// Extra porties voor lunch de volgende dag
    pub lunchbox: u32,
    /// Extra porties voor de vriezer
    pub freeze: u32,
}

impl Default for DayTemplate {
    fn default() -> Self {
        DayTemplate { cook: true, eaters: None, guests: vec![], busy: false, max_minutes: None, times: BTreeMap::new(), lunchbox: 0, freeze: 0 }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            timezone: "Europe/Amsterdam".into(),
            week_a: (0..7).map(|d| DayTemplate { cook: d < 5, max_minutes: (d < 5).then_some(25), ..Default::default() }).collect(),
            week_b: None,
            ab_anchor: None,
            plan_weekday: 5,
            shop_weekday: 6,
            plan_time: "09:00".into(),
            hard_rules_confirmed: false,
            budget_cents: None,
            month_budget_cents: None,
            stock_budget_cents: 0,
            surprise_cents: 0,
            stock_tip_pct: 30,
            stock_tip_max_packs: 4,
            cards: BTreeSet::new(),
            max_price_age_days: 8,
            quick_minutes: 20,
            vegetarian_days: None,
            fish_days: None,
            meat_days: None,
            max_new_recipes: None,
            fruit_moments: 0,
            desserts: 0,
            vacation: None,
            quiet_from: "22:00".into(),
            quiet_to: "08:00".into(),
            home_chain: None,
            calendar_consent: false,
            ai: AiSettings { provider: "lokaal".into(), ..Default::default() },
            integrations: BTreeMap::new(),
            missing_tools: vec![],
            publish_mode: "automatisch".into(),
            second_store_min_cents: 500,
            dinner_time: "18:00".into(),
        }
    }
}
