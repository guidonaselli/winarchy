use super::*;
use crate::news_model::{Entry, Feed, Item};

const NOW: i64 = 1_798_000_000;

fn entry(n: usize, read: bool) -> Entry {
    let title = if n % 3 == 0 { format!("Nota {n} con un título bastante largo que ocupa más de dos líneas en el panel, porque cuenta con todo detalle lo que pasó ayer a la tarde") } else { format!("Nota {n}") };
    let summary = if n % 4 == 1 { String::new() } else { "Un resumen de una o dos líneas con lo más importante de la nota, para decidir si vale la pena abrirla.".into() };
    Entry { item: Item { title, url: format!("https://a.test/{n}"), summary, published: NOW - n as i64 * 700, image: None }, source: ["BBC", "Guardian", "Al Jazeera"][n % 3].into(), read }
}

fn data(entries: Vec<Entry>) -> Data {
    let scopes = vec![("INT".to_string(), "Global".to_string()), ("AR".to_string(), "Argentina".to_string())];
    let topics = vec![Topic::World, Topic::Business, Topic::Tech, Topic::Science, Topic::Health, Topic::Sports];
    Data { entries, scopes, topics, busy: false, failed: 0, sources: 14, updated: NOW - 180, now: NOW, photos: HashMap::new() }
}

fn ui() -> Ui {
    Ui { scope: "INT".into(), ..Ui::default() }
}

fn laid(ui: &mut Ui, data: &Data, before: &Scene, shown: bool, (font, scale): (i32, f32)) -> Scene {
    let theme = Theme { font_size: font, ..crate::theme::shipped("gruvbox") };
    let size = (px(WIDTH_DIP, scale), px(900, scale));
    build(ui, data, before, &Look { size, theme: &theme, scale }, &mut HashMap::new(), shown)
}

#[test]
fn nothing_overlaps_or_leaves_the_panel_at_any_size() {
    for font in [11, 13, 16] {
        for (scale, width) in [1.0, 1.25, 1.5, 2.0].into_iter().flat_map(|s| [WIDTH_DIP, 599, 600, 900, MAX_WIDTH_DIP].map(move |w| (s, w))) {
            let mut data = data((0..40).map(|n| entry(n, n % 2 == 0)).collect());
            // unas con foto y otras sin, para que convivan en la misma fila
            data.photos = (0..40).filter(|n| n % 3 != 1).map(|n| (format!("https://a.test/{n}"), None)).collect();
            let mut ui = Ui { selected: Some("https://a.test/3".into()), ..ui() };
            let theme = Theme { font_size: font, ..crate::theme::shipped("gruvbox") };
            let (w, h) = (px(width, scale), px(900, scale));
            let scene = build(&mut ui, &data, &Scene::default(), &Look { size: (w, h), theme: &theme, scale }, &mut HashMap::new(), true);
            assert_eq!(scene.columns, if width >= 900 { 3 } else if width >= 600 { 2 } else { 1 });
            let inside = |r: R, to: R| r.x >= to.x && r.y >= to.y && r.x + r.w <= to.x + to.w && r.y + r.h <= to.y + to.h;
            let apart = |a: R, b: R| a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
            let mut fixed: Vec<R> = scene.controls.iter().map(|(_, _, r)| *r).collect();
            fixed.extend([scene.title, scene.status, scene.list, scene.footer]);
            for (n, a) in fixed.iter().enumerate() {
                assert!(inside(*a, R { x: 0, y: 0, w, h }) && a.w > 0 && a.h > 0, "{font} {scale}: {a:?}");
                assert!(fixed[n + 1..].iter().all(|b| apart(*a, *b)), "{font} {scale}: {a:?}");
            }
            for (n, a) in scene.rows.iter().enumerate() {
                assert!(a.rect.x >= 0 && a.rect.x + a.rect.w <= w && scene.rows[n + 1..].iter().all(|b| apart(a.rect, b.rect)), "{font} {scale} {width}: {n}");
            }
            for row in &scene.rows {
                let (open, mark) = row.buttons.unwrap_or_default();
                let parts = [row.dot, row.meta, row.title, row.summary, open, mark, row.image];
                for (n, a) in parts.iter().enumerate().filter(|(_, r)| r.h > 0) {
                    assert!(inside(*a, row.rect), "{font} {scale}: {a:?} en {:?}", row.rect);
                    assert!(parts[n + 1..].iter().filter(|b| b.h > 0).all(|b| apart(*a, *b)));
                }
            }
            assert_eq!(scene.rows.iter().filter(|r| r.buttons.is_some()).count(), 1);
        }
    }
}

