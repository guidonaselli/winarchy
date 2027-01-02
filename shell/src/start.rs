// Menú Inicio propio: pineados, todas las apps (AppsFolder), búsqueda por teclado y energía.
// Sin Explorer no existe el Inicio de Windows; esta ventana lo reemplaza y se cierra al perder el foco.
// Pineados: apps en la grilla y carpetas, archivos o .url en la franja de lugares; se anclan soltándolos sobre el logo del dock y se quitan con el menú contextual.
// Grupos: soltar una app sobre otra los crea; soltar entre celdas reordena.
// shortcut: sin recomendados ni recientes (Recent está vacío sin Explorer), los lugares no se reordenan y se agregan solo por arrastre; sumar si hace falta.
use crate::dock::{approach, blend, draw_label, draw_text, ease, fill_round_a, style};
use crate::i18n::{t, K};
use crate::layout::{px, R};
use crate::start_model::{self as model, App, LIST_ROWS};
use crate::theme::{highlight, rgb, Theme};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const ICON_DIP: i32 = 32;
const SLIDE_DIP: i32 = 10;
const ANIM_MS: u32 = 16;
const WATCH_MS: u32 = 100;
const GRACE_MS: u128 = 400;
const REFRESH_AFTER_SECS: u64 = 120;
const T_ANIM: usize = 1;
const T_WATCH: usize = 2;
const WM_SYNC: u32 = WM_APP + 43;
const POWER_GLYPH: &str = "\u{E7E8}";
const ICONS_FONT: &str = "Segoe MDL2 Assets";
pub const CLASS: PCWSTR = w!("WinarchyShellStart");

static APPS: Mutex<Vec<App>> = Mutex::new(Vec::new());
static ICONS: Mutex<Option<HashMap<String, crate::dock::Icon>>> = Mutex::new(None);
static GROUPS_PATH: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
// Lo guardado se lee una vez y se relee al abrir o al cambiar: cada repintado lo consulta varias veces.
static PINS_CACHE: Mutex<Option<Vec<String>>> = Mutex::new(None);
static GROUPS_CACHE: Mutex<Option<model::Groups>> = Mutex::new(None);
static PINS_PATH: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
static LOADING: AtomicBool = AtomicBool::new(false);
static HWND_ATOMIC: AtomicIsize = AtomicIsize::new(0);
static LOADED_AT: Mutex<Option<std::time::Instant>> = Mutex::new(None);

type Pressed = (Option<Hit>, Option<String>);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Search,
    All,
    Cell(usize),
    Chip(usize),
    Row(usize),
    Power,
}

struct Menu {
    hwnd: HWND,
    theme: Theme,
    scale: f32,
    pos: (i32, i32),
    anchor: R,
    mon: (i32, i32, i32, i32),
    bottom: bool,
    open: bool,
    opened_at: std::time::Instant,
    vis: f32,
    all: bool,
    search: model::Search,
    sel: Option<usize>,
    scroll: usize,
    hover: Option<Hit>,
    hover_t: f32,
    mouse: (i32, i32),
    last: Option<std::time::Instant>,
    anim_on: bool,
    in_menu: bool,
    pins_path: std::path::PathBuf,
    group: Option<String>,
    rename: Option<model::Search>,
    drag: Option<Drag>,
    // lo apretado y qué abría entonces: la lista puede cambiar antes de soltar
    pressed: Option<Pressed>,
}

struct Drag {
    open: String,
    from: (i32, i32),
    moved: bool,
}

#[derive(Clone, Copy)]
enum Pick {
    Group,
    Pin,
    Elevate,
    Reveal,
}

#[derive(Clone, PartialEq, Debug)]
enum Drop {
    Merge(usize),
    Before(usize),
    Out,
}

thread_local! {
    static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Menu) -> R) -> Option<R> {
    MENU.with(|c| c.try_borrow_mut().ok().and_then(|mut c| c.as_mut().map(f)))
}

struct View {
    cat: Vec<App>,
    items: Vec<usize>,
    grid_len: usize,
}

fn saved_list(path: &std::path::Path, apps: &[App]) -> Vec<String> {
    if let Some(v) = PINS_CACHE.lock().unwrap().clone() {
        return v;
    }
    match model::read_pins(path) {
        model::Saved::Ok(v) => {
            *PINS_CACHE.lock().unwrap() = Some(v.clone());
            v
        }
        _ => model::default_pins(apps),
    }
}

fn forget_saved() {
    *PINS_CACHE.lock().unwrap() = None;
    *GROUPS_CACHE.lock().unwrap() = None;
}

// Lo que muestra hoy el menú: catálogo (apps y lugares anclados) e índices en el orden visible; los primeros `grid_len` van en la grilla y el resto en la franja.
fn view(m: &Menu) -> View {
    let apps = APPS.lock().unwrap().clone();
    let saved = saved_list(&m.pins_path, &apps);
    let cat = model::catalog(&apps, &with_members(&saved));
    let (items, grid_len) = if let Some(name) = m.group.as_ref().filter(|_| m.search.text.trim().is_empty()) {
        let items: Vec<usize> = groups().get(name).into_iter().flatten().filter_map(|o| cat.iter().position(|a| a.open.eq_ignore_ascii_case(o))).take(model::PIN_COLS * model::PIN_ROWS).collect();
        let n = items.len();
        (items, n)
    } else if !m.search.text.trim().is_empty() {
        let found = model::filter(&cat, &m.search.text);
        let n = found.len();
        (found, n)
    } else if m.all {
        ((0..apps.len()).collect(), apps.len())
    } else {
        // un grupo cuyas apps se desinstalaron no ocupa celda
        let all = groups();
        let alive: Vec<String> = saved.iter().filter(|p| apps.is_empty() || model::group_name(p).is_none_or(|g| all.get(g).is_some_and(|m| m.iter().any(|o| cat.iter().any(|a| a.open.eq_ignore_ascii_case(o)))))).cloned().collect();
        let (mut grid, places) = model::pinned(&cat, &alive);
        let n = grid.len();
        grid.extend(places);
        (grid, n)
    };
    View { cat, items, grid_len }
}

// Pines y miembros de grupos: un miembro que no es app también necesita nombre e ícono.
fn with_members(saved: &[String]) -> Vec<String> {
    saved.iter().cloned().chain(groups().into_values().flatten()).collect()
}

fn groups() -> model::Groups {
    GROUPS_CACHE.lock().unwrap().get_or_insert_with(|| GROUPS_PATH.get().and_then(|p| model::read_groups(p)).unwrap_or_default()).clone()
}

// Escribe grupos antes que pines: un pin nunca queda apuntando a un grupo que no existe.
fn edit_groups(f: impl FnOnce(Vec<String>, &mut model::Groups) -> Vec<String>) -> bool {
    let Some(path) = GROUPS_PATH.get() else { return false };
    let Some(mut all) = model::read_groups(path) else { return false };
    let old = all.clone();
    let mut applied = false;
    let saved = edit_pins(|base| {
        let next = f(base.clone(), &mut all);
        // el pin de una app desinstalada no ocupa celda
        let apps = APPS.lock().unwrap().clone();
        let installed = |p: &String| !model::is_app(p) || apps.iter().any(|a| a.open.eq_ignore_ascii_case(p));
        // con la lista de apps sin cargar se cuenta todo
        let shown = |l: &[String]| l.iter().filter(|p| apps.is_empty() || model::group_name(p).map_or_else(|| installed(p), |g| all.get(g).is_none_or(|m| m.iter().any(installed)))).cloned().collect::<Vec<_>>();
        applied = model::fits(&shown(&base), &shown(&next), &all) && model::save_groups(path, &all).is_ok();
        if applied { next } else { base }
    });
    if !saved {
        let _ = model::save_groups(path, &old);
        forget_saved();
    }
    saved && applied
}

