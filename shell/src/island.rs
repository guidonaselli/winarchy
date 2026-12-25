// Cuándo la isla es píldora, línea o avisa a pantalla completa.
use crate::apps::Rect;
use std::path::Path;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const LINE_W_DIP: i32 = 120;
pub const LINE_H_DIP: i32 = 4;
const NOTICE_LEAD_MIN: i64 = 5;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Mode {
    #[default]
    Dynamic,
    Fixed,
}

pub fn mode(state_dir: &Path) -> Mode {
    match std::fs::read_to_string(state_dir.join("island")) {
        Ok(s) if s.trim() == "fixed" => Mode::Fixed,
        _ => Mode::Dynamic,
    }
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Under {
    #[default]
    Nothing,
    Window,
    Maximized,
}

// Fija solo cede ante una maximizada, que ignora la franja que komorebi reserva.
pub fn is_line(mode: Mode, under: Under, in_use: bool) -> bool {
    !in_use && match mode {
        Mode::Dynamic => under != Under::Nothing,
        Mode::Fixed => under == Under::Maximized,
    }
}

pub struct Top {
    pub rect: Rect,
    // visible, sin minimizar ni cloaked, ajena y que no sea escritorio, barra u overlay
    pub counts: bool,
    pub zoomed: bool,
}

pub fn under_of(windows: impl IntoIterator<Item = Top>, pill: Rect) -> Under {
    let mut under = Under::Nothing;
    for w in windows {
        let (l, t, r, b) = w.rect;
        if w.counts && l < pill.2 && r > pill.0 && t < pill.3 && b > pill.1 {
            if w.zoomed {
                return Under::Maximized;
            }
            under = Under::Window;
        }
    }
    under
}

// Ninguna de estas consultas manda mensajes: una ventana colgada no frena el hilo de interfaz.
unsafe fn top(h: HWND) -> Top {
    let mut rc = RECT::default();
    let mut counts = IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() && GetWindowRect(h, &mut rc).is_ok();
    if counts {
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        let (mut pid, mut cloaked) = (0u32, 0u32);
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4);
        let mut cls = [0u16; 64];
        let n = GetClassNameW(h, &mut cls).max(0) as usize;
        let class = String::from_utf16_lossy(&cls[..n]);
        counts = pid != std::process::id()
            && cloaked == 0
            && ex & (WS_EX_TRANSPARENT.0 | WS_EX_TOOLWINDOW.0) == 0
            && h != GetShellWindow()
            && !matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "WinarchyDesktopWallpaper");
    }
    Top { rect: (rc.left, rc.top, rc.right, rc.bottom), counts, zoomed: counts && IsZoomed(h).as_bool() }
}

unsafe extern "system" fn collect(h: HWND, data: LPARAM) -> BOOL {
    (*(data.0 as *mut Vec<HWND>)).push(h);
    BOOL(1)
}

pub fn under(pill: Rect) -> Under {
    let mut all: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize));
        let home = MonitorFromPoint(POINT { x: (pill.0 + pill.2) / 2, y: pill.1 }, MONITOR_DEFAULTTONEAREST);
        under_of(
            all.into_iter().map(|h| {
                let w = top(h);
                // el marco de una maximizada en el monitor de arriba asoma unos px en este
                let counts = w.counts && (!w.zoomed || MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) == home);
                Top { counts, ..w }
            }),
            pill,
        )
    }
}

static TARGET: AtomicIsize = AtomicIsize::new(0);
static MESSAGE: AtomicU32 = AtomicU32::new(0);

// Foco, fin de movimiento y minimizado avisan a `target`; el resto lo cubre el tick de 1 s.
pub fn watch(target: HWND, message: u32) {
    TARGET.store(target.0 as isize, Ordering::Relaxed);
    MESSAGE.store(message, Ordering::Relaxed);
    for (from, to) in [(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND), (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND)] {
        unsafe { SetWinEventHook(from, to, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS) };
    }
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    let _ = PostMessageW(HWND(TARGET.load(Ordering::Relaxed) as *mut _), MESSAGE.load(Ordering::Relaxed), WPARAM(0), LPARAM(0));
}

