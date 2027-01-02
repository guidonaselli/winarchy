// Panel del clima: se abre desde la temperatura o la fila de la isla, sin tomar el foco.
use crate::center_paint::{Canvas, Palette};
use crate::dock::{approach, draw_text, ease, fill_round_a, style};
use crate::extras::{condition, kind_of, Forecast, Kind, Rain, Weather, When};
use crate::i18n::{day_name, t_in, Lang, K};
use crate::layout::{px, R};
use crate::theme::{readable, Theme};
use crate::tray_flyout::{buttons_down, newly_pressed, place};
use std::cell::RefCell;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

const WIDTH_DIP: i32 = 340;
const PAD_DIP: i32 = 16;
const GAP_DIP: i32 = 12;
const SLIDE_DIP: i32 = 8;
const RANGE_DIP: i32 = 64;
const ANIM_MS: u32 = 16;
const WATCH_MS: u32 = 40;
const T_ANIM: usize = 1;
const T_WATCH: usize = 2;
const SYMBOLS: &str = "Segoe UI Symbol";
const RAIN_SHOWN: u32 = 20;

fn glyph(kind: Kind) -> &'static str {
    match kind {
        Kind::Sun => "\u{2600}",
        Kind::Moon => "\u{263D}",
        Kind::PartSun => "\u{26C5}",
        Kind::Cloud => "\u{2601}",
        Kind::Fog => "\u{1F32B}",
        Kind::Rain => "\u{1F327}",
        Kind::Snow => "\u{1F328}",
        Kind::Storm => "\u{26C8}",
    }
}

fn verdict(rain: Rain, lang: Lang) -> String {
    let word = |k| t_in(k, lang);
    match rain {
        Rain::Likely { when, chance, snow } => {
            let clock = |hour: u32| if lang == Lang::Es { format!("{hour} h") } else { format!("{hour}:00") };
            let when = match when {
                When::Now => word(K::RainNow).to_string(),
                When::Hour { hour, tomorrow: false } => format!("{} {}", word(K::RainAt), clock(hour)),
                When::Hour { hour, tomorrow: true } => format!("{} {}", word(K::RainTomorrow), clock(hour)),
                When::Today => word(K::RainToday).to_string(),
                When::Tomorrow => word(K::RainTomorrow).to_string(),
                When::Weekday(day) => format!("{} {}", word(K::RainOn), day_name(day, lang)),
            };
            format!("{} {when} · {chance}%", word(if snow { K::CondSnow } else { K::Rain }))
        }
        Rain::Low(chance) => format!("{} · {chance}%", word(K::RainLow)),
        Rain::Dry { days } => format!("{} {days} {}", word(K::RainNone), word(if days == 1 { K::Day } else { K::Days })),
        Rain::Unknown => word(K::RainUnknown).to_string(),
    }
}

struct Column {
    hour: String,
    now: bool,
    icon: Option<Kind>,
    temp: String,
    rain: String,
}

struct Row {
    name: String,
    spoken: String,
    icon: Option<Kind>,
    rain: String,
    min: i32,
    max: i32,
}

// Todo lo que se dibuja, ya resuelto: la imagen depende solo de esto, el theme y la escala.
struct View {
    icon: Option<Kind>,
    temp: String,
    condition: &'static str,
    range: String,
    details: [String; 2],
    verdict: String,
    columns: Vec<Column>,
    rows: Vec<Row>,
    updated: Option<String>,
}