fn open_group(name: Option<String>) {
    with(|m| {
        m.group = name;
        m.rename = None;
        m.search = Default::default();
        m.all = false;
        m.sel = None;
        m.hover = None;
        m.drag = None;
    });
    unsafe {
        let _ = ReleaseCapture();
    }
    paint();
}

fn commit_rename() {
    let Some((old, wanted)) = with(|m| Some((m.group.clone()?, m.rename.take()?.text))).flatten() else { return };
    let mut name = old.clone();
    edit_groups(|base, all| {
        let (list, new) = model::rename_group(base, all, &old, &wanted);
        name = new;
        list
    });
    if !groups().contains_key(&name) {
        name = old;
    }
    with(|m| m.group = Some(name));
    paint();
}

// Zona central de una celda: agrupar; bordes: reordenar. Dentro de un grupo, soltar fuera de la grilla saca la app.
fn drop_at(x: i32, y: i32, dragged: &str) -> Option<Drop> {
    let (scale, in_group, len) = with(|m| (m.scale, m.group.is_some(), view(m).grid_len))?;
    let l = model::layout(scale);
    let cell = l.cells.iter().position(|r| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h);
    match cell {
        None => in_group.then_some(Drop::Out),
        Some(n) => {
            let r = l.cells[n];
            Some(if n >= len {
                Drop::Before(len)
            } else if x < r.x + r.w / 4 {
                Drop::Before(n)
            } else if x >= r.x + r.w * 3 / 4 {
                Drop::Before(n + 1)
            } else if in_group || model::group_name(dragged).is_some() {
                Drop::Before(if x < r.x + r.w / 2 { n } else { n + 1 })
            } else {
                Drop::Merge(n)
            })
        }
    }
}

fn drop_drag(open: String, target: Drop) {
    let Some((group, shown)) = with(|m| {
        let v = view(m);
        (m.group.clone(), v.items.iter().take(v.grid_len).map(|i| v.cat[*i].open.clone()).collect::<Vec<_>>())
    }) else {
        return;
    };
    match (group, target) {
        (Some(name), Drop::Out) => {
            if edit_groups(|base, all| model::take_out(base, all, &name, &open, None).0) {
                open_group(None);
            }
        }
        (Some(name), Drop::Before(n)) => {
            edit_groups(|base, all| {
                if let Some(members) = all.get_mut(&name) {
                    *members = model::move_pin(std::mem::take(members), &open, shown.get(n).map(String::as_str));
                }
                base
            });
        }
        (None, Drop::Before(n)) => {
            edit_pins(|base| {
                let before = shown.get(n).cloned().or_else(|| model::after_last(&base, shown.last()).map(str::to_string));
                model::move_pin(base, &open, before.as_deref())
            });
        }
        (None, Drop::Merge(n)) => {
            if let Some(dst) = shown.get(n) {
                edit_groups(|base, all| model::merge(base, all, &open, dst, t(K::StartGroupName)));
            }
        }
        _ => {}
    }
    with(|m| m.sel = None);
    paint();
}

fn list_mode(m: &Menu) -> bool {
    m.all || !m.search.text.trim().is_empty()
}

// Se crea oculto al arrancar la shell; `root` es la raíz de Winarchy (de ahí sale `state/`).
pub fn init(root: &std::path::Path, theme: &Theme) {
    let _ = PINS_PATH.set(root.join("state").join("start-pins.json"));
    let _ = GROUPS_PATH.set(root.join("state").join("start-groups.json"));
    unsafe {
        let Ok(inst) = GetModuleHandleW(PCWSTR::null()) else { return };
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), lpszClassName: CLASS, style: CS_DBLCLKS, ..Default::default() };
        RegisterClassW(&class);
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED;
        let Ok(hwnd) = CreateWindowExW(ex, CLASS, w!("Winarchy Start"), WS_POPUP, 0, 0, 1, 1, None, None, inst, None) else { return };
        crate::accessibility::create(hwnd, "Winarchy start", accesskit::Role::Menu);
        HWND_ATOMIC.store(hwnd.0 as isize, Ordering::Relaxed);
        let m = Menu {
            hwnd, theme: theme.clone(), scale: 1.0, pos: (0, 0), mon: (0, 0, 0, 0), anchor: Default::default(), bottom: true, open: false, opened_at: std::time::Instant::now(), vis: 0.0, all: false, search: Default::default(),
            sel: None, scroll: 0, hover: None, hover_t: 0.0, mouse: (-1, -1), last: None, anim_on: false, in_menu: false, pins_path: root.join("state").join("start-pins.json"), group: None, rename: None, drag: None, pressed: None,
        };
        MENU.with(|c| *c.borrow_mut() = Some(m));
    }
    refresh();
}

// Enumera AppsFolder (lo mismo que "Todas las apps" de Windows) y precarga los íconos en un hilo aparte.
fn refresh() {
    if LOADING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        unsafe {
            use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            if let Some(mut apps) = enumerate() {
                model::sort_dedupe(&mut apps);
                *APPS.lock().unwrap() = apps.clone();
                *LOADED_AT.lock().unwrap() = Some(std::time::Instant::now());
                notify();
                let saved = PINS_PATH.get().map_or_else(Vec::new, |p| saved_list(p, &apps));
                let cat = model::catalog(&apps, &with_members(&saved));
                let (grid, places) = model::pinned(&cat, &saved);
                let members = (apps.len()..cat.len()).filter(|i| !grid.contains(i) && !places.contains(i));
                let order = places.iter().chain(&grid).copied().chain(members).chain((0..apps.len()).filter(|i| !grid.contains(i)));
                for (n, i) in order.enumerate() {
                    cache_icon(&cat[i].open);
                    if n % 12 == 11 {
                        notify();
                    }
                }
                notify();
            }
            CoUninitialize();
        }
        LOADING.store(false, Ordering::SeqCst);
    });
}

// Apps instaladas según la última enumeración; una vieja se renueva sola y avisa por `launcher::apps_changed`.
pub(crate) fn apps() -> Vec<App> {
    if stale() {
        refresh();
    }
    APPS.lock().unwrap().clone()
}

fn stale() -> bool {
    LOADED_AT.lock().unwrap().is_none_or(|t| t.elapsed().as_secs() > REFRESH_AFTER_SECS)
}

// Un recurso de red puede tardar minutos en responder: su ícono es el glifo, nunca una consulta al shell.
fn is_remote(open: &str) -> bool {
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    const DRIVE_REMOTE: u32 = 4;
    if open.starts_with(r"\\") || open.contains("://") {
        return true;
    }
    let b = open.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        let root: Vec<u16> = format!("{}:\\", b[0] as char).encode_utf16().chain(std::iter::once(0)).collect();
        return unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } == DRIVE_REMOTE;
    }
    false
}

