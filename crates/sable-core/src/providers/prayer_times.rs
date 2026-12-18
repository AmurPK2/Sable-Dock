use std::collections::BTreeMap;

use chrono::{Duration as ChronoDuration, Local, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::storage::db::Db;
use crate::storage::settings::PrayerConfig;

const CACHE_KEY: &str = "prayer_schedule";
/// A cached schedule is served without a request for this long (timetables change rarely).

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DayTimes {
    /// "HH:MM" local: fajr, sunrise, dhuhr, asr, maghrib, isha.
    pub times: Vec<String>,
    /// Mawaqit iqama for the 5 prayers: "+10" (minutes after the adhan) or "HH:MM".
    pub iqama: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    /// The config that produced it (see `config_key`).
    pub key: String,
    pub name: String,
    pub fetched_at: i64,
    /// "YYYY-MM-DD" (Aladhan) or "MM-DD" (Mawaqit's yearly timetable).
    pub days: BTreeMap<String, DayTimes>,
}

impl Schedule {
    pub fn day(&self, date: NaiveDate) -> Option<&DayTimes> {
        self.days
            .get(&date.format("%Y-%m-%d").to_string())
            .or_else(|| self.days.get(&date.format("%m-%d").to_string()))
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Mosque {
    pub slug: String,
    pub name: String,
    pub location: String,
}

/// None while the widget is not set up.
pub fn config_key(cfg: &PrayerConfig) -> Option<String> {
    match cfg.source.as_str() {
        "mawaqit" if !cfg.mosque_slug.is_empty() => Some(format!("mawaqit:{}", cfg.mosque_slug)),
        "city" if jakim_zone(cfg).is_some() => jakim_zone(cfg).map(|z| format!("jakim:{z}")),
        "city" if cfg.latitude != 0.0 || cfg.longitude != 0.0 => {
            Some(format!("city:{:.4},{:.4}:{}{}", cfg.latitude, cfg.longitude, cfg.method, if cfg.asr_hanafi { ":hanafi" } else { "" }))
        }
        _ => None,
    }
}

/// The JAKIM zone to read from e-Solat: method 17 with a zone code like « SGR01 ».
pub fn jakim_zone(cfg: &PrayerConfig) -> Option<&str> {
    let z = cfg.jakim_zone.as_str();
    let ok = z.len() == 5 && z[..3].bytes().all(|b| b.is_ascii_uppercase()) && z[3..].bytes().all(|b| b.is_ascii_digit());
    (cfg.method == 17 && ok).then_some(z)
}

/// e-Solat `takwimsolat` -> "YYYY-MM-DD" days. Dates read « 12-Dis-2026 »: Malay month names (English ones too).
pub fn esolat_days(v: &Value) -> BTreeMap<String, DayTimes> {
    const MONTHS: [[&str; 2]; 12] = [
        ["jan", "jan"], ["feb", "feb"], ["mac", "mar"], ["apr", "apr"], ["mei", "may"], ["jun", "jun"],
        ["jul", "jul"], ["ogo", "aug"], ["sep", "sep"], ["okt", "oct"], ["nov", "nov"], ["dis", "dec"],
    ];
    let date = |s: &str| {
        let mut p = s.split('-');
        let (d, m, y) = (p.next()?.parse().ok()?, p.next()?.to_ascii_lowercase(), p.next()?.parse().ok()?);
        let m = MONTHS.iter().position(|names| names.contains(&m.as_str()))? as u32 + 1;
        NaiveDate::from_ymd_opt(y, m, d)
    };
    let mut days = BTreeMap::new();
    for entry in v["prayerTime"].as_array().into_iter().flatten() {
        let Some(d) = entry["date"].as_str().and_then(date) else { continue };
        let times: Vec<String> = ["fajr", "syuruk", "dhuhr", "asr", "maghrib", "isha"].iter().map(|k| clean_time(entry[k].as_str().unwrap_or(""))).collect();
        if times.iter().all(|t| !t.is_empty()) {
            days.insert(d.format("%Y-%m-%d").to_string(), DayTimes { times, iqama: None });
        }
    }
    days
}

// shortcut: the year's timetable only, so on 31 December tomorrow is missing until the new year's is out; fetch the
// next year too if that last evening matters.
pub fn mawaqit_slug(input: &str) -> Option<String> {
    let s = input.trim();
    let s = s.split(['?', '#']).next()?.trim_end_matches('/');
    let last = s.rsplit('/').next()?;
    let ok = !last.is_empty() && last.len() <= 120 && last.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    ok.then(|| last.to_ascii_lowercase())
}

fn is_hhmm(t: &str) -> bool {
    let b = t.as_bytes();
    b.len() == 5 && b[2] == b':' && b[..2].iter().chain(&b[3..]).all(u8::is_ascii_digit) && &t[..2] < "24" && &t[3..] < "60"
}

/// "06:05 (CET)" / " 06:05" -> "06:05"; anything else -> "".
fn clean_time(raw: &str) -> String {
    raw.trim().get(..5).filter(|t| is_hhmm(t)).unwrap_or("").to_string()
}

/// The `confData = {…};` object of a Mawaqit mosque page.
pub fn parse_conf_data(html: &str) -> Result<Value, String> {
    const MARK: &str = "confData = ";
    let start = html.find(MARK).ok_or("no timetable on this Mawaqit page")? + MARK.len();
    // The literal is plain JSON: let serde find where it ends.
    serde_json::Deserializer::from_str(&html[start..])
        .into_iter::<Value>()
        .next()
        .ok_or("empty Mawaqit timetable")?
        .map_err(|e| format!("unreadable Mawaqit timetable: {e}"))
}

/// Name + yearly timetable ("MM-DD" keys) from `confData`.
pub fn mawaqit_schedule(conf: &Value) -> Result<(String, BTreeMap<String, DayTimes>), String> {
    let name = conf["name"].as_str().unwrap_or("Mawaqit").trim().to_string();
    let calendar = conf["calendar"].as_array().ok_or("this mosque publishes no timetable")?;
    let iqama = conf["iqamaCalendar"].as_array();
    let mut days = BTreeMap::new();
    for (m, month) in calendar.iter().enumerate() {
        let Some(month) = month.as_object() else { continue };
        for (d, times) in month {
            let Ok(day) = d.parse::<u32>() else { continue };
            let times: Vec<String> = times.as_array().map(|a| a.iter().map(|t| clean_time(t.as_str().unwrap_or(""))).collect()).unwrap_or_default();
            if times.len() != 6 || times.iter().any(String::is_empty) {
                continue;
            }
            let iq = iqama
                .and_then(|i| i.get(m))
                .and_then(|month| month.get(d))
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.trim().to_string())).collect::<Vec<_>>())
                .filter(|v| v.len() == 5);
            days.insert(format!("{:02}-{:02}", m + 1, day), DayTimes { times, iqama: iq });
        }
    }
    if days.is_empty() { Err("this mosque publishes no timetable".into()) } else { Ok((name, days)) }
}

