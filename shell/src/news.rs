// Ventana del panel de noticias: se crea la primera vez que se pide, se cierra al perder el foco y cerrada no trabaja.
use crate::center::{place, point_of};
use crate::center_images::{self, NEWS};
use crate::center_model::{clamp_scroll, step};
use crate::center_view::{next_focus, transition, Look};
use crate::dock::{approach, ease};
use crate::extras::unix_now;
use crate::i18n::{t, K};
use crate::layout::{px, R};
use crate::news_fetch as store;
use crate::news_images as images;
use crate::news_model::{self as model, Source, Topic};
use crate::news_view::{build, controls, photos, render, tab_order, Data, Hit, Motion, Scene, Ui, MAX_WIDTH_DIP, WIDTH_DIP};
use crate::surface::Surface;
use crate::theme::Theme;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::{GetGeoInfoEx, GetUserDefaultGeoName, GEO_FRIENDLYNAME};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const SLIDE_DIP: i32 = 16;
const ANIM_MS: u32 = 16;
const WATCH_MS: u32 = 100;
const GRACE_MS: u128 = 400;
const T_ANIM: usize = 1;
const T_WATCH: usize = 2;
const WM_SYNC: u32 = WM_APP + 44;
const WM_MOUSELEAVE: u32 = 0x02A3;
const PAGE: i32 = 5;
const EDGE_DIP: i32 = 8;
const STEP_DIP: i32 = 16;
const KEY_STEP_DIP: i32 = 100;
const WIDTHS: [i32; 4] = [WIDTH_DIP, 600, 900, MAX_WIDTH_DIP];
const WM_PHOTOS: u32 = WM_APP + 45;

struct Panel {
    hwnd: HWND,
    theme: Theme,
    state: PathBuf,
    sources: Vec<Source>,
    scale: f32,
    rect: R,
    open: bool,
    opened_at: std::time::Instant,
    vis: f32,
    last: Option<std::time::Instant>,
    anim_on: bool,
    pressed: Option<Hit>,
    data: Data,
    ui: Ui,
    motion: Motion,
    scene: Scene,
    heights: HashMap<String, i32>,
    surface: Option<Surface>,
    mon: (i32, i32, i32, i32),
    bottom: bool,
    // ancho elegido, en DIP, y si se está arrastrando el borde
    width: i32,
    resizing: bool,
}

impl Panel {
    fn under_pointer(&self) -> Option<Hit> {
        self.ui.pointer.and_then(|at| self.scene.hit(self.ui.scroll, at))
    }

    // Lo que se apretó, si se suelta sobre lo mismo: una noticia nueva pudo correr la lista en el medio.
    fn released(&mut self, at: (i32, i32)) -> Option<Hit> {
        let hit = self.scene.hit(self.ui.scroll, at);
        self.pressed.take().filter(|was| hit.as_ref() == Some(was))
    }

    fn point(&mut self, hit: Option<Hit>) -> bool {
        if self.ui.hover == hit {
            return false;
        }
        self.motion.left = std::mem::replace(&mut self.ui.hover, hit);
        self.motion.hover = 0.0;
        true
    }

    // Lee lo guardado con el filtro actual; no toca la red.
    fn read(&mut self) {
        let mine = country(&self.theme.news);
        let codes = model::scopes(&self.sources, mine.as_deref());
        if !codes.contains(&self.ui.scope) {
            self.ui.scope = codes.first().cloned().unwrap_or_default();
        }
        let topics = model::topics(&self.sources, &self.ui.scope);
        self.ui.topic = self.ui.topic.filter(|t| topics.contains(t));
        let scoped: Vec<&Source> = self.sources.iter().filter(|s| s.scope == self.ui.scope).collect();
        let (now, ui) = (unix_now(), &self.ui);
        self.data = store::with_store(&self.state, |s| {
            let read: HashSet<String> = s.read.iter().cloned().collect();
            let known = || scoped.iter().filter_map(|src| s.feeds.get(&src.id));
            let entries = model::select(&s.feeds, &self.sources, &ui.scope, ui.topic, ui.unread, &read, now);
            let photos = entries.iter().filter_map(|e| {
                let from = e.item.image.as_deref().filter(|u| !u.is_empty() && !images::failed(u))?;
                let file = images::path(&self.state, from);
                Some((e.item.url.clone(), file.exists().then(|| file.to_string_lossy().into_owned())))
            }).collect();
            Data {
                photos,
                entries,
                scopes: codes.into_iter().map(|code| (code.clone(), scope_name(&code))).collect(),
                topics,
                busy: store::busy(),
                failed: known().filter(|f| f.failures > 0).count(),
                sources: scoped.len(),
                updated: known().map(|f| f.updated).max().unwrap_or(0),
                now,
            }
        });
    }

