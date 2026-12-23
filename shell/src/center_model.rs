// Lógica del panel de notificaciones, sin ventana: secciones, apilado por app, selección y geometría.
use crate::calendar::{civil_from_days, MIN_DAY};
use crate::layout::{px, R};
use crate::wpn::{Key, Toast, UNIX_TO_FILETIME};
use std::collections::HashSet;

pub const WIDTH_DIP: i32 = 340;
pub const INSET_DIP: i32 = 10;
pub const STACK_SHOWN: usize = 3;
const RECENT_TICKS: i64 = 15 * 60 * 10_000_000;
const BODY_LINES: i32 = 2;
const SIDE_DIP: i32 = 8;
const PAD_DIP: i32 = 8;
pub const AVATAR_DIP: i32 = 28;
const TITLE_DIP: i32 = 18;
const BUTTON_DIP: i32 = 24;
const CLOSE_DIP: i32 = 24;
const IMAGE_DIP: i32 = 96;
// lo que asoma de las tarjetas bajo una pila cerrada
pub const EDGES_DIP: i32 = 10;
const FOOTER_DIP: i32 = 44;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Section {
    Now,
    Today,
    Older,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Entry {
    Heading(Section),
    Stack { app: String, section: Section, hidden: usize, open: bool },
    // `edges`: última fila de una pila cerrada, con los bordes de las que quedan debajo
    Row { index: usize, stacked: bool, edges: bool },
}

pub fn app_of(toast: &Toast) -> &str {
    toast.app.as_deref().unwrap_or_default()
}

fn local_minutes(filetime: i64, utc_offset_min: i64) -> i64 {
    (filetime - UNIX_TO_FILETIME as i64) / 600_000_000 + utc_offset_min
}

pub fn section(arrival: i64, now: i64, utc_offset_min: i64) -> Section {
    if now - arrival < RECENT_TICKS {
        Section::Now
    } else if local_minutes(arrival, utc_offset_min).div_euclid(MIN_DAY) == local_minutes(now, utc_offset_min).div_euclid(MIN_DAY) {
        Section::Today
    } else {
        Section::Older
    }
}

// Hora para lo de hoy, día/mes para lo anterior.
pub fn time_label(arrival: i64, now: i64, utc_offset_min: i64) -> String {
    let at = local_minutes(arrival, utc_offset_min);
    let (day, minute) = (at.div_euclid(MIN_DAY), at.rem_euclid(MIN_DAY));
    if day == local_minutes(now, utc_offset_min).div_euclid(MIN_DAY) {
        format!("{:02}:{:02}", minute / 60, minute % 60)
    } else {
        let (_, month, date) = civil_from_days(day);
        format!("{date:02}/{month:02}")
    }
}

// Apps con avisos, de la que más tiene a la que menos; a igual cantidad, primero la del aviso más nuevo.
pub fn apps(toasts: &[Toast]) -> Vec<(String, usize)> {
    let mut found: Vec<(String, usize)> = Vec::new();
    for toast in toasts {
        match found.iter_mut().find(|(app, _)| app == app_of(toast)) {
            Some((_, n)) => *n += 1,
            None => found.push((app_of(toast).to_string(), 1)),
        }
    }
    found.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    found
}

// `toasts` viene del más nuevo al más viejo. Una app con más de `STACK_SHOWN` en una sección se junta donde está su aviso más nuevo.
pub fn entries(toasts: &[Toast], filter: Option<&str>, open: &HashSet<(Section, String)>, now: i64, utc_offset_min: i64) -> Vec<Entry> {
    let mut out = Vec::new();
    for current in [Section::Now, Section::Today, Section::Older] {
        let here: Vec<usize> = (0..toasts.len())
            .filter(|i| section(toasts[*i].arrival, now, utc_offset_min) == current && filter.is_none_or(|app| app_of(&toasts[*i]) == app))
            .collect();
        if here.is_empty() {
            continue;
        }
        out.push(Entry::Heading(current));
        let mut stacked: HashSet<&str> = HashSet::new();
        for &index in &here {
            let app = app_of(&toasts[index]);
            let same: Vec<usize> = here.iter().copied().filter(|i| app_of(&toasts[*i]) == app).collect();
            if filter.is_some() || same.len() <= STACK_SHOWN {
                out.push(Entry::Row { index, stacked: false, edges: false });
            } else if stacked.insert(app) {
                let expanded = open.contains(&(current, app.to_string()));
                let shown = if expanded { same.len() } else { STACK_SHOWN };
                out.push(Entry::Stack { app: app.to_string(), section: current, hidden: same.len() - STACK_SHOWN, open: expanded });
                out.extend(same.iter().take(shown).enumerate().map(|(n, &index)| Entry::Row { index, stacked: true, edges: !expanded && n + 1 == shown }));
            }
        }
    }
    out
}

pub fn visible(entries: &[Entry], toasts: &[Toast]) -> Vec<Key> {
    entries.iter().filter_map(|e| match e { Entry::Row { index, .. } => toasts.get(*index).map(Toast::key), _ => None }).collect()
}

pub fn step<K: PartialEq + Clone>(keys: &[K], selected: Option<K>, delta: i32) -> Option<K> {
    let at = selected.and_then(|s| keys.iter().position(|k| *k == s));
    // sin elegida se parte de antes de la primera
    let next = at.map_or(-1, |i| i as i32).saturating_add(delta).clamp(0, (keys.len() as i32 - 1).max(0));
    keys.get(next as usize).cloned()
}

// Selección que sobrevive a un cambio de la lista: la misma fila si sigue, si no la que ocupó su lugar.
pub fn keep<K: PartialEq + Clone>(before: &[K], after: &[K], selected: Option<K>) -> Option<K> {
    let Some(selected) = selected else { return after.first().cloned() };
    if after.contains(&selected) {
        return Some(selected);
    }
    let at = before.iter().position(|k| *k == selected).unwrap_or(0);
    after.get(at.min(after.len().saturating_sub(1))).cloned()
}

#[derive(Clone, PartialEq, Debug)]
pub struct Row {
    pub rect: R,
    pub avatar: R,
    pub title: R,
    pub time: R,
    pub close: R,
    pub body: R,
    pub image: Option<R>,
    pub open: Option<R>,
    pub dismiss: Option<R>,
}

// Medidas en px que dependen de la fuente.
pub struct Sizes {
    pub width: i32,
    pub scale: f32,
    pub line: i32,
    pub time: i32,
}

// Lo que agrega la fila elegida: su imagen y el ancho de sus botones (sin Abrir si no hay app).
pub struct Detail {
    pub image: bool,
    pub open: Option<i32>,
    pub dismiss: i32,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Placed {
    Heading(Section, R),
    Stack { app: String, section: Section, hidden: usize, open: bool, rect: R },
    Row { index: usize, stacked: bool, edges: bool, row: Row },
}

// Apila las entradas de arriba hacia abajo, en coordenadas de la lista sin desplazar; devuelve también el alto total.
// `text` mide el alto del cuerpo a un ancho dado; la fila elegida lo muestra entero, con lo que diga `detail`.
pub fn list(entries: &[Entry], sizes: &Sizes, selected: Option<usize>, mut text: impl FnMut(usize, i32) -> i32, detail: impl Fn(usize) -> Detail) -> (Vec<Placed>, i32) {
    let &Sizes { width, scale, line, time: time_w } = sizes;
    let (side, pad, gap) = (px(SIDE_DIP, scale), px(crate::tune::space(PAD_DIP), scale), px(4, scale));
    let mut y = 0;
    let mut out = Vec::new();
    for entry in entries {
        match entry {
            Entry::Heading(section) => {
                let rect = R { x: side * 2, y, w: width - side * 4, h: px(crate::tune::space(26), scale) };
                y += rect.h;
                out.push(Placed::Heading(*section, rect));
            }
            Entry::Stack { app, section, hidden, open } => {
                let rect = R { x: side, y, w: width - side * 2, h: px(crate::tune::space(28), scale) };
                y += rect.h + gap;
                out.push(Placed::Stack { app: app.clone(), section: *section, hidden: *hidden, open: *open, rect });
            }
            Entry::Row { index, stacked, edges } => {
                let avatar = R { x: side + pad, y: y + pad, w: px(AVATAR_DIP, scale), h: px(AVATAR_DIP, scale) };
                let left = avatar.x + avatar.w + px(10, scale);
                let wide = width - side - pad - left;
                let time = R { x: left + wide - time_w, y: y + pad, w: time_w, h: px(TITLE_DIP, scale) };
                let title = R { x: left, y: y + pad, w: time.x - left - px(6, scale), h: time.h };
                let mark = px(CLOSE_DIP, scale);
                let close = R { x: time.x + time.w - mark, y: time.y + (time.h - mark) / 2, w: mark, h: mark };
                let chosen = selected == Some(*index);
                let measured = text(*index, wide);
                let body = R { x: left, y: title.y + title.h, w: wide, h: if chosen { measured } else { measured.min(line * BODY_LINES) } };
                let mut bottom = (body.y + body.h).max(avatar.y + avatar.h);
                let (mut image, mut open, mut dismiss) = (None, None, None);
                if chosen {
                    let extra = detail(*index);
                    if extra.image {
                        let at = R { x: left, y: bottom + px(8, scale), w: wide, h: px(IMAGE_DIP, scale) };
                        bottom = at.y + at.h;
                        image = Some(at);
                    }
                    let mut at = R { x: left, y: bottom + px(8, scale), w: 0, h: px(BUTTON_DIP, scale) };
                    if let Some(w) = extra.open {
                        let button = R { w: w.min(wide - extra.dismiss - px(6, scale)), ..at };
                        open = Some(button);
                        at.x += button.w + px(6, scale);
                    }
                    dismiss = Some(R { w: extra.dismiss, ..at });
                    bottom = at.y + at.h;
                }
                let rect = R { x: side, y, w: width - side * 2, h: bottom + pad - y };
                y += rect.h + gap + if *edges { px(EDGES_DIP, scale) } else { 0 };
                out.push(Placed::Row { index: *index, stacked: *stacked, edges: *edges, row: Row { rect, avatar, title, time, close, body, image, open, dismiss } });
            }
        }
    }
    (out, y)
}

#[derive(Clone, PartialEq, Debug)]
pub struct Frame {
    pub size: (i32, i32),
    pub title: R,
    pub quiet: R,
    pub clear: R,
    pub chips: Vec<R>,
    pub list: R,
    pub footer: R,
}

// Cabecera, chips (en tantas líneas como hagan falta), lista y pie.
pub fn frame(size: (i32, i32), scale: f32, quiet_w: i32, clear_w: i32, chip_widths: &[i32]) -> Frame {
    let (pad, gap) = (px(14, scale), px(6, scale));
    let button = px(BUTTON_DIP, scale);
    let top = px(crate::tune::space(12), scale);
    let clear = R { x: size.0 - pad - clear_w, y: top, w: clear_w, h: button };
    let quiet = R { x: clear.x - gap - quiet_w, w: quiet_w, ..clear };
    let title = R { x: pad, y: top, w: quiet.x - gap - pad, h: button };
    let (mut x, mut y) = (pad, top + button + px(crate::tune::space(10), scale));
    let mut chips = Vec::new();
    for &w in chip_widths {
        if x > pad && x + w > size.0 - pad {
            (x, y) = (pad, y + button + gap);
        }
        chips.push(R { x, y, w, h: button });
        x += w + gap;
    }
    let list_top = y + if chips.is_empty() { 0 } else { button + px(crate::tune::space(6), scale) };
    let tall = px(crate::tune::space(FOOTER_DIP), scale);
    let footer = R { x: 0, y: size.1 - tall, w: size.0, h: tall };
    Frame { size, title, quiet, clear, chips, list: R { x: 0, y: list_top, w: size.0, h: (footer.y - list_top).max(0) }, footer }
}

pub fn clamp_scroll(scroll: i32, total: i32, view: i32) -> i32 {
    scroll.clamp(0, (total - view).max(0))
}

// Desplazamiento mínimo para que `rect` quede a la vista; si no entra, muestra su comienzo.
pub fn reveal(scroll: i32, rect: R, view: i32) -> i32 {
    if rect.y < scroll || rect.h > view {
        rect.y
    } else {
        scroll.max(rect.y + rect.h - view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 600_000_000;
    // 12:00 UTC de un día cualquiera
    const NOW: i64 = UNIX_TO_FILETIME as i64 + (20_000 * 1440 + 720) * MIN;

    fn toast(app: &str, minutes_ago: i64) -> Toast {
        Toast { id: minutes_ago, arrival: NOW - minutes_ago * MIN, app: Some(app.into()), ..Default::default() }
    }

    #[test]
    fn sections_split_at_fifteen_minutes_and_at_local_midnight() {
        assert_eq!(section(NOW - 15 * MIN + 1, NOW, 0), Section::Now);
        assert_eq!(section(NOW - 15 * MIN, NOW, 0), Section::Today);
        assert_eq!(section(NOW - 720 * MIN, NOW, 0), Section::Today);
        assert_eq!(section(NOW - 721 * MIN, NOW, 0), Section::Older);
        // en UTC-3 la medianoche local fue hace 9 horas
        assert_eq!(section(NOW - 541 * MIN, NOW, -180), Section::Older);
        // recién llegado sigue siendo reciente aunque sea de ayer
        assert_eq!(section(NOW - 721 * MIN, NOW - 710 * MIN, 0), Section::Now);
    }

    #[test]
    fn time_is_the_clock_today_and_the_date_before() {
        assert_eq!(time_label(NOW - 25 * MIN, NOW, 0), "11:35");
        assert!(time_label(NOW - 1440 * MIN, NOW, 0).contains('/'));
    }

    #[test]
    fn a_noisy_app_stacks_at_its_newest_notice_and_shows_three() {
        let toasts: Vec<Toast> = [("chat", 20), ("store", 21), ("chat", 22), ("store", 23), ("store", 24), ("store", 25), ("mail", 26), ("store", 27)].map(|(a, m)| toast(a, m)).into();
        let row = |index| Entry::Row { index, stacked: false, edges: false };
        let held = |index, edges| Entry::Row { index, stacked: true, edges };
        let stack = |open| Entry::Stack { app: "store".into(), section: Section::Today, hidden: 2, open };
        let closed = entries(&toasts, None, &HashSet::new(), NOW, 0);
        assert_eq!(closed, [Entry::Heading(Section::Today), row(0), stack(false), held(1, false), held(3, false), held(4, true), row(2), row(6)]);
        let open = entries(&toasts, None, &HashSet::from([(Section::Today, "store".to_string())]), NOW, 0);
        assert_eq!(open[2..8], [stack(true), held(1, false), held(3, false), held(4, false), held(5, false), held(7, false)]);
    }

    #[test]
    fn three_notices_do_not_stack_and_a_filter_shows_everything() {
        let three: Vec<Toast> = (20..23).map(|m| toast("chat", m)).collect();
        assert!(entries(&three, None, &HashSet::new(), NOW, 0).iter().all(|e| !matches!(e, Entry::Stack { .. })));
        let many: Vec<Toast> = (20..30).map(|m| toast("chat", m)).chain([toast("mail", 40)]).collect();
        let filtered = entries(&many, Some("chat"), &HashSet::new(), NOW, 0);
        assert_eq!(visible(&filtered, &many).len(), 10);
    }

    #[test]
    fn a_stack_is_counted_per_section() {
        let toasts: Vec<Toast> = [1, 2, 20, 21].map(|m| toast("chat", m)).into();
        assert!(entries(&toasts, None, &HashSet::new(), NOW, 0).iter().all(|e| !matches!(e, Entry::Stack { .. })));
    }

    #[test]
    fn chips_go_by_count_then_by_newest() {
        let toasts: Vec<Toast> = [("a", 1), ("b", 2), ("c", 3), ("c", 4)].map(|(a, m)| toast(a, m)).into();
        assert_eq!(apps(&toasts), [("c".to_string(), 2), ("a".to_string(), 1), ("b".to_string(), 1)]);
    }

    #[test]
    fn selection_steps_clamps_and_survives_removal() {
        let keys = [(3, 3), (2, 2), (1, 1)];
        assert_eq!(step(&keys, None, 1), Some((3, 3)));
        assert_eq!(step(&keys, Some((3, 3)), -1), Some((3, 3)));
        assert_eq!(step(&keys, Some((3, 3)), i32::MAX), Some((1, 1)));
        assert_eq!(step(&[], Some((3, 3)), 1), None);
        assert_eq!(keep(&keys, &[(3, 3), (1, 1)], Some((2, 2))), Some((1, 1)));
        assert_eq!(keep(&keys, &[(3, 3), (2, 2)], Some((1, 1))), Some((2, 2)));
        assert_eq!(keep(&keys, &[(9, 9), (3, 3)], Some((3, 3))), Some((3, 3)));
        assert_eq!(keep(&keys, &[], Some((3, 3))), None);
    }

    #[test]
    fn rows_stack_without_overlap_and_the_selected_one_grows_with_buttons() {
        let toasts: Vec<Toast> = (20..22).map(|m| toast("chat", m)).collect();
        let e = entries(&toasts, None, &HashSet::new(), NOW, 0);
        let sizes = Sizes { width: 340, scale: 1.0, line: 17, time: 40 };
        let (placed, total) = list(&e, &sizes, Some(0), |_, _| 17 * 40, |_| Detail { image: true, open: Some(90), dismiss: 70 });
        let rows: Vec<&Row> = placed.iter().filter_map(|p| match p { Placed::Row { row, .. } => Some(row), _ => None }).collect();
        // la elegida muestra el texto entero
        assert_eq!((rows[0].body.h, rows[1].body.h), (17 * 40, 17 * BODY_LINES));
        assert!(rows[0].open.is_some() && rows[1].open.is_none() && rows[1].image.is_none());
        let (image, open, dismiss) = (rows[0].image.unwrap(), rows[0].open.unwrap(), rows[0].dismiss.unwrap());
        assert!(rows[0].body.y + rows[0].body.h <= image.y && image.y + image.h <= open.y);
        assert!(open.x + open.w < dismiss.x && dismiss.y + dismiss.h <= rows[0].rect.y + rows[0].rect.h);
        assert!(rows.iter().all(|r| r.close.w >= 24 && r.close.h >= 24 && r.close.y >= r.rect.y));
        let (alone, _) = list(&e, &sizes, Some(0), |_, _| 17, |_| Detail { image: false, open: None, dismiss: 70 });
        let Placed::Row { row, .. } = &alone[1] else { panic!() };
        assert!(row.open.is_none() && row.dismiss.is_some_and(|d| d.x == row.body.x));
        assert!(rows[0].rect.y + rows[0].rect.h <= rows[1].rect.y);
        assert!(total >= rows[1].rect.y + rows[1].rect.h);
    }

    #[test]
    fn chips_wrap_and_the_list_fills_the_space_between() {
        let f = frame((340, 800), 1.0, 108, 75, &[60, 120, 120, 120]);
        assert_eq!(f.chips[0].y, f.chips[1].y);
        assert!(f.chips[3].y > f.chips[0].y);
        assert!(f.chips.iter().all(|c| c.x + c.w <= 340 - 14));
        assert!(f.list.y >= f.chips[3].y + f.chips[3].h);
        assert_eq!(f.list.y + f.list.h, f.footer.y);
        assert!(f.title.x + f.title.w < f.quiet.x && f.quiet.x + f.quiet.w < f.clear.x);
    }

    #[test]
    fn scrolling_stays_in_range_and_reveals_the_selection() {
        assert_eq!((clamp_scroll(-5, 900, 500), clamp_scroll(999, 900, 500), clamp_scroll(30, 100, 500)), (0, 400, 0));
        let row = |y, h| R { x: 0, y, w: 10, h };
        assert_eq!(reveal(100, row(40, 50), 500), 40);
        assert_eq!(reveal(0, row(480, 60), 500), 40);
        assert_eq!(reveal(100, row(200, 60), 500), 100);
        assert_eq!(reveal(0, row(300, 900), 500), 300);
    }
}
