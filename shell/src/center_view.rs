// Contenido del panel: qué se muestra, dónde queda, cómo se dibuja y qué ve un lector de pantalla.
use crate::center_images::{Request, Source};
use crate::center_model::{self as model, app_of, Placed, Section};
use crate::center_paint::{Canvas, Palette};
use crate::text::REGULAR;
use crate::dock::{ease, paragraph_height, style, text_width};
use crate::i18n::{t, K};
use crate::layout::{px, R};
use crate::theme::{mix, Theme};
use crate::wpn::{self, Key, Toast};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::sync::Arc;

const MAX_CHIPS: usize = 9;
pub(crate) const RADIUS_DIP: i32 = 12;
const QUIET_DIP: i32 = 28;
const CHIP_ICON_DIP: i32 = 16;
const STACK_ICON_DIP: i32 = 18;
const QUIET_GLYPH: &str = "\u{E708}";
const CLOSE_GLYPH: &str = "\u{E711}";
const EMPTY_GLYPH: &str = "\u{EA8F}";

#[derive(Clone, PartialEq, Debug)]
pub enum Hit {
    Quiet,
    Clear,
    Chip(Option<String>),
    Stack(Section, String),
    Row(Key),
    Close(Key),
    Open(Key),
    Dismiss(Key),
}

impl Hit {
    // La fila a la que pertenece, si pertenece a una.
    pub fn row(&self) -> Option<Key> {
        match self {
            Hit::Row(k) | Hit::Close(k) | Hit::Open(k) | Hit::Dismiss(k) => Some(*k),
            _ => None,
        }
    }
}

// Lo que se muestra, sin lo que el usuario está haciendo con ello.
#[derive(Default)]
pub struct Data {
    pub toasts: Vec<Toast>,
    pub names: HashMap<String, String>,
    pub quiet: bool,
    pub now: i64,
    pub offset: i64,
}

impl Data {
    pub fn name(&self, app: &str) -> String {
        self.names.get(app).cloned().unwrap_or_else(|| if app.is_empty() { "Windows".to_string() } else { wpn::app_label(app) })
    }

    pub fn find(&self, key: Key) -> Option<&Toast> {
        self.toasts.iter().find(|t| t.key() == key)
    }

    fn time(&self, toast: &Toast) -> String {
        model::time_label(toast.arrival, self.now, self.offset)
    }

    fn open_label(&self, toast: &Toast) -> String {
        format!("{} {}", t(K::MenuOpen), self.name(app_of(toast)))
    }
}

#[derive(Default)]
pub struct Ui {
    pub filter: Option<String>,
    pub expanded: HashSet<(Section, String)>,
    pub selected: Option<Key>,
    pub focus: Option<Hit>,
    pub hover: Option<Hit>,
    // última posición del mouse sobre el panel: lo que queda debajo cambia sin que el mouse se mueva
    pub pointer: Option<(i32, i32)>,
    pub scroll: i32,
}

// Identidad de un elemento de la lista entre dos disposiciones.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Id {
    Heading(Section),
    Stack(Section, String),
    Row(Key),
}

// Franja vertical que ocupa un elemento en la lista visible: (arriba, alto).
pub type Slot = (i32, i32);

// Desde dónde parte cada elemento tras un cambio; `None` si nada se mueve o si cambió el orden, porque cruzarse los superpondría.
pub fn transition<I: Clone + Eq + Hash>(seen: &HashMap<I, Slot>, placed: &[(I, Slot)]) -> Option<HashMap<I, Slot>> {
    let mut end = None;
    let mut from = HashMap::new();
    for (id, to) in placed {
        // lo nuevo se despliega donde termina lo anterior
        let start = seen.get(id).copied().unwrap_or((end.unwrap_or(to.0), 0));
        if end.is_some_and(|end| start.0 < end) {
            return None;
        }
        end = Some(start.0 + start.1);
        from.insert(id.clone(), start);
    }
    (!seen.is_empty() && placed.iter().any(|(id, to)| from.get(id) != Some(to))).then_some(from)
}