fn cache_icon(open: &str) {
    if ICONS.lock().unwrap().as_ref().is_some_and(|c| c.contains_key(open)) || (!model::is_app(open) && is_remote(open)) {
        return;
    }
    if let Some(icon) = unsafe { crate::dock::fetch_icon(open, 64) } {
        ICONS.lock().unwrap().get_or_insert_with(HashMap::new).insert(open.to_string(), icon);
    }
}

// Íconos por tipo (`kind:.pdf`, `kind:folder`): los da el registro, sin abrir el archivo. `true` si cargó alguno.
pub(crate) fn cache_kind_icons(kinds: impl Iterator<Item = String>) -> bool {
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
    let mut loaded = false;
    for kind in kinds {
        let mut guard = ICONS.lock().unwrap();
        let missing = !guard.get_or_insert_with(HashMap::new).contains_key(&kind);
        drop(guard);
        if missing {
            let name = kind.trim_start_matches("kind:");
            let attributes = if name == "folder" { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
            if let Some(icon) = unsafe { crate::dock::kind_icon(name, attributes) } {
                ICONS.lock().unwrap().get_or_insert_with(HashMap::new).insert(kind, icon);
                loaded = true;
            }
        }
    }
    loaded
}

// Íconos de los lugares recién anclados, en un hilo propio: consultar el shell no debe frenar al llamador.
fn fetch_place_icons() {
    std::thread::spawn(|| unsafe {
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if let Some(model::Saved::Ok(saved)) = PINS_PATH.get().map(|p| model::read_pins(p)) {
            with_members(&saved).iter().filter(|o| !model::is_app(o) && model::group_name(o).is_none()).for_each(|o| cache_icon(o));
        }
        notify();
        CoUninitialize();
    });
}

// Edita la lista guardada sin perder pines: no escribe sobre un JSON roto ni antes de conocer las apps.
fn edit_pins(f: impl FnOnce(Vec<String>) -> Vec<String>) -> bool {
    let Some(path) = PINS_PATH.get() else { return false };
    let apps = APPS.lock().unwrap().clone();
    let Some(base) = model::base_for_write(model::read_pins(path), &apps) else { return false };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let ok = model::save_pins(path, &f(base)).is_ok();
    forget_saved();
    notify();
    fetch_place_icons();
    ok
}

// Ancla carpetas, archivos o accesos .url soltados sobre el logo del dock.
pub fn pin_paths(paths: Vec<String>) -> bool {
    edit_pins(|base| paths.iter().fold(base, |b, p| model::pin(b, p)))
}

unsafe fn enumerate() -> Option<Vec<App>> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::*;
    let text = |item: &IShellItem, kind: SIGDN| -> Option<String> {
        let p = item.GetDisplayName(kind).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    };
    let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None).ok()?;
    let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems).ok()?;
    let mut apps = Vec::new();
    loop {
        let mut slot: [Option<IShellItem>; 1] = [None];
        let mut got = 0u32;
        if items.Next(&mut slot, Some(&mut got)).is_err() || got == 0 {
            break;
        }
        let Some(item) = slot[0].take() else { break };
        let (Some(name), Some(parse)) = (text(&item, SIGDN_NORMALDISPLAY), text(&item, SIGDN_DESKTOPABSOLUTEPARSING)) else { continue };
        let lower = name.to_lowercase();
        if name.is_empty() || lower.contains("uninstall") || lower.contains("desinstalar") {
            continue;
        }
        apps.push(App { name, open: format!(r"shell:AppsFolder\{parse}") });
    }
    (!apps.is_empty()).then_some(apps)
}

// Nombre con el que la app figura en el Inicio.
pub(crate) fn app_name(open: &str) -> Option<String> {
    APPS.lock().unwrap().iter().find(|a| a.open.eq_ignore_ascii_case(open)).map(|a| a.name.clone())
}

fn notify() {
    crate::launcher::apps_changed();
    let h = HWND_ATOMIC.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), WM_SYNC, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn available() -> bool {
    HWND_ATOMIC.load(Ordering::Relaxed) != 0
}

pub fn is_open() -> bool {
    with(|m| m.open).unwrap_or(false)
}

pub fn set_theme(theme: &Theme) {
    let dock = with(|m| m.mon).and_then(crate::dock::dock_on);
    if with(|m| {
        m.theme = theme.clone();
        if let Some((anchor, mon, bottom, scale, _)) = dock {
            (m.anchor, m.mon, m.bottom, m.scale) = (anchor, mon, bottom, scale);
        }
        // la densidad cambia el alto: se vuelve a apoyar sobre el dock
        m.pos = position(m.anchor, m.mon, m.bottom, m.scale);
        m.open
    }) == Some(true) {
        paint();
    }
}

#[cfg(test)]
pub(crate) fn span() -> (i32, i32) {
    with(|m| (m.pos.1, model::layout(m.scale).size.1)).unwrap()
}

fn position(anchor: R, mon: (i32, i32, i32, i32), bottom: bool, scale: f32) -> (i32, i32) {
    let size = model::layout(scale).size;
    (mon.0 + (mon.2 - mon.0 - size.0) / 2, crate::tray_flyout::place(anchor, mon, bottom, size, scale).1)
}

// Abre el menú sobre el dock (centrado en el monitor) o lo cierra si ya estaba abierto.
pub fn toggle(anchor: R, mon: (i32, i32, i32, i32), bottom: bool, scale: f32, theme: &Theme) {
    if is_open() {
        return close();
    }
    forget_saved();
    if stale() {
        refresh();
    }
    let (x, y) = position(anchor, mon, bottom, scale);
    let Some(h) = with(|m| {
        m.theme = theme.clone();
        m.scale = scale;
        m.mon = mon;
        m.anchor = anchor;
        m.bottom = bottom;
        m.pos = (x, y);
        m.open = true;
        m.opened_at = std::time::Instant::now();
        m.all = false;
        m.search = Default::default();
        m.scroll = 0;
        m.sel = None;
        m.hover = None;
        m.group = None;
        m.rename = None;
        m.drag = None;
        m.hwnd
    }) else {
        return;
    };
    unsafe {
        SetTimer(h, T_WATCH, WATCH_MS, None);
        if !start_anim(h) {
            paint();
        }
    }
    unsafe {
        crate::komorebi::take_front(h);
        let _ = SetFocus(h);
    }
}

pub fn close() {
    if let Some(h) = with(|m| {
        m.open = false;
        m.hwnd
    }) {
        unsafe {
            let _ = KillTimer(h, T_WATCH);
            start_anim(h);
        }
    }
}

unsafe fn start_anim(h: HWND) -> bool {
    let animate = with(|m| crate::dock::motion_enabled(&m.theme)).unwrap_or(false);
    if !animate {
        let _ = KillTimer(h, T_ANIM);
        with(|m| {
            m.vis = if m.open { 1.0 } else { 0.0 };
            m.hover_t = if m.hover.is_some() { 1.0 } else { 0.0 };
            m.anim_on = false;
            m.last = None;
        });
        paint();
        return true;
    }
    if with(|m| std::mem::replace(&mut m.anim_on, true)) == Some(false) {
        SetTimer(h, T_ANIM, ANIM_MS, None);
    }
    false
}

