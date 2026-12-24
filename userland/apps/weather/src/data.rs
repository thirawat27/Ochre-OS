//! What Open-Meteo says (<https://open-meteo.com/en/docs>), and what is kept of it.

use alovira::Date;
use json::parse::{Doc, Kind};
use notes::keep::{Read, from_text, to_text};

/// The service. The tests have one of their own.
pub const FORECAST: &str = "https://api.open-meteo.com";
pub const PLACES: &str = "https://geocoding-api.open-meteo.com";
/// Larger answers are not read.
pub const MOST_BYTES: usize = 1 << 20;
pub const MOST_CITIES: usize = 50;
/// Hours that are shown.
pub const HOURS: usize = 24;
const DAYS: usize = 7;

/// A place that the user keeps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct City {
    pub name: String,
    /// The part of the country, and the country.
    pub region: String,
    /// In hundredths of a degree: about a kilometre, and no more than the service needs.
    pub lat: i32,
    pub lon: i32,
}

impl City {
    pub fn is_at(&self, other: &Self) -> bool {
        (self.lat, self.lon) == (other.lat, other.lon)
    }

    /// The name of the file with its last answer.
    pub fn file(&self) -> String {
        format!("{}_{}", self.lat, self.lon)
    }
}

/// The cities and the unit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept {
    pub cities: Vec<City>,
    pub fahrenheit: bool,
}

pub fn write(k: &Kept) -> String {
    let unit = vec!["unit".to_owned(), if k.fahrenheit { "F" } else { "C" }.to_owned()];
    let cities = k.cities.iter().map(|c| vec!["city".to_owned(), c.name.clone(), c.region.clone(), c.lat.to_string(), c.lon.to_string()]);
    to_text("weather", std::iter::once(unit).chain(cities))
}

pub fn read(text: &str) -> (Kept, Option<usize>, usize) {
    enum Row {
        Unit(bool),
        City(City),
    }
    let r: Read<Row> = from_text("weather", text, |f| match f {
        [kind, unit] if kind == "unit" && (unit == "C" || unit == "F") => Some(Row::Unit(unit == "F")),
        [kind, name, region, lat, lon] if kind == "city" && !name.is_empty() => {
            let c = City { name: name.clone(), region: region.clone(), lat: lat.parse().ok()?, lon: lon.parse().ok()? };
            is_place(c.lat, c.lon).then_some(Row::City(c))
        }
        _ => None,
    });
    let mut k = Kept::default();
    for row in r.items {
        match row {
            Row::Unit(f) => k.fahrenheit = f,
            Row::City(c) => k.cities.push(c),
        }
    }
    let count = k.cities.len();
    (k, r.bad, count)
}

fn is_place(lat: i32, lon: i32) -> bool {
    lat.abs() <= 9000 && lon.abs() <= 18000
}

fn encoded(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(b.into()),
            _ => out += &format!("%{b:02X}"),
        }
    }
    out
}

/// The address to look up a city. The names come in the language that the user wrote in.
pub fn search_address(server: &str, words: &str) -> String {
    let thai = words.chars().any(|c| ('\u{e00}'..='\u{e7f}').contains(&c));
    format!("{server}/v1/search?name={}&count=12&language={}&format=json", encoded(words.trim()), if thai { "th" } else { "en" })
}

fn degrees(hundredths: i32) -> String {
    let n = hundredths.unsigned_abs();
    format!("{}{}.{:02}", if hundredths < 0 { "-" } else { "" }, n / 100, n % 100)
}

pub fn forecast_address(server: &str, c: &City) -> String {
    format!(
        "{server}/v1/forecast?latitude={}&longitude={}&current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code,is_day\
         &hourly=temperature_2m,precipitation_probability,weather_code,is_day&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,sunrise,sunset\
         &timezone=auto&forecast_days=8",
        degrees(c.lat),
        degrees(c.lon)
    )
}

// ---- reading JSON ----

fn get(d: &Doc, i: usize, name: &str) -> Option<usize> {
    (d.node(i).kind == Kind::Object).then(|| d.inside(i).find(|c| d.name(*c).is_some_and(|n| n == name)))?
}

fn number(d: &Doc, i: usize) -> Option<f32> {
    let n: f32 = (d.node(i).kind == Kind::Number).then(|| d.raw(i).parse().ok())??;
    n.is_finite().then_some(n)
}

fn text(d: &Doc, i: usize, name: &str) -> Option<String> {
    let i = get(d, i, name)?;
    // What a server says goes on the screen: one line, and not too long.
    (d.node(i).kind == Kind::Text).then(|| d.value(i).chars().filter(|c| !c.is_control()).take(120).collect())
}

fn number_of(d: &Doc, i: usize, name: &str) -> Option<f32> {
    number(d, get(d, i, name)?)
}

