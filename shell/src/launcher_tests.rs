use super::*;
use windows::Win32::System::StationsAndDesktops::*;

fn tree() -> Entry {
    let kids = serde_json::from_str(r#"[
        {"text":"This window","hint":"wezterm-gui · ~/code","ic":59391,"kids":[{"text":"Open windows","late":"windows"},{"text":"Float now","hint":"tiled · SUPER+T","run":0}]},
        {"text":"Apps","ic":60773,"late":"apps"},
        {"text":"Appearance","ic":59249,"kids":[{"text":"Choose theme","ic":59249,"kids":[{"text":"gruvbox","run":1,"current":true,"ic":59249},{"text":"nord","run":2,"ic":59249}]},{"text":"Choose wallpaper","ic":59249,"hint":"SUPER+Ctrl+W","kids":[{"text":"No wallpapers","header":true}]}]},
        {"text":"Capture","ic":59172,"kids":[{"text":"Region","hint":"SUPER+Shift+S","run":3,"ic":59172},{"text":"A very long action name that does not fit in the narrow column at all, nor in the wide one, honestly","hint":"SUPER+Ctrl+Shift+Alt+V","run":4,"ic":59172}]},
        {"text":"System","hint":"SUPER+Esc","ic":59368,"kids":[{"text":"Lock","run":5,"ic":59182},{"text":"Restart","run":6,"danger":true,"ic":59197},{"text":"Shut down","run":7,"danger":true,"ic":59368}]}
    ]"#).unwrap();
    Entry { kids, ..Default::default() }
}

fn opening(path: Vec<usize>) -> Opening {
    Opening { turn: 7, until: 0, held: 0, mode: "menu".into(), path, root: tree() }
}

// Cada test corre en su hilo: con un escritorio propio, ni se ve ni toca el foco de la persona.
fn on_own_desktop(name: &str, f: impl FnOnce(HWND)) {
    unsafe {
        let wide: Vec<u16> = format!("WinarchyMenu_{}_{name}", std::process::id()).encode_utf16().chain([0]).collect();
        let desktop = CreateDesktopW(PCWSTR(wide.as_ptr()), PCWSTR::null(), None, DESKTOP_CONTROL_FLAGS(0), 0x01ff, None).unwrap();
        SetThreadDesktop(desktop).unwrap();
        // lo que la persona tenga apretado cambia lo que hace Enter
        windows::Win32::UI::Input::KeyboardAndMouse::SetKeyboardState(&[0; 256]).unwrap();
        init(&crate::theme::shipped("gruvbox"));
        let h = with(|m| m.hwnd).unwrap();
        f(h);
        let veil = with(|m| m.veil).unwrap();
        DestroyWindow(h).unwrap();
        DestroyWindow(veil).unwrap();
        let _ = CloseDesktop(desktop);
    }
}

const SCREEN: RECT = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };

fn key(h: HWND, vk: VIRTUAL_KEY, repeated: bool) {
    unsafe { SendMessageW(h, WM_KEYDOWN, WPARAM(vk.0 as usize), LPARAM(if repeated { 1 << 30 } else { 0 })) };
}

fn write(h: HWND, text: &str) {
    for unit in text.encode_utf16() {
        unsafe { SendMessageW(h, WM_CHAR, WPARAM(unit as usize), LPARAM(0)) };
    }
}

fn query() -> String {
    with_open(|o| o.menu.search.text.clone()).unwrap()
}

fn chosen() -> String {
    with_open(|o| o.menu.entry(o.menu.selected().unwrap()).text.clone()).unwrap()
}

fn at_row(row: usize) -> LPARAM {
    let g = with(|m| geometry(&m.open.as_ref().unwrap().menu, m.wide, m.scale)).unwrap();
    let r = g.rows[row];
    LPARAM(((r.y + r.h / 2) << 16 | (r.x + r.w / 2)) as isize)
}