    // Rearma la lista y anota dónde se veía cada cosa para que se deslice a su lugar.
    fn rebuild(&mut self, reveal: bool) {
        let seen: HashMap<_, _> = self.scene.slots(self.ui.scroll).into_iter().map(|(id, to)| (id.clone(), self.motion.slot(&id, to))).collect();
        let before = std::mem::take(&mut self.scene);
        let selected = self.ui.selected.clone();
        let look = Look { size: (self.rect.w, self.rect.h), theme: &self.theme, scale: self.scale };
        self.scene = build(&mut self.ui, &self.data, &before, &look, &mut self.heights, reveal);
        // en columnas las tarjetas cambian de lugar en los dos ejes: aparecen donde van
        let moved = if self.scene.columns > 1 { None } else { transition(&seen, &self.scene.slots(self.ui.scroll)) };
        let fresh = self.ui.selected.clone().filter(|url| !seen.is_empty() && Some(url) != selected.as_ref());
        if moved.is_some() || fresh.is_some() {
            self.motion.from = moved.unwrap_or_default();
            self.motion.layout = 0.0;
            self.motion.fresh = fresh;
        } else {
            self.motion.from.clear();
        }
        let under = self.under_pointer();
        self.point(under);
    }

    fn draw(&mut self) {
        // sin animaciones no se pinta ningún cuadro intermedio
        if !crate::dock::motion_enabled(&self.theme) {
            self.settle();
        }
        let size = (self.rect.w, self.rect.h);
        if self.surface.as_ref().is_none_or(|s| s.size != size) {
            self.surface = unsafe { Surface::new(size) };
        }
        let Some(surface) = self.surface.as_mut() else { return };
        let wanted = photos(&self.scene, &self.data, self.ui.scroll).into_iter().map(|(_, file, at)| (center_images::Source::File(file), at.w, at.h));
        NEWS.want(wanted.collect(), decoded);
        let skin = unsafe { crate::skin::Skin::of(&self.theme, self.hwnd, self.rect, self.scale, crate::skin::Backdrop::Popup) };
        let theme = Theme { dock_opacity: Some(skin.alpha(crate::dock::style(&self.theme).opacity)), ..self.theme.clone() };
        render(surface.pixels(), &self.scene, &self.data, &self.ui, &self.motion, &Look { size, theme: &theme, scale: self.scale });
        skin.finish(surface.pixels(), size.0, size, crate::layout::px(crate::news_view::RADIUS_DIP, self.scale), self.scale);
    }

    fn settled(&self) -> bool {
        self.vis == if self.open { 1.0 } else { 0.0 } && self.motion.layout >= 1.0 && self.motion.hover >= 1.0
    }

    fn settle(&mut self) {
        self.vis = if self.open { 1.0 } else { 0.0 };
        self.motion = Motion::default();
        self.last = None;
    }
}

thread_local! {
    static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
}

static HWND_ATOMIC: AtomicIsize = AtomicIsize::new(0);
static SYNC: AtomicBool = AtomicBool::new(false);

fn with<R>(f: impl FnOnce(&mut Panel) -> R) -> Option<R> {
    PANEL.with(|c| c.try_borrow_mut().ok().and_then(|mut c| c.as_mut().map(f)))
}

// El país de Windows, o el que diga `news.country`; una región ("001", "419") no es un país.
fn country(settings: &serde_json::Value) -> Option<String> {
    model::country_code(settings["country"].as_str().unwrap_or_default()).or_else(|| {
        let mut buf = [0u16; 16];
        let n = unsafe { GetUserDefaultGeoName(&mut buf) };
        model::country_code(String::from_utf16_lossy(&buf[..(n - 1).clamp(0, 15) as usize]).as_str())
    })
}

