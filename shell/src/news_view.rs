// Contenido del panel de noticias: qué se muestra, dónde queda, cómo se dibuja y qué ve un lector de pantalla.
use crate::center_images::{Source, NEWS};
use crate::center_model::{clamp_scroll, keep, reveal, INSET_DIP};
use crate::center_paint::{Canvas, Palette};
use crate::center_view::{clip, contains, paint_list, Look, Motion as Moves, Slot};
use crate::dock::{ease, style};
use crate::i18n::{t, K};
use crate::layout::{px, R};
use crate::news_model::{Entry, Topic};
use crate::theme::mix;
use std::collections::HashMap;

pub const WIDTH_DIP: i32 = 400;
pub const MAX_WIDTH_DIP: i32 = 960;
// desde estos anchos la lista pasa a tarjetas en dos y en tres columnas
const TWO_COLUMNS_DIP: i32 = 600;
const THREE_COLUMNS_DIP: i32 = 900;
const THUMB_DIP: i32 = 88;
pub(crate) const RADIUS_DIP: i32 = 12;
const PAD_DIP: i32 = 14;
const BUTTON_DIP: i32 = 28;
const CHIP_DIP: i32 = 26;
const GAP_DIP: i32 = 6;
const FOOTER_DIP: i32 = 50;
const TITLE_LINES: i32 = 2;
const READ_ALL_GLYPH: &str = "\u{E73E}";
const REFRESH_GLYPH: &str = "\u{E72C}";
const EMPTY_GLYPH: &str = "\u{E8A1}";
const OFFLINE_GLYPH: &str = "\u{E774}";

#[derive(Clone, PartialEq, Debug)]
pub enum Hit {
    Resize,
    ReadAll,
    Refresh,
    Scope(String),
    Unread,
    Topic(Option<Topic>),
    Row(String),
    Open(String),
    Mark(String),
}

impl Hit {
    pub fn row(&self) -> Option<&String> {
        match self {
            Hit::Row(url) | Hit::Open(url) | Hit::Mark(url) => Some(url),
            _ => None,
        }
    }
}

pub type Motion = Moves<String, Hit>;

#[derive(Default)]
pub struct Data {
    pub entries: Vec<Entry>,
    // (código, nombre a la vista)
    pub scopes: Vec<(String, String)>,
    pub topics: Vec<Topic>,
    pub busy: bool,
    // fuentes de este alcance que no contestaron la última vez, y cuántas son en total
    pub failed: usize,
    pub sources: usize,
    pub updated: i64,
    pub now: i64,
    // dirección de la nota -> archivo de su foto, o nada mientras no bajó; sin entrada, la nota no tiene foto
    pub photos: HashMap<String, Option<String>>,
}

impl Data {
    pub fn find(&self, url: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.item.url == url)
    }

    fn all_read(&self) -> bool {
        self.entries.iter().all(|e| e.read)
    }

    fn offline(&self) -> bool {
        self.sources > 0 && self.failed == self.sources
    }

    fn status(&self) -> String {
        if self.busy {
            return t(K::NewsUpdating).to_string();
        }
        let failed = (self.failed > 0).then(|| if self.offline() { t(K::NewsOffline).to_string() } else { format!("{} {}", self.failed, t(K::NewsSilent)) });
        let age = (self.updated > 0).then(|| ago(self.now - self.updated));
        [failed, age].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }
}

#[derive(Default)]
pub struct Ui {
    pub scope: String,
    pub topic: Option<Topic>,
    pub unread: bool,
    pub selected: Option<String>,
    pub focus: Option<Hit>,
    pub hover: Option<Hit>,
    pub pointer: Option<(i32, i32)>,
    pub scroll: i32,
    // el puntero está sobre el borde que se arrastra
    pub edge: bool,
}

pub fn ago(secs: i64) -> String {
    match secs.max(0) {
        0..60 => t(K::NewsNow).to_string(),
        s @ 60..3600 => format!("{} min", s / 60),
        s @ 3600..86_400 => format!("{} h", s / 3600),
        s => format!("{} d", s / 86_400),
    }
}

