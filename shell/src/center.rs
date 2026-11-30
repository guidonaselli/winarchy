// Ventana del panel de notificaciones de la shell de sesión: se abre con SUPER+N o el reloj del dock y se cierra al perder el foco.
use crate::center_images as images;
use crate::center_model::{self as model, app_of};
use crate::center_view::{build, controls, next_focus, render, tab_order, transition, Data, Hit, Look, Motion, Scene, Ui};
use crate::dock::{approach, ease, HOVER_MS};
use crate::layout::{px, R};
use crate::theme::Theme;
use crate::wpn::{self, Key, Toast};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const OPEN_MS: f32 = 180.0;
const LAYOUT_MS: f32 = 160.0;
const SLIDE_DIP: i32 = 16;
const ANIM_MS: u32 = 16;
const WATCH_MS: u32 = 100;
const GRACE_MS: u128 = 400;
const TICKS_PER_MINUTE: i64 = 600_000_000;
const T_ANIM: usize = 1;
const T_WATCH: usize = 2;
const WM_SYNC: u32 = WM_APP + 44;
const WM_IMAGES: u32 = WM_APP + 45;
const WM_MOUSELEAVE: u32 = 0x02A3;
const TITLE: &str = "Winarchy notifications";

// Imagen del panel: se conserva entre cuadros para que la entrada y la salida no vuelvan a dibujar.
struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    size: (i32, i32),
}

impl Surface {
    unsafe fn new(size: (i32, i32)) -> Option<Surface> {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(screen);
        ReleaseDC(None, screen);
        let bmi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: size.0, biHeight: -size.1, biPlanes: 1, biBitCount: 32, biCompression: 0, ..Default::default() }, ..Default::default() };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return None;
        };
        let old = SelectObject(dc, bitmap);
        Some(Surface { dc, bitmap, old, bits: bits as *mut u32, size })
    }

    fn pixels(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.size.0 * self.size.1) as usize) }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap);
            let _ = DeleteDC(self.dc);
        }
    }
}

struct Panel {
    hwnd: HWND,
    theme: Theme,
    scale: f32,
    rect: R,
    open: bool,
    opened_at: std::time::Instant,
    vis: f32,
    last: Option<std::time::Instant>,
    anim_on: bool,
    data: Data,
    ui: Ui,
    motion: Motion,
    scene: Scene,
    heights: HashMap<(Key, i32), i32>,
    surface: Option<Surface>,
}

impl Panel {
    fn new(hwnd: HWND, theme: Theme) -> Panel {
        Panel { hwnd, theme, scale: 1.0, rect: R::default(), open: false, opened_at: std::time::Instant::now(), vis: 0.0, last: None, anim_on: false, data: Data::default(), ui: Ui::default(), motion: Motion::default(), scene: Scene::default(), heights: HashMap::new(), surface: None }
    }

    fn size(&self) -> (i32, i32) {
        (self.rect.w, self.rect.h)
    }

    fn under_pointer(&self) -> Option<Hit> {
        self.ui.pointer.and_then(|at| self.scene.hit(&self.data, self.ui.scroll, at))
    }

    // Cambia lo señalado y arranca el fundido; devuelve si cambió.
    fn point(&mut self, hit: Option<Hit>) -> bool {
        if self.ui.hover == hit {
            return false;
        }
        self.motion.left = std::mem::replace(&mut self.ui.hover, hit);
        self.motion.hover = 0.0;
        true
    }