#[test]
fn news_arriving_above_do_not_move_what_is_being_read() {
    let old = data((5..60).map(|n| entry(n, false)).collect());
    let new = data((0..60).map(|n| entry(n, false)).collect());
    let at = |scene: &Scene, ui: &Ui, url: &str| scene.row(url).unwrap().rect.y - ui.scroll;
    // con una elegida
    let mut one = Ui { selected: Some("https://a.test/20".into()), ..ui() };
    let before = laid(&mut one, &old, &Scene::default(), true, (13, 1.0));
    let was = at(&before, &one, "https://a.test/20");
    let after = laid(&mut one, &new, &before, false, (13, 1.0));
    assert_eq!((at(&after, &one, "https://a.test/20"), one.selected.as_deref()), (was, Some("https://a.test/20")));
    // desplazada con la rueda, sin elegir
    let mut two = ui();
    let before = laid(&mut two, &old, &Scene::default(), false, (13, 1.0));
    two.scroll = before.row("https://a.test/15").unwrap().rect.y;
    let after = laid(&mut two, &new, &before, false, (13, 1.0));
    assert_eq!(at(&after, &two, "https://a.test/15"), 0);
    // arriba de todo, sin elegir: lo nuevo se ve
    let mut three = ui();
    let before = laid(&mut three, &old, &Scene::default(), false, (13, 1.0));
    laid(&mut three, &new, &before, false, (13, 1.0));
    assert_eq!((three.scroll, three.selected), (0, None));
    // la elegida desaparece: queda la que ocupó su lugar
    let mut four = Ui { selected: Some("https://a.test/20".into()), focus: Some(Hit::Open("https://a.test/20".into())), ..ui() };
    let before = laid(&mut four, &old, &Scene::default(), true, (13, 1.0));
    laid(&mut four, &data((5..60).filter(|n| *n != 20).map(|n| entry(n, false)).collect()), &before, false, (13, 1.0));
    assert_eq!((four.selected.as_deref(), four.focus), (Some("https://a.test/21"), None));
}

#[test]
fn every_control_is_reachable_by_mouse_keyboard_and_reader() {
    let data = data((0..4).map(|n| entry(n, n == 2)).collect());
    let mut ui = Ui { selected: Some("https://a.test/2".into()), ..ui() };
    let scene = laid(&mut ui, &data, &Scene::default(), true, (13, 1.0));
    let order = tab_order(&scene, &ui.selected);
    let seen = controls(&scene, &data, &ui);
    for (hit, r) in scene.hits(ui.scroll) {
        assert!(scene.hit(ui.scroll, (r.x + 1, r.y + 1)) == Some(hit.clone()), "{hit:?}");
        assert!(seen.iter().any(|(_, h, _)| h.as_ref() == Some(&hit)), "{hit:?}");
        assert!(matches!(hit, Hit::Row(_)) || order.contains(&Some(hit.clone())), "{hit:?}");
    }
    let names: HashSet<_> = seen.iter().map(|(key, _, _)| key).collect();
    assert_eq!(names.len(), seen.len());
    assert!(seen.iter().all(|(_, hit, node)| hit.is_none() || node.label().is_some_and(|l| !l.is_empty())));
    assert_eq!(scene.hit(ui.scroll, (-1, 5)), None);
}

fn key(code: VIRTUAL_KEY) {
    unsafe { SendMessageW(with(|p| p.hwnd).unwrap(), WM_KEYDOWN, WPARAM(code.0 as usize), LPARAM(0)) };
}

fn click(hit: &Hit) {
    let (h, r) = with(|p| (p.hwnd, p.scene.hits(p.ui.scroll).into_iter().rev().find(|(x, _)| x == hit).unwrap_or_else(|| panic!("{hit:?}")).1)).unwrap();
    let at = LPARAM((((r.y + r.h / 2) as isize) << 16) | (r.x + r.w / 2) as isize);
    unsafe {
        SendMessageW(h, WM_LBUTTONDOWN, WPARAM(1), at);
        SendMessageW(h, WM_LBUTTONUP, WPARAM(0), at);
    }
}

