//! Lokale tekstlezers. Zij werken zonder AI en zijn de vergelijkingsbasis voor externe modellen.
use super::catalog::parse_size;
use super::types::*;
use chrono::{Datelike, NaiveDate};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::OnceLock;

macro_rules! rx {
    ($s:expr) => {{
        static R: OnceLock<Regex> = OnceLock::new();
        R.get_or_init(|| Regex::new($s).unwrap())
    }};
}

pub type Ings = BTreeMap<String, Ingredient>;

pub fn number(w: &str) -> Option<f64> {
    if let Ok(v) = w.replace(',', ".").parse::<f64>() {
        return Some(v);
    }
    Some(match w {
        "een" | "één" | "eentje" => 1.0,
        "twee" => 2.0,
        "drie" => 3.0,
        "vier" => 4.0,
        "vijf" => 5.0,
        "zes" => 6.0,
        "zeven" => 7.0,
        "acht" => 8.0,
        "negen" => 9.0,
        "tien" => 10.0,
        "elf" => 11.0,
        "twaalf" => 12.0,
        "anderhalve" | "anderhalf" => 1.5,
        "halve" | "half" => 0.5,
        _ => return None,
    })
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase().split(|c: char| !(c.is_alphanumeric() || c == ',' || c == '.' || c == '-')).map(|w| w.trim_matches(['.', ',']).to_string()).filter(|w| !w.is_empty()).collect()
}

fn stem(w: &str) -> String {
    let w = w.replace('ï', "i");
    match w.as_str() {
        "uien" | "uitjes" => return "ui".into(),
        "eieren" | "eitjes" => return "ei".into(),
        "wortels" | "wortelen" => return "wortel".into(),
        "appels" => return "appel".into(),
        "bananen" => return "banaan".into(),
        "tomaten" => return "tomaat".into(),
        "wc-papier" | "wcpapier" => return "toiletpapier".into(),
        "waspoeder" => return "wasmiddel".into(),
        "kattenbrokken" => return "kattenvoer".into(),
        "zalm" => return "zalmfilet".into(),
        "kip" => return "kipfilet".into(),
        "gehakt" => return "rundergehakt".into(),
        "volkorenbrood" | "broden" => return "brood".into(),
        _ => {}
    }
    w
}