fn scope_name(code: &str) -> String {
    // Windows da el nombre en su idioma, que puede no ser el de la shell
    let shipped = match code {
        model::GLOBAL => Some(K::NewsGlobal),
        "AR" => Some(K::NewsArgentina),
        "ES" => Some(K::NewsSpain),
        "GB" => Some(K::NewsUnitedKingdom),
        "US" => Some(K::NewsUnitedStates),
        _ => None,
    };
    if let Some(key) = shipped {
        return t(key).to_string();
    }
    let wide: Vec<u16> = code.encode_utf16().chain([0]).collect();
    let mut buf = [0u16; 80];
    let n = unsafe { GetGeoInfoEx(PCWSTR(wide.as_ptr()), GEO_FRIENDLYNAME, Some(&mut buf)) };
    if n > 1 { String::from_utf16_lossy(&buf[..(n - 1).min(79) as usize]) } else { code.to_string() }
}

fn create(theme: &Theme, state: &Path) -> Option<()> {
    unsafe {
        let inst = GetModuleHandleW(PCWSTR::null()).ok()?;
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), lpszClassName: w!("WinarchyShellNews"), ..Default::default() };
        RegisterClassW(&class);
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED;
        let hwnd = CreateWindowExW(ex, class.lpszClassName, w!("Winarchy news"), WS_POPUP, 0, 0, 1, 1, None, None, inst, None).ok()?;
        crate::accessibility::create(hwnd, t(K::News), accesskit::Role::Dialog);
        HWND_ATOMIC.store(hwnd.0 as isize, Ordering::Relaxed);
        SYNC.store(false, Ordering::Release);
        let panel = Panel { hwnd, theme: theme.clone(), state: state.to_path_buf(), sources: Vec::new(), scale: 1.0, rect: R::default(), open: false, opened_at: std::time::Instant::now(), vis: 0.0, last: None, anim_on: false, pressed: None, data: Data::default(), ui: Ui::default(), motion: Motion::default(), scene: Scene::default(), heights: HashMap::new(), surface: None, mon: (0, 0, 0, 0), bottom: true, width: WIDTH_DIP, resizing: false };
        PANEL.with(|c| *c.borrow_mut() = Some(panel));
        Some(())
    }
}

fn is_open() -> bool {
    with(|p| p.open).unwrap_or(false)
}

// Desde los hilos que bajan las fuentes: hay algo nuevo guardado.
fn arrived() {
    let h = HWND_ATOMIC.load(Ordering::Relaxed);
    // una ráfaga de fotos se relee una sola vez
    if h != 0 && !SYNC.swap(true, Ordering::AcqRel) {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), WM_SYNC, WPARAM(0), LPARAM(0));
        }
    }
}

// Desde el hilo que decodifica: solo hay que volver a pintar.
fn decoded() {
    let h = HWND_ATOMIC.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), WM_PHOTOS, WPARAM(0), LPARAM(0));
        }
    }
}

fn clamp_width(dip: i32) -> i32 {
    dip.clamp(WIDTH_DIP, MAX_WIDTH_DIP)
}

fn width_file(state: &Path) -> PathBuf {
    state.join("news-width")
}

// El borde derecho no se mueve; la lista conserva lo que se estaba leyendo.
fn set_width(width: i32) {
    if with(|p| {
        let rect = place(p.mon, p.bottom, p.theme.dock, p.scale, clamp_width(width));
        let width = (rect.w as f32 / p.scale).round() as i32;
        let changed = rect != p.rect;
        if changed {
            (p.width, p.rect) = (width, rect);
            p.heights.clear();
        }
        changed
    }) == Some(true)
    {
        update(false);
        with(|p| p.motion = Motion::default());
        repaint();
        present();
    }
}

fn resize_to(x: i32) {
    if let Some(width) = with(|p| ((p.rect.x + p.rect.w - x) as f32 / p.scale).round() as i32) {
        // de a pasos: cada ancho vuelve a medir y a decodificar
        set_width((width + STEP_DIP / 2) / STEP_DIP * STEP_DIP);
    }
}

fn save_width() {
    if with(|p| (width_file(&p.state), p.width)).is_some_and(|(file, width)| std::fs::write(file, width.to_string()).is_err()) {
        eprintln!("news: no se guardó el ancho");
    }
}

fn resized() {
    if with(|p| std::mem::take(&mut p.resizing)) == Some(true) {
        save_width();
        with(|p| p.ui.edge = false);
        repaint();
        present();
    }
}

pub fn set_theme(theme: &Theme) {
    if with(|p| {
        p.theme = theme.clone();
        p.sources = model::catalog(&theme.news);
        p.heights.clear();
        p.open
    }) == Some(true)
    {
        refresh(false);
    }
}

