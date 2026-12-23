use super::*;
use windows::Win32::System::StationsAndDesktops::*;

// En un escritorio propio: `show` toma el foco y no puede hacerlo sobre el del usuario.
fn on_own_desktop(tag: &'static str, body: unsafe fn(HWND, HWND)) {
    std::thread::spawn(move || unsafe {
        let name: Vec<u16> = format!("winarchy-dock-menu-{tag}-{}", std::process::id()).encode_utf16().chain(Some(0)).collect();
        let desktop = CreateDesktopW(PCWSTR(name.as_ptr()), PCWSTR::null(), None, DESKTOP_CONTROL_FLAGS(0), 0x01ff, None).unwrap();
        SetThreadDesktop(desktop).unwrap();
        let instance = GetModuleHandleW(PCWSTR::null()).unwrap();
        let app = || CreateWindowExW(WS_EX_TOOLWINDOW, w!("STATIC"), w!(""), WS_OVERLAPPEDWINDOW, 80, 80, 300, 180, None, None, instance, None).unwrap();
        body(app(), app());
        dismiss();
    })
    .join()
    .unwrap();
}

unsafe fn open(first: HWND, second: HWND, picker: bool, theme: Theme, scale: f32) -> HWND {
    let wins = vec![first.0 as isize, second.0 as isize];
    show(Ctx {
        owner: wins[0], groups: Vec::new(), picker,
        titles: vec!["Report".into(), "A very long window title ".repeat(8)],
        active: Some(wins[0]), theme, scale, cx: 600, bar: R { x: 200, y: 900, w: 800, h: 48 }, bottom: true,
        mon: (0, 0, 1920, 1080), closeable_wins: wins.clone(), wins, last: None,
        launch: Some(("notepad.exe".into(), String::new())), key: String::new(), pinned: false, pinnable: true,
        closable: true, endable: true, recents: vec![("budget.xlsx".into(), "budget.xlsx".into())],
    });
    MENU.with(|m| m.borrow().as_ref().unwrap().hwnd)
}

unsafe fn send(menu: HWND, msg: u32, (x, row): (i32, i32)) {
    SendMessageW(menu, msg, WPARAM(0), LPARAM((((6 + row * crate::menu::ROW + 10) << 16) | x) as isize));
}

#[test]
fn a_release_only_counts_over_what_was_pressed() {
    on_own_desktop("press", |a, b| unsafe {
        let menu = open(a, b, true, Theme::default(), 1.0);
        let close = MENU.with(|m| m.borrow().as_ref().unwrap().close_x) + 4;
        for (down, up) in [(None, (40, 1)), (Some((40, 0)), (40, 1)), (Some((close, 1)), (40, 1)), (Some((40, 1)), (close, 1))] {
            if let Some(at) = down {
                send(menu, WM_LBUTTONDOWN, at);
            }
            send(menu, WM_LBUTTONUP, up);
            assert!(is_open(), "{down:?} -> {up:?}");
        }
        send(menu, WM_LBUTTONDOWN, (40, 1));
        send(menu, 0x02A3, (0, 0));
        send(menu, WM_LBUTTONUP, (40, 1));
        assert!(is_open(), "the press left the menu");
        send(menu, WM_LBUTTONDOWN, (40, 1));
        send(menu, WM_LBUTTONUP, (40, 1));
        assert!(!is_open());
    });
}

#[test]
fn a_long_title_is_cut_and_opening_frames_do_not_draw_again() {
    on_own_desktop("paint", |a, b| unsafe {
        let out = std::env::var("WINARCHY_MENU_SHOTS").ok();
        for name in ["gruvbox", "white"] {
            let menu = open(a, b, false, crate::theme::shipped(name), 2.0);
            let size = MENU.with(|m| m.borrow().as_ref().unwrap().size);
            assert_eq!(size.0, 2 * crate::menu::MAX_W);
            crate::surface::poke(menu, 0x1234_5678);
            SendMessageW(menu, WM_TIMER, WPARAM(T_OPEN), LPARAM(0));
            assert_eq!(crate::surface::painted(menu).unwrap().0[0], 0x1234_5678);
            if let Some(dir) = &out {
                set_hover(Some(0));
                MENU.with(|m| { let mut m = m.borrow_mut(); let m = m.as_mut().unwrap(); m.hl_a = 1.0; draw(m); });
                let (px, size) = crate::surface::painted(menu).unwrap();
                crate::surface::write_bmp(&std::path::Path::new(dir).join(format!("dock-{name}.bmp")), &px, size, 0x606060);
            }
        }
    });
}