#[test]
fn the_keyboard_walks_searches_and_goes_back() {
    on_own_desktop("keys", |h| unsafe {
        place(opening(vec![]), SCREEN, 1.0).unwrap();
        assert_eq!(chosen(), "This window");
        key(h, VK_UP, false);
        assert_eq!(chosen(), "System");
        key(h, VK_RETURN, true);
        assert!(with_open(|o| o.menu.at_root()).unwrap(), "a held Enter must not choose");
        key(h, VK_RETURN, false);
        assert_eq!(chosen(), "Lock");
        key(h, VK_BACK, true);
        assert_eq!(chosen(), "Lock", "a held Backspace must not leave the submenu");
        key(h, VK_LEFT, false);
        assert_eq!(chosen(), "System");
        write(h, " ");
        assert_eq!(query(), "");
        write(h, "réstart 😀");
        assert_eq!(query(), "réstart 😀");
        for _ in 0..2 {
            key(h, VK_BACK, true);
        }
        assert_eq!(query(), "réstart");
        assert_eq!(chosen(), "Restart");
        write(h, "\u{8}\u{1b}\r\t");
        assert_eq!(query(), "réstart");
        write(h, "\u{1}x");
        assert_eq!(query(), "x");
        key(h, VK_ESCAPE, false);
        assert_eq!(query(), "");
        key(h, VK_ESCAPE, true);
        assert!(with(|m| m.open.is_some()).unwrap(), "a held Esc must not close");
        key(h, VK_ESCAPE, false);
        assert!(!IsWindowVisible(h).as_bool() || with(|m| m.leaving.is_some()).unwrap());
        assert!(with(|m| m.open.is_none()).unwrap());
    });
}

#[test]
fn the_key_that_opened_it_counts_only_after_it_is_released() {
    on_own_desktop("held", |h| unsafe {
        place(Opening { held: VK_ESCAPE.0, ..opening(vec![4]) }, SCREEN, 1.0).unwrap();
        key(h, VK_ESCAPE, false);
        assert!(with(|m| m.open.is_some()).unwrap());
        key_released();
        key(h, VK_ESCAPE, false);
        assert!(with(|m| m.open.is_none()).unwrap());

        place(Opening { held: VK_SPACE.0, ..opening(Vec::new()) }, SCREEN, 1.0).unwrap();
        write(h, "a ");
        assert_eq!(query(), "a");
        key_released();
        write(h, " ");
        assert_eq!(query(), "a ");
    });
}

#[test]
fn a_copied_row_pastes_and_the_shortcut_still_held_does_not() {
    on_own_desktop("clips", |h| unsafe {
        // con la A y no con la V, para no leer el portapapeles de la persona: la regla es la misma
        place(Opening { held: 0x41, ..opening(vec![]) }, SCREEN, 1.0).unwrap();
        let marked = || with_open(|o| o.menu.search.selected).unwrap();
        write(h, "x\u{1}");
        assert!(!marked(), "a held Ctrl+A is still the shortcut that opened it");
        key_released();
        write(h, "\u{1}");
        assert!(marked());
        let clip = Entry { text: "secret".into(), open: "id-1".into(), verb: Some(Verb::Paste), ..Default::default() };
        with_open(|o| {
            o.menu = Launcher::new(Entry { text: "Clipboard".into(), late: CLIPS.into(), ..Default::default() }, Vec::new(), MAX_ROWS);
            assert!(o.menu.waiting() && o.menu.fill(CLIPS, vec![clip.clone()]) && !o.menu.waiting());
            assert_eq!((o.menu.crumb().as_str(), o.menu.enter()), ("Clipboard", Act::Do(Verb::Paste, "id-1".into())));
        });
        assert!(!has_more(&clip), "a copied row has no other actions");
        key(h, VK_RETURN, false);
        SendMessageW(h, WM_KEYUP, WPARAM(VK_RETURN.0 as usize), LPARAM(0));
        assert!(with(|m| m.open.is_none() && m.leaving.is_none()).unwrap());
        assert!(!USES.lock().unwrap().contains_key("id-1"), "what was copied is never counted nor saved");
    });
}