unsafe fn anim_tick(h: HWND) {
    let busy = with(|m| {
        let dt = m.last.map_or(ANIM_MS as f32, |l| l.elapsed().as_secs_f32() * 1000.0).min(64.0);
        m.last = Some(std::time::Instant::now());
        let target = if m.open { 1.0 } else { 0.0 };
        m.vis = approach(m.vis, target, dt, crate::tune::OPEN_MS);
        m.hover_t = approach(m.hover_t, if m.hover.is_some() { 1.0 } else { 0.0 }, dt, crate::tune::HOVER_MS);
        m.vis != target || (m.hover.is_some() && m.hover_t < 1.0) || (m.hover.is_none() && m.hover_t > 0.0)
    })
    .unwrap_or(false);
    paint();
    if !busy {
        let _ = KillTimer(h, T_ANIM);
        with(|m| {
            m.anim_on = false;
            m.last = None;
        });
    }
}

// Mientras está abierto, perder el primer plano lo cierra: el dock no activa ventanas y WM_ACTIVATE no alcanza.
unsafe fn watch(h: HWND) {
    let Some((open, since, in_menu)) = with(|m| (m.open, m.opened_at.elapsed().as_millis(), m.in_menu)) else { return };
    if open && !in_menu && since > GRACE_MS && GetForegroundWindow() != h {
        close();
    }
}

pub(crate) fn icon_pixels(open: &str, side: i32) -> Option<Vec<u32>> {
    let guard = ICONS.lock().unwrap();
    Some(scale_icon(guard.as_ref()?.get(open)?, side))
}

pub(crate) fn scale_icon(icon: &crate::dock::Icon, side: i32) -> Vec<u32> {
    let mut bgra = Vec::with_capacity(icon.px.len() * 4);
    for p in &icon.px {
        // `Icon` guarda alfa premultiplicado; `scaled` espera alfa recto.
        let a = p >> 24;
        let un = |c: u32| if a == 0 { 0 } else { ((c * 255 + a / 2) / a).min(255) as u8 };
        bgra.extend_from_slice(&[un(p & 255), un((p >> 8) & 255), un((p >> 16) & 255), a as u8]);
    }
    crate::tray_flyout::scaled(&bgra, (icon.w as u32, icon.h as u32), side)
}

pub(crate) fn blit(buf: &mut [u32], (w, h): (i32, i32), x: i32, y: i32, side: i32, pixels: &[u32]) {
    for (k, p) in pixels.iter().enumerate() {
        let (dx, dy) = (x + k as i32 % side, y + k as i32 / side);
        if dx >= 0 && dx < w && dy >= 0 && dy < h {
            blend(&mut buf[(dy * w + dx) as usize], *p);
        }
    }
}

fn user_name() -> String {
    std::env::var("USERNAME").unwrap_or_default()
}

fn group_icon(buf: &mut [u32], size: (i32, i32), at: (i32, i32), side: i32, scale: f32, name: &str) {
    let mini = (side - px(2, scale)) / 2;
    for (k, member) in groups().get(name).into_iter().flatten().take(4).enumerate() {
        if let Some(p) = icon_pixels(member, mini) {
            blit(buf, size, at.0 + (k % 2) as i32 * (side - mini), at.1 + (k / 2) as i32 * (side - mini), mini, &p);
        }
    }
}