fn topic_label(topic: Option<Topic>) -> &'static str {
    t(match topic {
        None => K::NewsAll,
        Some(Topic::Local) => K::NewsLocal,
        Some(Topic::World) => K::NewsWorld,
        Some(Topic::Business) => K::NewsBusiness,
        Some(Topic::Tech) => K::NewsTech,
        Some(Topic::Science) => K::NewsScience,
        Some(Topic::Health) => K::NewsHealth,
        Some(Topic::Sports) => K::NewsSports,
    })
}

fn mark_label(read: bool) -> &'static str {
    t(if read { K::NewsMarkUnread } else { K::NewsMarkRead })
}

#[derive(Clone, Debug)]
pub struct Row {
    pub rect: R,
    // `h` en cero: sin foto
    pub image: R,
    pub dot: R,
    pub meta: R,
    pub title: R,
    pub summary: R,
    // solo en la elegida
    pub buttons: Option<(R, R)>,
}

#[derive(Default)]
pub struct Scene {
    pub title: R,
    pub status: R,
    // cabecera y filtros, en el orden en que se recorren
    pub controls: Vec<(Hit, String, R)>,
    pub list: R,
    pub footer: R,
    // direcciones de las noticias, en el orden de `rows`
    pub keys: Vec<String>,
    pub rows: Vec<Row>,
    pub total: i32,
    pub columns: usize,
    // asa del borde izquierdo
    pub grip: R,
}

impl Scene {
    // Las que recorren ↑ y ↓: en columnas, las de la columna de la elegida y la destacada, que las cruza.
    pub fn column(&self, selected: Option<&str>) -> Vec<String> {
        let x = selected.and_then(|url| self.row(url)).or(self.rows.first()).map(|row| row.rect.x);
        self.keys.iter().zip(&self.rows).enumerate().filter(|(n, (_, row))| *n == 0 || Some(row.rect.x) == x).map(|(_, (url, _))| url.clone()).collect()
    }

    fn shift(&self, r: R, scroll: i32) -> R {
        R { y: r.y + self.list.y - scroll, ..r }
    }

    pub fn slots(&self, scroll: i32) -> Vec<(String, Slot)> {
        self.keys.iter().cloned().zip(self.rows.iter().map(|row| (row.rect.y - scroll, row.rect.h))).collect()
    }

    pub fn row(&self, url: &str) -> Option<&Row> {
        self.keys.iter().position(|k| k == url).map(|n| &self.rows[n])
    }

    // Zonas que responden al mouse, recortadas a lo visible; las de encima van después.
    pub fn hits(&self, scroll: i32) -> Vec<(Hit, R)> {
        let mut hits: Vec<(Hit, R)> = self.controls.iter().map(|(hit, _, r)| (hit.clone(), *r)).collect();
        for (url, row) in self.keys.iter().zip(&self.rows) {
            let mut add = |hit: Hit, r: R| hits.extend(clip(self.shift(r, scroll), self.list).map(|r| (hit, r)));
            add(Hit::Row(url.clone()), row.rect);
            if let Some((open, mark)) = row.buttons {
                add(Hit::Open(url.clone()), open);
                add(Hit::Mark(url.clone()), mark);
            }
        }
        hits
    }

    pub fn hit(&self, scroll: i32, at: (i32, i32)) -> Option<Hit> {
        self.hits(scroll).into_iter().rev().find(|(_, r)| contains(*r, at)).map(|(hit, _)| hit)
    }
}

// Reparte chips de izquierda a derecha y baja de línea si no entran; devuelve dónde termina la última.
fn flow(widths: impl Iterator<Item = i32>, (left, top, right): (i32, i32, i32), h: i32, gap: i32) -> (Vec<R>, i32) {
    let (mut x, mut y, mut out) = (left, top, Vec::new());
    for w in widths {
        let w = w.min(right - left);
        if x > left && x + w > right {
            (x, y) = (left, y + h + gap);
        }
        out.push(R { x, y, w, h });
        x += w + gap;
    }
    (out, y + h)
}

