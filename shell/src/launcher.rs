// Menú de Winarchy: una columna con todas las acciones, apps y submenús, con búsqueda. AHK publica el árbol en cada
// apertura y ejecuta lo elegido; esta ventana dibuja, busca y contesta con un índice.
use crate::dock::{approach, ease, fill_round_a, text_width};
use crate::i18n::{t, K};
use crate::komorebi::{take_front, tell_ahk_with, WM_MENU_RUN, WM_MENU_SHOWN};
use crate::center_images::{self as images, Source};
use crate::file_search::{Answer, Found};
use crate::launcher_model::{Act, Entry, Launcher, Verb};
use crate::layout::{px, R};
use crate::start_model::{App, Edit};
use crate::text::{BOLD, REGULAR};
use crate::theme::{highlight, readable, rgb, Theme};
use crate::tune::space;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{LazyLock, Mutex};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const NARROW_DIP: i32 = 360;
const WIDE_DIP: i32 = 600;
const PAD_DIP: i32 = 8;
const HEAD_DIP: i32 = 44;
const ROW_DIP: i32 = 40;
const FOOT_DIP: i32 = 39;
const RADIUS_DIP: i32 = 12;
const ICON_DIP: i32 = 20;
const MAX_ROWS: usize = 12;
const MIN_TOP_DIP: i32 = 60;
const ANIM_MS: u32 = 16;
const T_ANIM: usize = 1;
const WM_APPS: u32 = WM_APP + 1;
const WM_FILES: u32 = WM_APP + 2;
const WM_PICTURE: u32 = WM_APP + 3;
const WM_CLIPS: u32 = WM_APP + 4;
// antes de esto nadie llegó a leer la lista: el primer resultado puede cambiar
const QUICK_MS: u128 = 200;
const PIC_W_DIP: i32 = 304;
const PIC_H_DIP: i32 = 171;
// con menos filas la imagen no entraría
const PIC_ROWS: usize = 5;
const T_PIC: usize = 2;
const T_FRONT: usize = 3;
// antes de los 450 ms en que AHK abre la paleta de respaldo
const FRONT_MS: u32 = 300;
const PIC_RETRY_MS: u32 = 500;
const PIC_TRIES: u32 = 30;
const MAX_USES: usize = 500;
// letras que entran en la columna angosta junto al ícono y la flecha
const NARROW_CHARS: usize = 31;
const VEIL_ALPHA: u8 = 102;
const APPS: &str = "apps";
const CLIPS: &str = "clipboard";
const ICONS_FONT: &str = "Segoe MDL2 Assets";
const CHEVRON: &str = "\u{E76C}";
const CHECK: &str = "\u{E73E}";
const CLASS: PCWSTR = w!("WinarchyShellMenu");
const VEIL_CLASS: PCWSTR = w!("WinarchyShellMenuVeil");

pub struct Opening {
    pub turn: u32,
    // GetTickCount64 desde el que AHK ya abrió la paleta de respaldo; 0 = no vence
    pub until: u64,
    // tecla del atajo todavía apretada: su repetición no es una pulsación nueva
    pub held: u16,
    pub mode: String,
    pub path: Vec<usize>,
    pub root: Entry,
}

pub static OPENING: Mutex<Option<Opening>> = Mutex::new(None);
pub static FILLS: Mutex<Vec<(u32, String, Vec<Entry>)>> = Mutex::new(Vec::new());
static ANSWER: Mutex<Option<Answer>> = Mutex::new(None);
static USES: LazyLock<Mutex<HashMap<String, u32>>> = LazyLock::new(Default::default);
static HWND_ATOMIC: AtomicIsize = AtomicIsize::new(0);

struct Open {
    turn: u32,
    mode: String,
    menu: Launcher,
    apps: Vec<App>,
    previous: HWND,
    // ya tuvo el foco y AHK lo sabe
    front: bool,
    // última búsqueda pedida al índice
    asked: Option<(String, std::time::Instant)>,
    // imagen elegida y cuántas veces se la buscó: AHK puede estar generándola
    pic: (String, u32),
}

// Lo elegido espera a que se suelte la tecla: si el foco volviera antes, su repetición caería en otra ventana.
struct Leaving {
    open: Open,
    act: Act,
    key: u16,
    // al apretar: al soltar Enter pueden no estar ya abajo
    elevate: bool,
}

struct Menu {
    hwnd: HWND,
    veil: HWND,
    theme: Theme,
    mon: (i32, i32, i32, i32),
    scale: f32,
    top: i32,
    wide: f32,
    last: Option<std::time::Instant>,
    mouse: (i32, i32),
    // qué fila se apretó: mientras el botón está abajo pueden llegar otras a su lugar
    pressed: Option<(usize, String, String, Option<u32>)>,
    surrogate: Option<u16>,
    held: u16,
    wheel: i32,
    // un doble clic sobre una fila peligrosa no es la confirmación
    armed_at: Option<std::time::Instant>,
    open: Option<Open>,
    leaving: Option<Leaving>,
}

thread_local! {
    static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Menu) -> R) -> Option<R> {
    MENU.with(|c| c.try_borrow_mut().ok().and_then(|mut c| c.as_mut().map(f)))
}

fn with_open<R>(f: impl FnOnce(&mut Open) -> R) -> Option<R> {
    with(|m| m.open.as_mut().map(f)).flatten()
}

pub fn init(theme: &Theme) {
    unsafe {
        let Ok(inst) = GetModuleHandleW(PCWSTR::null()) else { return };
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), hCursor: cursor, lpszClassName: CLASS, ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(veil_proc), hInstance: inst.into(), hCursor: cursor, lpszClassName: VEIL_CLASS, hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0), ..Default::default() });
        let layered = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED;
        let Ok(veil) = CreateWindowExW(layered | WS_EX_NOACTIVATE, VEIL_CLASS, PCWSTR::null(), WS_POPUP, 0, 0, 1, 1, None, None, inst, None) else { return };
        let _ = SetLayeredWindowAttributes(veil, COLORREF(0), VEIL_ALPHA, LWA_ALPHA);
        let Ok(hwnd) = CreateWindowExW(layered, CLASS, w!("Winarchy"), WS_POPUP, 0, 0, 1, 1, None, None, inst, None) else { return };
        crate::accessibility::create(hwnd, "Winarchy", accesskit::Role::Menu);
        MENU.with(|c| {
            *c.borrow_mut() = Some(Menu {
                hwnd, veil, theme: theme.clone(), mon: (0, 0, 0, 0), scale: 1.0, top: 0, wide: 0.0, last: None, mouse: (0, 0), pressed: None, armed_at: None, surrogate: None, held: 0, wheel: 0, open: None, leaving: None,
            })
        });
        HWND_ATOMIC.store(hwnd.0 as isize, Ordering::Relaxed);
    }
    crate::start::apps();
    std::thread::spawn(|| {
        if let Some(uses) = uses_path().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()) {
            *USES.lock().unwrap() = uses;
        }
    });
    crate::file_search::start(Box::new(|answer| {
        let found = answer.found.clone();
        *ANSWER.lock().unwrap() = Some(answer);
        wake(WM_FILES);
        if found.is_some_and(|f| crate::start::cache_kind_icons(f.iter().map(kind))) {
            wake(WM_FILES);
        }
    }));
}