// Abre el panel en ese monitor o lo cierra si ya estaba abierto. `bottom`: el dock está abajo.
pub fn toggle(mon: (i32, i32, i32, i32), bottom: bool, scale: f32, theme: &Theme, state: &Path) {
    if is_open() {
        return close();
    }
    if crate::center::covering() {
        crate::center::close();
    }
    if HWND_ATOMIC.load(Ordering::Relaxed) == 0 && create(theme, state).is_none() {
        return;
    }
    let Some(h) = with(|p| {
        p.theme = theme.clone();
        p.sources = model::catalog(&theme.news);
        p.scale = scale;
        (p.mon, p.bottom, p.resizing) = (mon, bottom, false);
        p.width = clamp_width(std::fs::read_to_string(width_file(state)).ok().and_then(|w| w.trim().parse().ok()).unwrap_or(WIDTH_DIP));
        p.rect = place(mon, bottom, theme.dock, scale, p.width);
        // lo que entra en este monitor, para que ensanchar y angostar partan de lo que se ve
        p.width = (p.rect.w as f32 / scale).round() as i32;
        p.open = true;
        p.opened_at = std::time::Instant::now();
        // el alcance y el tema siguen siendo los de la última vez
        p.ui = Ui { scope: std::mem::take(&mut p.ui.scope), topic: p.ui.topic, ..Ui::default() };
        p.motion = Motion::default();
        p.scene = Scene::default();
        p.pressed = None;
        p.heights.clear();
        p.hwnd
    }) else {
        return;
    };
    NEWS.retry_failed();
    images::forget_failures();
    refresh(false);
    fetch(false);
    unsafe {
        SetTimer(h, T_WATCH, WATCH_MS, None);
        animate(h);
        let _ = ShowWindow(h, SW_SHOWNA);
        crate::komorebi::take_front(h);
        let _ = SetFocus(h);
    }
}

pub fn close() {
    if let Some(h) = with(|p| std::mem::take(&mut p.open).then_some(p.hwnd)).flatten() {
        unsafe {
            let _ = KillTimer(h, T_WATCH);
            animate(h);
        }
    }
}

// Pide a la red las fuentes del alcance a la vista que ya vencieron.
fn fetch(forced: bool) {
    let Some((state, sources, scope, topic)) = with(|p| (p.state.clone(), p.sources.clone(), p.ui.scope.clone(), p.ui.topic)) else { return };
    let was = store::busy();
    store::refresh(&state, &sources, &scope, forced, "=https", arrived);
    if store::busy() != was {
        refresh(false);
    }
    if !store::busy() {
        let Some((unread, marked)) = with(|p| (p.ui.unread, store::with_store(&p.state, |s| s.read.iter().cloned().collect::<HashSet<_>>()))) else { return };
        let shown = store::with_store(&state, |s| model::select(&s.feeds, &sources, &scope, topic, unread, &marked, unix_now()));
        images::fetch(&state, shown.into_iter().filter_map(|e| e.item.image).filter(|u| !u.is_empty()).collect(), "=https", arrived);
    }
}

// Relee lo guardado y rearma la lista; cerrado no hace nada.
fn refresh(reveal: bool) {
    if with(|p| p.open.then(|| p.read())).flatten().is_some() {
        update(reveal);
    }
}

fn update(reveal: bool) {
    let Some(h) = with(|p| {
        p.rebuild(reveal);
        p.hwnd
    }) else {
        return;
    };
    repaint();
    publish();
    unsafe { animate(h) };
}

fn repaint() {
    with(Panel::draw);
    present();
}

fn present() {
    let Some((hwnd, dc, rect, vis, open, scale)) = with(|p| Some((p.hwnd, p.surface.as_ref()?.dc, p.rect, p.vis, p.open, p.scale))).flatten() else { return };
    unsafe {
        if vis <= 0.0 && !open {
            let _ = ShowWindow(hwnd, SW_HIDE);
            with(|p| {
                p.surface = None;
                p.data = Data::default();
                p.scene = Scene::default();
                p.heights = HashMap::new();
            });
            NEWS.want(HashSet::new(), decoded);
            return;
        }
        let slide = ((1.0 - ease(vis)) * px(SLIDE_DIP, scale) as f32) as i32;
        let target = POINT { x: rect.x + slide, y: rect.y };
        let size = SIZE { cx: rect.w, cy: rect.h };
        let source = POINT::default();
        let fade = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: (ease(vis) * 255.0).round() as u8, AlphaFormat: 1 };
        let _ = UpdateLayeredWindow(hwnd, None, Some(&target), Some(&size), dc, Some(&source), COLORREF(0), Some(&fade), ULW_ALPHA);
    }
}

