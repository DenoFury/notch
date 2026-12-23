//! Weather for the city in settings, from Open-Meteo (no key needed), every 15 minutes.
use super::net::{enc, get_json};

#[derive(Clone, Default, Debug)]
pub struct Weather {
    pub place: String,
    pub temp: i32,
    pub high: i32,
    pub low: i32,
    pub code: i32,
    pub hours: Vec<(u32, i32)>, // hour of day, temperature
    pub sunrise: String,
    pub sunset: String,
    pub at: Option<(f64, f64)>, // latitude, longitude
    pub error: String,
}

pub fn label(code: i32) -> &'static str {
    match code {
        0 => "Clear",
        1 => "Mostly clear",
        2 => "Partly cloudy",
        3 => "Cloudy",
        45 | 48 => "Fog",
        51 | 53 | 55 => "Drizzle",
        61 | 63 => "Rain",
        65 => "Heavy rain",
        66 | 67 => "Freezing rain",
        71 | 73 | 77 => "Snow",
        75 => "Heavy snow",
        80 | 81 => "Showers",
        82 => "Heavy showers",
        85 | 86 => "Snow showers",
        95 | 96 | 99 => "Thunderstorm",
        _ => "",
    }
}

pub fn fetch(city: &str, fahrenheit: bool) -> Weather {
    let mut w = Weather::default();
    let city = city.trim();
    if city.is_empty() {
        w.error = "Add your city in settings".into();
        return w;
    }
    let r = (|| -> Result<Weather, String> {
        let g = get_json(&format!("https://geocoding-api.open-meteo.com/v1/search?count=1&name={}", enc(city)))?;
        let hit = g.get("results").and_then(|r| r.get(0)).ok_or(format!("City not found: {city}"))?;
        let (lat, lon) = (hit["latitude"].as_f64().unwrap_or(0.0), hit["longitude"].as_f64().unwrap_or(0.0));
        let unit = if fahrenheit { "&temperature_unit=fahrenheit" } else { "" };
        let d = get_json(&format!(
            "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}&current=temperature_2m,weather_code&hourly=temperature_2m&daily=temperature_2m_max,temperature_2m_min,sunrise,sunset&timezone=auto&forecast_days=2{unit}"
        ))?;
        let n = |v: &serde_json::Value| v.as_f64().unwrap_or(0.0).round() as i32;
        let mut w = Weather {
            place: hit["name"].as_str().unwrap_or(city).to_string(),
            temp: n(&d["current"]["temperature_2m"]),
            code: n(&d["current"]["weather_code"]),
            high: n(&d["daily"]["temperature_2m_max"][0]),
            low: n(&d["daily"]["temperature_2m_min"][0]),
            sunrise: d["daily"]["sunrise"][0].as_str().and_then(|t| t.get(11..16)).unwrap_or("").into(),
            sunset: d["daily"]["sunset"][0].as_str().and_then(|t| t.get(11..16)).unwrap_or("").into(),
            at: Some((lat, lon)),
            ..Default::default()
        };
        // the next few hours, every 2 hours
        let now = d["current"]["time"].as_str().unwrap_or("").to_string();
        if let (Some(times), Some(temps)) = (d["hourly"]["time"].as_array(), d["hourly"]["temperature_2m"].as_array()) {
            let start = times.iter().position(|t| t.as_str().unwrap_or("") >= &now[..now.len().min(13)]).unwrap_or(0);
            for i in (start + 1..times.len()).step_by(2).take(4) {
                let h = times[i].as_str().and_then(|t| t.get(11..13)).and_then(|h| h.parse().ok()).unwrap_or(0);
                w.hours.push((h, n(&temps[i])));
            }
        }
        Ok(w)
    })();
    r.unwrap_or_else(|e| Weather { error: if e.starts_with("City") { e } else { "Weather unavailable".into() }, ..Default::default() })
}
