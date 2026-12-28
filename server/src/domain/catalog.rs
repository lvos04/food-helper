use super::types::*;
use regex::Regex;
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// Herkent een soort aan de productnaam. De naam moet zonder merk, maat en vulwoorden helemaal passen:
/// "groene pesto" is geen thee en "afwasmiddel" geen wasmiddel.
pub struct Matcher {
    yes: Regex,
    no: Option<Regex>,
    /// Vlees, vis en zuivel: een plantaardige vervanger hoort er niet bij.
    animal: bool,
    /// Kleinste verpakking in basiseenheden; houdt vleeswaren weg bij kipfilet.
    pub min: i64,
}

impl Matcher {
    pub fn hit(&self, n: &Plain) -> bool {
        static PLANT: OnceLock<Regex> = OnceLock::new();
        let plant = PLANT.get_or_init(|| Regex::new(r"vivera|garden gourmet|valess|vega|vegetari|plantaardig|plant based|beyond meat|moving mountains|tivall|goodlife|vemondo|\bterra\b|violife|alpro|oatly").expect("vaste naamregel"));
        !(self.animal && plant.is_match(&n.all)) && self.yes.is_match(&n.core) && !self.no.as_ref().is_some_and(|x| x.is_match(&n.all))
    }
}

/// Productnaam in kleine letters: volledig, en zonder merk, maat en vulwoorden.
pub struct Plain {
    pub all: String,
    pub core: String,
}

pub fn plain(name: &str) -> Plain {
    static R: OnceLock<[Regex; 4]> = OnceLock::new();
    fn tidy(s: &str) -> String {
        let s: String = s
            .to_lowercase()
            .chars()
            .filter(|c| !matches!(c, '\'' | '’' | '`' | '‘' | '´' | '®' | '™'))
            .map(|c| if c.is_alphanumeric() || matches!(c, '+' | '%' | '&' | ',' | '.') { c } else { ' ' })
            .collect();
        s.split_whitespace().map(|w| w.trim_matches(|c| c == '.' || c == ',')).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
    }
    let [size, filler, brand, space] = R.get_or_init(|| {
        let mut b: Vec<String> = include_str!("../../data/merken.txt").lines().filter(|l| !l.starts_with('#')).flat_map(|l| l.split(',')).map(tidy).filter(|b| !b.is_empty()).map(|b| regex::escape(&b)).collect();
        b.sort_by_key(|x| std::cmp::Reverse(x.len()));
        let rx = |s: &str| Regex::new(s).expect("vaste naamregel");
        [
            rx(r"\b(\d+ ?x ?)?\d+([.,]\d+)? ?(kilogram|kilo|kg|gram|gr|g|milliliter|ml|cl|liter|ltr|lt|l|stuks?|stk|st|pack|rollen|rol|plakken|wasbeurten|wb|sc)\b"),
            rx(r"\b(biologische?|bio|verse?|nederlandse?|voordeel(verpakking|pak|zak)|grootverpakking|family|familiepak|xxl|xl|mega|losse?|per|stuks?|ca|circa|pak|zak|fles|blik|pot|doos|tray|premium|klasse|excellent)\b"),
            rx(&format!("^({}) ", b.join("|"))),
            rx(" +"),
        ]
    });
    let all = tidy(name);
    let mut core = space.replace_all(&filler.replace_all(&size.replace_all(&all, " "), " "), " ").trim().to_string();
    // Een merk kan uit twee delen bestaan, zoals "AH Terra".
    for _ in 0..3 {
        let Some(m) = brand.find(&core) else { break };
        core = core[m.end()..].to_string();
    }
    Plain { all, core }
}

pub struct Catalog {
    pub ingredients: BTreeMap<String, Ingredient>,
    pub matchers: Vec<(String, Matcher)>,
    pub recipes: Vec<Recipe>,
}

pub const ALLERGENS: [&str; 14] =
    ["gluten", "ei", "melk", "vis", "schaal", "week", "noten", "pinda", "soja", "selderij", "mosterd", "sesam", "sulfiet", "lupine"];