fn view(weather: &Weather, forecast: &Forecast, now: i64, lang: Lang) -> View {
    let percent = |rain: Option<u32>| rain.filter(|r| *r >= RAIN_SHOWN).map(|r| format!("{r}%")).unwrap_or_default();
    let today = forecast.today(now);
    let columns = forecast.blocks(now).iter().enumerate().map(|(i, h)| Column {
        now: i == 0 && h.at <= now,
        hour: if i == 0 && h.at <= now { t_in(K::Now, lang).to_string() } else { format!("{}h", forecast.hour_of(h.at)) },
        icon: h.code.map(|c| kind_of(c, h.day)),
        temp: format!("{}°", h.temp),
        rain: percent(h.rain),
    }).collect();
    let rows = forecast.days_ahead(now).iter().map(|d| {
        let name = if d.date == today { t_in(K::Today, lang) } else { day_name(crate::calendar::weekday(d.date) as usize, lang) };
        let state = d.code.map(|c| condition(c, lang)).filter(|s| !s.is_empty());
        let rain = d.rain.map(|r| format!("{} {r}%", t_in(K::Rain, lang)));
        let spoken = [Some(name.to_string()), state.map(str::to_string), rain, Some(format!("{}° / {}°", d.min, d.max))].into_iter().flatten().collect::<Vec<_>>().join(", ");
        Row { name: if d.date == today { name.to_string() } else { name.chars().take(3).collect() }, spoken, icon: d.code.map(|c| kind_of(c, true)), rain: percent(d.rain), min: d.min, max: d.max }
    }).collect();
    let updated = forecast.stale(now).then(|| format!("{} {}:{:02}", t_in(K::UpdatedAt, lang), forecast.hour_of(forecast.at), (forecast.at + forecast.offset).rem_euclid(3600) / 60));
    View {
        icon: weather.code.map(|c| kind_of(c, forecast.day)),
        temp: format!("{}°", weather.temp),
        condition: weather.code.map(|c| condition(c, lang)).unwrap_or_default(),
        range: weather.range(),
        details: weather.detail(lang),
        verdict: verdict(forecast.rain(now), lang),
        columns,
        rows,
        updated,
    }
}

struct Slots {
    size: (i32, i32),
    icon: R,
    temp: R,
    condition: R,
    range: R,
    details: Vec<R>,
    verdict: R,
    hours: R,
    columns: Vec<R>,
    rows: Vec<R>,
    updated: R,
    line: i32,
}

// Los tamaños salen del cuerpo del theme; si la semana no entra en el monitor se ven menos días.
fn slots(v: &View, font: i32, scale: f32, max_h: i32) -> Slots {
    let d = |dip: i32| px(dip, scale);
    let line = d(font * 3 / 2);
    let (pad, gap, w) = (d(PAD_DIP), d(GAP_DIP), d(WIDTH_DIP));
    let inner = w - 2 * pad;
    let mut y = pad;
    let head = 2 * line;
    let icon = R { x: pad, y, w: head, h: head };
    let temp = R { x: pad + head + d(8), y, w: d(font * 7), h: head };
    let side = temp.x + temp.w;
    let condition = R { x: side, y, w: w - pad - side, h: line };
    let range = R { y: y + line, ..condition };
    y += head + d(8);
    let row = |y: &mut i32, h: i32| {
        let r = R { x: pad, y: *y, w: inner, h };
        *y += h;
        r
    };
    let details = v.details.iter().filter(|t| !t.is_empty()).map(|_| row(&mut y, line)).collect();
    y += d(4);
    let verdict = row(&mut y, line + d(4));
    let mut hours = R::default();
    let mut columns = Vec::new();
    if !v.columns.is_empty() {
        y += d(8);
        // sin lluvia a la vista no queda un renglón vacío
        let lines = if v.columns.iter().all(|c| c.rain.is_empty()) { 3 } else { 4 };
        hours = row(&mut y, lines * line + 2 * d(8) + d(4));
        let each = (inner - 2 * d(4)) / v.columns.len() as i32;
        columns = (0..v.columns.len() as i32).map(|i| R { x: hours.x + d(4) + i * each, y: hours.y + d(8), w: each, h: hours.h - 2 * d(8) }).collect();
    }
    let updated_h = if v.updated.is_some() { d(4) + line } else { 0 };
    let mut rows = Vec::new();
    if !v.rows.is_empty() {
        y += gap / 2;
        let each = line + d(10);
        let fit = ((max_h - y - pad - updated_h) / each).clamp(1, v.rows.len() as i32);
        rows = (0..fit).map(|_| row(&mut y, each)).collect();
    }
    let updated = R { x: pad, y: y + d(4), w: inner, h: line };
    y += updated_h;
    Slots { size: (w, y + pad), icon, temp, condition, range, details, verdict, hours, columns, rows, updated, line }
}

// El tramo del día dentro del rango de la semana; una semana sin variación llena la barra.
fn span(min: i32, max: i32, (low, high): (i32, i32), track: R) -> R {
    let range = high.saturating_sub(low);
    if range <= 0 {
        return track;
    }
    let at = |t: i32| (t.clamp(low, high).saturating_sub(low) as f32 / range as f32 * track.w as f32).round() as i32;
    let w = (at(max) - at(min)).max(track.h).min(track.w);
    R { x: track.x + at(min).min(track.w - w), w, ..track }
}