#[test]
fn a_dangerous_row_needs_a_second_press_and_a_click_must_end_where_it_began() {
    on_own_desktop("danger", |h| unsafe {
        place(opening(vec![4]), SCREEN, 1.0).unwrap();
        SendMessageW(h, WM_LBUTTONUP, WPARAM(0), at_row(1));
        assert!(with_open(|o| !o.menu.armed).unwrap(), "a release without its press chooses nothing");
        SendMessageW(h, WM_LBUTTONDOWN, WPARAM(0), at_row(1));
        SendMessageW(h, WM_LBUTTONUP, WPARAM(0), at_row(2));
        assert_eq!((chosen().as_str(), with_open(|o| o.menu.armed).unwrap()), ("Restart", false));
        SendMessageW(h, WM_LBUTTONDOWN, WPARAM(0), at_row(1));
        SendMessageW(h, WM_LBUTTONUP, WPARAM(0), at_row(1));
        assert!(with_open(|o| o.menu.armed).unwrap());
        key(h, VK_DOWN, false);
        assert!(!with_open(|o| o.menu.armed).unwrap(), "moving away disarms");
        key(h, VK_RETURN, false);
        assert!(with_open(|o| o.menu.armed).unwrap());
        for _ in 0..3 {
            SendMessageW(h, WM_LBUTTONDOWN, WPARAM(0), at_row(2));
            SendMessageW(h, WM_LBUTTONUP, WPARAM(0), at_row(2));
        }
        key(h, VK_RETURN, false);
        assert!(with_open(|o| o.menu.armed).unwrap(), "a double click or a bouncing key is not the confirmation");
        with(|m| m.armed_at = m.armed_at.map(|at| at - std::time::Duration::from_millis(GetDoubleClickTime() as u64)));
        key(h, VK_RETURN, false);
        assert!(with(|m| m.open.is_none()).unwrap());
    });
}

#[test]
fn rows_that_arrive_late_or_for_another_opening_are_handled() {
    on_own_desktop("late", |_| unsafe {
        place(opening(vec![0]), SCREEN, 1.0).unwrap();
        let rows = || vec![Entry { text: "Mail".into(), run: Some(9), ..Default::default() }];
        FILLS.lock().unwrap().push((6, "windows".into(), rows()));
        fill();
        assert!(with_open(|o| { o.menu.enter(); o.menu.waiting() }).unwrap(), "rows of an older opening are dropped");
        FILLS.lock().unwrap().push((7, "windows".into(), rows()));
        fill();
        assert_eq!(chosen(), "Mail");
        dismiss(None);
        FILLS.lock().unwrap().push((7, "windows".into(), rows()));
        fill();
        assert!(with(|m| m.open.is_none()).unwrap());
    });
}

#[test]
fn an_expired_opening_stays_closed() {
    on_own_desktop("expired", |_| {
        *OPENING.lock().unwrap() = Some(Opening { until: 1, ..opening(vec![]) });
        show();
        assert!(with(|m| m.open.is_none()).unwrap());
    });
}

#[test]
fn every_state_is_painted_inside_the_monitor() {
    let out = std::env::var("WINARCHY_MENU_SHOTS").ok();
    on_own_desktop("paint", |h| unsafe {
        for name in ["gruvbox", "catppuccin-latte"] {
            set_theme(&crate::theme::shipped(name));
            for scale in [1.0f32, 1.5] {
                for (state, path, text, enter) in [("root", vec![], "", 0), ("inside", vec![3], "", 0), ("theme", vec![2, 0], "", 0), ("danger", vec![4], "restart", 1), ("search", vec![], "s", 0), ("none", vec![], "zzzz", 0), ("long", vec![], &"spread ".repeat(40), 0)] {
                    place(opening(path), SCREEN, scale).unwrap();
                    write(h, text);
                    for _ in 0..enter {
                        key(h, VK_RETURN, false);
                    }
                    with(|m| m.wide = if is_wide(m) { 1.0 } else { 0.0 });
                    crate::surface::release(h);
                    paint();
                    let (px, (w, ht)) = crate::surface::painted(h).unwrap();
                    let bg = rgb(&with(|m| m.theme.background.clone()).unwrap());
                    let bg = (bg.0 as u32) << 16 | (bg.1 as u32) << 8 | bg.2 as u32;
                    assert!(px.iter().filter(|p| **p >> 24 == 255 && **p & 0xFF_FFFF != bg).count() > 300, "{state}: nothing written");
                    let top = with(|m| m.top).unwrap();
                    assert!(w <= 1920 && top + ht <= 1080, "{state} at {scale} leaves the monitor");
                    if let Some(dir) = &out {
                        crate::surface::write_bmp(&std::path::Path::new(dir).join(format!("{name}-{}-{state}.bmp", (scale * 100.0) as i32)), &px, (w, ht), 0x606060);
                    }
                }
            }
        }
    });
}

