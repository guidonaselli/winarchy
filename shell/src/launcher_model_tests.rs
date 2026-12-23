use super::*;

const TREE: &str = r#"{"text":"Winarchy","kids":[
 {"text":"Esta ventana","hint":"wezterm · repo","late":"window","kids":[{"text":"wezterm · repo","late":"windows"},{"text":"Hacer flotar","run":1},{"text":"Es un juego","run":2}]},
 {"text":"Apps","late":"apps","kids":[
   {"text":"7-Zip File Manager","open":"a7"},{"text":"Discord","open":"ad"},{"text":"Reset settings","open":"ar"},{"text":"Settings","open":"as"},
   {"text":"Tokyo Drift","open":"at"},{"text":"Visual Studio Code","open":"av"},{"text":"WezTerm","open":"aw"},{"text":"Configuración","open":"ac"}]},
 {"text":"Apariencia","kids":[{"text":"Elegir tema","kids":[{"text":"gruvbox","run":3},{"text":"tokyo-night","run":4,"current":true}]},{"text":"Elegir fondo","kids":[{"header":true,"text":"Este tema no tiene fondos"}]}]},
 {"text":"Mosaico","kids":[{"text":"Pausar mosaico","run":5}]},
 {"text":"Sistema","kids":[{"text":"Bloquear","run":6},{"text":"Reiniciar","run":7,"danger":true},{"text":"Apagar","run":8,"danger":true},{"text":"Configuración","run":9}]}]}"#;

fn open_at(path: &[usize]) -> Launcher {
    Launcher::new(serde_json::from_str(TREE).unwrap(), path.to_vec(), 5)
}

fn open() -> Launcher {
    open_at(&[])
}

fn texts(l: &Launcher) -> Vec<&str> {
    l.rows.iter().map(|r| l.entry(r).text.as_str()).collect()
}

fn typed(l: &mut Launcher, text: &str) {
    l.edit(Edit::Clear);
    l.edit(Edit::Insert(text));
}

fn hits(text: &str) -> Vec<String> {
    let mut l = open();
    typed(&mut l, text);
    texts(&l).into_iter().map(str::to_string).collect()
}

#[test]
fn a_search_ranks_exact_then_prefix_then_word_and_apps_win_ties() {
    assert_eq!(hits("settings"), ["Settings", "Reset settings"]);
    assert_eq!(hits("configuracion"), ["Configuración", "Configuración"]);
    let mut l = open();
    typed(&mut l, "CONFIGURACIÓN");
    assert_eq!(l.enter(), Act::Open("ac".into()));
    assert_eq!(hits("tokyo"), ["Tokyo Drift", "tokyo-night"]);
    assert_eq!(hits("zip"), ["7-Zip File Manager"]);
    assert_eq!(hits("term"), ["WezTerm"]);
}

#[test]
fn words_match_in_any_order_and_through_the_menu_they_live_in() {
    assert_eq!(hits("sistema reiniciar"), ["Reiniciar"]);
    assert_eq!(hits("code visual"), ["Visual Studio Code"]);
    assert_eq!(hits("vscode"), ["Visual Studio Code"]);
    assert_eq!(hits("vs code"), ["Visual Studio Code"]);
    // el nombre del submenú solo no trae a todos sus hijos
    assert_eq!(hits("sistema"), ["Sistema"]);
    assert!(hits("eiiciar").is_empty());
}

#[test]
fn letters_inside_a_word_match_only_within_a_submenu() {
    assert!(hits("scord").is_empty());
    let mut l = open_at(&[1]);
    typed(&mut l, "scord");
    assert_eq!(texts(&l), ["Discord"]);
    assert_eq!(l.rows[0].marks, [2, 3, 4, 5, 6]);
}

#[test]
fn blank_and_symbol_queries_do_not_break_the_list() {
    assert_eq!(hits("   ").len(), 5);
    assert!(hits("?").is_empty());
    assert!(hits("🦀").is_empty());
    assert!(hits(&"ab ".repeat(60)).is_empty());
    assert!(hits(&"a".repeat(200)).is_empty());
    let mut l = open();
    typed(&mut l, "zzz");
    assert_eq!(l.enter(), Act::None);
    l.step(1);
    l.step(-10);
    assert_eq!((l.sel, l.count()), (0, 0));
}

#[test]
fn a_dangerous_action_needs_two_enters_on_the_same_row() {
    let mut l = open_at(&[4]);
    l.step(1);
    assert_eq!(l.enter(), Act::Changed);
    assert!(l.armed);
    assert_eq!(l.enter(), Act::Run { index: 7, confirmed: true });

    l.step(1);
    assert!(!l.armed);
    l.enter();
    l.edit(Edit::Insert("rei"));
    assert!(!l.armed);
    assert_eq!(l.enter(), Act::Changed);
    assert!(l.escape());
    assert!(!l.armed && l.searching());
}

