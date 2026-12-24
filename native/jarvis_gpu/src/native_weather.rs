//! Pure-Rust native Apple Weather data engine (zero Python):
//! Fetches live current conditions, UV, Wind, High/Low, Sunrise/Sunset, 8 hourly forecast slots,
//! and automatic incoming Rain Alerts from `wttr.in` every 15 minutes.

#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WeatherKind {
    #[default]
    Sun,
    Cloud,
    Rain,
}

#[derive(Clone, Debug, Default)]
pub struct HourlySlot {
    pub label: String,
    pub temp_c: i32,
    pub rain_pct: i32,
    pub kind: WeatherKind,
}

#[derive(Clone, Debug, Default)]
pub struct WeatherInfo {
    pub ok: bool,
    pub city: String,
    pub temp_c: i32,
    pub feels_c: i32,
    pub high_c: i32,
    pub low_c: i32,
    pub humidity: i32,
    pub uv_index: i32,
    pub wind_kmph: i32,
    pub sunrise: String,
    pub sunset: String,
    pub desc: String,
    pub kind: WeatherKind,
    pub hourly: Vec<HourlySlot>,
    pub rain_alert: Option<String>,
}

pub struct WeatherWatcher {
    state: Arc<Mutex<WeatherInfo>>,
    city: Arc<Mutex<String>>,
}

impl WeatherWatcher {
    pub fn start(initial_city: String) -> Self {
        let state = Arc::new(Mutex::new(WeatherInfo::default()));
        let city = Arc::new(Mutex::new(initial_city));
        let bg = Arc::clone(&state);
        let bg_city = Arc::clone(&city);
        thread::spawn(move || loop {
            let query = bg_city.lock().map(|g| g.clone()).unwrap_or_default();
            let wait = if let Some(info) = fetch(&query) {
                if let Ok(mut g) = bg.lock() {
                    *g = info;
                }
                900
            } else {
                45
            };
            thread::sleep(Duration::from_secs(wait));
        });
        Self { state, city }
    }

    pub fn set_city(&self, new_city: String) {
        if let Ok(mut g) = self.city.lock() {
            *g = new_city.clone();
        }
        let bg = Arc::clone(&self.state);
        thread::spawn(move || {
            if let Some(info) = fetch(&new_city) {
                if let Ok(mut g) = bg.lock() {
                    *g = info;
                }
            }
        });
    }