    // Rearma la lista y anota dónde se veía cada cosa para que se deslice a su lugar.
    fn rebuild(&mut self, reveal: bool) {
        let shown = self.scene.slots(self.ui.scroll, self.scale);
        let seen: HashMap<_, _> = shown.into_iter().map(|(id, to)| (id.clone(), self.motion.slot(&id, to))).collect();
        let before = std::mem::take(&mut self.scene.keys);
        let selected = self.ui.selected;
        let look = Look { size: (self.rect.w, self.rect.h), theme: &self.theme, scale: self.scale };
        self.scene = build(&mut self.ui, &self.data, &before, &look, &mut self.heights, reveal);
        let moved = transition(&seen, &self.scene.slots(self.ui.scroll, self.scale));
        let fresh = self.ui.selected.filter(|key| !seen.is_empty() && Some(*key) != selected);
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
        let size = self.size();
        if self.surface.as_ref().is_none_or(|s| s.size != size) {
            self.surface = unsafe { Surface::new(size) };
        }
        let Some(surface) = self.surface.as_mut() else { return };
        let look = Look { size, theme: &self.theme, scale: self.scale };
        render(surface.pixels(), &self.scene, &self.data, &self.ui, &self.motion, &look, &images::cached);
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

fn with<R>(f: impl FnOnce(&mut Panel) -> R) -> Option<R> {
    PANEL.with(|c| c.try_borrow_mut().ok().and_then(|mut c| c.as_mut().map(f)))
}

// Se crea oculto al arrancar la shell de sesión.
pub fn init(theme: &Theme) {
    unsafe {
        let Ok(inst) = GetModuleHandleW(PCWSTR::null()) else { return };
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), lpszClassName: w!("WinarchyShellCenter"), ..Default::default() };
        RegisterClassW(&class);
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED;
        let Ok(hwnd) = CreateWindowExW(ex, class.lpszClassName, w!("Winarchy notifications"), WS_POPUP, 0, 0, 1, 1, None, None, inst, None) else { return };
        crate::accessibility::create(hwnd, TITLE, accesskit::Role::Dialog);
        HWND_ATOMIC.store(hwnd.0 as isize, Ordering::Relaxed);
        PANEL.with(|c| *c.borrow_mut() = Some(Panel::new(hwnd, theme.clone())));
    }
}

pub fn available() -> bool {
    HWND_ATOMIC.load(Ordering::Relaxed) != 0
}

fn is_open() -> bool {
    with(|p| p.open).unwrap_or(false)
}

// La ventana de avisos vive en otro hilo y no ve el estado del panel.
static COVERING: AtomicBool = AtomicBool::new(false);

pub fn covering() -> bool {
    COVERING.load(Ordering::Relaxed)
}

fn post(message: u32) {
    let h = HWND_ATOMIC.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), message, WPARAM(0), LPARAM(0));
        }
    }
}

// Desde cualquier hilo: cambió la lista de avisos.
pub fn notify() {
    post(WM_SYNC);
}

fn images_ready() {
    post(WM_IMAGES);
}

pub fn set_theme(theme: &Theme) {
    if with(|p| {
        p.theme = theme.clone();
        p.heights.clear();
        p.open
    }) == Some(true)
    {
        refresh(false);
    }
}

// Franja derecha del monitor, sin tapar el dock: su reloj sigue a mano para cerrar el panel.
fn place(mon: (i32, i32, i32, i32), bottom: bool, dock: bool, scale: f32) -> R {
    let inset = px(model::INSET_DIP, scale);
    let reserve = if dock { px(crate::dock::BAR_DIP + crate::dock::MARGIN_DIP, scale) } else { 0 };
    let (top, end) = if bottom { (mon.1 + inset, mon.3 - inset - reserve) } else { (mon.1 + inset + reserve, mon.3 - inset) };
    let w = px(model::WIDTH_DIP, scale).min(mon.2 - mon.0 - inset * 2);
    R { x: mon.2 - inset - w, y: top, w, h: (end - top).max(1) }
}

// Abre el panel en ese monitor o lo cierra si ya estaba abierto. `bottom`: el dock está abajo.
pub fn toggle(mon: (i32, i32, i32, i32), bottom: bool, scale: f32, theme: &Theme) {
    if is_open() {
        return close();
    }
    let Some(h) = with(|p| {
        p.theme = theme.clone();
        p.scale = scale;
        p.rect = place(mon, bottom, theme.dock, scale);
        p.open = true;
        p.opened_at = std::time::Instant::now();
        p.ui = Ui::default();
        p.motion = Motion::default();
        p.scene = Scene::default();
        p.heights.clear();
        p.hwnd
    }) else {
        return;
    };
    images::retry_failed();
    COVERING.store(true, Ordering::Relaxed);
    crate::tray::drop_queued_toasts();
    crate::tray_notifications::recheck();
    refresh(true);
    unsafe {
        SetTimer(h, T_WATCH, WATCH_MS, None);
        animate(h);
        let _ = ShowWindow(h, SW_SHOWNA);
        let _ = SetForegroundWindow(h);
        let _ = SetFocus(h);
    }
}

pub fn close() {
    COVERING.store(false, Ordering::Relaxed);
    if let Some(h) = with(|p| {
        p.open = false;
        p.hwnd
    }) {
        unsafe {
            let _ = KillTimer(h, T_WATCH);
            animate(h);
        }
    }
}