pub fn catalog() -> &'static Catalog {
    static C: OnceLock<Catalog> = OnceLock::new();
    C.get_or_init(|| {
        let (ingredients, matchers) = parse_ingredients(include_str!("../../data/ingredients.txt")).expect("ingrediënten");
        let recipes = parse_recipes(include_str!("../../data/recipes.txt"), &ingredients).expect("recepten");
        Catalog { ingredients, matchers, recipes }
    })
}

fn list(s: &str) -> Vec<String> {
    s.split(',').map(str::trim).filter(|x| !x.is_empty()).map(Into::into).collect()
}

type Parsed = (BTreeMap<String, Ingredient>, Vec<(String, Matcher)>);
fn parse_ingredients(src: &str) -> Result<Parsed, String> {
    let mut map = BTreeMap::new();
    let mut m = vec![];
    for line in src.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
        // " | " scheidt kolommen; een los | hoort bij een regex
        // Twee keer vervangen, omdat aangrenzende lege kolommen elkaar overlappen.
        let line = format!("{line} ").replace("| |", "|  |").replace("| |", "|  |");
        let c: Vec<&str> = line.split(" | ").map(str::trim).collect();
        if c.len() < 12 {
            return Err(format!("{} kolommen: {line}", c.len()));
        }
        let slug = c[0].to_string();
        let ing = Ingredient {
            slug: slug.clone(),
            name: c[1].into(),
            unit: Unit::parse(c[2]).ok_or(format!("eenheid {line}"))?,
            g_per_piece: c[3].parse().ok(),
            category: c[4].into(),
            department: c[5].into(),
            allergens: list(c[6]),
            protein: match c[7] {
                "vegan" => Protein::Vegan,
                "vegetarian" => Protein::Vegetarian,
                "fish" => Protein::Fish,
                "meat" => Protein::Meat,
                x => return Err(format!("eiwitsoort {x}")),
            },
            kcal_100: c[8].parse().ok(),
            protein_100: c[9].parse().ok(),
            subs: list(c[10]),
        };
        let rx = |s: &str| Regex::new(&format!("(?i){s}")).map_err(|e| e.to_string());
        let (mins, not): (Vec<&str>, Vec<&str>) = c.get(12).unwrap_or(&"").trim().split('|').filter(|s| !s.is_empty()).partition(|s| s.starts_with("min="));
        let min = mins.first().map_or(Ok(0), |s| s[4..].parse::<i64>().map_err(|e| format!("{slug}: {e}")))? * 1000;
        let no = (!not.is_empty()).then(|| rx(&not.join("|"))).transpose()?;
        let animal = matches!(ing.protein, Protein::Meat | Protein::Fish) || ing.allergens.iter().any(|a| a == "melk");
        m.push((slug.clone(), Matcher { animal, yes: rx(&format!("^({})$", c[11]))?, no, min }));
        map.insert(slug, ing);
    }
    Ok((map, m))
}