/// The cities in an answer. No result at all is an answer, too.
pub fn read_cities(answer: String) -> Result<Vec<City>, String> {
    let d = Doc::read(answer).map_err(|_| "no JSON")?;
    if d.node(0).kind != Kind::Object {
        return Err("no JSON object".into());
    }
    let Some(all) = get(&d, 0, "results") else { return Ok(Vec::new()) };
    let city = |i: usize| {
        let name = text(&d, i, "name").filter(|n| !n.trim().is_empty())?;
        let place = |name| number_of(&d, i, name).map(|v| (v * 100.0).round() as i32);
        let (lat, lon) = (place("latitude")?, place("longitude")?);
        let parts = [text(&d, i, "admin1"), text(&d, i, "country")];
        let region = parts.into_iter().flatten().filter(|p| *p != name && !p.is_empty()).collect::<Vec<_>>().join(", ");
        is_place(lat, lon).then_some(City { name, region, lat, lon })
    };
    let mut found: Vec<City> = Vec::new();
    for c in d.inside(all).filter_map(city) {
        if !found.iter().any(|f| f.is_at(&c)) {
            found.push(c);
        }
    }
    Ok(found)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Now {
    pub temp: f32,
    pub feels: Option<f32>,
    pub humidity: Option<f32>,
    /// In km/h.
    pub wind: Option<f32>,
    pub code: u8,
    pub day: bool,
}

/// Temperatures are in °C, times are those of the city.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hour {
    pub date: Date,
    pub hour: u8,
    pub temp: f32,
    pub rain: Option<f32>,
    pub code: u8,
    pub day: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    pub date: Date,
    pub high: f32,
    pub low: f32,
    pub rain: Option<f32>,
    pub code: u8,
    /// `06:12`
    pub sunrise: String,
    pub sunset: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Forecast {
    /// When it came, in seconds since 1970.
    pub at: u64,
    /// The clock of the city is ahead of UTC by so many seconds.
    pub offset: i64,
    pub now: Now,
    pub hours: Vec<Hour>,
    pub days: Vec<Day>,
}

/// `2026-07-01T14:00` or `2026-07-01`
fn moment(s: &str) -> Option<(Date, u8, u8)> {
    let (date, time) = s.split_once('T').unwrap_or((s, "00:00"));
    let mut parts = date.split('-');
    let mut next = || parts.next()?.parse::<i32>().ok();
    let (y, m, d) = (next()?, next()?, next()?);
    let date = Date::new(y, m.try_into().ok()?, d.try_into().ok()?).filter(|_| (1970..=9999).contains(&y))?;
    let (h, min) = time.split_once(':')?;
    let (h, min) = (h.parse().ok().filter(|h| *h < 24)?, min.parse().ok().filter(|m| *m < 60)?);
    Some((date, h, min))
}

fn code(n: f32) -> u8 {
    n as u8
}

/// The columns of a part of the answer, such as `hourly`.
struct Table<'a> {
    d: &'a Doc,
    part: usize,
}

impl Table<'_> {
    fn column(&self, name: &str) -> Vec<usize> {
        let list = get(self.d, self.part, name).filter(|i| self.d.node(*i).kind == Kind::Array);
        list.map(|i| self.d.inside(i).take(400).collect()).unwrap_or_default()
    }

    fn numbers(&self, name: &str) -> Vec<Option<f32>> {
        self.column(name).into_iter().map(|i| number(self.d, i)).collect()
    }

    fn texts(&self, name: &str) -> Vec<String> {
        self.column(name).into_iter().map(|i| self.d.value(i).chars().take(20).collect()).collect()
    }
}

fn at(list: &[Option<f32>], i: usize) -> Option<f32> {
    list.get(i).copied().flatten()
}

