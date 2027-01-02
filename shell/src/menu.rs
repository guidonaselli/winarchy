// Menú contextual propio y modal: reemplaza al TrackPopupMenu del sistema para que todos los menús lleven el theme, el movimiento y el teclado del dock.
use crate::dock::{draw_text, ease, fill_round_a, motion_enabled};
use crate::layout::{px, R};
use crate::theme::{highlight, rgb, Theme};
use std::cell::RefCell;
use std::rc::Rc;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, GetDoubleClickTime, VK_SHIFT, VK_SPACE, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT, VK_UP};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Anchor {
    BottomLeft,
    BottomRight,
    TopLeft,
}

#[derive(Clone)]
pub struct Row {
    pub label: String,
    pub enabled: bool,
    // línea fina arriba de la fila: empieza otro grupo
    pub divider: bool,
    // deslizador: valor 0..1 y silenciado; elegir la fila la silencia sin cerrar el menú
    pub level: Option<(f32, bool)>,
    // opción de un grupo donde solo una está activa
    pub current: Option<bool>,
}

impl From<String> for Row {
    fn from(label: String) -> Row {
        Row { label, enabled: true, divider: false, level: None, current: None }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Change {
    Set(f32),
    Mute(bool),
}

pub type OnLevel = Rc<dyn Fn(usize, Change)>;

// Medidas que comparte con el menú del dock (DIP).
pub(crate) const ROW: i32 = 32;
pub(crate) const MIN_W: i32 = 150;
pub(crate) const MAX_W: i32 = 360;

const LEVEL_ROW: i32 = 46;
const LEVEL_LINE: i32 = 26;
const LEVEL_W: i32 = 260;
const GLYPH_W: i32 = 24;
const GLYPH_CHECK: &str = "\u{E73E}";

const T_OPEN: usize = 1;
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

struct St {
    hwnd: HWND,
    rows: Vec<Row>,
    header: Option<String>,
    on_level: Option<OnLevel>,
    dragging: Option<usize>,
    hover: Option<usize>,
    pressed: Option<usize>,
    done: Option<Option<usize>>,
    size: (i32, i32),
    pos: (i32, i32),
    theme: Theme,
    scale: f32,
    born: std::time::Instant,
    animate: bool,
    tracking: bool,
    cursor: (i32, i32),
    opened_at: (i32, i32),
}

thread_local! {
    static ST: RefCell<Option<St>> = const { RefCell::new(None) };
}

fn row_h(scale: f32) -> i32 {
    px(crate::tune::space(ROW), scale)
}

fn pad(scale: f32) -> i32 {
    px(6, scale)
}

fn header_h(h: &Option<String>, scale: f32) -> i32 {
    if h.is_some() { px(30, scale) } else { 0 }
}

fn height(row: &Row, scale: f32) -> i32 {
    if row.level.is_some() { px(LEVEL_ROW, scale) } else { row_h(scale) }
}

// Borde superior de cada fila, relativo al fin de la cabecera, y al final el alto total.
fn tops(rows: &[Row], scale: f32) -> Vec<i32> {
    std::iter::once(0).chain(rows.iter().scan(0, |y, r| {
        *y += height(r, scale);
        Some(*y)
    })).collect()
}

// Valor 0..1 del deslizador para una x del cliente; el riel va de `padx` a `w - padx`.
pub fn slider_value(x: i32, w: i32, padx: i32) -> f32 {
    ((x - padx) as f32 / (w - 2 * padx).max(1) as f32).clamp(0.0, 1.0)
}

// Fila bajo `y`, relativo al borde superior de la primera, o None afuera.
fn row_at(y: i32, tops: &[i32]) -> Option<usize> {
    tops.windows(2).position(|t| y >= t[0] && y < t[1])
}

// Esquina superior izquierda para que el menú quede pegado a `at` según el ancla y dentro del monitor `mon` (l, t, r, b).
pub fn place(at: (i32, i32), size: (i32, i32), anchor: Anchor, mon: (i32, i32, i32, i32)) -> (i32, i32) {
    let x = match anchor {
        Anchor::BottomLeft | Anchor::TopLeft => at.0,
        Anchor::BottomRight => at.0 - size.0,
    };
    let y = if anchor == Anchor::TopLeft { at.1 } else { at.1 - size.1 };
    (x.clamp(mon.0, (mon.2 - size.0).max(mon.0)), y.clamp(mon.1, (mon.3 - size.1).max(mon.1)))
}

unsafe fn measure(rows: &[Row], theme: &Theme, scale: f32) -> i32 {
    let widths = rows.iter().map(|r| {
        let extra = if r.level.is_some() { GLYPH_W + 48 } else if r.current.is_some() { GLYPH_W } else { 0 };
        crate::dock::text_width(&r.label, &theme.font_family, scale, font_px(theme), crate::text::BOLD) + 2 * px(14, scale) + px(extra, scale)
    });
    let least = if rows.iter().any(|r| r.level.is_some()) { LEVEL_W } else { MIN_W };
    widths.fold(px(least, scale), i32::max)
}

fn font_px(theme: &Theme) -> i32 {
    (theme.font_size - 1).max(11)
}

unsafe fn window(pos: (i32, i32), size: (i32, i32)) -> Option<HWND> {
    let inst = GetModuleHandleW(PCWSTR::null()).ok()?;
    let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), lpszClassName: w!("WinarchyShellContextMenu"), ..Default::default() };
    RegisterClassW(&class);
    CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED, class.lpszClassName, w!(""), WS_POPUP, pos.0, pos.1, size.0, size.1, None, None, inst, None).ok()
}

