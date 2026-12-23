use crate::i18n::{t_in, Lang, K};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Debug, PartialEq)]
pub struct Weather {
    pub temp: i32,
    pub feels: Option<i32>,
    pub humidity: Option<u32>,
    pub wind: Option<u32>,
    pub code: Option<u32>,
    pub min: Option<i32>,
    pub max: Option<i32>,
    pub rain: Option<u32>,
}

pub static WEATHER: Mutex<Option<Weather>> = Mutex::new(None);

// Lo que solo lee el panel del clima: aparte, para que la isla no copie la semana en cada cuadro.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Forecast {
    pub at: i64,
    pub offset: i64,
    pub day: bool,
    pub hours: Vec<Hour>,
    pub days: Vec<Day>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hour {
    pub at: i64,
    pub temp: i32,
    pub rain: Option<u32>,
    pub code: Option<u32>,
    pub day: bool,
}

// `date`: días desde 1970 en la hora del lugar.
#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    pub date: i64,
    pub min: i32,
    pub max: i32,
    pub rain: Option<u32>,
    pub code: Option<u32>,
}

pub static FORECAST: Mutex<Option<Forecast>> = Mutex::new(None);

const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;
const BLOCK_HOURS: usize = 4;
pub const BLOCKS: usize = 6;
const LIKELY: u32 = 50;
const POSSIBLE: u32 = 20;
const STALE: i64 = 2 * HOUR;

pub fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

