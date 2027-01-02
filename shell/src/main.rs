#![windows_subsystem = "windows"]

mod apps;
#[cfg(test)]
mod bench_tests;
mod accessibility;
mod dock;
mod desktop;
mod desktop_view;
mod dock_drop;
mod dock_menu;
mod dock_recent;
mod dock_thumb;
mod calendar;
mod calendars;
mod clipboard;
mod clipboard_history;
mod cluster;
mod power;
mod world;
mod wpn;
mod center;
mod center_images;
mod center_model;
mod center_paint;
mod text;
mod center_view;
mod news;
mod news_fetch;
mod news_images;
mod news_model;
mod news_view;
mod file_search;
mod extras;
mod rescue;
mod i18n;
mod ics;
mod island;
mod layout;
mod menu;
mod media;
mod metrics;
mod mixer;
mod komorebi;
mod launcher;
mod launcher_model;
mod pill_access;
mod pipe;
mod press;
mod surface;
mod system;
mod theme;
mod tune;
mod toast_activation;
mod tray;
mod skin;
mod start;
mod switcher;
mod start_model;
mod tray_flyout;
mod taskbar;
mod tray_host;
mod tray_notifications;
mod weather_flyout;
mod zone;
mod wifi;
mod uwphost;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use i18n::{lang, t as tr, K};
use layout::{px, Hit, Inputs, Layout, PanelShape, R};
use theme::{rgb, Theme};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetDoubleClickTime, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_CMD_RELOAD: u32 = WM_APP + 2;
const WM_CMD_QUIT: u32 = WM_APP + 3;
const WM_CMD_RESTART: u32 = WM_APP + 11;

enum RestartAction { Reload, Exit }

fn restart_action(session_shell: bool) -> RestartAction {
    if session_shell { RestartAction::Reload } else { RestartAction::Exit }
}
const WM_CMD_RETURN: u32 = WM_APP + 12;
const WM_CMD_RETURN_READY: u32 = WM_APP + 44;
const WM_CMD_RETURN_FAILED: u32 = WM_APP + 45;
const WM_WORKSPACES: u32 = WM_APP + 4;
const WM_CMD_TRAY: u32 = WM_APP + 8;
const WM_CMD_TRAY_DISMISS: u32 = WM_APP + 9;
const WM_CMD_TOGGLE_DESKTOP: u32 = WM_APP + 174;
const WM_CMD_TOGGLE_CLOCK: u32 = WM_APP + 175;
const WM_CMD_DOCK_FOCUS: u32 = WM_APP + 10;
const WM_CMD_START: u32 = WM_APP + 13;
const WM_CMD_NOTIFICATIONS: u32 = WM_APP + 176;
const WM_CMD_NEWS: u32 = WM_APP + 179;
const WM_NOTICE: u32 = WM_APP + 177;
const WM_UWPHOST_DEGRADED: u32 = WM_APP + 178;
const WM_VOLUME: u32 = WM_APP + 46;
const WM_MEDIA: u32 = WM_APP + 47;
const WM_CMD_SWITCHER_SHOW: u32 = WM_APP + 100;
const WM_CMD_SWITCHER_HIDE: u32 = WM_APP + 101;
const WM_CMD_MENU_OPEN: u32 = WM_APP + 103;
const WM_CMD_MENU_FILL: u32 = WM_APP + 104;
const WM_CMD_MENU_RELEASE: u32 = WM_APP + 105;
const WM_CMD_DOCK_PIN: u32 = WM_APP + 43;
const WM_CMD_FOCUS_WINDOW: u32 = WM_APP + 102;
const WM_EXPAND: u32 = WM_APP + 5;
const WM_COLLAPSE: u32 = WM_APP + 6;
const WM_ISLAND_CHECK: u32 = WM_APP + 7;
const WM_MOUSELEAVE: u32 = 0x02A3;
const EXPAND_SECS: u64 = 6;
const TIMER_TICK: usize = 1;
const TIMER_ANIM: usize = 2;
const TIMER_FLASH: usize = 4;
const TIMER_HOVER: usize = 5;
const FLASH_MS: u32 = 800;
const NOTICE_MS: u32 = 6000;
const HOVER_MS: u32 = 120;
const PILL_MAX_W: i32 = 1400;
const COVER_RADIUS_DIP: i32 = 6;
const FADE_SECS: f32 = 0.26;
const FADE_CASCADE: f32 = 0.7;
static RETURN_TO_EXPLORER_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct State {
    session_shell: bool,
    state_dir: PathBuf,
    theme: Theme,
    theme_path: PathBuf,
    theme_mtime: Option<SystemTime>,
    scale: f32,
    pill: HWND,
    strip: HWND,
    cur_w: f32,
    vel: f32,
    target_w: f32,
    cur_h: f32,
    vel_h: f32,
    target_h: f32,
    anim_last: Option<std::time::Instant>,
    last_minute: u16,
    hidden: bool,
    expand_until: Option<std::time::Instant>,
    last_vol: Option<(u32, bool)>,
    osd_until: Option<std::time::Instant>,
    last_ws: Vec<komorebi::Workspaces>,
    // (cuándo, monitor, workspace) del último cambio pedido desde la isla
    asked: Option<(std::time::Instant, usize, usize)>,
    flash_title: Option<String>,
    last_label: String,
    tracking: bool,
    pressed: Option<Hit>,
    pinned: bool,
    panel: Option<Panel>,
    panel_shown: Option<Panel>,
    layout: Layout,
    pill_mon: RECT,
    layout_sig: Vec<(i32, i32, i32, i32, u32)>,
    fade: f32,
    was_open: bool,
    osd_p: Option<f32>,
    target_p: Option<f32>,
    clock_open: bool,
    // Vista de calendarios dentro del panel del reloj, y el proveedor cuya ayuda muestra.
    setup: bool,
    panel_floor: i32,
    help: usize,
    cal_ym: (i64, u32),
    cal_sel: i64,
    countdown: Option<String>,
    countdown_minute: u16,
    island_mode: island::Mode,
    under: island::Under,
    // Lugar de la píldora completa: contra él se busca la ventana de abajo, nunca contra la línea.
    full: apps::Rect,
    noticed: Vec<i64>,
    notice_until: Option<std::time::Instant>,
}

impl State {
    unsafe fn new(session_shell: bool, state_dir: PathBuf, theme: Theme, theme_path: PathBuf, scale: f32, (pill, strip): (HWND, HWND), pill_mon: RECT) -> State {
        State { session_shell, state_dir, theme_mtime: Theme::stamp(&theme_path), theme, theme_path, scale, pill, strip, cur_w: 0.0, vel: 0.0, target_w: 0.0, cur_h: 0.0, vel_h: 0.0, target_h: 0.0, anim_last: None, last_minute: 99, hidden: false, expand_until: None, last_vol: None, osd_until: None, last_ws: Vec::new(), asked: None, flash_title: None, last_label: String::new(), tracking: false, pressed: None, pinned: false, panel: None, panel_shown: None, layout: Layout::default(), pill_mon, layout_sig: layout_sig(), fade: 1.0, was_open: false, osd_p: None, target_p: None, clock_open: false, setup: false, panel_floor: 0, help: 0, cal_ym: (1970, 1), cal_sel: 0, countdown: None, countdown_minute: 99, island_mode: Default::default(), under: Default::default(), full: Default::default(), noticed: Vec::new(), notice_until: None }
    }
}

// Contenido del panel expandido; se rearma en cada tick mientras la isla está abierta.
#[derive(Clone)]
struct Panel {
    media: Option<media::Media>,
    weather: Option<extras::Weather>,
    notes: String,
    cal: Option<CalView>,
    today: Vec<AgendaLine>,
    setup: Option<SetupView>,
    floor: i32,
    // alto que tenía con el bloque grande: al vencer no se achica bajo el puntero
    held: i32,
    next: Option<Hero>,
}

#[derive(Clone)]
struct Hero {
    when: String,
    title: String,
    range: String,
    join: Option<String>,
}

#[derive(Clone, Default)]
struct AgendaLine {
    time: String,
    title: String,
    join: Option<String>,
    // La que está en curso o sigue; las terminadas van apagadas.
    next: bool,
    past: bool,
}

impl AgendaLine {
    fn text(&self) -> String {
        match self.time.as_str() {
            "" => self.title.clone(),
            // el guion de la columna no dice nada leído en voz alta
            ALL_DAY => format!("{}  {}", tr(K::AllDay), self.title),
            time => format!("{time}  {}", self.title),
        }
    }
}

#[derive(Clone)]
struct SetupView {
    names: Vec<String>,
    status: String,
    help: usize,
}

// Panel del reloj: mes con marcas de días con eventos y la agenda del día elegido.
#[derive(Clone)]
struct CalView {
    title: String,
    rows: usize,
    cells: Vec<Option<u32>>,
    today: Option<u32>,
    sel: Option<u32>,
    marks: Vec<bool>,
    agenda: Vec<AgendaLine>,
    world: String,
}

#[derive(Debug, PartialEq, Eq)]
enum DockChange {
    Enable,
    Disable,
    Update,
    None,
}

fn dock_change(previous: bool, current: bool) -> DockChange {
    match (previous, current) {
        (false, true) => DockChange::Enable,
        (true, false) => DockChange::Disable,
        (true, true) => DockChange::Update,
        (false, false) => DockChange::None,
    }
}

const AGENDA_LINES: usize = 3;
const ALL_DAY: &str = "—";
pub(crate) struct Host {
    hwnd: isize,
    pub(crate) session_shell: bool,
    pub(crate) root: std::path::PathBuf,
}

// sin inicializar (tests) no hay isla a la que avisar ni log donde escribir
pub(crate) static HOST: std::sync::OnceLock<Host> = std::sync::OnceLock::new();
// el aviso y, si el clic sobre él abre algo, la carpeta
static NOTICE: std::sync::Mutex<Option<(String, Option<String>)>> = std::sync::Mutex::new(None);
static NOTICE_TARGET: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub(crate) fn notify(text: &str) {
    notify_opening(text, None);
}

fn notify_opening(text: &str, target: Option<String>) {
    let Some(host) = HOST.get() else { return };
    *NOTICE.lock().unwrap() = Some((text.to_owned(), target));
    unsafe {
        let _ = PostMessageW(HWND(host.hwnd as *mut _), WM_NOTICE, WPARAM(0), LPARAM(0));
    }
}

const DBT_DEVICEARRIVAL: usize = 0x8000;

// DEV_BROADCAST_VOLUME de dbt.h
#[repr(C)]
struct DevBroadcastVolume {
    size: u32,
    device_type: u32,
    reserved: u32,
    unit_mask: u32,
    flags: u16,
}

unsafe fn arrived_drives(data: *const DevBroadcastVolume) -> Option<String> {
    const DBT_DEVTYP_VOLUME: u32 = 2;
    const DBTF_NET: u16 = 2;
    // el tipo está en la cabecera común: se lee antes de tratar el puntero como volumen
    if data.is_null() || std::ptr::addr_of!((*data).device_type).read_unaligned() != DBT_DEVTYP_VOLUME || (*data).flags & DBTF_NET != 0 {
        return None;
    }
    drive_letters((*data).unit_mask)
}

fn drive_letters(mask: u32) -> Option<String> {
    let letters: Vec<String> = (0..26u8).filter(|i| mask & (1 << i) != 0).map(|i| format!("{}:", (b'A' + i) as char)).collect();
    (!letters.is_empty()).then(|| letters.join(" "))
}

fn day_in_month(days: i64, (y, m): (i64, u32)) -> Option<u32> {
    let (dy, dm, dd) = calendar::civil_from_days(days);
    ((dy, dm) == (y, m)).then_some(dd)
}

// Día que se elige al abrir un mes: hoy si es el actual, si no el 1.
pub(crate) unsafe fn toggle_clock() {
    close_weather();
    with(|s| {
        s.clock_open = !s.clock_open;
        (s.setup, s.help, s.panel_floor) = (false, 0, 0);
        s.fade = 0.0;
        if s.clock_open {
            let today = calendar::now_local().0;
            let (y, m, _) = calendar::civil_from_days(today);
            s.cal_ym = (y, m);
            s.cal_sel = today;
        }
        s.expand_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(EXPAND_SECS));
    });
    tick(with(|s| s.strip));
}

// Abrirlo pliega la isla, también fijada: los dos paneles ocuparían el mismo lugar.
unsafe fn toggle_weather(pill: HWND) {
    if close_weather() {
        return;
    }
    let mut r = RECT::default();
    if GetWindowRect(pill, &mut r).is_err() {
        return;
    }
    let (strip, mon, scale, theme) = with(|s| {
        s.expand_until = None;
        s.panel = None;
        (s.clock_open, s.setup) = (false, false);
        (s.strip, s.pill_mon, s.scale, s.theme.clone())
    });
    let _ = KillTimer(strip, TIMER_HOVER);
    let (bottom, bar) = (theme.position == "bottom", layout::bar_h(scale));
    let anchor = R { x: r.left, y: if bottom { r.bottom - bar } else { r.top }, w: r.right - r.left, h: bar };
    weather_flyout::toggle(pill, anchor, (mon.left, mon.top, mon.right, mon.bottom), bottom, scale, &theme);
    render_pill(pill);
}

// Una isla fijada vuelve a abrirse cuando el clima le deja el lugar.
pub(crate) unsafe fn close_weather() -> bool {
    let closed = weather_flyout::close();
    if closed && with(|s| s.pinned) {
        let _ = PostMessageW(with(|s| s.strip), WM_EXPAND, WPARAM(0), LPARAM(0));
    }
    closed
}

// En el monitor del cursor; sin docks, en el de la isla.
fn toggle_center() {
    if !dock::open_center() {
        let (mon, scale, theme) = with(|s| (s.pill_mon, s.scale, s.theme.clone()));
        center::toggle((mon.left, mon.top, mon.right, mon.bottom), theme.position != "bottom", scale, &theme);
    }
}

fn toggle_news() {
    let (mon, scale, theme, state_dir) = with(|s| (s.pill_mon, s.scale, s.theme.clone(), s.state_dir.clone()));
    let (mon, bottom, scale) = match dock::dock_at_cursor() {
        Some((_, mon, bottom, scale, _)) => (mon, bottom, scale),
        None => ((mon.left, mon.top, mon.right, mon.bottom), theme.position != "bottom", scale),
    };
    news::toggle(mon, bottom, scale, &theme, &state_dir);
}