// Abre el menú en `at` y espera la elección: devuelve el índice de la fila o None si se descartó (Esc, clic afuera, pérdida de foco).
pub unsafe fn pick(labels: &[String], at: (i32, i32), anchor: Anchor, theme: &Theme, scale: f32) -> Option<usize> {
    let rows: Vec<Row> = labels.iter().cloned().map(Row::from).collect();
    pick_with(None, None, &rows, at, anchor, theme, scale)
}

pub unsafe fn pick_with(header: Option<String>, on_level: Option<OnLevel>, rows: &[Row], at: (i32, i32), anchor: Anchor, theme: &Theme, scale: f32) -> Option<usize> {
    if (rows.is_empty() && header.is_none()) || ST.with(|s| s.borrow().is_some()) {
        return None;
    }
    let size = (measure(rows, theme, scale).min(px(MAX_W, scale)), header_h(&header, scale) + tops(rows, scale)[rows.len()] + 2 * pad(scale));
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let hmon = MonitorFromPoint(POINT { x: at.0, y: at.1 }, MONITOR_DEFAULTTONEAREST);
    let _ = GetMonitorInfoW(hmon, &mut mi);
    let r = mi.rcMonitor;
    let pos = place(at, size, anchor, (r.left, r.top, r.right, r.bottom));
    let hwnd = window(pos, size)?;
    crate::accessibility::create(hwnd, A11Y_LABEL, accesskit::Role::Menu);
    let animate = motion_enabled(theme);
    let cursor = cursor_pos();
    ST.with(|s| *s.borrow_mut() = Some(St { hwnd, rows: rows.to_vec(), header, on_level, dragging: None, hover: None, pressed: None, done: None, size, pos, theme: theme.clone(), scale, born: std::time::Instant::now(), animate, tracking: false, cursor, opened_at: cursor }));
    paint();
    if animate {
        SetTimer(hwnd, T_OPEN, 16, None);
    }
    let _ = ShowWindow(hwnd, SW_SHOW);
    let _ = SetForegroundWindow(hwnd);
    let _ = SetFocus(hwnd);
    crate::accessibility::focus(hwnd, true);
    SetCapture(hwnd);
    let mut msg = MSG::default();
    while ST.with(|s| s.borrow().as_ref().is_some_and(|s| s.done.is_none())) {
        match GetMessageW(&mut msg, None, 0, 0).0 {
            0 => {
                // WM_QUIT pertenece al bucle de afuera: se devuelve y el menú se descarta.
                PostQuitMessage(msg.wParam.0 as i32);
                break;
            }
            -1 => break,
            _ if !crate::press::genuine(&msg) => {}
            _ => {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    let chosen = ST.with(|s| s.borrow_mut().take()).and_then(|s| s.done.flatten());
    let _ = ReleaseCapture();
    crate::surface::release(hwnd);
    let _ = DestroyWindow(hwnd);
    chosen
}

fn finish(choice: Option<usize>) {
    ST.with(|s| {
        if let Some(s) = s.borrow_mut().as_mut() {
            s.done.get_or_insert(choice);
        }
    });
}

fn set_hover(i: Option<usize>) {
    let changed = ST.with(|s| s.borrow_mut().as_mut().is_some_and(|s| std::mem::replace(&mut s.hover, i) != i));
    if changed {
        unsafe { paint() };
    }
}

fn progress(s: &St) -> f32 {
    if s.animate { (s.born.elapsed().as_secs_f32() * 1000.0 / crate::tune::ms(crate::tune::OPEN_MS)).min(1.0) } else { 1.0 }
}

unsafe fn compose(buf: &mut [u32], w: i32, h: i32, header: &Option<String>, rows: &[Row], hover: Option<usize>, pressed: bool, theme: &Theme, scale: f32, skin: &crate::skin::Skin) {
    buf.fill(0);
    let (bg, fg, accent) = (rgb(&theme.background), rgb(&theme.foreground), rgb(&theme.accent));
    fill_round_a(buf, w, h, R { x: 0, y: 0, w, h }, px(12, scale), bg, skin.alpha(0.97));
    skin.finish(buf, w, (w, h), px(12, scale), scale);
    let (pad, padx) = (pad(scale), px(14, scale));
    let top = pad + header_h(header, scale);
    let tops = tops(rows, scale);
    let muted = rgb(&theme.muted);
    if let Some(t) = header {
        draw_text(buf, w, h, R { x: padx, y: pad, w: w - 2 * padx, h: px(24, scale) }, t, &theme.font_family, scale, muted, font_px(theme), DT_LEFT);
    }
    if let Some(i) = hover {
        let inset = px(5, scale);
        fill_round_a(buf, w, h, R { x: inset, y: top + tops[i], w: w - 2 * inset, h: height(&rows[i], scale) }, px(8, scale), accent, highlight(accent, bg, fg) * if pressed { 0.6 } else { 1.0 });
    }
    for (r, y) in rows.iter().zip(&tops) {
        let y = top + y;
        let tint = if r.enabled { fg } else { muted };
        let cell = R { x: padx, y, w: w - 2 * padx, h: height(r, scale) };
        if r.divider {
            fill_round_a(buf, w, h, R { h: px(1, scale), ..cell }, 0, fg, 0.18);
        }
        let glyph = px(GLYPH_W, scale);
        if let Some((v, silent)) = r.level {
            let line = R { y: y + px(2, scale), h: px(LEVEL_LINE, scale), ..cell };
            let (icon, tint) = if silent { (crate::cluster::GLYPH_MUTE, muted) } else { (crate::cluster::GLYPH_VOLUME, fg) };
            draw_text(buf, w, h, R { w: glyph, ..line }, icon, crate::cluster::ICONS, scale, tint, font_px(theme) + 2, DT_LEFT);
            draw_text(buf, w, h, R { x: line.x + glyph, w: line.w - glyph - px(48, scale), ..line }, &r.label, &theme.font_family, scale, tint, font_px(theme), DT_LEFT);
            draw_text(buf, w, h, line, &format!("{}%", percent(v)), &theme.font_family, scale, tint, font_px(theme), DT_RIGHT);
            let (track_h, knob) = (px(6, scale), px(16, scale));
            let cy = y + px(LEVEL_LINE + 8, scale);
            let rail = R { y: cy - track_h / 2, h: track_h, ..cell };
            fill_round_a(buf, w, h, rail, track_h / 2, fg, 0.30);
            let fill_w = ((rail.w as f32) * v).round() as i32;
            if fill_w > 0 {
                fill_round_a(buf, w, h, R { w: fill_w.max(track_h), ..rail }, track_h / 2, if silent { muted } else { accent }, 1.0);
            }
            fill_round_a(buf, w, h, R { x: padx + fill_w - knob / 2, y: cy - knob / 2, w: knob, h: knob }, knob / 2, fg, 1.0);
            continue;
        }
        if r.current == Some(true) {
            draw_text(buf, w, h, cell, GLYPH_CHECK, crate::cluster::ICONS, scale, fg, font_px(theme), DT_RIGHT);
        }
        let mark = if r.current.is_some() { glyph } else { 0 };
        draw_text(buf, w, h, R { w: cell.w - mark, ..cell }, &r.label, &theme.font_family, scale, tint, font_px(theme), DT_LEFT);
    }
}

fn percent(v: f32) -> i32 {
    (v * 100.0).round() as i32
}

// Árbol UIA: cada fila con su índice por clave, como deslizador, opción o elemento de menú.
fn accessible_nodes(header: &Option<String>, rows: &[Row], width: i32, scale: f32) -> Vec<(String, accesskit::Node)> {
    let top = pad(scale) + header_h(header, scale);
    rows.iter().zip(tops(rows, scale)).enumerate().map(|(i, (r, y))| {
        let role = match r {
            Row { level: Some(_), .. } => accesskit::Role::Slider,
            Row { current: Some(_), .. } => accesskit::Role::MenuItemRadio,
            _ => accesskit::Role::MenuItem,
        };
        let mut node = accesskit::Node::new(role);
        node.set_label(r.label.clone());
        node.set_bounds(accesskit::Rect::new(0.0, (top + y) as f64, width as f64, (top + y + height(r, scale)) as f64));
        if let Some((v, silent)) = r.level {
            if silent {
                node.set_label(format!("{} · {}", r.label, crate::i18n::t(crate::i18n::K::MuteValue)));
            }
            node.set_numeric_value(percent(v) as f64);
            node.set_min_numeric_value(0.0);
            node.set_max_numeric_value(100.0);
            node.add_action(accesskit::Action::Increment);
            node.add_action(accesskit::Action::Decrement);
        }
        if let Some(on) = r.current {
            node.set_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False });
        }
        if r.enabled {
            node.add_action(accesskit::Action::Click);
            node.add_action(accesskit::Action::Focus);
        } else {
            node.set_disabled();
        }
        (i.to_string(), node)
    }).collect()
}

const A11Y_LABEL: &str = "Winarchy menu";

unsafe fn paint() {
    let Some((hwnd, rows, header, hover, pressed, (w, h), theme, scale)) = ST.with(|s| s.borrow().as_ref().map(|s| (s.hwnd, s.rows.clone(), s.header.clone(), s.hover, s.pressed, s.size, s.theme.clone(), s.scale))) else { return };
    let focus = hover.map(|i| i.to_string());
    crate::accessibility::publish(hwnd, A11Y_LABEL, (w, h), accessible_nodes(&header, &rows, w, scale), focus.as_deref());
    let Some(mut kept) = crate::surface::frame(hwnd, (w, h)) else { return };
    let pos = ST.with(|s| s.borrow().as_ref().map_or((0, 0), |s| s.pos));
    let skin = crate::skin::Skin::of(&theme, hwnd, R { x: pos.0, y: pos.1, w, h }, scale, crate::skin::Backdrop::Popup);
    compose(kept.pixels(), w, h, &header, &rows, hover, pressed.is_some(), &theme, scale, &skin);
    drop(kept);
    present();
}

// Lo ya compuesto con la opacidad y el desliz del momento: un cuadro de la apertura no vuelve a dibujar.
unsafe fn present() {
    let Some((hwnd, size, pos, scale, e)) = ST.with(|s| s.borrow().as_ref().map(|s| (s.hwnd, s.size, s.pos, s.scale, ease(progress(s))))) else { return };
    let Some(dc) = crate::surface::dc(hwnd) else { return };
    let (sz, src) = (SIZE { cx: size.0, cy: size.1 }, POINT::default());
    let bf = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: (e * 255.0).round() as u8, AlphaFormat: 1 };
    let off = ((1.0 - e) * px(8, scale) as f32) as i32;
    let p = POINT { x: pos.0, y: pos.1 + off };
    let _ = UpdateLayeredWindow(hwnd, None, Some(&p), Some(&sz), dc, Some(&src), COLORREF(0), Some(&bf), ULW_ALPHA);
}