fn paint() {
    let Some((hwnd, theme, scale, vis, pos, hover, hover_t, query, all, sel, scroll, is_list)) = with(|m| (m.hwnd, m.theme.clone(), m.scale, m.vis, m.pos, m.hover, m.hover_t, m.search.text.clone(), m.all, m.sel, m.scroll, list_mode(m))) else { return };
    unsafe {
        if vis <= 0.0 && !is_open() {
            let _ = ShowWindow(hwnd, SW_HIDE);
            crate::surface::release(hwnd);
            return;
        }
        let l = model::layout(scale);
        let Some(v) = with(|m| view(m)) else { return };
        let (apps, items) = (&v.cat, &v.items);
        let (w, h) = l.size;
        let (bg, fg, muted, accent) = (rgb(&theme.background), rgb(&theme.foreground), rgb(&theme.muted), rgb(&theme.accent));
        let st = style(&theme);
        let font = (theme.font_size).max(12);
        if let Some(mut kept) = crate::surface::frame(hwnd, (w, h)) {
            let mem = kept.dc;
            let buf = kept.pixels();
            let skin = crate::skin::Skin::of(&theme, hwnd, R { x: pos.0, y: pos.1, w, h }, scale, crate::skin::Backdrop::Popup);
            fill_round_a(buf, w, h, R { x: 0, y: 0, w, h }, px(st.radius.max(12), scale), bg, skin.alpha(st.opacity));
            skin.finish(buf, w, (w, h), px(st.radius.max(12), scale), scale);
            let pad_text = px(12, scale);
            let shade = |buf: &mut [u32], r: R, alpha: f32| fill_round_a(buf, w, h, r, px(8, scale), fg, alpha);

            shade(buf, l.search, 0.08);
            let (text, color) = if query.is_empty() { (t(K::StartSearch).to_string(), muted) } else if with(|m| m.search.selected) == Some(true) { (query.clone(), rgb(&theme.accent)) } else { (format!("{query}|"), fg) };
            draw_text(buf, w, h, R { x: l.search.x + pad_text, ..l.search }, &text, &theme.font_family, scale, color, font, DT_LEFT);

            let (group, rename, drag, mouse) = with(|m| (m.group.clone(), m.rename.as_ref().map(|r| r.text.clone()), m.drag.as_ref().filter(|d| d.moved).map(|d| d.open.clone()), m.mouse)).unwrap_or_default();
            let heading = match (&rename, &group) {
                _ if !query.is_empty() => String::new(),
                (Some(text), _) => format!("{text}|"),
                (None, Some(name)) => name.clone(),
                _ if all => t(K::StartAllApps).trim_end_matches(['>', ' ']).to_string(),
                _ => t(K::StartPinned).to_string(),
            };
            if rename.is_some() {
                shade(buf, R { w: l.all_button.x - l.header.x - pad_text, ..l.header }, 0.08);
            }
            draw_text(buf, w, h, R { x: l.header.x + pad_text, ..l.header }, &heading, &theme.font_family, scale, fg, font, DT_LEFT);
            if query.is_empty() {
                if hover == Some(Hit::All) {
                    shade(buf, l.all_button, 0.10 * ease(hover_t));
                }
                draw_label(buf, w, h, l.all_button, if all || group.is_some() { t(K::StartBack) } else { t(K::StartAllApps) }, &theme.font_family, scale, fg, font - 1);
            }

            let side = px(ICON_DIP, scale);
            let on = |hit: Hit, index: usize| hover == Some(hit) || sel == Some(index);
            if items.is_empty() && is_list {
                draw_label(buf, w, h, R { y: l.rows[2].y, h: l.rows[0].h, ..l.rows[0] }, t(K::StartNoResults), &theme.font_family, scale, muted, font);
            }
            if is_list {
                let row_side = px(24, scale);
                for (n, row) in l.rows.iter().enumerate() {
                    let index = scroll + n;
                    let Some(app) = items.get(index).and_then(|i| apps.get(*i)) else { break };
                    if on(Hit::Row(index), index) {
                        shade(buf, *row, if sel == Some(index) { 0.16 } else { 0.10 * ease(hover_t) });
                    }
                    if let Some(p) = icon_pixels(&app.open, row_side) {
                        blit(buf, (w, h), row.x + pad_text, row.y + (row.h - row_side) / 2, row_side, &p);
                    }
                    draw_text(buf, w, h, R { x: row.x + pad_text * 2 + row_side, w: row.w - pad_text * 3 - row_side, ..*row }, &app.name, &theme.font_family, scale, fg, font, DT_LEFT);
                }
            } else {
                for (n, cell) in l.cells.iter().enumerate().take(v.grid_len) {
                    let Some(app) = items.get(n).and_then(|i| apps.get(*i)) else { break };
                    if on(Hit::Cell(n), n) {
                        shade(buf, *cell, if sel == Some(n) { 0.16 } else { 0.10 * ease(hover_t) });
                    }
                    let at = (cell.x + (cell.w - side) / 2, cell.y + px(10, scale));
                    if let Some(name) = model::group_name(&app.open) {
                        shade(buf, R { x: at.0 - px(4, scale), y: at.1 - px(4, scale), w: side + px(8, scale), h: side + px(8, scale) }, 0.12);
                        group_icon(buf, (w, h), at, side, scale, name);
                    } else if let Some(p) = icon_pixels(&app.open, side) {
                        blit(buf, (w, h), at.0, at.1, side, &p);
                    }
                    let label = R { x: cell.x + px(2, scale), y: cell.y + px(10, scale) + side + px(4, scale), w: cell.w - px(4, scale), h: px(22, scale) };
                    draw_label(buf, w, h, label, &app.name, &theme.font_family, scale, fg, font - 2);
                }
                fill_round_a(buf, w, h, l.divider, 0, fg, 0.10);
                if let Some(open) = &drag {
                    match drop_at(mouse.0, mouse.1, open) {
                        Some(Drop::Merge(n)) => {
                            if v.items.get(n).is_some_and(|i| !apps[*i].open.eq_ignore_ascii_case(open)) {
                                fill_round_a(buf, w, h, l.cells[n], px(8, scale), accent, highlight(accent, bg, fg));
                            }
                        }
                        Some(Drop::Before(n)) => {
                            let after = n >= v.grid_len || (n > 0 && n % model::PIN_COLS == 0 && mouse.0 > w / 2);
                            if let Some(r) = l.cells.get(if after { n.saturating_sub(1) } else { n }) {
                                let x = if after { r.x + r.w - px(3, scale) } else { r.x };
                                fill_round_a(buf, w, h, R { x, y: r.y + px(8, scale), w: px(3, scale), h: r.h - px(16, scale) }, px(1, scale), accent, 1.0);
                            }
                        }
                        _ => {}
                    }
                    let at = (mouse.0 - side / 2, mouse.1 - side / 2);
                    if let Some(name) = model::group_name(open) {
                        group_icon(buf, (w, h), at, side, scale, name);
                    } else if let Some(p) = icon_pixels(open, side) {
                        blit(buf, (w, h), at.0, at.1, side, &p);
                    } else {
                        fill_round_a(buf, w, h, R { x: at.0, y: at.1, w: side, h: side }, px(8, scale), accent, 0.60);
                    }
                }
                if group.is_none() && items.len() == v.grid_len {
                    let hint = R { w: l.divider.w, ..l.places[0] };
                    draw_text(buf, w, h, R { x: hint.x + pad_text, ..hint }, t(K::StartPlacesHint), &theme.font_family, scale, muted, font - 2, DT_LEFT);
                }
                let chip_side = px(20, scale);
                for (k, chip) in l.places.iter().enumerate() {
                    let Some(place) = items.get(v.grid_len + k).and_then(|i| apps.get(*i)) else { break };
                    if on(Hit::Chip(k), v.grid_len + k) {
                        shade(buf, *chip, if sel == Some(v.grid_len + k) { 0.16 } else { 0.10 * ease(hover_t) });
                    }
                    let icon_at = R { x: chip.x + pad_text, y: chip.y + (chip.h - chip_side) / 2, w: chip_side, h: chip_side };
                    match icon_pixels(&place.open, chip_side) {
                        Some(p) => blit(buf, (w, h), icon_at.x, icon_at.y, chip_side, &p),
                        None => draw_label(buf, w, h, icon_at, place_glyph(&place.open), ICONS_FONT, scale, muted, 16),
                    }
                    let text = R { x: icon_at.x + chip_side + px(8, scale), w: chip.x + chip.w - icon_at.x - chip_side - px(14, scale), ..*chip };
                    draw_text(buf, w, h, text, &crate::dock::clip_title(&place.name, 16), &theme.font_family, scale, fg, font - 1, DT_LEFT);
                }
            }

            fill_round_a(buf, w, h, R { x: 0, y: l.footer.y, w, h: px(1, scale) }, 0, fg, 0.10);
            let badge = R { x: l.footer.x + px(20, scale), y: l.footer.y + (l.footer.h - px(32, scale)) / 2, w: px(32, scale), h: px(32, scale) };
            fill_round_a(buf, w, h, badge, badge.w / 2, accent, 1.0);
            let name = user_name();
            let initial: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
            draw_label(buf, w, h, badge, &initial, &theme.font_family, scale, crate::theme::contrasting_color(accent), font);
            draw_text(buf, w, h, R { x: badge.x + badge.w + px(10, scale), y: l.footer.y, w: px(260, scale), h: l.footer.h }, &name, &theme.font_family, scale, fg, font, DT_LEFT);
            if hover == Some(Hit::Power) {
                shade(buf, l.power, 0.12 * ease(hover_t));
            }
            draw_label(buf, w, h, l.power, POWER_GLYPH, ICONS_FONT, scale, fg, 16);

            let slide = ((1.0 - ease(vis)) * px(SLIDE_DIP, scale) as f32) as i32;
            let target = POINT { x: pos.0, y: pos.1 + slide };
            let sz = SIZE { cx: w, cy: h };
            let src = POINT::default();
            let bf = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: (vis.clamp(0.0, 1.0) * 255.0).round() as u8, AlphaFormat: 1 };
            let _ = UpdateLayeredWindow(hwnd, None, Some(&target), Some(&sz), mem, Some(&src), COLORREF(0), Some(&bf), ULW_ALPHA);
        }
        if !IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOWNA);
        }
        publish(hwnd, &l, &v, is_list, scroll, &query, all);
    }
}

// Glifo de respaldo cuando el shell no entrega ícono (recursos de red, URLs): carpeta, archivo o enlace.
fn place_glyph(open: &str) -> &'static str {
    let leaf = open.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or(open);
    if open.contains("://") || open.to_ascii_lowercase().ends_with(".url") {
        "\u{E774}"
    } else if leaf.contains('.') {
        "\u{E8A5}"
    } else {
        "\u{E8B7}"
    }
}