pub fn parse_forecast(body: &str, at: i64) -> Option<Forecast> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let offset = v["utc_offset_seconds"].as_i64().filter(|o| o.abs() <= DAY)?;
    let moment = |at: Option<i64>| at.filter(|at| (0..1 << 40).contains(at));
    let (h, d) = (&v["hourly"], &v["daily"]);
    let number = |column: &serde_json::Value, i: usize| Some(column.get(i)?.as_f64()?.round() as i32);
    let count = |column: &serde_json::Value, i: usize| number(column, i).map(|n| n.max(0) as u32);
    let times = |block: &serde_json::Value| block["time"].as_array().map(|t| t.iter().map(serde_json::Value::as_i64).enumerate().collect::<Vec<_>>()).unwrap_or_default();
    let hours = times(h)
        .into_iter()
        .filter_map(|(i, at)| Some(Hour { at: moment(at)?, temp: number(&h["temperature_2m"], i)?, rain: count(&h["precipitation_probability"], i), code: count(&h["weather_code"], i), day: count(&h["is_day"], i) != Some(0) }))
        .collect();
    let days = times(d)
        .into_iter()
        .filter_map(|(i, at)| {
            // medio día de margen: con un cambio de horario en la semana, la medianoche cae a las 23 o a la 1
            let date = (moment(at)? + offset + DAY / 2).div_euclid(DAY);
            Some(Day { date, min: number(&d["temperature_2m_min"], i)?, max: number(&d["temperature_2m_max"], i)?, rain: count(&d["precipitation_probability_max"], i), code: count(&d["weather_code"], i) })
        })
        .collect();
    Some(Forecast { at, offset, day: count(&serde_json::json!([v["current"]["is_day"]]), 0) != Some(0), hours, days })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    Now,
    Hour { hour: u32, tomorrow: bool },
    Today,
    Tomorrow,
    Weekday(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rain {
    Likely { when: When, chance: u32, snow: bool },
    Low(u32),
    Dry { days: usize },
    Unknown,
}

impl Forecast {
    pub fn today(&self, now: i64) -> i64 {
        (now + self.offset).div_euclid(DAY)
    }

    pub fn hour_of(&self, at: i64) -> u32 {
        ((at + self.offset).rem_euclid(DAY) / HOUR) as u32
    }

    pub fn stale(&self, now: i64) -> bool {
        now - self.at > STALE
    }

    fn hours_ahead(&self, now: i64) -> &[Hour] {
        &self.hours[self.hours.iter().position(|h| h.at + HOUR > now).unwrap_or(self.hours.len())..]
    }

    // Cada bloque junta 4 h: la temperatura es la del comienzo; la lluvia y el estado, los peores, así un chaparrón entre columnas no se pierde.
    pub fn blocks(&self, now: i64) -> Vec<Hour> {
        self.hours_ahead(now)
            .chunks(BLOCK_HOURS)
            .take(BLOCKS)
            .filter_map(|block| Some(Hour { rain: block.iter().filter_map(|h| h.rain).max(), code: block.iter().filter_map(|h| h.code).max(), ..block.first()?.clone() }))
            .collect()
    }

    pub fn days_ahead(&self, now: i64) -> &[Day] {
        let today = self.today(now);
        &self.days[self.days.iter().position(|d| d.date >= today).unwrap_or(self.days.len())..]
    }

    pub fn rain(&self, now: i64) -> Rain {
        let (hours, days, today) = (self.hours_ahead(now), self.days_ahead(now), self.today(now));
        let snow = |code: Option<u32>| code.is_some_and(|c| kind_of(c, true) == Kind::Snow);
        if let Some((h, chance)) = hours.iter().find_map(|h| Some((h, h.rain.filter(|r| *r >= LIKELY)?))) {
            let when = if h.at <= now { When::Now } else { When::Hour { hour: self.hour_of(h.at), tomorrow: self.today(h.at) > today } };
            return Rain::Likely { when, chance, snow: snow(h.code) };
        }
        // el máximo de hoy incluye las horas que ya pasaron: con pronóstico por hora, hoy lo cuentan las horas
        let rest: Vec<&Day> = days.iter().filter(|d| hours.is_empty() || d.date > today).collect();
        if let Some((d, chance)) = rest.iter().find_map(|d| Some((d, d.rain.filter(|r| *r >= LIKELY)?))) {
            let when = match d.date - today {
                0 => When::Today,
                1 => When::Tomorrow,
                _ => When::Weekday(crate::calendar::weekday(d.date) as usize),
            };
            return Rain::Likely { when, chance, snow: snow(d.code) };
        }
        match hours.iter().filter_map(|h| h.rain).chain(rest.iter().filter_map(|d| d.rain)).max() {
            None => Rain::Unknown,
            Some(chance) if chance >= POSSIBLE => Rain::Low(chance),
            Some(_) => Rain::Dry { days: days.iter().filter(|d| d.rain.is_some()).count().max(1) },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Sun,
    Moon,
    PartSun,
    Cloud,
    Fog,
    Rain,
    Snow,
    Storm,
}

pub fn kind_of(code: u32, day: bool) -> Kind {
    match code {
        0 => if day { Kind::Sun } else { Kind::Moon },
        1 | 2 if day => Kind::PartSun,
        45 | 48 => Kind::Fog,
        51..=57 | 61..=67 | 80..=82 => Kind::Rain,
        71..=77 | 85 | 86 => Kind::Snow,
        95..=99 => Kind::Storm,
        _ => Kind::Cloud,
    }
}

pub fn parse_weather(body: &str) -> Option<Weather> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let (c, d) = (&v["current"], &v["daily"]);
    let round = |x: &serde_json::Value| x.as_f64().map(|f| f.round() as i32);
    Some(Weather {
        temp: round(&c["temperature_2m"])?,
        feels: round(&c["apparent_temperature"]),
        humidity: round(&c["relative_humidity_2m"]).map(|h| h.max(0) as u32),
        wind: round(&c["wind_speed_10m"]).map(|w| w.max(0) as u32),
        code: c["weather_code"].as_u64().map(|c| c as u32),
        min: round(&d["temperature_2m_min"][0]),
        max: round(&d["temperature_2m_max"][0]),
        rain: round(&d["precipitation_probability_max"][0]).map(|r| r.max(0) as u32),
    })
}

// Códigos WMO de Open-Meteo, agrupados.
pub fn condition(code: u32, lang: Lang) -> &'static str {
    let k = match code {
        0 => K::CondClear,
        1 | 2 => K::CondPartlyCloudy,
        3 => K::CondOvercast,
        45 | 48 => K::CondFog,
        51..=57 => K::CondDrizzle,
        61..=67 => K::CondRain,
        71..=77 => K::CondSnow,
        80..=82 => K::CondShowers,
        85 | 86 => K::CondSnowShowers,
        95..=99 => K::CondThunderstorm,
        _ => return "",
    };
    t_in(k, lang)
}

impl Weather {
    pub fn title(&self, lang: Lang) -> String {
        format!("{}°  {}", self.temp, self.code.map(|c| condition(c, lang)).unwrap_or("")).trim_end().to_string()
    }

    pub fn range(&self) -> String {
        self.min.zip(self.max).map(|(lo, hi)| format!("{lo}° / {hi}°")).unwrap_or_default()
    }

    // Dos líneas cortas: la fuente de la isla es ancha y una sola no entra en el panel.
    pub fn detail(&self, lang: Lang) -> [String; 2] {
        let join = |p: [Option<String>; 2]| p.into_iter().flatten().collect::<Vec<_>>().join("  ·  ");
        [
            join([self.feels.map(|f| format!("{} {f}°", t_in(K::Feels, lang))), self.rain.map(|r| format!("{} {r}%", t_in(K::Rain, lang)))]),
            join([self.humidity.map(|h| format!("{} {h}%", t_in(K::Humidity, lang))), self.wind.map(|w| format!("{} {w} km/h", t_in(K::Wind, lang)))]),
        ]
    }
}

// La ubicación propia (`location` en user.json) manda; la caché de YASB es el respaldo de quien ya lo tenía.
pub fn pick_coords(configured: Option<(f64, f64)>, cached: Option<(f64, f64)>) -> Option<(f64, f64)> {
    configured.or(cached).filter(|(lat, lon)| (-90.0..=90.0).contains(lat) && (-180.0..=180.0).contains(lon))
}

fn yasb_coords() -> Option<(f64, f64)> {
    let p = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("YASB").join("weather.json");
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(p).ok()?).ok()?;
    Some((v["weather"]["latitude"].as_f64()?, v["weather"]["longitude"].as_f64()?))
}