fn row_from_y(y: i32) -> Option<usize> {
    ST.with(|s| s.borrow().as_ref().and_then(|s| row_at(y - pad(s.scale) - header_h(&s.header, s.scale), &tops(&s.rows, s.scale)).filter(|i| s.rows[*i].enabled)))
}

// La fila con nivel que responde al teclado y a la rueda: la elegida, o la primera si la elegida no tiene.
fn level_row() -> Option<usize> {
    ST.with(|s| {
        let s = s.borrow();
        let s = s.as_ref()?;
        s.hover.filter(|i| s.rows[*i].level.is_some()).or_else(|| s.rows.iter().position(|r| r.level.is_some()))
    })
}

fn level(i: usize) -> Option<(f32, bool)> {
    ST.with(|s| s.borrow().as_ref()?.rows.get(i)?.level)
}

// ←/→ mueven 2 puntos (10 con Mayús), Inicio/Fin van a los extremos.
fn key_slide(i: usize, k: u16) {
    let Some((v, _)) = level(i) else { return };
    let step = if unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0 { 0.10 } else { 0.02 };
    change(i, Change::Set(match k {
        k if k == VK_LEFT.0 => v - step,
        k if k == VK_RIGHT.0 => v + step,
        k if k == VK_HOME.0 => 0.0,
        _ => 1.0,
    }));
}