// Inicio de la reunión de la que corresponde avisar: faltan 5 min o menos y no se avisó todavía.
pub fn notice_due(events: &[crate::ics::Event], now: i64, told: &[i64]) -> Option<i64> {
    events.iter().filter(|e| !e.all_day && e.start > now && e.start <= now + NOTICE_LEAD_MIN && !told.contains(&e.start)).map(|e| e.start).min()
}

// Con un juego registrado o No molestar no se interrumpe la pantalla completa.
pub fn may_interrupt(state_dir: &Path, enabled: bool) -> bool {
    enabled && !state_dir.join("game-mode.flag").exists() && !state_dir.join("notifications-quiet").exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PILL: Rect = (860, 0, 1060, 30);

    fn win(rect: Rect) -> Top {
        Top { rect, counts: true, zoomed: false }
    }

    #[test]
    fn the_pill_shrinks_only_over_a_window_with_nothing_to_show() {
        assert!(!is_line(Mode::Dynamic, Under::Nothing, false));
        assert!(is_line(Mode::Dynamic, Under::Window, false));
        assert!(is_line(Mode::Dynamic, Under::Maximized, false));
        assert!(!is_line(Mode::Dynamic, Under::Maximized, true));
        assert!(!is_line(Mode::Fixed, Under::Window, false));
        assert!(is_line(Mode::Fixed, Under::Maximized, false));
        assert!(!is_line(Mode::Fixed, Under::Maximized, true));
    }

    #[test]
    fn only_a_counting_window_that_touches_the_pill_is_under_it() {
        assert_eq!(under_of([], PILL), Under::Nothing);
        assert_eq!(under_of([win((0, 40, 1920, 1080)), win((1060, 0, 1920, 500))], PILL), Under::Nothing);
        assert_eq!(under_of([Top { counts: false, ..win((0, 0, 1920, 1080)) }], PILL), Under::Nothing);
        assert_eq!(under_of([win((0, 0, 900, 500))], PILL), Under::Window);
        assert_eq!(under_of([win((0, 0, 900, 500)), Top { zoomed: true, ..win((-8, -8, 1928, 1040)) }], PILL), Under::Maximized);
    }

    #[test]
    fn the_mode_is_dynamic_unless_the_file_says_fixed() {
        let dir = std::env::temp_dir().join("ws-island-mode");
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::fs::remove_file(dir.join("island"));
        assert_eq!(mode(&dir), Mode::Dynamic);
        std::fs::write(dir.join("island"), "fixed\r\n").unwrap();
        assert_eq!(mode(&dir), Mode::Fixed);
        std::fs::write(dir.join("island"), "other").unwrap();
        assert_eq!(mode(&dir), Mode::Dynamic);
    }

    #[test]
    fn a_meeting_is_announced_once_and_only_when_close() {
        let ev = |start, all_day| crate::ics::Event { start, end: start + 30, all_day, title: "x".into(), join: None };
        assert_eq!(notice_due(&[ev(106, false)], 100, &[]), None);
        assert_eq!(notice_due(&[ev(105, false)], 100, &[]), Some(105));
        assert_eq!(notice_due(&[ev(105, false)], 100, &[105]), None);
        assert_eq!(notice_due(&[ev(105, false), ev(103, false)], 100, &[]), Some(103));
        assert_eq!(notice_due(&[ev(105, false), ev(103, false)], 100, &[103]), Some(105));
        assert_eq!(notice_due(&[ev(105, false), ev(103, false)], 100, &[103, 105]), None);
        // agregada después del aviso y empieza antes que la ya avisada
        assert_eq!(notice_due(&[ev(105, false), ev(103, false)], 100, &[105]), Some(103));
        assert_eq!(notice_due(&[ev(100, false), ev(103, true)], 100, &[]), None);
    }

    #[test]
    fn game_mode_do_not_disturb_and_the_setting_silence_the_notice() {
        let dir = std::env::temp_dir().join("ws-island-notice");
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::fs::remove_file(dir.join("game-mode.flag"));
        let _ = std::fs::remove_file(dir.join("notifications-quiet"));
        assert!(may_interrupt(&dir, true));
        assert!(!may_interrupt(&dir, false));
        for flag in ["game-mode.flag", "notifications-quiet"] {
            std::fs::write(dir.join(flag), "").unwrap();
            assert!(!may_interrupt(&dir, true));
            std::fs::remove_file(dir.join(flag)).unwrap();
        }
    }
}