#[test]
fn escape_undoes_one_step_at_a_time_and_then_closes() {
    let mut l = open();
    typed(&mut l, "apariencia");
    assert_eq!(l.enter(), Act::Changed);
    typed(&mut l, "tok");
    assert!(l.escape() && !l.searching() && !l.at_root());
    assert!(l.escape() && l.at_root());
    assert_eq!(l.search.text, "apariencia");
    assert!(l.escape() && !l.searching());
    assert!(!l.escape());
}

#[test]
fn a_menu_opened_inside_a_submenu_closes_with_escape_and_goes_up_with_left() {
    let mut l = open_at(&[4]);
    assert_eq!(l.crumb(), "Sistema");
    assert!(!l.escape());
    assert!(l.leave() && l.at_root());
    assert_eq!(l.sel, 4);
    assert!(!l.leave());
    assert!(open_at(&[9, 9]).at_root());
    assert!(open_at(&[4, 0]).at_root());
}

#[test]
fn going_back_restores_the_row_and_the_scroll() {
    let mut l = open_at(&[1]);
    l.step(-1);
    assert_eq!((l.sel, l.top), (7, 3));
    l.step(1);
    assert_eq!((l.sel, l.top), (0, 0));
    l.step(12);
    assert_eq!(l.sel, 7);
    l.wheel(-100);
    assert_eq!((l.sel, l.top), (7, 0));

    let mut l = open();
    l.step(2);
    assert!(l.enter_menu() && l.enter_menu());
    assert_eq!(l.crumb(), "Apariencia › Elegir tema");
    assert!(!l.enter_menu());
    assert!(l.leave() && l.leave());
    assert_eq!(l.sel, 2);
}

#[test]
fn headers_are_never_chosen_nor_found() {
    let mut l = open_at(&[2, 1]);
    assert_eq!((l.count(), l.enter()), (0, Act::None));
    l.step(1);
    assert!(!l.select(0) && l.selected().is_none());
    assert!(hits("este tema").is_empty());
}

#[test]
fn a_choice_scrolled_out_of_sight_is_shown_before_it_runs() {
    let mut l = open_at(&[1]);
    l.wheel(3);
    assert_eq!((l.enter(), l.top), (Act::Changed, 0));
    assert_eq!(l.enter(), Act::Open("a7".into()));

    l.wheel(3);
    assert!(l.open_actions(vec![action("x", 1)]) && !l.at_root() && texts(&l).len() == 8);
    assert!(l.open_actions(vec![action("x", 1)]));
    assert_eq!(texts(&l), ["x"]);

    let mut l = Launcher::new(serde_json::from_str(TREE).unwrap(), vec![4], 2);
    l.step(1);
    assert_eq!((l.enter(), l.armed), (Act::Changed, true));
    l.wheel(2);
    assert_eq!(l.enter(), Act::Changed);
    assert_eq!(l.enter(), Act::Run { index: 7, confirmed: true });
}

#[test]
fn a_list_opens_on_the_active_value_and_a_search_on_its_best_match() {
    let mut l = open_at(&[2, 0]);
    assert_eq!(l.enter(), Act::Run { index: 4, confirmed: false });
    typed(&mut l, "o");
    assert_eq!(l.sel, 0);
    l.edit(Edit::Clear);
    assert_eq!(l.sel, 1);

    let kids = (0..9).map(|i| Entry { current: i == 8, ..action(&i.to_string(), i) }).collect();
    let l = Launcher::new(Entry { kids, ..Default::default() }, Vec::new(), 5);
    assert_eq!((l.sel, l.top), (8, 4));
}

fn action(text: &str, run: u32) -> Entry {
    Entry { text: text.into(), run: Some(run), ..Default::default() }
}

#[test]
fn late_rows_never_move_the_choice_to_another_action() {
    let mut l = open_at(&[0]);
    l.step(2);
    assert_eq!(l.entry(l.selected().unwrap()).text, "Es un juego");
    let windows = Entry { text: "wezterm · repo".into(), late: "windows".into(), ..Default::default() };
    assert!(l.fill("window", vec![windows, action("Es un juego", 2)]));
    assert_eq!(l.enter(), Act::Run { index: 2, confirmed: false });

    let mut l = open();
    typed(&mut l, "discord");
    assert!(l.fill("apps", vec![Entry { text: "Discord Canary".into(), open: "c".into(), ..Default::default() }, Entry { text: "Discord".into(), open: "ad".into(), ..Default::default() }]));
    assert_eq!(l.enter(), Act::Open("ad".into()));
    assert!(!l.fill("nada", Vec::new()) && !l.fill("", Vec::new()));
}