// Con el mouse capturado, un clic fuera del menú llega acá con coordenadas negativas o mayores que el tamaño.
fn outside(lp: LPARAM, size: (i32, i32)) -> bool {
    let (x, y) = ((lp.0 & 0xFFFF) as i16 as i32, (lp.0 >> 16) as i16 as i32);
    x < 0 || y < 0 || x >= size.0 || y >= size.1
}

fn slide(i: usize, x: i32) {
    let v = ST.with(|s| s.borrow().as_ref().map(|s| slider_value(x, s.size.0, px(14, s.scale))));
    if let Some(v) = v {
        change(i, Change::Set(v));
    }
}

fn change(i: usize, change: Change) {
    let notify = ST.with(|s| {
        let mut s = s.borrow_mut();
        let s = s.as_mut()?;
        let level = s.rows.get_mut(i)?.level.as_mut()?;
        let before = (percent(level.0), level.1);
        let change = match change {
            // mover el nivel saca el silencio
            Change::Set(v) => {
                *level = (v.clamp(0.0, 1.0), false);
                Change::Set(level.0)
            }
            Change::Mute(on) => {
                level.1 = on;
                change
            }
        };
        (before != (percent(level.0), level.1)).then(|| s.on_level.clone().map(|f| (f, change))).flatten()
    });
    if let Some((f, change)) = notify {
        f(i, change);
    }
    unsafe { paint() };
}

// Una fila con nivel se silencia y el menú sigue abierto; otra cierra el menú con la elección.
fn choose(i: usize) {
    match level(i) {
        Some((_, silent)) => change(i, Change::Mute(!silent)),
        None => finish(Some(i)),
    }
}

// Windows manda WM_MOUSEMOVE con el puntero quieto (captura, repintado de la ventana): sin esto borra lo elegido con el teclado.
pub(crate) fn pointer_moved(last: &mut (i32, i32), now: (i32, i32)) -> bool {
    std::mem::replace(last, now) != now
}

// La posición del mensaje, no la actual: el hover y lo recordado salen del mismo punto.
pub(crate) fn message_pos() -> (i32, i32) {
    let p = unsafe { GetMessagePos() };
    ((p & 0xFFFF) as i16 as i32, (p >> 16) as i16 as i32)
}

