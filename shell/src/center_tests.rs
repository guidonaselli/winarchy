use super::*;
use crate::center_images::{load_file, Source};
use crate::center_view::{transition, Id};
use crate::center_model::Section;
use crate::surface::write_bmp;
use crate::wpn::{Photo, UNIX_TO_FILETIME};
use std::collections::HashSet;
use std::sync::Arc;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

const MIN: i64 = 600_000_000;
// 21:40 UTC
const NOW: i64 = UNIX_TO_FILETIME as i64 + (20_000 * 1440 + 1300) * MIN;

// Los colores reales del theme, con `muted` = color8 como lo genera la plantilla.
fn theme(name: &str) -> Theme {
    let file = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../themes").join(name).join("theme.toml")).unwrap();
    let color = |key: &str| file.lines().find_map(|l| l.strip_prefix(key)?.trim_start().strip_prefix('=')?.split('"').nth(1)).unwrap().to_string();
    serde_json::from_value(serde_json::json!({"background": color("background"), "foreground": color("foreground"), "accent": color("accent"), "muted": color("color8"), "opacity": 0.96, "font_family": "JetBrainsMono NF", "font_size": 13, "position": "top", "dock": true})).unwrap()
}

// Avisos inventados: el render nunca lee los de la máquina.
fn data(photo: Option<Photo>, image: Option<String>) -> Data {
    let toast = |app: &str, minutes: i64, title: &str, text: &str| Toast { id: minutes, arrival: NOW - minutes * MIN, title: title.into(), text: text.into(), app: Some(app.into()), photo: None, image: None, link: None, argument: None };
    let mut toasts = vec![
        toast("chat", 0, "Ana", "Are we still on for tonight? I can bring the second controller and something to eat if you host."),
        toast("chat", 4, "Marco in #raids", "Restarted ✅ 🎮 再起動しました שלום 0O1lI"),
        toast("store", 25, "Download complete", "Your update is ready to play"),
        toast("store", 32, "Wishlist sale", "Three games on your wishlist are discounted this week, including the one you looked at yesterday"),
        toast("store", 41, "Friend request", "Someone wants to add you"),
        toast("store", 55, "Cloud save", "Synced"),
        toast("store", 80, "Patch notes", "Version 1.4"),
        toast("mail", 190, "Build", "https://example.com/a-very-long-link-that-has-no-spaces-at-all/and/keeps/going/until/it/must/break/somewhere"),
        toast("security", 1600, "", "No threats found"),
    ];
    toasts[0].photo = photo;
    toasts[0].image = image;
    let names = [("chat", "Chat"), ("store", "Game Store"), ("mail", "Mail"), ("security", "Windows Security")].map(|(a, n)| (a.to_string(), n.to_string())).into();
    Data { toasts, names, quiet: false, now: NOW, offset: 0 }
}

fn scene_of(ui: &mut Ui, data: &Data, size: (i32, i32), scale: f32, theme: &Theme) -> Scene {
    build(ui, data, &[], &Look { size, theme, scale }, &mut HashMap::new(), true)
}

fn picture(data: &Data, mut ui: Ui, size: (i32, i32), scale: f32, theme: &Theme) -> Vec<u32> {
    let scene = scene_of(&mut ui, data, size, scale, theme);
    let mut buf = vec![0u32; (size.0 * size.1) as usize];
    let files = |source: &Source, w: i32, h: i32| match source {
        Source::File(path) => unsafe { load_file(path, w, h) }.map(Arc::new),
        Source::App(_) => None,
    };
    render(&mut buf, &scene, data, &ui, &Motion::default(), &Look { size, theme, scale }, &files);
    buf
}

#[test]
fn a_release_only_counts_over_the_control_that_was_pressed() {
    let mut panel = Panel::new(HWND::default(), theme("gruvbox"));
    panel.data = data(None, None);
    panel.rect = R { x: 0, y: 0, w: 340, h: 900 };
    panel.rebuild(true);
    let at = |panel: &Panel, hit: Hit| (0..900 * 340).map(|i| (i % 340, i / 340)).find(|at| panel.scene.hit(&panel.data, 0, *at).as_ref() == Some(&hit)).unwrap();
    let (all, chat) = (Hit::Chip(None), Hit::Chip(Some("chat".into())));
    let (over_all, over_chat) = (at(&panel, all.clone()), at(&panel, chat.clone()));
    assert_eq!(panel.released(over_chat), None);
    panel.pressed = Some(all);
    assert_eq!(panel.released(over_chat), None);
    assert_eq!(panel.released(over_all), None);
    panel.pressed = Some(chat.clone());
    assert_eq!(panel.released(over_chat), Some(chat));
    // la fila apretada ya no está ahí
    let row = Hit::Row(panel.data.toasts[0].key());
    let over_row = at(&panel, row.clone());
    panel.pressed = Some(row);
    panel.data.toasts.remove(0);
    panel.rebuild(true);
    assert_eq!(panel.released(over_row), None);
}