// Calcula qué va dónde y ajusta selección, foco y desplazamiento; `heights` recuerda lo ya medido, por texto.
pub fn build(ui: &mut Ui, data: &Data, before: &Scene, look: &Look, heights: &mut HashMap<String, i32>, shown: bool) -> Scene {
    let dip = |v: i32| px(v, look.scale);
    let (w, h) = look.size;
    let (pad, gap, button) = (dip(PAD_DIP), dip(GAP_DIP), dip(BUTTON_DIP));
    let mut scene = Scene::default();

    let refresh = R { x: w - pad - button, y: dip(12), w: button, h: button };
    let read_all = R { x: refresh.x - gap - button, ..refresh };
    let title_w = look.text_width(t(K::News), look.base() + 1) * 5 / 4 + dip(4);
    scene.title = R { x: pad, y: refresh.y, w: title_w, h: button };
    scene.status = R { x: pad + title_w + gap, y: refresh.y, w: (read_all.x - gap * 2 - pad - title_w).max(0), h: button };
    scene.controls.push((Hit::ReadAll, t(K::NewsReadAll).to_string(), read_all));
    scene.controls.push((Hit::Refresh, t(K::NewsRefresh).to_string(), refresh));

    let chip = |label: &str| look.text_width(label, look.small()) + dip(20);
    let chip_h = dip(CHIP_DIP);
    let unread_w = chip(t(K::NewsUnread));
    let top = refresh.y + button + dip(8);
    let (rects, end) = flow(data.scopes.iter().map(|(_, name)| chip(name)), (pad, top, w - pad - unread_w - gap * 2), chip_h, gap);
    scene.controls.extend(data.scopes.iter().zip(rects).map(|((code, name), r)| (Hit::Scope(code.clone()), name.clone(), r)));
    scene.controls.push((Hit::Unread, t(K::NewsUnread).to_string(), R { x: w - pad - unread_w, y: top, w: unread_w, h: chip_h }));
    // con un solo tema no hay qué filtrar
    let topics: Vec<Option<Topic>> = if data.topics.len() > 1 { std::iter::once(None).chain(data.topics.iter().copied().map(Some)).collect() } else { Vec::new() };
    let (rects, end) = if topics.is_empty() { (Vec::new(), end) } else { flow(topics.iter().map(|x| chip(topic_label(*x))), (pad, end + gap, w - pad), chip_h, gap) };
    scene.controls.extend(topics.into_iter().zip(rects).map(|(topic, r)| (Hit::Topic(topic), topic_label(topic).to_string(), r)));

    scene.grip = R { x: dip(3), y: (h - dip(40)) / 2, w: dip(3), h: dip(40) };
    scene.footer = R { x: 0, y: h - dip(FOOTER_DIP), w, h: dip(FOOTER_DIP) };
    scene.list = R { x: 0, y: end + dip(8), w, h: (scene.footer.y - end - dip(12)).max(0) };

    scene.keys = data.entries.iter().map(|e| e.item.url.clone()).collect();
    let kept = ui.selected.take().and_then(|url| keep(&before.keys, &scene.keys, Some(url)));
    let mut measure = |text: &str, width: i32, size: i32| {
        let key = format!("{size}:{width}:{text}");
        heights.get(&key).copied().unwrap_or_else(|| {
            let height = look.paragraph_height_at(text, width, size);
            // un cero es una medición fallida: no se guarda
            if height > 0 {
                heights.insert(key, height);
            }
            height
        })
    };
    let (left, inner) = (dip(INSET_DIP), w - dip(INSET_DIP) * 2);
    scene.columns = match w {
        w if w >= dip(THREE_COLUMNS_DIP) => 3,
        w if w >= dip(TWO_COLUMNS_DIP) => 2,
        _ => 1,
    };
    let wide = scene.columns > 1;
    let (body, pad_in, between) = (look.base() - 1, dip(10), dip(if wide { 10 } else { 4 }));
    let card_w = (inner - between * (scene.columns as i32 - 1)) / scene.columns as i32;
    // cada tarjeta va a la columna más corta, contada sin la elegida abierta para que elegir no las cambie de columna
    let (mut ends, mut closed) = (vec![0; scene.columns], vec![0; scene.columns]);
    for (n, entry) in data.entries.iter().enumerate() {
        let chosen = kept.as_ref() == Some(&entry.item.url);
        let featured = n == 0;
        let span = if featured { inner } else { card_w };
        let column = (0..scene.columns).min_by_key(|c| closed[*c]).unwrap_or(0);
        let y = ends[column];
        let x = left + column as i32 * (card_w + between);
        let photo = data.photos.contains_key(&entry.item.url);
        let size = if featured { body + 2 } else { body };

        // foto: a lo ancho arriba (destacada angosta y tarjetas), a la izquierda (destacada ancha) o miniatura
        let (mut text_x, mut text_w, mut top) = (x + dip(22), span - dip(34), y + dip(9));
        let mut image = R { x: x + pad_in, y: y + pad_in, w: 0, h: 0 };
        if photo {
            if featured && wide {
                image.w = (span - pad_in * 2) / 2;
                image.h = image.w * 9 / 16;
                (text_x, text_w) = (image.x + image.w + dip(22), span - image.w - pad_in * 2 - dip(32));
            } else if featured || wide {
                image.w = span - pad_in * 2;
                image.h = image.w * 9 / 16;
                top = image.y + image.h + dip(8);
            } else {
                image.w = dip(THUMB_DIP);
                image.h = image.w * 9 / 16;
                image.x = x + span - pad_in - image.w;
                image.y = y + dip(12);
                text_w -= image.w + dip(8);
            }
        }

        let line = measure("Ag", text_w, size);
        let lines = if featured { TITLE_LINES + 1 } else { TITLE_LINES + i32::from(wide || photo) };
        let full = measure(&entry.item.title, text_w, size);
        let meta = R { x: text_x, y: top, w: text_w, h: dip(16) };
        let clipped = full.min(line * lines);
        let title = R { x: text_x, y: meta.y + meta.h + dip(3), w: text_w, h: if chosen { full } else { clipped } };
        let mut end = title.y + title.h;
        let mut summary = R { x: text_x, y: end, w: text_w, h: 0 };
        let mut buttons = None;
        if (chosen || (featured && wide)) && !entry.item.summary.is_empty() {
            summary = R { y: end + dip(5), h: measure(&entry.item.summary, text_w, body), ..summary };
            end = summary.y + summary.h;
        }
        if chosen {
            let half = ((text_w - gap) / 2).min(dip(180));
            let open = R { x: text_x, y: end + dip(9), w: half, h: button };
            buttons = Some((open, R { x: text_x + half + gap, ..open }));
            end = open.y + open.h;
        }
        if image.h > 0 {
            end = end.max(image.y + image.h);
        }
        let rect = R { x, y, w: span, h: end + pad_in - y };
        let side = dip(6);
        let dot = R { x: text_x - dip(13), y: meta.y + (meta.h - side) / 2, w: side, h: side };
        scene.rows.push(Row { rect, image, dot, meta, title, summary, buttons });

        if featured {
            // ocupa todo el ancho: las columnas arrancan parejas
            ends.fill(rect.h + between);
        } else {
            ends[column] += rect.h + between;
            // lo que mediría sin abrir
            closed[column] += (title.y + clipped).max(image.y + image.h) - y + pad_in + between;
        }
    }
    scene.total = (ends.into_iter().max().unwrap_or(0) - between).max(0);

    settle_focus(ui, &scene, &kept);
    // lo que llega arriba empuja: lo que se estaba leyendo se queda en su lugar de la pantalla
    let watched = kept.iter().chain(&before.keys).find_map(|url| {
        let was = before.row(url)?.rect;
        let seen = was.y + was.h > ui.scroll && was.y < ui.scroll + before.list.h;
        (seen && (ui.scroll > 0 || kept.as_ref() == Some(url))).then(|| scene.row(url).map(|row| row.rect.y - was.y))?
    });
    ui.scroll += watched.unwrap_or(0);
    ui.selected = kept;
    if let Some(row) = ui.selected.as_ref().filter(|_| shown).and_then(|url| scene.row(url)) {
        ui.scroll = reveal(ui.scroll, row.rect, scene.list.h);
        let button = match &ui.focus {
            Some(Hit::Open(_) | Hit::Mark(_)) => row.buttons.map(|(open, _)| open),
            _ => None,
        };
        if let Some(b) = button {
            ui.scroll = reveal(ui.scroll, R { y: b.y - dip(8), h: b.h + dip(16), ..b }, scene.list.h);
        }
    }
    ui.scroll = clamp_scroll(ui.scroll, scene.total, scene.list.h);
    scene
}