#[test]
fn a_small_monitor_shows_fewer_rows_instead_of_leaving_the_screen() {
    on_own_desktop("small", |_| unsafe {
        let many = Entry { kids: (0..40).map(|i| Entry { text: format!("Row {i}"), run: Some(i), ..Default::default() }).collect(), ..Default::default() };
        for bottom in [480, 600, 768, 1080] {
            place(Opening { root: many.clone(), ..opening(vec![]) }, RECT { left: 0, top: 0, right: 800, bottom }, 1.0).unwrap();
            let (rows, end) = with(|m| {
                let l = &m.open.as_ref().unwrap().menu;
                (shown(l).len(), m.top + height(shown(l).len(), m.scale))
            })
            .unwrap();
            assert!(rows >= 5 && end <= bottom, "{rows} rows end at {end} of {bottom}");
        }
    });
}

fn found(names: &[&str]) -> Option<Vec<Found>> {
    Some(names.iter().map(|n| Found { name: (*n).into(), folder: r"C:\docs".into(), is_folder: !n.contains('.') }).collect())
}

fn answer(text: &str, found: Option<Vec<Found>>) {
    answer_while(text, found, true);
}

fn answer_while(text: &str, found: Option<Vec<Found>>, done: bool) {
    *ANSWER.lock().unwrap() = Some(Answer { text: text.into(), found, done, unread: false });
    files_arrived();
}

fn searchable() -> Opening {
    let turn_on = Entry { text: "Turn on file search".into(), run: Some(7), danger: true, ..Default::default() };
    let mut o = opening(vec![]);
    o.root.kids.push(Entry { text: "Files".into(), ic: 0xE8B7, late: crate::launcher_model::FILES.into(), kids: vec![turn_on], ..Default::default() });
    o
}

// Los que usan ANSWER van en un solo test: es un estado del proceso, y los tests corren a la vez.
#[test]
fn found_files_open_their_actions_and_a_press_never_lands_on_a_row_that_took_its_place() {
    on_own_desktop("files", |h| unsafe {
        place(searchable(), SCREEN, 1.0).unwrap();
        write(h, "zqx");
        answer("zq", found(&["zq old.txt"]));
        assert_eq!(with_open(|o| o.menu.rows.len()).unwrap(), 0, "an answer to the previous letters is dropped");
        answer("zqx", found(&["zqx one.txt", "zqx two.exe"]));
        assert_eq!(chosen(), "zqx one.txt");

        SendMessageW(h, WM_LBUTTONDOWN, WPARAM(0), at_row(1));
        answer("zqx", found(&["zqx other.txt", "zqx two.exe"]));
        SendMessageW(h, WM_LBUTTONUP, WPARAM(0), at_row(1));
        assert!(with(|m| m.open.is_some() && m.leaving.is_none()).unwrap(), "the pressed row was replaced under the button");

        answer("zqx", found(&["zqx one.txt", "zqx two.exe"]));
        key(h, VK_END, false);
        assert_eq!(chosen(), "zqx two.exe");
        change(|l| l.selected().map(|r| more(l.entry(r))).is_some_and(|kids| l.open_actions(kids)));
        let actions = with_open(|o| o.menu.rows.iter().map(|r| o.menu.entry(r).verb.unwrap()).collect::<Vec<_>>()).unwrap();
        assert_eq!(actions, [Verb::Reveal, Verb::Copy, Verb::Elevate]);
        assert!(more(&with_open(|o| o.menu.entry(&o.menu.rows[0]).clone()).unwrap()).is_empty(), "an action has no actions");
        key(h, VK_ESCAPE, false);
        assert_eq!((query().as_str(), chosen().as_str()), ("zqx", "zqx two.exe"));

        answer("zqx", None);
        assert_eq!(chosen(), "Turn on file search", "a silent index offers to be turned on");
        key(h, VK_RETURN, false);
        assert!(with(|m| m.open.as_ref().is_some_and(|o| o.menu.armed)).unwrap(), "and asks before doing it");
        answer_while("zqx", found(&[]), false);
        assert!(with_open(|o| o.menu.count() == 0 && o.menu.rows.len() == 1).unwrap(), "a disk still being read is said");
        key(h, VK_RETURN, false);
        assert!(with(|m| m.open.is_some()).unwrap());

        if let Ok(dir) = std::env::var("WINARCHY_MENU_SHOTS") {
            for name in ["gruvbox", "catppuccin-latte"] {
                set_theme(&crate::theme::shipped(name));
                for (state, reply) in [("files", found(&["zqx informe.pdf", "zqx", "zqx planilla final con un nombre largo.xlsx"])), ("files-reading", found(&["zqx informe.pdf"])), ("files-down", None)] {
                    answer_while("zqx", reply, state != "files-reading");
                    with(|m| m.wide = 1.0);
                    paint();
                    let (px, size) = crate::surface::painted(h).unwrap();
                    crate::surface::write_bmp(&std::path::Path::new(&dir).join(format!("{name}-{state}.bmp")), &px, size, 0x606060);
                }
            }
        }
        dismiss(None);
        answer("zqx", found(&["zqx late.txt"]));
        assert!(with(|m| m.open.is_none()).unwrap(), "an answer after closing opens nothing");
    });
}