fn uses_path() -> Option<std::path::PathBuf> {
    crate::HOST.get().map(|h| h.root.join("state/launcher-uses.json"))
}

// Cuántas veces se abrió cada cosa; al llenarse se divide a la mitad y lo que no se usa se olvida.
fn count_use(uses: &mut HashMap<String, u32>, open: &str) {
    *uses.entry(open.to_owned()).or_default() += 1;
    while uses.len() > MAX_USES {
        uses.retain(|_, n| {
            *n /= 2;
            *n > 0
        });
    }
}

fn remember(open: &str) {
    let mut uses = USES.lock().unwrap();
    count_use(&mut uses, open);
    let (Some(path), Ok(json)) = (uses_path(), serde_json::to_vec(&*uses)) else { return };
    drop(uses);
    std::thread::spawn(move || {
        let fresh = path.with_extension("tmp");
        let _ = std::fs::write(&fresh, json).and_then(|_| std::fs::rename(&fresh, &path));
    });
}

// Clave del ícono: el del tipo de archivo, sin tocar el disco.
fn kind(f: &Found) -> String {
    let ext = std::path::Path::new(&f.name).extension().map(|e| e.to_string_lossy().to_lowercase());
    match ext {
        _ if f.is_folder => "kind:folder".into(),
        // una extensión rara (un hash) no merece su propio ícono en memoria
        Some(ext) if ext.len() <= 6 => format!("kind:.{ext}"),
        _ => "kind:.".into(),
    }
}

fn file_entry(f: &Found) -> Entry {
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    let hint = match f.folder.strip_prefix(&home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('\\')) => format!("~{rest}"),
        _ => f.folder.clone(),
    };
    Entry { text: f.name.clone(), hint, open: f.path(), ic: if f.is_folder { 0xE8B7 } else { 0xE8A5 }, icon: kind(f), file: true, ..Default::default() }
}

fn files_arrived() {
    let answer = ANSWER.lock().unwrap().take();
    let Some(a) = answer else { return paint() };
    let label = t(match (&a.found, a.done) {
        (None, _) => K::MenuFilesDown,
        (_, false) => K::MenuFilesReading,
        _ if a.unread => K::MenuFilesUnread,
        _ => K::MenuFiles,
    });
    let files = a.found.map(|f| f.iter().map(file_entry).collect());
    let changed = with_open(|open| {
        let quick = open.asked.as_ref().is_some_and(|(_, at)| at.elapsed().as_millis() < QUICK_MS);
        open.menu.set_files(&a.text, files, label, a.done, quick)
    });
    if changed == Some(true) {
        settle();
    }
}

fn ask_files(open: &mut Open) {
    match open.menu.wants_files() {
        None => open.asked = None,
        Some(text) if open.asked.as_ref().is_none_or(|(asked, _)| asked != text) => {
            crate::file_search::ask(text);
            open.asked = Some((text.to_owned(), std::time::Instant::now()));
        }
        Some(_) => {}
    }
}

pub fn set_theme(theme: &Theme) {
    if with(|m| {
        m.theme = theme.clone();
        m.open.is_some()
    }) == Some(true)
    {
        paint();
    }
}

// Desde el hilo que enumera las apps: la lista o un ícono cambió.
pub fn apps_changed() {
    wake(WM_APPS);
}

// El velo cubre el monitor: Windows lo da por pantalla completa y la barra y el dock no deben reaccionar.
pub fn showing() -> bool {
    let h = HWND_ATOMIC.load(Ordering::Relaxed);
    h != 0 && unsafe { IsWindowVisible(HWND(h as *mut _)).as_bool() }
}

fn wake(message: u32) {
    let h = HWND_ATOMIC.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), message, WPARAM(0), LPARAM(0));
        }
    }
}

// Los accesos de Winarchy del menú Inicio repiten acciones que este menú ya tiene.
fn listed(app: &App) -> bool {
    app.name == "Winarchy Files" || !app.name.starts_with("Winarchy ")
}

fn app_entries(apps: &[App]) -> Vec<Entry> {
    apps.iter().filter(|a| listed(a)).map(|a| Entry { text: a.name.clone(), open: a.open.clone(), ..Default::default() }).collect()
}

unsafe fn monitor_under_mouse() -> RECT {
    let mut at = POINT::default();
    let _ = GetCursorPos(&mut at);
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut info);
    info.rcMonitor
}

fn height(rows: usize, scale: f32) -> i32 {
    px(2 * PAD_DIP + space(HEAD_DIP) + space(FOOT_DIP) + space(ROW_DIP) * rows.max(1) as i32, scale)
}

fn picture_size(scale: f32) -> (i32, i32) {
    (px(PIC_W_DIP, scale), px(PIC_H_DIP, scale))
}

fn picture_ready() {
    wake(WM_PICTURE);
}

// Pide la imagen de lo elegido y suelta las demás.
fn ask_picture() {
    let Some((hwnd, pic, side)) = with(|m| {
        let (hwnd, side) = (m.hwnd, picture_size(m.scale));
        let open = m.open.as_mut()?;
        let l = &open.menu;
        let pic = l.selected().filter(|_| l.pictured()).map(|r| l.entry(r).pic.clone()).unwrap_or_default();
        if pic == open.pic.0 {
            return None;
        }
        open.pic = (pic.clone(), 0);
        Some((hwnd, pic, side))
    })
    .flatten() else {
        return;
    };
    images::retry_failed();
    let wanted = (!pic.is_empty()).then(|| (Source::File(pic.clone()), side.0, side.1));
    images::want(wanted.into_iter().collect(), picture_ready);
    unsafe {
        if pic.is_empty() {
            let _ = KillTimer(hwnd, T_PIC);
        } else {
            SetTimer(hwnd, T_PIC, PIC_RETRY_MS, None);
        }
    }
}