    pub fn snapshot(&self) -> WeatherInfo {
        self.state.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

fn classify_desc(desc: &str) -> WeatherKind {
    let low = desc.to_lowercase();
    if ["rain", "drizzle", "shower", "thunder", "sleet", "storm"]
        .iter()
        .any(|k| low.contains(k))
    {
        WeatherKind::Rain
    } else if ["cloud", "overcast", "mist", "fog", "snow", "haze", "smoke"]
        .iter()
        .any(|k| low.contains(k))
    {
        WeatherKind::Cloud
    } else {
        WeatherKind::Sun
    }
}

fn format_wttr_hour(raw: &str) -> String {
    let h = raw.parse::<i32>().unwrap_or(0) / 100;
    match h {
        0 => "12AM".into(),
        1..=11 => format!("{h}AM"),
        12 => "12PM".into(),
        13..=23 => format!("{}PM", h - 12),
        _ => "Now".into(),
    }
}

fn fetch(city_q: &str) -> Option<WeatherInfo> {
    let addr = "wttr.in:80".to_socket_addrs().ok()?.next()?;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(8))).ok()?;
    s.set_write_timeout(Some(Duration::from_secs(5))).ok()?;
    let enc_city: String = city_q
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == ' ' || *c == '-' || *c == ',')
        .collect::<String>()
        .replace(' ', "+");
    let path = if enc_city.is_empty() {
        "/?format=j1".to_string()
    } else {
        format!("/{enc_city}?format=j1")
    };
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: wttr.in\r\nUser-Agent: curl/8.0\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
    );
    s.write_all(req.as_bytes()).ok()?;

    let mut raw = Vec::with_capacity(49152);
    s.read_to_end(&mut raw).ok()?;
    let sep = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&raw[..sep]).to_ascii_lowercase();
    let mut body = raw[sep + 4..].to_vec();
    if head.contains("transfer-encoding: chunked") {
        body = dechunk(&body)?;
    }
    let v: serde_json::Value = serde_json::from_slice(&body).ok()?;
    let cur = v.get("current_condition")?.get(0)?;
    let geti = |obj: &serde_json::Value, k: &str| -> i32 {
        obj.get(k)
            .and_then(|x| x.as_str())
            .and_then(|x| x.parse::<i32>().ok())
            .unwrap_or(0)
    };
    let desc = cur
        .get("weatherDesc")
        .and_then(|d| d.get(0))
        .and_then(|d| d.get("value"))
        .and_then(|d| d.as_str())
        .unwrap_or("Clear")
        .to_string();
    let city = v
        .get("nearest_area")
        .and_then(|a| a.get(0))
        .and_then(|a| a.get("areaName"))
        .and_then(|a| a.get(0))
        .and_then(|a| a.get("value"))
        .and_then(|a| a.as_str())
        .unwrap_or("Local")
        .to_string();

    let temp_c = geti(cur, "temp_C");
    let feels_c = geti(cur, "FeelsLikeC");
    let humidity = geti(cur, "humidity");
    let uv_index = geti(cur, "uvIndex");
    let wind_kmph = geti(cur, "windspeedKmph");
    let kind = classify_desc(&desc);

    let today = v.get("weather").and_then(|w| w.get(0));
    let high_c = today.map(|d| geti(d, "maxtempC")).unwrap_or(temp_c + 3);
    let low_c = today.map(|d| geti(d, "mintempC")).unwrap_or(temp_c - 4);
    let astro = today.and_then(|d| d.get("astronomy")).and_then(|a| a.get(0));
    let sunrise = astro
        .and_then(|a| a.get("sunrise"))
        .and_then(|x| x.as_str())
        .unwrap_or("06:15 AM")
        .to_string();
    let sunset = astro
        .and_then(|a| a.get("sunset"))
        .and_then(|x| x.as_str())
        .unwrap_or("05:30 PM")
        .to_string();

    let mut hourly: Vec<HourlySlot> = Vec::with_capacity(8);
    hourly.push(HourlySlot {
        label: "Now".into(),
        temp_c,
        rain_pct: 0,
        kind,
    });
    let mut rain_alert: Option<String> = None;
    if let Some(arr) = today.and_then(|d| d.get("hourly")).and_then(|h| h.as_array()) {
        for slot in arr.iter().take(7) {
            let t_raw = slot.get("time").and_then(|x| x.as_str()).unwrap_or("0");
            let t_c = geti(slot, "tempC");
            let r_pct = geti(slot, "chanceofrain");
            let h_desc = slot
                .get("weatherDesc")
                .and_then(|d| d.get(0))
                .and_then(|d| d.get("value"))
                .and_then(|d| d.as_str())
                .unwrap_or("");
            let lbl = format_wttr_hour(t_raw);
            if rain_alert.is_none() && r_pct >= 55 {
                rain_alert = Some(format!("Rain expected around {lbl} ({r_pct}%)"));
            }
            hourly.push(HourlySlot {
                label: lbl,
                temp_c: t_c,
                rain_pct: r_pct,
                kind: classify_desc(h_desc),
            });
        }
    }

    Some(WeatherInfo {
        ok: true,
        city,
        temp_c,
        feels_c,
        high_c,
        low_c,
        humidity,
        uv_index,
        wind_kmph,
        sunrise,
        sunset,
        desc,
        kind,
        hourly,
        rain_alert,
    })
}

fn dechunk(mut data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    while !data.is_empty() {
        let crlf = data.windows(2).position(|w| w == b"\r\n")?;
        let size_str = std::str::from_utf8(&data[..crlf]).ok()?.split(';').next()?.trim();
        let size = usize::from_str_radix(size_str, 16).ok()?;
        data = &data[crlf + 2..];
        if size == 0 {
            break;
        }
        if data.len() < size + 2 {
            break;
        }
        out.extend_from_slice(&data[..size]);
        data = &data[size + 2..];
    }
    Some(out)
}