fn symbol(c: &mut Canvas, r: R, kind: Kind, color: (u8, u8, u8), size: i32) {
    unsafe { draw_text(c.buf, c.size.0, c.size.1, r, glyph(kind), SYMBOLS, c.scale, color, size, DT_CENTER) }
}

fn draw(buf: &mut [u32], v: &View, s: &Slots, theme: &Theme, scale: f32, skin: &crate::skin::Skin) {
    let (w, h) = s.size;
    let (p, st, font) = (Palette::new(theme), style(theme), theme.font_size);
    let small = (font - 2).max(11);
    let rain = readable(crate::theme::rgb(&theme.accent), &[p.bg, p.raised], 4.5);
    fill_round_a(buf, w, h, R { x: 0, y: 0, w, h }, px(st.radius.max(10), scale), p.bg, skin.alpha(st.opacity));
    skin.finish(buf, w, (w, h), px(st.radius.max(10), scale), scale);
    let mut c = Canvas { buf, size: s.size, scale, family: &theme.font_family };
    let d = |dip: i32| px(dip, scale);
    if let Some(kind) = v.icon {
        symbol(&mut c, s.icon, kind, p.text, font * 5 / 2);
    }
    c.title(s.temp, &v.temp, p.text, font * 5 / 2);
    c.right(s.condition, v.condition, p.text, font);
    c.right(s.range, &v.range, p.dim, font);
    for (r, text) in s.details.iter().zip(v.details.iter().filter(|t| !t.is_empty())) {
        c.left(*r, text, p.dim, small);
    }
    c.title(s.verdict, &v.verdict, rain, font);
    if !v.columns.is_empty() {
        c.fill(s.hours, d(8), p.raised);
        let part = |r: &R, n: i32| R { y: r.y + n * s.line + if n > 0 { d(2) } else { 0 }, h: s.line, ..*r };
        for (r, col) in s.columns.iter().zip(&v.columns) {
            c.centered(part(r, 0), &col.hour, if col.now { p.text } else { p.dim }, small);
            if let Some(kind) = col.icon {
                symbol(&mut c, part(r, 1), kind, p.text, font + 5);
            }
            c.centered(part(r, 2), &col.temp, p.text, font);
            c.centered(part(r, 3), &col.rain, rain, small);
        }
    }
    let shown = &v.rows[..s.rows.len()];
    let week = (shown.iter().map(|r| r.min).min().unwrap_or(0), shown.iter().map(|r| r.max).max().unwrap_or(0));
    let cell = d(font * 5 / 2);
    for (r, day) in s.rows.iter().zip(shown) {
        let mut x = r.x;
        let mut take = |w: i32| {
            let at = R { x, w, ..*r };
            x += w;
            at
        };
        let name = take(d(font * 7 / 2));
        c.left(name, &day.name, p.text, font);
        let icon = take(cell);
        if let Some(kind) = day.icon {
            symbol(&mut c, icon, kind, p.text, font + 5);
        }
        c.right(take(d(font * 3)), &day.rain, rain, small);
        let max = R { x: r.x + r.w - cell, w: cell, ..*r };
        let track = R { x: max.x - d(RANGE_DIP) - d(4), y: r.y + (r.h - d(4)) / 2, w: d(RANGE_DIP), h: d(4) };
        c.right(R { x: track.x - d(8) - cell, w: cell, ..*r }, &format!("{}°", day.min), p.dim, font);
        c.fill(track, d(2), p.behind[0]);
        c.fill(span(day.min, day.max, week, track), d(2), p.dim);
        c.right(max, &format!("{}°", day.max), p.text, font);
    }
    if let Some(text) = &v.updated {
        c.left(s.updated, text, p.dim, small);
    }
}