// Avance de las transiciones; en 1.0 no queda nada moviéndose.
pub struct Motion<I = Id, H = Hit> {
    // dónde se veía cada elemento antes del último cambio
    pub from: HashMap<I, Slot>,
    pub layout: f32,
    pub fresh: Option<I>,
    pub left: Option<H>,
    pub hover: f32,
}

impl<I, H> Default for Motion<I, H> {
    fn default() -> Self {
        Motion { from: HashMap::new(), layout: 1.0, fresh: None, left: None, hover: 1.0 }
    }
}

impl<I: Eq + Hash, H> Motion<I, H> {
    // Dónde se ve ahora; interpolar arriba y alto a la vez mantiene separados a los vecinos.
    pub fn slot(&self, id: &I, to: Slot) -> Slot {
        let Some(from) = self.from.get(id) else { return to };
        let done = ease(self.layout);
        let mix = |a: i32, b: i32| (a as f32 + (b - a) as f32 * done).round() as i32;
        let top = mix(from.0, to.0);
        (top, mix(from.0 + from.1, to.0 + to.1) - top)
    }

    pub fn hover_of(&self, hover: &Option<H>, matches: impl Fn(&H) -> bool) -> f32 {
        if hover.as_ref().is_some_and(&matches) {
            ease(self.hover)
        } else if self.left.as_ref().is_some_and(&matches) {
            1.0 - ease(self.hover)
        } else {
            0.0
        }
    }
}

pub struct Look<'a> {
    pub size: (i32, i32),
    pub theme: &'a Theme,
    pub scale: f32,
}

impl Look<'_> {
    pub fn base(&self) -> i32 {
        self.theme.font_size.max(12)
    }

    pub fn small(&self) -> i32 {
        self.base() - 2
    }

    pub fn text_width(&self, text: &str, size: i32) -> i32 {
        unsafe { text_width(text, &self.theme.font_family, self.scale, size, REGULAR) }
    }

    pub fn paragraph_height(&self, text: &str, width: i32) -> i32 {
        self.paragraph_height_at(text, width, self.base() - 1)
    }

    pub fn paragraph_height_at(&self, text: &str, width: i32, size: i32) -> i32 {
        unsafe { paragraph_height(text, &self.theme.font_family, self.scale, size, width) }
    }
}

#[derive(Default)]
pub struct Scene {
    pub frame: Option<model::Frame>,
    pub chips: Vec<(Option<String>, usize)>,
    pub placed: Vec<Placed>,
    // identidad de cada elemento, en el orden de `placed`: sigue valiendo cuando la lista de avisos ya cambió
    pub ids: Vec<Id>,
    pub total: i32,
    pub keys: Vec<Key>,
}

pub fn contains(r: R, (x, y): (i32, i32)) -> bool {
    x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
}

pub fn clip(r: R, to: R) -> Option<R> {
    let (x, y) = (r.x.max(to.x), r.y.max(to.y));
    let (right, bottom) = ((r.x + r.w).min(to.x + to.w), (r.y + r.h).min(to.y + to.h));
    (right > x && bottom > y).then_some(R { x, y, w: right - x, h: bottom - y })
}

impl Scene {
    // De la lista a la ventana.
    fn shift(&self, r: R, scroll: i32) -> R {
        R { y: r.y + self.frame.as_ref().map_or(0, |f| f.list.y) - scroll, ..r }
    }

    fn id(item: &Placed, data: &Data) -> Id {
        match item {
            Placed::Heading(section, _) => Id::Heading(*section),
            Placed::Stack { app, section, .. } => Id::Stack(*section, app.clone()),
            Placed::Row { index, .. } => Id::Row(data.toasts[*index].key()),
        }
    }

    pub fn rect(item: &Placed) -> R {
        match item {
            Placed::Heading(_, rect) | Placed::Stack { rect, .. } => *rect,
            Placed::Row { row, .. } => row.rect,
        }
    }

    // Cada elemento con la franja que le toca ya quieto, contando los bordes de una pila cerrada.
    pub fn slots(&self, scroll: i32, scale: f32) -> Vec<(Id, Slot)> {
        self.ids.iter().cloned().zip(self.placed.iter().map(|item| Scene::slot(item, scroll, scale))).collect()
    }