// El foco no puede quedar en un control que ya no está.
fn settle_focus(ui: &mut Ui, scene: &Scene, selected: &Option<String>) {
    let there = match &ui.focus {
        Some(hit) => match hit.row() {
            Some(url) => selected.as_ref() == Some(url),
            None => scene.controls.iter().any(|(h, _, _)| h == hit),
        },
        None => true,
    };
    if !there {
        ui.focus = None;
    }
}

// Las fotos a la vista o por asomar: son las únicas que quedan en memoria.
pub fn photos(scene: &Scene, data: &Data, scroll: i32) -> Vec<(String, String, R)> {
    let margin = scene.list.h / 2;
    scene.keys.iter().zip(&scene.rows)
        .filter(|(_, row)| row.image.h > 0 && row.rect.y + row.rect.h > scroll - margin && row.rect.y < scroll + scene.list.h + margin)
        .filter_map(|(url, row)| Some((url.clone(), data.photos.get(url)?.clone()?, row.image)))
        .collect()
}

struct Painter<'a> {
    data: &'a Data,
    ui: &'a Ui,
    motion: &'a Motion,
    look: &'a Look<'a>,
    palette: Palette,
}

impl Painter<'_> {
    fn button(&self, c: &mut Canvas, r: R, radius: i32, label: &str, on: bool, hit: &Hit) {
        let p = &self.palette;
        let (fill, lifted, ink) = if on { (p.accent, p.accent_lifted, p.on_accent) } else { (p.raised, p.lifted, p.text) };
        c.fill(r, radius, fill);
        c.tint(r, radius, lifted, self.motion.hover_of(&self.ui.hover, |h| h == hit));
        c.centered(r, label, ink, self.look.small());
        if self.ui.focus.as_ref() == Some(hit) {
            let gap = c.px(2);
            c.ring(R { x: r.x - gap, y: r.y - gap, w: r.w + gap * 2, h: r.h + gap * 2 }, radius + gap, 1.5 * c.scale, p.text);
        }
    }

    fn header(&self, c: &mut Canvas, scene: &Scene) {
        let p = &self.palette;
        c.title(scene.title, t(K::News), p.text, self.look.base() + 1);
        c.right(scene.status, &self.data.status(), p.dim, self.look.small());
        for (hit, label, r) in &scene.controls {
            let glyph = match hit {
                Hit::ReadAll => Some((READ_ALL_GLYPH, self.data.all_read())),
                Hit::Refresh => Some((REFRESH_GLYPH, self.data.busy)),
                _ => None,
            };
            match glyph {
                Some((glyph, off)) => {
                    self.button(c, *r, c.px(8), "", false, hit);
                    c.glyph(*r, glyph, if off { p.disabled } else { p.text }, 12);
                }
                None => self.button(c, *r, r.h / 2, label, is_on(self.ui, hit), hit),
            }
        }
    }

    fn row(&self, c: &mut Canvas, entry: &Entry, row: &Row, top: i32) {
        let (p, base, small) = (&self.palette, self.look.base(), self.look.small());
        let url = &entry.item.url;
        // todas las partes se mueven junto con la fila
        let moved = |part: R| R { y: part.y + top - row.rect.y, ..part };
        let (r, corner) = (moved(row.rect), c.px(9));
        let selected = self.ui.selected.as_ref() == Some(url);
        if selected {
            let arrived = if self.motion.fresh.as_ref() == Some(url) { ease(self.motion.layout) } else { 1.0 };
            c.fill(r, corner, mix(p.selected, p.bg, arrived));
            c.ring(r, corner, c.scale.max(1.0), p.ring);
        } else {
            c.tint(r, corner, p.raised, self.motion.hover_of(&self.ui.hover, |h| h.row() == Some(url)));
        }
        if !entry.read {
            c.fill(moved(row.dot), row.dot.h / 2, p.accent);
        }
        if row.image.h > 0 {
            let (at, round) = (moved(row.image), c.px(8));
            let file = self.data.photos.get(url).cloned().flatten();
            match file.and_then(|f| NEWS.cached(&Source::File(f), at.w, at.h)) {
                Some(pixels) => c.image(at, round, &pixels),
                None => c.fill(at, round, p.raised),
            }
        }
        let quiet = if selected { p.text } else { p.dim };
        c.left(moved(row.meta), &format!("{} · {}", entry.source, ago(self.data.now - entry.item.published)), quiet, small);
        let size = if self.data.entries.first().is_some_and(|e| e.item.url == *url) { base + 1 } else { base - 1 };
        c.paragraph(moved(row.title), &entry.item.title, if entry.read { quiet } else { p.text }, size);
        if row.summary.h > 0 {
            c.paragraph(moved(row.summary), &entry.item.summary, p.dim, base - 1);
        }
        if let Some((open, mark)) = row.buttons {
            self.button(c, moved(open), c.px(8), t(K::MenuOpen), true, &Hit::Open(url.clone()));
            self.button(c, moved(mark), c.px(8), mark_label(entry.read), false, &Hit::Mark(url.clone()));
        }
    }

    fn empty(&self, c: &mut Canvas) {
        let p = &self.palette;
        if self.data.busy {
            // la forma de lo que está por llegar
            for n in 0..(c.size.1 / c.px(72)).min(5) {
                let y = n * c.px(72) + c.px(10);
                for (top, tall, part) in [(0, 10, 3), (18, 12, 9), (36, 12, 7)] {
                    c.fill(R { x: c.px(32), y: y + c.px(top), w: (c.size.0 - c.px(64)) * part / 10, h: c.px(tall) }, c.px(4), p.raised);
                }
            }
            return;
        }
        let (glyph, head, note) = if self.data.offline() {
            (OFFLINE_GLYPH, K::NewsOffline, K::NewsRetry)
        } else if self.ui.unread {
            (READ_ALL_GLYPH, K::NewsCaughtUp, K::NewsCaughtUpNote)
        } else {
            (EMPTY_GLYPH, K::NewsEmpty, K::NewsRetry)
        };
        let (w, middle) = (c.size.0, c.size.1 / 2);
        let line = |c: &Canvas, top: i32, tall: i32| R { x: c.px(16), y: middle + c.px(top), w: w - c.px(32), h: c.px(tall) };
        let (icon, first, second) = (line(c, -64, 40), line(c, -12, 24), line(c, 14, 20));
        c.glyph(icon, glyph, p.heading, 26);
        c.centered(first, t(head), p.text, self.look.base());
        c.centered(second, t(note), p.dim, self.look.small());
    }
}