fn publish(hwnd: HWND, l: &model::Layout, v: &View, is_list: bool, scroll: usize, query: &str, all: bool) {
    let slots: Vec<(R, usize)> = if is_list {
        l.rows.iter().enumerate().map(|(n, r)| (*r, scroll + n)).collect()
    } else {
        l.cells.iter().take(v.grid_len).enumerate().map(|(n, r)| (*r, n)).chain(l.places.iter().enumerate().map(|(k, r)| (*r, v.grid_len + k))).collect()
    };
    let mut nodes: Vec<(String, accesskit::Node)> = slots
        .iter()
        .filter_map(|(r, pos)| {
            let app = v.items.get(*pos).and_then(|i| v.cat.get(*i))?;
            let mut node = accesskit::Node::new(accesskit::Role::MenuItem);
            node.set_label(app.name.clone());
            node.set_bounds(accesskit::Rect::new(r.x as f64, r.y as f64, (r.x + r.w) as f64, (r.y + r.h) as f64));
            node.add_action(accesskit::Action::Click);
            Some((app.open.clone(), node))
        })
        .collect();
    let bounds = |r: &R| accesskit::Rect::new(r.x as f64, r.y as f64, (r.x + r.w) as f64, (r.y + r.h) as f64);
    let mut search = accesskit::Node::new(accesskit::Role::SearchInput);
    search.set_label(t(K::StartSearch).to_string());
    search.set_value(query.to_string());
    search.set_bounds(bounds(&l.search));
    nodes.push(("search".to_string(), search));
    if query.trim().is_empty() {
        let mut toggle = accesskit::Node::new(accesskit::Role::Button);
        let group = with(|m| m.group.clone().map(|n| m.rename.as_ref().map_or(n, |r| r.text.clone()))).flatten();
        toggle.set_label(match group {
            Some(name) => format!("{} ({name})", t(K::StartBack).trim_start_matches(['<', ' '])),
            None => if all { t(K::StartPinned) } else { t(K::StartAllApps) }.trim_end_matches(['>', ' ']).to_string(),
        });
        toggle.set_bounds(bounds(&l.all_button));
        toggle.add_action(accesskit::Action::Click);
        nodes.push(("all".to_string(), toggle));
    }
    let mut power = accesskit::Node::new(accesskit::Role::Button);
    power.set_label(t(K::PowerShutdown).to_string());
    power.set_bounds(accesskit::Rect::new(l.power.x as f64, l.power.y as f64, (l.power.x + l.power.w) as f64, (l.power.y + l.power.h) as f64));
    power.add_action(accesskit::Action::Click);
    nodes.push(("power".to_string(), power));
    crate::accessibility::publish(hwnd, "Winarchy start", l.size, nodes, None);
}

fn hit_at(x: i32, y: i32) -> Option<Hit> {
    let (scale, list, scroll) = with(|m| (m.scale, list_mode(m), m.scroll))?;
    let l = model::layout(scale);
    let inside = |r: &R| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h;
    if inside(&l.power) {
        return Some(Hit::Power);
    }
    if inside(&l.search) {
        return Some(Hit::Search);
    }
    if inside(&l.all_button) && with(|m| m.search.text.trim().is_empty()).unwrap_or(false) {
        return Some(Hit::All);
    }
    if list {
        l.rows.iter().position(inside).map(|n| Hit::Row(scroll + n))
    } else {
        let len = with(|m| view(m).grid_len)?;
        l.cells.iter().take(len).position(inside).map(Hit::Cell).or_else(|| l.places.iter().position(inside).map(Hit::Chip))
    }
}

// Posición en `View::items` de lo que hay bajo un golpe del mouse; las fichas van después de la grilla.
fn target_at(x: i32, y: i32) -> Pressed {
    let hit = hit_at(x, y);
    (hit, hit.and_then(position_of).and_then(open_at))
}

fn position_of(hit: Hit) -> Option<usize> {
    match hit {
        Hit::Cell(n) | Hit::Row(n) => Some(n),
        Hit::Chip(k) => with(|m| view(m).grid_len + k),
        _ => None,
    }
}

fn open_at(position: usize) -> Option<String> {
    with(|m| {
        let v = view(m);
        v.items.get(position).and_then(|i| v.cat.get(*i)).map(|a| a.open.clone())
    })
    .flatten()
}

fn launch_at(position: usize) {
    if let Some(open) = open_at(position) {
        if let Some(name) = model::group_name(&open) {
            return open_group(Some(name.to_string()));
        }
        let elevate = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 && GetKeyState(VK_SHIFT.0 as i32) < 0 } && crate::dock_menu::elevatable(&open);
        close();
        if elevate {
            crate::dock_menu::launch_elevated(&open, "");
        } else {
            crate::dock_menu::launch(&open, "");
        }
    }
}

// Menú contextual de un elemento: quita un pin del Inicio o ancla una app de la lista; usa el mismo guardia `in_menu` que el de energía.
unsafe fn item_menu(position: usize, at: (i32, i32)) {
    let Some(open) = open_at(position) else { return };
    let pinned = PINS_PATH.get().is_some_and(|p| matches!(model::read_pins(p), model::Saved::Ok(v) if v.iter().any(|o| o.eq_ignore_ascii_case(&open))));
    let in_group = with(|m| m.group.clone().filter(|_| !list_mode(m))).flatten();
    let group = model::group_name(&open).map(str::to_string);
    let pinnable = pinned || in_group.is_some() || model::is_app(&open);
    let (elevatable, location) = if group.is_none() { crate::dock_menu::elevatable_and_location(&open) } else { (false, None) };
    // el pin anterior en la grilla principal: agrupar sin mouse
    let previous = with(|m| {
        let v = view(m);
        (!list_mode(m) && m.group.is_none() && position > 0 && position < v.grid_len).then(|| v.cat[v.items[position - 1]].open.clone())
    })
    .flatten()
    .filter(|_| model::is_launcher(&open));
    let mut entries = Vec::new();
    if previous.is_some() {
        entries.push((t(K::StartGroupPrevious).to_string(), Pick::Group));
    }
    if pinnable {
        let label = if in_group.is_some() { K::StartLeaveGroup } else if group.is_some() { K::StartUngroup } else if pinned { K::StartUnpin } else { K::StartPin };
        entries.push((t(label).to_string(), Pick::Pin));
    }
    if elevatable {
        entries.push((t(K::MenuElevate).to_string(), Pick::Elevate));
    }
    if location.is_some() {
        entries.push((t(K::MenuReveal).to_string(), Pick::Reveal));
    }
    if entries.is_empty() {
        return;
    }
    with(|m| m.in_menu = true);
    let (theme, scale) = with(|m| (m.theme.clone(), m.scale)).unwrap_or_default();
    let labels: Vec<String> = entries.iter().map(|(label, _)| label.clone()).collect();
    let picked = crate::menu::pick(&labels, at, crate::menu::Anchor::TopLeft, &theme, scale).and_then(|i| entries.get(i).map(|(_, pick)| *pick));
    if let Some(hw) = with(|m| m.hwnd) {
        let _ = SetForegroundWindow(hw);
    }
    with(|m| {
        m.in_menu = false;
        m.opened_at = std::time::Instant::now();
    });
    match picked {
        Some(Pick::Group) => {
            drop_drag(open.clone(), Drop::Merge(position - 1));
        }
        Some(Pick::Elevate) => {
            close();
            crate::dock_menu::launch_elevated(&open, "");
        }
        Some(Pick::Reveal) => {
            close();
            crate::launcher::reveal(&location.unwrap_or_default());
        }
        Some(Pick::Pin) => {
            if let Some(name) = &in_group {
                drop_drag(open.clone(), Drop::Out);
                if groups().contains_key(name) {
                    open_group(Some(name.clone()));
                }
            } else if let Some(name) = &group {
                edit_groups(|base, all| model::ungroup(base, all, name));
            } else {
                edit_pins(|base| if pinned { model::unpin(base, &open) } else { model::pin(base, &open) });
            }
            with(|m| m.sel = None);
            paint();
        }
        None => {}
    }
}