fn nodes(v: &View, s: &Slots) -> Vec<(String, accesskit::Node)> {
    let label = |r: R, text: String| {
        let mut n = accesskit::Node::new(accesskit::Role::Label);
        n.set_value(text);
        n.set_bounds(accesskit::Rect::new(r.x as f64, r.y as f64, (r.x + r.w) as f64, (r.y + r.h) as f64));
        n
    };
    let summary = [Some(format!("{} {}", v.temp, v.condition)), Some(v.range.clone()), Some(v.details[0].clone()), Some(v.details[1].clone()), Some(v.verdict.clone()), v.updated.clone()];
    let summary = summary.into_iter().flatten().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(". ");
    let head = R { x: s.icon.x, y: s.icon.y, w: s.verdict.w, h: s.verdict.y + s.verdict.h - s.icon.y };
    std::iter::once(("summary".to_string(), label(head, summary))).chain(v.rows.iter().zip(&s.rows).enumerate().map(|(i, (day, r))| (format!("day{i}"), label(*r, day.spoken.clone())))).collect()
}

struct Flyout {
    hwnd: HWND,
    theme: Theme,
    scale: f32,
    anchor: R,
    island: HWND,
    mon: (i32, i32, i32, i32),
    bottom: bool,
    open: bool,
    vis: f32,
    last: Option<std::time::Instant>,
    held: u8,
    front: isize,
    at: R,
    drawn: Option<(Weather, Forecast, i64, Lang)>,
}

thread_local! { static FLY: RefCell<Option<Flyout>> = const { RefCell::new(None) }; }

fn with<T>(f: impl FnOnce(&mut Flyout) -> T) -> Option<T> {
    FLY.with(|c| c.try_borrow_mut().ok().and_then(|mut c| c.as_mut().map(f)))
}

pub fn is_open() -> bool {
    with(|f| f.open).unwrap_or(false)
}

fn data() -> Option<(Weather, Forecast)> {
    Some((crate::extras::WEATHER.lock().unwrap().clone()?, crate::extras::FORECAST.lock().unwrap().clone()?))
}

