use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize, Clone)]
pub struct Theme {
    pub background: String,
    pub opacity: f32,
    pub foreground: String,
    pub accent: String,
    #[serde(default)]
    pub urgent: Option<String>,
    pub muted: String,
    pub font_family: String,
    pub font_size: i32,
    pub position: String,
    #[serde(default)]
    pub dock: bool,
    #[serde(default)]
    pub dock_hide: bool,
    // Solo se ve en los workspaces floating; en los demás se esconde como `dock_hide`.
    #[serde(default)]
    pub dock_auto: bool,
    #[serde(default)]
    pub hide_native_taskbar: bool,
    // Monitor del cluster de sistema: `primary`, `off` o la posición 1-based del monitor.
    #[serde(default = "d_cluster")]
    pub cluster_monitor: String,
    #[serde(default = "d_icon")]
    pub dock_icon: i32,
    #[serde(default = "d_radius")]
    pub dock_radius: i32,
    #[serde(default = "d_gap")]
    pub dock_gap: i32,
    #[serde(default)]
    pub dock_opacity: Option<f32>,
    #[serde(default = "on")]
    pub dock_motion: bool,
    #[serde(default = "on")]
    pub pet: bool,
    #[serde(default = "one", deserialize_with = "factor")]
    pub ui_density: f32,
    #[serde(default = "one", deserialize_with = "factor")]
    pub ui_radius: f32,
    #[serde(default = "one", deserialize_with = "factor")]
    pub ui_motion: f32,
    #[serde(default)]
    pub location: Option<Location>,
    #[serde(default, deserialize_with = "urls")]
    pub calendar: Vec<String>,
    #[serde(default, deserialize_with = "clocks")]
    pub clocks: Vec<ClockCfg>,
}

#[derive(Deserialize, Clone)]
pub struct ClockCfg {
    pub city: String,
    pub tz: String,
}

// Las entradas mal formadas se descartan una por una: un error de tipeo no invalida el theme.
fn clocks<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<ClockCfg>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::Array(a) => a.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect(),
        _ => Vec::new(),
    })
}

#[derive(Deserialize, Clone, Copy)]
pub struct Location {
    pub lat: f64,
    pub lon: f64,
}

// Una URL suelta o una lista; cualquier otra cosa se ignora en vez de invalidar todo el theme.
fn urls<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s) => vec![s],
        serde_json::Value::Array(a) => a.into_iter().filter_map(|v| v.as_str().map(String::from)).collect(),
        _ => Vec::new(),
    })
}

fn one() -> f32 {
    1.0
}

// un tipo equivocado deja el valor de fábrica en vez de invalidar todo el theme
fn factor<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    Ok(serde_json::Value::deserialize(d)?.as_f64().map_or(1.0, |v| v as f32))
}

fn on() -> bool {
    true
}

fn d_icon() -> i32 {
    24
}

fn d_radius() -> i32 {
    16
}

fn d_cluster() -> String {
    "primary".into()
}

fn d_gap() -> i32 {
    4
}

impl Default for Theme {
    fn default() -> Self {
        let mut theme = Self::dark();
        if system_prefers_light() {
            theme.background = "#eff1f5".into();
            theme.foreground = "#4c4f69".into();
            theme.accent = "#1e66f5".into();
            theme.muted = "#8c8fa1".into();
        }
        theme
    }
}

// Sin theme.json válido la shell sigue el modo de apps de Windows; los colores se cambian con un theme o con user.json.
fn system_prefers_light() -> bool {
    use windows::{core::w, Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD}};
    let (mut value, mut len) = (0u32, 4u32);
    // SAFETY: lectura de un DWORD en un buffer de 4 bytes propio
    let rc = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"), w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some(&mut value as *mut u32 as *mut _), Some(&mut len)) };
    rc.is_ok() && value == 1
}

impl Theme {
    fn dark() -> Self {
        Theme {
            background: "#1a1b26".into(),
            opacity: 1.0,
            foreground: "#c0caf5".into(),
            accent: "#7aa2f7".into(),
            urgent: None,
            muted: "#565f89".into(),
            font_family: "Segoe UI".into(),
            font_size: 13,
            position: "top".into(),
            dock: false,
            dock_hide: false,
            dock_auto: false,
            hide_native_taskbar: false,
            cluster_monitor: d_cluster(),
            dock_icon: d_icon(),
            dock_radius: d_radius(),
            dock_gap: d_gap(),
            dock_opacity: None,
            dock_motion: true,
            pet: true,
            ui_density: 1.0,
            ui_radius: 1.0,
            ui_motion: 1.0,
            location: None,
            calendar: Vec::new(),
            clocks: Vec::new(),
        }
    }
}

impl Theme {
    // `user.json` junto al generado pisa claves sueltas y nunca lo toca `theme set`.
    pub fn load(path: &Path) -> Option<Theme> {
        let mut base: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
        if let Some(over) = std::fs::read_to_string(user_path(path)).ok().and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()) {
            merge(&mut base, over);
        }
        serde_json::from_value(base).ok()
    }

    pub fn stamp(path: &Path) -> Option<std::time::SystemTime> {
        let m = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        m(path).max(m(&user_path(path)))
    }
}