fn now_filetime() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64 * 10_000_000 + wpn::UNIX_TO_FILETIME as i64)
}

fn read_data() -> Data {
    let toasts = wpn::latest();
    let known = |app: &str| crate::start::app_name(&format!(r"shell:AppsFolder\{app}")).or_else(|| wpn::registered_name(app));
    let names = model::apps(&toasts).into_iter().filter_map(|(app, _)| known(&app).map(|name| (app, name))).collect();
    Data { toasts, names, quiet: wpn::quiet(), now: now_filetime(), offset: crate::calendar::utc_offset_min() }
}

// Relee los avisos y rearma la lista; cerrado no lee nada.
fn refresh(reveal: bool) {
    if !is_open() {
        return;
    }
    let data = read_data();
    with(|p| p.data = data);
    update(reveal);
}

// Después de un cambio de contenido: disposición, imágenes, dibujo y árbol de accesibilidad.
fn update(reveal: bool) {
    let Some(h) = with(|p| {
        p.rebuild(reveal);
        images::want(crate::center_view::images(&p.data, &p.scene, p.scale), images_ready);
        p.hwnd
    }) else {
        return;
    };
    repaint();
    publish();
    unsafe { animate(h) };
}

// Solo cambió el aspecto.
fn repaint() {
    with(Panel::draw);
    present();
}