#[test]
fn only_what_can_be_elevated_offers_it() {
    let file = |name: &str| file_entry(&Found { name: name.into(), folder: r"C:\docs".into(), is_folder: false });
    let verbs = |e: &Entry| more(e).iter().map(|a| a.verb.unwrap()).collect::<Vec<_>>();
    assert_eq!(verbs(&file("a.txt")), [Verb::Reveal, Verb::Copy]);
    assert_eq!(verbs(&file("Setup.EXE")), [Verb::Reveal, Verb::Copy, Verb::Elevate]);
    let folder = file_entry(&Found { name: "fotos.zip".into(), folder: r"C:\docs".into(), is_folder: true });
    assert_eq!(verbs(&folder), [Verb::Reveal, Verb::Copy]);
    let temp = std::env::temp_dir().join(format!("winarchy-files-app-{}", std::process::id()));
    let (local, root) = (temp.join("local"), temp.join("root"));
    assert_eq!(files_under(&local, &root), None);
    for exe in [root.join(r"files\target\release\winarchy-files.exe"), root.join(r"state\bin\winarchy-files.exe"), local.join(r"Programs\winarchy-files\winarchy-files.exe")] {
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, "").unwrap();
        assert_eq!(files_under(&local, &root), Some(exe.to_string_lossy().into_owned()));
    }
    std::fs::remove_dir_all(&temp).unwrap();
    let zip = if files_app().is_some() { vec![Verb::Extract, Verb::Reveal, Verb::Copy] } else { vec![Verb::Reveal, Verb::Copy] };
    assert_eq!(verbs(&file("Fotos.ZIP")), zip);
    let app = |open: &str| Entry { text: "x".into(), open: open.into(), ..Default::default() };
    assert_eq!(verbs(&app("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App")), []);
    assert_eq!(verbs(&action_row()), []);
}

fn action_row() -> Entry {
    Entry { text: "Lock".into(), run: Some(1), ..Default::default() }
}

#[test]
fn uses_are_counted_and_the_file_never_grows_without_end() {
    let mut uses = HashMap::new();
    for _ in 0..8 {
        count_use(&mut uses, "often");
    }
    for i in 0..5_000 {
        count_use(&mut uses, &format!("once {i}"));
        assert!(uses.len() <= MAX_USES);
    }
    count_use(&mut uses, "last");
    assert_eq!(uses["last"], 1);
}

#[test]
fn a_letter_that_opened_the_menu_is_not_typed_while_it_is_held() {
    on_own_desktop("letter", |h| {
        unsafe { place(Opening { held: 'S' as u16, ..opening(Vec::new()) }, SCREEN, 1.0).unwrap() };
        write(h, "ssS");
        assert_eq!(query(), "");
        key_released();
        write(h, "s");
        assert_eq!(query(), "s");
    });
}