pub(crate) fn cursor_pos() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe { let _ = GetCursorPos(&mut p); }
    (p.x, p.y)
}

fn enabled(i: usize) -> bool {
    ST.with(|s| s.borrow().as_ref().is_some_and(|s| s.rows.get(i).is_some_and(|r| r.enabled)))
}

fn row_under(lp: LPARAM) -> Option<usize> {
    let inside = ST.with(|s| s.borrow().as_ref().is_some_and(|s| !outside(lp, s.size)));
    row_from_y((lp.0 >> 16) as i16 as i32).filter(|_| inside)
}

// Fila elegible siguiente (o anterior), dando la vuelta y salteando las deshabilitadas.
fn next_row(rows: &[Row], from: Option<usize>, delta: i32) -> Option<usize> {
    let n = rows.len() as i32;
    let start = from.map_or(if delta > 0 { -1 } else { n }, |i| i as i32);
    (1..=n).map(|k| (start + delta * k).rem_euclid(n) as usize).find(|i| rows[*i].enabled)
}

// Fila cuyo riel está bajo el puntero: la línea de texto de arriba no arrastra.
fn rail_under(lp: LPARAM) -> Option<usize> {
    let i = row_under(lp).filter(|i| level(*i).is_some())?;
    ST.with(|s| {
        let s = s.borrow();
        let s = s.as_ref()?;
        let top = pad(s.scale) + header_h(&s.header, s.scale) + tops(&s.rows, s.scale)[i];
        ((lp.0 >> 16) as i16 as i32 >= top + px(LEVEL_LINE - 2, s.scale)).then_some(i)
    })
}

// El segundo clic del doble clic que abrió el menú cae sobre él con el puntero quieto: no elige nada.
fn stray_press() -> bool {
    let recent = |s: &St| s.born.elapsed().as_millis() < unsafe { GetDoubleClickTime() } as u128;
    ST.with(|s| s.borrow().as_ref().is_some_and(|s| recent(s) && still(s.opened_at, message_pos())))
}

fn still(from: (i32, i32), at: (i32, i32)) -> bool {
    (at.0 - from.0).abs() <= 4 && (at.1 - from.1).abs() <= 4
}

fn press(row: Option<usize>) {
    ST.with(|s| s.borrow_mut().as_mut().map(|s| s.pressed = row));
    unsafe { paint() };
}