// La imagen puede estar generándose: se vuelve a mirar unos segundos y después se deja.
fn retry_picture(hwnd: HWND) {
    let again = with(|m| {
        let side = picture_size(m.scale);
        let open = m.open.as_mut()?;
        open.pic.1 += 1;
        let request = (Source::File(open.pic.0.clone()), side.0, side.1);
        (open.pic.1 <= PIC_TRIES && images::cached(&request.0, side.0, side.1).is_none()).then_some(request)
    })
    .flatten();
    match again {
        Some(request) => {
            images::retry_failed();
            images::want([request].into(), picture_ready);
        }
        None => {
            unsafe {
                let _ = KillTimer(hwnd, T_PIC);
            }
            paint();
        }
    }
}

pub fn show() {
    let Some(o) = OPENING.lock().unwrap().take() else { return };
    if o.until != 0 && unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } > o.until {
        return;
    }
    finish();
    if with_open(|open| open.mode == o.mode) == Some(true) {
        tell_ahk_with(WM_MENU_SHOWN, 0, o.turn as isize);
        return dismiss(None);
    }
    unsafe {
        let r = monitor_under_mouse();
        let Some(hwnd) = place(o, r, crate::mon_scale(&r)) else { return };
        bring(hwnd);
    }
}

unsafe fn bring(hwnd: HWND) {
    let front = take_front(hwnd);
    let _ = SetFocus(hwnd);
    if front {
        in_front(hwnd);
    } else {
        SetTimer(hwnd, T_FRONT, FRONT_MS, None);
    }
}

// SetFocus activa la ventana dentro de su hilo aunque Windows le haya negado el frente: manda el frente real.
fn in_front(hwnd: HWND) {
    if unsafe { GetForegroundWindow() } != hwnd {
        return;
    }
    let turn = with_open(|open| (!std::mem::replace(&mut open.front, true)).then_some(open.turn)).flatten();
    if let Some(turn) = turn {
        tell_ahk_with(WM_MENU_SHOWN, 1, turn as isize);
        crate::accessibility::focus(hwnd, true);
    }
}

unsafe fn never_in_front(hwnd: HWND) {
    let _ = KillTimer(hwnd, T_FRONT);
    in_front(hwnd);
    // sin el foco las teclas irían a otra ventana: se retira y AHK abre la paleta de respaldo
    if with_open(|open| open.front) == Some(false) {
        crate::dock_menu::log("menu: Windows denied the foreground");
        with(|m| m.open = None);
        hide();
    }
}

// El portapapeles no pasa por la tubería ni por AHK: su fila es solo la acción de pegar.
fn title(o: &mut Opening) {
    match o.mode.as_str() {
        "emoji" => o.root.text = "Emoji".into(),
        CLIPS => {
            o.root = Entry { text: t(K::ClipHistory).into(), late: CLIPS.into(), ..Default::default() };
            let turn = o.turn;
            crate::clipboard_history::list(move |rows| {
                FILLS.lock().unwrap().push((turn, CLIPS.into(), rows));
                wake(WM_CLIPS);
            });
        }
        _ => {}
    }
}

unsafe fn place(mut o: Opening, r: RECT, scale: f32) -> Option<HWND> {
    title(&mut o);
    let foreground = GetForegroundWindow();
    let apps = crate::start::apps();
    let mut menu = Launcher::new(o.root, o.path, MAX_ROWS);
    menu.fill(APPS, app_entries(&apps));
    menu.uses = USES.lock().unwrap().clone();
    let h = height(menu.rows.len().min(MAX_ROWS), scale);
    let top = r.top + ((r.bottom - r.top - h) / 2).max(px(MIN_TOP_DIP, scale));
    let room = (r.bottom - px(PAD_DIP, scale) - top - height(1, scale)) / px(space(ROW_DIP), scale) + 1;
    menu.visible = MAX_ROWS.min(room.max(1) as usize);
    menu.scroll_to_sel();
    let mut at = POINT::default();
    let _ = GetCursorPos(&mut at);
    let (hwnd, veil) = with(|m| {
        // otro menú de Winarchy ya abierto se reemplaza sin perder la ventana a la que hay que volver
        let previous = m.open.take().map_or(foreground, |open| open.previous);
        m.mon = (r.left, r.top, r.right, r.bottom);
        m.scale = scale;
        m.top = top;
        m.mouse = (at.x, at.y);
        m.pressed = None;
        m.surrogate = None;
        m.held = o.held;
        m.wheel = 0;
        m.last = None;
        m.open = Some(Open { turn: o.turn, mode: o.mode, menu, apps, previous, front: false, asked: None, pic: Default::default() });
        m.wide = if is_wide(m) { 1.0 } else { 0.0 };
        (m.hwnd, m.veil)
    })?;
    let _ = KillTimer(hwnd, T_ANIM);
    let _ = SetWindowPos(veil, HWND_TOPMOST, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    ask_picture();
    paint();
    Some(hwnd)
}

pub fn fill() {
    let fills = std::mem::take(&mut *FILLS.lock().unwrap());
    let changed = with_open(|open| {
        fills.into_iter().fold(false, |changed, (turn, id, kids)| (turn == open.turn && open.menu.fill(&id, kids)) || changed)
    });
    if changed == Some(true) {
        settle();
    }
}

pub fn key_released() {
    with(|m| m.held = 0);
}

unsafe fn hide() {
    let Some((hwnd, veil)) = with(|m| (m.hwnd, m.veil)) else { return };
    let _ = KillTimer(hwnd, T_ANIM);
    let _ = KillTimer(hwnd, T_PIC);
    let _ = KillTimer(hwnd, T_FRONT);
    let _ = ShowWindow(veil, SW_HIDE);
    let _ = ShowWindow(hwnd, SW_HIDE);
    crate::surface::release(hwnd);
    // las filas, que pueden ser lo copiado, seguirían a la vista de un lector de pantalla
    crate::accessibility::publish(hwnd, "Winarchy", (0, 0), Vec::new(), None);
}

// Deja de verse ya; con una tecla apretada conserva el foco hasta que se suelte.
fn dismiss(chosen: Option<(Act, u16)>) {
    let (act, key) = chosen.unwrap_or((Act::None, 0));
    let elevate = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 && GetKeyState(VK_SHIFT.0 as i32) < 0 };
    let Some((hwnd, veil)) = with(|m| {
        let open = m.open.take()?;
        crate::file_search::forget();
        m.leaving = Some(Leaving { open, act, key, elevate });
        Some((m.hwnd, m.veil))
    })
    .flatten() else {
        return;
    };
    unsafe {
        if key != 0 && GetForegroundWindow() == hwnd {
            let _ = KillTimer(hwnd, T_ANIM);
            let _ = ShowWindow(veil, SW_HIDE);
            let clear = BLENDFUNCTION { SourceConstantAlpha: 0, AlphaFormat: 1, ..Default::default() };
            let _ = UpdateLayeredWindow(hwnd, None, None, None, None, None, COLORREF(0), Some(&clear), ULW_ALPHA);
            return;
        }
    }
    finish();
}