pub(crate) fn session_shell_active() -> bool {
    with(|s| s.session_shell)
}

fn default_sel((y, m): (i64, u32)) -> i64 {
    let today = calendar::now_local().0;
    if day_in_month(today, (y, m)).is_some() { today } else { calendar::days_from_civil(y, m, 1) }
}

fn short(s: &str, max: usize) -> String {
    if s.chars().count() <= max { s.to_string() } else { format!("{}…", s.chars().take(max - 1).collect::<String>()) }
}

fn calendar_view(ym: (i64, u32), sel: i64, configured: bool, world: String, hero: Option<&ics::Event>) -> CalView {
    use calendar::{days_from_civil, days_in_month, MIN_DAY};
    let (rows, cells) = calendar::month_grid(ym.0, ym.1);
    let first = days_from_civil(ym.0, ym.1, 1);
    let dim = days_in_month(ym.0, ym.1) as i64;
    let feed = ics::FEED.lock().unwrap();
    let mut marks = vec![false; 32];
    for e in feed.occurrences(first * MIN_DAY, (first + dim) * MIN_DAY) {
        for d in e.start.div_euclid(MIN_DAY).max(first)..=(e.end - 1).max(e.start).div_euclid(MIN_DAY).min(first + dim - 1) {
            marks[(d - first + 1) as usize] = true;
        }
    }
    let mut day_events = feed.occurrences(sel * MIN_DAY, (sel + 1) * MIN_DAY);
    let count = day_events.len();
    day_events.retain(|e| hero.is_none_or(|h| h != e));
    let empty = if day_events.len() < count { K::NothingElse } else { K::NoEvents };
    let mut agenda = if configured { agenda_lines(&day_events, empty, now_minutes()) } else { Vec::new() };
    if hero.is_some() {
        unmark(&mut agenda);
    }
    CalView {
        title: format!("{} {}", i18n::month_name(ym.1, lang()), ym.0),
        rows,
        cells,
        today: day_in_month(calendar::now_local().0, ym),
        sel: day_in_month(sel, ym),
        marks,
        agenda,
        world,
    }
}

// con el bloque grande arriba, una segunda marca compite con él
fn unmark(lines: &mut [AgendaLine]) {
    lines.iter_mut().for_each(|l| l.next = false);
}

// Hasta AGENDA_LINES; lo que sobra se cuenta en la última.
fn agenda_lines(events: &[ics::Event], empty: K, now: i64) -> Vec<AgendaLine> {
    use calendar::MIN_DAY;
    let ended = |e: &ics::Event| e.end.max(e.start + 1) <= now;
    // solo el día de hoy tiene una "siguiente"
    let is_next = |e: &ics::Event| !e.all_day && e.end > now && e.start.div_euclid(MIN_DAY) <= now.div_euclid(MIN_DAY);
    // si no entran y falta algo, lo ya pasado cede el lugar
    let mut spare = if events.iter().any(is_next) { events.len().saturating_sub(AGENDA_LINES) } else { 0 };
    let mut events: Vec<&ics::Event> = events
        .iter()
        .filter(|e| {
            let hide = spare > 0 && !e.all_day && ended(e);
            spare -= usize::from(hide);
            !hide
        })
        .collect();
    if events.len() > AGENDA_LINES && events.iter().any(|e| !ended(e)) {
        events.sort_by_key(|e| e.all_day);
    }
    let next = events.iter().position(|e| is_next(e));
    let line = |(n, e): (usize, &&ics::Event)| {
        let time = if e.all_day { ALL_DAY.to_string() } else { clock_of(e.start) };
        AgendaLine { time, title: e.title.clone(), join: e.join.clone().filter(|_| !ended(e)), next: next == Some(n), past: ended(e) }
    };
    let plain = |title| AgendaLine { title, ..Default::default() };
    let all = events.iter().enumerate().map(line);
    match events.len() {
        0 => vec![plain(tr(empty).to_string())],
        n if n <= AGENDA_LINES => all.collect(),
        n => all.take(AGENDA_LINES - 1).chain([plain(format!("+{} {}", n - (AGENDA_LINES - 1), tr(K::More)))]).collect(),
    }
}

fn clock_of(minutes: i64) -> String {
    let m = minutes.rem_euclid(calendar::MIN_DAY);
    format!("{:02}:{:02}", m / 60, m % 60)
}

// De hoy, lo que no terminó.
fn today_events(mut events: Vec<ics::Event>, now: i64) -> Vec<ics::Event> {
    events.retain(|e| e.end.max(e.start + 1) > now);
    events
}

fn now_minutes() -> i64 {
    let (day, min) = calendar::now_local();
    day * calendar::MIN_DAY + min as i64
}

fn today_view(hero: Option<&ics::Event>) -> Vec<AgendaLine> {
    use calendar::MIN_DAY;
    if calendars::list().is_empty() {
        return Vec::new();
    }
    let now = now_minutes();
    let start = now - now.rem_euclid(MIN_DAY);
    let mut events = ics::FEED.lock().unwrap().occurrences(start, start + MIN_DAY);
    events.retain(|e| hero.is_none_or(|h| h != e));
    let mut lines = agenda_lines(&today_events(events, now), K::NothingElse, now);
    if hero.is_some() {
        unmark(&mut lines);
    }
    lines
}

fn status_text(status: calendars::Status) -> String {
    use calendars::{Problem, Status};
    match status {
        Status::Checking => tr(K::Checking).into(),
        Status::Added(n) => format!("{} {n}", tr(K::Added)),
        Status::Failed(Problem::NotALink) => tr(K::NotALink).into(),
        Status::Failed(Problem::Unreachable) => tr(K::Unreachable).into(),
        Status::Failed(Problem::NotACalendar) => tr(K::NotACalendar).into(),
        Status::NotSaved => tr(K::NotSaved).into(),
    }
}

// La descarga va en su hilo; el resultado se avisa también en la isla, que el panel pudo cerrarse.
fn add_calendar(text: String) {
    use calendars::Status;
    if *calendars::STATUS.lock().unwrap() == Some(Status::Checking) {
        return;
    }
    let set = |status| *calendars::STATUS.lock().unwrap() = Some(status);
    set(Status::Checking);
    std::thread::spawn(move || {
        let status = match calendars::check(&text, ics::download) {
            Ok((calendar, count)) => match calendars::add(calendar) {
                Ok(()) => {
                    ics::refresh_now();
                    Status::Added(count)
                }
                Err(_) => Status::NotSaved,
            },
            Err(problem) => Status::Failed(problem),
        };
        set(status);
        notify(&status_text(status));
    });
}

fn setup_view(help: usize) -> SetupView {
    SetupView {
        names: calendars::list().into_iter().map(|c| c.name).collect(),
        status: calendars::STATUS.lock().unwrap().map(status_text).unwrap_or_default(),
        help,
    }
}

const PROVIDER_NAMES: [(&str, K); layout::PROVIDERS] = [("Google", K::HelpGoogle), ("Outlook", K::HelpOutlook), ("iCloud", K::HelpIcloud), ("Todoist", K::HelpTodoist), ("", K::HelpOther)];

fn provider_name(n: usize) -> &'static str {
    match PROVIDER_NAMES[n].0 {
        "" => tr(K::OtherProvider),
        name => name,
    }
}

fn clock_view() -> Option<Panel> {
    let (open, setup, help, ym, sel, clocks) = with(|s| (s.clock_open, s.setup, s.help, s.cal_ym, s.cal_sel, s.theme.clocks.clone()));
    if !open {
        return None;
    }
    let mut panel = Panel { media: None, weather: None, notes: String::new(), cal: None, today: Vec::new(), setup: None, floor: 0, held: 0, next: None };
    // con la isla abajo, achicarse al volver también dejaría el puntero afuera
    if with(|s| setup || s.theme.position == "bottom") {
        panel.floor = with(|s| s.panel_floor);
    }
    if setup {
        panel.setup = Some(setup_view(help));
    } else {
        let next = upcoming();
        panel.cal = Some(calendar_view(ym, sel, !calendars::list().is_empty(), world::line(&clocks), next.as_ref()));
        panel.next = next.map(|e| hero_of(&e, now_minutes()));
    }
    Some(panel)
}

// Caracteres de relojes que entran al lado del enlace de calendarios.
const WORLD_FIT: usize = 27;

fn keep_height(prev: Option<&Panel>, new: &mut Panel, scale: f32) {
    if let (None, Some(p)) = (&new.next, prev) {
        new.held = if p.next.is_some() { layout::panel_height(scale, p.shape()) } else { p.held };
    }
}

// Aviso en la barra desde 15 min antes hasta 10 después del inicio; manda la que está por empezar.
fn near_event(events: &[ics::Event], now: i64) -> Option<&ics::Event> {
    let near: Vec<&ics::Event> = events.iter().filter(|e| !e.all_day && e.start >= now - 10 && e.start <= now + 15 && (e.start >= now || e.end > now)).collect();
    near.iter().filter(|e| e.start >= now).min_by_key(|e| e.start).or_else(|| near.iter().max_by_key(|e| e.start)).copied()
}

fn countdown_label(events: &[ics::Event], now: i64) -> Option<String> {
    let e = near_event(events, now)?;
    let (title, left) = (short(&e.title, 28), e.start - now);
    Some(match left {
        0 => format!("{title} · {}", tr(K::Now)),
        1.. => format!("{title} · {left} min"),
        _ => format!("{title} · {} {}", -left, tr(K::MinutesAgo)),
    })
}

fn hero_of(e: &ics::Event, now: i64) -> Hero {
    let left = e.start - now;
    let when = match left {
        0 => tr(K::Now).to_string(),
        1.. => format!("{} {left} min", tr(K::In)),
        _ => format!("{} {}", -left, tr(K::MinutesAgo)),
    };
    Hero { when, title: e.title.clone(), range: format!("{} – {}", clock_of(e.start), clock_of(e.end)), join: e.join.clone() }
}

// La reunión del bloque grande: la misma ventana que el aviso de la barra.
fn upcoming() -> Option<ics::Event> {
    if calendars::list().is_empty() {
        return None;
    }
    let now = now_minutes();
    let events = ics::FEED.lock().unwrap().occurrences(now - 10, now + 16);
    near_event(&events, now).cloned()
}

fn countdown() -> Option<String> {
    let now = now_minutes();
    let events = ics::FEED.lock().unwrap().occurrences(now - 10, now + 16);
    countdown_label(&events, now)
}

// Solo llega un `https` que sacó el parser del feed; en otro hilo porque ShellExecute puede tardar.
fn open_link(url: String) {
    std::thread::spawn(move || unsafe {
        let url = widestr(&url);
        windows::Win32::UI::Shell::ShellExecuteW(None, windows::core::w!("open"), PCWSTR(url.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    });
}

impl Panel {
    fn shape(&self) -> PanelShape {
        let agenda = self.cal.as_ref().map_or(&self.today, |c| &c.agenda);
        PanelShape {
            media: self.media.is_some(),
            cover: self.media.as_ref().is_some_and(|m| m.cover.is_some()),
            weather: self.weather.is_some(),
            cal_rows: self.cal.as_ref().map_or(0, |c| c.rows),
            // El mes reserva siempre las mismas líneas para que no salte al cambiar de día.
            agenda: if self.cal.is_some() && !agenda.is_empty() { AGENDA_LINES } else { agenda.len() },
            hero: self.next.as_ref().map(|h| h.join.is_some()),
            joins: agenda.iter().enumerate().fold(0, |bits, (n, l)| bits | (u8::from(l.join.is_some()) << n)),
            world: self.cal.as_ref().is_some_and(|c| !c.world.is_empty()),
            notes: !self.notes.is_empty(),
            setup: self.setup.as_ref().map(|s| s.names.len()),
            floor: self.floor.max(self.held),
            wide: self.cal.as_ref().is_some_and(|c| c.world.chars().count() > WORLD_FIT),
        }
    }
}

thread_local! { static STATE: RefCell<Option<State>> = const { RefCell::new(None) }; }

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(s.borrow_mut().as_mut().expect("state")))
}

fn widestr(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn collect_monitor(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if GetMonitorInfoW(m, &mut mi).as_bool() {
        (*(data.0 as *mut Vec<RECT>)).push(mi.rcMonitor);
    }
    BOOL(1)
}

// Rectángulos de todos los monitores, el primario primero.
pub(crate) unsafe fn monitor_rects() -> Vec<RECT> {
    let mut v: Vec<RECT> = Vec::new();
    let _ = EnumDisplayMonitors(None, None, Some(collect_monitor), LPARAM(&mut v as *mut _ as isize));
    v.sort_by_key(|r| (r.left != 0 || r.top != 0, r.left));
    if v.is_empty() {
        v.push(RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) });
    }
    v
}

// La isla vive en el monitor principal de Windows, esté donde esté el foco.
unsafe fn home_monitor() -> RECT {
    monitor_rects()[0]
}

// Escala del monitor que contiene el rectángulo: cada monitor puede tener su propio DPI.
pub(crate) unsafe fn mon_scale(r: &RECT) -> f32 {
    let m = MonitorFromPoint(POINT { x: r.left + 1, y: r.top + 1 }, MONITOR_DEFAULTTONEAREST);
    let (mut x, mut y) = (0u32, 0u32);
    if GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y).is_ok() && x > 0 {
        x as f32 / 96.0
    } else {
        1.0
    }
}

fn mode_label(m: komorebi::Mode) -> &'static str {
    tr(match m {
        komorebi::Mode::Tiling => K::ModeTiling,
        komorebi::Mode::Scrolling => K::ModeScrolling,
        komorebi::Mode::Floating => K::ModeFloating,
    })
}

// Firma de la disposición de monitores y sus escalas: si cambia, hay que redibujar la pastilla.
unsafe fn layout_sig() -> Vec<(i32, i32, i32, i32, u32)> {
    monitor_rects().iter().map(|r| (r.left, r.top, r.right, r.bottom, (mon_scale(r) * 100.0) as u32)).collect()
}

fn tint(base: (u8, u8, u8), over: (u8, u8, u8), amount: f32) -> (u8, u8, u8) {
    let m = |b: u8, o: u8| (b as f32 * (1.0 - amount) + o as f32 * amount) as u8;
    (m(base.0, over.0), m(base.1, over.1), m(base.2, over.2))
}