// Open-Meteo vía curl.exe (viene con Windows 11): sin dependencia HTTP ni clave; una consulta cada 30 min, cada minuto mientras falle.
pub fn spawn_weather(theme_path: PathBuf) {
    std::thread::spawn(move || loop {
        let configured = crate::theme::Theme::load(&theme_path).and_then(|t| t.location).map(|l| (l.lat, l.lon));
        let mut wait = 60;
        if let Some((lat, lon)) = pick_coords(configured, yasb_coords()) {
            let url = format!("https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}&current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code,is_day&hourly=temperature_2m,precipitation_probability,weather_code,is_day&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max&timezone=auto&timeformat=unixtime&forecast_hours=30&forecast_days=7");
            let out = std::process::Command::new("curl.exe").args(["-s", "--max-time", "10", &url]).creation_flags(CREATE_NO_WINDOW).output();
            let body = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
            if let Some(w) = parse_weather(&body) {
                *FORECAST.lock().unwrap() = parse_forecast(&body, unix_now());
                *WEATHER.lock().unwrap() = Some(w);
                wait = 1800;
            }
        }
        std::thread::sleep(Duration::from_secs(wait));
    });
}

#[derive(Clone)]
pub struct Media {
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

#[derive(Clone, Copy)]
pub enum MediaCmd {
    Prev,
    Toggle,
    Next,
}

fn media_session() -> Option<windows::Media::Control::GlobalSystemMediaTransportControlsSession> {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager as Mgr;
    Mgr::RequestAsync().ok()?.get().ok()?.GetCurrentSession().ok()
}

// Sesión multimedia actual del sistema, sonando o en pausa.
pub fn media() -> Option<Media> {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus as St;
    let s = media_session()?;
    let p = s.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
    let title = p.Title().ok()?.to_string();
    let playing = s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|st| st == St::Playing);
    (!title.is_empty()).then(|| Media { title, artist: p.Artist().map(|a| a.to_string()).unwrap_or_default(), playing })
}

