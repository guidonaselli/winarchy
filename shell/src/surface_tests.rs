use super::*;
use windows::Win32::System::Threading::{GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS};

fn window(id: isize) -> HWND {
    HWND(id as *mut _)
}

#[test]
fn a_window_keeps_its_surface_and_gets_it_clean() {
    unsafe {
        let hwnd = window(11);
        let first = {
            let mut frame = frame(hwnd, (40, 20)).unwrap();
            frame.pixels().fill(0xFFFF_FFFF);
            frame.bits
        };
        let mut again = frame(hwnd, (40, 20)).unwrap();
        assert_eq!(again.bits, first);
        assert!(again.pixels().iter().all(|p| *p == 0));
        drop(again);
        assert_eq!(frame(hwnd, (30, 20)).unwrap().size, (30, 20));
        release(hwnd);
    }
}

#[test]
fn a_growing_surface_never_shrinks_and_clears_the_visible_rows() {
    unsafe {
        let hwnd = window(12);
        growing_frame(hwnd, (100, 30)).unwrap().pixels().fill(7);
        let mut smaller = growing_frame(hwnd, (60, 10)).unwrap();
        assert_eq!(smaller.size, (100, 30));
        assert!(smaller.pixels()[..1000].iter().all(|p| *p == 0));
        drop(smaller);
        assert_eq!(growing_frame(hwnd, (80, 50)).unwrap().size, (100, 50));
        release(hwnd);
    }
}

#[test]
fn a_nested_paint_gets_its_own_surface() {
    unsafe {
        let hwnd = window(13);
        let outer = frame(hwnd, (16, 16)).unwrap();
        let inner = frame(hwnd, (16, 16)).unwrap();
        assert_ne!(outer.bits, inner.bits);
        drop(inner);
        drop(outer);
        release(hwnd);
    }
}

#[test]
fn a_release_during_a_paint_is_not_undone() {
    unsafe {
        let hwnd = window(14);
        let leased = frame(hwnd, (16, 16)).unwrap();
        release(hwnd);
        drop(leased);
        assert!(painted(hwnd).is_none());
    }
}

#[test]
fn released_surfaces_give_back_their_gdi_objects() {
    unsafe {
        let count = || GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS);
        let before = count();
        for id in 100..300 {
            frame(window(id), (64, 64)).unwrap();
            release(window(id));
        }
        // otros tests del proceso crean objetos a la vez
        assert!(count() < before + 100, "{before} -> {}", count());
    }
}

#[test]
fn a_font_is_created_once_per_look() {
    unsafe {
        let a = font("Segoe UI", -13, 600, ANTIALIASED_QUALITY);
        assert_eq!(a, font("Segoe UI", -13, 600, ANTIALIASED_QUALITY));
        assert_ne!(a, font("Segoe UI", -13, 600, CLEARTYPE_QUALITY));
    }
}