/// Aladhan `/v1/calendar` month -> "YYYY-MM-DD" days.
pub fn aladhan_days(v: &Value) -> BTreeMap<String, DayTimes> {
    let mut days = BTreeMap::new();
    for entry in v["data"].as_array().into_iter().flatten() {
        let Some(date) = entry["date"]["gregorian"]["date"].as_str() else { continue };
        let Ok(date) = NaiveDate::parse_from_str(date, "%d-%m-%Y") else { continue };
        let times: Vec<String> = ["Fajr", "Sunrise", "Dhuhr", "Asr", "Maghrib", "Isha"]
            .iter()
            .map(|k| clean_time(entry["timings"][k].as_str().unwrap_or("")))
            .collect();
        if times.iter().all(|t| !t.is_empty()) {
            days.insert(date.format("%Y-%m-%d").to_string(), DayTimes { times, iqama: None });
        }
    }
    days
}

fn cached(db: &Db) -> Option<Schedule> {
    serde_json::from_str(&db.kv_get(CACHE_KEY)?).ok()
}

/// Today's and tomorrow's times for the widget. `Ok(None)` = not set up yet.
pub fn local(db: &Db, cfg: &PrayerConfig) -> Option<Value> {
    let key = config_key(cfg)?;
    let today = Local::now().date_naive();
    let cache = cached(db).filter(|c| c.key == key && c.day(today).is_some())?;
    Some(view(&cache, cfg, today, true))
}

fn view(schedule: &Schedule, cfg: &PrayerConfig, today: NaiveDate, offline: bool) -> Value {
    let days: Vec<Value> = [today, today + ChronoDuration::days(1)]
        .iter()
        .filter_map(|d| schedule.day(*d).map(|t| json!({ "date": d.format("%Y-%m-%d").to_string(), "times": t.times, "iqama": t.iqama })))
        .collect();
    let name = if schedule.name.is_empty() { cfg.mosque_name.clone() } else { schedule.name.clone() };
    json!({ "source": cfg.source, "name": name, "city": cfg.city, "method": cfg.method, "days": days, "offline": offline })
}

/// Same shape as `load`, around the clock so the countdown is always live (simulation mode).
pub fn simulate(cfg: &PrayerConfig) -> Value {
    let now = Local::now();
    let at = |mins: i64| (now + ChronoDuration::minutes(mins)).format("%H:%M").to_string();
    // Next prayer (Asr) 18 minutes away, the rest spread around it, never across midnight issues
    // for the countdown (tomorrow repeats today).
    let times = vec![at(-500), at(-410), at(-160), at(18), at(150), at(240)];
    let day = |d: NaiveDate| json!({ "date": d.format("%Y-%m-%d").to_string(), "times": times, "iqama": ["+20", "+10", "+10", "+5", "+10"] });
    let today = now.date_naive();
    let name = if cfg.mosque_name.is_empty() { "Mosquée (simulation)".to_string() } else { cfg.mosque_name.clone() };
    json!({ "source": "mawaqit", "name": name, "city": cfg.city, "method": cfg.method, "days": [day(today), day(today + ChronoDuration::days(1))], "offline": false })
}