#[test]
fn late_rows_keep_the_submenu_the_user_is_in() {
    let mut l = open();
    assert!(l.enter_menu() && l.enter_menu());
    assert!(l.waiting());
    // el estado de la ventana llega con el usuario ya dentro de la lista de ventanas, que cambió de lugar
    let windows = Entry { text: "wezterm · repo".into(), late: "windows".into(), ..Default::default() };
    assert!(l.fill("window", vec![action("Hacer flotar", 1), windows]));
    assert!(l.fill("windows", vec![action("Discord", 11), action("Discord", 12)]));
    assert_eq!((l.crumb().as_str(), texts(&l).len(), l.waiting()), ("Esta ventana › wezterm · repo", 2, false));
    l.step(1);
    assert!(l.fill("windows", vec![action("Discord", 12), action("Discord", 11)]));
    assert_eq!(l.enter(), Act::Run { index: 12, confirmed: false });

    // si el submenú donde estaba desaparece, queda en el que lo contenía
    assert!(l.fill("window", vec![action("Hacer flotar", 1)]));
    assert_eq!(l.crumb(), "Esta ventana");
    assert!(l.leave() && l.at_root());
}

#[test]
fn a_search_shows_where_each_result_comes_from() {
    let mut l = open();
    typed(&mut l, "gruv");
    assert_eq!(l.trail(&l.rows[0]), "Apariencia › Elegir tema");
    assert_eq!(l.rows[0].marks, [0, 1, 2, 3]);
    let mut l = open_at(&[2]);
    typed(&mut l, "gruv");
    assert_eq!(l.trail(&l.rows[0]), "Elegir tema");
}

#[test]
fn a_search_over_thousands_of_rows_stays_capped() {
    let mut l = open();
    l.fill("apps", (0..5000).map(|i| Entry { text: format!("App {i}"), open: format!("o{i}"), ..Default::default() }).collect());
    typed(&mut l, "app");
    assert_eq!(l.rows.len(), 50);
    assert_eq!(l.entry(&l.rows[0]).text, "App 0");
}

fn with_files() -> Launcher {
    let mut root: Entry = serde_json::from_str(TREE).unwrap();
    root.kids.push(Entry { text: "Files".into(), late: FILES.into(), ..Default::default() });
    Launcher::new(root, Vec::new(), 12)
}

fn files(names: &[&str]) -> Option<Vec<Entry>> {
    Some(names.iter().map(|n| Entry { text: (*n).into(), hint: r"C:\docs".into(), open: format!(r"C:\docs\{n}"), file: true, ..Default::default() }).collect())
}

fn names(l: &Launcher) -> Vec<&str> {
    l.rows.iter().map(|r| l.entry(r)).filter(|e| e.file).map(|e| e.text.as_str()).collect()
}

#[test]
fn files_of_another_search_are_dropped_and_old_ones_stay_only_while_they_match() {
    let mut l = with_files();
    assert!(!l.set_files("zq", files(&["zq.txt"]), "Files", true, false), "nothing was searched");
    typed(&mut l, "zq");
    assert_eq!((l.wants_files(), l.waiting()), (Some("zq"), true));
    assert!(!l.set_files("z", files(&["z.txt"]), "Files", true, false));
    assert!(l.set_files("zq", files(&["zq one.txt", "zq two.txt"]), "Files", true, false));
    assert_eq!((names(&l), l.waiting()), (vec!["zq one.txt", "zq two.txt"], false));
    typed(&mut l, "zq tw");
    assert_eq!((names(&l), l.waiting()), (vec!["zq two.txt"], true));
    assert!(l.set_files("zq tw", files(&[]), "Files", true, false));
    assert_eq!((l.rows.len(), l.waiting()), (0, false));
    l.edit(Edit::Clear);
    assert!(l.wants_files().is_none() && !l.waiting() && names(&l).is_empty());
}

#[test]
fn results_that_arrive_do_not_move_the_choice_once_it_can_be_read() {
    let mut l = with_files();
    typed(&mut l, "zq");
    l.set_files("zq", files(&["zq b.txt", "zq c.txt"]), "Files", false, true);
    assert_eq!(texts(&l)[l.sel], "zq b.txt", "the header is never the choice");
    l.set_files("zq", files(&["zq a.txt", "zq b.txt"]), "Files", false, true);
    assert_eq!(texts(&l)[l.sel], "zq a.txt", "nobody read the list yet");
    l.set_files("zq", files(&["zq 0.txt", "zq a.txt"]), "Files", false, false);
    assert_eq!(texts(&l)[l.sel], "zq a.txt");
    l.select(l.sel);
    l.set_files("zq", files(&["zq 1.txt", "zq a.txt"]), "Files", true, true);
    assert_eq!(texts(&l)[l.sel], "zq a.txt", "pointing at it counts even when it was already chosen");
}

