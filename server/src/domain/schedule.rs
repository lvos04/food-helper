use super::types::*;
use chrono::{DateTime, Datelike, Days, NaiveDate, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;
use std::collections::BTreeMap;

pub fn monday(d: NaiveDate) -> NaiveDate {
    d - Days::new(d.weekday().num_days_from_monday() as u64)
}

/// F001/F007: dagregel = uitzondering voor die datum, anders week A of B.
pub fn day(settings: &Settings, overrides: &BTreeMap<NaiveDate, DayTemplate>, date: NaiveDate) -> DayTemplate {
    if let Some(o) = overrides.get(&date) {
        return o.clone();
    }
    let idx = date.weekday().num_days_from_monday() as usize;
    let week = if is_week_b(settings, date) { settings.week_b.as_ref().unwrap_or(&settings.week_a) } else { &settings.week_a };
    week.get(idx).cloned().unwrap_or_default()
}

pub fn is_week_b(settings: &Settings, date: NaiveDate) -> bool {
    match (settings.ab_anchor, &settings.week_b) {
        (Some(a), Some(_)) => (monday(date) - monday(a)).num_weeks().rem_euclid(2) == 1,
        _ => false,
    }
}

/// F008
pub fn on_vacation(s: &Settings, date: NaiveDate) -> bool {
    s.vacation.as_ref().is_some_and(|v| date >= v.from && date <= v.to)
}

pub fn max_minutes(s: &Settings, d: &DayTemplate) -> Option<u32> {
    match (d.busy, d.max_minutes) {
        // Een drukke avond is altijd minstens zo snel als de gewone grens.
        (true, m) => Some(m.map_or(s.quick_minutes, |m| m.min(s.quick_minutes))),
        (false, Some(m)) => Some(m),
        _ => None,
    }
}

/// F101: eerstvolgende moment buiten de stille uren, in lokale tijd.
pub fn after_quiet(s: &Settings, at: DateTime<Utc>) -> DateTime<Utc> {
    let tz: Tz = s.timezone.parse().unwrap_or(chrono_tz::Europe::Amsterdam);
    let p = |x: &str| NaiveTime::parse_from_str(x, "%H:%M").ok();
    let (Some(from), Some(to)) = (p(&s.quiet_from), p(&s.quiet_to)) else { return at };
    if from == to {
        return at;
    }
    let local = at.with_timezone(&tz);
    let t = local.time();
    let quiet = if from < to { t >= from && t < to } else { t >= from || t < to };
    if !quiet {
        return at;
    }
    let date = if from > to && t >= from { local.date_naive() + Days::new(1) } else { local.date_naive() };
    // Bij de overgang naar zomertijd bestaat een tijd soms niet; neem dan een uur later.
    let naive = date.and_time(to);
    tz.from_local_datetime(&naive)
        .earliest()
        .or_else(|| tz.from_local_datetime(&(naive + chrono::Duration::hours(1))).earliest())
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or(at)
}

/// F006: alleen tijdvakken uit ICS; titels en deelnemers worden niet gelezen.
pub fn parse_ics_busy(ics: &str, tz: Tz) -> Vec<(DateTime<Utc>, DateTime<Utc>)> {
    let mut out = vec![];
    let (mut s, mut e, mut inside, mut free) = (None, None, false, false);
    let parse = |line: &str| -> Option<DateTime<Utc>> {
        let (head, v) = line.split_once(':')?;
        let v = v.trim();
        if let Some(z) = v.strip_suffix('Z') {
            return chrono::NaiveDateTime::parse_from_str(z, "%Y%m%dT%H%M%S").ok().map(|n| n.and_utc());
        }
        let zone = head.split(';').find_map(|p| p.strip_prefix("TZID=")).and_then(|z| z.parse::<Tz>().ok()).unwrap_or(tz);
        let n = chrono::NaiveDateTime::parse_from_str(v, "%Y%m%dT%H%M%S")
            .ok()
            .or_else(|| NaiveDate::parse_from_str(v, "%Y%m%d").ok().and_then(|d| d.and_hms_opt(0, 0, 0)))?;
        zone.from_local_datetime(&n).earliest().map(|d| d.with_timezone(&Utc))
    };
    for l in ics.lines() {
        let l = l.trim_end();
        match l {
            "BEGIN:VEVENT" => {
                inside = true;
                (s, e, free) = (None, None, false);
            }
            "END:VEVENT" => {
                if let (Some(a), Some(b), false) = (s, e, free) {
                    if b > a {
                        out.push((a, b));
                    }
                }
                inside = false;
            }
            _ if inside && l.starts_with("DTSTART") => s = parse(l),
            _ if inside && l.starts_with("DTEND") => e = parse(l),
            _ if inside && l == "TRANSP:TRANSPARENT" => free = true,
            _ => {}
        }
    }
    out
}