fn finish() {
    let Some((hwnd, leaving)) = with(|m| m.leaving.take().map(|l| (m.hwnd, l))).flatten() else { return };
    let Leaving { open, act, elevate, .. } = leaving;
    if !open.pic.0.is_empty() {
        images::want(Default::default(), picture_ready);
    }
    unsafe {
        let focused = GetForegroundWindow() == hwnd;
        if let Act::Open(target) = &act {
            // antes de ocultarse: solo quien tiene el foco puede dárselo a la app nueva
            if elevate && crate::dock_menu::elevatable(target) {
                crate::dock_menu::launch_elevated(target, "");
            } else {
                open_or_say(target, "");
            }
            remember(target);
        } else if let Act::Do(Verb::Elevate, target) = &act {
            crate::dock_menu::launch_elevated(target, "");
            remember(target);
        } else if let Act::Do(Verb::Reveal, target) = &act {
            reveal(target);
        } else if let Act::Do(Verb::Extract, target) = &act {
            if let Some(files) = files_app() {
                open_or_say(&files, &format!("--extract-here \"{target}\""));
            }
        } else {
            if let Act::Do(Verb::Copy, target) = &act {
                crate::clipboard::set(hwnd, target);
            }
            if focused && IsWindowVisible(open.previous).as_bool() {
                let _ = SetForegroundWindow(open.previous);
            }
        }
        hide();
    }
    if let Act::Do(Verb::Paste, id) = &act {
        let turn = open.turn;
        crate::clipboard_history::restore(id.clone(), move |done| match done {
            true => tell_ahk_with(WM_MENU_RUN, 0, turn as isize),
            false => crate::notify(t(K::ClipGone)),
        });
    }
    if let Act::Run { index, confirmed } = act {
        tell_ahk_with(WM_MENU_RUN, index as usize * 2 + confirmed as usize, open.turn as isize);
    }
}

fn open_or_say(target: &str, args: &str) {
    crate::dock_menu::launch_or(target, args, Box::new(|| crate::notify(t(K::LaunchFailed))));
}

fn files_app() -> Option<String> {
    files_under(std::path::Path::new(&std::env::var_os("LOCALAPPDATA")?), &crate::HOST.get()?.root)
}

// El mismo orden que `OpenFiles` de AHK.
fn files_under(local: &std::path::Path, root: &std::path::Path) -> Option<String> {
    [local.join(r"Programs\winarchy-files\winarchy-files.exe"), root.join(r"state\bin\winarchy-files.exe"), root.join(r"files\target\release\winarchy-files.exe")]
        .into_iter()
        .find(|files| files.is_file())
        .map(|files| files.to_string_lossy().into_owned())
}

fn is_archive(path: &str) -> bool {
    let path = path.to_lowercase();
    [".zip", ".7z", ".rar", ".tar", ".gz", ".tgz", ".xz", ".txz", ".zst", ".tzst", ".bz2", ".tbz2", ".001"].iter().any(|x| path.ends_with(x))
}

pub(crate) fn reveal(target: &str) {
    open_or_say(&files_app().unwrap_or_else(|| "explorer.exe".into()), &format!("/select,\"{target}\""));
}

// Una app de la Tienda no tiene ruta ni se eleva.
fn has_more(e: &Entry) -> bool {
    e.verb.is_none() && !e.open.is_empty() && (e.file || !e.open.contains('!'))
}

fn more(e: &Entry) -> Vec<Entry> {
    if !has_more(e) {
        return Vec::new();
    }
    let action = |k: K, ic: u32, verb: Verb| Entry { text: t(k).into(), ic, open: e.open.clone(), verb: Some(verb), ..Default::default() };
    let mut kids = Vec::new();
    if e.file {
        if e.icon != "kind:folder" && is_archive(&e.open) && files_app().is_some() {
            kids.push(action(K::MenuExtract, 0xE896, Verb::Extract));
        }
        kids.extend([action(K::MenuReveal, 0xE8DA, Verb::Reveal), action(K::MenuCopyPath, 0xE8C8, Verb::Copy)]);
    }
    let program = !e.file || [".exe", ".bat", ".cmd", ".msi", ".msc", ".lnk"].iter().any(|x| e.open.to_lowercase().ends_with(x));
    if program && crate::dock_menu::elevatable(&e.open) {
        kids.push(action(K::MenuElevate, 0xE7EF, Verb::Elevate));
    }
    kids
}

fn is_wide(m: &Menu) -> bool {
    m.open.as_ref().is_some_and(|open| {
        let l = &open.menu;
        l.searching() || l.pictured() || !l.at_root() && l.rows.iter().map(|r| l.entry(r)).any(|e| e.text.chars().count() + e.hint.chars().count() + 2 * usize::from(!e.hint.is_empty()) > NARROW_CHARS)
    })
}

// Pinta el estado nuevo y anima solo el ancho.
fn settle() {
    with_open(ask_files);
    ask_picture();
    let Some((hwnd, moving)) = with(|m| {
        let target = if is_wide(m) { 1.0 } else { 0.0 };
        if m.wide != target && !crate::dock::motion_enabled(&m.theme) {
            m.wide = target;
        }
        let moving = m.wide != target && m.last.is_none();
        if moving {
            m.last = Some(std::time::Instant::now());
        }
        (m.hwnd, moving)
    }) else {
        return;
    };
    if moving {
        unsafe { SetTimer(hwnd, T_ANIM, ANIM_MS, None) };
    }
    paint();
}

fn animate() {
    let done = with(|m| {
        let target = if is_wide(m) { 1.0 } else { 0.0 };
        let dt = m.last.replace(std::time::Instant::now()).map_or(ANIM_MS as f32, |l| l.elapsed().as_secs_f32() * 1000.0).min(64.0);
        m.wide = approach(m.wide, target, dt, crate::tune::OPEN_MS);
        if m.wide == target {
            m.last = None;
        }
        (m.wide == target).then_some(m.hwnd)
    })
    .flatten();
    if let Some(hwnd) = done {
        unsafe {
            let _ = KillTimer(hwnd, T_ANIM);
        }
    }
    paint();
}

struct Geo {
    size: (i32, i32),
    head: R,
    rows: Vec<R>,
    pic: Option<R>,
    foot: R,
}

