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
    #[serde(default)]
    pub warning: Option<String>,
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
    // `country` y `sources`, sin validar: los lee `news_model`
    #[serde(default)]
    pub news: serde_json::Value,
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
        theme.with_readable_muted()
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
            warning: None,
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
            news: serde_json::Value::Null,
            clocks: Vec::new(),
        }
    }
}

impl Theme {
    // `user.json` junto al generado pisa claves sueltas y nunca lo toca `theme set`.
    pub fn load(path: &Path) -> Option<Theme> {
        let mut base: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
        let mut chosen = false;
        if let Some(over) = std::fs::read_to_string(user_path(path)).ok().and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()) {
            chosen = over.get("muted").is_some();
            merge(&mut base, over);
        }
        let theme: Theme = serde_json::from_value(base).ok()?;
        // un `muted` puesto a mano en user.json se respeta tal cual
        Some(if chosen { theme } else { theme.with_readable_muted() })
    }

    // `muted` es texto secundario y varios themes traen un color8 que se pierde contra el fondo.
    pub(crate) fn with_readable_muted(mut self) -> Theme {
        let (r, g, b) = readable(rgb(&self.muted), &[rgb(&self.background)], 4.5);
        self.muted = format!("#{r:02x}{g:02x}{b:02x}");
        self
    }

    // Señales de aviso y de error: tienen que verse contra el fondo del theme (3:1, son íconos).
    pub fn warning(&self) -> (u8, u8, u8) {
        self.signal(&self.warning, (255, 190, 70))
    }

    pub fn error(&self) -> (u8, u8, u8) {
        self.signal(&self.urgent, (255, 100, 100))
    }

    fn signal(&self, color: &Option<String>, default: (u8, u8, u8)) -> (u8, u8, u8) {
        readable(color.as_deref().map_or(default, rgb), &[rgb(&self.background)], 3.0)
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

fn luminance((r, g, b): (u8, u8, u8)) -> f64 {
    let linear = |value: u8| {
        let c = value as f64 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

// Relación de contraste de WCAG, de 1 a 21.
pub fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub fn mix(a: (u8, u8, u8), b: (u8, u8, u8), amount: f32) -> (u8, u8, u8) {
    let m = |a: u8, b: u8| (a as f32 * amount + b as f32 * (1.0 - amount)).round() as u8;
    (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

// Acerca `color` a blanco o negro lo justo para llegar a `min` contra todos los fondos.
pub fn readable(color: (u8, u8, u8), grounds: &[(u8, u8, u8)], min: f64) -> (u8, u8, u8) {
    let worst = |c| grounds.iter().map(|g| contrast(c, *g)).fold(f64::MAX, f64::min);
    let end = if worst((255, 255, 255)) >= worst((0, 0, 0)) { (255, 255, 255) } else { (0, 0, 0) };
    (0..=20).map(|step| mix(end, color, step as f32 / 20.0)).find(|c| worst(*c) >= min).unwrap_or(end)
}

// Cuánto se tiñe una fila con `tint` sin que `text` baje de 4,5:1; nunca menos de lo que hace falta para verla.
pub fn highlight(tint: (u8, u8, u8), ground: (u8, u8, u8), text: (u8, u8, u8)) -> f32 {
    (12..=30).rev().map(|n| n as f32 / 100.0).find(|a| contrast(text, mix(tint, ground, *a)) >= 4.5).unwrap_or(0.12)
}

pub fn contrasting_color(color: (u8, u8, u8)) -> (u8, u8, u8) {
    if luminance(color) > 0.179 { (0, 0, 0) } else { (255, 255, 255) }
}

pub fn rgb(hex: &str) -> (u8, u8, u8) {
    let h = hex.trim_start_matches('#');
    let p = |i: usize| h.get(i..i + 2).and_then(|s| u8::from_str_radix(s, 16).ok()).unwrap_or(0);
    (p(0), p(2), p(4))
}

#[cfg(test)]
#[path = "theme_urgent_tests.rs"]
mod urgent_tests;

/// Theme incluido, armado desde su theme.toml.
#[cfg(test)]
pub fn shipped(name: &str) -> Theme {
    let file = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../themes").join(name).join("theme.toml")).unwrap();
    let color = |key: &str| file.lines().find_map(|l| l.strip_prefix(key)?.trim_start().strip_prefix('=')?.split('"').nth(1)).unwrap().to_string();
    serde_json::from_value::<Theme>(serde_json::json!({"background": color("background"), "foreground": color("foreground"), "accent": color("accent"), "urgent": color("color1"), "muted": color("color8"), "opacity": 1, "font_family": "JetBrainsMono NF", "font_size": 13, "position": "top", "dock": true})).unwrap().with_readable_muted()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_and_falls_back_to_zero() {
        assert_eq!(rgb("#7aa2f7"), (0x7a, 0xa2, 0xf7));
        assert_eq!(rgb("zz"), (0, 0, 0));
    }

    #[test]
    fn muted_text_is_readable_on_every_shipped_theme() {
        let themes = Path::new(env!("CARGO_MANIFEST_DIR")).join("../themes");
        for entry in std::fs::read_dir(themes).unwrap().flatten() {
            let Ok(file) = std::fs::read_to_string(entry.path().join("theme.toml")) else { continue };
            let color = |key: &str| file.lines().find_map(|l| l.strip_prefix(key)?.trim_start().strip_prefix('=')?.split('"').nth(1)).map(str::to_string);
            let (Some(background), Some(muted)) = (color("background"), color("color8")) else { continue };
            let theme = Theme { background, muted, ..Theme::dark() }.with_readable_muted();
            assert!(contrast(rgb(&theme.muted), rgb(&theme.background)) >= 4.5, "{:?}: {}", entry.file_name(), theme.muted);
        }
    }

    #[test]
    fn a_highlighted_row_keeps_its_text_readable_on_every_shipped_theme() {
        let themes = Path::new(env!("CARGO_MANIFEST_DIR")).join("../themes");
        let mut seen = 0;
        for entry in std::fs::read_dir(themes).unwrap().flatten() {
            let Ok(file) = std::fs::read_to_string(entry.path().join("theme.toml")) else { continue };
            let color = |key: &str| file.lines().find_map(|l| l.strip_prefix(key)?.trim_start().strip_prefix('=')?.split('"').nth(1)).map(rgb);
            let (Some(bg), Some(fg)) = (color("background"), color("foreground")) else { continue };
            for tint in ["accent", "color1"].into_iter().filter_map(color) {
                let a = highlight(tint, bg, fg);
                let got = contrast(fg, mix(tint, bg, a));
                println!("{:?} {a} {got:.2} (0.35: {:.2}, sin teñir {:.2})", entry.file_name(), contrast(fg, mix(tint, bg, 0.35)), contrast(fg, bg));
                assert!(got >= 4.5, "{:?}: {got} con {a}", entry.file_name());
                seen += 1;
            }
        }
        assert!(seen > 20);
    }

    #[test]
    fn warning_and_error_follow_the_theme_and_stay_visible() {
        let theme = |background: &str, urgent: Option<&str>, warning: Option<&str>| Theme { background: background.into(), urgent: urgent.map(Into::into), warning: warning.map(Into::into), ..Theme::dark() };
        let named = theme("#1a1b26", Some("#f7768e"), Some("#e0af68"));
        assert_eq!((named.error(), named.warning()), ((0xf7, 0x76, 0x8e), (0xe0, 0xaf, 0x68)));
        // un theme.json anterior no trae `warning`
        let old = theme("#1a1b26", None, None);
        assert_eq!((old.error(), old.warning()), ((255, 100, 100), (255, 190, 70)));
        let light = theme("#ffffff", None, None);
        assert!(contrast(light.warning(), (255, 255, 255)) >= 3.0 && contrast(light.error(), (255, 255, 255)) >= 3.0);
    }

    #[test]
    fn a_muted_chosen_in_user_json_is_kept() {
        let d = std::env::temp_dir().join(format!("ws-theme-muted-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("theme.json"), r##"{"background":"#000000","opacity":1.0,"foreground":"#ffffff","accent":"#ff0000","muted":"#111111","font_family":"A","font_size":12,"position":"top"}"##).unwrap();
        assert_ne!(Theme::load(&d.join("theme.json")).unwrap().muted, "#111111");
        std::fs::write(d.join("user.json"), r##"{"muted":"#222222"}"##).unwrap();
        assert_eq!(Theme::load(&d.join("theme.json")).unwrap().muted, "#222222");
        let _ = std::fs::remove_dir_all(d);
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