impl Forecast {
    pub fn read(answer: String, came: u64) -> Result<Self, String> {
        let d = Doc::read(answer).map_err(|_| "no JSON")?;
        if let Some(reason) = text(&d, 0, "reason") {
            return Err(reason);
        }
        let now = get(&d, 0, "current").ok_or("nothing about now")?;
        let of = |name| number_of(&d, now, name);
        let now = Now {
            temp: of("temperature_2m").ok_or("no temperature")?,
            feels: of("apparent_temperature"),
            humidity: of("relative_humidity_2m"),
            wind: of("wind_speed_10m"),
            code: code(of("weather_code").unwrap_or(255.0)),
            day: of("is_day") != Some(0.0),
        };
        let offset = number_of(&d, 0, "utc_offset_seconds").unwrap_or(0.0) as i64;
        let mut hours = Vec::new();
        if let Some(part) = get(&d, 0, "hourly") {
            let t = Table { d: &d, part };
            let (temp, rain, codes, day) =
                (t.numbers("temperature_2m"), t.numbers("precipitation_probability"), t.numbers("weather_code"), t.numbers("is_day"));
            for (i, time) in t.texts("time").iter().enumerate() {
                // An hour without a temperature is left out.
                if let (Some((date, hour, _)), Some(temp)) = (moment(time), at(&temp, i)) {
                    let code = code(at(&codes, i).unwrap_or(255.0));
                    hours.push(Hour { date, hour, temp, rain: at(&rain, i), code, day: at(&day, i) != Some(0.0) });
                }
            }
        }
        let mut days = Vec::new();
        if let Some(part) = get(&d, 0, "daily") {
            let t = Table { d: &d, part };
            let (high, low) = (t.numbers("temperature_2m_max"), t.numbers("temperature_2m_min"));
            let (rain, codes) = (t.numbers("precipitation_probability_max"), t.numbers("weather_code"));
            let (rise, set) = (t.texts("sunrise"), t.texts("sunset"));
            let time = |list: &[String], i: usize| list.get(i).and_then(|s| moment(s)).map(|(_, h, m)| format!("{h:02}:{m:02}")).unwrap_or_default();
            for (i, date) in t.texts("time").iter().enumerate() {
                if let (Some((date, ..)), Some(high), Some(low)) = (moment(date), at(&high, i), at(&low, i)) {
                    let code = code(at(&codes, i).unwrap_or(255.0));
                    days.push(Day { date, high, low, rain: at(&rain, i), code, sunrise: time(&rise, i), sunset: time(&set, i) });
                }
            }
        }
        Ok(Self { at: came, offset: offset.clamp(-86400, 86400), now, hours, days })
    }

    /// The day and the hour in the city.
    fn clock(&self, now: u64) -> (i64, u8) {
        let local = now as i64 + self.offset;
        (local.div_euclid(86400), (local.rem_euclid(86400) / 3600) as u8)
    }

    /// The hours from this one on.
    pub fn next_hours(&self, now: u64) -> &[Hour] {
        let from = self.clock(now);
        let first = self.hours.iter().position(|h| (h.date.days(), h.hour) >= from).unwrap_or(self.hours.len());
        let rest = &self.hours[first..];
        &rest[..rest.len().min(HOURS)]
    }

    /// The days from today on.
    pub fn next_days(&self, now: u64) -> &[Day] {
        let today = self.clock(now).0;
        let first = self.days.iter().position(|d| d.date.days() >= today).unwrap_or(self.days.len());
        let rest = &self.days[first..];
        &rest[..rest.len().min(DAYS)]
    }

    pub fn is_today(&self, date: Date, now: u64) -> bool {
        date.days() == self.clock(now).0
    }
}

/// The answer as it is kept: when it came, and then what the service wrote.
pub fn to_file(answer: &str, came: u64) -> String {
    format!("{came}\n{answer}")
}

pub fn from_file(file: &str) -> Option<Forecast> {
    let (came, answer) = file.split_once('\n')?;
    Forecast::read(answer.to_owned(), came.parse().ok()?).ok()
}

/// What the sky does, by the WMO's code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sky {
    Clear,
    Partly,
    Clouds,
    Fog,
    Drizzle,
    Rain,
    Snow,
    Storm,
    Unknown,
}

pub fn sky(code: u8) -> (Sky, &'static str) {
    match code {
        0 => (Sky::Clear, "Clear sky"),
        1 => (Sky::Clear, "Mostly clear"),
        2 => (Sky::Partly, "Partly cloudy"),
        3 => (Sky::Clouds, "Cloudy"),
        45 | 48 => (Sky::Fog, "Fog"),
        51 | 53 | 55 => (Sky::Drizzle, "Drizzle"),
        56 | 57 => (Sky::Drizzle, "Freezing drizzle"),
        61 => (Sky::Rain, "Light rain"),
        63 => (Sky::Rain, "Rain"),
        65 => (Sky::Rain, "Heavy rain"),
        66 | 67 => (Sky::Rain, "Freezing rain"),
        71 => (Sky::Snow, "Light snow"),
        73 | 77 => (Sky::Snow, "Snow"),
        75 => (Sky::Snow, "Heavy snow"),
        80 | 81 => (Sky::Rain, "Showers"),
        82 => (Sky::Rain, "Heavy showers"),
        85 | 86 => (Sky::Snow, "Snow showers"),
        95 | 97 => (Sky::Storm, "Thunderstorm"),
        96 | 99 => (Sky::Storm, "Thunderstorm with hail"),
        _ => (Sky::Unknown, "Unknown"),
    }
}