fn geometry(l: &Launcher, wide: f32, scale: f32) -> Geo {
    let (rows, pictured) = (shown(l).len(), l.pictured());
    let tall = rows.max(if pictured { PIC_ROWS } else { 1 });
    let w = px(NARROW_DIP, scale) + ((px(WIDE_DIP, scale) - px(NARROW_DIP, scale)) as f32 * ease(wide)).round() as i32;
    let (pad, row) = (px(PAD_DIP, scale), px(space(ROW_DIP), scale));
    let h = height(tall, scale);
    let head = R { x: pad, y: pad, w: w - 2 * pad, h: px(space(HEAD_DIP), scale) };
    let first = head.y + head.h;
    let foot_y = first + row * tall as i32;
    let (pic_w, pic_h) = picture_size(scale);
    let list = px(WIDE_DIP, scale) - 2 * pad - if pictured { pic_w + px(12, scale) } else { 0 };
    let list = list.min(w - 2 * pad);
    Geo {
        size: (w, h),
        rows: (0..rows as i32).map(|i| R { x: pad, y: first + i * row, w: list, h: row }).collect(),
        // recién con el ancho completo: a mitad de la animación no entra
        pic: (pictured && wide >= 1.0).then(|| R { x: w - pad - pic_w, y: first + px(4, scale), w: pic_w, h: pic_h }),
        foot: R { x: pad, y: foot_y, w: w - 2 * pad, h: h - pad - foot_y },
        head,
    }
}

fn shown(l: &Launcher) -> std::ops::Range<usize> {
    l.top..l.rows.len().min(l.top + l.visible)
}

fn footer(l: &Launcher) -> String {
    // con lo elegido fuera de la vista, Enter solo lo muestra
    let seen = shown(l).contains(&l.sel);
    if l.armed && seen {
        return t(K::MenuKeysArmed).to_owned();
    }
    let keys = t(if l.searching() {
        K::MenuKeysSearch
    } else if l.at_root() {
        K::MenuKeysRoot
    } else {
        K::MenuKeysInside
    });
    let chosen = l.selected().filter(|_| seen).map(|r| l.entry(r));
    let open = chosen.map(|e| t(if e.verb == Some(Verb::Paste) || !e.emoji.is_empty() && !e.is_menu() { K::MenuKeysInsert } else { K::MenuKeysOpen }));
    let more = chosen.filter(|e| has_more(e)).map(|_| t(K::MenuMore));
    open.into_iter().chain([keys]).chain(more).collect::<Vec<_>>().join("   ")
}

fn paint() {
    let Some((hwnd, nodes, size, focus)) = with(|m| unsafe { draw(m) }).flatten() else { return };
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOWNA);
        }
    }
    crate::accessibility::publish(hwnd, "Winarchy", size, nodes, focus.as_deref());
}

type Drawn = (HWND, Vec<(String, accesskit::Node)>, (i32, i32), Option<String>);

