// Menú contextual propio y modal: reemplaza al TrackPopupMenu del sistema para que todos los menús lleven el theme, el movimiento y el teclado del dock.
use crate::dock::{draw_text, ease, fill_round_a, motion_enabled};
use crate::layout::{px, R};
use crate::theme::{highlight, rgb, Theme};
use std::cell::RefCell;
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

// Cabecera opcional sobre las filas: una línea de estado, o un deslizador (etiqueta, valor 0..1, silenciado) cuyo cambio se informa por `on_slide`.
#[derive(Clone)]
pub enum Header {
    None,
    Text(String),
    Slider(String, f32, bool),
}

#[derive(Clone)]
pub struct Row {
    pub label: String,
    pub enabled: bool,
    // línea fina arriba de la fila: empieza otro grupo
    pub divider: bool,
}

impl From<String> for Row {
    fn from(label: String) -> Row {
        Row { label, enabled: true, divider: false }
    }
}

// Medidas que comparte con el menú del dock (DIP).
pub(crate) const ROW: i32 = 32;
pub(crate) const MIN_W: i32 = 150;
pub(crate) const MAX_W: i32 = 360;

const T_OPEN: usize = 1;
static LAST_PCT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

struct St {
    hwnd: HWND,
    rows: Vec<Row>,
    header: Header,
    on_slide: Option<fn(f32)>,
    dragging: bool,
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

fn header_h(h: &Header, scale: f32) -> i32 {
    match h {
        Header::None => 0,
        Header::Text(_) => px(30, scale),
        Header::Slider(..) => px(58, scale),
    }
}

// Valor 0..1 del deslizador para una x del cliente; el riel va de `padx` a `w - padx`.
pub fn slider_value(x: i32, w: i32, padx: i32) -> f32 {
    ((x - padx) as f32 / (w - 2 * padx).max(1) as f32).clamp(0.0, 1.0)
}

// Fila bajo `y` (relativo a la ventana), o None en el relleno.
pub fn row_at(y: i32, pad: i32, row: i32, n: usize) -> Option<usize> {
    let r = y - pad;
    (r >= 0 && r < row * n as i32).then_some((r / row) as usize)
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
    let widths = rows.iter().map(|r| crate::dock::text_width(&r.label, &theme.font_family, scale, font_px(theme), crate::text::BOLD) + 2 * px(14, scale));
    widths.fold(px(MIN_W, scale), i32::max)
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
    pick_with(Header::None, None, &rows, at, anchor, theme, scale)
}

pub unsafe fn pick_with(header: Header, on_slide: Option<fn(f32)>, rows: &[Row], at: (i32, i32), anchor: Anchor, theme: &Theme, scale: f32) -> Option<usize> {
    if (rows.is_empty() && matches!(header, Header::None)) || ST.with(|s| s.borrow().is_some()) {
        return None;
    }
    let (row, pad) = (row_h(scale), pad(scale));
    let width = if matches!(header, Header::Slider(..)) { measure(rows, theme, scale).max(px(240, scale)) } else { measure(rows, theme, scale) };
    let size = (width.min(px(MAX_W, scale)), header_h(&header, scale) + row * rows.len() as i32 + 2 * pad);
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let hmon = MonitorFromPoint(POINT { x: at.0, y: at.1 }, MONITOR_DEFAULTTONEAREST);
    let _ = GetMonitorInfoW(hmon, &mut mi);
    let r = mi.rcMonitor;
    let pos = place(at, size, anchor, (r.left, r.top, r.right, r.bottom));
    let hwnd = window(pos, size)?;
    crate::accessibility::create(hwnd, A11Y_LABEL, accesskit::Role::Menu);
    let animate = motion_enabled(theme);
    let cursor = cursor_pos();
    ST.with(|s| *s.borrow_mut() = Some(St { hwnd, rows: rows.to_vec(), header, on_slide, dragging: false, hover: None, pressed: None, done: None, size, pos, theme: theme.clone(), scale, born: std::time::Instant::now(), animate, tracking: false, cursor, opened_at: cursor }));
    paint();
    if animate {
        SetTimer(hwnd, T_OPEN, 16, None);
    }
    let _ = ShowWindow(hwnd, SW_SHOW);
    let _ = SetForegroundWindow(hwnd);
    let _ = SetFocus(hwnd);
    crate::accessibility::focus(hwnd, true);
    SetCapture(hwnd);
    LAST_PCT.store(-1, std::sync::atomic::Ordering::Relaxed);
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

unsafe fn compose(buf: &mut [u32], w: i32, h: i32, header: &Header, rows: &[Row], hover: Option<usize>, pressed: bool, theme: &Theme, scale: f32) {
    buf.fill(0);
    let (bg, fg, accent) = (rgb(&theme.background), rgb(&theme.foreground), rgb(&theme.accent));
    fill_round_a(buf, w, h, R { x: 0, y: 0, w, h }, px(12, scale), bg, 0.97);
    let (row, pad, padx) = (row_h(scale), pad(scale), px(14, scale));
    let top = pad + header_h(header, scale);
    let muted = rgb(&theme.muted);
    match header {
        Header::None => {}
        Header::Text(t) => draw_text(buf, w, h, R { x: padx, y: pad, w: w - 2 * padx, h: px(24, scale) }, t, &theme.font_family, scale, muted, font_px(theme), DT_LEFT),
        Header::Slider(label, v, silent) => {
            let tint = if *silent { muted } else { accent };
            let line = R { x: padx, y: pad, w: w - 2 * padx, h: px(28, scale) };
            draw_text(buf, w, h, R { w: line.w - px(48, scale), ..line }, label, &theme.font_family, scale, fg, font_px(theme), DT_LEFT);
            draw_text(buf, w, h, line, &format!("{}%", (v * 100.0).round() as i32), &theme.font_family, scale, if *silent { muted } else { fg }, font_px(theme), DT_RIGHT);
            let (track_h, knob) = (px(6, scale), px(18, scale));
            let cy = pad + px(28, scale) + px(14, scale);
            let rail = R { x: padx, y: cy - track_h / 2, w: w - 2 * padx, h: track_h };
            fill_round_a(buf, w, h, rail, track_h / 2, fg, 0.30);
            let fill_w = ((rail.w as f32) * v).round() as i32;
            if fill_w > 0 {
                fill_round_a(buf, w, h, R { w: fill_w.max(track_h), ..rail }, track_h / 2, tint, 1.0);
            }
            fill_round_a(buf, w, h, R { x: padx + fill_w - knob / 2, y: cy - knob / 2, w: knob, h: knob }, knob / 2, fg, 1.0);
        }
    }
    if let Some(i) = hover {
        let inset = px(5, scale);
        fill_round_a(buf, w, h, R { x: inset, y: top + i as i32 * row, w: w - 2 * inset, h: row }, px(8, scale), accent, highlight(accent, bg, fg) * if pressed { 0.6 } else { 1.0 });
    }
    for (i, r) in rows.iter().enumerate() {
        let y = top + i as i32 * row;
        if r.divider {
            fill_round_a(buf, w, h, R { x: padx, y, w: w - 2 * padx, h: px(1, scale) }, 0, fg, 0.18);
        }
        draw_text(buf, w, h, R { x: padx, y, w: w - 2 * padx, h: row }, &r.label, &theme.font_family, scale, if r.enabled { fg } else { muted }, font_px(theme), DT_LEFT);
    }
}

// Árbol UIA: el deslizador como control propio y cada fila como elemento de menú con su índice por clave.
fn accessible_nodes(header: &Header, rows: &[Row], width: i32, scale: f32) -> Vec<(String, accesskit::Node)> {
    let (row, pad) = (row_h(scale), pad(scale));
    let rect = |y: i32, h: i32| accesskit::Rect::new(0.0, y as f64, width as f64, (y + h) as f64);
    let mut nodes = Vec::new();
    if let Header::Slider(label, v, silent) = header {
        let mut node = accesskit::Node::new(accesskit::Role::Slider);
        node.set_label(if *silent { format!("{label} · {}", crate::i18n::t(crate::i18n::K::MuteValue)) } else { label.clone() });
        node.set_numeric_value((*v as f64 * 100.0).round());
        node.set_min_numeric_value(0.0);
        node.set_max_numeric_value(100.0);
        node.set_bounds(rect(pad, header_h(header, scale)));
        node.add_action(accesskit::Action::Increment);
        node.add_action(accesskit::Action::Decrement);
        nodes.push(("slider".to_string(), node));
    }
    for (i, r) in rows.iter().enumerate() {
        let mut node = accesskit::Node::new(accesskit::Role::MenuItem);
        node.set_label(r.label.clone());
        node.set_bounds(rect(pad + header_h(header, scale) + row * i as i32, row));
        if r.enabled {
            node.add_action(accesskit::Action::Click);
            node.add_action(accesskit::Action::Focus);
        } else {
            node.set_disabled();
        }
        nodes.push((i.to_string(), node));
    }
    nodes
}

const A11Y_LABEL: &str = "Winarchy menu";

unsafe fn paint() {
    let Some((hwnd, rows, header, hover, pressed, (w, h), theme, scale)) = ST.with(|s| s.borrow().as_ref().map(|s| (s.hwnd, s.rows.clone(), s.header.clone(), s.hover, s.pressed, s.size, s.theme.clone(), s.scale))) else { return };
    let focus = hover.map(|i| i.to_string());
    crate::accessibility::publish(hwnd, A11Y_LABEL, (w, h), accessible_nodes(&header, &rows, w, scale), focus.as_deref());
    let Some(mut kept) = crate::surface::frame(hwnd, (w, h)) else { return };
    compose(kept.pixels(), w, h, &header, &rows, hover, pressed.is_some(), &theme, scale);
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
    ST.with(|s| s.borrow().as_ref().and_then(|s| row_at(y - header_h(&s.header, s.scale), pad(s.scale), row_h(s.scale), s.rows.len()).filter(|i| s.rows[*i].enabled)))
}

// ←/→ mueven 2 puntos (10 con Mayús), Inicio/Fin van a los extremos.
fn key_slide(k: u16) {
    let cur = ST.with(|s| s.borrow().as_ref().and_then(|s| if let Header::Slider(_, v, _) = s.header { Some(v) } else { None }));
    let Some(v) = cur else { return };
    let step = if unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0 { 0.10 } else { 0.02 };
    let next = match k {
        k if k == VK_LEFT.0 => v - step,
        k if k == VK_RIGHT.0 => v + step,
        k if k == VK_HOME.0 => 0.0,
        _ => 1.0,
    };
    apply_slide(next.clamp(0.0, 1.0));
}

// Con el mouse capturado, un clic fuera del menú llega acá con coordenadas negativas o mayores que el tamaño.
fn outside(lp: LPARAM, size: (i32, i32)) -> bool {
    let (x, y) = ((lp.0 & 0xFFFF) as i16 as i32, (lp.0 >> 16) as i16 as i32);
    x < 0 || y < 0 || x >= size.0 || y >= size.1
}

fn slide(x: i32) {
    let v = ST.with(|s| s.borrow().as_ref().map(|s| slider_value(x, s.size.0, px(14, s.scale))));
    if let Some(v) = v {
        apply_slide(v);
    }
}

fn apply_slide(v: f32) {
    let cb = ST.with(|s| {
        let mut s = s.borrow_mut();
        let s = s.as_mut()?;
        if let Header::Slider(label, ..) = &s.header {
            // mover el nivel saca el silencio
            s.header = Header::Slider(label.clone(), v, false);
        }
        s.on_slide
    });
    let pct = (v * 100.0).round() as i32;
    if let Some(f) = cb {
        if LAST_PCT.swap(pct, std::sync::atomic::Ordering::Relaxed) != pct {
            f(v);
        }
    }
    unsafe { paint() };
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

fn has_slider() -> bool {
    ST.with(|s| s.borrow().as_ref().is_some_and(|s| matches!(s.header, Header::Slider(..))))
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
    let y = (lp.0 >> 16) as i16 as i32;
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
                    (Ok(i), accesskit::Action::Click) if enabled(i) => finish(Some(i)),
                    (Ok(i), accesskit::Action::Focus) if enabled(i) => set_hover(Some(i)),
                    (Err(_), accesskit::Action::Increment) => key_slide(VK_RIGHT.0),
                    (Err(_), accesskit::Action::Decrement) => key_slide(VK_LEFT.0),
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE if ST.with(|s| s.borrow().as_ref().is_some_and(|s| s.dragging)) => {
            ST.with(|s| s.borrow_mut().as_mut().map(|s| s.cursor = message_pos()));
            slide((lp.0 & 0xFFFF) as i16 as i32);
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
            let on_slider = ST.with(|s| s.borrow().as_ref().is_some_and(|s| matches!(s.header, Header::Slider(..)) && y >= pad(s.scale) + px(20, s.scale) && y < header_h(&s.header, s.scale) + pad(s.scale)));
            if on_slider {
                ST.with(|s| s.borrow_mut().as_mut().map(|s| s.dragging = true));
                SetCapture(h);
                slide((lp.0 & 0xFFFF) as i16 as i32);
            } else {
                press(row_under(lp));
            }
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            if !ST.with(|s| s.borrow_mut().as_mut().is_some_and(|s| std::mem::replace(&mut s.dragging, false))) {
                let pressed = ST.with(|s| s.borrow_mut().as_mut().and_then(|s| s.pressed.take()));
                match row_under(lp) {
                    Some(row) if pressed == Some(row) => finish(Some(row)),
                    _ if pressed.is_some() => paint(),
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = (wp.0 >> 16) as i16 as i32;
            let cur = ST.with(|s| s.borrow().as_ref().and_then(|s| if let Header::Slider(_, v, _) = s.header { Some(v) } else { None }));
            if let Some(v) = cur {
                apply_slide((v + delta.signum() as f32 * 0.02).clamp(0.0, 1.0));
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            match wp.0 as u16 {
                k if k == VK_ESCAPE.0 => finish(None),
                k if k == VK_DOWN.0 => step(1),
                k if k == VK_UP.0 => step(-1),
                k if (k == VK_HOME.0 || k == VK_END.0) && !has_slider() => {
                    set_hover(None);
                    step(if k == VK_HOME.0 { 1 } else { -1 });
                }
                k if k == VK_LEFT.0 || k == VK_RIGHT.0 || k == VK_HOME.0 || k == VK_END.0 => key_slide(k),
                k if k == VK_RETURN.0 || k == VK_SPACE.0 => {
                    if let Some(i) = ST.with(|s| s.borrow().as_ref().and_then(|s| s.hover)) {
                        finish(Some(i));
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
        assert_eq!(row_at(5, 6, 30, 3), None);
        assert_eq!(row_at(6, 6, 30, 3), Some(0));
        assert_eq!(row_at(6 + 59, 6, 30, 3), Some(1));
        assert_eq!(row_at(6 + 90, 6, 30, 3), None);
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
    unsafe fn hidden(rows: Vec<Row>, header: Header) -> HWND {
        let size = (200, header_h(&header, 1.0) + row_h(1.0) * rows.len() as i32 + 2 * pad(1.0));
        let hwnd = window((0, 0), size).unwrap();
        let at = message_pos();
        let state = St { hwnd, rows, header, on_slide: None, dragging: false, hover: None, pressed: None, done: None, size, pos: (0, 0), theme: Theme::default(), scale: 1.0, born: std::time::Instant::now(), animate: false, tracking: false, cursor: at, opened_at: (i32::MAX / 2, 0) };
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
            let h = hidden(list, Header::None);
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
            let h = hidden(rows(2), Header::None);
            crate::surface::poke(h, 0x1234_5678);
            SendMessageW(h, WM_TIMER, WPARAM(T_OPEN), LPARAM(0));
            assert_eq!(crate::surface::painted(h).unwrap().0[0], 0x1234_5678);
            set_hover(Some(1));
            assert_ne!(crate::surface::painted(h).unwrap().0[0], 0x1234_5678);
            close(h);
        }
    }

    #[test]
    fn moving_the_slider_clears_the_muted_look() {
        unsafe {
            let h = hidden(Vec::new(), Header::Slider("Volume".into(), 0.4, true));
            key_slide(VK_RIGHT.0);
            let header = ST.with(|s| s.borrow().as_ref().unwrap().header.clone());
            assert!(matches!(header, Header::Slider(_, v, false) if (v - 0.42).abs() < 0.001));
            close(h);
        }
    }

    // Vista previa a disco del panel de volumen con el theme real: `cargo test render_preview -- --ignored`.
    #[test]
    #[ignore]
    fn render_preview() {
        let theme = Theme::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../config/shell/theme.json")).unwrap_or_default();
        let mut rows = ["Sound settings", "Volume mixer", "Mute", "Display settings"].map(|l| Row::from(l.to_string())).to_vec();
        rows[2].enabled = false;
        rows[3].divider = true;
        rows.push("A very long window title ".repeat(8).into());
        let header = Header::Slider("Volume".into(), 0.42, true);
        let scale = 2.0;
        let (w, h) = (px(240, scale), header_h(&header, scale) + row_h(scale) * rows.len() as i32 + 2 * pad(scale));
        let mut buf = vec![0u32; (w * h) as usize];
        unsafe { compose(&mut buf, w, h, &header, &rows, Some(1), false, &theme, scale) };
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
        let mut rows = [Row::from("Mute".to_string()), Row::from("Mixer".to_string())];
        let nodes = accessible_nodes(&Header::Slider("Volume".into(), 0.42, false), &rows, 200, 1.0);
        assert_eq!(nodes.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["slider", "0", "1"]);
        assert_eq!(nodes[0].1.numeric_value(), Some(42.0));
        assert_eq!(nodes[2].1.label(), Some("Mixer"));
        // los límites coinciden con el hit-test del mouse
        let b = nodes[2].1.bounds().unwrap();
        assert_eq!(row_at(b.y0 as i32 - header_h(&Header::Slider(String::new(), 0.0, false), 1.0), pad(1.0), row_h(1.0), 2), Some(1));
        rows[1].enabled = false;
        let nodes = accessible_nodes(&Header::None, &rows, 200, 1.0);
        assert_eq!(nodes.iter().map(|(_, n)| n.is_disabled()).collect::<Vec<_>>(), [false, true]);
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
