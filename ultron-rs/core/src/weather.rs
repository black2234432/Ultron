//! Live weather from Open-Meteo (free, no account, no API key). Port of app/weather.py.
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const API: &str = "https://api.open-meteo.com/v1/forecast";
const GEO: &str = "https://geocoding-api.open-meteo.com/v1/search";

pub fn wmo(code: i64) -> (&'static str, &'static str) {
    match code {
        0 => ("Clear sky", "Ciel dégagé"),
        1 => ("Mainly clear", "Plutôt dégagé"),
        2 => ("Partly cloudy", "Partiellement nuageux"),
        3 => ("Overcast", "Couvert"),
        45 | 48 => ("Fog", "Brouillard"),
        51 => ("Light drizzle", "Bruine légère"),
        53 => ("Drizzle", "Bruine"),
        55 => ("Heavy drizzle", "Forte bruine"),
        61 => ("Light rain", "Pluie légère"),
        63 => ("Rain", "Pluie"),
        65 => ("Heavy rain", "Forte pluie"),
        66 | 67 => ("Freezing rain", "Pluie verglaçante"),
        71 => ("Light snow", "Neige légère"),
        73 => ("Snow", "Neige"),
        75 => ("Heavy snow", "Forte neige"),
        80 | 81 => ("Rain showers", "Averses"),
        82 => ("Violent showers", "Fortes averses"),
        95 | 96 | 99 => ("Thunderstorm", "Orage"),
        _ => ("—", "—"),
    }
}

#[derive(Clone, Debug)]
pub struct City {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
}

/// Open-Meteo's answer for one place -> the card's fields (same keys as the Python version).
pub fn parse(name: &str, d: &Value) -> Option<Value> {
    let cur = &d["current"];
    let daily = &d["daily"];
    let code = cur["weather_code"].as_i64().unwrap_or(0);
    let tcode = daily["weather_code"][1].as_i64().unwrap_or(code);
    let r = |v: &Value| v.as_f64().map(|x| x.round() as i64);
    Some(json!({
        "name": name,
        "temp": r(&cur["temperature_2m"])?,
        "humidity": cur["relative_humidity_2m"],
        "wind": r(&cur["wind_speed_10m"]).unwrap_or(0),
        "code": code,
        "desc_en": wmo(code).0, "desc_fr": wmo(code).1,
        "tomorrow_min": r(&daily["temperature_2m_min"][1])?,
        "tomorrow_max": r(&daily["temperature_2m_max"][1])?,
        "tomorrow_en": wmo(tcode).0, "tomorrow_fr": wmo(tcode).1,
    }))
}

fn plain(s: &str) -> String {
    // "Salé" == "sale": drop accents, lower case
    s.chars().map(|c| match c {
        'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' => 'e',
        'à' | 'â' | 'ä' | 'À' => 'a',
        'î' | 'ï' => 'i',
        'ô' | 'ö' => 'o',
        'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        c => c,
    }).collect::<String>().to_lowercase().trim().to_string()
}

#[derive(Default)]
struct Data {
    cities: Vec<Value>,
    updated: f64,
    error: Option<String>,
}

pub struct Weather {
    cities: Vec<City>,
    refresh: Duration,
    data: Mutex<Data>,
    http: reqwest::blocking::Client,
}

impl Weather {
    pub fn new(cities: Vec<City>, refresh_minutes: u64) -> Arc<Self> {
        Arc::new(Self {
            cities,
            refresh: Duration::from_secs(refresh_minutes.max(1) * 60),
            data: Mutex::new(Data::default()),
            http: reqwest::blocking::Client::builder().timeout(Duration::from_secs(8)).build().unwrap(),
        })
    }

    pub fn start(self: &Arc<Self>) {
        let me = self.clone();
        std::thread::Builder::new().name("weather".into()).spawn(move || loop {
            me.update();
            let wait = if me.data.lock().error.is_some() { Duration::from_secs(120) } else { me.refresh };
            std::thread::sleep(wait);
        }).ok();
    }

    pub fn update(&self) {
        let res: anyhow::Result<Vec<Value>> = self.cities.iter().map(|c| self.fetch(c)).collect();
        let mut d = self.data.lock();
        match res {
            Ok(v) => {
                d.cities = v;
                d.updated = crate::storage::now();
                d.error = None;
            }
            Err(e) => d.error = Some(e.to_string()),
        }
    }

    pub fn fetch(&self, c: &City) -> anyhow::Result<Value> {
        let d: Value = self.http.get(API).query(&[
            ("latitude", c.lat.to_string()), ("longitude", c.lon.to_string()),
            ("current", "temperature_2m,relative_humidity_2m,weather_code,wind_speed_10m".into()),
            ("daily", "temperature_2m_max,temperature_2m_min,weather_code".into()),
            ("forecast_days", "2".into()), ("timezone", "auto".into()),
        ]).send()?.error_for_status()?.json()?;
        parse(&c.name, &d).ok_or_else(|| anyhow::anyhow!("unexpected weather answer"))
    }

    /// Weather for any town: a known card, else Open-Meteo's geocoder then a fetch.
    pub fn lookup(&self, place: &str, lang: &str) -> anyhow::Result<Option<Value>> {
        if let Some(c) = self.find(place) {
            return Ok(Some(c));
        }
        let d: Value = self.http.get(GEO)
            .query(&[("name", place.trim()), ("count", "1"), ("language", lang), ("format", "json")])
            .send()?.error_for_status()?.json()?;
        let Some(h) = d["results"].get(0) else { return Ok(None) };
        let city = City {
            name: h["name"].as_str().unwrap_or(place).into(),
            lat: h["latitude"].as_f64().unwrap_or_default(),
            lon: h["longitude"].as_f64().unwrap_or_default(),
        };
        self.fetch(&city).map(Some)
    }

    pub fn find(&self, place: &str) -> Option<Value> {
        self.data.lock().cities.iter()
            .find(|c| plain(c["name"].as_str().unwrap_or("")) == plain(place)).cloned()
    }

    pub fn snapshot(&self) -> Value {
        let d = self.data.lock();
        json!({"cities": d.cities, "updated": d.updated, "error": d.error})
    }

    /// For tests and the offline demo.
    pub fn set_cities(&self, cities: Vec<Value>) {
        self.data.lock().cities = cities;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_open_meteo() {
        let d = json!({"current": {"temperature_2m": 16.6, "relative_humidity_2m": 72, "weather_code": 2, "wind_speed_10m": 13.6},
                       "daily": {"temperature_2m_max": [18.0, 19.4], "temperature_2m_min": [9.0, 10.2], "weather_code": [2, 61]}});
        let c = parse("Rabat", &d).unwrap();
        assert_eq!(c["temp"], 17);
        assert_eq!(c["desc_fr"], "Partiellement nuageux");
        assert_eq!(c["tomorrow_max"], 19);
        assert_eq!(c["tomorrow_en"], "Light rain");
        let w = Weather::new(vec![], 15);
        w.set_cities(vec![c]);
        assert!(w.find("rabat").is_some());
        assert_eq!(plain("Salé"), "sale");
    }
}