unsafe fn draw(m: &Menu) -> Option<Drawn> {
    let l = &m.open.as_ref()?.menu;
    let (theme, scale) = (&m.theme, m.scale);
    let g = geometry(l, m.wide, scale);
    let (w, h) = g.size;
    let (bg, fg, muted, accent) = (rgb(&theme.background), rgb(&theme.foreground), rgb(&theme.muted), rgb(&theme.accent));
    let urgent = theme.urgent.as_deref().map(rgb).unwrap_or(accent);
    let accent_text = readable(accent, &[bg], 4.5);
    let family = &theme.font_family;
    let font = theme.font_size.max(12);
    let small = (font - 1).max(11);
    let mut kept = crate::surface::growing_frame(m.hwnd, (w, h))?;
    let (dc, stride) = (kept.dc, kept.size.0);
    let buf = kept.pixels();
    let radius = px(RADIUS_DIP, scale);
    let line = px(1, scale).max(1);
    let (left, reach) = ((m.mon.0 + m.mon.2 - w) / 2, h.max(px(720, scale)));
    let skin = crate::skin::Skin::of(theme, m.hwnd, R { x: left, y: m.top, w, h: reach }, scale, crate::skin::Backdrop::Popup);
    if skin.ring() {
        fill_round_a(buf, stride, h, R { x: 0, y: 0, w, h }, radius, bg, 1.0);
        fill_round_a(buf, stride, h, R { x: 0, y: 0, w, h }, radius, fg, 0.16);
        fill_round_a(buf, stride, h, R { x: line, y: line, w: w - 2 * line, h: h - 2 * line }, radius - line, bg, 1.0);
    } else {
        fill_round_a(buf, stride, h, R { x: 0, y: 0, w, h }, radius, bg, skin.alpha(1.0));
    }
    skin.finish(buf, stride, (w, h), radius, scale);

    let inset = px(14, scale);
    let mut head = R { x: g.head.x + inset, w: g.head.w - 2 * inset, ..g.head };
    let crumb = l.crumb();
    if !crumb.is_empty() {
        let whole = format!("{crumb} › ");
        // un camino largo muestra solo dónde está; el resto se ve volviendo
        let crumb = if text_width(&whole, family, scale, font + 2, BOLD) <= head.w / 2 { whole } else { format!("{} › ", crumb.rsplit(" › ").next().unwrap_or_default()) };
        let took = text_width(&crumb, family, scale, font + 2, BOLD).min(head.w * 2 / 3);
        ink(buf, (stride, h), BOLD, R { w: took, ..head }, &crumb, family, scale, accent_text, font + 2, DT_LEFT);
        head.x += took;
        head.w -= took;
    }
    let query = &l.search.text;
    if query.is_empty() {
        let hint = t(if crumb.is_empty() { K::MenuSearch } else { K::MenuSearchHere });
        ink(buf, (stride, h), REGULAR, head, hint, family, scale, muted, font + 2, DT_LEFT);
        fill_round_a(buf, stride, h, R { x: head.x - px(3, scale), y: head.y + head.h / 2 - px(10, scale), w: px(2, scale).max(1), h: px(20, scale) }, 0, accent, 1.0);
    } else {
        // con un texto más largo que la caja se ve el final, que es lo que se está escribiendo
        let starts: Vec<usize> = query.char_indices().map(|(i, _)| i).chain([query.len()]).collect();
        let text = &query[starts[starts.partition_point(|&i| text_width(&query[i..], family, scale, font + 2, REGULAR) > head.w - px(4, scale))]..];
        let took = text_width(text, family, scale, font + 2, REGULAR);
        if l.search.selected {
            fill_round_a(buf, stride, h, R { x: head.x - px(2, scale), y: head.y + head.h / 2 - px(12, scale), w: took + px(4, scale), h: px(24, scale) }, px(3, scale), accent, highlight(accent, bg, fg));
        }
        ink(buf, (stride, h), REGULAR, R { w: took + px(4, scale), ..head }, text, family, scale, fg, font + 2, DT_LEFT);
        fill_round_a(buf, stride, h, R { x: head.x + took + px(1, scale), y: head.y + head.h / 2 - px(10, scale), w: px(2, scale).max(1), h: px(20, scale) }, 0, accent, 1.0);
    }

    let bounds = |r: &R| accesskit::Rect::new(r.x as f64, r.y as f64, (r.x + r.w) as f64, (r.y + r.h) as f64);
    let mut search = accesskit::Node::new(accesskit::Role::SearchInput);
    let place = t(if crumb.is_empty() { K::MenuSearch } else { K::MenuSearchHere });
    search.set_label(if crumb.is_empty() { place.to_owned() } else { format!("{crumb}, {place}") });
    search.set_value(query.as_str());
    search.set_bounds(bounds(&g.head));
    let mut nodes = vec![("search".to_owned(), search)];
    let mut focus = None;
    for (r, i) in g.rows.iter().zip(shown(l)) {
        let row = &l.rows[i];
        let e = l.entry(row);
        let chosen = i == l.sel && !e.header;
        let armed = chosen && l.armed;
        if chosen {
            let tint = if armed { urgent } else { accent };
            fill_round_a(buf, stride, h, *r, px(8, scale), tint, highlight(tint, bg, fg));
        }
        let mid = |side: i32| r.y + (r.h - side) / 2;
        let icon = px(ICON_DIP, scale);
        let mut x = r.x + px(12, scale);
        if !e.header {
            let pixels = (!e.open.is_empty() && e.verb.is_none()).then(|| crate::start::icon_pixels(if e.icon.is_empty() { &e.open } else { &e.icon }, icon)).flatten();
            match pixels {
                Some(p) => crate::start::blit(buf, (stride, h), x, mid(icon), icon, &p),
                None if !e.emoji.is_empty() => {
                    let spare = px(4, scale);
                    ink(buf, (stride, h), REGULAR, R { x: x - spare, w: icon + 2 * spare, ..*r }, &e.emoji, family, scale, fg, 15, DT_CENTER);
                }
                None => {
                    let glyph = char::from_u32(e.ic).filter(|c| *c != '\0').unwrap_or('\u{E700}');
                    let glyph = if e.ic == 0 && !e.open.is_empty() { "\u{E74C}".to_string() } else { glyph.to_string() };
                    if e.ic != 0 || !e.open.is_empty() {
                        ink(buf, (stride, h), REGULAR, R { x, w: icon, ..*r }, &glyph, ICONS_FONT, scale, fg, 16, DT_CENTER);
                    }
                }
            }
            x += icon + px(12, scale);
        }
        let mut right = r.x + r.w - px(12, scale);
        if e.is_menu() {
            ink(buf, (stride, h), REGULAR, R { x: right - px(12, scale), w: px(12, scale), ..*r }, CHEVRON, ICONS_FONT, scale, if chosen { fg } else { muted }, 10, DT_CENTER);
            right -= px(22, scale);
        } else if e.current {
            ink(buf, (stride, h), REGULAR, R { x: right - px(14, scale), w: px(14, scale), ..*r }, CHECK, ICONS_FONT, scale, if chosen { fg } else { accent_text }, 13, DT_CENTER);
            right -= px(24, scale);
        }
        let name_w = text_width(&e.text, family, scale, font, REGULAR) + 2;
        let trail = (l.searching() && !e.header).then(|| l.trail(row)).filter(|s| !s.is_empty());
        let hint = if armed { t(K::MenuConfirm) } else { trail.as_deref().unwrap_or(&e.hint) };
        if !hint.is_empty() {
            let wanted = text_width(hint, family, scale, small, REGULAR) + 2;
            // el nombre manda: la pista se queda con lo que sobra, y con un tercio si el nombre es larguísimo
            let hint_w = wanted.min((right - x - name_w - px(12, scale)).max((right - x) / 3));
            ink(buf, (stride, h), REGULAR, R { x: right - hint_w, w: hint_w, ..*r }, hint, family, scale, if chosen { fg } else { muted }, small, DT_RIGHT);
            right -= hint_w + px(12, scale);
        }
        let color = if e.header { muted } else { fg };
        draw_marked(buf, (stride, h), R { x, w: right - x, ..*r }, &e.text, &row.marks, family, scale, (color, accent_text), font, chosen);

        let key = row.path.iter().map(usize::to_string).collect::<Vec<_>>().join(".");
        let mut node = accesskit::Node::new(if e.header { accesskit::Role::Label } else { accesskit::Role::MenuItem });
        let state = if e.current { t(K::MenuCurrent) } else { "" };
        let name = [e.text.as_str(), hint, state].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
        // un Label toma su nombre del valor
        if e.header { node.set_value(name) } else { node.set_label(name) }
        node.set_bounds(bounds(r));
        node.set_position_in_set(i + 1);
        node.set_size_of_set(l.rows.len());
        if !e.header {
            node.add_action(accesskit::Action::Click);
        }
        if e.is_menu() {
            node.set_has_popup(accesskit::HasPopup::Menu);
        }
        if chosen {
            focus = Some(key.clone());
        }
        nodes.push((key, node));
    }
    if l.rows.is_empty() {
        let text = t(if l.asks_to_type() {
            K::MenuTypeFiles
        } else if l.waiting() { K::MenuWaiting } else if l.searching() { K::MenuNothing } else { K::MenuEmpty });
        ink(buf, (stride, h), REGULAR, R { x: g.head.x + inset, y: g.head.y + g.head.h, w: g.head.w - 2 * inset, h: px(space(ROW_DIP), scale) }, text, family, scale, muted, font, DT_LEFT);
        let mut node = accesskit::Node::new(accesskit::Role::Label);
        node.set_value(text);
        nodes.push(("empty".into(), node));
    }
    if let Some(r) = g.pic {
        let radius = px(8, scale);
        fill_round_a(buf, stride, h, R { x: r.x - line, y: r.y - line, w: r.w + 2 * line, h: r.h + 2 * line }, radius + line, fg, 0.16);
        fill_round_a(buf, stride, h, r, radius, bg, 1.0);
        fill_round_a(buf, stride, h, r, radius, fg, 0.06);
        let (pic, tries) = &m.open.as_ref()?.pic;
        match images::cached(&Source::File(pic.clone()), r.w, r.h) {
            Some(pixels) => picture(buf, (stride, h), r, radius, &pixels),
            None if pic.is_empty() => {}
            None => ink(buf, (stride, h), REGULAR, r, t(if *tries <= PIC_TRIES { K::MenuPicture } else { K::MenuNoPicture }), family, scale, muted, small, DT_CENTER),
        }
    }
    if l.rows.len() > l.visible {
        let track = g.rows.len() as i32 * px(space(ROW_DIP), scale);
        let bar = (track * l.visible as i32 / l.rows.len() as i32).max(px(24, scale));
        let y = g.head.y + g.head.h + (track - bar) * l.top as i32 / (l.rows.len() - l.visible) as i32;
        fill_round_a(buf, stride, h, R { x: g.rows[0].x + g.rows[0].w + px(3, scale), y, w: px(3, scale), h: bar }, px(2, scale), fg, 0.30);
    }

    fill_round_a(buf, stride, h, R { y: g.foot.y + px(6, scale), h: line, ..g.foot }, 0, fg, 0.12);
    let foot = R { x: g.foot.x + px(12, scale), y: g.foot.y + px(9, scale), w: g.foot.w - px(24, scale), h: g.foot.h - px(9, scale) };
    ink(buf, (stride, h), REGULAR, foot, &footer(l), family, scale, muted, small, DT_LEFT);
    if l.searching() || l.rows.len() > l.visible {
        ink(buf, (stride, h), REGULAR, foot, &l.count().to_string(), family, scale, muted, small, DT_RIGHT);
    }

    let target = POINT { x: (m.mon.0 + m.mon.2 - w) / 2, y: m.top };
    let blend = BLENDFUNCTION { SourceConstantAlpha: 255, AlphaFormat: 1, ..Default::default() };
    let _ = UpdateLayeredWindow(m.hwnd, None, Some(&target), Some(&SIZE { cx: w, cy: h }), dc, Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA);
    Some((m.hwnd, nodes, (w, h), focus))
}