    fn slot(item: &Placed, scroll: i32, scale: f32) -> Slot {
        let r = Scene::rect(item);
        let edges = if matches!(item, Placed::Row { edges: true, .. }) { px(model::EDGES_DIP, scale) } else { 0 };
        (r.y - scroll, r.h + edges)
    }

    // Zonas que responden al mouse, en coordenadas de la ventana y recortadas a lo visible; las de encima van después.
    pub fn hits(&self, data: &Data, scroll: i32) -> Vec<(Hit, R)> {
        let Some(frame) = &self.frame else { return Vec::new() };
        let mut hits = vec![(Hit::Quiet, frame.quiet)];
        if !data.toasts.is_empty() {
            hits.push((Hit::Clear, frame.clear));
        }
        hits.extend(self.chips.iter().zip(&frame.chips).map(|((app, _), r)| (Hit::Chip(app.clone()), *r)));
        for item in &self.placed {
            let mut add = |hit: Hit, r: R| hits.extend(clip(self.shift(r, scroll), frame.list).map(|r| (hit, r)));
            match item {
                Placed::Heading(..) => {}
                Placed::Stack { app, section, rect, .. } => add(Hit::Stack(*section, app.clone()), *rect),
                Placed::Row { index, row, .. } => {
                    let key = data.toasts[*index].key();
                    add(Hit::Row(key), row.rect);
                    add(Hit::Close(key), row.close);
                    if let Some(open) = row.open {
                        add(Hit::Open(key), open);
                    }
                    if let Some(dismiss) = row.dismiss {
                        add(Hit::Dismiss(key), dismiss);
                    }
                }
            }
        }
        hits
    }

    pub fn hit(&self, data: &Data, scroll: i32, at: (i32, i32)) -> Option<Hit> {
        self.hits(data, scroll).into_iter().rev().find(|(_, r)| contains(*r, at)).map(|(hit, _)| hit)
    }
}

fn clear_label(ui: &Ui) -> &'static str {
    t(if ui.filter.is_some() { K::CenterClearApp } else { K::CenterClear })
}

fn more_label(hidden: usize, open: bool) -> String {
    if open { t(K::CenterLess).to_string() } else { format!("+{hidden} {}", t(K::CenterMore)) }
}

fn section_label(section: Section) -> &'static str {
    t(match section { Section::Now => K::CenterNow, Section::Today => K::CenterToday, Section::Older => K::CenterOlder })
}

fn chip_label(app: &Option<String>, count: usize) -> String {
    match app {
        None => format!("{} {count}", t(K::CenterAll)),
        Some(_) => count.to_string(),
    }
}