#[test]
fn the_window_opens_filters_marks_and_closes() {
    use windows::Win32::System::StationsAndDesktops::*;
    let _turn = crate::pipe::TEST_GLOBALS.lock().unwrap_or_else(|e| e.into_inner());
    std::thread::spawn(|| unsafe {
        let name: Vec<u16> = format!("winarchy-news-{}", std::process::id()).encode_utf16().chain([0]).collect();
        let desktop = CreateDesktopW(PCWSTR(name.as_ptr()), PCWSTR::null(), None, DESKTOP_CONTROL_FLAGS(0), 0x01ff, None).unwrap();
        SetThreadDesktop(desktop).unwrap();
        let state = std::env::temp_dir().join(format!("winarchy-news-window-{}", std::process::id()));
        std::fs::create_dir_all(&state).unwrap();
        // recién bajado: la prueba no toca la red
        let now = unix_now();
        let feeds = model::catalog(&serde_json::Value::Null).into_iter().map(|s| {
            let n = s.id.len();
            let item = Item { title: s.id.clone(), url: format!("https://a.test/{}", s.id), summary: "algo".into(), published: now - n as i64, image: None };
            (s.id, Feed { url: s.url, tried: now, updated: now, items: vec![item], ..Feed::default() })
        });
        *store::STORE.lock().unwrap() = Some(store::Store { feeds: feeds.collect(), read: Vec::new() });
        let theme = Theme { dock_motion: false, news: serde_json::json!({"country": "AR"}), ..crate::theme::shipped("gruvbox") };
        let show = || toggle((0, 0, 1920, 1080), true, 1.0, &theme, &state);
        show();
        let h = with(|p| p.hwnd).unwrap();
        assert!(is_open() && IsWindowVisible(h).as_bool() && !store::busy());
        let shown = || with(|p| p.data.entries.iter().map(|e| e.item.title.clone()).collect::<Vec<_>>()).unwrap();
        assert_eq!((shown().len(), with(|p| p.ui.selected.clone()).unwrap()), (14, None));

        key(VK_RETURN);
        assert!(is_open(), "sin nada elegido Enter no abre nada");
        key(VK_END);
        assert_eq!(with(|p| p.ui.selected == p.scene.keys.last().cloned()).unwrap(), true);
        key(VK_HOME);
        let first = with(|p| p.ui.selected.clone()).unwrap().unwrap();
        key(VK_M);
        assert!(with(|p| p.data.entries[0].read).unwrap());
        SendMessageW(h, WM_KEYDOWN, WPARAM(VK_M.0 as usize), LPARAM(1 << 30));
        assert!(with(|p| p.data.entries[0].read).unwrap(), "una tecla sostenida no alterna");
        key(VK_U);
        assert!(shown().len() == 13 && !with(|p| p.data.find(&first).is_some()).unwrap());
        key(VK_U);
        key(VK_RIGHT);
        assert_eq!((shown().len(), with(|p| p.ui.scope.clone()).unwrap().as_str()), (5, "AR"));
        key(VK_RIGHT);
        assert_eq!(with(|p| p.ui.scope.clone()).unwrap(), "AR", "no da la vuelta");
        key(VIRTUAL_KEY(0x32));
        assert_eq!(shown(), ["clarin-economia"]);
        key(VIRTUAL_KEY(0x39));
        assert_eq!(shown(), ["clarin-economia"], "un número sin tema no hace nada");
        key(VIRTUAL_KEY(0x30));
        assert_eq!(shown().len(), 5);
        click(&Hit::Scope("INT".into()));
        click(&Hit::Topic(Some(Topic::Tech)));
        assert_eq!(shown().len(), 3);

        // apretar en un lado y soltar en otro no es un clic
        let (a, b) = with(|p| (p.scene.controls[4].2, p.scene.controls[5].2)).unwrap();
        SendMessageW(h, WM_LBUTTONDOWN, WPARAM(1), LPARAM(((a.y + 2) as isize) << 16 | (a.x + 4) as isize));
        SendMessageW(h, WM_LBUTTONUP, WPARAM(0), LPARAM(((b.y + 2) as isize) << 16 | (b.x + 4) as isize));
        SendMessageW(h, WM_LBUTTONUP, WPARAM(0), LPARAM(((a.y + 2) as isize) << 16 | (a.x + 4) as isize));
        assert_eq!(shown().len(), 3);

        click(&Hit::ReadAll);
        assert!(with(|p| p.data.entries.iter().all(|e| e.read)).unwrap());
        click(&Hit::Refresh);
        assert!(!store::busy(), "recién bajado no se vuelve a pedir");
        SendMessageW(h, WM_SYNC, WPARAM(0), LPARAM(0));
        key(VK_TAB);
        assert!(with(|p| p.ui.focus.is_some()).unwrap());

        show();
        assert!(!is_open() && !IsWindowVisible(h).as_bool());
        assert!(with(|p| p.surface.is_none() && p.data.entries.is_empty() && !p.anim_on).unwrap(), "cerrado no guarda nada");
        SendMessageW(h, WM_SYNC, WPARAM(0), LPARAM(0));
        activate(Hit::ReadAll);
        assert!(!is_open() && with(|p| p.surface.is_none()).unwrap());
        show();
        assert_eq!((shown().len(), with(|p| (p.ui.selected.clone(), p.hwnd)).unwrap()), (3, (None, h)), "vuelve al mismo tema");
        key(VK_ESCAPE);
        assert!(!is_open());
        *store::STORE.lock().unwrap() = None;
        std::fs::remove_dir_all(&state).unwrap();
        let _ = DestroyWindow(h);
    })
    .join()
    .unwrap();
    HWND_ATOMIC.store(0, Ordering::Relaxed);
}