#[test]
fn a_picture_appears_beside_its_row_and_a_missing_one_is_said() {
    let out = std::env::var("WINARCHY_MENU_SHOTS").ok();
    on_own_desktop("picture", |h| unsafe {
        let themes = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../themes");
        let row = |name: &str, run: u32| Entry { text: name.into(), run: Some(run), ic: 0xE790, pic: themes.join(name).join("preview.png").to_string_lossy().into_owned(), ..Default::default() };
        let root = Entry { kids: vec![Entry { text: "Choose theme".into(), kids: vec![row("gruvbox", 0), row("missing", 1)], ..Default::default() }], ..Default::default() };
        for scale in [1.0, 1.5] {
            place(Opening { root: root.clone(), ..opening(vec![0]) }, SCREEN, scale).unwrap();
            let side = picture_size(scale);
            let source = |name: &str| Source::File(themes.join(name).join("preview.png").to_string_lossy().into_owned());
            for _ in 0..200 {
                if images::cached(&source("gruvbox"), side.0, side.1).is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(images::cached(&source("gruvbox"), side.0, side.1).is_some());
            let shot = |state: &str| {
                paint();
                let (px, size) = crate::surface::painted(h).unwrap();
                let g = with(|m| geometry(&m.open.as_ref().unwrap().menu, m.wide, m.scale)).unwrap();
                let r = g.pic.unwrap();
                assert!(r.x + r.w <= size.0 && r.y + r.h <= g.foot.y && g.rows.iter().all(|row| row.x + row.w < r.x), "the picture overlaps");
                if let Some(dir) = &out {
                    crate::surface::write_bmp(&std::path::Path::new(dir).join(format!("picture-{state}-{}.bmp", (scale * 100.0) as i32)), &px, size, 0x606060);
                }
                (0..r.h).flat_map(|y| (0..r.w).map(move |x| (x, y))).map(|(x, y)| px[((r.y + y) * size.0 + r.x + x) as usize]).collect::<std::collections::HashSet<_>>().len()
            };
            assert!(shot("shown") > 100, "the picture is not painted");
            key(h, VK_DOWN, false);
            for _ in 0..=PIC_TRIES {
                retry_picture(h);
            }
            shot("missing");
            assert!(with_open(|o| o.pic.1 > PIC_TRIES).unwrap());
            dismiss(None);
        }
    });
}

#[test]
fn a_menu_that_never_got_the_foreground_closes_for_the_fallback() {
    on_own_desktop("denied", |h| unsafe {
        let open_after_wait = |front: bool| {
            place(opening(vec![]), SCREEN, 1.0).unwrap();
            // un escritorio propio no recibe entrada: Windows siempre le niega el frente
            bring(h);
            if front {
                with_open(|open| open.front = true);
            }
            SendMessageW(h, WM_TIMER, WPARAM(T_FRONT), LPARAM(0));
            (with_open(|_| ()).is_some(), IsWindowVisible(h).as_bool())
        };
        assert_eq!(open_after_wait(false), (false, false));
        assert_eq!(open_after_wait(true), (true, true));
    });
}

#[test]
#[ignore = "abre el menú seis veces sobre el escritorio real y le saca el foco a la persona"]
fn the_menu_reaches_the_front_when_windows_denies_it() {
    unsafe {
        init(&crate::theme::shipped("gruvbox"));
        let h = with(|m| m.hwnd).unwrap();
        let pump = |ms: u64| {
            let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
            let mut msg = MSG::default();
            while std::time::Instant::now() < end {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        };
        let (mut denied, mut reached) = (0, 0);
        for _ in 0..6 {
            let before = GetForegroundWindow();
            *OPENING.lock().unwrap() = Some(opening(vec![]));
            show();
            denied += usize::from(GetForegroundWindow() != h);
            pump(280);
            reached += usize::from(GetForegroundWindow() == h && with_open(|_| ()).is_some());
            SendMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
            pump(700);
            println!("denied={denied} reached={reached} focus_back={}", GetForegroundWindow() == before);
        }
        assert_eq!(reached, 6);
    }
}