fn present() {
    let Some((hwnd, dc, rect, vis, open, scale)) = with(|p| Some((p.hwnd, p.surface.as_ref()?.dc, p.rect, p.vis, p.open, p.scale))).flatten() else { return };
    unsafe {
        if vis <= 0.0 && !open {
            let _ = ShowWindow(hwnd, SW_HIDE);
            with(|p| p.surface = None);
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
        p.vis = approach(p.vis, if p.open { 1.0 } else { 0.0 }, dt, OPEN_MS);
        p.motion.layout = approach(p.motion.layout, 1.0, dt, LAYOUT_MS);
        p.motion.hover = approach(p.motion.hover, 1.0, dt, HOVER_MS);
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

// Perder el primer plano lo cierra (el dock no activa ventanas); al cambiar de minuto se actualizan horas y secciones.
unsafe fn watch(h: HWND) {
    let Some((open, since, minute)) = with(|p| (p.open, p.opened_at.elapsed().as_millis(), p.data.now / TICKS_PER_MINUTE)) else { return };
    if !open {
        return;
    }
    if since > GRACE_MS && GetForegroundWindow() != h {
        return close();
    }
    if now_filetime() / TICKS_PER_MINUTE != minute {
        refresh(false);
    }
}

fn activate(hit: Hit) {
    // mientras se desvanece la ventana todavía recibe clics
    if !is_open() {
        return;
    }
    match hit {
        Hit::Quiet => {
            wpn::set_quiet(!wpn::quiet());
            refresh(false);
        }
        Hit::Clear => {
            let keys = with(|p| p.data.toasts.iter().filter(|t| p.ui.filter.as_deref().is_none_or(|f| app_of(t) == f)).map(Toast::key).collect::<Vec<_>>()).unwrap_or_default();
            wpn::dismiss(&keys);
            refresh(true);
        }
        Hit::Chip(app) => {
            with(|p| {
                p.ui.filter = app;
                p.ui.selected = None;
                p.ui.scroll = 0;
                // otra lista: nada viene deslizándose desde la anterior
                p.scene = Scene::default();
            });
            update(true);
        }
        Hit::Stack(section, app) => {
            with(|p| {
                let id = (section, app);
                if !p.ui.expanded.remove(&id) {
                    p.ui.expanded.insert(id);
                }
            });
            update(false);
        }
        Hit::Row(key) => {
            with(|p| p.ui.selected = Some(key));
            update(true);
        }
        Hit::Open(key) => {
            // sin app no hay qué abrir, y descartar sin abrir sería perder el aviso
            let Some((toast, target)) = with(|p| p.data.find(key).and_then(|t| Some((t.clone(), wpn::open_toast(t)?)))).flatten() else { return };
            // se descarta antes de lanzar para que un fallo inmediato no llegue primero; si no abre, vuelve
            wpn::dismiss(&[key]);
            // se lanza antes de cerrar: la app hereda el primer plano
            crate::dock_menu::launch_or(&target, "", Box::new(move || wpn::restore(toast)));
            close();
        }
        Hit::Close(key) | Hit::Dismiss(key) => {
            with(|p| p.ui.focus = None);
            wpn::dismiss(&[key]);
            refresh(false);
        }
    }
}

fn select(delta: i32) {
    with(|p| {
        p.ui.selected = model::step(&p.scene.keys, p.ui.selected, delta);
        p.ui.focus = None;
    });
    update(true);
}

// Abre o cierra la pila de la fila elegida.
fn unfold(open: bool) {
    with(|p| {
        let Some(toast) = p.ui.selected.and_then(|key| p.data.find(key)) else { return };
        let id = (model::section(toast.arrival, p.data.now, p.data.offset), app_of(toast).to_string());
        if open {
            p.ui.expanded.insert(id);
        } else {
            p.ui.expanded.remove(&id);
        }
    });
    update(true);
}

fn key_down(key: VIRTUAL_KEY, shift: bool) {
    match key {
        VK_ESCAPE => close(),
        VK_UP => select(-1),
        VK_DOWN => select(1),
        VK_PRIOR => select(-5),
        VK_NEXT => select(5),
        VK_HOME => select(i32::MIN / 2),
        VK_END => select(i32::MAX / 2),
        VK_RIGHT => unfold(true),
        VK_LEFT => unfold(false),
        VK_TAB => {
            with(|p| p.ui.focus = next_focus(&tab_order(&p.scene, &p.data, p.ui.selected), &p.ui.focus, shift));
            update(true);
        }
        VK_RETURN | VK_SPACE => {
            if let Some(hit) = with(|p| p.ui.focus.clone().or(p.ui.selected.map(Hit::Open))).flatten() {
                activate(hit);
            }
        }
        VK_DELETE | VK_BACK => {
            if let Some(key) = with(|p| p.ui.selected).flatten() {
                activate(Hit::Dismiss(key));
            }
        }
        VIRTUAL_KEY(code @ (0x30..=0x39 | 0x60..=0x69)) => {
            let n = (code & 0x0F) as usize;
            if let Some(app) = with(|p| p.scene.chips.get(n).map(|(app, _)| app.clone())).flatten() {
                with(|p| p.ui.focus = None);
                activate(Hit::Chip(app));
            }
        }
        _ => {}
    }
}

fn publish() {
    let Some((hwnd, size, nodes, focus)) = with(|p| {
        let focused = p.ui.focus.clone().or(p.ui.selected.map(Hit::Row));
        let found = controls(&p.scene, &p.data, &p.ui);
        let focus = found.iter().find(|(_, hit, _)| hit.is_some() && *hit == focused).map(|(key, _, _)| key.clone());
        (p.hwnd, p.size(), found.into_iter().map(|(key, _, node)| (key, node)).collect::<Vec<_>>(), focus)
    }) else {
        return;
    };
    crate::accessibility::publish(hwnd, TITLE, size, nodes, focus.as_deref());
}

fn point_of(lp: LPARAM) -> (i32, i32) {
    ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32)
}

unsafe fn pointer_at(h: HWND, at: Option<(i32, i32)>) {
    if with(|p| {
        p.ui.pointer = at;
        let under = p.under_pointer();
        p.point(under)
    }) == Some(true)
    {
        repaint();
        animate(h);
    }
}

fn scroll(delta: i32) {
    if with(|p| {
        let view = p.scene.frame.as_ref().map_or(0, |f| f.list.h);
        let to = model::clamp_scroll(p.ui.scroll - delta * px(64, p.scale) / 120, p.scene.total, view);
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
        WM_SYNC => refresh(false),
        WM_IMAGES => {
            images::seen();
            if is_open() {
                repaint();
            }
        }
        WM_SETFOCUS => crate::accessibility::focus(h, true),
        WM_KILLFOCUS => crate::accessibility::focus(h, false),
        WM_MOUSEMOVE => {
            let mut track = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut track);
            pointer_at(h, Some(point_of(lp)));
        }
        WM_MOUSELEAVE => pointer_at(h, None),
        WM_MOUSEWHEEL => scroll(((wp.0 >> 16) & 0xFFFF) as i16 as i32),
        WM_LBUTTONUP => {
            if let Some(hit) = with(|p| p.scene.hit(&p.data, p.ui.scroll, point_of(lp))).flatten() {
                with(|p| p.ui.focus = None);
                activate(hit);
            }
        }
        WM_KEYDOWN => key_down(VIRTUAL_KEY(wp.0 as u16), GetKeyState(VK_SHIFT.0 as i32) < 0),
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
#[path = "center_tests.rs"]
mod tests;