pub fn media_control(cmd: MediaCmd) {
    let Some(s) = media_session() else { return };
    let _ = match cmd {
        MediaCmd::Prev => s.TrySkipPreviousAsync(),
        MediaCmd::Toggle => s.TryTogglePlayPauseAsync(),
        MediaCmd::Next => s.TrySkipNextAsync(),
    }
    .map(drop);
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str = r#"{"current":{"temperature_2m":14.5,"apparent_temperature":12.6,"relative_humidity_2m":60,"wind_speed_10m":11.7,"weather_code":2},"daily":{"temperature_2m_max":[19.2],"temperature_2m_min":[9.4],"precipitation_probability_max":[30]}}"#;

    #[test]
    fn parses_the_full_open_meteo_answer() {
        let w = parse_weather(BODY).unwrap();
        assert_eq!((w.temp, w.feels, w.humidity, w.wind, w.min, w.max, w.rain), (15, Some(13), Some(60), Some(12), Some(9), Some(19), Some(30)));
        assert_eq!(w.title(Lang::En), "15°  Partly cloudy");
        assert_eq!(w.title(Lang::Es), "15°  Algo nublado");
        assert_eq!(w.range(), "9° / 19°");
        assert_eq!(w.detail(Lang::En), ["Feels 13°  ·  Rain 30%".to_string(), "Humidity 60%  ·  Wind 12 km/h".to_string()]);
        assert_eq!(w.detail(Lang::Es), ["Sensación 13°  ·  Lluvia 30%".to_string(), "Humedad 60%  ·  Viento 12 km/h".to_string()]);
    }

    #[test]
    fn tolerates_missing_optional_fields_and_rejects_garbage() {
        let w = parse_weather(r#"{"current":{"temperature_2m":3.0}}"#).unwrap();
        assert_eq!((w.title(Lang::En).as_str(), w.range().as_str(), w.detail(Lang::En)), ("3°", "", [String::new(), String::new()]));
        assert!(parse_weather("{}").is_none());
        assert!(parse_weather("no json").is_none());
    }

    // Respuesta real de Open-Meteo con el lugar borrado: miércoles 23/12/2026 15:30 en UTC+8.
    const FULL: &str = include_str!("fixtures/forecast.json");
    const FULL_NOW: i64 = 1_798_011_000;

    fn full() -> Forecast {
        parse_forecast(FULL, FULL_NOW).unwrap()
    }

    #[test]
    fn a_real_answer_gives_the_week_and_the_hours_ahead() {
        let f = full();
        assert_eq!((f.hours.len(), f.days.len(), f.offset, f.day), (30, 7, 28_800, true));
        assert_eq!(parse_weather(FULL).unwrap().temp, 28);
        let days: Vec<u32> = f.days_ahead(FULL_NOW).iter().map(|d| crate::calendar::weekday(d.date)).collect();
        assert_eq!((f.today(FULL_NOW), days), (f.days[0].date, vec![2, 3, 4, 5, 6, 0, 1]));
        let blocks = f.blocks(FULL_NOW);
        assert_eq!(blocks.iter().map(|b| f.hour_of(b.at)).collect::<Vec<_>>(), [15, 19, 23, 3, 7, 11]);
        assert_eq!((blocks[0].temp, blocks[0].rain, blocks[0].code), (28, Some(100), Some(81)));
        assert_eq!((blocks[1].rain, blocks[1].day), (Some(100), true));
    }

    #[test]
    fn old_data_drops_the_hours_and_days_that_already_passed() {
        let f = full();
        let later = FULL_NOW + 3 * HOUR;
        assert_eq!((f.hour_of(f.blocks(later)[0].at), f.stale(later), f.stale(FULL_NOW + HOUR)), (18, true, false));
        assert_eq!(f.days_ahead(FULL_NOW + 2 * DAY).len(), 5);
        let gone = FULL_NOW + 30 * DAY;
        assert!(f.blocks(gone).is_empty() && f.days_ahead(gone).is_empty());
        assert_eq!(f.rain(gone), Rain::Unknown);
    }

    #[test]
    fn missing_or_broken_answers_never_panic() {
        assert_eq!(parse_forecast(r#"{"error":true,"reason":"x"}"#, 0), None);
        assert_eq!(parse_forecast("<html>", 0), None);
        let no_hours = parse_forecast(r#"{"utc_offset_seconds":0,"daily":{"time":[0,86400],"temperature_2m_min":[1,2],"temperature_2m_max":[3,4],"precipitation_probability_max":[null,60]}}"#, 0).unwrap();
        assert_eq!((no_hours.hours.len(), no_hours.days.len(), no_hours.days[0].rain, no_hours.day), (0, 2, None, true));
        assert_eq!(no_hours.rain(0), Rain::Likely { when: When::Tomorrow, chance: 60, snow: false });
        let holes = parse_forecast(r#"{"utc_offset_seconds":0,"hourly":{"time":[0,"x",7200,9223372036854775807],"temperature_2m":[1,2,null,4]},"daily":{"time":[9223372036854775807,null],"temperature_2m_min":[1],"temperature_2m_max":"x"}}"#, 0).unwrap();
        assert_eq!((holes.hours.len(), holes.days.len()), (1, 0));
    }

    fn dry(hours: usize, days: usize) -> Forecast {
        Forecast {
            hours: (0..hours as i64).map(|i| Hour { at: i * HOUR, temp: 20, rain: Some(0), code: Some(0), day: true }).collect(),
            days: (0..days as i64).map(|date| Day { date, min: 10, max: 20, rain: Some(0), code: Some(0) }).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn the_verdict_says_when_it_rains() {
        let likely = |when, chance| Rain::Likely { when, chance, snow: false };
        assert_eq!(dry(30, 7).rain(0), Rain::Dry { days: 7 });
        let mut f = dry(30, 7);
        f.days[0].rain = Some(90);
        assert_eq!(f.rain(0), Rain::Dry { days: 7 }, "ya llovió hoy: las horas que quedan mandan");
        f.days[3].rain = Some(60);
        assert_eq!(f.rain(0), likely(When::Weekday(6), 60), "1970-01-04 fue domingo");
        f.hours[27].rain = Some(55);
        assert_eq!(f.rain(0), likely(When::Hour { hour: 3, tomorrow: true }, 55));
        f.hours[5].rain = Some(70);
        assert_eq!(f.rain(0), likely(When::Hour { hour: 5, tomorrow: false }, 70));
        f.hours[0].rain = Some(80);
        assert_eq!(f.rain(60), likely(When::Now, 80));
        let mut f = dry(30, 7);
        f.days[2].rain = Some(45);
        assert_eq!(f.rain(0), Rain::Low(45));
        f.days[2] = Day { rain: Some(80), code: Some(73), ..f.days[2].clone() };
        assert_eq!(f.rain(0), Rain::Likely { when: When::Weekday(5), chance: 80, snow: true });
        let mut f = dry(0, 1);
        f.days[0].rain = Some(50);
        assert_eq!(f.rain(0), likely(When::Today, 50));
        f.days[0].rain = None;
        assert_eq!(f.rain(0), Rain::Unknown, "sin dato no es lo mismo que sin lluvia");
    }

    #[test]
    fn every_code_with_a_name_has_its_icon() {
        for code in (0..=99).filter(|c| !condition(*c, Lang::En).is_empty() && *c != 3) {
            assert_ne!(kind_of(code, true), Kind::Cloud, "{code}");
        }
        assert_eq!((kind_of(3, true), kind_of(0, false), kind_of(2, false), kind_of(1000, true)), (Kind::Cloud, Kind::Moon, Kind::Cloud, Kind::Cloud));
    }

    #[test]
    fn own_location_beats_the_yasb_cache_and_is_range_checked() {
        assert_eq!(pick_coords(Some((1.0, 2.0)), Some((3.0, 4.0))), Some((1.0, 2.0)));
        assert_eq!(pick_coords(None, Some((3.0, 4.0))), Some((3.0, 4.0)));
        assert_eq!(pick_coords(None, None), None);
        assert_eq!(pick_coords(Some((95.0, 0.0)), None), None);
    }
}