// Calcula qué va dónde y ajusta selección, foco y desplazamiento a la lista actual. `heights` recuerda lo ya medido.
pub fn build(ui: &mut Ui, data: &Data, before: &[Key], look: &Look, heights: &mut HashMap<(Key, i32), i32>, reveal: bool) -> Scene {
    let scale = look.scale;
    let apps = model::apps(&data.toasts);
    if ui.filter.as_ref().is_some_and(|f| !apps.iter().any(|(app, _)| app == f)) {
        ui.filter = None;
    }
    let chips: Vec<(Option<String>, usize)> = if apps.is_empty() { Vec::new() } else { std::iter::once((None, data.toasts.len())).chain(apps.into_iter().take(MAX_CHIPS).map(|(app, n)| (Some(app), n))).collect() };
    let button_width = |label: &str| look.text_width(label, look.small()) + px(24, scale);
    let widths: Vec<i32> = chips.iter().map(|(app, n)| button_width(&chip_label(app, *n)) + if app.is_some() { px(CHIP_ICON_DIP + 4, scale) } else { 0 }).collect();
    let frame = model::frame(look.size, scale, px(QUIET_DIP, scale), button_width(clear_label(ui)), &widths);

    let entries = model::entries(&data.toasts, ui.filter.as_deref(), &ui.expanded, data.now, data.offset);
    let keys = model::visible(&entries, &data.toasts);
    let kept = model::keep(before, &keys, ui.selected);
    let reveal = reveal || kept != ui.selected;
    ui.selected = kept;
    let selected = ui.selected.and_then(|key| data.toasts.iter().position(|t| t.key() == key));
    let sizes = model::Sizes { width: look.size.0, scale, line: look.paragraph_height("Ag", look.size.0), time: look.text_width("00:00", look.small()) + px(4, scale) };
    let (placed, total) = model::list(
        &entries,
        &sizes,
        selected,
        |i, width| {
            let key = (data.toasts[i].key(), width);
            heights.get(&key).copied().unwrap_or_else(|| {
                let height = look.paragraph_height(&data.toasts[i].text, width);
                // un cero es una medición fallida: no se guarda
                if height > 0 {
                    heights.insert(key, height);
                }
                height
            })
        },
        |i| {
            let toast = &data.toasts[i];
            model::Detail { image: toast.image.is_some(), open: toast.app.is_some().then(|| button_width(&data.open_label(toast))), dismiss: button_width(t(K::CenterDismiss)) }
        },
    );
    let ids = placed.iter().map(|item| Scene::id(item, data)).collect();
    let scene = Scene { frame: Some(frame), chips, placed, ids, total, keys };
    settle_focus(ui, data, &scene);

    let view = scene.frame.as_ref().map_or(0, |f| f.list.h);
    if reveal {
        let target = scene.placed.iter().find(|item| match (item, &ui.focus) {
            (Placed::Stack { app, section, .. }, Some(Hit::Stack(s, a))) => app == a && section == s,
            (Placed::Row { index, .. }, focus) => !matches!(focus, Some(Hit::Stack(..))) && Some(*index) == selected,
            _ => false,
        });
        if let Some(item) = target {
            // en una fila más alta que la lista, el botón con el foco manda sobre el comienzo
            let button = match (item, &ui.focus) {
                (Placed::Row { row, .. }, Some(Hit::Open(_))) => row.open,
                (Placed::Row { row, .. }, Some(Hit::Dismiss(_))) => row.dismiss,
                _ => None,
            };
            // la primera fila deja a la vista su encabezado
            let first = matches!(item, Placed::Row { .. }) && scene.keys.first() == ui.selected.as_ref();
            if first {
                ui.scroll = 0;
            } else {
                ui.scroll = model::reveal(ui.scroll, Scene::rect(item), view);
            }
            if let Some(b) = button {
                let pad = px(8, scale);
                ui.scroll = model::reveal(ui.scroll, R { y: b.y - pad, h: b.h + pad * 2, ..b }, view);
            }
        }
    }
    ui.scroll = model::clamp_scroll(ui.scroll, total, view);
    scene
}

// El foco no puede quedar en un control que ya no está.
fn settle_focus(ui: &mut Ui, data: &Data, scene: &Scene) {
    let gone = match &ui.focus {
        Some(Hit::Clear | Hit::Chip(_)) if data.toasts.is_empty() => {
            ui.focus = Some(Hit::Quiet);
            return;
        }
        Some(Hit::Stack(section, app)) => !scene.placed.iter().any(|item| matches!(item, Placed::Stack { app: a, section: s, .. } if a == app && s == section)),
        Some(hit) => hit.row().is_some_and(|key| ui.selected != Some(key)),
        None => false,
    };
    if gone {
        ui.focus = None;
    }
}

// Lo que hay que tener cargado para dibujar todo.
pub fn images(data: &Data, scene: &Scene, scale: f32) -> HashSet<Request> {
    let mut wanted = HashSet::new();
    let avatar = px(model::AVATAR_DIP, scale);
    for toast in &data.toasts {
        for side in [CHIP_ICON_DIP, STACK_ICON_DIP, model::AVATAR_DIP].map(|dip| px(dip, scale)) {
            wanted.insert((Source::App(app_of(toast).to_string()), side, side));
        }
        if let Some(photo) = &toast.photo {
            wanted.insert((Source::File(photo.path.clone()), avatar, avatar));
        }
    }
    for item in &scene.placed {
        if let Placed::Row { index, row, .. } = item {
            if let (Some(path), Some(at)) = (&data.toasts[*index].image, row.image) {
                wanted.insert((Source::File(path.clone()), at.w, at.h));
            }
        }
    }
    wanted
}

pub type Images<'a> = dyn Fn(&Source, i32, i32) -> Option<Arc<Vec<u32>>> + 'a;