// Esquina superior izquierda en pantalla de lo seleccionado, para abrir el menú desde el teclado.
fn selection_origin() -> Option<(usize, (i32, i32))> {
    with(|m| {
        let pos = m.sel?;
        let l = model::layout(m.scale);
        let grid_len = view(m).grid_len;
        let r = if list_mode(m) { *l.rows.get(pos.checked_sub(m.scroll)?)? } else if pos < grid_len { *l.cells.get(pos)? } else { *l.places.get(pos - grid_len)? };
        Some((pos, (m.pos.0 + r.x + r.w / 2, m.pos.1 + r.y + r.h / 2)))
    })
    .flatten()
}

fn set_all(all: bool) {
    unsafe {
        let _ = ReleaseCapture();
    }
    with(|m| {
        m.group = None;
        m.rename = None;
        m.drag = None;
        m.all = all;
        m.scroll = 0;
        m.sel = None;
        m.hover = None;
    });
    paint();
}

fn move_selection(dx: i32, dy: i32) {
    with(|m| {
        let v = view(m);
        m.sel = if list_mode(m) { model::step(m.sel, v.items.len(), dx, dy, 1) } else { model::step_sections(m.sel, v.grid_len, v.items.len() - v.grid_len, dx, dy) };
        if let Some(s) = m.sel {
            m.scroll = if list_mode(m) { model::scroll_to(m.scroll, s) } else { 0 };
        }
    });
    paint();
}

// Ctrl+flechas mueve el pin seleccionado, como arrastrarlo.
fn reorder_selection(step: i32) {
    let Some((open, to)) = with(|m| {
        let v = view(m);
        let from = m.sel.filter(|s| !list_mode(m) && *s < v.grid_len)?;
        let to = from.checked_add_signed(step as isize).filter(|t| *t < v.grid_len)?;
        Some((v.cat[v.items[from]].open.clone(), to))
    })
    .flatten() else {
        return;
    };
    drop_drag(open, Drop::Before(if step > 0 { to + 1 } else { to }));
    with(|m| m.sel = Some(to));
    paint();
}

fn edit_query(edit: model::Edit) {
    with(|m| {
        m.search.apply(edit);
        m.scroll = 0;
        m.sel = (!m.search.text.trim().is_empty()).then_some(0);
        // al escribir manda el teclado: sin esto quedan dos filas resaltadas
        m.hover = None;
    });
    paint();
}