/// Vindt de groep waarvan de naam het langst overeenkomt.
pub fn find_group(text: &str, ings: &Ings) -> Option<String> {
    let ws: Vec<String> = words(text).iter().map(|w| stem(w)).collect();
    let joined = ws.join(" ");
    let mut best: Option<(usize, String)> = None;
    for i in ings.values() {
        let mut names = vec![i.name.to_lowercase().replace('ï', "i"), i.slug.replace('-', " ")];
        if let Some(last) = i.name.to_lowercase().split(' ').next_back() {
            names.push(last.replace('ï', "i"));
        }
        for (k, n) in names.iter().enumerate() {
            let n: String = n.split(' ').map(stem).collect::<Vec<_>>().join(" ");
            if n.len() >= 2 && format!(" {joined} ").contains(&format!(" {n} ")) {
                let score = n.len() * 10 - k;
                if best.as_ref().is_none_or(|b| score > b.0) {
                    best = Some((score, i.slug.clone()));
                }
            }
        }
    }
    best.map(|b| b.1)
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct RuleDraft {
    pub group: Option<String>,
    pub name: String,
    pub packs: i64,
    pub mode: FavMode,
    pub flavour: Option<String>,
    pub max_price: Option<MaxPrice>,
    pub max_stock: Option<i64>,
    pub min_stock: Option<i64>,
    pub unclear: Vec<String>,
}

fn money(s: &str) -> Option<Cents> {
    let s = s.to_lowercase();
    if let Some(c) = rx!(r"€\s*(\d+)(?:[.,](\d{1,2}))?|(\d+)(?:[.,](\d{1,2}))?\s*euro").captures(&s) {
        let e: i64 = c.get(1).or(c.get(3))?.as_str().parse().ok()?;
        let d = c.get(2).or(c.get(4)).map_or("00".to_string(), |m| format!("{:0<2}", m.as_str()));
        return Some(e * 100 + d.parse::<i64>().ok()?);
    }
    if let Some(c) = rx!(r"(\d+)\s*cent").captures(&s) {
        return c[1].parse().ok();
    }
    if let Some(c) = rx!(r"\b(\d{1,3})[.,](\d{2})\b").captures(&s) {
        return Some(c[1].parse::<i64>().ok()? * 100 + c[2].parse::<i64>().ok()?);
    }
    let ws = words(&s);
    let i = ws.iter().position(|w| w == "euro")?;
    let e = number(ws.get(i.checked_sub(1)?)?)?;
    let extra = ws.get(i + 1).and_then(|w| match w.as_str() {
        "vijftig" => Some(50),
        "vijfentwintig" => Some(25),
        "vijfenzeventig" => Some(75),
        _ => None,
    });
    Some((e * 100.0).round() as i64 + extra.unwrap_or(0))
}

/// F103. Leon controleert het resultaat altijd voordat het een regel wordt.
pub fn parse_rule(text: &str, ings: &Ings) -> RuleDraft {
    let t = text.to_lowercase();
    let mut r = RuleDraft { packs: 1, group: find_group(&t, ings), ..Default::default() };
    match &r.group {
        Some(g) => r.name = ings[g].name.clone(),
        None => r.unclear.push("Welk product bedoel je?".into()),
    }
    if t.contains("aanbieding") || t.contains("korting") || t.contains("bonus") || rx!(r"\bacties?\b").is_match(&t) {
        r.mode = FavMode::OfferOnly;
    } else if t.contains("bijna op") || t.contains("aanvullen") || t.contains("voorraad hebben") {
        r.mode = FavMode::LowStock;
    } else if t.contains("af en toe") || t.contains("soms") {
        r.mode = FavMode::Occasional;
    }
    for f in ["naturel", "paprika", "zero", "light", "regular"] {
        if t.contains(f) && r.group.as_deref() != Some(f) {
            r.flavour = Some(f.into());
        }
    }
    let has_money = t.contains("euro") || t.contains('€') || t.contains("cent") || rx!(r"\b\d{1,3}[.,]\d{2}\b").is_match(&t);
    if has_money {
        match money(&t) {
            Some(c) if c > 0 => {
                let per = if t.contains("kilo") || t.contains("/kg") || t.contains("per kg") {
                    PerUnit::Kg
                } else if t.contains("per liter") || t.contains("/l") {
                    PerUnit::Liter
                } else {
                    PerUnit::Piece
                };
                let strict = rx!(r"\b(onder|minder dan|goedkoper dan|beneden)\b").is_match(&t);
                if rx!(r"\b(boven|meer dan|minstens|vanaf)\b").is_match(&t) && !strict && !rx!(r"\b(niet|nooit|geen)\b").is_match(&t) {
                    r.unclear.push("Een ondergrens voor de prijs kan niet. Bedoel je een maximum?".into());
                } else {
                    r.max_price = Some(MaxPrice { cents: c, per, strict });
                }
            }
            _ => r.unclear.push("Welk bedrag bedoel je?".into()),
        }
    }
    let ws = words(&t);
    for (i, w) in ws.iter().enumerate() {
        let next = ws.get(i + 1).map(|s| s.as_str()).unwrap_or("");
        // "twee broden per week" en "appels vier per week"
        let weekly = t.contains("per week") && (next == "per" || r.group.is_some() && r.group == find_group(next, ings));
        let is_pack = weekly || matches!(next, "pak" | "pakken" | "zak" | "zakken" | "fles" | "flessen" | "stuks" | "potten" | "pot" | "dozen" | "doos" | "blik" | "blikken");
        if let Some(n) = number(w).filter(|n| is_pack && *n >= 1.0) {
            let before = ws[..i].join(" ");
            if before.ends_with("maximaal") || before.ends_with("hooguit") || before.ends_with("nooit meer dan") {
                r.max_stock = Some(n as i64);
            } else if before.ends_with("minimaal") || before.ends_with("minstens") {
                r.min_stock = Some(n as i64);
                r.mode = FavMode::LowStock;
            } else {
                r.packs = n as i64;
            }
        }
    }
    r
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Spoken {
    pub text: String,
    pub group: Option<String>,
    pub name: String,
    pub packs: i64,
    pub qty: Milli,
    pub unclear: Option<String>,
}

/// F088 en F108
pub fn parse_groceries(text: &str, ings: &Ings) -> Vec<Spoken> {
    rx!(r"(?i)\s*(?:,(?:\s|$)|;|\n|\ben\b|\bplus\b)\s*")
        .split(text)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|part| {
            let ws = words(part);
            // "een kilo", "halve liter", "twee ons" als maat lezen
            let sized: String = ws.iter().enumerate().map(|(i, w)| match (w.as_str(), ws.get(i + 1).map(|n| n.as_str())) {
                (w, Some("kilo" | "kg" | "liter" | "l" | "gram" | "g" | "pond" | "ons")) if number(w).is_some() => {
                    let n = number(w).unwrap() * match ws[i + 1].as_str() { "pond" => 500.0, "ons" => 100.0, "kilo" | "kg" | "liter" | "l" => 1000.0, _ => 1.0 };
                    format!("{n} ")
                }
                ("kilo" | "kg" | "pond" | "ons" | "gram" | "g", _) => "g ".into(),
                ("liter" | "l", _) => "ml ".into(),
                (w, _) => format!("{w} "),
            }).collect();
            let group = find_group(part, ings);
            let mut s = Spoken { text: part.into(), name: group.as_ref().map(|g| ings[g].name.clone()).unwrap_or(part.into()), group, ..Default::default() };
            if let (Some((q, u)), Some(g)) = (parse_size("", sized.trim()).filter(|x| x.1 != Unit::Piece), &s.group) {
                match super::catalog::to_base(q, u, &ings[g]) {
                    Some(q) => s.qty = q,
                    None => s.unclear = Some(format!("Past de maat bij {}? Noem een aantal pakken.", ings[g].name.to_lowercase())),
                }
            } else {
                let num = ws.iter().enumerate().find_map(|(i, w)| number(w).map(|n| (i, n)));
                let vague = ws.iter().any(|w| ["wat", "beetje", "paar", "genoeg", "veel", "weinig", "halve", "half"].contains(&w.as_str()));
                let pack = ws.iter().any(|w| {
                    ["pak", "pakken", "zak", "zakken", "fles", "flessen", "stuks", "stuk", "pot", "potten", "blik", "blikken", "doos", "dozen", "bak", "bakken", "zakje", "netje", "krat", "rollen"].contains(&w.as_str())
                });
                match num {
                    _ if vague => s.unclear = Some("Hoeveel precies?".into()),
                    Some((_, n)) if n >= 1.0 && n.fract() == 0.0 => {
                        s.packs = n as i64;
                        let piece = s.group.as_ref().is_some_and(|g| ings[g].unit == Unit::Piece);
                        let weight = s.group.as_ref().and_then(|g| ings[g].g_per_piece).filter(|_| !piece && !pack);
                        if let Some(g) = weight {
                            // Losse stuks groente of fruit rekenen met het gemiddelde gewicht.
                            s.qty = s.packs * g * 1000;
                            s.packs = 0;
                        } else if n > 1.0 && !pack && !piece {
                            s.unclear = Some("Bedoel je pakken of een andere maat?".into());
                        }
                        if piece && !pack {
                            s.qty = s.packs * 1000;
                            s.packs = 0;
                        }
                    }
                    Some(_) => s.unclear = Some("Hoeveel precies?".into()),
                    None => s.packs = 1,
                }
            }
            if s.group.is_none() && s.unclear.is_none() {
                s.unclear = Some("Dit product ken ik nog niet.".into());
            }
            s
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ReceiptLine {
    pub raw: String,
    pub name: String,
    pub count: i64,
    pub cents: Cents,
    pub discount: bool,
    pub uncertain: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Receipt {
    pub hash: String,
    pub date: Option<NaiveDate>,
    pub lines: Vec<ReceiptLine>,
    pub total: Option<Cents>,
    pub matches_total: bool,
}

/// F069. Dezelfde bon geeft dezelfde vingerafdruk, ook met andere spaties of hoofdletters.
pub fn parse_receipt(text: &str) -> Receipt {
    let norm: String = text.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    let mut r = Receipt { hash: hex::encode(Sha256::digest(norm.as_bytes())), ..Default::default() };
    let price = rx!(r"^(.*?)\s+(-?)\s*€?\s*(\d+)[.,](\d{2})\s*(-?)\s*[A-Z]?\s*$");
    for raw in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if r.date.is_none() {
            if let Some(c) = rx!(r"\b(\d{1,2})[-/](\d{1,2})[-/](\d{4})\b").captures(raw) {
                r.date = NaiveDate::from_ymd_opt(c[3].parse().unwrap_or(0), c[2].parse().unwrap_or(0), c[1].parse().unwrap_or(0));
            }
        }
        let low = raw.to_lowercase();
        // Kaart- en betaalregels worden bewust niet overgenomen.
        if rx!(r"\b(pin|pas|kaart|iban|btw|contant|wisselgeld|bonuskaart|klantnummer|transactie|terminal|subtotaal)\b").is_match(&low) {
            continue;
        }
        let Some(c) = price.captures(raw) else {
            if rx!(r"[a-zA-Z]{3}").is_match(raw) && rx!(r"\d[.,]\d?$|\?").is_match(raw) {
                r.lines.push(ReceiptLine { raw: raw.into(), name: raw.into(), count: 1, uncertain: Some("Bedrag niet leesbaar.".into()), ..Default::default() });
            }
            continue;
        };
        let cents = c[3].parse::<i64>().unwrap_or(0) * 100 + c[4].parse::<i64>().unwrap_or(0);
        let neg = !c[2].is_empty() || !c[5].is_empty();
        let head = c[1].trim().to_string();
        if rx!(r"^(totaal|te betalen)\b").is_match(&low) {
            r.total = Some(cents);
            continue;
        }
        let (count, name) = match rx!(r"^(\d{1,2})\s*x?\s+(.+?)(?:\s+\d+[.,]\d{2})?$").captures(&head) {
            Some(m) => (m[1].parse().unwrap_or(1), m[2].to_string()),
            None => (1, head.clone()),
        };
        let discount = neg || rx!(r"\b(bonus|korting|actie)\b").is_match(&low);
        let uncertain = (!rx!(r"[a-zA-Z]{3}").is_match(&name) || name.contains('?')).then(|| "Naam niet leesbaar.".to_string());
        r.lines.push(ReceiptLine { raw: raw.into(), name, count, cents: if discount { -cents } else { cents }, discount, uncertain });
    }
    r.matches_total = r.total.is_some_and(|t| t == r.lines.iter().map(|l| l.cents).sum::<i64>());
    r
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OfferDraft {
    pub text: String,
    pub chain: Option<String>,
    pub product: String,
    pub group: Option<String>,
    pub kind: Option<OfferKind>,
    pub valid_from: Option<NaiveDate>,
    pub valid_to: Option<NaiveDate>,
    pub needs_card: bool,
    pub unclear: Vec<String>,
}

pub fn parse_offer_kind(t: &str) -> Option<OfferKind> {
    let t = t.to_lowercase();
    if rx!(r"2e\s+halve\s+prijs|tweede\s+halve\s+prijs").is_match(&t) {
        return Some(OfferKind::SecondHalf);
    }
    if rx!(r"2e\s+gratis|tweede\s+gratis").is_match(&t) {
        return Some(OfferKind::BuyNPayM { n: 2, m: 1 });
    }
    if let Some(c) = rx!(r"\b(\d)\s*\+\s*(\d)\s*gratis").captures(&t) {
        let (a, b): (i64, i64) = (c[1].parse().ok()?, c[2].parse().ok()?);
        return Some(OfferKind::BuyNPayM { n: a + b, m: a });
    }
    if let Some(c) = rx!(r"\b(\d{1,2})\s*(?:stuks\s*)?voor\s*€?\s*(\d+)(?:[.,](\d{2}|-))?").captures(&t) {
        let cents = c[2].parse::<i64>().ok()? * 100 + c.get(3).and_then(|m| m.as_str().parse::<i64>().ok()).unwrap_or(0);
        return Some(OfferKind::NForPrice { n: c[1].parse().ok()?, cents });
    }
    if let Some(c) = rx!(r"\b(\d{1,2})\s*%\s*korting").captures(&t) {
        return Some(OfferKind::PercentOff { pct: c[1].parse().ok()? });
    }
    if let Some(c) = rx!(r"(?:voor|nu|€)\s*€?\s*(\d+)[.,](\d{2})\b").captures(&t) {
        return Some(OfferKind::UnitPrice { cents: c[1].parse::<i64>().ok()? * 100 + c[2].parse::<i64>().ok()? });
    }
    None
}

/// F107: altijd concept, nooit direct een actieve korting.
pub fn parse_folder(text: &str, today: NaiveDate, ings: &Ings) -> Vec<OfferDraft> {
    let dates = |s: &str| -> (Option<NaiveDate>, Option<NaiveDate>) {
        let v: Vec<NaiveDate> = rx!(r"\b(\d{1,2})[-/](\d{1,2})(?:[-/](\d{4}))?\b")
            .captures_iter(s)
            .filter_map(|c| {
                let (d, m): (u32, u32) = (c[1].parse().ok()?, c[2].parse().ok()?);
                let y = match c.get(3) {
                    Some(y) => y.as_str().parse().ok()?,
                    // Januari in een decemberfolder hoort bij het volgende jaar.
                    None if today.month() == 12 && m == 1 => today.year() + 1,
                    None if today.month() == 1 && m == 12 => today.year() - 1,
                    None => today.year(),
                };
                NaiveDate::from_ymd_opt(y, m, d)
            })
            .collect();
        (v.first().copied(), v.get(1).copied())
    };
    let (gf, gt) = dates(&text.lines().filter(|l| l.to_lowercase().contains("geldig")).collect::<Vec<_>>().join(" "));
    let chain_of = |s: &str| {
        let s = format!(" {} ", s.to_lowercase());
        [("albert heijn", "ah"), (" ah ", "ah"), ("jumbo", "jumbo"), ("lidl", "lidl"), ("aldi", "aldi"), ("dirk", "dirk"), ("plus ", "plus"), ("hoogvliet", "hoogvliet"), ("vomar", "vomar"), ("dekamarkt", "dekamarkt")]
            .iter()
            .find(|(k, _)| s.contains(k))
            .map(|(_, v)| v.to_string())
    };
    let gc = chain_of(text);
    text.lines()
        .map(str::trim)
        .filter_map(|l| {
            let kind = parse_offer_kind(l);
            let group = find_group(l, ings);
            if kind.is_none() && (group.is_none() || !rx!(r"\d|korting|gratis").is_match(l)) {
                return None;
            }
            let (f, t) = dates(l);
            let product = rx!(r"(?i)\s*(\d\s*\+\s*\d\s*gratis|2e\s+(halve prijs|gratis)|tweede.*|\d+\s*%.*|\d+\s*(stuks\s*)?voor.*|nu\s.*|voor\s.*|€.*|geldig.*)$").replace(l, "").trim().to_string();
            let mut d = OfferDraft {
                text: l.into(),
                chain: chain_of(l).or(gc.clone()),
                product,
                group,
                kind,
                valid_from: f.or(gf),
                valid_to: t.or(gt),
                needs_card: rx!(r"(?i)bonuskaart|klantenkaart|met kaart|extra's").is_match(text),
                unclear: vec![],
            };
            for (bad, m) in [
                (d.kind.is_none(), "Welke korting?"),
                (d.chain.is_none(), "Welke winkel?"),
                (d.valid_from.is_none() || d.valid_to.is_none(), "Welke data?"),
                (d.product.is_empty() || d.group.is_none(), "Welk product?"),
                (d.valid_from.zip(d.valid_to).is_some_and(|(a, b)| b < a), "Einddatum ligt vóór begindatum."),
            ] {
                if bad {
                    d.unclear.push(m.into());
                }
            }
            Some(d)
        })
        .collect()
}

/// F105: getallen met hun eenheid. Elke wijziging in gram, minuut of graad wordt geweigerd.
pub fn quantities(s: &str) -> Vec<String> {
    let mut v: Vec<String> = rx!(r"(?i)(\d+(?:[.,]\d+)?)\s*(°\s*c|graden|kg|g|gram|ml|l|liter|minuten|minuut|min|uur|cm|stuks?|st|kopjes?|eetlepels?|theelepels?)?\b")
        .captures_iter(s)
        .map(|c| {
            let u = c.get(2).map_or("", |m| m.as_str()).to_lowercase().replace(' ', "");
            let u = match u.as_str() {
                "gram" => "g",
                "minuten" | "minuut" => "min",
                "graden" => "°c",
                "stuk" | "stuks" => "st",
                x => x,
            };
            format!("{}{}", c[1].replace(',', "."), u)
        })
        .collect();
    v.sort();
    v
}
pub fn simplification_ok(original: &str, new: &str) -> bool {
    !new.trim().is_empty() && quantities(original) == quantities(new)
}

/// Lokale vereenvoudiging: kortere zinnen, geen vaktermen, getallen ongemoeid.
pub fn simplify(step: &str) -> String {
    let mut t = step.to_string();
    for (a, b) in [
        ("Snipper", "Snijd in kleine stukjes:"),
        ("rul", "los en kruimelig"),
        ("Verhit", "Maak warm:"),
        ("roerbak", "bak al roerend"),
        ("Stoof", "Laat zacht koken"),
        ("slinken", "zacht en klein worden"),
        ("pruttelen", "zacht koken"),
        ("dep droog", "maak droog met keukenpapier"),
        ("Dep ", "Maak droog met keukenpapier: "),
        ("gestold", "stevig"),
        ("goudbruin", "lichtbruin"),
        ("; ", ". "),
    ] {
        t = t.replace(a, b);
    }
    if simplification_ok(step, &t) { t } else { step.into() }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PrefProposal {
    pub eater: uuid::Uuid,
    pub text: String,
    pub dislike: String,
}

/// F109: minstens drie afgekeurde gerechten met hetzelfde ingrediënt en geen enkel gewaardeerd.
pub fn infer_preferences(eater: &Eater, ratings: &[(uuid::Uuid, String, Rating)], recipes: &[Recipe], ings: &Ings) -> Vec<PrefProposal> {
    let mut bad: BTreeMap<&str, i32> = BTreeMap::new();
    let mut good: BTreeMap<&str, i32> = BTreeMap::new();
    for (_, id, v) in ratings.iter().filter(|r| r.0 == eater.id) {
        if let Some(r) = recipes.iter().find(|r| r.id == *id) {
            for a in &r.ingredients {
                *(if *v == Rating::NooitMeer { &mut bad } else { &mut good }).entry(a.slug.as_str()).or_default() += 1;
            }
        }
    }
    bad.into_iter()
        .filter(|(s, n)| *n >= 3 && !good.contains_key(s) && !eater.dislikes.iter().any(|d| d.slug == *s))
        .filter_map(|(s, n)| {
            let i = ings.get(s)?;
            (i.category != "kast" && i.slug != "olie").then(|| PrefProposal {
                eater: eater.id,
                dislike: s.into(),
                text: format!("{} keurde {n} gerechten met {} af. Voortaan vermijden?", eater.name, i.name.to_lowercase()),
            })
        })
        .collect()
}