// Dibuja aparte y pega, para recortar lo que se desplaza. `slots` es (ahora, quieto); `item` recibe `None` si no hay ninguno.
pub fn paint_list(c: &mut Canvas, list: R, slots: &[(Slot, Slot)], (scroll, total): (i32, i32), edge: (u8, u8, u8), item: impl Fn(&mut Canvas, Option<usize>, i32)) {
    let (w, h) = (list.w.max(0), list.h.max(0));
    let mut layer = vec![0u32; (w * h) as usize];
    let mut part = Canvas { buf: &mut layer, size: (w, h), scale: c.scale, family: c.family };
    for (n, (now, to)) in slots.iter().enumerate() {
        let (top, end) = (now.0.clamp(0, h), (now.0 + now.1).clamp(0, h));
        if end <= top {
            continue;
        }
        if now == to {
            item(&mut part, Some(n), now.0);
        } else {
            // en movimiento cada elemento se recorta a su franja y no pisa al vecino
            let rows = (top * w) as usize..(end * w) as usize;
            let mut slice = Canvas { buf: &mut part.buf[rows], size: (w, end - top), scale: c.scale, family: c.family };
            item(&mut slice, Some(n), now.0 - top);
        }
    }
    if slots.is_empty() {
        item(&mut part, None, 0);
    }
    if total > h && h > 0 {
        let tall = (h * h / total).max(part.px(24));
        let top = (h - tall) * scroll / (total - h);
        part.fill(R { x: w - part.px(5), y: top, w: part.px(3), h: tall }, part.px(2), edge);
    }
    c.paste(list, layer);
}

struct Painter<'a> {
    data: &'a Data,
    ui: &'a Ui,
    motion: &'a Motion,
    look: &'a Look<'a>,
    palette: Palette,
    images: &'a Images<'a>,
}

