use super::*;
use crate::extras::{parse_forecast, parse_weather, Day};

const FULL: &str = include_str!("fixtures/forecast.json");
const NOW: i64 = 1_798_011_000;

fn sample() -> (Weather, Forecast) {
    (parse_weather(FULL).unwrap(), parse_forecast(FULL, NOW).unwrap())
}

fn picture(v: &View, theme: &Theme, scale: f32, max_h: i32) -> (Vec<u32>, (i32, i32)) {
    let s = slots(v, theme.font_size, scale, max_h);
    let mut buf = vec![0u32; (s.size.0 * s.size.1) as usize];
    let area = R { x: 0, y: 0, w: s.size.0, h: s.size.1 };
    let skin = unsafe { crate::skin::Skin::of(theme, Default::default(), area, scale, crate::skin::Backdrop::Popup) };
    draw(&mut buf, v, &s, theme, scale, &skin);
    (buf, s.size)
}

#[test]
fn every_verdict_reads_well_in_both_languages() {
    let likely = |when| Rain::Likely { when, chance: 70, snow: false };
    for (rain, es, en) in [
        (likely(When::Now), "Lluvia ahora · 70%", "Rain now · 70%"),
        (likely(When::Hour { hour: 15, tomorrow: false }), "Lluvia a las 15 h · 70%", "Rain at 15:00 · 70%"),
        (likely(When::Hour { hour: 3, tomorrow: true }), "Lluvia mañana 3 h · 70%", "Rain tomorrow 3:00 · 70%"),
        (likely(When::Today), "Lluvia hoy · 70%", "Rain today · 70%"),
        (likely(When::Weekday(3)), "Lluvia el jueves · 70%", "Rain on Thursday · 70%"),
        (Rain::Likely { when: When::Tomorrow, chance: 80, snow: true }, "Nieve mañana · 80%", "Snow tomorrow · 80%"),
        (Rain::Low(45), "Baja chance de lluvia · 45%", "Low chance of rain · 45%"),
        (Rain::Dry { days: 7 }, "Sin lluvia en 7 días", "No rain in 7 days"),
        (Rain::Dry { days: 1 }, "Sin lluvia en 1 día", "No rain in 1 day"),
        (Rain::Unknown, "Sin datos de lluvia", "No rain data"),
    ] {
        assert_eq!((verdict(rain, Lang::Es).as_str(), verdict(rain, Lang::En).as_str()), (es, en));
    }
}

// Ancho pesimista de una fuente mono: 0,62 del cuerpo por carácter.
#[test]
fn every_text_fits_its_place() {
    let (w, f) = sample();
    for font in [11, 13, 16] {
        for lang in [Lang::Es, Lang::En] {
            let v = view(&w, &f, NOW + 3 * 3600, lang);
            let s = slots(&v, font, 1.0, 2000);
            let fits = |text: &str, size: i32, r: R| {
                let need = (text.chars().count() as f32 * 0.62 * size as f32).ceil() as i32;
                assert!(need <= r.w, "{text:?} needs {need} of {} at {font}", r.w);
            };
            let small = (font - 2).max(11);
            fits("-10°", font * 5 / 2, s.temp);
            fits("Baja chance de lluvia · 45%", font, s.verdict);
            fits("Today", font, R { w: font * 7 / 2, ..Default::default() });
            fits("Actualizado a las 23:59", small, s.updated);
            s.details.iter().zip(&v.details).for_each(|(r, t)| fits(t, small, *r));
            for (r, c) in s.columns.iter().zip(&v.columns) {
                assert!(c.temp.len() < 7);
                fits(&c.hour, small, *r);
                fits("100%", small, *r);
            }
            assert!(s.columns.iter().all(|r| r.x + r.w <= s.hours.x + s.hours.w));
            assert!(s.rows.iter().all(|r| r.y + r.h <= s.updated.y && s.updated.y + s.updated.h <= s.size.1));
        }
    }
}

#[test]
fn a_short_monitor_shows_fewer_days_and_missing_data_leaves_no_hole() {
    let (w, f) = sample();
    let v = view(&w, &f, NOW, Lang::Es);
    let all = slots(&v, 13, 1.0, 2000);
    assert_eq!((all.rows.len(), all.columns.len()), (7, 6));
    let few = slots(&v, 13, 1.0, all.size.1 - 40);
    assert_eq!((few.rows.len(), few.size.1 <= all.size.1 - 40), (5, true));
    let bare = view(&Weather { feels: None, rain: None, humidity: None, wind: None, code: None, min: None, max: None, ..w }, &Forecast { at: NOW, ..Default::default() }, NOW, Lang::Es);
    let s = slots(&bare, 13, 1.0, 2000);
    assert_eq!((s.rows.len(), s.columns.len(), s.details.len(), s.hours.w), (0, 0, 0, 0));
    assert!(s.size.1 < 120);
    assert_eq!(bare.verdict, "Sin datos de lluvia");
    picture(&bare, &Theme::default(), 1.0, 2000);
}

#[test]
fn the_range_bar_stays_on_its_track() {
    let track = R { x: 100, y: 0, w: 64, h: 4 };
    assert_eq!(span(10, 20, (10, 20), track), track);
    assert_eq!(span(15, 15, (15, 15), track), track);
    assert_eq!(span(20, 20, (10, 20), track), R { x: 160, w: 4, ..track });
    for (min, max) in [(20, 10), (i32::MIN, i32::MAX), (12, 13)] {
        let r = span(min, max, (10, 20), track);
        assert!(r.w >= 4 && r.w <= 64, "{r:?}");
    }
}