fn picture(buf: &mut [u32], (stride, h): (i32, i32), r: R, radius: i32, pixels: &[u32]) {
    let rad = radius as f32;
    for (k, p) in pixels.iter().enumerate() {
        let (x, y) = (k as i32 % r.w, k as i32 / r.w);
        if r.x + x >= stride || r.y + y >= h {
            continue;
        }
        let away = |v: i32, side: i32| (rad - v as f32 - 0.5).max(v as f32 + 0.5 - (side as f32 - rad)).max(0.0);
        let cover = (rad + 0.5 - away(x, r.w).hypot(away(y, r.h))).clamp(0.0, 1.0);
        let scaled = |shift: u32| ((((p >> shift) & 255) as f32 * cover) as u32) << shift;
        crate::dock::blend(&mut buf[((r.y + y) * stride + r.x + x) as usize], scaled(24) | scaled(16) | scaled(8) | scaled(0));
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn ink(buf: &mut [u32], (stride, h): (i32, i32), weight: i32, cell: R, text: &str, family: &str, scale: f32, color: (u8, u8, u8), size: i32, align: DRAW_TEXT_FORMAT) {
    crate::dock::raster(buf, stride, h, cell, text, family, scale, color, size, weight, align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS)
}

// Las letras que coinciden van en acento; sobre la fila elegida, subrayadas, porque el fondo ya es acento.
unsafe fn draw_marked(buf: &mut [u32], (stride, h): (i32, i32), cell: R, text: &str, marks: &[usize], family: &str, scale: f32, (color, accent): ((u8, u8, u8), (u8, u8, u8)), font: i32, chosen: bool) {
    if marks.is_empty() || text_width(text, family, scale, font, REGULAR) > cell.w {
        ink(buf, (stride, h), REGULAR, cell, text, family, scale, color, font, DT_LEFT);
        return;
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut x, mut at) = (cell.x, 0);
    while at < chars.len() {
        let marked = marks.contains(&at);
        let end = (at..chars.len()).find(|i| marks.contains(i) != marked).unwrap_or(chars.len());
        let part: String = chars[at..end].iter().collect();
        let w = text_width(&part, family, scale, font, REGULAR);
        ink(buf, (stride, h), if marked { BOLD } else { REGULAR }, R { x, w: w + px(2, scale), ..cell }, &part, family, scale, if marked && !chosen { accent } else { color }, font, DT_LEFT);
        if marked && chosen {
            fill_round_a(buf, stride, h, R { x, y: cell.y + cell.h / 2 + px(9, scale), w, h: px(1, scale).max(1) }, 0, color, 0.9);
        }
        x += w;
        at = end;
    }
}

fn row_at(x: i32, y: i32) -> Option<usize> {
    with(|m| {
        let l = &m.open.as_ref()?.menu;
        let g = geometry(l, m.wide, m.scale);
        let at = g.rows.iter().position(|r| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h)?;
        Some(l.top + at).filter(|i| !l.entry(&l.rows[*i]).header)
    })
    .flatten()
}

fn pressable(row: usize) -> Option<(usize, String, String, Option<u32>)> {
    with_open(|open| {
        let e = open.menu.entry(open.menu.rows.get(row)?);
        Some((row, e.text.clone(), e.open.clone(), e.run))
    })
    .flatten()
}

fn change(f: impl FnOnce(&mut Launcher) -> bool) {
    if with_open(|open| f(&mut open.menu)) == Some(true) {
        settle();
    }
}

fn choose(key: u16) {
    let armed = || with_open(|open| open.menu.armed) == Some(true);
    let again = std::time::Duration::from_millis(unsafe { GetDoubleClickTime() } as u64);
    if armed() && with(|m| m.armed_at.is_some_and(|at| at.elapsed() < again)) == Some(true) {
        return;
    }
    let act = with_open(|open| open.menu.enter());
    if armed() {
        with(|m| m.armed_at = Some(std::time::Instant::now()));
    }
    match act {
        None | Some(Act::None) => {}
        Some(Act::Changed) => settle(),
        Some(act) => dismiss(Some((act, key))),
    }
}

fn edit(edit: Edit) {
    change(|l| l.edit(edit));
}

fn key_down(h: HWND, key: VIRTUAL_KEY, repeated: bool) {
    if with(|m| m.held == key.0) == Some(true) {
        return;
    }
    let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
    let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
    let empty = with_open(|open| open.menu.search.text.is_empty()).unwrap_or(true);
    let page = with_open(|open| open.menu.visible as isize).unwrap_or(1);
    let step = |by: isize| {
        change(|l| {
            l.edit(Edit::Deselect);
            l.step(by);
            true
        })
    };
    match key {
        VK_RETURN if ctrl && !shift => {
            if !repeated {
                change(|l| l.selected().map(|r| more(l.entry(r))).is_some_and(|kids| l.open_actions(kids)));
            }
        }
        VK_RETURN if !repeated => choose(key.0),
        VK_ESCAPE if !repeated => {
            if with_open(|open| open.menu.escape()) == Some(true) {
                settle();
            } else {
                dismiss(Some((Act::None, key.0)));
            }
        }
        VK_UP => step(-1),
        VK_DOWN => step(1),
        VK_TAB => step(if shift { -1 } else { 1 }),
        VK_PRIOR => step(-page.max(2)),
        VK_NEXT => step(page.max(2)),
        VK_HOME => step(-isize::MAX / 2),
        VK_END => step(isize::MAX / 2),
        VK_RIGHT if !repeated => change(Launcher::enter_menu),
        VK_LEFT if empty && !repeated => change(Launcher::leave),
        VK_BACK if empty && !repeated => change(Launcher::leave),
        VK_BACK if !empty => edit(if ctrl { Edit::BackWord } else { Edit::Backspace }),
        VK_DELETE if with_open(|open| open.menu.search.selected) == Some(true) => edit(Edit::Clear),
        VK_INSERT if shift => paste(h),
        _ => {}
    }
}

fn paste(h: HWND) {
    if let Some(text) = unsafe { crate::clipboard::get(h) } {
        edit(Edit::Insert(&text));
    }
}

fn typed(h: HWND, code: u16) {
    // las teclas que abren (Espacio, Esc, letras) dan el carácter de su propio código, en mayúscula o minúscula
    // con Ctrl, Windows manda la posición de la letra en el alfabeto: el atajo del portapapeles pegaría en el buscador
    let of_ctrl = |held: u16| (0x41..=0x5A).contains(&held) && held & 0x1F == code;
    if with(|m| m.held != 0 && (m.held == code || of_ctrl(m.held) || u8::try_from(code).is_ok_and(|c| c.to_ascii_uppercase() as u16 == m.held))) == Some(true) {
        return;
    }
    let query = || with_open(|open| open.menu.search.text.clone()).unwrap_or_default();
    let copy = || unsafe { crate::clipboard::set(h, &query()) };
    match code {
        0x01 => edit(Edit::SelectAll),
        0x03 if !query().is_empty() => copy(),
        0x18 if !query().is_empty() => {
            copy();
            edit(Edit::Clear);
        }
        0x16 => paste(h),
        0x1A => edit(Edit::Undo),
        0xD800..=0xDBFF => {
            with(|m| m.surrogate = Some(code));
        }
        code => {
            let high = with(|m| m.surrogate.take()).flatten();
            let units: Vec<u16> = high.into_iter().chain([code]).collect();
            let Ok(text) = String::from_utf16(&units) else { return };
            // un espacio al principio no busca nada
            let blank = text == " " && query().is_empty();
            if !blank && !text.chars().any(char::is_control) {
                edit(Edit::Insert(&text));
            }
        }
    }
}

fn client(lp: LPARAM) -> (i32, i32) {
    ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32)
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_GETOBJECT => {
            if let Some(r) = crate::accessibility::get_object(h, wp, lp) {
                return r;
            }
        }
        WM_NCDESTROY => crate::accessibility::destroy(h),
        WM_ACTIVATE if wp.0 & 0xFFFF == WA_INACTIVE as usize => {
            crate::accessibility::focus(h, false);
            dismiss(None);
            finish();
            return LRESULT(0);
        }
        WM_ACTIVATE => in_front(h),
        // Alt sola entraría al modo de menú de Windows, que se queda con el teclado
        WM_SYSCOMMAND if wp.0 & 0xFFF0 == SC_KEYMENU as usize => return LRESULT(0),
        WM_CLOSE => {
            dismiss(None);
            finish();
            return LRESULT(0);
        }
        WM_DISPLAYCHANGE | WM_ENDSESSION => {
            dismiss(None);
            finish();
        }
        WM_TIMER if wp.0 == T_ANIM => {
            animate();
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == T_FRONT => {
            never_in_front(h);
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == T_PIC => {
            retry_picture(h);
            return LRESULT(0);
        }
        WM_PICTURE => {
            images::seen();
            paint();
            return LRESULT(0);
        }
        WM_APPS => {
            let apps = with_open(|open| {
                let apps = crate::start::apps();
                if apps != open.apps {
                    open.menu.fill(APPS, app_entries(&apps));
                    open.apps = apps;
                }
            });
            if apps.is_some() {
                settle();
            }
            return LRESULT(0);
        }
        WM_CLIPS => {
            fill();
            return LRESULT(0);
        }
        WM_FILES => {
            files_arrived();
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            key_down(h, VIRTUAL_KEY(wp.0 as u16), lp.0 & (1 << 30) != 0);
            return LRESULT(0);
        }
        WM_KEYUP => {
            if with(|m| m.leaving.as_ref().is_some_and(|l| l.key == wp.0 as u16)) == Some(true) {
                finish();
            }
            return LRESULT(0);
        }
        WM_CHAR => {
            typed(h, wp.0 as u16);
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let (x, y) = client(lp);
            let mut at = POINT { x, y };
            let _ = ClientToScreen(h, &mut at);
            // repintar o crecer bajo un mouse quieto también manda WM_MOUSEMOVE: eso no cambia la elección
            if with(|s| std::mem::replace(&mut s.mouse, (at.x, at.y))) != Some((at.x, at.y)) {
                if let Some(i) = row_at(x, y) {
                    change(|l| l.select(i));
                }
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            // un panel táctil manda fracciones de muesca: se juntan hasta sumar una fila
            let rows = with(|s| {
                s.wheel += ((wp.0 >> 16) & 0xFFFF) as i16 as i32 * 3;
                let rows = s.wheel / WHEEL_DELTA as i32;
                s.wheel -= rows * WHEEL_DELTA as i32;
                rows
            });
            change(|l| {
                let top = l.top;
                l.wheel(-rows.unwrap_or(0) as isize);
                l.top != top
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let (x, y) = client(lp);
            let row = row_at(x, y);
            let pressed = row.and_then(pressable);
            with(|s| s.pressed = pressed);
            if let Some(i) = row {
                change(|l| l.select(i));
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let (x, y) = client(lp);
            let pressed = with(|s| s.pressed.take()).flatten();
            if pressed.is_some() && pressed == row_at(x, y).and_then(pressable) && with_open(|open| open.menu.sel) == pressed.map(|p| p.0) {
                choose(0);
            }
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            change(Launcher::leave);
            return LRESULT(0);
        }
        crate::accessibility::WM_ACTION => {
            for (key, action) in crate::accessibility::actions(h, wp.0) {
                if action != accesskit::Action::Click {
                    continue;
                }
                let path: Vec<usize> = key.split('.').filter_map(|n| n.parse().ok()).collect();
                let found = with_open(|open| {
                    let l = &mut open.menu;
                    let i = l.rows.iter().position(|r| r.path == path)?;
                    l.select(i);
                    (l.sel == i).then_some(())
                });
                if found.flatten().is_some() {
                    choose(0);
                }
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, m, wp, lp)
}

unsafe extern "system" fn veil_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        // cierra al soltar: si se ocultara al apretar, lo de abajo recibiría el botón suelto
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            SetCapture(h);
            return LRESULT(0);
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            if GetCapture() == h {
                let _ = ReleaseCapture();
                dismiss(None);
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, m, wp, lp)
}

#[cfg(test)]
#[path = "launcher_tests.rs"]
mod tests;