// la mezcla antialiased no lee lo ya pintado: `base` tiene que ser plano
fn fill_shape(pixels: &mut [u32], stride: i32, rows: i32, r: R, col: (u8, u8, u8), base: (u8, u8, u8), coverage: impl Fn(f32, f32) -> f32) {
    for y in r.y.max(0)..(r.y + r.h).min(rows) {
        for x in r.x.max(0)..(r.x + r.w).min(stride) {
            let cov = coverage((x - r.x) as f32 + 0.5, (y - r.y) as f32 + 0.5);
            if cov > 0.0 {
                let mix = |b: u8, c: u8| (b as f32 * (1.0 - cov) + c as f32 * cov) as u32;
                let pixel = &mut pixels[(y * stride + x) as usize];
                // sobre vidrio el fondo no es `base`: la forma se compone sobre lo que haya
                if *pixel >> 24 < 255 {
                    dock::blend(pixel, dock::premul(col, cov));
                } else {
                    *pixel = 0xFF00_0000 | mix(base.0, col.0) << 16 | mix(base.1, col.1) << 8 | mix(base.2, col.2);
                }
            }
        }
    }
}

fn fill_round(pixels: &mut [u32], stride: i32, rows: i32, r: R, rad: i32, col: (u8, u8, u8), base: (u8, u8, u8)) {
    let (w, h) = (r.w as f32, r.h as f32);
    let rad = (tune::corner(rad, r.w.min(r.h)) as f32).min(w / 2.0).min(h / 2.0);
    fill_shape(pixels, stride, rows, r, col, base, |x, y| (rad - ((x - x.clamp(rad, w - rad)).powi(2) + (y - y.clamp(rad, h - rad)).powi(2)).sqrt() + 0.5).clamp(0.0, 1.0));
}

#[derive(Clone, Copy)]
struct Font<'a> {
    family: &'a str,
    px: i32,
    weight: i32,
}

unsafe fn draw_text(pixels: &mut [u32], size: (i32, i32), font: Font, s: &str, r: R, color: (u8, u8, u8), flags: DRAW_TEXT_FORMAT) {
    text::draw(pixels, size, r, s, font.family, font.px, font.weight, color, flags | DT_SINGLELINE | DT_END_ELLIPSIS)
}

unsafe fn render_pill(pill: HWND) {
    let mon = home_monitor();
    let scale = mon_scale(&mon);
    let theme = with(|s| {
        if (s.scale - scale).abs() > 0.01 {
            s.scale = scale;
            s.cur_w = 0.0;
            s.vel = 0.0;
            s.cur_h = 0.0;
            s.vel_h = 0.0;
        }
        s.theme.clone()
    });
    let t = GetLocalTime();
    let clock_text = format!("{:02}:{:02}", t.wHour, t.wMinute);
    let bar_h = layout::bar_h(scale);
    let flip = theme.position == "bottom";
    let family = theme.font_family.clone();
    let themed = |size: i32, weight: i32| Font { family: &family, px: px(size, scale), weight };
    let font = themed(theme.font_size, text::BOLD);
    let small = themed((theme.font_size - 2).max(9), text::REGULAR);
    let glyphs = Font { family: "Segoe MDL2 Assets", px: px(14, scale), weight: text::REGULAR };
    let width_of = |s: &str| text::measure(s, font.family, font.px, font.weight, 0, DT_SINGLELINE).0;
    let clock_w = width_of(&clock_text);
    // con el aviso a pantalla completa no se dibuja nada que lleve el título de una reunión
    let notice = with(|s| s.notice_until.is_some());
    let island = pipe::ISLAND.lock().unwrap().clone()
        .or_else(|| with(|s| s.countdown.clone()).filter(|_| !notice).map(|title| pipe::Island { title, ..Default::default() }));
    let label = island.as_ref().map(|i| if i.detail.is_empty() { i.title.clone() } else { format!("{}  {}", i.title, i.detail) }).unwrap_or_default();
    let label_w = width_of(&label);
    let focused_ws = komorebi::on((mon.left, mon.top)).map(|(_, w)| w).unwrap_or_default();
    let dots: Vec<(usize, bool)> = focused_ws.occupied.iter().enumerate().filter(|(i, o)| **o || *i == focused_ws.focused).map(|(i, _)| (i, i == focused_ws.focused)).collect();
    let progress = island.as_ref().and_then(|i| i.progress);
    let live_panel = with(|s| s.panel.clone()).filter(|_| !notice);
    let temp = extras::WEATHER.lock().unwrap().as_ref().map(|w| format!("{}°", w.temp)).unwrap_or_default();
    let temp_w = width_of(&temp);
    let need_raw = layout::bar_width(scale, temp_w, &dots, label_w, clock_w) + if live_panel.is_some() { layout::pin_w(scale) } else { 0 };
    let widest = need_raw.max(if live_panel.is_some() { px(layout::PANEL_W_DIP, scale) } else { 0 });
    let need = widest.min(px(PILL_MAX_W, scale)).min((mon.right - mon.left) * 3 / 4);
    let base = layout::bar_width(scale, temp_w, &dots, 0, clock_w);
    let animate = dock::motion_enabled(&theme);
    let weather_open = weather_flyout::is_open();
    let (width, height, animating, strip, label, panel, osd_p, line) = with(|s| {
        let top = if flip { mon.bottom - bar_h } else { mon.top };
        let left = mon.left + (mon.right - mon.left - base) / 2;
        s.full = (left, top, left + base, top + bar_h);
        let in_use = live_panel.is_some() || !label.is_empty() || s.tracking || weather_open;
        let line = island::is_line(s.island_mode, s.under, in_use);
        if live_panel.is_some() != s.was_open {
            s.was_open = live_panel.is_some();
            if s.was_open {
                s.fade = if animate { 0.0 } else { 1.0 };
            }
        }
        if let Some(p) = &live_panel {
            s.panel_shown = Some(p.clone());
        }
        let extra = match (&live_panel, progress) {
            (Some(p), _) => layout::panel_height(scale, p.shape()),
            (None, Some(_)) => layout::progress_band(scale),
            _ => 0,
        };
        let (min_w, min_h) = if line { (px(island::LINE_W_DIP, scale), px(island::LINE_H_DIP, scale)) } else { (base, bar_h) };
        s.target_w = if line { min_w } else { need } as f32;
        s.target_h = if line { min_h } else { bar_h + extra } as f32;
        if let Some(p) = progress {
            let p = p as f32;
            s.target_p = Some(p);
            if !animate || s.osd_p.is_none() {
                s.osd_p = Some(p);
            }
        } else {
            s.target_p = None;
            s.osd_p = None;
        }
        if s.cur_w == 0.0 || notice || !animate || line || s.cur_h < bar_h as f32 {
            s.cur_w = s.target_w;
            s.cur_h = s.target_h;
            s.vel = 0.0;
            s.vel_h = 0.0;
            s.fade = 1.0;
        }
        let width = (s.cur_w.round() as i32).max(min_w);
        let height = (s.cur_h.round() as i32).max(min_h);
        // Al colapsar se sigue mostrando la última etiqueta y el último panel, recortados, hasta que la caja llega a su tamaño final.
        if !label.is_empty() {
            s.last_label = label;
        } else if width <= base {
            s.last_label.clear();
        }
        if live_panel.is_none() && (notice || height as f32 <= s.target_h + 1.0) {
            s.panel_shown = None;
        }
        let p_anim = matches!((s.osd_p, s.target_p), (Some(c), Some(t)) if (c - t).abs() > 0.005);
        let anim = animate && ((s.cur_w - s.target_w).abs() > 0.5 || (s.cur_h - s.target_h).abs() > 0.5 || s.fade < 1.0 || p_anim);
        (width, height, anim, s.strip, s.last_label.clone(), s.panel_shown.clone(), s.osd_p, line)
    });
    if animating {
        SetTimer(strip, TIMER_ANIM, 8, None);
    } else {
        let name = widestr(&format!("Winarchy {} {}", clock_text, label));
        let _ = SetWindowTextW(pill, PCWSTR(name.as_ptr()));
    }
    let lay = Layout::new(&Inputs { scale, width, height, flip, clock_w, temp_w, dots: &dots, panel: panel.as_ref().map(Panel::shape) });
    let Some(mut kept) = surface::growing_frame(pill, (width, height)) else { return };
    let (mem, stride) = (kept.dc, kept.size.0);
    let pixels = &mut kept.pixels()[..(stride * height) as usize];
    if line {
        let (r, g, b) = rgb(&theme.muted);
        pixels.fill(0xFF00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32);
        accessibility::publish(pill, tr(K::BarName), (width, height), Vec::new(), None);
        with(|s| {
            s.pill_mon = mon;
            s.layout = Layout { width, height, flip, ..Default::default() };
        });
        present(pill, mon, (width, height), flip, theme.opacity, mem);
        return;
    }

    let bg = rgb(&theme.background);
    let rad = layout::corner(scale, height) as f32;
    let mask: Vec<f32> = (0..height * width).map(|i| layout::notch_coverage((i % width) as f32 + 0.5, (i / width) as f32 + 0.5, width as f32, height as f32, rad, flip)).collect();
    let premul = |c: u8, a: f32| (c as f32 * a) as u32;
    let (x, y) = (mon.left + (mon.right - mon.left - width) / 2, if flip { mon.bottom - height } else { mon.top });
    let (reach_w, reach_h) = (px(PILL_MAX_W, scale), (mon.bottom - mon.top) * 3 / 4);
    let area = R { x: mon.left + (mon.right - mon.left - reach_w) / 2, y: if flip { mon.bottom - reach_h } else { mon.top }, w: reach_w, h: reach_h };
    let skin = skin::Skin::of(&theme, pill, area, scale, skin::Backdrop::Bar).place(x, y);
    let body = skin.alpha(1.0);
    for (row, cover) in pixels.chunks_mut(stride as usize).zip(mask.chunks(width as usize)) {
        for (p, a) in row.iter_mut().zip(cover) {
            let a = *a * body;
            *p = ((a * 255.0) as u32) << 24 | premul(bg.0, a) << 16 | premul(bg.1, a) << 8 | premul(bg.2, a);
        }
    }
    skin.finish(pixels, stride, (width, height), rad as i32, scale);
    let theme = skin.inked(theme, pixels, stride, (width, height));
    let bg = rgb(&theme.background);
    let (fg, accent, muted) = (rgb(&theme.foreground), rgb(&theme.accent), rgb(&theme.muted));
    let fade = with(|s| s.fade);
    let plate = (fade < 1.0 && panel.is_some()).then(|| pixels.to_vec());
    for d in &lay.dots {
        if d.focused {
            let r = lay.place(d.r);
            fill_shape(pixels, stride, height, r, accent, bg, |x, y| layout::mark_coverage(focused_ws.mode, x, y, r.w as f32));
        } else {
            fill_round(pixels, stride, height, lay.place(d.r), d.r.h / 2, muted, bg);
        }
    }
    if let Some(p) = osd_p {
        let r = lay.place(lay.progress);
        let track = tint(bg, fg, 0.12);
        fill_round(pixels, stride, height, r, r.h / 2, track, bg);
        fill_round(pixels, stride, height, R { w: (r.w as f32 * p).round() as i32, ..r }, r.h / 2, accent, track);
    }
    let canvas = (stride, height);
    if temp_w > 0 {
        draw_text(pixels, canvas, font, &temp, lay.place(lay.temp), muted, DT_CENTER | DT_VCENTER);
    }
    // el aviso de la barra repetiría el bloque grande; su ancho se conserva
    let repeated = panel.as_ref().is_some_and(|p| p.next.is_some()) && pipe::ISLAND.lock().unwrap().is_none();
    if !label.is_empty() && lay.label.w > 0 && !repeated {
        let clip = lay.place(lay.label);
        if need_raw > need && width >= need {
            draw_text(pixels, canvas, font, &label, clip, fg, DT_VCENTER);
        } else {
            for (seg, dim, cell) in segment_cells(&label, clip, width_of) {
                text::draw(pixels, canvas, cell, &seg, font.family, font.px, font.weight, if dim { muted } else { fg }, DT_VCENTER | DT_SINGLELINE);
            }
        }
    }
    if lay.pin.w > 0 {
        draw_text(pixels, canvas, glyphs, "\u{E718}", lay.place(lay.pin), if with(|s| s.pinned) { accent } else { muted }, DT_CENTER | DT_VCENTER);
    }
    let clock = R { h: bar_h, ..lay.place(lay.clock) };
    text::draw(pixels, canvas, clock, &clock_text, font.family, font.px, font.weight, fg, DT_VCENTER | DT_SINGLELINE);

    if let (Some(p), Some(pr)) = (&panel, &lay.panel) {
        if let Some(m) = &p.media {
            let at = lay.place(pr.cover);
            if let Some(cover) = m.cover.as_ref().filter(|c| c.len() == (at.w * at.h) as usize) {
                for (n, pixel) in center_paint::rounded(at.w, at.h, px(COVER_RADIUS_DIP, scale), cover).into_iter().enumerate() {
                    let (x, y) = (at.x + n as i32 % at.w, at.y + n as i32 / at.w);
                    // al abrirse, la caja todavía no llega hasta la fila
                    if (0..width).contains(&x) && (0..height).contains(&y) {
                        dock::blend(&mut pixels[(y * stride + x) as usize], pixel);
                    }
                }
            }
            draw_text(pixels, canvas, font, &m.title, lay.place(pr.title), fg, DT_BOTTOM);
            draw_text(pixels, canvas, small, &m.artist, lay.place(pr.artist), muted, DT_TOP);
            for (r, g, c) in [(pr.prev, "\u{E892}", fg), (pr.toggle, if m.playing { "\u{E769}" } else { "\u{E768}" }, accent), (pr.next, "\u{E893}", fg)] {
                draw_text(pixels, canvas, glyphs, g, lay.place(r), c, DT_CENTER | DT_VCENTER);
            }
        }
        if let Some(w) = &p.weather {
            draw_text(pixels, canvas, font, &w.title(lang()), lay.place(pr.weather_title), fg, DT_VCENTER);
            draw_text(pixels, canvas, small, &w.range(), lay.place(pr.weather_range), muted, DT_VCENTER | DT_RIGHT);
        }
        if let Some(cv) = &p.cal {
            draw_text(pixels, canvas, font, &cv.title, lay.place(pr.cal_title), fg, DT_VCENTER);
            draw_text(pixels, canvas, glyphs, "\u{E76B}", lay.place(pr.cal_prev), muted, DT_CENTER | DT_VCENTER);
            draw_text(pixels, canvas, glyphs, "\u{E76C}", lay.place(pr.cal_next), muted, DT_CENTER | DT_VCENTER);
            for (i, r) in pr.cal_heads.iter().enumerate() {
                draw_text(pixels, canvas, small, i18n::weekday_initial(i, lang()), lay.place(*r), muted, DT_CENTER | DT_VCENTER);
            }
            let (sel_bg, dot) = (tint(bg, fg, 0.14), px(3, scale));
            for (r, day) in pr.cal_cells.iter().zip(&cv.cells) {
                let Some(day) = *day else { continue };
                let r = lay.place(*r);
                let d = (r.h - 2).min(r.w - 2);
                let disc = R { x: r.x + (r.w - d) / 2, y: r.y + (r.h - d) / 2, w: d, h: d };
                let is_today = cv.today == Some(day);
                if is_today {
                    fill_round(pixels, stride, height, disc, d / 2, accent, bg);
                } else if cv.sel == Some(day) {
                    fill_round(pixels, stride, height, disc, d / 2, sel_bg, bg);
                }
                draw_text(pixels, canvas, small, &day.to_string(), r, if is_today { bg } else { fg }, DT_CENTER | DT_VCENTER);
                if cv.marks[day as usize] {
                    let dot_r = R { x: r.x + (r.w - dot) / 2, y: disc.y + disc.h - dot - 1, w: dot, h: dot };
                    fill_round(pixels, stride, height, dot_r, dot / 2, if is_today { bg } else { accent }, if is_today { accent } else if cv.sel == Some(day) { sel_bg } else { bg });
                }
            }
            draw_text(pixels, canvas, small, &cv.world, lay.place(pr.world), muted, DT_VCENTER);
            let none = cv.agenda.is_empty();
            let manage = if none { K::AddCalendar } else { K::Calendars };
            draw_text(pixels, canvas, small, tr(manage), lay.place(pr.manage), accent, DT_VCENTER | if none { DT_LEFT } else { DT_RIGHT });
        }
        // divisores a mitad del espacio entre bloques
        let rule = tint(bg, fg, 0.10);
        let above = |pixels: &mut [u32], r: R| {
            let r = lay.place(r);
            if r.h > 0 {
                let y = r.y - px(tune::space(layout::SECTION_GAP_DIP), scale) / 2;
                fill_round(pixels, stride, height, R { x: pr.pad.0, y, w: pr.pad.1, h: px(1, scale) }, 0, rule, bg);
            }
        };
        if p.cal.is_some() {
            if p.next.is_some() {
                above(pixels, pr.cal_title);
            }
            above(pixels, pr.agenda.iter().copied().min_by_key(|r| lay.place(*r).y).unwrap_or_default());
            above(pixels, if pr.world.h > 0 { pr.world } else { pr.manage });
        } else {
            let top = |rs: &[R]| rs.iter().copied().filter(|r| r.h > 0).min_by_key(|r| lay.place(*r).y);
            let sections = [top(&[pr.hero]), top(&pr.agenda), top(&[pr.prev]).or(top(&[pr.weather_title]))];
            let first = sections.iter().flatten().map(|r| lay.place(*r).y).min();
            for r in sections.into_iter().flatten().filter(|r| Some(lay.place(*r).y) != first) {
                above(pixels, r);
            }
        }
        if let Some(h) = &p.next {
            let r = lay.place(pr.hero);
            let big = themed(theme.font_size + 9, text::BOLD);
            let top = px(layout::HERO_BIG_DIP, scale);
            let half = (r.h - top) / 2;
            draw_text(pixels, canvas, big, &h.when, R { h: top, ..r }, accent, DT_VCENTER);
            draw_text(pixels, canvas, font, &h.title, R { y: r.y + top, h: half, ..r }, fg, DT_VCENTER);
            draw_text(pixels, canvas, small, &h.range, R { y: r.y + top + half, h: half, ..r }, muted, DT_VCENTER);
            if pr.hero_join.w > 0 {
                let j = lay.place(pr.hero_join);
                fill_round(pixels, stride, height, j, j.h / 2, accent, bg);
                draw_text(pixels, canvas, small, tr(K::Join), j, bg, DT_CENTER | DT_VCENTER);
            }
        }
        let chip_bg = tint(bg, fg, 0.07);
        let agenda = p.cal.as_ref().map_or(&p.today, |c| &c.agenda);
        let strong = themed((theme.font_size - 2).max(9), text::BOLD);
        for ((line, r), join) in agenda.iter().zip(&pr.agenda).zip(&pr.join) {
            let mut r = lay.place(*r);
            if line.next {
                let bar = R { x: r.x - px(7, scale), y: r.y + px(3, scale), w: px(2, scale), h: r.h - px(6, scale) };
                fill_round(pixels, stride, height, bar, 0, accent, bg);
            }
            if !line.time.is_empty() {
                let w = px(layout::TIME_DIP, scale).min(r.w);
                draw_text(pixels, canvas, small, &line.time, R { w, ..r }, if line.next { accent } else { muted }, DT_VCENTER);
                r = R { x: r.x + w, w: r.w - w, ..r };
            }
            let dim = line.past || (line.time.is_empty() && line.join.is_none());
            draw_text(pixels, canvas, if line.next { strong } else { small }, &line.title, r, if dim { muted } else { fg }, DT_VCENTER);
            if join.w > 0 {
                let r = lay.place(*join);
                fill_round(pixels, stride, height, r, r.h / 2, accent, bg);
                draw_text(pixels, canvas, small, tr(K::Join), r, bg, DT_CENTER | DT_VCENTER);
            }
        }
        if let Some(sv) = &p.setup {
            draw_text(pixels, canvas, glyphs, "\u{E76B}", lay.place(pr.back), muted, DT_CENTER | DT_VCENTER);
            draw_text(pixels, canvas, font, tr(K::Calendars), lay.place(pr.cal_title), fg, DT_VCENTER);
            for ((name, row), remove) in sv.names.iter().zip(&pr.rows).zip(&pr.remove) {
                draw_text(pixels, canvas, small, name, lay.place(*row), fg, DT_VCENTER);
                draw_text(pixels, canvas, glyphs, "\u{E711}", lay.place(*remove), muted, DT_CENTER | DT_VCENTER);
            }
            let paste = lay.place(pr.paste);
            fill_round(pixels, stride, height, paste, px(7, scale), chip_bg, bg);
            draw_text(pixels, canvas, small, tr(K::PasteLink), paste, accent, DT_CENTER | DT_VCENTER);
            draw_text(pixels, canvas, small, &sv.status, lay.place(pr.status), muted, DT_VCENTER);
            for (n, r) in pr.providers.iter().enumerate() {
                let r = lay.place(*r);
                if n == sv.help {
                    fill_round(pixels, stride, height, r, px(7, scale), chip_bg, bg);
                }
                draw_text(pixels, canvas, small, provider_name(n), r, if n == sv.help { fg } else { muted }, DT_CENTER | DT_VCENTER);
            }
            text::draw(pixels, canvas, lay.place(pr.help), tr(PROVIDER_NAMES[sv.help].1), small.family, small.px, small.weight, muted, DT_WORDBREAK);
        }
        draw_text(pixels, canvas, small, &p.notes, lay.place(pr.notes), muted, DT_VCENTER);
    }
    if let Some(plate) = &plate {
        let (y0, y1) = if flip { (0, height - bar_h) } else { (bar_h, height) };
        let span = (y1 - y0).max(1) as f32;
        for y in y0.max(0)..y1.max(0) {
            // las filas aparecen en cascada desde la barra hacia el borde del panel
            let depth = if flip { (y1 - 1 - y) as f32 } else { (y - y0) as f32 } / span;
            let f = layout::ease(fade * (1.0 + FADE_CASCADE) - depth * FADE_CASCADE);
            for x in 0..width {
                let i = (y * stride + x) as usize;
                if mask[(y * width + x) as usize] >= 1.0 {
                    pixels[i] = layout::blend_toward(pixels[i], plate[i], f);
                }
            }
        }
    }

    if !animating {
        let bar = pill_access::Bar { clock: &clock_text, temp: &temp, island: &label, pinned: with(|s| s.pinned), mode: focused_ws.mode };
        accessibility::publish(pill, tr(K::BarName), (width, height), pill_access::nodes(&lay, &bar, panel.as_ref()), None);
    }
    with(|s| {
        s.pill_mon = mon;
        s.layout = lay;
    });
    present(pill, mon, (width, height), flip, theme.opacity, mem);
}