#[test]
fn every_control_is_exposed_with_a_name_and_reached_with_tab() {
    let data = data(None, None);
    let mut ui = Ui::default();
    let scene = scene_of(&mut ui, &data, (340, 900), 1.0, &theme("gruvbox"));
    assert_eq!(ui.selected, Some(data.toasts[0].key()));
    let found = controls(&scene, &data, &ui);
    let keys: Vec<&str> = found.iter().map(|(k, _, _)| k.as_str()).collect();
    for key in ["quiet", "clear", "chip:*", "chip:store", "open", "dismiss", "stack:Today:store", "heading:Now"] {
        assert!(keys.contains(&key), "{key} en {keys:?}");
    }
    assert!(found.iter().all(|(_, _, node)| node.label().is_some_and(|l| !l.trim().is_empty() && !l.contains(". ."))));
    assert_eq!(found.iter().filter(|(_, hit, _)| matches!(hit, Some(Hit::Row(_)))).count(), scene.keys.len());
    assert!(found.iter().any(|(_, hit, node)| matches!(hit, Some(Hit::Stack(..))) && node.is_expanded() == Some(false)));

    let order = tab_order(&scene, &data, ui.selected);
    assert!(order.iter().any(|h| matches!(h, Some(Hit::Stack(..)))));
    let mut focus = None;
    for expected in order.iter().skip(1) {
        focus = next_focus(&order, &focus, false);
        assert_eq!(&focus, expected);
    }
    assert_eq!(next_focus(&order, &focus, false), None);
    assert_eq!(next_focus(&order, &None, true), order.last().cloned().unwrap());
}

#[test]
fn hits_stay_inside_the_window_and_the_close_mark_wins_over_its_row() {
    let data = data(None, None);
    let mut ui = Ui::default();
    let scene = scene_of(&mut ui, &data, (340, 400), 1.0, &theme("gruvbox"));
    let list = scene.frame.as_ref().unwrap().list;
    let hits = scene.hits(&data, ui.scroll);
    assert!(hits.iter().all(|(_, r)| r.x >= 0 && r.y >= 0 && r.x + r.w <= 340 && r.y + r.h <= 400));
    assert!(hits.iter().filter(|(h, _)| matches!(h, Hit::Row(_))).all(|(_, r)| r.y >= list.y && r.y + r.h <= list.y + list.h));
    let (close, at) = hits.iter().find(|(h, _)| matches!(h, Hit::Close(_))).unwrap();
    assert_eq!(scene.hit(&data, ui.scroll, (at.x + 1, at.y + 1)).as_ref(), Some(close));
    // a la izquierda de la marca ya es la fila, no descartar
    assert!(matches!(scene.hit(&data, ui.scroll, (at.x - 4, at.y + 1)), Some(Hit::Row(_))));
}

#[test]
fn focus_never_stays_on_a_control_that_is_gone() {
    let full = data(None, None);
    let theme = theme("gruvbox");
    let mut ui = Ui { focus: Some(Hit::Dismiss((1, 1))), ..Ui::default() };
    scene_of(&mut ui, &full, (340, 900), 1.0, &theme);
    assert_eq!(ui.focus, None);
    let mut ui = Ui { focus: Some(Hit::Clear), ..Ui::default() };
    scene_of(&mut ui, &Data::default(), (340, 900), 1.0, &theme);
    assert_eq!(ui.focus, Some(Hit::Quiet));
}

#[test]
fn a_notice_without_an_app_offers_no_open_button() {
    let mut data = data(None, None);
    data.toasts[0].app = None;
    let mut ui = Ui::default();
    let scene = scene_of(&mut ui, &data, (340, 900), 1.0, &theme("gruvbox"));
    assert!(!scene.hits(&data, 0).iter().any(|(h, _)| matches!(h, Hit::Open(_))));
    assert!(!tab_order(&scene, &data, ui.selected).iter().any(|h| matches!(h, Some(Hit::Open(_)))));
}