fn is_on(ui: &Ui, hit: &Hit) -> bool {
    match hit {
        Hit::Scope(code) => ui.scope == *code,
        Hit::Topic(topic) => ui.topic == *topic,
        Hit::Unread => ui.unread,
        _ => false,
    }
}

pub fn render(buf: &mut [u32], scene: &Scene, data: &Data, ui: &Ui, motion: &Motion, look: &Look) {
    let painter = Painter { data, ui, motion, look, palette: Palette::new(look.theme) };
    let (w, h) = look.size;
    buf.fill(0);
    let mut c = Canvas { buf, size: look.size, scale: look.scale, family: &look.theme.font_family };
    let (panel, radius) = (R { x: 0, y: 0, w, h }, c.px(RADIUS_DIP));
    c.tint(panel, radius, painter.palette.bg, style(look.theme).opacity);
    c.ring(panel, radius, look.scale.max(1.0), painter.palette.edge);
    let active = ui.edge || ui.focus == Some(Hit::Resize);
    c.fill(scene.grip, scene.grip.w / 2, if active { painter.palette.accent } else { painter.palette.edge });
    painter.header(&mut c, scene);
    let slots: Vec<(Slot, Slot)> = scene.slots(ui.scroll).into_iter().map(|(url, to)| (motion.slot(&url, to), to)).collect();
    paint_list(&mut c, scene.list, &slots, (ui.scroll, scene.total), painter.palette.edge, |part, n, top| match n {
        Some(n) => painter.row(part, &data.entries[n], &scene.rows[n], top),
        None => painter.empty(part),
    });
    let inset = c.px(PAD_DIP);
    let foot = R { x: inset, w: w - inset * 2, ..scene.footer };
    c.fill(R { h: c.px(1), ..foot }, 0, painter.palette.behind[1]);
    let line = (foot.h - c.px(10)) / 2;
    for (n, hint) in t(K::NewsHint).lines().enumerate() {
        c.left(R { y: foot.y + c.px(3) + line * n as i32, h: line, ..foot }, hint, painter.palette.dim, look.small());
    }
}