// Vistas del panel para mirar: `cargo test news::tests::render_preview -- --ignored`.
#[test]
#[ignore]
fn render_preview() {
    let dir = std::env::temp_dir().join("winarchy-news-shots");
    std::fs::create_dir_all(&dir).unwrap();
    let many = || data((0..30).map(|n| entry(n, n % 4 == 2)).collect());
    let chosen = || Ui { selected: Some("https://a.test/3".into()), focus: Some(Hit::Mark("https://a.test/3".into())), ..ui() };
    for (scale, tag) in [(1.0f32, "100"), (1.5, "150")] {
        for (name, ui, data, palette, font) in [
            ("list", ui(), many(), "gruvbox", 13),
            ("chosen", chosen(), many(), "tokyo-night", 13),
            ("light", Ui { hover: Some(Hit::Row("https://a.test/1".into())), topic: Some(Topic::Tech), ..chosen() }, Data { failed: 2, ..many() }, "flexoki-light", 13),
            ("large", chosen(), many(), "rose-pine", 16),
            ("loading", ui(), Data { busy: true, updated: 0, ..data(Vec::new()) }, "gruvbox", 13),
            ("offline", ui(), Data { failed: 14, updated: 0, ..data(Vec::new()) }, "gruvbox", 13),
            ("caught-up", Ui { unread: true, ..ui() }, data(Vec::new()), "catppuccin-latte", 13),
        ] {
            let theme = Theme { font_size: font, ..crate::theme::shipped(palette) };
            for width in [WIDTH_DIP, 700, MAX_WIDTH_DIP] {
            let mut data = Data { entries: data.entries.clone(), scopes: data.scopes.clone(), topics: data.topics.clone(), photos: HashMap::new(), ..data };
            data.photos = data.entries.iter().map(|e| (e.item.url.clone(), None)).collect();
            let mut ui = Ui { scope: ui.scope.clone(), selected: ui.selected.clone(), focus: ui.focus.clone(), hover: ui.hover.clone(), ..ui };
            let size = (px(width, scale), px(700, scale));
            let look = Look { size, theme: &theme, scale };
            let scene = build(&mut ui, &data, &Scene::default(), &look, &mut HashMap::new(), true);
            let mut buf = vec![0u32; (size.0 * size.1) as usize];
            render(&mut buf, &scene, &data, &ui, &Motion::default(), &look);
            crate::surface::write_bmp(&dir.join(format!("{name}-{width}-{tag}.bmp")), &buf, size, 0x0050_4945);
            }
        }
    }
}

#[test]
fn choosing_a_card_never_moves_another_one_to_a_different_column() {
    let mut data = data((0..30).map(|n| entry(n, false)).collect());
    data.photos = (0..30).filter(|n| n % 3 != 1).map(|n| (format!("https://a.test/{n}"), None)).collect();
    let theme = crate::theme::shipped("gruvbox");
    let look = Look { size: (MAX_WIDTH_DIP, 900), theme: &theme, scale: 1.0 };
    let columns = |n: usize| {
        let mut ui = Ui { selected: Some(format!("https://a.test/{n}")), ..ui() };
        let scene = build(&mut ui, &data, &Scene::default(), &look, &mut HashMap::new(), false);
        scene.rows.iter().map(|r| r.rect.x).collect::<Vec<_>>()
    };
    assert!((1..30).all(|n| columns(n) == columns(0)));
}

#[test]
fn up_and_down_stay_in_their_column() {
    let data = data((0..12).map(|n| entry(n, false)).collect());
    let theme = crate::theme::shipped("gruvbox");
    let look = Look { size: (MAX_WIDTH_DIP, 900), theme: &theme, scale: 1.0 };
    let scene = build(&mut ui(), &data, &Scene::default(), &look, &mut HashMap::new(), false);
    let second = scene.keys[2].clone();
    let column = scene.column(Some(&second));
    assert!(column.len() > 1 && column.len() < scene.keys.len() && column[0] == scene.keys[0] && column.contains(&second));
    assert!(column[1..].iter().all(|url| scene.row(url).unwrap().rect.x == scene.row(&second).unwrap().rect.x));
}