unsafe fn power_menu() {
    let Some((scale, pos)) = with(|m| {
        m.in_menu = true;
        (m.scale, m.pos)
    }) else {
        return;
    };
    let l = model::layout(scale);
    let labels = [K::PowerLock, K::PowerSleep, K::PowerShutdown, K::PowerRestart, K::PowerSignOut].map(|k| t(k).to_string());
    let theme = with(|m| m.theme.clone()).unwrap_or_default();
    let picked = crate::menu::pick(&labels, (pos.0 + l.power.x + l.power.w, pos.1 + l.power.y), crate::menu::Anchor::BottomRight, &theme, scale).map_or(0, |i| i + 1);
    if let Some(hw) = with(|m| m.hwnd) {
        let _ = SetForegroundWindow(hw);
    }
    with(|m| {
        m.in_menu = false;
        m.opened_at = std::time::Instant::now();
    });
    let args: Option<(&str, &[&str])> = match picked {
        1 => Some(("rundll32.exe", &["user32.dll,LockWorkStation"])),
        2 => {
            close();
            // vuelve recién al despertar: en el hilo de interfaz dispararía el aborto por cuelgue
            std::thread::spawn(|| unsafe { windows::Win32::System::Power::SetSuspendState(false, false, false) });
            None
        }
        3 | 4 => {
            close();
            crate::power::off(picked == 4);
            None
        }
        5 => Some(("shutdown.exe", &["/l"])),
        _ => None,
    };
    if let Some((exe, a)) = args {
        use std::os::windows::process::CommandExt;
        close();
        let _ = std::process::Command::new(exe).args(a).creation_flags(0x0800_0000).spawn();
    }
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
        // Alt+F4: la ventana es una para toda la sesión, destruirla dejaría sin Inicio
        WM_CLOSE => {
            close();
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == T_ANIM => {
            anim_tick(h);
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == T_WATCH => {
            watch(h);
            return LRESULT(0);
        }
        WM_SYNC => {
            if is_open() {
                paint();
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let (x, y) = client(lp);
            if with(|s| s.rename.is_some()) == Some(true) {
                commit_rename();
            }
            if let Some(hit @ Hit::Cell(_)) = hit_at(x, y) {
                if let Some(open) = position_of(hit).and_then(open_at) {
                    with(|s| s.drag = Some(Drag { open, from: (x, y), moved: false }));
                }
            }
            let target = target_at(x, y);
            with(|s| s.pressed = Some(target));
            SetCapture(h);
            return LRESULT(0);
        }
        WM_CAPTURECHANGED => {
            with(|s| s.pressed = None);
            if with(|s| s.drag.take().is_some_and(|d| d.moved)) == Some(true) {
                paint();
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let (x, y) = client(lp);
            let slack = GetSystemMetrics(SM_CXDRAG).max(4);
            let dragging = with(|s| {
                let d = s.drag.as_mut()?;
                d.moved |= (x - d.from.0).abs() > slack || (y - d.from.1).abs() > slack;
                d.moved.then(|| {
                    s.mouse = (x, y);
                    s.hover = None;
                })
            })
            .flatten()
            .is_some();
            if dragging {
                paint();
                return LRESULT(0);
            }
            // repintar bajo un mouse quieto también manda WM_MOUSEMOVE: eso no devuelve el resaltado
            if with(|s| std::mem::replace(&mut s.mouse, (x, y))) == Some((x, y)) {
                return LRESULT(0);
            }
            let hit = hit_at(x, y);
            if with(|s| std::mem::replace(&mut s.hover, hit)) != Some(hit) {
                start_anim(h);
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as i32;
            with(|s| {
                s.hover = None;
                if list_mode(s) {
                    let max = view(s).items.len().saturating_sub(LIST_ROWS);
                    s.scroll = (s.scroll as i32 - delta.signum() * 3).clamp(0, max as i32) as usize;
                }
            });
            paint();
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let (x, y) = client(lp);
            let drag = with(|s| s.drag.take()).flatten();
            let pressed = with(|s| s.pressed.take()).flatten();
            let _ = ReleaseCapture();
            if let Some(d) = drag.filter(|d| d.moved) {
                match drop_at(x, y, &d.open) {
                    Some(target) => drop_drag(d.open, target),
                    None => paint(),
                }
                return LRESULT(0);
            }
            let mut area = RECT::default();
            let _ = GetClientRect(h, &mut area);
            if pressed != Some(target_at(x, y)) || !PtInRect(&area, POINT { x, y }).as_bool() {
                return LRESULT(0);
            }
            let in_group = with(|s| s.group.is_some() && s.search.text.trim().is_empty()) == Some(true);
            match hit_at(x, y) {
                Some(Hit::All) if in_group => open_group(None),
                None if in_group => {
                    let header = with(|s| model::layout(s.scale).header).unwrap_or(R { x: 0, y: 0, w: 0, h: 0 });
                    if y >= header.y && y < header.y + header.h && x >= header.x {
                        with(|s| {
                            let mut text = model::Search::default();
                            text.apply(model::Edit::Insert(s.group.as_deref().unwrap_or_default()));
                            text.apply(model::Edit::SelectAll);
                            s.rename = Some(text);
                        });
                        paint();
                    } else {
                        open_group(None);
                    }
                }
                Some(Hit::All) => set_all(!with(|s| s.all).unwrap_or(false)),
                Some(Hit::Power) => power_menu(),
                Some(hit @ (Hit::Cell(_) | Hit::Row(_) | Hit::Chip(_))) => position_of(hit).map_or((), launch_at),
                _ => {}
            }
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            let (x, y) = client(lp);
            if let Some(position) = hit_at(x, y).and_then(position_of) {
                let pos = with(|s| s.pos).unwrap_or_default();
                item_menu(position, (pos.0 + x, pos.1 + y));
            }
            return LRESULT(0);
        }
        WM_SYSKEYDOWN if VIRTUAL_KEY(wp.0 as u16) == VK_F10 && GetKeyState(VK_SHIFT.0 as i32) < 0 => {
            if let Some((position, at)) = selection_origin() {
                item_menu(position, at);
            }
            return LRESULT(0);
        }
        WM_KEYDOWN if with(|s| s.rename.is_some()) == Some(true) => {
            match VIRTUAL_KEY(wp.0 as u16) {
                VK_RETURN => commit_rename(),
                VK_ESCAPE => {
                    with(|s| s.rename = None);
                    paint();
                }
                VK_BACK => {
                    with(|s| s.rename.as_mut().map(|r| r.apply(model::Edit::Backspace)));
                    paint();
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_CHAR if with(|s| s.rename.is_some()) == Some(true) => {
            if let Some(c) = char::from_u32(wp.0 as u32).filter(|c| !c.is_control()) {
                with(|s| s.rename.as_mut().map(|r| r.apply(model::Edit::Insert(c.encode_utf8(&mut [0; 4])))));
                paint();
            }
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            if matches!(VIRTUAL_KEY(wp.0 as u16), VK_HOME | VK_END | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) {
                with(|s| s.search.apply(model::Edit::Deselect));
            }
            match VIRTUAL_KEY(wp.0 as u16) {
                VK_HOME | VK_END => paint(),
                VK_F2 if with(|s| s.group.is_some() && s.search.text.is_empty()) == Some(true) => {
                    with(|s| {
                        let mut text = model::Search::default();
                        text.apply(model::Edit::Insert(s.group.as_deref().unwrap_or_default()));
                        text.apply(model::Edit::SelectAll);
                        s.rename = Some(text);
                    });
                    paint();
                }
                VK_ESCAPE if with(|s| s.group.is_some() && s.search.text.is_empty()) == Some(true) => open_group(None),
                VK_ESCAPE => {
                    if with(|s| s.search.text.is_empty()).unwrap_or(true) {
                        close();
                    } else {
                        edit_query(model::Edit::Clear);
                    }
                }
                VK_RETURN => {
                    let sel = with(|s| s.sel).flatten();
                    let empty = with(|s| s.search.text.trim().is_empty()).unwrap_or(true);
                    if let Some(n) = sel.or(if empty { None } else { Some(0) }) {
                        launch_at(n);
                    }
                }
                VK_BACK => edit_query(if GetKeyState(VK_CONTROL.0 as i32) < 0 { model::Edit::BackWord } else { model::Edit::Backspace }),
                VK_UP => move_selection(0, -1),
                VK_DOWN => move_selection(0, 1),
                VK_LEFT if GetKeyState(VK_CONTROL.0 as i32) < 0 => reorder_selection(-1),
                VK_RIGHT if GetKeyState(VK_CONTROL.0 as i32) < 0 => reorder_selection(1),
                VK_LEFT => move_selection(-1, 0),
                VK_RIGHT => move_selection(1, 0),
                VK_TAB => set_all(!with(|s| s.all).unwrap_or(false)),
                VK_APPS => {
                    if let Some((position, at)) = selection_origin() {
                        item_menu(position, at);
                    }
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_CHAR => {
            let query = || with(|s| s.search.text.clone()).unwrap_or_default();
            // con Ctrl, WM_CHAR entrega el código de control de la letra
            match wp.0 {
                0x01 => edit_query(model::Edit::SelectAll),
                0x03 => crate::clipboard::set(h, &query()),
                0x18 => {
                    crate::clipboard::set(h, &query());
                    edit_query(model::Edit::Clear);
                }
                0x16 => {
                    if let Some(text) = crate::clipboard::get(h) {
                        edit_query(model::Edit::Insert(&text));
                    }
                }
                0x1A => edit_query(model::Edit::Undo),
                code => {
                    if let Some(c) = char::from_u32(code as u32).filter(|c| !c.is_control()) {
                        edit_query(model::Edit::Insert(c.encode_utf8(&mut [0; 4])));
                    }
                }
            }
            return LRESULT(0);
        }
        m if m == crate::accessibility::WM_ACTION => {
            for (key, action) in crate::accessibility::actions(h, wp.0) {
                if action != accesskit::Action::Click {
                    continue;
                }
                if key == "power" {
                    power_menu();
                } else if key == "all" && with(|s| s.group.is_some()) == Some(true) {
                    open_group(None);
                } else if key == "all" {
                    set_all(!with(|s| s.all).unwrap_or(false));
                } else if key == "search" {
                    continue;
                } else if let Some(name) = model::group_name(&key) {
                    open_group(Some(name.to_string()));
                } else {
                    close();
                    crate::dock_menu::launch(&key, "");
                }
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, m, wp, lp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_acts_only_when_pressed_and_released_on_the_same_thing() {
        // sin enumerar las apps de la máquina
        LOADING.store(true, Ordering::SeqCst);
        init(&std::env::temp_dir().join("winarchy-start-click-test"), &Theme::default());
        let h = with(|m| m.hwnd).unwrap();
        let l = model::layout(1.0);
        let middle = |r: R| LPARAM(((r.y + r.h / 2) as isize) << 16 | (r.x + r.w / 2) as isize);
        let shows_all = || with(|m| m.all).unwrap();
        unsafe {
            SetWindowPos(h, None, 0, 0, l.size.0, l.size.1, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE).unwrap();
            SendMessageW(h, WM_LBUTTONDOWN, WPARAM(1), middle(l.power));
            SendMessageW(h, WM_LBUTTONUP, WPARAM(0), middle(l.all_button));
            assert!(!shows_all());
            SendMessageW(h, WM_LBUTTONDOWN, WPARAM(1), middle(l.all_button));
            SendMessageW(h, WM_LBUTTONUP, WPARAM(0), middle(l.all_button));
            assert!(shows_all());
            HWND_ATOMIC.store(0, Ordering::Relaxed);
            DestroyWindow(h).unwrap();
        }
        MENU.with(|c| c.borrow_mut().take());
    }
}