unsafe fn present(pill: HWND, mon: RECT, (width, height): (i32, i32), flip: bool, opacity: f32, mem: HDC) {
    let y = if flip { mon.bottom - height } else { mon.top };
    let pos = POINT { x: mon.left + (mon.right - mon.left - width) / 2, y };
    let size = SIZE { cx: width, cy: height };
    let src = POINT::default();
    let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: (opacity.clamp(0.0, 1.0) * 255.0) as u8, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
    let _ = UpdateLayeredWindow(pill, None, Some(&pos), Some(&size), mem, Some(&src), COLORREF(0), Some(&bf), ULW_ALPHA);
}

// Vuelve a mirar el modo elegido y la ventana de abajo; true si cambió algo.
fn island_check() -> bool {
    let (full, state_dir) = with(|s| (s.full, s.state_dir.clone()));
    let next = (island::mode(&state_dir), island::under(full));
    with(|s| {
        let changed = (s.island_mode, s.under) != next;
        (s.island_mode, s.under) = next;
        changed
    })
}

// Resorte críticamente amortiguado sobre el ancho y el alto de la isla; dt real para no depender de la resolución del timer.
// Solución exacta: estable para cualquier dt, aunque el hilo se atrase. Devuelve si ya asentó.
fn spring(cur: &mut f32, vel: &mut f32, target: f32, dt: f32) -> bool {
    let omega = 30.0 * tune::speed();
    let (d, e) = (*cur - target, (-omega * dt).exp());
    let k = *vel + omega * d;
    *cur = target + (d + k * dt) * e;
    *vel = (*vel - omega * k * dt) * e;
    if (*cur - target).abs() < 0.5 && vel.abs() < 1.0 {
        *cur = target;
        *vel = 0.0;
        return true;
    }
    false
}

unsafe fn spring_step(strip: HWND) {
    let (pill, settled) = with(|s| {
        let now = std::time::Instant::now();
        let dt = s.anim_last.map(|t| (now - t).as_secs_f32()).unwrap_or(0.008).min(0.05);
        s.anim_last = Some(now);
        let w = spring(&mut s.cur_w, &mut s.vel, s.target_w, dt);
        let h = spring(&mut s.cur_h, &mut s.vel_h, s.target_h, dt);
        s.fade = (s.fade + dt * tune::speed() / FADE_SECS).min(1.0);
        if let (Some(c), Some(t)) = (s.osd_p.as_mut(), s.target_p) {
            *c = dock::approach(*c, t, dt * 1000.0, tune::HOVER_MS);
        }
        let p_done = match (s.osd_p, s.target_p) {
            (Some(c), Some(t)) => (c - t).abs() <= 0.005,
            _ => true,
        };
        let settled = w && h && s.fade >= 1.0 && p_done;
        if settled {
            s.anim_last = None;
        }
        (s.pill, settled)
    });
    if settled {
        let _ = KillTimer(strip, TIMER_ANIM);
    }
    render_pill(pill);
}

// El cursor está sobre la pastilla: más fiable que esperar WM_MOUSELEAVE, que se pierde si la ventana cambia de tamaño o monitor.
unsafe fn hovered(pill: HWND) -> bool {
    let (mut p, mut r) = (POINT::default(), RECT::default());
    GetCursorPos(&mut p).is_ok() && GetWindowRect(pill, &mut r).is_ok() && PtInRect(&r, p).as_bool()
}

// Explorer las oculta al arrancar; sin él Windows las dibuja como recortes de título sobre el escritorio
unsafe fn hide_minimized_stubs() -> windows::core::Result<()> {
    let size = std::mem::size_of::<MINIMIZEDMETRICS>() as u32;
    let mut metrics = MINIMIZEDMETRICS { cbSize: size, ..Default::default() };
    let none = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
    SystemParametersInfoW(SPI_GETMINIMIZEDMETRICS, size, Some(&mut metrics as *mut _ as *mut _), none)?;
    metrics.iArrange = MINIMIZEDMETRICS_ARRANGE(metrics.iArrange.0 | ARW_HIDE);
    SystemParametersInfoW(SPI_SETMINIMIZEDMETRICS, size, Some(&mut metrics as *mut _ as *mut _), none)
}

// Windows solo oculta las minimizadas si además hay una ventana de tareas; user32!{Get,Set}TaskmanWindow no están en la crate `windows`
unsafe fn set_taskman(strip: HWND, claim: bool) -> bool {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let Ok(user32) = GetModuleHandleW(w!("user32.dll")) else { return false };
    let (Some(get), Some(set)) = (GetProcAddress(user32, windows::core::s!("GetTaskmanWindow")), GetProcAddress(user32, windows::core::s!("SetTaskmanWindow"))) else { return false };
    let get: unsafe extern "system" fn() -> HWND = std::mem::transmute(get);
    let set: unsafe extern "system" fn(HWND) -> BOOL = std::mem::transmute(set);
    if claim {
        set(strip).as_bool()
    } else {
        // Explorer registra la suya al volver: solo se suelta si todavía es la nuestra
        get() != strip || set(HWND::default()).as_bool()
    }
}

unsafe fn fullscreen_busy() -> bool {
    if desktop::is_host_window(GetForegroundWindow()) {
        return false;
    }
    let r = home_monitor();
    let monitor = (r.left, r.top, r.right, r.bottom);
    let busy = matches!(SHQueryUserNotificationState(), Ok(s) if s == QUNS_BUSY || s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE);
    apps::should_hide(dock::dock_foreground(monitor).as_ref(), monitor, busy)
}