/// `31°`
pub fn degrees_text(celsius: f32, fahrenheit: bool) -> String {
    let v = if fahrenheit { celsius * 1.8 + 32.0 } else { celsius };
    // Without this, -0.4 would be "-0".
    format!("{}°", v.clamp(-999.0, 999.0).round() as i32)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub const ANSWER: &str = include_str!("../tests/forecast.json");
    const CITIES: &str = include_str!("../tests/search.json");
    /// 2026-12-24 07:20 UTC
    const NOW: u64 = 1_798_096_800;

    fn bangkok() -> City {
        City { name: "Bangkok".into(), region: "Thailand".into(), lat: 1375, lon: 10050 }
    }

    #[test]
    fn addresses() {
        let a = search_address(PLACES, " เชียงใหม่ & ");
        assert!(a.ends_with("&count=12&language=th&format=json"), "{a}");
        assert!(a.contains("name=%E0%B9%80") && !a.contains("%20&count") && a.contains("%26"));
        assert!(search_address(PLACES, "New York").contains("name=New%20York&count=12&language=en"));
        let a = forecast_address(FORECAST, &City { lat: -5, lon: -12345, ..bangkok() });
        assert!(a.starts_with("https://api.open-meteo.com/v1/forecast?latitude=-0.05&longitude=-123.45&current="));
    }

    #[test]
    fn an_answer() {
        let f = Forecast::read(ANSWER.into(), NOW).unwrap();
        assert_eq!((f.offset, f.now.temp, f.now.code, f.now.day), (25200, 31.4, 2, true));
        let hours = f.next_hours(NOW);
        assert_eq!((hours.len(), hours[0].hour, hours[0].date), (HOURS, 14, Date::new(2026, 12, 24).unwrap()));
        let days = f.next_days(NOW);
        assert_eq!((days.len(), days[0].sunrise.as_str(), days[0].sunset.as_str()), (7, "06:38", "17:56"));
        assert!(f.is_today(days[0].date, NOW));
        // Two days later the old answer has less to say, and in a year nothing.
        assert_eq!(f.next_days(NOW + 2 * 86400).len(), 6);
        assert!(f.next_days(NOW + 400 * 86400).is_empty() && f.next_hours(NOW + 400 * 86400).is_empty());
        assert_eq!(from_file(&to_file(ANSWER, NOW)), Some(f));
    }

    #[test]
    fn found_cities() {
        let all = read_cities(CITIES.into()).unwrap();
        assert_eq!(all[0], City { name: "กรุงเทพมหานคร".into(), region: "ประเทศไทย".into(), lat: 1375, lon: 10050 });
        assert_eq!(all.len(), 2, "one is there twice, one has no place");
        assert_eq!(read_cities(r#"{"generationtime_ms":0.2}"#.into()), Ok(Vec::new()));
        assert!(read_cities("[]".into()).is_err() && read_cities("<html>".into()).is_err());
    }

    #[test]
    fn wrong_answers() {
        assert_eq!(Forecast::read(r#"{"error":true,"reason":"Latitude is wrong"}"#.into(), 0), Err("Latitude is wrong".into()));
        for s in ["", "[]", "{}", "1", r#"{"current":[]}"#, r#"{"current":{"temperature_2m":"hot"}}"#, r#"{"current":{"temperature_2m":1e999}}"#] {
            assert!(Forecast::read(s.into(), 0).is_err(), "{s}");
        }
        // Columns of different length and impossible dates.
        let odd = r#"{"current":{"temperature_2m":1},"utc_offset_seconds":1e30,"hourly":{"time":["2026-13-01T00:00","2026-01-01T99:00","2026-01-01T01:00","2026-01-01T02:00"],
            "temperature_2m":[1,2,3]},"daily":{"time":{"a":1},"temperature_2m_max":7}}"#;
        let f = Forecast::read(odd.into(), 0).unwrap();
        assert_eq!((f.hours.len(), f.days.len(), f.offset), (1, 0, 86400));
        // Cut anywhere, and with any byte changed.
        for i in (0..ANSWER.len()).step_by(7) {
            _ = Forecast::read(ANSWER[..i].into(), 0);
            let mut b = ANSWER.as_bytes().to_vec();
            b[i] = b"9-\"[}x"[i % 6];
            if let Ok(f) = Forecast::read(String::from_utf8(b).unwrap(), 0) {
                _ = (f.next_hours(NOW).len(), f.next_days(u64::MAX >> 2).len());
            }
        }
    }

    #[test]
    fn kept() {
        let k = Kept { cities: vec![bangkok(), City { name: "a\tb".into(), lat: -3385, lon: 15121, ..City::default() }], fahrenheit: true };
        assert_eq!(read(&write(&k)), (k.clone(), None, 2));
        assert_eq!(read(&write(&k).replace("1375", "99999")).0.cities.len(), 1);
    }

    #[test]
    fn units() {
        assert_eq!(degrees_text(-0.4, false), "0°");
        assert_eq!((degrees_text(31.4, false), degrees_text(100.0, true), degrees_text(-40.0, true)), ("31°".into(), "212°".into(), "-40°".into()));
    }
}