/// Leest ook eigen recepten (F078). Onbekende of ontbrekende hoeveelheden zijn een fout, geen gok.
pub fn parse_recipes(src: &str, ing: &BTreeMap<String, Ingredient>) -> Result<Vec<Recipe>, String> {
    let mut out: Vec<Recipe> = vec![];
    let amounts = |s: &str| -> Result<Vec<Amount>, String> {
        s.split(',')
            .map(|p| {
                let (slug, q) = p.trim().rsplit_once(' ').ok_or(format!("hoeveelheid ontbreekt bij '{p}'"))?;
                let slug = slug.trim();
                if !ing.contains_key(slug) {
                    return Err(format!("onbekend ingrediënt '{slug}'"));
                }
                let q: f64 = q.replace(',', ".").parse().map_err(|_| format!("hoeveelheid ontbreekt bij '{slug}'"))?;
                if q <= 0.0 {
                    return Err(format!("hoeveelheid moet groter dan nul zijn bij '{slug}'"));
                }
                Ok(Amount { slug: slug.into(), qty: (q * 1000.0).round() as i64 })
            })
            .collect()
    };
    for line in src.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (tag, rest) = line.split_once(' ').ok_or(format!("onleesbare regel: {line}"))?;
        if tag == "@" {
            let c: Vec<&str> = rest.split('|').map(str::trim).collect();
            if c.len() != 6 {
                return Err(format!("kop: {line}"));
            }
            out.push(Recipe {
                id: c[0].into(),
                name: c[1].into(),
                cuisine: c[2].into(),
                spice: c[3].parse().map_err(|_| "pittigheid")?,
                servings: c[4].parse().ok().filter(|s| *s > 0).ok_or("porties")?,
                kind: c[5].into(),
                ..Default::default()
            });
            continue;
        }
        let r = out.last_mut().ok_or("recept begint met @")?;
        match tag {
            "i" => r.ingredients = amounts(rest)?,
            "v" => {
                let c: Vec<&str> = rest.split('|').map(str::trim).collect();
                if c.len() != 3 {
                    return Err(format!("variant: {line}"));
                }
                r.variants.push(Variant { id: c[0].into(), name: c[1].into(), ingredients: amounts(c[2])? });
            }
            "p" | "k" | "q" => {
                let (m, t) = rest.split_once('|').ok_or(format!("stap: {line}"))?;
                r.steps.push(Step {
                    kind: match tag {
                        "p" => StepKind::Prep,
                        "k" => StepKind::Cook,
                        _ => StepKind::Parallel,
                    },
                    minutes: m.trim().parse().map_err(|_| format!("tijd: {line}"))?,
                    text: t.trim().into(),
                });
            }
            "r" => r.raw = list(rest),
            "t" => r.tools = list(rest),
            "!" => r.prep_ahead = Some(rest.into()),
            _ => return Err(format!("onbekende regel: {line}")),
        }
    }
    for r in &out {
        validate(r, ing).map_err(|e| format!("{}: {e}", r.id))?;
    }
    Ok(out)
}

fn placeholder() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\{([a-z0-9-]+)(?:\*([0-9.]+))?\}").unwrap())
}

/// F071: elk ingrediënt komt volledig in de stappen voor, zonder verborgen hoeveelheden.
pub fn validate(r: &Recipe, ing: &BTreeMap<String, Ingredient>) -> Result<(), String> {
    if r.steps.is_empty() || r.ingredients.is_empty() || r.servings == 0 {
        return Err("recept is niet compleet".into());
    }
    let all: Vec<&Amount> = r.ingredients.iter().chain(r.variants.iter().flat_map(|v| &v.ingredients)).collect();
    let mut used: BTreeMap<&str, f64> = BTreeMap::new();
    for s in &r.steps {
        for c in placeholder().captures_iter(&s.text) {
            let slug = c.get(1).unwrap().as_str();
            if !all.iter().any(|a| a.slug == slug) {
                return Err(format!("stap noemt '{slug}' dat niet in de lijst staat"));
            }
            *used.entry(slug).or_default() += c.get(2).map_or(1.0, |m| m.as_str().parse().unwrap_or(0.0));
        }
    }
    for a in all {
        if !ing.contains_key(&a.slug) || a.qty <= 0 {
            return Err(format!("ongeldig ingrediënt '{}'", a.slug));
        }
        let u = used.get(a.slug.as_str()).copied().unwrap_or(0.0);
        if (u - 1.0).abs() > 0.001 {
            return Err(format!("'{}' wordt voor {:.0}% in de stappen gebruikt", a.slug, u * 100.0));
        }
    }
    Ok(())
}

/// Een eigen recept noemt ingrediënten in gewone tekst. Wat in geen stap staat, komt met hoeveelheid in een eerste klaarzetstap.
pub fn lay_out(r: &mut Recipe) {
    let named: Vec<String> = r.steps.iter().flat_map(|s| placeholder().captures_iter(&s.text).map(|c| c[1].to_string()).collect::<Vec<_>>()).collect();
    let mut rest: Vec<String> = vec![];
    for a in r.ingredients.iter().chain(r.variants.iter().flat_map(|v| &v.ingredients)) {
        let x = format!("{{{}}}", a.slug);
        if !named.contains(&a.slug) && !rest.contains(&x) {
            rest.push(x);
        }
    }
    if !rest.is_empty() && !r.steps.is_empty() {
        r.steps.insert(0, Step { kind: StepKind::Prep, minutes: 2, text: format!("Zet klaar: {}.", rest.join(", ")) });
    }
}