#[test]
fn a_silent_engine_is_said_and_never_chosen() {
    let mut l = with_files();
    typed(&mut l, "zq");
    assert!(l.set_files("zq", None, "Down", true, false));
    assert_eq!((texts(&l), l.count(), l.waiting()), (vec!["Down"], 0, false));
    assert_eq!(l.enter(), Act::None);
    assert!(l.selected().is_none() && !l.open_actions(vec![action("x", 1)]));
}

#[test]
fn a_silent_engine_offers_the_action_that_starts_it_only_while_it_is_down() {
    let mut l = with_files();
    let at = l.files_path().unwrap();
    l.root.kids[at[0]].kids = vec![action("Turn on file search", 9)];
    typed(&mut l, "zq");
    assert!(l.rows.is_empty(), "nobody answered yet");
    for _ in 0..2 {
        l.set_files("zq", None, "Down", true, false);
        assert_eq!(texts(&l), ["Down", "Turn on file search"]);
        assert_eq!(l.enter(), Act::Run { index: 9, confirmed: false });
        l.set_files("zq", files(&["zq a.txt"]), "Files", true, false);
        assert_eq!(texts(&l), ["Files", "zq a.txt"]);
    }
    typed(&mut l, "turn on");
    l.set_files(&l.search.text.clone(), files(&[]), "Files", true, false);
    assert!(l.rows.is_empty(), "with the engine up there is nothing to turn on");
}

#[test]
fn a_disk_still_being_read_is_said_even_without_results() {
    let mut l = with_files();
    typed(&mut l, "zq");
    l.set_files("zq", files(&[]), "Reading", false, false);
    assert_eq!((texts(&l), l.count(), l.waiting()), (vec!["Reading"], 0, false));
    l.set_files("zq", files(&["zq a.txt"]), "Files", true, false);
    assert_eq!(texts(&l), ["Files", "zq a.txt"]);
}

#[test]
fn inside_files_only_files_are_searched_and_it_asks_to_type() {
    let mut l = with_files();
    let at = l.rows.len() - 1;
    l.select(at);
    assert_eq!(l.enter(), Act::Changed);
    assert!(l.asks_to_type() && !l.waiting() && l.rows.is_empty());
    typed(&mut l, "lock");
    assert_eq!(l.wants_files(), Some("lock"));
    l.set_files("lock", files(&["yarn.lock"]), "Files", true, false);
    assert_eq!(texts(&l), ["yarn.lock"]);
    assert_eq!(l.trail(&l.rows[0]), r"C:\docs");
    assert_eq!(l.enter(), Act::Open(r"C:\docs\yarn.lock".into()));
}

#[test]
fn the_actions_of_a_result_close_back_to_the_same_result() {
    let mut l = with_files();
    typed(&mut l, "zq");
    l.set_files("zq", files(&["zq a.txt", "zq b.txt"]), "Files", true, false);
    l.step(1);
    let copy = Entry { text: "Copy path".into(), open: "x".into(), verb: Some(Verb::Copy), ..Default::default() };
    assert!(!l.open_actions(Vec::new()));
    assert!(l.open_actions(vec![copy.clone()]));
    assert_eq!((l.crumb().as_str(), texts(&l)), ("zq b.txt", vec!["Copy path"]));
    assert!(l.wants_files().is_none(), "typing here must not search the disk");
    assert!(!l.set_files("zq", files(&[]), "Files", true, false));
    assert!(l.escape());
    assert_eq!((l.search.text.as_str(), texts(&l)[l.sel]), ("zq", "zq b.txt"));
    let kids = l.root.kids.len();
    l.open_actions(vec![copy]);
    assert_eq!(l.enter(), Act::Do(Verb::Copy, "x".into()));
    assert!(l.leave());
    assert_eq!(l.root.kids.len(), kids, "the temporary menu is gone");
}

#[test]
fn use_breaks_ties_but_never_beats_a_better_match() {
    let app = |name: &str| Entry { text: name.into(), open: name.into(), ..Default::default() };
    let mut l = Launcher::new(Entry { kids: vec![app("Note One"), app("Note Two"), app("My Note"), app("Note")], ..Default::default() }, Vec::new(), 12);
    l.uses = [("Note Two".to_string(), 3), ("My Note".to_string(), 4_000_000)].into();
    typed(&mut l, "note");
    assert_eq!(texts(&l), ["Note", "Note Two", "Note One", "My Note"]);
}

#[test]
fn a_submenu_with_pictures_says_so_also_while_searching_in_it() {
    let pictured = Entry { text: "nord".into(), run: Some(1), pic: "a.png".into(), ..Default::default() };
    let mut l = Launcher::new(Entry { kids: vec![Entry { text: "Themes".into(), kids: vec![pictured], ..Default::default() }], ..Default::default() }, Vec::new(), 12);
    assert!(!l.pictured());
    l.enter();
    typed(&mut l, "zz");
    assert!(l.pictured());
}