fn step(delta: i32) {
    let next = ST.with(|s| {
        let s = s.borrow();
        let s = s.as_ref()?;
        next_row(&s.rows, s.hover, delta)
    });
    set_hover(next);
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_GETOBJECT {
        if let Some(r) = crate::accessibility::get_object(h, wp, lp) {
            return r;
        }
    }
    match m {
        WM_NCDESTROY => {
            crate::accessibility::destroy(h);
            DefWindowProcW(h, m, wp, lp)
        }
        crate::accessibility::WM_ACTION => {
            for (key, action) in crate::accessibility::actions(h, wp.0) {
                match (key.parse::<usize>(), action) {
                    (Ok(i), accesskit::Action::Click) if enabled(i) => choose(i),
                    (Ok(i), accesskit::Action::Focus) if enabled(i) => set_hover(Some(i)),
                    (Ok(i), accesskit::Action::Increment) => key_slide(i, VK_RIGHT.0),
                    (Ok(i), accesskit::Action::Decrement) => key_slide(i, VK_LEFT.0),
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE if ST.with(|s| s.borrow().as_ref().is_some_and(|s| s.dragging.is_some())) => {
            let row = ST.with(|s| s.borrow_mut().as_mut().and_then(|s| {
                s.cursor = message_pos();
                s.dragging
            }));
            if let Some(i) = row {
                slide(i, (lp.0 & 0xFFFF) as i16 as i32);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if !ST.with(|s| s.borrow_mut().as_mut().is_some_and(|s| pointer_moved(&mut s.cursor, message_pos()))) {
                return LRESULT(0);
            }
            let need = ST.with(|s| s.borrow_mut().as_mut().is_some_and(|s| !std::mem::replace(&mut s.tracking, true)));
            if need {
                let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 });
            }
            set_hover(row_under(lp));
            LRESULT(0)
        }
        WM_MOUSELEAVE_MSG => {
            ST.with(|s| s.borrow_mut().as_mut().map(|s| s.tracking = false));
            set_hover(None);
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN if stray_press() => LRESULT(0),
        WM_LBUTTONDOWN | WM_RBUTTONDOWN if ST.with(|s| s.borrow().as_ref().is_some_and(|s| outside(lp, s.size))) => {
            finish(None);
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            press(row_under(lp));
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if let Some(i) = rail_under(lp) {
                ST.with(|s| s.borrow_mut().as_mut().map(|s| s.dragging = Some(i)));
                SetCapture(h);
                slide(i, (lp.0 & 0xFFFF) as i16 as i32);
            } else {
                press(row_under(lp));
            }
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            if ST.with(|s| s.borrow_mut().as_mut().and_then(|s| s.dragging.take())).is_none() {
                let pressed = ST.with(|s| s.borrow_mut().as_mut().and_then(|s| s.pressed.take()));
                match row_under(lp) {
                    Some(row) if pressed == Some(row) => choose(row),
                    _ if pressed.is_some() => paint(),
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = (wp.0 >> 16) as i16 as i32;
            if let Some((i, (v, _))) = level_row().and_then(|i| Some((i, level(i)?))) {
                change(i, Change::Set(v + delta.signum() as f32 * 0.02));
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            match wp.0 as u16 {
                k if k == VK_ESCAPE.0 => finish(None),
                k if k == VK_DOWN.0 => step(1),
                k if k == VK_UP.0 => step(-1),
                k if (k == VK_HOME.0 || k == VK_END.0) && level_row().is_none() => {
                    set_hover(None);
                    step(if k == VK_HOME.0 { 1 } else { -1 });
                }
                k if k == VK_LEFT.0 || k == VK_RIGHT.0 || k == VK_HOME.0 || k == VK_END.0 => {
                    if let Some(i) = level_row() {
                        key_slide(i, k);
                    }
                }
                k if k == VK_RETURN.0 || k == VK_SPACE.0 => {
                    if let Some(i) = ST.with(|s| s.borrow().as_ref().and_then(|s| s.hover)) {
                        choose(i);
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_TIMER if wp.0 == T_OPEN => {
            present();
            if ST.with(|s| s.borrow().as_ref().is_none_or(|s| progress(s) >= 1.0)) {
                let _ = KillTimer(h, T_OPEN);
            }
            LRESULT(0)
        }
        WM_ACTIVATE if wp.0 & 0xFFFF == 0 => {
            finish(None);
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            finish(None);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_pointer_that_moved_takes_the_selection_from_the_keyboard() {
        let mut last = (10, 20);
        assert!(!pointer_moved(&mut last, (10, 20)));
        assert!(pointer_moved(&mut last, (11, 20)));
        assert!(!pointer_moved(&mut last, (11, 20)));
    }

    #[test]
    fn rows_map_from_the_pointer_and_skip_the_padding() {
        let tops = [0, 46, 76, 106];
        assert_eq!([-1, 0, 45, 46, 105, 106].map(|y| row_at(y, &tops)), [None, Some(0), Some(0), Some(1), Some(2), None]);
    }

    // Con dos dueños para un nombre, Windows se queda con el primero y la otra ventana corre el código equivocado.
    #[test]
    fn no_two_modules_share_a_window_class() {
        let mut owners = std::collections::HashMap::new();
        for file in std::fs::read_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")).unwrap().flatten() {
            let name = file.file_name().to_string_lossy().into_owned();
            if name.contains("tests") || !name.ends_with(".rs") {
                continue;
            }
            for literal in std::fs::read_to_string(file.path()).unwrap().split("w!(\"Winarchy").skip(1) {
                let class = literal.split('"').next().unwrap().to_string();
                assert_eq!(owners.entry(class.clone()).or_insert(name.clone()), &name, "Winarchy{class}");
            }
        }
        assert!(owners.len() > 10);
    }

    // Menú sobre una ventana que nunca se muestra, con el puntero lejos de donde se abrió.
    unsafe fn hidden(rows: Vec<Row>) -> HWND {
        let size = (200, tops(&rows, 1.0)[rows.len()] + 2 * pad(1.0));
        let hwnd = window((0, 0), size).unwrap();
        let at = message_pos();
        let state = St { hwnd, rows, header: None, on_level: None, dragging: None, hover: None, pressed: None, done: None, size, pos: (0, 0), theme: Theme::default(), scale: 1.0, born: std::time::Instant::now(), animate: false, tracking: false, cursor: at, opened_at: (i32::MAX / 2, 0) };
        ST.with(|s| *s.borrow_mut() = Some(state));
        paint();
        hwnd
    }

    unsafe fn close(hwnd: HWND) {
        ST.with(|s| s.borrow_mut().take());
        crate::surface::release(hwnd);
        let _ = DestroyWindow(hwnd);
    }

    unsafe fn send(hwnd: HWND, msg: u32, y: i32) -> Option<Option<usize>> {
        SendMessageW(hwnd, msg, WPARAM(0), LPARAM(((y << 16) | 40) as isize));
        ST.with(|s| s.borrow().as_ref().unwrap().done)
    }

    fn rows(n: usize) -> Vec<Row> {
        (0..n).map(|i| Row::from(format!("Row {i}"))).collect()
    }

    #[test]
    fn only_a_press_and_release_on_the_same_enabled_row_chooses_it() {
        unsafe {
            let mut list = rows(3);
            list[1].enabled = false;
            let h = hidden(list);
            let y = |i: i32| pad(1.0) + i * row_h(1.0) + 5;
            assert_eq!(send(h, WM_LBUTTONUP, y(0)), None);
            send(h, WM_LBUTTONDOWN, y(0));
            assert_eq!(send(h, WM_LBUTTONUP, y(2)), None);
            assert_eq!(send(h, WM_LBUTTONUP, y(0)), None);
            send(h, WM_LBUTTONDOWN, y(1));
            assert_eq!(send(h, WM_LBUTTONUP, y(1)), None);
            send(h, WM_LBUTTONDOWN, y(2));
            assert_eq!(send(h, WM_LBUTTONUP, y(2)), Some(Some(2)));
            close(h);
        }
        assert!(still((10, 10), (14, 6)) && !still((10, 10), (15, 10)));
    }

    #[test]
    fn the_keyboard_skips_disabled_rows() {
        let mut list = rows(4);
        list[0].enabled = false;
        list[2].enabled = false;
        assert_eq!((next_row(&list, None, 1), next_row(&list, None, -1)), (Some(1), Some(3)));
        assert_eq!((next_row(&list, Some(1), 1), next_row(&list, Some(3), 1), next_row(&list, Some(1), -1)), (Some(3), Some(1), Some(3)));
        list.iter_mut().for_each(|r| r.enabled = false);
        assert_eq!((next_row(&list, None, 1), next_row(&[], None, 1)), (None, None));
    }

    #[test]
    fn an_opening_frame_presents_what_was_drawn_without_drawing_again() {
        unsafe {
            let h = hidden(rows(2));
            crate::surface::poke(h, 0x1234_5678);
            SendMessageW(h, WM_TIMER, WPARAM(T_OPEN), LPARAM(0));
            assert_eq!(crate::surface::painted(h).unwrap().0[0], 0x1234_5678);
            set_hover(Some(1));
            assert_ne!(crate::surface::painted(h).unwrap().0[0], 0x1234_5678);
            close(h);
        }
    }

    fn slider(label: &str, v: f32, muted: bool) -> Row {
        Row { level: Some((v, muted)), ..label.to_string().into() }
    }

    unsafe fn with_levels(rows: Vec<Row>) -> (HWND, Rc<RefCell<Vec<(usize, Change)>>>) {
        let (h, seen) = (hidden(rows), Rc::new(RefCell::new(Vec::new())));
        let log = seen.clone();
        ST.with(|s| s.borrow_mut().as_mut().unwrap().on_level = Some(Rc::new(move |i, c| log.borrow_mut().push((i, c)))));
        (h, seen)
    }

    #[test]
    fn moving_a_level_clears_its_mute_and_leaves_the_other_rows_alone() {
        unsafe {
            let (h, _) = with_levels(vec![slider("Volume", 0.4, true), slider("Player", 0.4, true)]);
            key_slide(0, VK_RIGHT.0);
            assert!(matches!(level(0), Some((v, false)) if (v - 0.42).abs() < 0.001));
            assert_eq!(level(1), Some((0.4, true)));
            close(h);
        }
    }

    #[test]
    fn two_rows_taken_to_the_same_value_are_both_reported() {
        unsafe {
            let (h, seen) = with_levels(vec![slider("Volume", 0.4, false), slider("Player", 0.6, false)]);
            change(0, Change::Set(0.5));
            change(1, Change::Set(0.5));
            change(1, Change::Set(0.501));
            assert_eq!(*seen.borrow(), [(0, Change::Set(0.5)), (1, Change::Set(0.5))]);
            close(h);
        }
    }

    #[test]
    fn arrows_and_enter_act_on_the_chosen_level_and_on_the_first_one_by_default() {
        unsafe {
            let (h, seen) = with_levels(vec![slider("Volume", 0.4, false), slider("Player", 0.6, false), "Settings".to_string().into()]);
            let key = |k: u16| SendMessageW(h, WM_KEYDOWN, WPARAM(k as usize), LPARAM(0));
            key(VK_END.0);
            set_hover(Some(1));
            key(VK_HOME.0);
            key(VK_RETURN.0);
            set_hover(Some(2));
            key(VK_HOME.0);
            assert_eq!(*seen.borrow(), [(0, Change::Set(1.0)), (1, Change::Set(0.0)), (1, Change::Mute(true)), (0, Change::Set(0.0))]);
            assert_eq!(ST.with(|s| s.borrow().as_ref().unwrap().done), None);
            key(VK_RETURN.0);
            assert_eq!(ST.with(|s| s.borrow().as_ref().unwrap().done), Some(Some(2)));
            close(h);
        }
    }

    #[test]
    fn the_rail_drags_its_own_row_and_the_text_above_it_mutes() {
        unsafe {
            let (h, seen) = with_levels(vec![slider("Volume", 0.4, false), slider("Player", 0.6, false)]);
            let top = pad(1.0) + height(&slider("", 0.0, false), 1.0);
            send(h, WM_LBUTTONDOWN, top + 6);
            send(h, WM_LBUTTONUP, top + 6);
            send(h, WM_LBUTTONDOWN, top + LEVEL_LINE + 6);
            assert_eq!(ST.with(|s| s.borrow().as_ref().unwrap().dragging), Some(1));
            assert_eq!(send(h, WM_LBUTTONUP, top + LEVEL_LINE + 6), None);
            let expected = slider_value(40, 200, 14);
            assert_eq!(*seen.borrow(), [(1, Change::Mute(true)), (1, Change::Set(expected))]);
            close(h);
        }
    }

    // Vista previa a disco del panel de volumen con el theme real: `cargo test render_preview -- --ignored`.
    #[test]
    #[ignore]
    fn render_preview() {
        let theme = Theme::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../config/shell/theme.json")).unwrap_or_default();
        let mut rows = ["Speakers (Realtek Audio)", "HDMI (Monitor)"].map(|l| Row { current: Some(l.starts_with('S')), ..l.to_string().into() }).to_vec();
        rows.push(Row { divider: true, ..slider("Volume", 0.42, false) });
        rows.extend([Row { divider: true, ..slider("Spotify", 0.8, true) }, slider("Google Chrome", 1.0, false)]);
        rows.extend(["Sound settings", "Volume mixer", "Mute", "Display settings"].map(|l| Row { divider: l == "Sound settings", enabled: l != "Mute", ..l.to_string().into() }));
        rows.push("A very long window title ".repeat(8).into());
        let header = None;
        let scale = 2.0;
        let (w, h) = (px(300, scale), tops(&rows, scale)[rows.len()] + 2 * pad(scale));
        let mut buf = vec![0u32; (w * h) as usize];
        let skin = unsafe { crate::skin::Skin::of(&theme, HWND::default(), R { x: 0, y: 0, w, h }, scale, crate::skin::Backdrop::Popup) };
        unsafe { compose(&mut buf, w, h, &header, &rows, Some(1), false, &theme, scale, &skin) };
        let mut bmp = Vec::new();
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&((54 + w * h * 4) as u32).to_le_bytes());
        bmp.extend_from_slice(&[0; 4]);
        bmp.extend_from_slice(&54u32.to_le_bytes());
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&w.to_le_bytes());
        bmp.extend_from_slice(&(-h).to_le_bytes());
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&32u16.to_le_bytes());
        bmp.extend_from_slice(&[0; 24]);
        for p in &buf {
            let a = (p >> 24) & 255;
            let over = |c: u32| ((c & 255) + (40 * (255 - a)) / 255).min(255);
            bmp.extend_from_slice(&[over(*p) as u8, over(*p >> 8) as u8, over(*p >> 16) as u8, 255]);
        }
        std::fs::write(std::env::temp_dir().join("winarchy-menu.bmp"), bmp).unwrap();
    }

    #[test]
    fn screen_readers_see_the_slider_and_one_item_per_row() {
        let mut rows = [slider("Volume", 0.42, true), Row { current: Some(true), ..Row::from("Speakers".to_string()) }, Row::from("Mixer".to_string())];
        let nodes = accessible_nodes(&None, &rows, 200, 1.0);
        assert_eq!(nodes.iter().map(|(_, n)| n.role()).collect::<Vec<_>>(), [accesskit::Role::Slider, accesskit::Role::MenuItemRadio, accesskit::Role::MenuItem]);
        assert_eq!(nodes[0].1.numeric_value(), Some(42.0));
        assert!(nodes[0].1.label().unwrap().starts_with("Volume · "));
        assert_eq!(nodes[1].1.toggled(), Some(accesskit::Toggled::True));
        // los límites coinciden con el hit-test del mouse
        let b = nodes[2].1.bounds().unwrap();
        assert_eq!(row_at(b.y0 as i32 - pad(1.0), &tops(&rows, 1.0)), Some(2));
        rows[2].enabled = false;
        let nodes = accessible_nodes(&None, &rows, 200, 1.0);
        assert_eq!(nodes.iter().map(|(_, n)| n.is_disabled()).collect::<Vec<_>>(), [false, false, true]);
    }

    #[test]
    fn a_click_outside_the_captured_menu_is_detected() {
        let at = |x: i32, y: i32| LPARAM(((y as i16 as u16 as isize) << 16) | (x as i16 as u16 as isize));
        assert!(!outside(at(10, 10), (200, 100)));
        assert!(outside(at(-1, 10), (200, 100)));
        assert!(outside(at(10, 100), (200, 100)));
        assert!(outside(at(300, 10), (200, 100)));
    }

    #[test]
    fn the_slider_maps_the_pointer_to_zero_one_inside_the_rail() {
        assert_eq!(slider_value(0, 200, 14), 0.0);
        assert_eq!(slider_value(100, 200, 14), 0.5);
        assert_eq!(slider_value(900, 200, 14), 1.0);
    }

    #[test]
    fn the_menu_sticks_to_the_anchor_and_stays_on_the_monitor() {
        let mon = (0, 0, 1000, 800);
        assert_eq!(place((100, 400), (200, 120), Anchor::BottomLeft, mon), (100, 280));
        assert_eq!(place((100, 400), (200, 120), Anchor::BottomRight, mon), (0, 280));
        assert_eq!(place((990, 50), (200, 120), Anchor::BottomLeft, mon), (800, 0));
    }
}
