// Un botón que se suelta sin haberse apretado sobre la misma ventana no es un clic: una superficie que apareció bajo el puntero, o el final de un arrastre ajeno.
use std::cell::Cell;
use windows::Win32::UI::WindowsAndMessaging::*;

const BUTTONS: [(u32, u32, u32, usize); 3] = [
    (WM_LBUTTONDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONUP, 0x01),
    (WM_RBUTTONDOWN, WM_RBUTTONDBLCLK, WM_RBUTTONUP, 0x02),
    (WM_MBUTTONDOWN, WM_MBUTTONDBLCLK, WM_MBUTTONUP, 0x10),
];

thread_local! {
    static DOWN: Cell<[isize; 3]> = const { Cell::new([0; 3]) };
}

/// Si el mensaje se entrega; los bucles de mensajes lo consultan antes de despachar.
pub fn genuine(msg: &MSG) -> bool {
    let mut down = DOWN.get();
    let hwnd = msg.hwnd.0 as isize;
    let mut deliver = true;
    for (slot, (press, double, release, held)) in down.iter_mut().zip(BUTTONS) {
        match msg.message {
            m if m == press || m == double => *slot = hwnd,
            m if m == release => deliver = std::mem::take(slot) == hwnd,
            // se soltó fuera de las ventanas de este hilo
            WM_MOUSEMOVE if msg.wParam.0 & held == 0 => *slot = 0,
            _ => {}
        }
    }
    DOWN.set(down);
    deliver
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{HWND, WPARAM};

    fn deliver(hwnd: isize, message: u32, held: usize) -> bool {
        genuine(&MSG { hwnd: HWND(hwnd as *mut _), message, wParam: WPARAM(held), ..Default::default() })
    }

    #[test]
    fn a_release_reaches_only_the_window_that_was_pressed() {
        assert!(!deliver(1, WM_LBUTTONUP, 0));
        assert!(deliver(1, WM_LBUTTONDOWN, 1) && deliver(1, WM_LBUTTONUP, 0));
        assert!(!deliver(1, WM_LBUTTONUP, 0));
        assert!(deliver(1, WM_LBUTTONDBLCLK, 1) && deliver(1, WM_LBUTTONUP, 0));
        assert!(deliver(1, WM_LBUTTONDOWN, 1) && !deliver(2, WM_LBUTTONUP, 0));
    }

    #[test]
    fn buttons_are_independent_and_a_release_elsewhere_forgets_the_press() {
        assert!(deliver(1, WM_LBUTTONDOWN, 1) && !deliver(1, WM_RBUTTONUP, 1));
        assert!(deliver(1, WM_MOUSEMOVE, 1) && deliver(1, WM_LBUTTONUP, 0));
        assert!(deliver(1, WM_RBUTTONDOWN, 2) && deliver(1, WM_MOUSEMOVE, 0) && !deliver(1, WM_RBUTTONUP, 0));
        assert!(deliver(1, WM_KEYDOWN, 0));
    }
}