// Arranca el temporizador si algo quedó a mitad de camino; sin efectos de animación salta al final.
unsafe fn animate(h: HWND) {
    if with(|p| crate::dock::motion_enabled(&p.theme)) != Some(true) {
        let _ = KillTimer(h, T_ANIM);
        with(|p| {
            p.settle();
            p.anim_on = false;
        });
        present();
    } else if with(|p| !p.settled() && !std::mem::replace(&mut p.anim_on, true)) == Some(true) {
        SetTimer(h, T_ANIM, ANIM_MS, None);
    }
}

unsafe fn anim_tick(h: HWND) {
    let Some((content, busy)) = with(|p| {
        let dt = p.last.map_or(ANIM_MS as f32, |l| l.elapsed().as_secs_f32() * 1000.0).min(64.0);
        p.last = Some(std::time::Instant::now());
        let content = p.motion.layout < 1.0 || p.motion.hover < 1.0;
        p.vis = approach(p.vis, if p.open { 1.0 } else { 0.0 }, dt, crate::tune::OPEN_MS);
        p.motion.layout = approach(p.motion.layout, 1.0, dt, crate::tune::OPEN_MS);
        p.motion.hover = approach(p.motion.hover, 1.0, dt, crate::tune::HOVER_MS);
        (content, !p.settled())
    }) else {
        return;
    };
    if content {
        repaint();
    } else {
        present();
    }
    if !busy {
        let _ = KillTimer(h, T_ANIM);
        with(|p| {
            p.anim_on = false;
            p.last = None;
        });
    }
}

// Perder el primer plano lo cierra; al cambiar de minuto se actualiza hace cuánto salió cada noticia.
unsafe fn watch(h: HWND) {
    let Some((open, since, minute)) = with(|p| (p.open, p.opened_at.elapsed().as_millis(), p.data.now / 60)) else { return };
    if !open {
        return;
    }
    if since > GRACE_MS && GetForegroundWindow() != h {
        return close();
    }
    if unix_now() / 60 != minute {
        refresh(false);
    }
}

fn mark(urls: Vec<String>, read: bool) {
    if let Some(state) = with(|p| p.state.clone()) {
        store::mark(&state, &urls, read);
        refresh(false);
        fetch(false);
    }
}

// Otra lista: nada viene deslizándose desde la anterior.
fn filter(change: impl FnOnce(&mut Ui)) {
    with(|p| {
        change(&mut p.ui);
        p.ui.selected = None;
        p.ui.scroll = 0;
        p.scene = Scene::default();
    });
    refresh(true);
    fetch(false);
}

fn activate(hit: Hit) {
    // mientras se desvanece la ventana todavía recibe clics
    if !is_open() {
        return;
    }
    match hit {
        Hit::Refresh => {
            images::forget_failures();
            fetch(true);
        }
        // sin arrastrar: del ancho actual al siguiente, y del último al primero
        Hit::Resize => {
            let next = with(|p| WIDTHS.into_iter().find(|w| *w > p.width).unwrap_or(WIDTH_DIP));
            if let Some(width) = next {
                let before = with(|p| p.width);
                set_width(width);
                // el monitor ya no da para más: la vuelta empieza de nuevo
                if with(|p| p.width) == before {
                    set_width(WIDTH_DIP);
                }
                save_width();
            }
        }
        Hit::ReadAll => mark(with(|p| p.data.entries.iter().filter(|e| !e.read).map(|e| e.item.url.clone()).collect()).unwrap_or_default(), true),
        Hit::Unread => filter(|ui| ui.unread = !ui.unread),
        Hit::Scope(code) => filter(|ui| (ui.scope, ui.topic) = (code, None)),
        Hit::Topic(topic) => filter(|ui| ui.topic = topic),
        Hit::Row(url) => {
            with(|p| p.ui.selected = Some(url));
            update(true);
        }
        Hit::Mark(url) => {
            let read = with(|p| p.data.find(&url).is_some_and(|e| e.read)).unwrap_or(false);
            mark(vec![url], !read);
        }
        Hit::Open(url) => {
            let Some((state, read)) = with(|p| Some((p.state.clone(), p.data.find(&url)?.read))).flatten() else { return };
            // se marca antes de lanzar para que un fallo inmediato no llegue primero; si no abre, vuelve
            store::mark(&state, std::slice::from_ref(&url), true);
            let lost = url.clone();
            let failed = move || {
                if !read {
                    store::mark(&state, &[lost], false);
                    arrived();
                }
            };
            // se lanza antes de cerrar: el navegador hereda el primer plano
            crate::dock_menu::launch_or(&url, "", Box::new(failed));
            close();
        }
    }
}