impl Painter<'_> {
    fn button(&self, c: &mut Canvas, r: R, radius: i32, label: &str, on: bool, hit: &Hit) {
        let p = &self.palette;
        let (fill, lifted, ink) = if on { (p.accent, p.accent_lifted, p.on_accent) } else { (p.raised, p.lifted, p.text) };
        c.fill(r, radius, fill);
        c.tint(r, radius, lifted, self.motion.hover_of(&self.ui.hover, |h| h == hit));
        c.centered(r, label, ink, self.look.small());
        self.focus_ring(c, r, radius, hit);
    }

    fn focus_ring(&self, c: &mut Canvas, r: R, radius: i32, hit: &Hit) {
        if self.ui.focus.as_ref() == Some(hit) {
            let gap = c.px(2);
            c.ring(R { x: r.x - gap, y: r.y - gap, w: r.w + gap * 2, h: r.h + gap * 2 }, radius + gap, 1.5 * c.scale, self.palette.text);
        }
    }

    // Foto del contacto si el toast la trae; si no, el ícono de la app; mientras carga, su inicial.
    fn avatar(&self, c: &mut Canvas, at: R, toast_photo: Option<&wpn::Photo>, app: &str) {
        let loaded = |source: Source| (self.images)(&source, at.w, at.h);
        if let Some((pixels, round)) = toast_photo.and_then(|p| Some((loaded(Source::File(p.path.clone()))?, p.round))) {
            let radius = if round { at.w / 2 } else { c.px(8) };
            c.image(at, radius, &pixels);
        } else if let Some(pixels) = loaded(Source::App(app.to_string())) {
            c.image(at, 0, &pixels);
        } else {
            c.fill(at, c.px(6), self.palette.accent);
            let initial: String = self.data.name(app).chars().next().map(|ch| ch.to_uppercase().collect()).unwrap_or_default();
            let size = if at.w < c.px(24) { 11 } else { self.look.base() };
            c.centered(at, &initial, self.palette.on_accent, size);
        }
    }

    fn header(&self, c: &mut Canvas, scene: &Scene, frame: &model::Frame) {
        let p = &self.palette;
        c.title(frame.title, t(K::RecentNotifications), p.text, self.look.base() + 1);
        let radius = c.px(8);
        self.button(c, frame.quiet, radius, "", self.data.quiet, &Hit::Quiet);
        c.glyph(frame.quiet, QUIET_GLYPH, if self.data.quiet { p.on_accent } else { p.text }, 12);
        if self.data.toasts.is_empty() {
            c.centered(frame.clear, clear_label(self.ui), p.disabled, self.look.small());
        } else {
            self.button(c, frame.clear, radius, clear_label(self.ui), false, &Hit::Clear);
        }
        for ((app, count), r) in scene.chips.iter().zip(&frame.chips) {
            let hit = Hit::Chip(app.clone());
            let on = self.ui.filter == *app;
            let Some(id) = app else {
                self.button(c, *r, r.h / 2, &chip_label(app, *count), on, &hit);
                continue;
            };
            self.button(c, *r, r.h / 2, "", on, &hit);
            let side = c.px(CHIP_ICON_DIP);
            let at = R { x: r.x + c.px(6), y: r.y + (r.h - side) / 2, w: side, h: side };
            self.avatar(c, at, None, id);
            c.centered(R { x: at.x + side, w: r.x + r.w - at.x - side, ..*r }, &count.to_string(), if on { p.on_accent } else { p.text }, self.look.small());
        }
    }

    fn item(&self, c: &mut Canvas, item: &Placed, r: R) {
        let (p, base, small) = (&self.palette, self.look.base(), self.look.small());
        match item {
            Placed::Heading(section, _) => c.left(r, section_label(*section), p.heading, small),
            Placed::Stack { app, section, hidden, open, .. } => {
                let hit = Hit::Stack(*section, app.clone());
                c.tint(r, c.px(8), p.raised, self.motion.hover_of(&self.ui.hover, |h| *h == hit));
                let side = c.px(STACK_ICON_DIP);
                let at = R { x: r.x + c.px(8), y: r.y + (r.h - side) / 2, w: side, h: side };
                self.avatar(c, at, None, app);
                let more = more_label(*hidden, *open);
                let more_w = self.look.text_width(&more, small);
                let more_at = R { x: r.x + r.w - more_w - c.px(8), w: more_w + c.px(2), ..r };
                c.left(more_at, &more, p.dim, small);
                let name = R { x: at.x + side + c.px(8), w: more_at.x - at.x - side - c.px(16), ..r };
                c.left(name, &self.data.name(app), p.text, base - 1);
                self.focus_ring(c, r, c.px(8), &hit);
            }
            Placed::Row { index, stacked, edges, row } => {
                let toast = &self.data.toasts[*index];
                let key = toast.key();
                // todas las partes se mueven junto con la fila
                let moved = |part: R| R { x: part.x, y: part.y + r.y - row.rect.y, ..part };
                let selected = self.ui.selected == Some(key);
                let hover = self.motion.hover_of(&self.ui.hover, |h| h.row() == Some(key));
                let corner = c.px(9);
                if *edges {
                    for (depth, color) in [(2, p.behind[0]), (1, p.behind[1])] {
                        c.fill(R { x: r.x + c.px(6 * depth), y: r.y + c.px(4 * depth), w: r.w - c.px(12 * depth), h: r.h }, corner, color);
                    }
                }
                if selected {
                    let arrived = if self.motion.fresh == Some(Id::Row(key)) { ease(self.motion.layout) } else { 1.0 };
                    c.fill(r, corner, mix(p.selected, if *stacked { p.raised } else { p.bg }, arrived));
                    c.ring(r, corner, c.scale.max(1.0), p.ring);
                } else if *stacked {
                    c.fill(r, corner, p.raised);
                    c.tint(r, corner, p.lifted, hover);
                } else {
                    c.tint(r, corner, p.raised, hover);
                }
                self.avatar(c, moved(row.avatar), toast.photo.as_ref(), app_of(toast));
                let title = if toast.title.is_empty() { self.data.name(app_of(toast)) } else { toast.title.replace('\n', " ") };
                c.title(moved(row.title), &title, p.text, base - 1);
                if self.ui.hover.as_ref().and_then(Hit::row) == Some(key) {
                    let close = moved(row.close);
                    c.tint(close, c.px(6), p.text, if self.ui.hover == Some(Hit::Close(key)) { 0.18 } else { 0.0 });
                    c.glyph(close, CLOSE_GLYPH, p.text, 11);
                } else {
                    c.right(moved(row.time), &self.data.time(toast), if selected { p.text } else { p.dim }, small);
                }
                c.paragraph(moved(row.body), &toast.text, if selected { p.text } else { p.dim }, base - 1);
                if let (Some(path), Some(at)) = (&toast.image, row.image) {
                    let at = moved(at);
                    match (self.images)(&Source::File(path.clone()), at.w, at.h) {
                        Some(pixels) => c.image(at, c.px(8), &pixels),
                        None => c.fill(at, c.px(8), p.lifted),
                    }
                }
                if let Some(open) = row.open {
                    self.button(c, moved(open), c.px(8), &self.data.open_label(toast), true, &Hit::Open(key));
                }
                if let Some(dismiss) = row.dismiss {
                    self.button(c, moved(dismiss), c.px(8), t(K::CenterDismiss), false, &Hit::Dismiss(key));
                }
            }
        }
    }

    fn list(&self, c: &mut Canvas, scene: &Scene, list: R) {
        let slots: Vec<(Slot, Slot)> = scene.placed.iter().map(|item| Scene::slot(item, self.ui.scroll, c.scale)).zip(&scene.ids).map(|(to, id)| (self.motion.slot(id, to), to)).collect();
        paint_list(c, list, &slots, (self.ui.scroll, scene.total), self.palette.edge, |part, n, top| match n {
            Some(n) => self.item(part, &scene.placed[n], R { y: top, ..Scene::rect(&scene.placed[n]) }),
            None => self.empty(part),
        });
    }

    fn empty(&self, c: &mut Canvas) {
        let (w, middle) = (c.size.0, c.size.1 / 2);
        let line = |c: &Canvas, top: i32, tall: i32| R { x: c.px(16), y: middle + c.px(top), w: w - c.px(32), h: c.px(tall) };
        let (icon, head, note) = (line(c, -64, 40), line(c, -12, 24), line(c, 14, 20));
        c.glyph(icon, if self.data.quiet { QUIET_GLYPH } else { EMPTY_GLYPH }, self.palette.heading, 26);
        c.centered(head, t(K::CenterEmpty), self.palette.text, self.look.base());
        c.centered(note, t(if self.data.quiet { K::CenterQuietOn } else { K::CenterEmptyNote }), self.palette.dim, self.look.small());
    }
}