// A pantalla completa la isla vuelve unos segundos para avisar de la reunión, sin su título ni foco.
unsafe fn meeting_notice(strip: HWND) {
    let (state_dir, enabled, told, showing) = with(|s| (s.state_dir.clone(), s.theme.meeting_notice, s.noticed.clone(), s.notice_until.is_some()));
    if showing {
        return;
    }
    let now = now_minutes();
    let events = ics::FEED.lock().unwrap().occurrences(now, now + 6);
    let Some(start) = island::notice_due(&events, now, &told) else { return };
    let exclusive = matches!(SHQueryUserNotificationState(), Ok(s) if s == QUNS_RUNNING_D3D_FULL_SCREEN);
    if exclusive || !island::may_interrupt(&state_dir, enabled) {
        return;
    }
    with(|s| {
        s.noticed.retain(|t| *t > now);
        s.noticed.push(start);
        s.notice_until = Some(std::time::Instant::now() + std::time::Duration::from_millis(NOTICE_MS as u64));
    });
    let title = format!("{} · {} min", tr(K::MeetingSoon), start - now);
    *pipe::ISLAND.lock().unwrap() = Some(pipe::Island { title: title.clone(), ..Default::default() });
    with(|s| s.flash_title = Some(title));
    SetTimer(strip, TIMER_FLASH, NOTICE_MS, None);
    // antes de mostrarla: el dibujo anterior puede llevar el título
    render_pill(with(|s| s.pill));
}

// Parte la etiqueta en palabras; las claves en mayúsculas al inicio de un ítem ("CPU", "VOL") y los separadores van atenuados.
fn segments(label: &str) -> Vec<(String, bool)> {
    let mut item_start = true;
    label
        .split_inclusive(' ')
        .map(|w| {
            let t = w.trim_end();
            let dim = t == "·" || (item_start && t.len() >= 3 && t.chars().all(|c| c.is_ascii_uppercase()));
            item_start = t.is_empty() || t == "·";
            (w.to_string(), dim)
        })
        .collect()
}

// Cada palabra se ubica por el ancho de lo que la precede: sumar anchos redondeados recorta la última.
fn segment_cells(label: &str, clip: R, width_of: impl Fn(&str) -> i32) -> Vec<(String, bool, R)> {
    let mut end = 0;
    segments(label)
        .into_iter()
        .map(|(seg, dim)| {
            let x = clip.x + width_of(&label[..end]);
            end += seg.len();
            // 2 px de holgura: el redondeo del prefijo y el del segmento pueden pasarse del ancho total
            let w = (width_of(&seg) + 1).min(clip.x + clip.w + 2 - x);
            (seg, dim, R { x, w, ..clip })
        })
        .collect()
}

// Con la isla colapsada: abre, mantiene o retira el aviso de volumen. None si no hay aviso.
fn volume_osd(now: std::time::Instant) -> Option<bool> {
    let vol = system::snapshot().volume;
    with(|s| {
        let changed = s.last_vol.is_some() && vol.is_some() && vol != s.last_vol;
        s.last_vol = vol;
        if let (true, Some((v, muted))) = (changed, vol) {
            s.osd_until = Some(now + std::time::Duration::from_secs(2));
            *pipe::ISLAND.lock().unwrap() = Some(pipe::Island { title: if muted { tr(K::MuteOsd).into() } else { tr(K::Vol).into() }, detail: format!("{v}%"), progress: Some(v as f64 / 100.0), ..Default::default() });
            return Some(true);
        }
        match s.osd_until {
            Some(t) if t > now => Some(false),
            Some(_) => {
                s.osd_until = None;
                *pipe::ISLAND.lock().unwrap() = None;
                Some(true)
            }
            None => None,
        }
    })
}

// Mientras la isla está expandida refresca las métricas cada tick; al vencer, la limpia. Devuelve si hay que redibujar.
// Las llamadas lentas (COM, WinRT) corren fuera del borrow del estado: pueden bombear mensajes y reentrar al wndproc.
fn expand_step() -> bool {
    let now = std::time::Instant::now();
    let over = unsafe { hovered(with(|s| s.pill)) };
    let until = with(|s| {
        if (over || s.pinned) && s.expand_until.is_some() {
            s.expand_until = Some(now + std::time::Duration::from_secs(EXPAND_SECS));
        }
        s.expand_until
    });
    // Con el panel abierto el aviso de volumen se muestra igual, arriba.
    let osd = volume_osd(now);
    if !until.is_some_and(|t| t > now) {
        if let Some(redraw) = osd {
            return redraw;
        }
    }
    match until {
        Some(t) if t > now => {
            if let Some(mut panel) = clock_view() {
                with(|s| {
                    keep_height(s.panel.as_ref(), &mut panel, s.scale);
                    s.panel = Some(panel);
                });
                return true;
            }
            let theme_path = with(|s| s.theme_path.clone());
            let snap = system::snapshot();
            // solo lo que cambia algo
            let mut notes = Vec::new();
            if let Some((b, ac)) = snap.battery.filter(|(b, ac)| !ac || *b < 20) {
                notes.push(format!("{} {b}%{}", tr(K::Battery), if ac { "+" } else { "" }));
            }
            if snap.online == Some(false) {
                notes.push(tr(K::NetOff).into());
            }
            let state_dir = theme_path.ancestors().nth(3).map(|r| r.join("state")).unwrap_or_default();
            notes.extend(metrics::flags(&state_dir).into_iter().map(|k| tr(k).to_string()));
            let media = media::current(px(layout::MEDIA_DIP, with(|s| s.scale)));
            let weather = extras::WEATHER.lock().unwrap().clone();
            let next = upcoming();
            let today = today_view(next.as_ref());
            let next = next.map(|e| hero_of(&e, now_minutes()));
            with(|s| {
                let mut panel = Panel { media, weather, notes: notes.join("  ·  "), cal: None, today, setup: None, floor: 0, held: 0, next };
                keep_height(s.panel.as_ref(), &mut panel, s.scale);
                s.panel = Some(panel);
            });
            true
        }
        Some(_) => {
            with(|s| {
                s.expand_until = None;
                s.panel = None;
            });
            true
        }
        None => false,
    }
}