// Abre o cierra el panel contra la franja `anchor` de la isla; sin pronóstico no hay nada que abrir.
pub fn toggle(island: HWND, anchor: R, mon: (i32, i32, i32, i32), bottom: bool, scale: f32, theme: &Theme) {
    if is_open() {
        close();
        return;
    }
    if data().is_none() || (with(|_| ()).is_none() && !create(theme)) {
        return;
    }
    let front = unsafe { GetForegroundWindow() }.0 as isize;
    let Some(h) = with(|f| {
        f.theme = theme.clone();
        (f.scale, f.anchor, f.island, f.mon, f.bottom) = (scale, anchor, island, mon, bottom);
        (f.open, f.held, f.front, f.drawn) = (true, buttons_down(), front, None);
        f.hwnd
    }) else { return };
    unsafe {
        SetTimer(h, T_WATCH, WATCH_MS, None);
        start_anim(h);
        let _ = SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

pub fn close() -> bool {
    let Some(h) = with(|f| std::mem::replace(&mut f.open, false).then_some(f.hwnd)).flatten() else { return false };
    unsafe {
        let _ = KillTimer(h, T_WATCH);
        start_anim(h);
    }
    true
}

// Con el panel abierto, un pronóstico nuevo, otra hora u otro idioma lo vuelven a dibujar.
pub fn refresh() {
    if is_open() {
        paint();
    }
}

fn create(theme: &Theme) -> bool {
    unsafe {
        let Ok(inst) = GetModuleHandleW(PCWSTR::null()) else { return false };
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), lpszClassName: w!("WinarchyShellWeather"), ..Default::default() };
        RegisterClassW(&class);
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED;
        let Ok(hwnd) = CreateWindowExW(ex, w!("WinarchyShellWeather"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, inst, None) else { return false };
        crate::accessibility::create(hwnd, crate::i18n::t(K::WeatherPanel), accesskit::Role::Group);
        FLY.with(|s| *s.borrow_mut() = Some(Flyout { hwnd, theme: theme.clone(), scale: 1.0, anchor: R::default(), island: HWND::default(), mon: (0, 0, 0, 0), bottom: false, open: false, vis: 0.0, last: None, held: 0, front: 0, at: R::default(), drawn: None }));
        true
    }
}

unsafe fn start_anim(h: HWND) {
    if with(|f| crate::dock::motion_enabled(&f.theme)).unwrap_or(false) {
        with(|f| f.last = None);
        SetTimer(h, T_ANIM, ANIM_MS, None);
    } else {
        let _ = KillTimer(h, T_ANIM);
        with(|f| f.vis = if f.open { 1.0 } else { 0.0 });
    }
    paint();
}

unsafe fn anim_tick(h: HWND) {
    let done = with(|f| {
        let dt = f.last.map_or(ANIM_MS as f32, |l| l.elapsed().as_secs_f32() * 1000.0).min(64.0);
        f.last = Some(std::time::Instant::now());
        let target = if f.open { 1.0 } else { 0.0 };
        f.vis = approach(f.vis, target, dt, crate::tune::OPEN_MS);
        f.vis == target
    });
    if done != Some(false) {
        let _ = KillTimer(h, T_ANIM);
    }
    paint();
}

fn paint() {
    let Some((hwnd, vis, open)) = with(|f| (f.hwnd, f.vis, f.open)) else { return };
    if vis <= 0.0 && !open {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        crate::surface::release(hwnd);
        with(|f| f.drawn = None);
        return;
    }
    if open {
        compose();
    }
    let Some((at, bottom, slide)) = with(|f| (f.at, f.bottom, ((1.0 - ease(vis)) * px(SLIDE_DIP, f.scale) as f32) as i32)) else { return };
    let Some(dc) = crate::surface::dc(hwnd) else { return };
    unsafe {
        let pos = POINT { x: at.x, y: at.y + if bottom { slide } else { -slide } };
        let size = SIZE { cx: at.w, cy: at.h };
        let blend = BLENDFUNCTION { SourceConstantAlpha: (vis.clamp(0.0, 1.0) * 255.0).round() as u8, AlphaFormat: 1, ..Default::default() };
        let _ = UpdateLayeredWindow(hwnd, None, Some(&pos), Some(&size), dc, Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}

// Los cuadros de la animación presentan lo ya dibujado: solo se compone si cambió lo que se ve.
fn compose() {
    let Some((weather, forecast)) = data() else { return };
    let (now, lang) = (crate::extras::unix_now(), crate::lang());
    let content = (weather, forecast, now / 60, lang);
    let Some((hwnd, theme, scale, anchor, mon, bottom)) = with(|f| (f.drawn.as_ref() != Some(&content)).then(|| (f.hwnd, f.theme.clone(), f.scale, f.anchor, f.mon, f.bottom))).flatten() else { return };
    let v = view(&content.0, &content.1, now, lang);
    let free = if bottom { anchor.y - mon.1 } else { mon.3 - anchor.y - anchor.h } - 2 * px(crate::dock::MARGIN_DIP, scale);
    let s = slots(&v, theme.font_size, scale, free);
    let (x, y) = place(anchor, mon, bottom, s.size, scale);
    let Some(mut frame) = (unsafe { crate::surface::frame(hwnd, s.size) }) else { return };
    let skin = unsafe { crate::skin::Skin::of(&theme, hwnd, R { x, y, w: s.size.0, h: s.size.1 }, scale, crate::skin::Backdrop::Popup) };
    draw(frame.pixels(), &v, &s, &theme, scale, &skin);
    drop(frame);
    with(|f| (f.at, f.drawn) = (R { x, y, w: s.size.0, h: s.size.1 }, Some(content)));
    crate::accessibility::publish(hwnd, t_in(K::WeatherPanel, lang), s.size, nodes(&v, &s), None);
}

// Se cierra con otra ventana al frente o un clic afuera; el clic sobre la isla lo decide ella, si no el que cierra reabriría.
unsafe fn watch(h: HWND) {
    let front = GetForegroundWindow().0 as isize;
    let down = buttons_down();
    let Some((opened, pressed, island)) = with(|f| {
        if f.front == 0 {
            f.front = front;
        }
        (f.front, newly_pressed(std::mem::replace(&mut f.held, down), down), f.island)
    }) else { return };
    let outside = || {
        let mut p = POINT::default();
        if GetCursorPos(&mut p).is_err() {
            return false;
        }
        let under = GetAncestor(WindowFromPoint(p), GA_ROOT);
        under != h && under != island
    };
    if (front != 0 && front != opened) || (pressed && outside()) {
        crate::close_weather();
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_GETOBJECT => {
            if let Some(r) = crate::accessibility::get_object(h, wp, lp) {
                return r;
            }
        }
        WM_NCDESTROY => crate::accessibility::destroy(h),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_TIMER if wp.0 == T_ANIM => {
            anim_tick(h);
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == T_WATCH => {
            watch(h);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, m, wp, lp)
}

#[cfg(test)]
#[path = "weather_flyout_tests.rs"]
mod tests;