// Selección, apilado y descarte: en ningún cuadro un elemento pisa al siguiente.
#[test]
fn a_list_transition_never_overlaps_two_items() {
    let theme = theme("gruvbox");
    let full = data(None, None);
    let keys: Vec<_> = full.toasts.iter().map(|t| t.key()).collect();
    let mut without = data(None, None);
    without.toasts.remove(1);
    let changes = [
        (Ui { selected: Some(keys[1]), ..Ui::default() }, Ui { selected: Some(keys[0]), ..Ui::default() }, &full),
        (Ui { selected: Some(keys[0]), ..Ui::default() }, Ui { selected: Some(keys[1]), ..Ui::default() }, &full),
        (Ui::default(), Ui { expanded: HashSet::from([(Section::Today, "store".to_string())]), ..Ui::default() }, &full),
        (Ui { expanded: HashSet::from([(Section::Today, "store".to_string())]), ..Ui::default() }, Ui::default(), &full),
        (Ui::default(), Ui::default(), &without),
    ];
    for (mut before, mut after, next) in changes {
        let old = scene_of(&mut before, &full, (340, 900), 1.0, &theme);
        let new = scene_of(&mut after, next, (340, 900), 1.0, &theme);
        let to = new.slots(0, 1.0);
        let from = transition(&old.slots(0, 1.0).into_iter().collect(), &to).expect("algo se mueve");
        for layout in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let motion: Motion = Motion { from: from.clone(), layout, ..Motion::default() };
            let shown: Vec<_> = to.iter().map(|(id, slot)| motion.slot(id, *slot)).collect();
            assert!(shown.windows(2).all(|pair| pair[0].0 + pair[0].1 <= pair[1].0), "{layout}: {shown:?}");
        }
    }
}

#[test]
fn a_reordered_list_snaps_instead_of_crossing() {
    let (a, b) = (Id::Row((1, 1)), Id::Row((2, 2)));
    let seen = HashMap::from([(a.clone(), (0, 10)), (b.clone(), (10, 10))]);
    assert!(transition(&seen, &[(b.clone(), (0, 10)), (a.clone(), (10, 10))]).is_none());
    assert!(transition(&seen, &[(a, (0, 10)), (b, (10, 10))]).is_none());
}

#[test]
fn tabbing_to_a_button_of_a_very_tall_row_brings_it_into_view() {
    let mut data = data(None, None);
    data.toasts[0].text = "palabra ".repeat(120);
    let key = data.toasts[0].key();
    let mut ui = Ui { selected: Some(key), focus: Some(Hit::Dismiss(key)), ..Ui::default() };
    let scene = scene_of(&mut ui, &data, (340, 400), 1.0, &theme("gruvbox"));
    assert!(scene.hits(&data, ui.scroll).iter().any(|(hit, r)| *hit == Hit::Dismiss(key) && r.h >= 24), "{}", ui.scroll);
}

#[test]
#[ignore = "mide el costo de un cuadro; correr con --release --ignored --nocapture"]
fn bench_render_a_long_list() {
    let mut data = data(None, None);
    for n in 0..60 {
        let mut toast = data.toasts[n % 5].clone();
        toast.id = 1000 + n as i64;
        data.toasts.push(toast);
    }
    let (theme, size) = (theme("gruvbox"), (510, 1560));
    let mut ui = Ui { expanded: HashSet::from([(Section::Today, "store".to_string())]), ..Ui::default() };
    let scene = scene_of(&mut ui, &data, size, 1.5, &theme);
    let mut buf = vec![0u32; (size.0 * size.1) as usize];
    let start = std::time::Instant::now();
    for _ in 0..100 {
        render(&mut buf, &scene, &data, &ui, &Motion::default(), &Look { size, theme: &theme, scale: 1.5 }, &|_, _, _| None);
    }
    println!("{} elementos, {:.2} ms por cuadro", scene.placed.len(), start.elapsed().as_secs_f64() * 10.0);
}

// La lista cambia con la disposición anterior todavía armada: descartar, borrar todo, vencer o llegar un aviso.
#[test]
fn rebuilding_after_the_list_changes_slides_from_the_right_items() {
    let theme = theme("gruvbox");
    let mut panel = Panel::new(HWND::default(), theme);
    (panel.rect, panel.scale) = (R { x: 0, y: 0, w: 340, h: 900 }, 1.0);
    panel.data = data(None, None);
    panel.rebuild(true);
    let oldest = Id::Row((NOW - 1600 * MIN, 1600));
    for change in [
        |data: &mut Data| drop(data.toasts.remove(0)),
        |data: &mut Data| data.toasts.insert(0, Toast { id: -1, arrival: NOW, ..data.toasts[0].clone() }),
        |data: &mut Data| data.toasts.truncate(1),
        |data: &mut Data| data.toasts.clear(),
    ] {
        let before: HashMap<_, _> = panel.scene.slots(panel.ui.scroll, 1.0).into_iter().collect();
        panel.motion = Motion::default();
        change(&mut panel.data);
        panel.rebuild(false);
        for (id, slot) in &panel.motion.from {
            assert!(before.get(id).is_none_or(|old| old == slot), "{:?}", id == &oldest);
        }
    }
    assert!(panel.scene.placed.is_empty());
}