thread_local! { static IN_TICK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

unsafe fn tick(_strip: HWND) {
    if IN_TICK.with(|t| t.replace(true)) {
        return;
    }
    tick_inner();
    IN_TICK.with(|t| t.set(false));
}

unsafe fn tick_inner() {
    desktop::tick();
    let (pill, hidden, last) = with(|s| (s.pill, s.hidden, s.last_minute));
    if pipe::ISLAND.lock().unwrap().take_if(|i| i.expired(std::time::Instant::now())).is_some() {
        render_pill(pill);
    }
    let minute_now = GetLocalTime().wMinute;
    if with(|s| s.countdown_minute != minute_now) {
        let countdown = countdown();
        with(|s| {
            s.countdown = countdown;
            s.countdown_minute = minute_now;
        });
    }
    let menu = launcher::showing();
    let full_screen = !menu && fullscreen_busy();
    if full_screen {
        meeting_notice(with(|s| s.strip));
    }
    let announcing = with(|s| s.notice_until.is_some_and(|t| t > std::time::Instant::now()));
    let busy = if menu { hidden } else { full_screen && !announcing };
    let shown = hidden && !busy;
    if busy != hidden {
        let _ = ShowWindow(pill, if busy { SW_HIDE } else { SW_SHOWNOACTIVATE });
        with(|s| s.hidden = busy);
        if busy {
            close_weather();
        }
    }
    if !busy && !menu {
        // otras ventanas topmost (overlays) nos pasan por encima: se reafirma el orden.
        let _ = SetWindowPos(pill, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    // mismo camino que el idioma: releer el theme repinta todas las superficies
    let backdrop = skin::wallpaper_changed(&with(|s| s.theme.clone()));
    let relabel = i18n::refresh(HOST.get().map(|h| h.root.as_path())) | backdrop;
    let reloaded = with(|s| {
        if relabel {
            s.theme_mtime = None;
        }
        let m = Theme::stamp(&s.theme_path);
        if m != s.theme_mtime {
            s.theme_mtime = m;
            if let Some(t) = Theme::load(&s.theme_path) {
                tune::apply(&t);
                let was_dock = s.theme.dock;
                s.theme = t;
                return Some((was_dock, s.theme.dock, s.theme.clone(), s.state_dir.clone()));
            }
        }
        None
    });
    let sig = layout_sig();
    if with(|s| s.layout_sig != sig) {
        with(|s| s.layout_sig = sig);
        render_pill(pill);
    }
    let (pill, stale) = with(|s| (s.pill, s.tracking));
    if stale && !hovered(pill) {
        with(|s| s.tracking = false);
        let _ = PostMessageW(with(|s| s.strip), WM_COLLAPSE, WPARAM(0), LPARAM(0));
    }
    let expanding = expand_step();
    let minute = GetLocalTime().wMinute;
    let fm = home_monitor();
    let moved = with(|s| (fm.left, fm.top) != (s.pill_mon.left, s.pill_mon.top));
    if moved || (reloaded.is_some() && !backdrop) {
        close_weather();
    }
    weather_flyout::refresh();
    if let Some((was_dock, has_dock, theme, state_dir)) = &reloaded {
        center::set_theme(theme);
        news::set_theme(theme);
        tray_flyout::set_theme(theme);
        switcher::set_theme(theme);
        launcher::set_theme(theme);
        desktop::set_fallback_color(&theme.background);
        if with(|s| s.session_shell) { tray_notifications::update_theme(theme.clone()); }
        match dock_change(*was_dock, *has_dock) {
            DockChange::Enable => { let _ = dock::init(theme, state_dir); }
            DockChange::Disable => dock::shutdown(),
            DockChange::Update => dock::set_theme(theme),
            DockChange::None => {}
        }
        // después del dock: Inicio se apoya donde haya quedado
        start::set_theme(theme);
    }
    let changed = !busy && island_check();
    if !busy && (reloaded.is_some() || expanding || moved || shown || changed || minute != last) {
        with(|s| s.last_minute = minute);
        render_pill(pill);
    }
}

unsafe extern "system" fn strip_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_TIMER if wp.0 == TIMER_FLASH => {
            let _ = KillTimer(h, TIMER_FLASH);
            NOTICE_TARGET.lock().unwrap().take();
            let title = with(|s| s.flash_title.take());
            let mut island = pipe::ISLAND.lock().unwrap();
            if title.is_some() && island.as_ref().map(|i| &i.title) == title.as_ref() {
                *island = None;
            }
            drop(island);
            // tras el aviso a pantalla completa se esconde ya: pintar dejaría ver el título de la reunión
            if with(|s| s.notice_until.take()).is_some() && fullscreen_busy() {
                let pill = with(|s| s.pill);
                let _ = ShowWindow(pill, SW_HIDE);
                with(|s| s.hidden = true);
            } else {
                render_pill(with(|s| s.pill));
            }
            LRESULT(0)
        }
        WM_TIMER if wp.0 == TIMER_HOVER => {
            let _ = KillTimer(h, TIMER_HOVER);
            if hovered(with(|s| s.pill)) && !weather_flyout::is_open() {
                let _ = PostMessageW(h, WM_EXPAND, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_TIMER if wp.0 == TIMER_ANIM => {
            spring_step(h);
            LRESULT(0)
        }
        WM_TIMER => {
            tick(h);
            LRESULT(0)
        }
        // el reloj de 1 s atrasaría el aviso de volumen respecto de la tecla
        WM_VOLUME => {
            // con un tick en curso no se toca nada: ese tick ya lee el nivel nuevo
            if !IN_TICK.with(|t| t.get()) && !with(|s| s.hidden) && volume_osd(std::time::Instant::now()) == Some(true) {
                render_pill(with(|s| s.pill));
            }
            LRESULT(0)
        }
        // la isla abre con el último dato conocido y se completa cuando contesta la app
        WM_MEDIA => {
            if !IN_TICK.with(|t| t.get()) && with(|s| !s.hidden && s.expand_until.is_some()) && expand_step() {
                render_pill(with(|s| s.pill));
            }
            LRESULT(0)
        }
        WM_CMD_RELOAD => {
            with(|s| s.theme_mtime = None);
            tick(h);
            LRESULT(0)
        }
        WM_CMD_FOCUS_WINDOW => {
            komorebi::bring_to_front(wp.0 as isize);
            LRESULT(0)
        }
        WM_CMD_DOCK_PIN => {
            dock::launch_pin(wp.0);
            LRESULT(0)
        }
        WM_CMD_DOCK_FOCUS => {
            dock::focus_keyboard();
            LRESULT(0)
        }
        WM_CMD_NOTIFICATIONS => {
            if center::available() {
                toggle_center();
            }
            LRESULT(0)
        }
        WM_CMD_NEWS => {
            toggle_news();
            LRESULT(0)
        }
        WM_CMD_START => {
            dock::open_start();
            LRESULT(0)
        }
        WM_CMD_MENU_OPEN => {
            launcher::show();
            LRESULT(0)
        }
        WM_CMD_MENU_RELEASE => {
            launcher::key_released();
            LRESULT(0)
        }
        WM_CMD_MENU_FILL => {
            launcher::fill();
            LRESULT(0)
        }
        WM_CMD_SWITCHER_SHOW => {
            dock::show_switcher();
            LRESULT(0)
        }
        WM_CMD_SWITCHER_HIDE => {
            switcher::hide();
            LRESULT(0)
        }
        WM_CMD_TRAY => {
            dock::open_tray_from_menu();
            LRESULT(0)
        }
        WM_CMD_TRAY_DISMISS => {
            dock::dismiss_tray();
            tray_flyout::close();
            close_weather();
            LRESULT(0)
        }
        WM_CMD_TOGGLE_DESKTOP => {
            cluster::toggle_desktop();
            LRESULT(0)
        }
        WM_CMD_TOGGLE_CLOCK => {
            toggle_clock();
            LRESULT(0)
        }
        WM_ISLAND_CHECK => {
            if !with(|s| s.hidden) && island_check() {
                render_pill(with(|s| s.pill));
            }
            LRESULT(0)
        }
        WM_EXPAND => {
            weather_flyout::close();
            with(|s| s.expand_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(EXPAND_SECS)));
            tick(h);
            LRESULT(0)
        }
        WM_COLLAPSE => {
            let pill = with(|s| {
                if !s.pinned {
                    s.expand_until = None;
                    s.panel = None;
                    (s.clock_open, s.setup) = (false, false);
                }
                s.pill
            });
            render_pill(pill);
            LRESULT(0)
        }
        WM_WORKSPACES => {
            let all = komorebi::CURRENT.lock().unwrap().clone();
            let mon = home_monitor();
            let prev = with(|s| std::mem::replace(&mut s.last_ws, all.clone()));
            let view = |v: &[komorebi::Workspaces]| komorebi::pick(v, (mon.left, mon.top)).map(|(_, w)| w.clone());
            let title = workspace_flash(view(&prev).as_ref(), view(&all).as_ref());
            if let Some(title) = title {
                let mut island = pipe::ISLAND.lock().unwrap();
                if island.is_none() {
                    *island = Some(pipe::Island { title: title.clone(), ..Default::default() });
                    with(|s| s.flash_title = Some(title));
                    SetTimer(h, TIMER_FLASH, FLASH_MS, None);
                }
            }
            island_check();
            render_pill(with(|s| s.pill));
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            if with(|s| s.strip) == h {
                with(|s| s.layout_sig = layout_sig());
                render_pill(with(|s| s.pill));
            }
            LRESULT(0)
        }
        // con Explorer el aviso ya lo da Windows
        WM_DEVICECHANGE if wp.0 == DBT_DEVICEARRIVAL && with(|s| s.session_shell && s.strip == h) => {
            if let Some(drives) = arrived_drives(lp.0 as *const DevBroadcastVolume) {
                let first = drives.split(' ').next().map(|drive| format!("{drive}\\"));
                notify_opening(&format!("{} {drives} · {}", tr(K::DriveConnected), tr(K::EjectFromFiles)), first);
            }
            LRESULT(1)
        }
        desktop_view::WM_FILES_OPEN_FAILED => {
            desktop_view::report_files_open_failure(h, wp);
            LRESULT(0)
        }
        WM_UWPHOST_DEGRADED => {
            desktop::claim_shell_window();
            notify(tr(K::UwpDegraded));
            LRESULT(0)
        }
        WM_NOTICE => {
            if let Some((title, target)) = NOTICE.lock().unwrap().take() {
                *NOTICE_TARGET.lock().unwrap() = target;
                *pipe::ISLAND.lock().unwrap() = Some(pipe::Island { title: title.clone(), ..Default::default() });
                with(|s| s.flash_title = Some(title));
                SetTimer(h, TIMER_FLASH, NOTICE_MS, None);
                render_pill(with(|s| s.pill));
            }
            LRESULT(0)
        }
        WM_CMD_QUIT => {
            exit_log("quit command");
            if with(|s| s.session_shell) {
                request_explorer_return(h);
            } else {
                let _ = DestroyWindow(h);
            }
            LRESULT(0)
        }
        WM_CMD_RESTART => {
            match restart_action(with(|s| s.session_shell)) {
                RestartAction::Reload => {
                    with(|s| s.theme_mtime = None);
                    tick(h);
                }
                RestartAction::Exit => { exit_log("restart command"); let _ = DestroyWindow(h); }
            }
            LRESULT(0)
        }
        WM_CMD_RETURN => {
            exit_log("return-to-explorer command");
            if with(|s| s.session_shell) {
                request_explorer_return(h);
            } else {
                let _ = DestroyWindow(h);
            }
            LRESULT(0)
        }
        WM_CMD_RETURN_READY => {
            RETURN_TO_EXPLORER_PENDING.store(false, std::sync::atomic::Ordering::Release);
            let _ = DestroyWindow(h);
            LRESULT(0)
        }
        WM_CMD_RETURN_FAILED => {
            RETURN_TO_EXPLORER_PENDING.store(false, std::sync::atomic::Ordering::Release);
            set_taskman(h, true);
            LRESULT(0)
        }
        WM_DESTROY => {
            if with(|s| s.strip) == h {
                exit_log("main window destroyed");
                desktop::shutdown();
                set_taskman(h, false);
                dock::restore_native_taskbar();
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}

fn request_explorer_return(hwnd: HWND) {
    use std::sync::atomic::Ordering;
    if RETURN_TO_EXPLORER_PENDING.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
        return;
    }
    unsafe { set_taskman(hwnd, false) };
    let target = hwnd.0 as isize;
    if std::thread::Builder::new().name("explorer-return".into()).spawn(move || {
        let message = if dock::start_system_explorer() { WM_CMD_RETURN_READY } else { WM_CMD_RETURN_FAILED };
        let posted = unsafe { PostMessageW(HWND(target as *mut _), message, WPARAM(0), LPARAM(0)).is_ok() };
        if message == WM_CMD_RETURN_FAILED || !posted {
            RETURN_TO_EXPLORER_PENDING.store(false, Ordering::Release);
        }
    }).is_err() {
        unsafe { set_taskman(hwnd, true) };
        RETURN_TO_EXPLORER_PENDING.store(false, Ordering::Release);
    }
}

unsafe fn switch_workspace(hit: Hit, right: bool) {
    let (mon, asked, state_dir) = with(|s| (s.pill_mon, s.asked, s.state_dir.clone()));
    // los puntos de la isla son los del monitor donde está
    let Some((monitor, view)) = komorebi::on((mon.left, mon.top)) else { return };
    let double = std::time::Duration::from_millis(GetDoubleClickTime() as u64);
    let asked = asked.filter(|(at, m, _)| *m == monitor && at.elapsed() < double).map(|a| a.2);
    let Some(action) = layout::switch(hit, view.focused, right, asked) else { return };
    komorebi::cancel_layout_menu();
    if let layout::Switch::Focus(i) | layout::Switch::LayoutMenu(Some(i)) = action {
        with(|s| s.asked = Some((std::time::Instant::now(), monitor, i)));
    }
    match action {
        layout::Switch::Focus(i) => komorebi::focus_workspace(monitor, i),
        layout::Switch::CycleMode => komorebi::cycle_mode(monitor),
        layout::Switch::LayoutMenu(i) => komorebi::layout_menu(monitor, i, state_dir.parent().map(Path::to_path_buf).unwrap_or_default()),
    }
}

unsafe extern "system" fn pill_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let hit = || with(|s| s.layout.hit((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32));
    if m == WM_GETOBJECT {
        if let Some(r) = accessibility::get_object(h, wp, lp) {
            return r;
        }
    }
    match m {
        WM_NCDESTROY => accessibility::destroy(h),
        accessibility::WM_ACTION => {
            let actions = accessibility::actions(h, wp.0);
            let (layout, panel) = with(|s| (s.layout.clone(), s.panel_shown.clone()));
            // solo importan la clave y los bordes: las etiquetas de la barra no cambian dónde se hace clic
            let nodes = pill_access::nodes(&layout, &pill_access::Bar { clock: "-", temp: "-", island: "", pinned: false, mode: Default::default() }, panel.as_ref());
            for (key, action) in actions {
                if action != accesskit::Action::Click {
                    continue;
                }
                if let Some((x, y)) = pill_access::click_point(&nodes, &key) {
                    let at = LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
                    let _ = PostMessageW(h, WM_LBUTTONDOWN, WPARAM(1), at);
                    let _ = PostMessageW(h, WM_LBUTTONUP, WPARAM(0), at);
                }
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let (strip, expanded, track) = with(|s| {
                let expanded = s.expand_until.is_some();
                if expanded {
                    s.expand_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(EXPAND_SECS));
                }
                (s.strip, expanded, std::mem::replace(&mut s.tracking, true))
            });
            if !track {
                let mut e = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut e);
                if !expanded {
                    // Un roce al borde de la pantalla no abre la isla: hay que quedarse HOVER_MS.
                    SetTimer(strip, TIMER_HOVER, HOVER_MS, None);
                }
                // la línea crece a píldora apenas entra el mouse
                render_pill(h);
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            let strip = with(|s| {
                s.tracking = false;
                s.strip
            });
            let _ = KillTimer(strip, TIMER_HOVER);
            let _ = PostMessageW(strip, WM_COLLAPSE, WPARAM(0), LPARAM(0));
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let target = hit();
            with(|s| s.pressed = target);
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            // la isla pudo cambiar de forma entre apretar y soltar
            if with(|s| s.pressed.take()) != hit() {
                return LRESULT(0);
            }
            let hit = hit();
            if !matches!(hit, Some(Hit::Temp | Hit::Weather)) {
                close_weather();
            }
            match hit {
                Some(Hit::Temp | Hit::Weather) => toggle_weather(h),
                Some(h @ Hit::Workspace(_)) => switch_workspace(h, false),
                Some(Hit::Prev) => media::send(media::Cmd::Prev),
                Some(Hit::Toggle) => media::send(media::Cmd::Toggle),
                Some(Hit::Next) => media::send(media::Cmd::Next),
                Some(Hit::Pin) => {
                    with(|s| {
                        s.pinned = !s.pinned;
                        s.expand_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(EXPAND_SECS));
                    });
                    render_pill(h);
                }
                Some(Hit::Clock) => toggle_clock(),
                Some(Hit::CalPrev | Hit::CalNext) => {
                    let delta = if matches!(hit, Some(Hit::CalPrev)) { -1 } else { 1 };
                    with(|s| {
                        s.cal_ym = calendar::shift_month(s.cal_ym.0, s.cal_ym.1, delta);
                        s.cal_sel = default_sel(s.cal_ym);
                    });
                    tick(with(|s| s.strip));
                }
                Some(Hit::CalCell(n)) => {
                    let day = with(|s| s.panel.as_ref().and_then(|p| p.cal.as_ref()).and_then(|c| c.cells.get(n).copied().flatten()));
                    if let Some(d) = day {
                        with(|s| s.cal_sel = calendar::days_from_civil(s.cal_ym.0, s.cal_ym.1, d));
                        tick(with(|s| s.strip));
                    }
                }
                Some(Hit::Join(n)) => {
                    let url = with(|s| s.panel.as_ref().and_then(|p| p.cal.as_ref().map_or(&p.today, |c| &c.agenda).get(n)).and_then(|l| l.join.clone()));
                    if let Some(url) = url {
                        open_link(url);
                    }
                }
                Some(Hit::HeroJoin) => {
                    if let Some(url) = with(|s| s.panel.as_ref().and_then(|p| p.next.as_ref()).and_then(|h| h.join.clone())) {
                        open_link(url);
                    }
                }
                Some(Hit::Manage | Hit::Back) => {
                    *calendars::STATUS.lock().unwrap() = None;
                    with(|s| {
                        s.panel_floor = s.panel.as_ref().map_or(0, |p| layout::panel_height(s.scale, p.shape()));
                        s.setup = matches!(hit, Some(Hit::Manage));
                        s.fade = 0.0;
                    });
                    tick(with(|s| s.strip));
                }
                Some(Hit::Paste) => {
                    add_calendar(clipboard::get(h).unwrap_or_default());
                    tick(with(|s| s.strip));
                }
                Some(Hit::Remove(n)) => {
                    let status = calendars::remove(n).err().map(|_| calendars::Status::NotSaved);
                    *calendars::STATUS.lock().unwrap() = status;
                    ics::refresh_now();
                    tick(with(|s| s.strip));
                }
                Some(Hit::Provider(n)) => {
                    with(|s| s.help = n);
                    tick(with(|s| s.strip));
                }
                Some(Hit::Surface) | None => {
                    // otra isla puede haber reemplazado al aviso: su clic ya no abre la unidad
                    let shown = with(|s| s.flash_title.clone());
                    let current = pipe::ISLAND.lock().unwrap().as_ref().map(|i| i.title.clone());
                    if let Some(path) = NOTICE_TARGET.lock().unwrap().take().filter(|_| shown.is_some() && shown == current) {
                        let (strip, root) = (with(|s| s.strip), HOST.get().map(|host| host.root.clone()).unwrap_or_default());
                        if let Err(error) = desktop_view::launch_files(&root, std::path::Path::new(&path), strip) {
                            boot_log(&root, &format!("files launch failed: {path} {error}"));
                        }
                    }
                }
            }
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            close_weather();
            match hit() {
                Some(Hit::Clock | Hit::Surface) => komorebi::tell_ahk(komorebi::WM_ISLAND_MENU, 0),
                Some(h) => switch_workspace(h, true),
                None => {}
            }
            return LRESULT(0);
        }
        WM_MBUTTONUP => {
            system::audio(system::Audio::ToggleMute);
            tick(with(|s| s.strip));
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            let delta = (wp.0 >> 16) as i16 as i32;
            system::audio(system::Audio::Adjust(delta.signum() * (delta.abs() / 60).max(1)));
            tick(with(|s| s.strip));
            return LRESULT(0);
        }
        WM_SETCURSOR => {
            let (mut p, mut r) = (POINT::default(), RECT::default());
            if GetCursorPos(&mut p).is_ok() && GetWindowRect(h, &mut r).is_ok() {
                let lp = LPARAM((((p.y - r.top) as isize) << 16) | ((p.x - r.left) as isize & 0xFFFF));
                let over_control = with(|s| s.layout.hit((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32));
                let cursor = LoadCursorW(None, if matches!(over_control, Some(Hit::Surface) | None) { IDC_ARROW } else { IDC_HAND });
                SetCursor(cursor.unwrap_or_default());
                return LRESULT(1);
            }
        }
        _ => {}
    }
    DefWindowProcW(h, m, wp, lp)
}

// El destello es solo para un cambio real en ese monitor: el primer estado leído no cuenta.
fn workspace_flash(prev: Option<&komorebi::Workspaces>, cur: Option<&komorebi::Workspaces>) -> Option<String> {
    let (p, c) = (prev?, cur?);
    if p.focused != c.focused {
        Some(format!("{} {}", tr(K::Workspace), c.focused + 1))
    } else if p.mode != c.mode {
        Some(mode_label(c.mode).to_string())
    } else if p.layout != c.layout && !p.layout.is_empty() && !c.layout.is_empty() {
        Some(format!("{} {}", tr(K::Layout), c.layout))
    } else {
        None
    }
}


fn shell_status_path(root: &Path, session_id: u32) -> PathBuf {
    root.join("state").join(format!("shell-session-{session_id}"))
}

fn shell_session_marker(root: &Path, session_id: u32) -> PathBuf {
    root.join("state").join(format!("session-shell-{session_id}"))
}

fn write_shell_status(path: &Path, pid: u32, session_shell: bool, identity: &str) -> std::io::Result<()> {
    let temp = path.with_extension(format!("tmp-{pid}"));
    std::fs::write(&temp, format!("{pid}|{}|{identity}", u8::from(session_shell)))?;
    if let Err(error) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(temp);
        return Err(error);
    }
    Ok(())
}

fn write_shell_marker(path: &Path, pid: u32, identity: &str) -> std::io::Result<()> {
    let temp = path.with_extension(format!("tmp-{pid}"));
    std::fs::write(&temp, identity)?;
    if let Err(error) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(temp);
        return Err(error);
    }
    Ok(())
}

fn policy_shell_points_to(policy_value: &str, exe: &Path) -> bool {
    let exe = exe.to_string_lossy().to_lowercase();
    !exe.is_empty() && policy_value.to_lowercase().contains(&exe)
}

fn policy_shell_value() -> String {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let mut buf = [0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let rc = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!(r"Software\Microsoft\Windows\CurrentVersion\Policies\System"), w!("Shell"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut len)) };
    if rc.is_err() { return String::new(); }
    String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)])
}