#[cfg(test)]
mod tests {
    #[test]
    fn esolat_year_reads_malay_dates_and_needs_a_zone() {
        let v = serde_json::json!({ "prayerTime": [
            { "date": "12-Dis-2026", "fajr": "05:57:00", "syuruk": "07:07:00", "dhuhr": "13:10:00", "asr": "16:32:00", "maghrib": "19:07:00", "isha": "20:21:00" },
            { "date": "01-Ogo-2026", "fajr": "05:50:00", "syuruk": "07:10:00", "dhuhr": "13:20:00", "asr": "16:45:00", "maghrib": "19:25:00", "isha": "20:38:00" },
            { "date": "bad", "fajr": "05:50:00" }
        ]});
        let days = super::esolat_days(&v);
        assert_eq!(days.len(), 2);
        assert_eq!(days["2026-12-12"].times, ["05:57", "07:07", "13:10", "16:32", "19:07", "20:21"]);
        assert!(days.contains_key("2026-08-01"));
        let mut cfg = crate::storage::settings::PrayerConfig { method: 17, jakim_zone: "SGR01".into(), ..Default::default() };
        assert_eq!(super::config_key(&cfg).as_deref(), Some("jakim:SGR01"));
        cfg.method = 3;
        assert_eq!(super::jakim_zone(&cfg), None, "another method keeps Aladhan");
        (cfg.source, cfg.latitude) = ("city".into(), 48.9);
        let usual = super::config_key(&cfg);
        cfg.asr_hanafi = true;
        assert_ne!(super::config_key(&cfg), usual, "the saved timetable has the other Asr");
        cfg.method = 17;
        cfg.jakim_zone = "sgr1".into();
        assert_eq!(super::jakim_zone(&cfg), None);
    }

    use super::*;

    #[test]
    fn slug_from_link_or_bare() {
        assert_eq!(mawaqit_slug("https://mawaqit.net/fr/grande-mosquee-de-paris").as_deref(), Some("grande-mosquee-de-paris"));
        assert_eq!(mawaqit_slug("mawaqit.net/en/Mosquee-X/?a=1").as_deref(), Some("mosquee-x"));
        assert_eq!(mawaqit_slug("bad slug!"), None);
    }

    #[test]
    fn times_are_cleaned() {
        assert_eq!(clean_time("06:05 (CET)"), "06:05");
        assert_eq!(clean_time("25:00"), "");
        assert_eq!(clean_time("6:5"), "");
    }

    #[test]
    fn conf_data_to_yearly_schedule() {
        let html = r#"<script>var x = 1; let confData = {"name":" Test ","calendar":[{"1":["06:29","08:07","12:41","14:43","17:08","18:35"],"2":["bad"]}],"iqamaCalendar":[{"1":["+8","+8","+8","+0","19:00"]}]};
        let other = {};</script>"#;
        let (name, days) = mawaqit_schedule(&parse_conf_data(html).unwrap()).unwrap();
        assert_eq!(name, "Test");
        assert_eq!(days.len(), 1);
        let day = &days["01-01"];
        assert_eq!(day.times[1], "08:07");
        assert_eq!(day.iqama.as_ref().unwrap()[4], "19:00");
        let schedule = Schedule { key: "k".into(), name, fetched_at: 0, days };
        assert!(schedule.day(NaiveDate::from_ymd_opt(2031, 1, 1).unwrap()).is_some());
    }

    #[test]
    fn aladhan_month() {
        let v = json!({ "data": [{ "timings": { "Fajr": "06:05 (CET)", "Sunrise": "07:15 (CET)", "Dhuhr": "12:13 (CET)", "Asr": "14:44 (CET)", "Maghrib": "17:09 (CET)", "Isha": "18:19 (CET)" }, "date": { "gregorian": { "date": "01-11-2026" } } }] });
        let days = aladhan_days(&v);
        assert_eq!(days["2026-11-01"].times, vec!["06:05", "07:15", "12:13", "14:44", "17:09", "18:19"]);
    }

    #[test]
    fn unconfigured_has_no_key() {
        assert_eq!(config_key(&PrayerConfig::default()), None);
        let cfg = PrayerConfig { source: "mawaqit".into(), mosque_slug: "m".into(), ..Default::default() };
        assert_eq!(config_key(&cfg).as_deref(), Some("mawaqit:m"));
    }
}