// Controles que ve un lector de pantalla: (clave, acción, nodo). Las filas fuera de la vista también están.
pub fn controls(scene: &Scene, data: &Data, ui: &Ui) -> Vec<(String, Option<Hit>, accesskit::Node)> {
    use accesskit::{Action, Node, Role, Toggled};
    let node = |role: Role, label: String, r: R| {
        let mut node = Node::new(role);
        node.set_bounds(accesskit::Rect::new(r.x as f64, r.y as f64, (r.x + r.w) as f64, (r.y + r.h) as f64));
        if role == Role::Label {
            node.set_value(label);
        } else {
            node.set_label(label);
            node.add_action(Action::Click);
        }
        node
    };
    let mut out = vec![("status".to_string(), None, node(Role::Label, data.status(), scene.status))];
    out.push(("resize".to_string(), Some(Hit::Resize), node(Role::Button, t(K::NewsResize).to_string(), scene.grip)));
    for (hit, label, r) in &scene.controls {
        let role = if matches!(hit, Hit::Scope(_) | Hit::Topic(_)) { Role::RadioButton } else { Role::Button };
        let mut n = node(role, label.clone(), *r);
        if matches!(hit, Hit::Scope(_) | Hit::Topic(_) | Hit::Unread) {
            n.set_toggled(if is_on(ui, hit) { Toggled::True } else { Toggled::False });
        }
        out.push((format!("{hit:?}"), Some(hit.clone()), n));
    }
    for ((url, row), entry) in scene.keys.iter().zip(&scene.rows).zip(&data.entries) {
        let mut words = vec![entry.item.title.clone(), entry.source.clone(), ago(data.now - entry.item.published)];
        if !entry.read {
            words.push(t(K::NewsUnreadOne).to_string());
        }
        if row.buttons.is_some() && !entry.item.summary.is_empty() {
            words.push(entry.item.summary.clone());
        }
        let mut n = node(Role::ListItem, words.join(". "), scene.shift(row.rect, ui.scroll));
        if ui.selected.as_ref() == Some(url) {
            n.set_selected(true);
        }
        out.push((format!("row:{url}"), Some(Hit::Row(url.clone())), n));
        if let Some((open, mark)) = row.buttons {
            out.push(("open".into(), Some(Hit::Open(url.clone())), node(Role::Button, t(K::MenuOpen).into(), scene.shift(open, ui.scroll))));
            out.push(("mark".into(), Some(Hit::Mark(url.clone())), node(Role::Button, mark_label(entry.read).into(), scene.shift(mark, ui.scroll))));
        }
    }
    out
}

// Orden de Tab: la lista (`None`), los botones de la fila elegida, la cabecera y los filtros.
pub fn tab_order(scene: &Scene, selected: &Option<String>) -> Vec<Option<Hit>> {
    let row = selected.iter().flat_map(|url| [Some(Hit::Open(url.clone())), Some(Hit::Mark(url.clone()))]);
    std::iter::once(None).chain(row).chain(scene.controls.iter().map(|(hit, _, _)| Some(hit.clone()))).collect()
}