/// F074: vult de hoeveelheden per stap in voor dit aantal porties.
pub fn step_text(text: &str, scaled: &[Amount], ing: &BTreeMap<String, Ingredient>) -> String {
    let t = placeholder().replace_all(text, |c: &regex::Captures| {
        let f: f64 = c.get(2).map_or(1.0, |m| m.as_str().parse().unwrap_or(1.0));
        match (scaled.iter().find(|a| a.slug == c[1]), ing.get(&c[1])) {
            (Some(a), Some(i)) => {
                let q = (a.qty as f64 * f).round() as i64;
                let piece = match (i.unit, i.g_per_piece) {
                    (Unit::G, Some(g)) if ["groente", "fruit"].contains(&i.category.as_str()) && q >= g * 500 => {
                        let n = ((q as f64 / 1000.0 / g as f64) * 2.0).round() / 2.0;
                        format!(" (ca. {} st.)", n.to_string().replace('.', ","))
                    }
                    _ => String::new(),
                };
                format!("{} {}{piece}", fmt_qty(q, i.unit), i.name.to_lowercase())
            }
            _ => String::new(),
        }
    });
    t.replace("  ", " ").replace(" .", ".").trim().to_string()
}

/// Schaalt met de som van portiepercentages (100 = één volwassene). F002
pub fn scale(amounts: &[Amount], servings: u32, pct: u32) -> Vec<Amount> {
    let d = servings as i64 * 100;
    amounts.iter().map(|a| Amount { slug: a.slug.clone(), qty: (a.qty * pct as i64 + d / 2) / d }).collect()
}

/// Leest "500 g", "6 x 250 ml", "ca. 170 g", "per stuk" en de maat aan het eind van een naam.
pub fn parse_size(size: &str, name: &str) -> Option<(Milli, Unit)> {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = R.get_or_init(|| {
        Regex::new(r"(?i)(?:(\d+)\s*x\s*)?(\d+(?:[.,]\d+)?)\s*(kilogram|kilo|kg|gram|grm|gr|g|milliliter|ml|centiliter|cl|liter|litre|ltr|l|stuks|stuk|st|rollen|wasbeurten)\b").unwrap()
    });
    if size.trim().eq_ignore_ascii_case("per stuk") {
        return Some((1000, Unit::Piece));
    }
    for s in [size, name] {
        if let Some(c) = r.captures_iter(s).last() {
            let mult: f64 = c.get(1).map_or(1.0, |m| m.as_str().parse().unwrap_or(1.0));
            let v: f64 = c[2].replace(',', ".").parse().ok()?;
            let (f, u) = match c[3].to_lowercase().as_str() {
                "kilogram" | "kilo" | "kg" => (1000.0, Unit::G),
                "gram" | "grm" | "gr" | "g" => (1.0, Unit::G),
                "milliliter" | "ml" => (1.0, Unit::Ml),
                "centiliter" | "cl" => (10.0, Unit::Ml),
                "liter" | "litre" | "ltr" | "l" => (1000.0, Unit::Ml),
                _ => (1.0, Unit::Piece),
            };
            let q = (v * f * mult * 1000.0).round() as i64;
            return (q > 0).then_some((q, u));
        }
    }
    None
}

/// Zet een productmaat om naar de basiseenheid van de groep. Massa en volume mengen niet.
pub fn to_base(qty: Milli, from: Unit, ing: &Ingredient) -> Option<Milli> {
    match (from, ing.unit, ing.g_per_piece) {
        (a, b, _) if a == b => Some(qty),
        (Unit::Piece, Unit::G, Some(g)) => Some(qty * g),
        (Unit::G, Unit::Piece, Some(g)) => Some(qty / g),
        _ => None,
    }
}