fn select(delta: i32) {
    with(|p| {
        p.ui.selected = step(&p.scene.column(p.ui.selected.as_deref()), p.ui.selected.take(), delta);
        p.ui.focus = None;
    });
    update(true);
}

// El alcance anterior o el siguiente, sin dar la vuelta.
fn sideways(delta: i32) {
    let to = with(|p| {
        let codes: Vec<String> = p.data.scopes.iter().map(|(code, _)| code.clone()).collect();
        step(&codes, Some(p.ui.scope.clone()), delta).filter(|code| *code != p.ui.scope)
    });
    if let Some(code) = to.flatten() {
        activate(Hit::Scope(code));
    }
}

fn topic_at(n: usize) -> Option<Option<Topic>> {
    with(|p| if n == 0 { Some(None) } else { p.data.topics.get(n - 1).map(|t| Some(*t)) }).flatten()
}

fn key_down(key: VIRTUAL_KEY, shift: bool, ctrl: bool, repeated: bool) {
    match key {
        VK_ESCAPE => close(),
        // Ctrl+←/→ mueve el borde, como el arrastre
        VK_LEFT | VK_RIGHT if ctrl => {
            if let Some(width) = with(|p| p.width) {
                set_width(width + if key == VK_LEFT { KEY_STEP_DIP } else { -KEY_STEP_DIP });
                save_width();
            }
        }
        VK_UP => select(-1),
        VK_DOWN => select(1),
        VK_PRIOR => select(-PAGE),
        VK_NEXT => select(PAGE),
        VK_HOME => select(i32::MIN / 2),
        VK_END => select(i32::MAX / 2),
        VK_LEFT => sideways(-1),
        VK_RIGHT => sideways(1),
        VK_TAB => {
            with(|p| p.ui.focus = next_focus(&tab_order(&p.scene, &p.ui.selected), &p.ui.focus, shift));
            update(true);
        }
        // una tecla sostenida no abre ni alterna dos veces
        _ if repeated => {}
        VK_RETURN | VK_SPACE => {
            if let Some(hit) = with(|p| p.ui.focus.clone().or(p.ui.selected.clone().map(Hit::Open))).flatten() {
                activate(hit);
            }
        }
        VK_R => activate(Hit::Refresh),
        VK_U => activate(Hit::Unread),
        VK_M => {
            if let Some(url) = with(|p| p.ui.selected.clone()).flatten() {
                activate(Hit::Mark(url));
            }
        }
        VIRTUAL_KEY(code @ (0x30..=0x39 | 0x60..=0x69)) => {
            if let Some(topic) = topic_at((code & 0x0F) as usize) {
                with(|p| p.ui.focus = None);
                activate(Hit::Topic(topic));
            }
        }
        _ => {}
    }
}

fn publish() {
    let Some((hwnd, size, nodes, focus)) = with(|p| {
        let focused = p.ui.focus.clone().or(p.ui.selected.clone().map(Hit::Row));
        let found = controls(&p.scene, &p.data, &p.ui);
        let focus = found.iter().find(|(_, hit, _)| hit.is_some() && *hit == focused).map(|(key, _, _)| key.clone());
        (p.hwnd, (p.rect.w, p.rect.h), found.into_iter().map(|(key, _, node)| (key, node)).collect::<Vec<_>>(), focus)
    }) else {
        return;
    };
    crate::accessibility::publish(hwnd, t(K::News), size, nodes, focus.as_deref());
}