fn user_path(path: &Path) -> std::path::PathBuf {
    path.with_file_name("user.json")
}

fn merge(base: &mut serde_json::Value, over: serde_json::Value) {
    if let (Some(b), serde_json::Value::Object(o)) = (base.as_object_mut(), over) {
        b.extend(o);
    }
}

pub fn contrasting_color(color: (u8, u8, u8)) -> (u8, u8, u8) {
    let linear = |value: u8| {
        let c = value as f64 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let luminance = 0.2126 * linear(color.0) + 0.7152 * linear(color.1) + 0.0722 * linear(color.2);
    if luminance > 0.179 { (0, 0, 0) } else { (255, 255, 255) }
}

pub fn rgb(hex: &str) -> (u8, u8, u8) {
    let h = hex.trim_start_matches('#');
    let p = |i: usize| h.get(i..i + 2).and_then(|s| u8::from_str_radix(s, 16).ok()).unwrap_or(0);
    (p(0), p(2), p(4))
}

#[cfg(test)]
#[path = "theme_urgent_tests.rs"]
mod urgent_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_and_falls_back_to_zero() {
        assert_eq!(rgb("#7aa2f7"), (0x7a, 0xa2, 0xf7));
        assert_eq!(rgb("zz"), (0, 0, 0));
    }

    #[test]
    fn user_json_overrides_single_keys() {
        let d = std::env::temp_dir().join("ws-theme-override");
        std::fs::create_dir_all(&d).unwrap();
        let base = r##"{"background":"#000000","opacity":1.0,"foreground":"#ffffff","accent":"#ff0000","muted":"#111111","font_family":"A","font_size":12,"position":"top"}"##;
        std::fs::write(d.join("theme.json"), base).unwrap();
        std::fs::write(d.join("user.json"), r#"{"font_size":16,"position":"bottom"}"#).unwrap();
        let t = Theme::load(&d.join("theme.json")).unwrap();
        assert_eq!((t.font_size, t.position.as_str(), t.accent.as_str()), (16, "bottom", "#ff0000"));
    }

    #[test]
    fn loads_the_generated_file_shape() {
        let json = r##"{"_managed":"x","v":1,"background":"#000000","opacity":0.72,"foreground":"#ffffff","accent":"#ff0000","muted":"#111111","font_family":"JetBrainsMono Nerd Font","font_size":12,"position":"top"}"##;
        let t: Theme = serde_json::from_str(json).unwrap();
        assert_eq!(t.font_size, 12);
        assert_eq!(t.position, "top");
        assert!(t.pet);
    }

    #[test]
    fn user_json_can_set_the_weather_location() {
        let d = std::env::temp_dir().join("ws-theme-location");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("theme.json"), r##"{"background":"#000000","opacity":1.0,"foreground":"#ffffff","accent":"#ff0000","muted":"#111111","font_family":"A","font_size":12,"position":"top"}"##).unwrap();
        assert!(Theme::load(&d.join("theme.json")).unwrap().location.is_none());
        std::fs::write(d.join("user.json"), r#"{"location":{"lat":-34.6,"lon":-58.4}}"#).unwrap();
        let l = Theme::load(&d.join("theme.json")).unwrap().location.unwrap();
        assert_eq!((l.lat, l.lon), (-34.6, -58.4));
    }

    #[test]
    fn a_malformed_calendar_never_invalidates_the_theme() {
        let base = r##"{"background":"#000000","opacity":1.0,"foreground":"#ffffff","accent":"#ff0000","muted":"#111111","font_family":"A","font_size":12,"position":"top","calendar":CAL}"##;
        for (cal, want) in [(r#""https://a/b.ics""#, 1), (r#"["https://a","https://b"]"#, 2), ("42", 0), (r#"[1,"https://a"]"#, 1)] {
            let t: Theme = serde_json::from_str(&base.replace("CAL", cal)).unwrap();
            assert_eq!(t.calendar.len(), want, "{cal}");
        }
    }

    #[test]
    fn a_mistyped_ui_factor_keeps_the_theme() {
        let json = r##"{"background":"#000000","opacity":1.0,"foreground":"#ffffff","accent":"#ff0000","muted":"#111111","font_family":"A","font_size":12,"position":"top","ui_density":"big","ui_radius":0.5}"##;
        let t: Theme = serde_json::from_str(json).unwrap();
        assert_eq!((t.ui_density, t.ui_radius, t.ui_motion), (1.0, 0.5, 1.0));
    }

    #[test]
    fn user_json_can_turn_the_pet_off() {
        let d = std::env::temp_dir().join("ws-theme-pet");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("theme.json"), r##"{"background":"#000000","opacity":1.0,"foreground":"#ffffff","accent":"#ff0000","muted":"#111111","font_family":"A","font_size":12,"position":"top"}"##).unwrap();
        std::fs::write(d.join("user.json"), r#"{"pet":false}"#).unwrap();
        assert!(!Theme::load(&d.join("theme.json")).unwrap().pet);
    }
}