#[test]
fn a_reader_hears_a_summary_and_each_day() {
    let (w, f) = sample();
    let v = view(&w, &f, NOW + 3 * 3600, Lang::Es);
    let nodes = nodes(&v, &slots(&v, 13, 1.0, 2000));
    assert_eq!(nodes.len(), 8);
    assert_eq!(nodes[0].1.value(), Some("28° Llovizna. 24° / 31°. Sensación 35°  ·  Lluvia 100%. Humedad 89%  ·  Viento 3 km/h. Lluvia ahora · 100%. Actualizado a las 15:30"));
    assert_eq!(nodes[1].1.value(), Some("Hoy, Tormenta, Lluvia 100%, 24° / 31°"));
    assert_eq!(nodes[2].1.value(), Some("jueves, Chubascos, Lluvia 97%, 23° / 31°"));
}

#[test]
#[ignore = "escribe BMPs en %TEMP%\\winarchy-weather para revisar el panel"]
fn render_preview() {
    let dir = std::env::temp_dir().join("winarchy-weather");
    std::fs::create_dir_all(&dir).unwrap();
    let (w, f) = sample();
    let mut dry = f.clone();
    dry.hours.iter_mut().for_each(|h| (h.rain, h.code) = (Some(0), Some(if h.day { 1 } else { 0 })));
    dry.days = f.days.iter().zip([0, 1, 2, 3, 45, 73, 51]).map(|(d, code)| Day { rain: Some(5), code: Some(code), ..d.clone() }).collect();
    dry.day = false;
    let clear = Weather { temp: -3, code: Some(0), rain: Some(0), ..w.clone() };
    let bare = Forecast { hours: Vec::new(), ..f.clone() };
    for (scale, tag) in [(1.0f32, "100"), (1.25, "125"), (1.5, "150"), (2.0, "200")] {
        for (name, weather, forecast, now, palette, font, lang) in [
            ("rain", &w, &f, NOW, "gruvbox", 13, Lang::Es),
            ("dry-night", &clear, &dry, NOW, "tokyo-night", 13, Lang::Es),
            ("old", &w, &f, NOW + 3 * 3600, "matte-black", 13, Lang::En),
            ("light", &w, &f, NOW, "flexoki-light", 13, Lang::Es),
            ("latte", &clear, &dry, NOW, "catppuccin-latte", 13, Lang::En),
            ("large", &w, &f, NOW + 3 * 3600, "rose-pine", 16, Lang::Es),
            ("no-hours", &w, &bare, NOW, "gruvbox", 13, Lang::Es),
        ] {
            let theme = Theme { font_size: font, ..crate::theme::shipped(palette) };
            let v = view(weather, forecast, now, lang);
            let (buf, size) = picture(&v, &theme, scale, 2000);
            crate::surface::write_bmp(&dir.join(format!("{name}-{tag}.bmp")), &buf, size, 0x0050_4945);
        }
    }
}

// En un escritorio propio: la ventana es topmost y no puede aparecer sobre la del usuario.
#[test]
fn the_window_opens_over_the_bar_updates_and_closes() {
    use windows::Win32::System::StationsAndDesktops::*;
    let _turn = crate::pipe::TEST_GLOBALS.lock().unwrap_or_else(|e| e.into_inner());
    std::thread::spawn(|| unsafe {
        let name: Vec<u16> = format!("winarchy-weather-{}", std::process::id()).encode_utf16().chain([0]).collect();
        let desktop = CreateDesktopW(PCWSTR(name.as_ptr()), PCWSTR::null(), None, DESKTOP_CONTROL_FLAGS(0), 0x01ff, None).unwrap();
        SetThreadDesktop(desktop).unwrap();
        let theme = Theme { dock_motion: false, ..crate::theme::shipped("gruvbox") };
        let mon = (0, 0, 1920, 1080);
        let show = |anchor: R, bottom: bool| toggle(HWND::default(), anchor, mon, bottom, 1.0, &theme);
        let top = R { x: 860, y: 0, w: 200, h: 32 };
        let set = |v: Option<(Weather, Forecast)>| {
            let (w, f) = v.unzip();
            *crate::extras::WEATHER.lock().unwrap() = w;
            *crate::extras::FORECAST.lock().unwrap() = f;
        };

        set(None);
        show(top, false);
        assert!(!is_open(), "without a forecast there is nothing to open");

        set(Some(sample()));
        show(top, false);
        let h = with(|f| f.hwnd).unwrap();
        let rect = || {
            let mut r = RECT::default();
            GetWindowRect(h, &mut r).unwrap();
            r
        };
        assert!(is_open() && IsWindowVisible(h).as_bool());
        assert!(rect().top >= top.h && rect().left >= 0 && rect().bottom <= 1080, "{:?}", rect());

        let first = crate::surface::painted(h).unwrap();
        crate::surface::poke(h, 0x1234_5678);
        paint();
        assert_eq!(crate::surface::painted(h).unwrap().0[0], 0x1234_5678, "same content must not be drawn again");
        let (mut weather, forecast) = sample();
        weather.temp = -7;
        set(Some((weather, forecast)));
        refresh();
        let second = crate::surface::painted(h).unwrap();
        assert!(second.0[0] != 0x1234_5678 && second.0 != first.0, "new data must be drawn");

        show(top, false);
        assert!(!is_open() && !IsWindowVisible(h).as_bool());
        assert!(crate::surface::painted(h).is_none() && !close());

        let low = R { y: 1048, ..top };
        show(low, true);
        assert!(is_open() && rect().bottom <= low.y && rect().top >= 0, "{:?}", rect());
        assert!(close() && !is_open());

        set(None);
        DestroyWindow(h).unwrap();
        FLY.with(|f| *f.borrow_mut() = None);
        let _ = CloseDesktop(desktop);
    })
    .join()
    .unwrap();
}