pub fn render(buf: &mut [u32], scene: &Scene, data: &Data, ui: &Ui, motion: &Motion, look: &Look, images: &Images) {
    let Some(frame) = &scene.frame else { return };
    let painter = Painter { data, ui, motion, look, palette: Palette::new(look.theme), images };
    let (w, h) = look.size;
    buf.fill(0);
    let mut c = Canvas { buf, size: look.size, scale: look.scale, family: &look.theme.font_family };
    let panel = R { x: 0, y: 0, w, h };
    let radius = c.px(RADIUS_DIP);
    c.tint(panel, radius, painter.palette.bg, style(look.theme).opacity);
    c.ring(panel, radius, look.scale.max(1.0), painter.palette.edge);
    painter.header(&mut c, scene, frame);
    painter.list(&mut c, scene, frame.list);
    if !data.toasts.is_empty() {
        let inset = c.px(14);
        c.fill(R { x: inset, w: w - inset * 2, h: c.px(1), ..frame.footer }, 0, painter.palette.behind[1]);
        let line = R { x: inset, w: w - inset * 2, h: frame.footer.h / 2 - c.px(2), ..frame.footer };
        for (n, hint) in t(K::CenterHint).lines().enumerate() {
            c.left(R { y: line.y + c.px(3) + line.h * n as i32, ..line }, hint, painter.palette.dim, look.small());
        }
    }
}

