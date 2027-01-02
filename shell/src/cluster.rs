// Cluster de sistema del dock (dirección D1): una píldora aparte en el borde derecho, con el estado del
// sistema y el reloj. Reemplaza lo que la taskbar de Windows muestra a la derecha. No hace nada por su
// cuenta: abre Quick Settings y las notificaciones pidiéndole a AHK el atajo nativo, y ajusta el volumen.
use crate::dock::{approach, draw_label, ease, fill_round_a, raster, style, BAR_DIP, MARGIN_DIP};
use crate::i18n::{lang, t, Lang, K};
use crate::layout::{px, R};
use crate::system::{self, Snapshot};
use crate::theme::{rgb, Theme};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Arc;
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::UI::Controls::*;
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::{GetDateFormatEx, ENUM_DATE_FORMATS_FLAGS};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::*;

pub(crate) const ICONS: &str = "Segoe Fluent Icons";
const GLYPH_NEWS: &str = "\u{E8A1}";
const GLYPH_CHEVRON: &str = "\u{E70E}";
const GLYPH_NET: &str = "\u{E701}";
pub(crate) const GLYPH_VOLUME: &str = "\u{E767}";
pub(crate) const GLYPH_MUTE: &str = "\u{E74F}";
const GLYPH_BATTERY: &str = "\u{E83F}";
const GLYPH_CHARGING: &str = "\u{E83E}";

const GLYPH_DIP: i32 = 20;
const SIDE_DIP: i32 = 12;
const CLOCK_DIP: i32 = 84;
const BADGE_DIP: i32 = 20;
const BATTERY_DIP: i32 = 38;
const INPUT_DIP: i32 = 26;
const TRAY_CELL_DIP: i32 = 28;
const ACTION_CELL_DIP: i32 = 36;
const TRAY_ICON_DIP: i32 = 16;
const DESKTOP_DIP: i32 = 10;
const PART_INSET_DIP: i32 = 6;
const GAP_DIP: i32 = 4;
const PAD_DIP: i32 = 4;
const ANIM_MS: u32 = 16;
const SECOND_MS: u32 = 1000;
// Sin manifest comctl32 es v5 y rechaza el TTTOOLINFOW completo: hasta lpszText (offset de lParam).
const TOOLINFO_V1_SIZE: u32 = 56;
const T_SECOND: usize = 1;
const T_ANIM: usize = 2;
const MOUSE_LEAVE: u32 = 0x02A3;
pub const WM_SYNC: u32 = WM_APP + 31;

const FIXED_PARTS: usize = 5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Status,
    Clock,
    Desktop,
    Chevron,
    News,
    Tray(usize),
}