fn session_shell_mode(marker: &Path, identity: &str) -> bool {
    std::fs::read_to_string(marker).is_ok_and(|value| value.trim() == identity)
}

fn update_shell_session_state(root: &Path, session_id: u32, pid: u32, session_shell: bool, identity: &str) -> std::io::Result<(PathBuf, PathBuf)> {
    let status = shell_status_path(root, session_id);
    let marker = shell_session_marker(root, session_id);
    std::fs::create_dir_all(status.parent().unwrap_or(root))?;
    if session_shell { write_shell_marker(&marker, pid, identity)?; }
    write_shell_status(&status, pid, session_shell, identity)?;
    Ok((status, marker))
}

#[link(name = "kernel32")]
extern "system" {
    fn ProcessIdToSessionId(process_id: u32, session_id: *mut u32) -> BOOL;
}

fn current_session_id() -> Option<u32> {
    let mut session_id = 0;
    unsafe { ProcessIdToSessionId(windows::Win32::System::Threading::GetCurrentProcessId(), &mut session_id).as_bool().then_some(session_id) }
}
fn current_logon_identity() -> Option<String> {
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Luid { low: u32, high: i32 }
    #[repr(C)]
    struct TokenStatistics {
        token_id: Luid, authentication_id: Luid, expiration_time: i64, token_type: u32,
        impersonation_level: u32, dynamic_charged: u32, dynamic_available: u32,
        group_count: u32, privilege_count: u32, modified_id: Luid,
    }
    #[repr(C)]
    struct LsaUnicodeString { length: u16, maximum_length: u16, buffer: *mut u16 }
    #[repr(C)]
    struct LogonSessionData {
        size: u32, logon_id: Luid, user_name: LsaUnicodeString, logon_domain: LsaUnicodeString,
        authentication_package: LsaUnicodeString, logon_type: u32, session: u32,
        sid: *mut core::ffi::c_void, logon_time: i64,
    }
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn OpenProcessToken(process: HANDLE, access: u32, token: *mut HANDLE) -> BOOL;
        fn GetTokenInformation(token: HANDLE, class: u32, info: *mut core::ffi::c_void, size: u32, returned: *mut u32) -> BOOL;
    }
    #[link(name = "secur32")]
    unsafe extern "system" {
        fn LsaGetLogonSessionData(id: *const Luid, data: *mut *mut LogonSessionData) -> i32;
        fn LsaFreeReturnBuffer(data: *mut core::ffi::c_void) -> i32;
    }
    unsafe {
        let mut token = HANDLE::default();
        if !OpenProcessToken(windows::Win32::System::Threading::GetCurrentProcess(), 0x0008, &mut token).as_bool() { return None; }
        let mut stats = std::mem::MaybeUninit::<TokenStatistics>::zeroed();
        let mut returned = 0;
        let ok = GetTokenInformation(token, 10, stats.as_mut_ptr().cast(), std::mem::size_of::<TokenStatistics>() as u32, &mut returned).as_bool();
        let _ = CloseHandle(token);
        if !ok || returned < std::mem::size_of::<TokenStatistics>() as u32 { return None; }
        let authentication_id = stats.assume_init().authentication_id;
        let mut data = std::ptr::null_mut();
        if LsaGetLogonSessionData(&authentication_id, &mut data) != 0 || data.is_null() { return None; }
        let logon_time = (*data).logon_time;
        let _ = LsaFreeReturnBuffer(data.cast());
        (logon_time > 0).then(|| format!("{:08x}{:08x}-{:016x}", authentication_id.high as u32, authentication_id.low, logon_time as u64))
    }
}


fn shell_paths(args: &[String], executable: Option<PathBuf>) -> (PathBuf, PathBuf) {
    let arg_value = |key: &str| args.windows(2).find(|pair| pair[0] == key).map(|pair| PathBuf::from(&pair[1]));
    let root = arg_value("--root").or_else(|| {
        executable.as_ref().and_then(|exe| {
            let parent = exe.parent()?;
            if parent.file_name().is_some_and(|name| name.eq_ignore_ascii_case("bin")) {
                let state = parent.parent()?;
                if state.file_name().is_some_and(|name| name.eq_ignore_ascii_case("state")) { return state.parent().map(PathBuf::from); }
            }
            exe.ancestors().find(|path| path.join("config/shell/theme.json").is_file()).map(PathBuf::from)
        })
    }).or_else(|| std::env::current_dir().ok()).unwrap_or_default();
    let theme = arg_value("--theme").or_else(|| args.iter().enumerate().find(|(i, arg)| {
        !arg.starts_with("--") && (*i == 0 || !matches!(args[*i - 1].as_str(), "--root" | "--theme"))
    }).map(|(_, arg)| PathBuf::from(arg)))
        .unwrap_or_else(|| root.join("config").join("shell").join("theme.json"));
    (root, theme)
}

// Cada salida limpia deja su motivo: una caída sin esta línea no vino de un comando de la shell.
fn exit_log(why: &str) {
    if let Some(root) = with(|s| s.state_dir.parent().map(Path::to_path_buf)) {
        boot_log(&root, &format!("exit: {why}"));
    }
}

pub(crate) fn boot_log(root: &Path, text: &str) {
    use std::io::Write;
    let path = root.join("state").join("shell-boot.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 64 * 1024) { let _ = std::fs::rename(&path, path.with_extension("log.1")); }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{} pid={} {text}", chrono_stamp(), std::process::id());
    }
}