// Controles que ve un lector de pantalla: (clave, acción, nodo). Las filas fuera de la vista también están.
pub fn controls(scene: &Scene, data: &Data, ui: &Ui) -> Vec<(String, Option<Hit>, accesskit::Node)> {
    use accesskit::{Action, Node, Role, Toggled};
    let Some(frame) = &scene.frame else { return Vec::new() };
    let mut out = Vec::new();
    let mut add = |key: String, hit: Option<Hit>, role: Role, label: String, r: R| {
        let mut node = Node::new(role);
        node.set_label(label);
        node.set_bounds(accesskit::Rect::new(r.x as f64, r.y as f64, (r.x + r.w) as f64, (r.y + r.h) as f64));
        match &hit {
            Some(Hit::Clear) if data.toasts.is_empty() => node.set_disabled(),
            Some(_) => node.add_action(Action::Click),
            None => {}
        }
        let toggled = |on| if on { Toggled::True } else { Toggled::False };
        match &hit {
            Some(Hit::Quiet) => node.set_toggled(toggled(data.quiet)),
            Some(Hit::Chip(app)) => node.set_toggled(toggled(*app == ui.filter)),
            Some(Hit::Stack(section, app)) => node.set_expanded(ui.expanded.contains(&(*section, app.clone()))),
            Some(Hit::Row(key)) if ui.selected == Some(*key) => node.set_selected(true),
            _ => {}
        }
        out.push((key, hit, node));
    };
    add("quiet".into(), Some(Hit::Quiet), Role::Button, t(K::CenterQuiet).into(), frame.quiet);
    add("clear".into(), Some(Hit::Clear), Role::Button, clear_label(ui).into(), frame.clear);
    for ((app, count), r) in scene.chips.iter().zip(&frame.chips) {
        let label = format!("{}, {count}", app.as_deref().map_or_else(|| t(K::CenterAll).to_string(), |a| data.name(a)));
        add(format!("chip:{}", app.as_deref().unwrap_or("*")), Some(Hit::Chip(app.clone())), Role::RadioButton, label, *r);
    }
    for item in &scene.placed {
        let at = scene.shift(Scene::rect(item), ui.scroll);
        match item {
            Placed::Heading(section, _) => add(format!("heading:{section:?}"), None, Role::Heading, section_label(*section).into(), at),
            Placed::Stack { app, section, hidden, open, .. } => {
                add(format!("stack:{section:?}:{app}"), Some(Hit::Stack(*section, app.clone())), Role::Button, format!("{}, {}", data.name(app), more_label(*hidden, *open)), at);
            }
            Placed::Row { index, row, .. } => {
                let toast = &data.toasts[*index];
                let key = toast.key();
                let words: Vec<String> = [data.name(app_of(toast)), toast.title.clone(), toast.text.clone(), data.time(toast)].into_iter().filter(|w| !w.is_empty()).collect();
                add(format!("row:{}:{}", key.0, key.1), Some(Hit::Row(key)), Role::ListItem, words.join(". "), at);
                if let Some(open) = row.open {
                    add("open".into(), Some(Hit::Open(key)), Role::Button, data.open_label(toast), scene.shift(open, ui.scroll));
                }
                if let Some(dismiss) = row.dismiss {
                    add("dismiss".into(), Some(Hit::Dismiss(key)), Role::Button, t(K::CenterDismiss).into(), scene.shift(dismiss, ui.scroll));
                }
            }
        }
    }
    out
}

// Orden de Tab: cabecera, chips, pilas y los botones de la fila elegida; `None` es la lista.
pub fn tab_order(scene: &Scene, data: &Data, selected: Option<Key>) -> Vec<Option<Hit>> {
    let mut order = vec![None, Some(Hit::Quiet)];
    if !data.toasts.is_empty() {
        order.push(Some(Hit::Clear));
    }
    order.extend(scene.chips.iter().map(|(app, _)| Some(Hit::Chip(app.clone()))));
    order.extend(scene.placed.iter().filter_map(|item| match item { Placed::Stack { app, section, .. } => Some(Some(Hit::Stack(*section, app.clone()))), _ => None }));
    if let Some(key) = selected {
        if data.find(key).is_some_and(|t| t.app.is_some()) {
            order.push(Some(Hit::Open(key)));
        }
        order.push(Some(Hit::Dismiss(key)));
    }
    order
}

pub fn next_focus<H: PartialEq + Clone>(order: &[Option<H>], current: &Option<H>, back: bool) -> Option<H> {
    let at = order.iter().position(|h| h == current).unwrap_or(0);
    order[(at + if back { order.len() - 1 } else { 1 }) % order.len()].clone()
}