impl Part {
    fn index(self) -> usize {
        match self {
            Part::Status => 0,
            Part::Clock => 1,
            Part::Desktop => 2,
            Part::Chevron => 3,
            Part::News => 4,
            Part::Tray(i) => FIXED_PARTS + i,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Shape {
    pub news: R,
    pub chevron: R,
    pub tray: Vec<R>,
    pub status: R,
    // vacíos si no hay batería o si hay un solo idioma de entrada
    pub battery: R,
    pub input: R,
    pub clock: R,
    pub desktop: R,
    pub width: i32,
}

pub fn shape(scale: f32, battery: bool, input: bool, badge: bool, pinned: usize, height: i32) -> Shape {
    let (side, glyph, gap, inset) = (px(SIDE_DIP, scale), px(GLYPH_DIP, scale), px(GAP_DIP, scale), px(PART_INSET_DIP, scale));
    let battery_w = if battery { px(BATTERY_DIP, scale) } else { 0 };
    let input_w = if input { px(INPUT_DIP, scale) } else { 0 };
    let extra = |w: i32| if w > 0 { w + gap } else { 0 };
    let status_w = 2 * side + 2 * glyph + gap + extra(battery_w) + extra(input_w);
    let clock_w = px(CLOCK_DIP, scale) + if badge { px(BADGE_DIP, scale) + gap } else { 0 };
    let pad = px(PAD_DIP, scale);
    let cell = px(TRAY_CELL_DIP, scale);
    let action = px(ACTION_CELL_DIP, scale);
    let news = R { x: pad, y: inset, w: action, h: height - 2 * inset };
    let chevron = R { x: news.x + action, ..news };
    let tray: Vec<R> = (0..pinned as i32).map(|i| R { x: chevron.x + action + i * cell, w: cell, ..news }).collect();
    let start = pad + 2 * action + pinned as i32 * cell + 2 * gap;
    let status = R { x: start, y: inset, w: status_w, h: height - 2 * inset };
    let part = |x: i32, w: i32| if w > 0 { R { x, y: inset, w, h: height - 2 * inset } } else { R::default() };
    let battery_x = start + side + 2 * glyph + 2 * gap;
    let (battery, input) = (part(battery_x, battery_w), part(battery_x + extra(battery_w), input_w));
    let clock = R { x: start + status_w + gap, y: inset, w: clock_w, h: height - 2 * inset };
    let desktop = R { x: clock.x + clock.w + gap, y: inset, w: px(DESKTOP_DIP, scale), h: height - 2 * inset };
    Shape { news, chevron, tray, status, battery, input, clock, desktop, width: desktop.x + desktop.w + pad }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StatusPart {
    Network,
    Volume,
    Battery,
    Input,
}

// Qué glifo de la píldora de estado está bajo `x` (coordenadas del cluster): red, volumen, batería o idioma.
pub fn status_part(s: &Shape, scale: f32, x: i32) -> StatusPart {
    let (side, glyph, gap) = (px(SIDE_DIP, scale), px(GLYPH_DIP, scale), px(GAP_DIP, scale));
    let from = |r: R| r.w > 0 && x >= r.x - gap / 2;
    if from(s.input) {
        StatusPart::Input
    } else if from(s.battery) {
        StatusPart::Battery
    } else if x - s.status.x < side + glyph + gap / 2 {
        StatusPart::Network
    } else {
        StatusPart::Volume
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuEntry {
    Open(&'static str),
    Mute,
}

pub fn context_entries(part: Part, status: StatusPart) -> Vec<(K, MenuEntry)> {
    match (part, status) {
        (Part::Status, StatusPart::Network) => vec![
            (K::MenuNetworkSettings, MenuEntry::Open("ms-settings:network")),
            (K::MenuWifiSettings, MenuEntry::Open("ms-settings:network-wifi")),
            (K::MenuBluetoothSettings, MenuEntry::Open("ms-settings:bluetooth")),
            (K::MenuNetworkConnections, MenuEntry::Open("ncpa.cpl")),
        ],
        (Part::Status, StatusPart::Volume) => vec![
            (K::MenuSoundSettings, MenuEntry::Open("ms-settings:sound")),
            (K::MenuVolumeMixer, MenuEntry::Open("ms-settings:apps-volume")),
            (K::MenuMute, MenuEntry::Mute),
            (K::MenuDisplaySettings, MenuEntry::Open("ms-settings:display")),
        ],
        (Part::Status, StatusPart::Battery) => vec![(K::MenuPowerSettings, MenuEntry::Open("ms-settings:powersleep"))],
        (Part::Clock, _) => vec![(K::MenuDateTime, MenuEntry::Open("ms-settings:dateandtime")), (K::MenuNotificationSettings, MenuEntry::Open("ms-settings:notifications"))],
        _ => Vec::new(),
    }
}

// Los botones ocupan toda la altura de la píldora: el margen vertical es hover, no un hueco muerto.
pub fn hit(s: &Shape, x: i32, y: i32, height: i32) -> Option<Part> {
    let inside = |r: R| x >= r.x && x < r.x + r.w && y >= 0 && y < height;
    if inside(s.news) {
        Some(Part::News)
    } else if inside(s.chevron) {
        Some(Part::Chevron)
    } else if let Some(i) = s.tray.iter().position(|r| inside(*r)) {
        Some(Part::Tray(i))
    } else if inside(s.status) {
        Some(Part::Status)
    } else if inside(s.clock) {
        Some(Part::Clock)
    } else if inside(s.desktop) {
        Some(Part::Desktop)
    } else {
        None
    }
}

// Dónde va la píldora: borde derecho del monitor, a la altura de la barra del dock. No se muestra si pisaría al dock.
// Ancho en dip que el dock deja libre a cada lado para que el cluster siempre entre.
// Es el ancho máximo de `shape` (batería, contador y todos los íconos fijados) más el margen de cada lado y holgura por el redondeo de px().
pub const RESERVE_DIP: i32 = PAD_DIP + crate::tray::PINNED_MAX as i32 * TRAY_CELL_DIP + 2 * ACTION_CELL_DIP + 2 * GAP_DIP
    + 2 * SIDE_DIP + 2 * GLYPH_DIP + GAP_DIP + BATTERY_DIP + GAP_DIP + INPUT_DIP + GAP_DIP + GAP_DIP + CLOCK_DIP + BADGE_DIP + GAP_DIP + GAP_DIP + DESKTOP_DIP + PAD_DIP
    + 2 * crate::dock::MARGIN_DIP + 8;

pub fn place(mon: (i32, i32, i32, i32), scale: f32, bottom: bool, dock_right: i32, width: i32) -> Option<(i32, i32)> {
    let margin = px(MARGIN_DIP, scale);
    let x = mon.2 - margin - width;
    let y = if bottom { mon.3 - margin - px(BAR_DIP, scale) } else { mon.1 + margin };
    (x >= dock_right + margin).then_some((x, y))
}

pub fn clock_text(h: u16, m: u16) -> String {
    format!("{h:02}:{m:02}")
}

// día, número y mes en el idioma regional de Windows, no el de la interfaz; `locale` nulo es el del usuario
pub fn date_text(d: u16, m: u16, y: u16, locale: PCWSTR) -> String {
    let date = SYSTEMTIME { wYear: y, wMonth: m, wDay: d, ..Default::default() };
    let mut text = [0u16; 64];
    let n = unsafe { GetDateFormatEx(locale, ENUM_DATE_FORMATS_FLAGS(0), Some(&date), w!("ddd d MMM"), Some(&mut text), PCWSTR::null()) };
    String::from_utf16_lossy(&text[..(n.max(1) as usize - 1)])
}

pub fn volume_label(v: Option<(u32, bool)>) -> String {
    match v {
        Some((_, true)) => t(K::MuteValue).to_string(),
        Some((p, false)) => format!("{p}%"),
        None => String::new(),
    }
}

pub fn status_label(s: &Snapshot) -> String {
    let net = match s.online {
        Some(true) => t(K::Online),
        Some(false) => t(K::NetOff),
        None => "",
    };
    [t(K::QuickSettings).to_string(), net.to_string(), volume_label(s.volume)].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ")
}

pub fn wheel_step(delta: i32) -> i32 {
    delta.signum() * (delta.abs() / 60).max(1)
}

// Qué dock lleva el cluster: `primary` es el monitor con origen (0,0); un número es la posición 1-based entre los docks.
pub fn owns(setting: &str, mon: (i32, i32, i32, i32), index: usize) -> bool {
    match setting {
        "off" => false,
        "primary" | "" => (mon.0, mon.1) == (0, 0),
        n => n.parse::<usize>().is_ok_and(|n| n == index + 1),
    }
}

struct Cluster {
    hwnd: HWND,
    state_dir: std::path::PathBuf,
    theme: Theme,
    mon: (i32, i32, i32, i32),
    scale: f32,
    bottom: bool,
    dock_right: i32,
    vis: f32,
    slide: i32,
    hover: Option<Part>,
    hover_t: Vec<f32>,
    pressed: Option<Part>,
    tracking: bool,
    last: Option<std::time::Instant>,
    sig: u64,
    shape: Shape,
    pos: Option<(i32, i32)>,
    anim_on: bool,
    tip: HWND,
}

// El hilo de muestreo no ve el thread_local: avisa por el HWND.
// El dock que aloja el cluster pone el foco de teclado sobre el chevron (el botón de bandeja ya no es suyo).
static KEY_FOCUS: AtomicBool = AtomicBool::new(false);

pub fn set_key_focus(on: bool) {
    if KEY_FOCUS.swap(on, Ordering::Relaxed) != on {
        notify();
    }
}

static HWND_ATOMIC: AtomicIsize = AtomicIsize::new(0);

thread_local! { static CLUSTER: RefCell<Option<Cluster>> = const { RefCell::new(None) }; }

fn with<R>(f: impl FnOnce(&mut Cluster) -> R) -> Option<R> {
    CLUSTER.with(|c| c.try_borrow_mut().ok().and_then(|mut c| c.as_mut().map(f)))
}

pub fn init(theme: &Theme, state_dir: &std::path::Path) {
    let _ = STATE_DIR.set(state_dir.to_path_buf());
    if theme.cluster_monitor == "off" {
        return;
    }
    unsafe {
        let Ok(inst) = GetModuleHandleW(PCWSTR::null()) else { return };
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), lpszClassName: w!("WinarchyShellCluster"), style: CS_DBLCLKS, ..Default::default() };
        RegisterClassW(&class);
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED;
        let Ok(hwnd) = CreateWindowExW(ex, w!("WinarchyShellCluster"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, inst, None) else { return };
        crate::accessibility::create(hwnd, "Winarchy", accesskit::Role::Toolbar);
        let blank = Shape { news: R::default(), chevron: R::default(), tray: Vec::new(), status: R::default(), battery: R::default(), input: R::default(), clock: R::default(), desktop: R::default(), width: 0 };
        let c = Cluster { hwnd, state_dir: state_dir.to_path_buf(), theme: theme.clone(), mon: (0, 0, 0, 0), scale: 1.0, bottom: true, dock_right: 0, vis: 0.0, slide: 0, hover: None, hover_t: Vec::new(), pressed: None, tracking: false, last: None, sig: 0, shape: blank, pos: None, anim_on: false, tip: make_tip(hwnd) };
        CLUSTER.with(|s| *s.borrow_mut() = Some(c));
        HWND_ATOMIC.store(hwnd.0 as isize, Ordering::Relaxed);
        SetTimer(hwnd, T_SECOND, SECOND_MS, None);
    }
}

static STATE_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

// `cluster_monitor: off` destruye la píldora; al volver a otro valor se recrea.
pub fn set_theme(theme: &Theme) {
    if theme.cluster_monitor == "off" {
        destroy();
        return;
    }
    if with(|_| ()).is_none() {
        if let Some(dir) = STATE_DIR.get() {
            init(theme, dir);
        }
    }
    with(|c| {
        c.theme = theme.clone();
        c.sig = 0;
    });
    paint();
}

pub fn destroy() {
    let Some((hwnd, tip)) = with(|c| (c.hwnd, c.tip)) else { return };
    HWND_ATOMIC.store(0, Ordering::Relaxed);
    CLUSTER.with(|c| *c.borrow_mut() = None);
    unsafe {
        crate::surface::release(hwnd);
        let _ = DestroyWindow(hwnd);
        let _ = DestroyWindow(tip);
    }
}

// Lo llama el dock dueño al terminar de dibujarse: dónde quedó su barra, cuánto se ve y cuánto se desliza.
pub fn sync(theme: &Theme, mon: (i32, i32, i32, i32), scale: f32, dock_right: i32, vis: f32, slide: i32) {
    let known = with(|c| {
        c.theme = theme.clone();
        c.mon = mon;
        c.scale = scale;
        c.bottom = theme.position != "bottom";
        c.dock_right = dock_right;
        c.vis = vis;
        c.slide = slide;
    });
    if known.is_some() {
        paint();
    }
}

// El dock mantiene su borde asomado mientras el mouse esté sobre la píldora.
pub fn contains(p: POINT) -> bool {
    with(|c| c.pos.is_some_and(|(x, y)| c.vis > 0.0 && p.x >= x && p.x < x + c.shape.width && p.y >= y && p.y < y + px(BAR_DIP, c.scale))).unwrap_or(false)
}

// El borde que revela al dock también vale frente a la píldora: queda a la derecha de la barra, fuera de su zona.
pub fn at_edge(mon: (i32, i32, i32, i32), p: POINT) -> bool {
    with(|c| c.pos.is_some_and(|(x, _)| c.mon == mon && edge_zone(mon, c.bottom, x, c.shape.width, px(BAR_DIP, c.scale), (p.x, p.y)))).unwrap_or(false)
}

fn edge_zone(mon: (i32, i32, i32, i32), bottom: bool, x: i32, width: i32, height: i32, p: (i32, i32)) -> bool {
    let edge = if bottom { p.1 >= mon.3 - 2 } else { p.1 < mon.1 + 2 };
    p.0 >= mon.0 && p.0 < mon.2 && edge && p.0 >= x - height && p.0 < x + width + height
}

fn now() -> (u16, u16, u16, u16, u16) {
    let t = unsafe { GetLocalTime() };
    (t.wHour, t.wMinute, t.wDay, t.wMonth, t.wYear)
}

fn paint() {
    let Some((hwnd, theme, scale, vis, slide, bottom, dock_right, mon, hover_t)) = with(|c| (c.hwnd, c.theme.clone(), c.scale, c.vis, c.slide, c.bottom, c.dock_right, c.mon, c.hover_t.clone())) else { return };
    let snap = system::snapshot();
    let height = px(BAR_DIP, scale);
    let badge = snap.notifications.is_some_and(|n| n > 0);
    let pinned = crate::tray::with_pinned(|i| i.len());
    let shape = shape(scale, snap.battery.is_some(), snap.input.is_some(), badge, pinned, height);
    let pos = place(mon, scale, bottom, dock_right, shape.width);
    let (hh, mm, dd, mo, yy) = now();
    let sig = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (snap.volume, snap.online, snap.battery, snap.input, snap.notifications, (hh, mm, dd, mo, yy), (vis.to_bits(), slide, pos, hover_t.iter().map(|t| t.to_bits()).collect::<Vec<_>>(), shape.width, crate::tray::revision()), (lang() == Lang::Es, &theme.accent, &theme.background, &theme.foreground, &theme.style, crate::skin::generation()), KEY_FOCUS.load(Ordering::Relaxed)).hash(&mut h);
        h.finish()
    };
    if with(|c| std::mem::replace(&mut c.sig, sig) == sig).unwrap_or(true) {
        return;
    }
    with(|c| {
        c.shape = shape.clone();
        c.pos = pos;
    });
    unsafe {
        let Some((x, y)) = pos.filter(|_| vis > 0.0) else {
            let _ = ShowWindow(hwnd, SW_HIDE);
            return;
        };
        let (w, h) = (shape.width, height);
        let (bg, fg) = (rgb(&theme.background), rgb(&theme.foreground));
        let st = style(&theme);
        if let Some(mut kept) = crate::surface::frame(hwnd, (w, h)) {
            let mem = kept.dc;
            let buf = kept.pixels();
            let skin = crate::skin::Skin::of(&theme, hwnd, R { x, y, w, h }, scale, if theme.dock_hide || theme.dock_auto { crate::skin::Backdrop::Reveal } else { crate::skin::Backdrop::Bar });
            let radius = px(st.radius, scale);
            fill_round_a(buf, w, h, R { x: 0, y: 0, w, h }, radius, bg, skin.alpha(st.opacity));
            if skin.ring() {
                let edge = crate::theme::mix(fg, bg, 0.14);
                crate::center_paint::Canvas { buf: &mut *buf, size: (w, h), scale, family: &theme.font_family }.ring(R { x: 0, y: 0, w, h }, radius, scale.max(1.0), edge);
            }
            skin.finish(buf, w, (w, h), radius, scale);
            let theme = skin.inked(theme, buf, w, (w, h));
            let (fg, accent) = (rgb(&theme.foreground), rgb(&theme.accent));
            // el estado del sistema es un solo bloque: abre Quick Settings
            fill_round_a(buf, w, h, shape.status, px(11, scale), fg, 0.06);
            let parts = [(Part::News, shape.news), (Part::Status, shape.status), (Part::Clock, shape.clock), (Part::Desktop, shape.desktop), (Part::Chevron, shape.chevron)].into_iter().chain(shape.tray.iter().enumerate().map(|(i, r)| (Part::Tray(i), *r)));
            for (part, r) in parts {
                let t = hover_t.get(part.index()).copied().unwrap_or(0.0);
                if t > 0.0 {
                    fill_round_a(buf, w, h, r, px(10, scale), fg, 0.12 * ease(t));
                }
            }
            if KEY_FOCUS.load(Ordering::Relaxed) {
                fill_round_a(buf, w, h, shape.chevron, px(10, scale), accent, 0.5);
            }
            let rule = R { x: shape.desktop.x + shape.desktop.w / 2 - px(1, scale), y: shape.desktop.y + px(4, scale), w: px(2, scale), h: shape.desktop.h - 2 * px(4, scale) };
            fill_round_a(buf, w, h, rule, px(1, scale), fg, 0.3);
            draw_label(buf, w, h, shape.news, GLYPH_NEWS, ICONS, scale, fg, theme.font_size.max(11) + 3);
            draw_label(buf, w, h, shape.chevron, GLYPH_CHEVRON, ICONS, scale, fg, theme.font_size.max(11) + 1);
            draw_tray(buf, w, h, &shape.tray, &hover_t, scale);
            draw_status(buf, w, h, &shape, &snap, &theme, scale, fg, accent);
            draw_clock(buf, w, h, shape.clock, snap.notifications.unwrap_or(0), (hh, mm, dd, mo, yy), &theme, scale, fg, accent);
            let pos = POINT { x, y: y + if bottom { slide } else { -slide } };
            let sz = SIZE { cx: w, cy: h };
            let src = POINT::default();
            let bf = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: (vis.clamp(0.0, 1.0) * 255.0).round() as u8, AlphaFormat: 1 };
            let _ = UpdateLayeredWindow(hwnd, None, Some(&pos), Some(&sz), mem, Some(&src), COLORREF(0), Some(&bf), ULW_ALPHA);
        }
        if !IsWindowVisible(hwnd).as_bool() {
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    publish(&snap, &shape, height);
}

// Apagar un glifo es bajarle el color: el texto se compone con su propio alfa, sin conocer el fondo.
fn dim(c: (u8, u8, u8), alpha: f32) -> (u8, u8, u8) {
    let f = |v: u8| (v as f32 * alpha) as u8;
    (f(c.0), f(c.1), f(c.2))
}

fn draw_tray(buf: &mut [u32], w: i32, h: i32, cells: &[R], hover_t: &[f32], scale: f32) {
    let side = px(TRAY_ICON_DIP, scale);
    crate::tray::with_pinned(|icons| {
        for (i, (icon, cell)) in icons.iter().zip(cells).enumerate() {
            let lift = (hover_t.get(FIXED_PARTS + i).copied().unwrap_or(0.0) * px(1, scale) as f32) as i32;
            let (ox, oy) = (cell.x + (cell.w - side) / 2, cell.y + (cell.h - side) / 2 - lift);
            for (k, p) in crate::tray_flyout::scaled(&icon.bgra, icon.size, side).into_iter().enumerate() {
                let (x, y) = (ox + (k as i32 % side), oy + (k as i32 / side));
                if x >= 0 && x < w && y >= 0 && y < h {
                    crate::dock::blend(&mut buf[(y * w + x) as usize], p);
                }
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_status(buf: &mut [u32], w: i32, h: i32, shape: &Shape, snap: &Snapshot, theme: &Theme, scale: f32, fg: (u8, u8, u8), accent: (u8, u8, u8)) {
    let (side, glyph, gap) = (px(SIDE_DIP, scale), px(GLYPH_DIP, scale), px(GAP_DIP, scale));
    let r = shape.status;
    let cell = |x: i32, wd: i32| R { x, y: r.y, w: wd, h: r.h };
    let font = theme.font_size.max(11) + 3;
    let mut x = r.x + side;
    let muted_col = rgb(&theme.muted);
    let net = if snap.online == Some(false) { muted_col } else { fg };
    draw_label(buf, w, h, cell(x, glyph), GLYPH_NET, ICONS, scale, net, font);
    x += glyph + gap;
    let muted = snap.volume.is_some_and(|(_, m)| m);
    draw_label(buf, w, h, cell(x, glyph), if muted { GLYPH_MUTE } else { GLYPH_VOLUME }, ICONS, scale, if muted { muted_col } else { fg }, font);
    if let Some((pct, charging)) = snap.battery {
        let col = if charging { accent } else if pct < 20 { theme.urgent.as_deref().map(rgb).unwrap_or(accent) } else { fg };
        draw_label(buf, w, h, shape.battery, &format!("{} {pct}", if charging { GLYPH_CHARGING } else { GLYPH_BATTERY }), ICONS, scale, col, font - 4);
    }
    if let Some(code) = snap.input {
        draw_label(buf, w, h, shape.input, &String::from_utf16_lossy(&code), &theme.font_family, scale, fg, theme.font_size);
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_clock(buf: &mut [u32], w: i32, h: i32, r: R, count: usize, now: (u16, u16, u16, u16, u16), theme: &Theme, scale: f32, fg: (u8, u8, u8), accent: (u8, u8, u8)) {
    let (hh, mm, dd, mo, yy) = now;
    let gap = px(GAP_DIP, scale);
    let badge = count > 0;
    let bell_w = if badge { px(BADGE_DIP, scale) + gap } else { 0 };
    let half = r.h / 2;
    let top = R { x: r.x, y: r.y + px(1, scale), w: r.w - bell_w, h: half };
    let bottom = R { y: r.y + half, h: half - px(1, scale), ..top };
    draw_label(buf, w, h, top, &clock_text(hh, mm), &theme.font_family, scale, fg, theme.font_size + 2);
    raster(buf, w, h, bottom, &date_text(dd, mo, yy, PCWSTR::null()), &theme.font_family, scale, dim(fg, 0.75), 11, crate::text::REGULAR, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    if badge {
        let d = px(BADGE_DIP, scale);
        let b = R { x: r.x + r.w - d - px(2, scale), y: r.y + (r.h - d) / 2, w: d, h: d };
        fill_round_a(buf, w, h, b, d / 2, accent, 1.0);
        let label = if count > 9 { "9+".to_string() } else { count.to_string() };
        draw_label(buf, w, h, b, &label, &theme.font_family, scale, crate::theme::contrasting_color(accent), 11);
    }
}

fn publish(snap: &Snapshot, shape: &Shape, height: i32) {
    let Some(hwnd) = with(|c| c.hwnd) else { return };
    let node = |label: String, r: R| {
        let mut n = accesskit::Node::new(accesskit::Role::Button);
        n.set_label(label);
        n.set_bounds(accesskit::Rect::new(r.x as f64, 0.0, (r.x + r.w) as f64, height as f64));
        n.add_action(accesskit::Action::Click);
        n
    };
    let (hh, mm, dd, mo, yy) = now();
    let clock = format!("{} {} {}", t(K::DateTime), clock_text(hh, mm), date_text(dd, mo, yy, PCWSTR::null()));
    let clock = match snap.notifications {
        Some(n) if n > 0 => format!("{clock} · {n}"),
        _ => clock,
    };
    let mut nodes = crate::tray::with_pinned(|icons| icons.iter().zip(&shape.tray).enumerate().map(|(i, (icon, r))| (format!("tray:{i}"), node(if icon.tip.is_empty() { icon.exe.clone() } else { icon.tip.lines().next().unwrap_or_default().to_string() }, *r))).collect::<Vec<_>>());
    nodes.push(("news".to_string(), node(t(K::News).to_string(), shape.news)));
    nodes.push(("chevron".to_string(), node(t(K::SystemTray).to_string(), shape.chevron)));
    // el idioma es un botón aparte: el nodo de estado termina donde empieza
    let status = R { w: if shape.input.w > 0 { shape.input.x - shape.status.x } else { shape.status.w }, ..shape.status };
    nodes.push(("status".to_string(), node(status_label(snap), status)));
    if let Some(code) = snap.input {
        nodes.push(("input".to_string(), node(format!("{} · {}", t(K::InputLanguage), String::from_utf16_lossy(&code)), shape.input)));
    }
    nodes.push(("clock".to_string(), node(clock, shape.clock)));
    nodes.push(("desktop".to_string(), node(t(K::ShowDesktop).to_string(), shape.desktop)));
    crate::accessibility::publish(hwnd, "Winarchy", (shape.width, height), nodes, None);
}

// Menú contextual nativo, como el de la taskbar de Windows: los ajustes del glifo bajo el cursor.
unsafe fn context_menu(h: HWND, entries: &[(K, MenuEntry)]) {
    let mut at = POINT::default();
    let _ = GetCursorPos(&mut at);
    menu_with(h, entries, None, Vec::new(), None, at)
}

// Lo que hace una fila que va antes de los ajustes.
#[derive(Clone, Debug)]
enum Lead {
    Nothing,
    Wifi(crate::wifi::Network),
    Output(Arc<str>),
    Master,
    App(Arc<str>),
}

// Salidas (solo si hay para elegir), volumen general y uno por app.
fn volume_rows((percent, muted): (u32, bool), mixer: Option<crate::mixer::Mixer>) -> Vec<(crate::menu::Row, Lead)> {
    use crate::menu::Row;
    let silent = mixer.is_none();
    let mixer = mixer.unwrap_or_default();
    let outputs = if mixer.outputs.len() > 1 { mixer.outputs } else { Vec::new() };
    let divided = !outputs.is_empty();
    let mut rows: Vec<_> = outputs.into_iter().map(|o| (Row { current: Some(o.current), ..o.name.into() }, Lead::Output(o.id))).collect();
    rows.push((Row { divider: divided, level: Some((percent as f32 / 100.0, muted)), ..t(K::VolumeTitle).to_string().into() }, Lead::Master));
    rows.extend(mixer.apps.into_iter().enumerate().map(|(i, a)| (Row { divider: i == 0, level: Some((a.level, a.muted)), ..a.name.into() }, Lead::App(a.exe))));
    if silent {
        rows.push((Row { enabled: false, ..t(K::VolumeNoAnswer).to_string().into() }, Lead::Nothing));
    }
    rows
}

fn level_command(lead: &Lead, change: crate::menu::Change) -> Option<system::Audio> {
    use crate::menu::Change::{Mute, Set};
    let percent = |v: f32| (v * 100.0).round() as u32;
    Some(match (lead, change) {
        (Lead::Master, Set(v)) => system::Audio::Set(percent(v)),
        (Lead::Master, Mute(_)) => system::Audio::ToggleMute,
        (Lead::App(exe), Set(v)) => system::Audio::SetApp(exe.clone(), percent(v)),
        (Lead::App(exe), Mute(on)) => system::Audio::MuteApp(exe.clone(), on),
        _ => return None,
    })
}

// Clic izquierdo en el estado: un panel con el estado y el control del glifo (volumen por app y salidas) sobre sus ajustes.
unsafe fn status_panel(h: HWND, status: StatusPart, at: POINT) {
    let entries = context_entries(Part::Status, status);
    match status {
        StatusPart::Volume => {
            let mixer = crate::dock_menu::in_time(|| {
                system::com_init();
                Some(crate::mixer::read())
            });
            let rows = volume_rows(system::snapshot().volume.unwrap_or_default(), mixer);
            let leads: Vec<Lead> = rows.iter().map(|(_, lead)| lead.clone()).collect();
            let on_level: crate::menu::OnLevel = Rc::new(move |i, change| {
                if let Some(command) = leads.get(i).and_then(|lead| level_command(lead, change)) {
                    system::audio(command);
                }
            });
            menu_with(h, &entries, None, rows, Some(on_level), at)
        }
        StatusPart::Network => {
            let online = system::snapshot().online.unwrap_or(false);
            menu_with(h, &entries, Some(t(if online { K::Online } else { K::Offline }).to_string()), Vec::new(), None, at)
        }
        StatusPart::Battery => {
            let header = crate::metrics::battery().map(|(p, charging)| format!("{p}%{}", if charging { format!(" · {}", t(K::Charging)) } else { String::new() }));
            menu_with(h, &entries, header, Vec::new(), None, at)
        }
        StatusPart::Input => {}
    }
}

unsafe fn menu_with(h: HWND, entries: &[(K, MenuEntry)], header: Option<String>, mut lead: Vec<(crate::menu::Row, Lead)>, on_level: Option<crate::menu::OnLevel>, at: POINT) {
    use crate::menu::Row;
    if entries.is_empty() && header.is_none() {
        return;
    }
    // sin Explorer no hay panel de Wi-Fi: las redes van arriba del menú de red
    if matches!(entries.first(), Some((K::MenuNetworkSettings, _))) && crate::session_shell_active() {
        match crate::wifi::scan() {
            crate::wifi::Scan::Networks(list) => lead.extend(list.into_iter().map(|n| (n.label().into(), Lead::Wifi(n)))),
            crate::wifi::Scan::Denied => lead.push((Row { enabled: false, ..t(K::WifiDenied).to_string().into() }, Lead::Nothing)),
            crate::wifi::Scan::Unavailable => {}
        }
    }
    let (mut rows, lead): (Vec<Row>, Vec<Lead>) = lead.into_iter().unzip();
    rows.extend(entries.iter().enumerate().map(|(i, (key, _))| Row { divider: i == 0 && !lead.is_empty(), ..t(*key).to_string().into() }));
    let previous = GetForegroundWindow();
    let Some((theme, scale)) = with(|c| (c.theme.clone(), c.scale)) else { return };
    let chosen = crate::menu::pick_with(header, on_level, &rows, (at.x, at.y), crate::menu::Anchor::BottomLeft, &theme, scale);
    // sin esto la app del usuario queda desactivada y el teclado no llega a ningún lado hasta el próximo clic
    if previous != h && IsWindow(previous).as_bool() {
        let _ = SetForegroundWindow(previous);
    }
    let Some(i) = chosen else { return };
    match lead.get(i) {
        Some(Lead::Wifi(network)) => crate::wifi::connect(network.clone()),
        Some(Lead::Output(id)) => system::audio(system::Audio::Output(id.clone())),
        Some(_) => {}
        None => match entries[i - lead.len()].1 {
            MenuEntry::Open(target) => crate::dock_menu::launch(target, ""),
            MenuEntry::Mute => system::audio(system::Audio::ToggleMute),
        },
    }
}

fn send_tray(index: usize, gesture: crate::tray::Gesture) {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    if let Some((hwnd, uid, guid)) = crate::tray::with_pinned(|v| v.get(index).map(|i| (i.hwnd, i.uid, i.guid))) {
        crate::tray::click_identity(hwnd, uid, guid, gesture, (p.x, p.y));
    }
}

// Mostrar escritorio: minimiza las ventanas de aplicación visibles y la segunda vez restaura las mismas. Sin Explorer
// los comandos de Shell_TrayWnd no existen (ese HWND es el host de bandeja propio), así que no se depende de ellos.
thread_local! { static MINIMIZED: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) }; }

unsafe extern "system" fn collect_app_window(hwnd: HWND, list: LPARAM) -> BOOL {
    let list = &mut *(list.0 as *mut Vec<isize>);
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() || GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
        return TRUE;
    }
    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    if ex & WS_EX_TOOLWINDOW.0 != 0 || ex & WS_EX_NOACTIVATE.0 != 0 || GetWindowTextLengthW(hwnd) == 0 {
        return TRUE;
    }
    let mut class = [0u16; 64];
    let len = GetClassNameW(hwnd, &mut class) as usize;
    let class = String::from_utf16_lossy(&class[..len]);
    if !(class.starts_with("WinarchyShell") || matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")) {
        list.push(hwnd.0 as isize);
    }
    TRUE
}

pub(crate) fn toggle_desktop() {
    let restore = MINIMIZED.with(|m| std::mem::take(&mut *m.borrow_mut()));
    unsafe {
        if !restore.is_empty() {
            for h in restore.iter().rev() {
                let hwnd = HWND(*h as *mut _);
                if IsWindow(hwnd).as_bool() && IsIconic(hwnd).as_bool() {
                    let _ = ShowWindowAsync(hwnd, SW_RESTORE);
                }
            }
            return;
        }
        let mut found: Vec<isize> = Vec::new();
        let _ = EnumWindows(Some(collect_app_window), LPARAM(&mut found as *mut _ as isize));
        for h in &found {
            let _ = ShowWindowAsync(HWND(*h as *mut _), SW_SHOWMINNOACTIVE);
        }
        MINIMIZED.with(|m| *m.borrow_mut() = found);
    }
}

// El flyout nace sobre el chevron, a la derecha como en Windows.
pub fn open_tray() {
    let Some((r, pos, mon, bottom, scale, theme, slide)) = with(|c| (c.shape.chevron, c.pos, c.mon, c.bottom, c.scale, c.theme.clone(), c.slide)) else { return };
    let Some((x, y)) = pos else { return };
    let y = y + if bottom { slide } else { -slide };
    let button = R { x: x + r.x, y: y + r.y, w: r.w, h: r.h };
    if !crate::tray_flyout::toggle(button, mon, bottom, scale, &theme) {
        crate::dock::show_tray();
    }
}

fn activate(part: Part) {
    let name = match part {
        Part::Clock if crate::center::available() => {
            if let Some((mon, bottom, scale, theme)) = with(|c| (c.mon, c.bottom, c.scale, c.theme.clone())) {
                crate::center::toggle(mon, bottom, scale, &theme);
            }
            return;
        }
        // sin Explorer nadie atiende Win+A: el panel propio, sobre la píldora
        Part::Status if crate::session_shell_active() => {
            if let Some((h, r, Some((x, y)))) = with(|c| (c.hwnd, c.shape.status, c.pos)) {
                unsafe { status_panel(h, StatusPart::Volume, POINT { x: x + r.x, y }) };
            }
            return;
        }
        Part::Status => "show-quick-settings.flag",
        Part::Clock => "show-notifications.flag",
        Part::Desktop => return toggle_desktop(),
        Part::Chevron => return open_tray(),
        Part::News => {
            if let Some((mon, bottom, scale, theme, state)) = with(|c| (c.mon, c.bottom, c.scale, c.theme.clone(), c.state_dir.clone())) {
                crate::news::toggle(mon, bottom, scale, &theme, &state);
            }
            return;
        }
        Part::Tray(i) => return send_tray(i, crate::tray::Gesture::Left),
    };
    if let Some(dir) = with(|c| c.state_dir.clone()) {
        let _ = std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join(name));
    }
}

unsafe fn start_anim(h: HWND) {
    if with(|c| std::mem::replace(&mut c.anim_on, true)) == Some(false) {
        SetTimer(h, T_ANIM, ANIM_MS, None);
    }
}

unsafe fn anim_tick(h: HWND) {
    let busy = with(|c| {
        let dt = c.last.map_or(ANIM_MS as f32, |l| l.elapsed().as_secs_f32() * 1000.0).min(64.0);
        c.last = Some(std::time::Instant::now());
        let mut busy = false;
        let parts = [Part::Status, Part::Clock, Part::Desktop, Part::Chevron, Part::News].into_iter().chain((0..c.shape.tray.len()).map(Part::Tray));
        c.hover_t.resize(FIXED_PARTS + c.shape.tray.len(), 0.0);
        for part in parts {
            let target = if c.hover == Some(part) { 1.0 } else { 0.0 };
            let i = part.index();
            c.hover_t[i] = approach(c.hover_t[i], target, dt, crate::tune::HOVER_MS);
            busy |= c.hover_t[i] != target;
        }
        busy
    })
    .unwrap_or(false);
    paint();
    if !busy {
        let _ = KillTimer(h, T_ANIM);
        with(|c| {
            c.anim_on = false;
            c.last = None;
        });
    }
}

// Tooltip nativo con una sola herramienta que sigue a la parte bajo el mouse (TTF_SUBCLASS: él mismo recibe los mensajes del mouse).
unsafe fn make_tip(owner: HWND) -> HWND {
    // La clase tooltips_class32 solo existe una vez cargado comctl32.
    let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_WIN95_CLASSES });
    let tip = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, PCWSTR::null(), WINDOW_STYLE(WS_POPUP.0 | TTS_NOPREFIX | TTS_ALWAYSTIP), 0, 0, 0, 0, owner, None, GetModuleHandleW(PCWSTR::null()).map(|m| HINSTANCE(m.0)).unwrap_or_default(), None).unwrap_or_default();
    let ti = TTTOOLINFOW { cbSize: TOOLINFO_V1_SIZE, uFlags: TTF_SUBCLASS, hwnd: owner, uId: 1, ..Default::default() };
    SendMessageW(tip, TTM_ADDTOOLW, WPARAM(0), LPARAM(&ti as *const _ as isize));
    tip
}

fn part_tip(part: Part) -> String {
    match part {
        Part::Tray(i) => crate::tray::with_pinned(|icons| icons.get(i).map(|icon| if icon.tip.is_empty() { icon.exe.clone() } else { icon.tip.lines().next().unwrap_or_default().to_string() })).unwrap_or_default(),
        Part::Desktop => t(K::ShowDesktop).to_string(),
        Part::Chevron => t(K::SystemTray).to_string(),
        Part::News => t(K::News).to_string(),
        Part::Status | Part::Clock => String::new(),
    }
}

unsafe fn point_tip(part: Option<Part>) {
    let Some((tip, hwnd, rect)) = with(|c| {
        let r = match part {
            Some(Part::Tray(i)) => c.shape.tray.get(i).copied(),
            Some(Part::Desktop) => Some(c.shape.desktop),
            Some(Part::Chevron) => Some(c.shape.chevron),
            Some(Part::News) => Some(c.shape.news),
            _ => None,
        }
        .unwrap_or_default();
        (c.tip, c.hwnd, RECT { left: r.x, top: 0, right: r.x + r.w, bottom: if r.w > 0 { px(BAR_DIP, c.scale) } else { 0 } })
    }) else { return };
    let mut text: Vec<u16> = part.map(part_tip).unwrap_or_default().encode_utf16().chain(std::iter::once(0)).collect();
    let ti = TTTOOLINFOW { cbSize: TOOLINFO_V1_SIZE, hwnd, uId: 1, rect, lpszText: PWSTR(text.as_mut_ptr()), ..Default::default() };
    SendMessageW(tip, TTM_NEWTOOLRECTW, WPARAM(0), LPARAM(&ti as *const _ as isize));
    SendMessageW(tip, TTM_UPDATETIPTEXTW, WPARAM(0), LPARAM(&ti as *const _ as isize));
}

fn hit_at(x: i32, y: i32) -> Option<Part> {
    with(|c| hit(&c.shape, x, y, px(BAR_DIP, c.scale))).flatten()
}

fn client(lp: LPARAM) -> (i32, i32) {
    ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32)
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_GETOBJECT {
        if let Some(r) = crate::accessibility::get_object(h, wp, lp) {
            return r;
        }
    }
    match m {
        WM_NCDESTROY => crate::accessibility::destroy(h),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_TIMER if wp.0 == T_SECOND => {
            paint();
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == T_ANIM => {
            anim_tick(h);
            return LRESULT(0);
        }
        WM_SYNC => {
            paint();
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let (x, y) = client(lp);
            let part = hit_at(x, y);
            if with(|c| std::mem::replace(&mut c.hover, part)) != Some(part) {
                point_tip(part);
                start_anim(h);
            }
            if let Some(tip) = with(|c| c.tip) {
                let msg = MSG { hwnd: h, message: m, wParam: wp, lParam: lp, ..Default::default() };
                SendMessageW(tip, TTM_RELAYEVENT, WPARAM(0), LPARAM(&msg as *const _ as isize));
            }
            if with(|c| std::mem::replace(&mut c.tracking, true)) == Some(false) {
                let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 });
            }
            return LRESULT(0);
        }
        MOUSE_LEAVE => {
            with(|c| {
                c.hover = None;
                c.tracking = false;
                c.pressed = None;
            });
            start_anim(h);
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let (x, y) = client(lp);
            let part = hit_at(x, y);
            with(|c| c.pressed = part);
            return LRESULT(0);
        }
        WM_LBUTTONDBLCLK => {
            let (x, y) = client(lp);
            let part = hit_at(x, y);
            if let Some(Part::Tray(i)) = part {
                with(|c| c.pressed = None);
                send_tray(i, crate::tray::Gesture::LeftDouble);
            } else {
                with(|c| c.pressed = part);
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let (x, y) = client(lp);
            let down = with(|c| c.pressed.take()).flatten();
            if let (Some(d), Some(u)) = (down, hit_at(x, y)) {
                if d == u {
                    let status = with(|c| status_part(&c.shape, c.scale, x)).unwrap_or(StatusPart::Volume);
                    if u == Part::Status && status == StatusPart::Input {
                        crate::metrics::next_input_language();
                    } else if u == Part::Status && crate::session_shell_active() {
                        let mut at = POINT::default();
                        let _ = GetCursorPos(&mut at);
                        status_panel(h, status, at);
                    } else {
                        activate(u);
                    }
                }
            }
            return LRESULT(0);
        }
        WM_MBUTTONUP => {
            let (x, y) = client(lp);
            match hit_at(x, y) {
                Some(Part::Status) => system::audio(system::Audio::ToggleMute),
                Some(Part::Tray(i)) => send_tray(i, crate::tray::Gesture::Middle),
                _ => {}
            }
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            let (x, y) = client(lp);
            match hit_at(x, y) {
                Some(Part::Chevron) => open_tray(),
                Some(Part::Tray(i)) => send_tray(i, crate::tray::Gesture::Right),
                Some(part @ (Part::Status | Part::Clock)) => {
                    let status = with(|c| status_part(&c.shape, c.scale, x)).unwrap_or(StatusPart::Volume);
                    context_menu(h, &context_entries(part, status));
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            // La rueda llega en coordenadas de pantalla.
            let mut p = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
            let _ = ScreenToClient(h, &mut p);
            if hit_at(p.x, p.y) == Some(Part::Status) {
                let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as i32;
                system::audio(system::Audio::Adjust(wheel_step(delta)));
            }
            return LRESULT(0);
        }
        m if m == crate::accessibility::WM_ACTION => {
            for (key, action) in crate::accessibility::actions(h, wp.0) {
                if action == accesskit::Action::Click && key == "input" {
                    crate::metrics::next_input_language();
                } else if action == accesskit::Action::Click {
                    activate(match key.strip_prefix("tray:").and_then(|i| i.parse().ok()) {
                        Some(i) => Part::Tray(i),
                        None if key == "status" => Part::Status,
                        None if key == "desktop" => Part::Desktop,
                        None if key == "chevron" => Part::Chevron,
                        None if key == "news" => Part::News,
                        None => Part::Clock,
                    });
                }
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, m, wp, lp)
}

// Un cambio de estado del sistema pide repintar sin esperar al reloj de un segundo.
pub fn notify() {
    let h = HWND_ATOMIC.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), WM_SYNC, WPARAM(0), LPARAM(0));
        }
    }
}

#[cfg(test)]
#[path = "cluster_tests.rs"]
mod tests;