#[test]
fn only_known_picture_formats_reach_a_decoder() {
    let dir = std::env::temp_dir().join(format!("winarchy-center-magic-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fake = dir.join("photo.png");
    std::fs::write(&fake, b"<svg xmlns='http://www.w3.org/2000/svg'/>").unwrap();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        assert!(load_file(&fake.to_string_lossy(), 8, 8).is_none());
        let real = dir.join("photo.tmp");
        write_bmp(&real, &[0xff20_4060u32; 16], (4, 4), 0);
        assert_eq!(load_file(&real.to_string_lossy(), 2, 2).map(|p| p.len()), Some(4));
        CoUninitialize();
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_panel_leaves_the_dock_free() {
    assert_eq!(place((0, 0, 1920, 1080), true, true, 1.0, 340), R { x: 1570, y: 10, w: 340, h: 1006 });
    assert_eq!(place((0, 0, 1920, 1080), false, true, 1.0, 340), R { x: 1570, y: 64, w: 340, h: 1006 });
    assert_eq!(place((1920, 0, 4480, 1440), true, false, 1.5, 340), R { x: 3955, y: 15, w: 510, h: 1410 });
}

#[test]
#[ignore = "escribe BMPs en %TEMP%\\winarchy-center para revisar el panel"]
fn render_preview() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dir = std::env::temp_dir().join("winarchy-center");
        std::fs::create_dir_all(&dir).unwrap();
        // foto inventada de 64×48: franjas, sin extensión de imagen como las que guardan las apps
        let source = dir.join("photo.tmp");
        let stripes: Vec<u32> = (0..64 * 48).map(|i| if (i % 64 / 8) % 2 == 0 { 0xFFD8_A657 } else { 0xFFA9_B665 }).collect();
        write_bmp(&source, &stripes, (64, 48), 0);
        let photo = Photo { path: source.to_string_lossy().into_owned(), round: true };
        for (scale, tag) in [(1.0f32, "100"), (1.25, "125"), (1.5, "150"), (2.0, "200")] {
            let size = (px(model::WIDTH_DIP, scale), px(900, scale));
            let shots: [(&str, Data, Ui, &str); 8] = [
                ("default", data(Some(photo.clone()), Some(photo.path.clone())), Ui::default(), "gruvbox"),
                ("hover-focus", { let mut d = data(None, None); d.quiet = true; d }, Ui { hover: Some(Hit::Close((NOW - 4 * MIN, 4))), focus: Some(Hit::Chip(Some("store".into()))), ..Ui::default() }, "gruvbox"),
                ("expanded-scrolled", data(None, None), Ui { expanded: HashSet::from([(Section::Today, "store".to_string())]), selected: Some((NOW - 190 * MIN, 190)), ..Ui::default() }, "gruvbox"),
                ("empty", Data { now: NOW, ..Data::default() }, Ui::default(), "gruvbox"),
                ("flexoki-light", data(None, None), Ui { focus: Some(Hit::Clear), hover: Some(Hit::Stack(Section::Today, "store".into())), ..Ui::default() }, "flexoki-light"),
                ("matte-black", data(None, None), Ui { focus: Some(Hit::Stack(Section::Today, "store".into())), ..Ui::default() }, "matte-black"),
                ("rose-pine", data(None, None), Ui { hover: Some(Hit::Row((NOW - 32 * MIN, 32))), ..Ui::default() }, "rose-pine"),
                ("quiet-empty", Data { now: NOW, quiet: true, ..Data::default() }, Ui::default(), "catppuccin-latte"),
            ];
            for (name, data, ui, palette) in shots {
                let buf = picture(&data, ui, size, scale, &theme(palette));
                write_bmp(&dir.join(format!("{name}-{tag}.bmp")), &buf, size, 0x0050_4945);
            }
            // cuadros intermedios al pasar la selección de la segunda fila a la primera
            let (data, theme) = (data(None, None), theme("gruvbox"));
            let look = Look { size, theme: &theme, scale };
            let mut ui = Ui { selected: Some(data.toasts[1].key()), ..Ui::default() };
            let old = scene_of(&mut ui, &data, size, scale, &theme);
            ui.selected = Some(data.toasts[0].key());
            let new = scene_of(&mut ui, &data, size, scale, &theme);
            let from = transition(&old.slots(0, scale).into_iter().collect(), &new.slots(0, scale)).unwrap();
            for (name, layout) in [("frame-00", 0.0), ("frame-25", 0.25), ("frame-50", 0.5), ("frame-75", 0.75)] {
                let motion = Motion { from: from.clone(), layout, fresh: ui.selected.map(Id::Row), ..Motion::default() };
                let mut buf = vec![0u32; (size.0 * size.1) as usize];
                render(&mut buf, &new, &data, &ui, &motion, &look, &|_, _, _| None);
                write_bmp(&dir.join(format!("{name}-{tag}.bmp")), &buf, size, 0x0050_4945);
            }
        }
        println!("{}", dir.display());
        CoUninitialize();
    }
}