fn chrono_stamp() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    format!("t={secs}")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let explicit_session_shell = args.iter().any(|arg| arg == "--session-shell");
    let (root, theme_path) = shell_paths(&args, std::env::current_exe().ok());
    if !theme_path.is_file() { boot_log(&root, &format!("exit: theme missing {}", theme_path.display())); return; }
    let Some(session_id) = current_session_id() else { boot_log(&root, "exit: no session id"); return };
    let Some(identity) = current_logon_identity() else { boot_log(&root, "exit: no logon identity"); return };
    let pid = unsafe { windows::Win32::System::Threading::GetCurrentProcessId() };
    if explicit_session_shell {
        let marker = shell_session_marker(&root, session_id);
        if std::fs::create_dir_all(marker.parent().unwrap_or(&root)).is_err() || write_shell_marker(&marker, pid, &identity).is_err() { boot_log(&root, "exit: cannot write session marker"); return; }
    }
    if !explicit_session_shell && std::env::current_exe().is_ok_and(|exe| policy_shell_points_to(&policy_shell_value(), &exe)) {
        boot_log(&root, "exit: the session shell policy owns the launch");
        return;
    }
    let instance = unsafe { windows::Win32::System::Threading::CreateMutexW(None, true, w!("Local\\WinarchyShellInstance")).expect("create shell instance mutex") };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe { let _ = CloseHandle(instance); }
        boot_log(&root, "exit: another shell instance owns the mutex");
        return;
    }
    let session_shell = explicit_session_shell || session_shell_mode(&shell_session_marker(&root, session_id), &identity);
    let (session_status, session_marker) = match update_shell_session_state(&root, session_id, pid, session_shell, &identity) {
        Ok(paths) => (Some(paths.0), Some(paths.1)),
        Err(_) => { boot_log(&root, "exit: cannot write session status"); return }
    };
    boot_log(&root, &format!("start session_shell={session_shell}"));

    i18n::refresh(Some(&root));
    let state_dir = root.join("state");
    let prev_hook = std::panic::take_hook();
    let panic_root = root.clone();
    std::panic::set_hook(Box::new(move |i| {
        boot_log(&panic_root, &format!("panic in {:?}: {i}", std::thread::current().name()));
        dock::restore_native_taskbar();
        prev_hook(i);
    }));
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let inst = GetModuleHandleW(PCWSTR::null()).unwrap();
        let scale = GetDpiForSystem() as f32 / 96.0;
        // OleInitialize (no solo CoInitialize): la vista del escritorio registra su destino de arrastre al crearse y sin OLE falla (papelera, soltar archivos).
        let com_initialized = windows::Win32::System::Ole::OleInitialize(None).is_ok();
        // SetTimer de 8 ms rinde ~15 ms con la resolución por defecto: 1 ms hace real la animación.
        windows::Win32::Media::timeBeginPeriod(1);
        let theme = Theme::load(&theme_path).unwrap_or_default();
        tune::apply(&theme);

        let arrow = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let strip_class = WNDCLASSW { lpfnWndProc: Some(strip_proc), hInstance: inst.into(), hCursor: arrow, lpszClassName: w!("WinarchyShellStrip"), ..Default::default() };
        let pill_class = WNDCLASSW { lpfnWndProc: Some(pill_proc), hInstance: inst.into(), hCursor: arrow, lpszClassName: w!("WinarchyShellPill"), ..Default::default() };
        RegisterClassW(&strip_class);
        RegisterClassW(&pill_class);
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
        let rects = monitor_rects();
        let strip = CreateWindowExW(ex, strip_class.lpszClassName, w!(""), WS_POPUP, 0, 0, 1, 1, None, None, inst, None).unwrap();
        let pill = CreateWindowExW(ex | WS_EX_LAYERED, pill_class.lpszClassName, w!(""), WS_POPUP, 0, 0, 1, layout::bar_h(scale), None, None, inst, None).unwrap();

        STATE.with(|s| *s.borrow_mut() = Some(State::new(session_shell, state_dir.clone(), theme.clone(), theme_path.clone(), scale, (pill, strip), rects[0])));
        wpn::start_badges();
        let uwphost = if session_shell { uwphost::helper(&root) } else { None };
        if session_shell {
            if let Err(error) = hide_minimized_stubs() {
                boot_log(&root, &format!("minimized windows stay visible: {error}"));
            }
            if !set_taskman(strip, true) {
                boot_log(&root, "minimized windows stay visible: taskman window not registered");
            }
            desktop::init(&theme.background, &root, com_initialized, uwphost.is_some());
            wpn::start_relay(&state_dir);
            center::init(&theme);
            start::init(&root, &theme);
            switcher::init();
            komorebi::spawn_ahk_watch(root.clone());
            komorebi::spawn_komorebi_watch(root.clone());
            rescue::spawn(root.clone());
        }
        launcher::init(&theme);
        calendars::init(&state_dir);
        ics::spawn_feed(theme_path.clone());
        extras::spawn_weather(theme_path);
        accessibility::create(pill, tr(K::BarName), accesskit::Role::Toolbar);
        render_pill(pill);
        let _ = ShowWindow(pill, SW_SHOWNOACTIVATE);
        let dock_on = with(|s| s.theme.dock);
        if dock_on {
            let _ = dock::init(&with(|s| s.theme.clone()), &state_dir);
        }
        if !dock_on || !with(|s| s.theme.hide_native_taskbar) {
            dock::restore_native_taskbar_at_start();
        }
        SetTimer(strip, TIMER_TICK, 1000, None);
        komorebi::spawn_ui_watch(pill, root.clone());
        island::watch(strip, WM_ISLAND_CHECK);

        let target = strip.0 as isize;
        let _ = HOST.set(Host { hwnd: target, session_shell, root: root.clone() });
        if let Some(exe) = uwphost {
            uwphost::supervise(exe, root.clone(), move || {
                let _ = PostMessageW(HWND(target as *mut _), WM_UWPHOST_DEGRADED, WPARAM(0), LPARAM(0));
            });
        }
        pipe::serve(session_id, move |c| {
            let mut arg = 0;
            let m = match c {
                pipe::Command::Reload => WM_CMD_RELOAD,
                pipe::Command::Quit => WM_CMD_QUIT,
                pipe::Command::Restart => WM_CMD_RESTART,
                pipe::Command::ReturnToExplorer => WM_CMD_RETURN,
                pipe::Command::Redraw => WM_WORKSPACES,
                pipe::Command::Expand => WM_EXPAND,
                pipe::Command::Tray => WM_CMD_TRAY,
                pipe::Command::Start => WM_CMD_START,
                pipe::Command::Notifications => WM_CMD_NOTIFICATIONS,
                pipe::Command::News => WM_CMD_NEWS,
                pipe::Command::TrayDismiss => WM_CMD_TRAY_DISMISS,
                pipe::Command::MenuOpen => WM_CMD_MENU_OPEN,
                pipe::Command::MenuFill => WM_CMD_MENU_FILL,
                pipe::Command::MenuRelease => WM_CMD_MENU_RELEASE,
                pipe::Command::SwitcherShow => WM_CMD_SWITCHER_SHOW,
                pipe::Command::SwitcherHide => WM_CMD_SWITCHER_HIDE,
                pipe::Command::ToggleDesktop => WM_CMD_TOGGLE_DESKTOP,
                pipe::Command::ToggleClock => WM_CMD_TOGGLE_CLOCK,
                pipe::Command::DockFocus => WM_CMD_DOCK_FOCUS,
                pipe::Command::DockPin(n) => {
                    arg = n;
                    WM_CMD_DOCK_PIN
                }
                pipe::Command::FocusWindow(h) => {
                    arg = h as usize;
                    WM_CMD_FOCUS_WINDOW
                }
            };
            let _ = PostMessageW(HWND(target as *mut _), m, WPARAM(arg), LPARAM(0));
        });

        komorebi::spawn(session_id, move || {
            let _ = PostMessageW(HWND(target as *mut _), WM_WORKSPACES, WPARAM(0), LPARAM(0));
        });
        komorebi::follow_foreground();
        system::spawn(move || {
            cluster::notify();
            let _ = PostMessageW(HWND(target as *mut _), WM_VOLUME, WPARAM(0), LPARAM(0));
        });
        media::spawn(move || {
            let _ = PostMessageW(HWND(target as *mut _), WM_MEDIA, WPARAM(0), LPARAM(0));
        });
        tray::load_pins(&state_dir);
        if session_shell {
            if tray_host::spawn(theme.clone(), scale) {
                let _ = tray::spawn_cleanup(|| {
                    tray_flyout::notify();
                    cluster::notify();
                });
            } else {
                boot_log(&root, "tray host failed; returning to Explorer");
                request_explorer_return(strip);
            }
        } else {
            let _ = tray::spawn(|| {
                tray_flyout::notify();
                cluster::notify();
            });
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if press::genuine(&msg) && !desktop_view::translate_accelerator(&msg) {
                let _ = TranslateMessage(&msg);
                let _ = DispatchMessageW(&msg);
            }
        }
        boot_log(&root, "message loop ended");
        if let Some(status) = &session_status { let _ = std::fs::remove_file(status); }
        if session_shell {
            if let Some(marker) = &session_marker { let _ = std::fs::remove_file(marker); }
        }
        text::release();
        if com_initialized {
            windows::Win32::System::Ole::OleUninitialize();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_island_word_gets_room_for_its_whole_width() {
        let label = "VOL 50% · una etiqueta larga con varias palabras para sumar redondeos";
        let width_of = |s: &str| unsafe { crate::text::measure(s, "Segoe UI", 16, crate::text::BOLD, 0, windows::Win32::Graphics::Gdi::DT_SINGLELINE).0 };
        let clip = crate::layout::R { x: 7, y: 0, w: width_of(label), h: 30 };
        let cells = super::segment_cells(label, clip, width_of);
        assert_eq!(cells.iter().map(|c| c.0.as_str()).collect::<String>(), label);
        for (seg, _, cell) in cells {
            assert!(cell.w >= width_of(&seg), "{seg}: {}", cell.w);
        }
    }

    use std::path::PathBuf;

    #[test]
    fn a_volume_arrival_names_its_drive_letters() {
        use super::{arrived_drives, drive_letters, DevBroadcastVolume};
        assert_eq!(drive_letters(0), None);
        assert_eq!(drive_letters((1 << 4) | (1 << 5)).as_deref(), Some("E: F:"));
        let volume = |device_type, flags| DevBroadcastVolume { size: 18, device_type, reserved: 0, unit_mask: 1 << 3, flags };
        assert_eq!(unsafe { arrived_drives(&volume(2, 0)) }.as_deref(), Some("D:"));
        assert_eq!(unsafe { arrived_drives(&volume(2, 2)) }, None);
        assert_eq!(unsafe { arrived_drives(&volume(3, 0)) }, None);
    }

    #[test]
    fn restart_reloads_session_shell_and_exits_normal_shell() {
        assert!(matches!(super::restart_action(true), super::RestartAction::Reload));
        assert!(matches!(super::restart_action(false), super::RestartAction::Exit));
    }

    fn event(start: i64, end: i64, title: &str) -> super::ics::Event {
        super::ics::Event { start, end, all_day: false, title: title.into(), join: None }
    }

    #[test]
    fn the_countdown_lasts_until_ten_minutes_after_the_start() {
        let label = |events: &[super::ics::Event], now| super::countdown_label(events, now);
        let one = [event(100, 160, "a")];
        assert!(label(&one, 84).is_none());
        assert!(label(&one, 85).unwrap().contains("15 min"));
        assert!(label(&one, 100).is_some());
        assert!(label(&one, 110).unwrap().contains("10 "));
        assert!(label(&one, 111).is_none());
        assert!(label(&[event(100, 105, "corta")], 108).is_none(), "ya terminó");
        let two = [event(100, 160, "en curso"), event(112, 130, "próxima")];
        assert!(label(&two, 105).unwrap().starts_with("próxima"));
    }

    #[test]
    fn today_keeps_what_has_not_ended_and_counts_the_overflow() {
        let events = vec![event(0, 10, "pasó"), event(5, 30, "en curso"), event(40, 50, "b"), event(60, 70, "c"), event(80, 90, "d")];
        let left = super::today_events(events, 20);
        assert_eq!(left.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["en curso", "b", "c", "d"]);
        let lines = super::agenda_lines(&left, super::K::NothingElse, 20);
        assert_eq!(lines.len(), super::AGENDA_LINES);
        assert!(lines[2].title.starts_with("+2 "), "{}", lines[2].title);
        assert!(lines[0].next && !lines[1].next && !lines[0].past);
        assert!(super::agenda_lines(&[event(0, 10, "pasó")], super::K::NoEvents, 20)[0].past);
        assert_eq!(super::agenda_lines(&[], super::K::NothingElse, 20).len(), 1);
        let day = [event(0, 10, "pasó"), event(30, 40, "a"), event(50, 60, "b"), event(70, 80, "c")];
        let titles: Vec<String> = super::agenda_lines(&day, super::K::NoEvents, 20).into_iter().map(|l| l.title).collect();
        assert_eq!(titles, ["a", "b", "c"]);
        let all_day = |title| super::ics::Event { all_day: true, ..event(1440, 2880, title) };
        let day = [all_day("feriado"), all_day("cumple"), event(1500, 1530, "x"), event(1600, 1630, "y")];
        assert_eq!(super::agenda_lines(&day, super::K::NoEvents, 20)[0].title, "x");
        let panel = |next| super::Panel { media: None, weather: None, notes: "n".into(), cal: None, today: Vec::new(), setup: None, floor: 0, held: 0, next };
        let big = panel(Some(super::Hero { when: "a".into(), title: "b".into(), range: "c".into(), join: None }));
        let mut gone = panel(None);
        super::keep_height(Some(&big), &mut gone, 1.0);
        let mut later = panel(None);
        super::keep_height(Some(&gone), &mut later, 1.0);
        assert_eq!(super::layout::panel_height(1.0, later.shape()), super::layout::panel_height(1.0, big.shape()));
    }

    #[test]
    fn flash_only_on_a_real_workspace_change() {
        let at = |focused| super::komorebi::Workspaces { focused, ..Default::default() };
        let flashes = |p: Option<usize>, c: Option<usize>| super::workspace_flash(p.map(at).as_ref(), c.map(at).as_ref()).is_some();
        assert!(!flashes(None, Some(0)));
        assert!(!flashes(Some(2), Some(2)));
        assert!(!flashes(Some(2), None));
        assert!(flashes(Some(2), Some(3)));
    }

    #[test]
    fn shell_paths_resolve_installed_and_explicit_roots() {
        let root = PathBuf::from(r"C:\Winarchy");
        assert_eq!(super::shell_status_path(&root, 3), root.join(r"state\shell-session-3"));
        assert_eq!(super::shell_session_marker(&root, 3), root.join(r"state\session-shell-3"));
        let (installed, theme) = super::shell_paths(&[], Some(root.join(r"state\bin\winarchy-shell.exe")));
        assert_eq!(installed, root);
        assert_eq!(theme, root.join(r"config\shell\theme.json"));
        let args = ["--root".into(), root.to_string_lossy().into_owned()];
        let (explicit_root, default_theme) = super::shell_paths(&args, None);
        assert_eq!(explicit_root, root);
        assert_eq!(default_theme, root.join(r"config\shell\theme.json"));
        let explicit_theme = PathBuf::from(r"C:\Themes\custom.json");
        let args = ["--root".into(), root.to_string_lossy().into_owned(), "--theme".into(), explicit_theme.to_string_lossy().into_owned()];
        let (explicit, theme) = super::shell_paths(&args, None);
        assert_eq!(explicit, root);
        assert_eq!(theme, explicit_theme);
    }

    #[test]
    fn current_logon_identity_is_present_well_formed_and_stable() {
        let identity = super::current_logon_identity().expect("current logon identity");
        assert_eq!(identity.len(), 33);
        assert_eq!(identity.as_bytes()[16], b'-');
        assert!(identity.bytes().enumerate().all(|(i, byte)| i == 16 || byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
        assert_eq!(super::current_logon_identity(), Some(identity.clone()));
        if let Ok(expected) = std::env::var("WINARCHY_EXPECTED_LOGON_IDENTITY") {
            assert_eq!(identity, expected);
        }
    }

    #[test]
    fn shell_status_creates_a_missing_status_file() {
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("winarchy-status-create-{}-{unique}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("shell-session-3");
        let result = super::write_shell_status(&path, 42, true, "00000000000000ab-01dc000000000001");
        let content = std::fs::read_to_string(&path);
        std::fs::remove_dir_all(&root).unwrap();
        result.unwrap();
        assert_eq!(content.unwrap(), "42|1|00000000000000ab-01dc000000000001");
    }

    #[test]
    fn shell_status_replaces_malformed_existing_status() {
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("winarchy-status-replace-{}-{unique}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("shell-session-3");
        std::fs::write(&path, "malformed status").unwrap();
        let result = super::write_shell_status(&path, 43, false, "00000000000000ab-01dc000000000001");
        let content = std::fs::read_to_string(&path);
        std::fs::remove_dir_all(&root).unwrap();
        result.unwrap();
        assert_eq!(content.unwrap(), "43|0|00000000000000ab-01dc000000000001");
    }

    #[test]
    fn shell_marker_replaces_stale_identity() {
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("winarchy-marker-write-{}-{unique}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("session-shell-3");
        std::fs::write(&path, "00000000000000ab-01dc000000000000").unwrap();
        let result = super::write_shell_marker(&path, 42, "00000000000000ab-01dc000000000001");
        let content = std::fs::read_to_string(&path);
        std::fs::remove_dir_all(&root).unwrap();
        result.unwrap();
        assert_eq!(content.unwrap(), "00000000000000ab-01dc000000000001");
    }

    #[test]
    fn policy_value_matches_the_running_exe_ignoring_case() {
        let exe = std::path::Path::new(r"C:\W\winarchy-shell.exe");
        assert!(super::policy_shell_points_to(r#""c:\w\Winarchy-Shell.exe" --root "C:\W" --session-shell"#, exe));
        assert!(!super::policy_shell_points_to("explorer.exe", exe));
        assert!(!super::policy_shell_points_to("", exe));
    }

    #[test]
    fn session_shell_mode_requires_a_matching_logon_identity() {
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("winarchy-marker-mode-{}-{unique}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("session-shell-3");
        let identity = "00000000000000ab-01dc000000000001";
        let mut results = vec![super::session_shell_mode(&path, identity)];
        for content in [identity, "00000000000000ab-01dc000000000000", "malformed", ""] {
            std::fs::write(&path, content).unwrap();
            results.push(super::session_shell_mode(&path, identity));
        }
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(results, [false, true, false, false, false]);
    }

    #[test]
    fn segments_dim_keys_and_separators() {
        let seg = super::segments("CPU 26%  RAM 9% · el SEXO FE");
        assert_eq!(seg.iter().map(|(_, d)| *d).collect::<Vec<_>>(), [true, false, false, true, false, true, false, false, false]);
    }

    #[test]
    fn reload_reconciles_each_dock_enabled_transition() {
        assert_eq!(super::dock_change(false, true), super::DockChange::Enable);
        assert_eq!(super::dock_change(true, false), super::DockChange::Disable);
        assert_eq!(super::dock_change(true, true), super::DockChange::Update);
        assert_eq!(super::dock_change(false, false), super::DockChange::None);
    }
}

#[cfg(test)]
mod draw_tests {
    use super::*;

    #[test]
    fn the_island_looks_the_same_on_a_larger_surface() {
        unsafe {
            let window = || CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW, w!("STATIC"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, None, None).unwrap();
            let (pill, strip) = (window(), window());
            let theme = Theme { opacity: 1.0, ..Theme::default() };
            let state = State::new(false, std::env::temp_dir(), theme, PathBuf::new(), 1.0, (pill, strip), RECT { right: 1920, bottom: 1080, ..Default::default() });
            STATE.with(|s| *s.borrow_mut() = Some(state));
            let _turn = pipe::TEST_GLOBALS.lock().unwrap_or_else(|e| e.into_inner());
            let today = vec![AgendaLine { time: "10:00".into(), title: "a".into(), join: Some("https://meet.google.com/a".into()), next: true, past: false }];
            let now = Panel { media: None, weather: None, notes: "notes".into(), cal: None, today, setup: None, floor: 0, held: 0, next: None };
            let soon = Panel { next: Some(super::hero_of(&super::ics::Event { start: 5, end: 35, all_day: false, title: "revisión".into(), join: Some("https://meet.google.com/a".into()) }, 0)), ..now.clone() };
            let calendar = Panel { cal: Some(calendar_view((2026, 5), calendar::days_from_civil(2026, 5, 12), false, "UTC 10:00".into(), None)), ..now.clone() };
            let setup = Panel { setup: Some(SetupView { names: vec!["Trabajo".into()], status: "ok".into(), help: 0 }), ..now.clone() };
            let progress = pipe::Island { title: "copy".into(), progress: Some(0.5), ..Default::default() };
            use komorebi::Mode::*;
            for (panel, island, mode) in [(Some(now), None, Tiling), (Some(soon), None, Tiling), (Some(calendar), None, Scrolling), (Some(setup), None, Tiling), (None, Some(progress), Floating)] {
                *pipe::ISLAND.lock().unwrap() = island;
                *komorebi::CURRENT.lock().unwrap() = vec![komorebi::Workspaces { occupied: vec![true; 3], focused: 1, mode, ..Default::default() }];
                // a medio fundido y con la caja ya abierta: recorre también el velo del panel
                with(|s| {
                    s.was_open = panel.is_some();
                    s.panel = panel;
                    (s.cur_w, s.cur_h, s.fade) = (420.0, 320.0, 0.5);
                });
                // el reloj no puede cambiar de minuto entre los dos pintados
                while GetLocalTime().wSecond >= 58 {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
                surface::assert_same_on_a_larger_surface(pill, || render_pill(pill));
            }
            *pipe::ISLAND.lock().unwrap() = None;
            komorebi::CURRENT.lock().unwrap().clear();
            STATE.with(|s| *s.borrow_mut() = None);
            let _ = DestroyWindow(pill);
            let _ = DestroyWindow(strip);
        }
    }
}