unsafe fn pointer_at(h: HWND, at: Option<(i32, i32)>) {
    if with(|p| {
        p.ui.pointer = at;
        let edge = at.is_some_and(|(x, _)| x < px(EDGE_DIP, p.scale));
        let grip = std::mem::replace(&mut p.ui.edge, edge) != edge;
        let under = p.under_pointer();
        p.point(under) | grip
    }) == Some(true)
    {
        repaint();
        animate(h);
    }
}

unsafe fn on_edge(h: HWND) -> bool {
    let mut at = POINT::default();
    let inside = GetCursorPos(&mut at).is_ok() && ScreenToClient(h, &mut at).as_bool();
    inside && with(|p| at.x < px(EDGE_DIP, p.scale)) == Some(true)
}

fn scroll(delta: i32) {
    if with(|p| {
        let to = clamp_scroll(p.ui.scroll - delta * px(64, p.scale) / 120, p.scene.total, p.scene.list.h);
        let changed = to != p.ui.scroll;
        if changed {
            p.ui.scroll = to;
            // la rueda manda: lo que se estaba deslizando salta a su lugar
            p.motion.layout = 1.0;
            let under = p.under_pointer();
            p.point(under);
        }
        changed
    }) == Some(true)
    {
        repaint();
        publish();
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_GETOBJECT {
        if let Some(r) = crate::accessibility::get_object(h, wp, lp) {
            return r;
        }
    }
    match m {
        WM_NCDESTROY => crate::accessibility::destroy(h),
        WM_CLOSE => close(),
        WM_TIMER if wp.0 == T_ANIM => anim_tick(h),
        WM_TIMER if wp.0 == T_WATCH => watch(h),
        WM_SYNC => {
            SYNC.store(false, Ordering::Release);
            refresh(false);
            // el alcance pudo cambiar mientras bajaba el anterior
            if is_open() && !store::busy() {
                fetch(false);
            }
        }
        WM_PHOTOS => {
            NEWS.seen();
            if is_open() {
                repaint();
            }
        }
        WM_SETCURSOR if (lp.0 & 0xFFFF) as u32 == HTCLIENT && on_edge(h) => {
            SetCursor(LoadCursorW(None, IDC_SIZEWE).unwrap_or_default());
        }
        WM_CAPTURECHANGED => resized(),
        WM_SETFOCUS => crate::accessibility::focus(h, true),
        WM_KILLFOCUS => crate::accessibility::focus(h, false),
        WM_MOUSEMOVE if with(|p| p.resizing) == Some(true) => {
            let mut at = POINT::default();
            if GetCursorPos(&mut at).is_ok() {
                resize_to(at.x);
            }
        }
        WM_MOUSEMOVE => {
            let mut track = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut track);
            pointer_at(h, Some(point_of(lp)));
        }
        WM_MOUSELEAVE => {
            with(|p| p.pressed = None);
            pointer_at(h, None);
        }
        WM_MOUSEWHEEL => scroll(((wp.0 >> 16) & 0xFFFF) as i16 as i32),
        WM_LBUTTONDOWN if on_edge(h) => {
            with(|p| (p.resizing, p.pressed) = (true, None));
            SetCapture(h);
        }
        WM_LBUTTONUP if with(|p| p.resizing) == Some(true) => {
            resized();
            let _ = ReleaseCapture();
        }
        WM_LBUTTONDOWN => {
            with(|p| p.pressed = p.scene.hit(p.ui.scroll, point_of(lp)));
        }
        WM_LBUTTONUP => {
            if let Some(hit) = with(|p| p.released(point_of(lp))).flatten() {
                with(|p| p.ui.focus = None);
                activate(hit);
            }
        }
        WM_KEYDOWN => key_down(VIRTUAL_KEY(wp.0 as u16), GetKeyState(VK_SHIFT.0 as i32) < 0, GetKeyState(VK_CONTROL.0 as i32) < 0, lp.0 & (1 << 30) != 0),
        m if m == crate::accessibility::WM_ACTION => {
            for (key, action) in crate::accessibility::actions(h, wp.0) {
                let hit = with(|p| controls(&p.scene, &p.data, &p.ui).into_iter().find(|(k, _, _)| *k == key).and_then(|(_, hit, _)| hit)).flatten();
                if let (accesskit::Action::Click, Some(hit)) = (action, hit) {
                    activate(hit);
                }
            }
        }
        _ => return DefWindowProcW(h, m, wp, lp),
    }
    LRESULT(0)
}

#[cfg(test)]
#[path = "news_tests.rs"]
mod tests;
