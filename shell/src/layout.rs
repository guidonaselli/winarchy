// Geometría de la isla en píxeles, sin Win32: la pinta `render_pill` y la consulta el hit-test del mouse.
// Todo se calcula con el borde pegado arriba; `place` lo espeja cuando la isla vive abajo.

const BAR_DIP: i32 = 24;
const PAD_DIP: i32 = 14;
const DOT_DIP: i32 = 6;
// la figura necesita más lado que un punto para distinguirse
const MARK_DIP: i32 = 10;
const GAP_DIP: i32 = 5;
const SEP_DIP: i32 = 12;
const CORNER_DIP: i32 = 14;
pub const PANEL_W_DIP: i32 = 300;
pub const MEDIA_DIP: i32 = 34;
const WEATHER_DIP: i32 = 24;
const BTN_DIP: i32 = 28;
pub const SECTION_GAP_DIP: i32 = 10;
const CHIP_H_DIP: i32 = 22;
const PANEL_TOP_DIP: i32 = 4;
const PANEL_BOTTOM_DIP: i32 = 14;
const PROGRESS_BAND_DIP: i32 = 6;
const CAL_HEAD_DIP: i32 = 22;
const CAL_WEEK_DIP: i32 = 14;
const CAL_CELL_DIP: i32 = 24;
const AGENDA_LINE_DIP: i32 = 17;
const JOIN_W_DIP: i32 = 56;
const AGENDA_ROW_DIP: i32 = 22;
const AGENDA_JOIN_DIP: i32 = 18;
pub const TIME_DIP: i32 = 46;
pub const HERO_BIG_DIP: i32 = 26;
const HERO_DIP: i32 = 56;
const HERO_JOIN_DIP: i32 = 22;
const MANAGE_W_DIP: i32 = 90;
pub const PROVIDERS: usize = 5;

pub fn px(dip: i32, scale: f32) -> i32 {
    (dip as f32 * scale).round() as i32
}

use crate::komorebi::Mode;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct R {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl R {
    fn new(x: i32, y: i32, w: i32, h: i32) -> R {
        R { x, y, w: w.max(0), h }
    }

    fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Workspace(usize),
    Prev,
    Toggle,
    Next,
    Pin,
    Weather,
    Clock,
    Temp,
    CalPrev,
    CalNext,
    // Celda de la grilla del mes, por índice.
    CalCell(usize),
    // "Unirse" de la línea de agenda n.
    Join(usize),
    HeroJoin,
    // Abre la vista de calendarios.
    Manage,
    Back,
    Remove(usize),
    Paste,
    Provider(usize),
    Surface,
}

#[derive(Clone, Default, Debug)]
pub struct Item {
    pub r: R,
    pub ws: usize,
    pub focused: bool,
}

#[derive(Clone, Default, Debug)]
pub struct PanelRects {
    pub cover: R,
    pub title: R,
    pub artist: R,
    pub weather: R,
    pub weather_title: R,
    pub weather_range: R,
    pub prev: R,
    pub toggle: R,
    pub next: R,
    pub notes: R,
    // La reunión que está por empezar, arriba de todo.
    pub hero: R,
    pub hero_join: R,
    // Borde izquierdo y ancho útil, para los divisores.
    pub pad: (i32, i32),
    pub cal_title: R,
    pub cal_prev: R,
    pub cal_next: R,
    pub cal_heads: Vec<R>,
    pub cal_cells: Vec<R>,
    pub agenda: Vec<R>,
    // Paralelo a `agenda`; ancho 0 en las líneas sin enlace.
    pub join: Vec<R>,
    pub world: R,
    pub manage: R,
    pub back: R,
    pub rows: Vec<R>,
    pub remove: Vec<R>,
    pub paste: R,
    pub status: R,
    pub providers: Vec<R>,
    pub help: R,
}

// Invierte el orden vertical de unas filas sin moverlas de su bloque.
trait ReverseY {
    fn reverse_y(&mut self);
}

impl ReverseY for Vec<R> {
    fn reverse_y(&mut self) {
        let ys: Vec<i32> = self.iter().rev().map(|r| r.y).collect();
        self.iter_mut().zip(ys).for_each(|(r, y)| r.y = y);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct PanelShape {
    pub media: bool,
    pub cover: bool,
    pub weather: bool,
    // Panel del reloj: filas de la grilla del mes (0 = no es ese panel).
    pub cal_rows: usize,
    pub agenda: usize,
    // Bit n: la línea n de la agenda lleva "Unirse".
    pub joins: u8,
    // Con reunión cerca: su bloque y si trae enlace.
    pub hero: Option<bool>,
    // Fila de relojes de otras ciudades bajo la agenda.
    pub world: bool,
    pub notes: bool,
    // Vista de calendarios: cuántos hay dados de alta.
    pub setup: Option<usize>,
    // Alto mínimo de esa vista: si encoge, el cursor queda afuera y la isla se pliega.
    pub floor: i32,
    // Relojes largos: no comparten fila con el enlace.
    pub wide: bool,
}

pub struct Inputs<'a> {
    pub scale: f32,
    pub width: i32,
    pub height: i32,
    pub flip: bool,
    pub clock_w: i32,
    pub temp_w: i32,
    pub dots: &'a [(usize, bool)],
    pub panel: Option<PanelShape>,
}

#[derive(Clone, Default, Debug)]
pub struct Layout {
    pub width: i32,
    pub height: i32,
    pub flip: bool,
    pub bar_h: i32,
    pub temp: R,
    pub dots: Vec<Item>,
    pub label: R,
    pub clock: R,
    pub progress: R,
    pub pin: R,
    pub panel: Option<PanelRects>,
}

pub fn bar_h(scale: f32) -> i32 {
    px(BAR_DIP, scale)
}

// Sitio que le quita a la etiqueta el botón de pin, que existe solo con el panel abierto.
pub fn pin_w(scale: f32) -> i32 {
    bar_h(scale) + px(SEP_DIP, scale)
}

pub fn progress_band(scale: f32) -> i32 {
    px(PROGRESS_BAND_DIP, scale)
}

fn dots_w(scale: f32, dots: &[(usize, bool)]) -> i32 {
    let w: i32 = dots.iter().map(|d| px(if d.1 { MARK_DIP } else { DOT_DIP }, scale)).sum();
    w + px(GAP_DIP, scale) * (dots.len() as i32 - 1).max(0)
}

fn lead_w(scale: f32, temp_w: i32, dots: &[(usize, bool)]) -> i32 {
    let dots_w = if dots.is_empty() { 0 } else { dots_w(scale, dots) + px(SEP_DIP, scale) };
    dots_w + if temp_w > 0 { temp_w + px(SEP_DIP, scale) } else { 0 }
}

// Ancho natural de la barra: margen, puntos, etiqueta opcional y reloj.
pub fn bar_width(scale: f32, temp_w: i32, dots: &[(usize, bool)], label_w: i32, clock_w: i32) -> i32 {
    let label = if label_w > 0 { label_w + px(SEP_DIP, scale) } else { 0 };
    px(PAD_DIP, scale) * 2 + lead_w(scale, temp_w, dots) + label + clock_w
}

// Líneas de la ayuda de un proveedor.
const HELP_LINES: i32 = 3;

pub fn panel_height(scale: f32, shape: PanelShape) -> i32 {
    let gap = px(crate::tune::space(SECTION_GAP_DIP), scale);
    let (line, chip) = (px(AGENDA_LINE_DIP, scale), px(CHIP_H_DIP, scale));
    let ends = px(PANEL_TOP_DIP, scale) + px(PANEL_BOTTOM_DIP, scale);
    if let Some(n) = shape.setup {
        let rows = n as i32 * chip + if n > 0 { gap } else { 0 };
        return (ends + px(CAL_HEAD_DIP, scale) + 2 + rows + chip + line + chip + gap + HELP_LINES * line).max(shape.floor);
    }
    let hero = if shape.hero.is_some() { px(HERO_DIP, scale) } else { 0 };
    if shape.cal_rows > 0 {
        let head = px(CAL_HEAD_DIP + 2 + CAL_WEEK_DIP + 2, scale);
        let agenda = if shape.agenda > 0 { shape.agenda as i32 * px(AGENDA_ROW_DIP, scale) + gap } else { 0 };
        // sin calendarios, los relojes y el enlace van en filas separadas
        let foot = line + if shape.world && (shape.agenda == 0 || shape.wide) { line + gap } else { 0 };
        let next = if hero > 0 { hero + gap } else { 0 };
        return (ends + next + head + shape.cal_rows as i32 * px(CAL_CELL_DIP, scale) + gap + agenda + foot).max(shape.floor);
    }
    let sections = [
        hero,
        if shape.agenda > 0 { shape.agenda as i32 * px(AGENDA_ROW_DIP, scale) } else { 0 },
        if shape.media { px(MEDIA_DIP, scale) } else { 0 },
        if shape.weather { px(WEATHER_DIP, scale) } else { 0 },
        if shape.notes { line } else { 0 },
    ];
    let shown = sections.iter().filter(|h| **h > 0);
    (ends + shown.clone().sum::<i32>() + gap * (shown.count() as i32 - 1).max(0)).max(shape.floor)
}

// Radio de las esquinas de abajo; nunca mayor que la mitad de la altura.
pub fn corner(scale: f32, height: i32) -> i32 {
    px(crate::tune::radius(CORNER_DIP), scale).min(height / 2)
}

// Suavizado de entrada/salida (smoothstep) para el fade del contenido.
pub fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// Mezcla un píxel RGB hacia `base` con factor `f` (1 = píxel intacto, 0 = solo fondo); no toca el alfa.
pub fn blend_toward(p: u32, base: (u8, u8, u8), f: f32) -> u32 {
    let ch = |shift: u32, b: u8| {
        let c = ((p >> shift) & 0xFF) as f32;
        ((b as f32 + (c - b as f32) * f).round().clamp(0.0, 255.0) as u32) << shift
    };
    (p & 0xFF00_0000) | ch(16, base.0) | ch(8, base.1) | ch(0, base.2)
}

// Cobertura 0..1 del notch: esquinas de arriba rectas (pegadas al borde), las de abajo redondeadas.
pub fn notch_coverage(x: f32, y: f32, w: f32, h: f32, r: f32, flip: bool) -> f32 {
    let y = if flip { h - y } else { y };
    if y <= h - r {
        return 1.0;
    }
    let cx = x.clamp(r, w - r);
    (r - ((x - cx).powi(2) + (y - (h - r)).powi(2)).sqrt() + 0.5).clamp(0.0, 1.0)
}

impl Layout {
    pub fn new(i: &Inputs) -> Layout {
        let s = i.scale;
        let (pad, sep, bar) = (px(PAD_DIP, s), px(SEP_DIP, s), bar_h(s));
        let mut x = pad;
        let dot_h = px(DOT_DIP, s);
        let dots = i
            .dots
            .iter()
            .map(|&(ws, focused)| {
                let w = px(if focused { MARK_DIP } else { DOT_DIP }, s);
                let h = if focused { w } else { dot_h };
                let it = Item { r: R::new(x, (bar - h) / 2, w, h), ws, focused };
                x += w + px(GAP_DIP, s);
                it
            })
            .collect::<Vec<_>>();
        let lead_end = pad + lead_w(s, i.temp_w, i.dots);
        let temp = if i.temp_w > 0 { R::new(lead_end - sep - i.temp_w, 0, i.temp_w, bar) } else { R::default() };
        let clock = R::new(i.width - pad - i.clock_w, 0, i.clock_w, bar);
        // El botón de pin solo existe con el panel abierto y le quita sitio a la etiqueta.
        let pin = if i.panel.is_some() { R::new(clock.x - sep - bar, 0, bar, bar) } else { R::default() };
        let label_end = if i.panel.is_some() { pin.x } else { clock.x } - sep;
        let label = R::new(lead_end, 0, label_end - lead_end, bar);
        let progress = R::new(pad, bar + px(2, s), i.width - 2 * pad, px(2, s));
        let panel = i.panel.map(|shape| Self::panel_rects(s, i, shape, bar));
        Layout { width: i.width, height: i.height, flip: i.flip, bar_h: bar, temp, dots, label, clock, progress, pin, panel }
    }

    // La línea de agenda y, si tiene enlace, su botón a la derecha.
    fn agenda_rects(s: f32, p: &mut PanelRects, shape: PanelShape, x: i32, y: i32, w: i32) {
        let (line, join, jh) = (px(AGENDA_ROW_DIP, s), px(JOIN_W_DIP, s), px(AGENDA_JOIN_DIP, s));
        for n in 0..shape.agenda {
            let (row, on) = (y + n as i32 * line, shape.joins & (1 << n) != 0);
            p.agenda.push(R::new(x, row, w - if on { join + px(SEP_DIP, s) } else { 0 }, line));
            p.join.push(R::new(x + w - join, row + (line - jh) / 2, if on { join } else { 0 }, jh));
        }
    }

    // El orden visual (título arriba) no cambia al pegar la isla abajo: se espeja dentro del panel.
    fn unflip(p: &mut PanelRects, total: i32, bar: i32) {
        let one = [&mut p.hero, &mut p.hero_join, &mut p.cal_title, &mut p.cal_prev, &mut p.cal_next, &mut p.world, &mut p.manage, &mut p.back, &mut p.paste, &mut p.status, &mut p.help];
        let many = p.cal_heads.iter_mut().chain(&mut p.cal_cells).chain(&mut p.agenda).chain(&mut p.join).chain(&mut p.rows).chain(&mut p.remove).chain(&mut p.providers);
        for r in one.into_iter().chain(many) {
            r.y = 2 * bar + total - r.y - r.h;
        }
    }

    fn calendar_rects(s: f32, i: &Inputs, shape: PanelShape, bar: i32) -> PanelRects {
        let (pad, gap) = (px(PAD_DIP, s), px(crate::tune::space(SECTION_GAP_DIP), s));
        let right = i.width - pad;
        let (head, week, cell, line, btn) = (px(CAL_HEAD_DIP, s), px(CAL_WEEK_DIP, s), px(CAL_CELL_DIP, s), px(AGENDA_LINE_DIP, s), px(BTN_DIP, s));
        let col = ((right - pad) / 7).max(0);
        let x0 = pad + (right - pad - 7 * col) / 2;
        let mut y = bar + px(PANEL_TOP_DIP, s);
        let mut p = PanelRects { pad: (pad, right - pad), ..Default::default() };
        y = Self::hero_rects(s, &mut p, shape, pad, y, right - pad);
        (p.cal_title, p.cal_prev, p.cal_next) = (R::new(pad, y, right - pad - 2 * btn, head), R::new(right - 2 * btn, y, btn, head), R::new(right - btn, y, btn, head));
        y += px(CAL_HEAD_DIP + 2, s);
        p.cal_heads = (0..7).map(|c| R::new(x0 + c * col, y, col, week)).collect();
        y += px(CAL_WEEK_DIP + 2, s);
        p.cal_cells = (0..shape.cal_rows * 7).map(|n| R::new(x0 + (n % 7) as i32 * col, y + (n / 7) as i32 * cell, col, cell)).collect();
        y += shape.cal_rows as i32 * cell + gap;
        Self::agenda_rects(s, &mut p, shape, pad, y, right - pad);
        if shape.agenda > 0 {
            y += shape.agenda as i32 * px(AGENDA_ROW_DIP, s) + gap;
        }
        if shape.agenda > 0 && !shape.wide {
            let manage = px(MANAGE_W_DIP, s);
            p.world = R::new(pad, y, if shape.world { right - pad - manage } else { 0 }, line);
            p.manage = R::new(right - manage, y, manage, line);
        } else {
            if shape.world {
                p.world = R::new(pad, y, right - pad, line);
                y += line + gap;
            }
            p.manage = R::new(pad, y, right - pad, line);
        }
        p.pad = (pad, right - pad);
        p
    }

    fn hero_rects(s: f32, p: &mut PanelRects, shape: PanelShape, x: i32, y: i32, w: i32) -> i32 {
        let Some(join) = shape.hero else { return y };
        let (h, jw, jh) = (px(HERO_DIP, s), px(JOIN_W_DIP, s), px(HERO_JOIN_DIP, s));
        p.hero = R::new(x, y, w - if join { jw + px(SEP_DIP, s) } else { 0 }, h);
        // centrado: así el espejado de la isla abajo no lo mueve dentro del bloque
        p.hero_join = R::new(x + w - jw, y + (h - jh) / 2, if join { jw } else { 0 }, jh);
        y + h + px(crate::tune::space(SECTION_GAP_DIP), s)
    }

    fn setup_rects(s: f32, i: &Inputs, count: usize, bar: i32) -> PanelRects {
        let (pad, gap) = (px(PAD_DIP, s), px(crate::tune::space(SECTION_GAP_DIP), s));
        let right = i.width - pad;
        let (head, line, chip, btn) = (px(CAL_HEAD_DIP, s), px(AGENDA_LINE_DIP, s), px(CHIP_H_DIP, s), px(BTN_DIP, s));
        let mut y = bar + px(PANEL_TOP_DIP, s);
        let mut p = PanelRects { back: R::new(pad, y, btn, head), cal_title: R::new(pad + btn, y, right - pad - btn, head), ..Default::default() };
        y += head + 2;
        for n in 0..count {
            let row = y + n as i32 * chip;
            p.rows.push(R::new(pad, row, right - pad - btn, chip));
            p.remove.push(R::new(right - btn, row, btn, chip));
        }
        y += count as i32 * chip + if count > 0 { gap } else { 0 };
        p.paste = R::new(pad, y, right - pad, chip);
        y += chip;
        p.status = R::new(pad, y, right - pad, line);
        y += line;
        let each = (right - pad) / PROVIDERS as i32;
        p.providers = (0..PROVIDERS as i32).map(|n| R::new(pad + n * each, y, each, chip)).collect();
        y += chip + gap;
        p.help = R::new(pad, y, right - pad, HELP_LINES * line);
        p
    }

    fn panel_rects(s: f32, i: &Inputs, shape: PanelShape, bar: i32) -> PanelRects {
        if shape.setup.is_some() || shape.cal_rows > 0 {
            let mut p = match shape.setup {
                Some(n) => Self::setup_rects(s, i, n, bar),
                None => Self::calendar_rects(s, i, shape, bar),
            };
            if i.flip {
                Self::unflip(&mut p, panel_height(s, shape), bar);
            }
            return p;
        }
        let (pad, gap) = (px(PAD_DIP, s), px(crate::tune::space(SECTION_GAP_DIP), s));
        let right = i.width - pad;
        let mut y = bar + px(PANEL_TOP_DIP, s);
        let mut p = PanelRects { pad: (pad, right - pad), ..Default::default() };
        y = Self::hero_rects(s, &mut p, shape, pad, y, right - pad);
        if shape.agenda > 0 {
            Self::agenda_rects(s, &mut p, shape, pad, y, right - pad);
            if i.flip {
                p.agenda.reverse_y();
                p.join.reverse_y();
            }
            y += shape.agenda as i32 * px(AGENDA_ROW_DIP, s) + gap;
        }
        if shape.media {
            let (mh, bw) = (px(MEDIA_DIP, s), px(BTN_DIP, s));
            p.next = R::new(right - bw, y, bw, mh);
            p.toggle = R::new(right - 2 * bw, y, bw, mh);
            p.prev = R::new(right - 3 * bw, y, bw, mh);
            let left = if shape.cover { pad + mh + px(SEP_DIP, s) } else { pad };
            p.cover = R::new(pad, y, left - pad - if shape.cover { px(SEP_DIP, s) } else { 0 }, mh);
            let text_w = p.prev.x - left - px(SEP_DIP, s);
            p.title = R::new(left, y, text_w, mh / 2);
            p.artist = R::new(left, y + mh / 2, text_w, mh / 2);
            if i.flip {
                std::mem::swap(&mut p.title.y, &mut p.artist.y);
            }
            y += mh + gap;
        }
        if shape.weather {
            let wh = px(WEATHER_DIP, s);
            p.weather = R::new(pad, y, right - pad, wh);
            p.weather_title = R::new(pad, y, right - pad - px(90, s), wh);
            p.weather_range = R::new(right - px(90, s), y, px(90, s), wh);
            y += wh + gap;
        }
        if shape.notes {
            p.notes = R::new(pad, y, right - pad, px(AGENDA_LINE_DIP, s));
        }
        p
    }

    // Convierte un rectángulo "con el borde arriba" a coordenadas de bitmap.
    pub fn place(&self, r: R) -> R {
        if self.flip { R { y: self.height - r.y - r.h, ..r } } else { r }
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return None;
        }
        let y = if self.flip { self.height - 1 - y } else { y };
        if self.pin.w > 0 && self.pin.contains(x, y) {
            return Some(Hit::Pin);
        }
        let reach = self.bar_h / 4;
        if self.temp.w > 0 && R::new(self.temp.x - reach, 0, self.temp.w + 2 * reach, self.bar_h).contains(x, y) {
            return Some(Hit::Temp);
        }
        if R::new(self.clock.x - reach, 0, self.clock.w + 2 * reach, self.bar_h).contains(x, y) {
            return Some(Hit::Clock);
        }
        if let Some(p) = &self.panel {
            if p.hero_join.w > 0 && p.hero_join.contains(x, y) {
                return Some(Hit::HeroJoin);
            }
            for (r, h) in [(p.cal_prev, Hit::CalPrev), (p.cal_next, Hit::CalNext)] {
                if r.w > 0 && r.contains(x, y) {
                    return Some(h);
                }
            }
            if let Some(n) = p.cal_cells.iter().position(|c| c.contains(x, y)) {
                return Some(Hit::CalCell(n));
            }
            for (r, h) in [(p.prev, Hit::Prev), (p.toggle, Hit::Toggle), (p.next, Hit::Next)] {
                if r.contains(x, y) {
                    return Some(h);
                }
            }
            if p.weather.w > 0 && p.weather.contains(x, y) {
                return Some(Hit::Weather);
            }
            for (rects, hit) in [(&p.join, Hit::Join as fn(usize) -> Hit), (&p.remove, Hit::Remove), (&p.providers, Hit::Provider)] {
                if let Some(n) = rects.iter().position(|r| r.w > 0 && r.contains(x, y)) {
                    return Some(hit(n));
                }
            }
            for (r, h) in [(p.back, Hit::Back), (p.manage, Hit::Manage), (p.paste, Hit::Paste)] {
                if r.w > 0 && r.contains(x, y) {
                    return Some(h);
                }
            }
        }
        let slack = self.bar_h / 4;
        self.dots
            .iter()
            .find(|d| R::new(d.r.x - slack / 2, 0, d.r.w + slack, self.bar_h).contains(x, y))
            .map(|d| Hit::Workspace(d.ws))
            .or(Some(Hit::Surface))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Switch {
    Focus(usize),
    CycleMode,
    LayoutMenu(Option<usize>),
}

// `asked`: workspace recién pedido, quizá sin confirmar; el segundo clic de un doble clic no le cambia el modo
pub fn switch(hit: Hit, reported: usize, right: bool, asked: Option<usize>) -> Option<Switch> {
    let focused = asked.unwrap_or(reported);
    match (hit, right) {
        (Hit::Workspace(i), false) if i == focused => asked.is_none().then_some(Switch::CycleMode),
        (Hit::Workspace(i), false) => Some(Switch::Focus(i)),
        // repetir el foco sobre lo ya confirmado le quitaría el menú abierto
        (Hit::Workspace(i), true) => Some(Switch::LayoutMenu((i != reported || i != focused).then_some(i))),
        _ => None,
    }
}

// No usa el radio del theme: un cuadrado muy redondeado se confundiría con el círculo.
pub fn mark_coverage(mode: Mode, x: f32, y: f32, side: f32) -> f32 {
    let rounded = |rad: f32| rad - ((x - x.clamp(rad, side - rad)).powi(2) + (y - y.clamp(rad, side - rad)).powi(2)).sqrt();
    let inside = match mode {
        Mode::Tiling => rounded(side * 0.2),
        Mode::Scrolling => rounded(side / 2.0),
        Mode::Floating => {
            let slant = |from_edge: f32| (2.0 * from_edge + y - side) / 5f32.sqrt();
            slant(x).min(slant(side - x)).min(side - y)
        }
    };
    (inside + 0.5).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs(flip: bool, panel: Option<PanelShape>, dots: &[(usize, bool)]) -> Layout {
        let width = bar_width(1.0, 0, dots, 0, 40).max(PANEL_W_DIP);
        let height = bar_h(1.0) + panel.map_or(0, |p| panel_height(1.0, p));
        Layout::new(&Inputs { scale: 1.0, width, height, flip, clock_w: 40, temp_w: 0, dots, panel })
    }

    #[test]
    fn notch_is_square_on_top_and_round_below() {
        let (w, h, r) = (100.0, 40.0, 14.0);
        assert_eq!(notch_coverage(0.5, 0.5, w, h, r, false), 1.0);
        assert!(notch_coverage(0.5, h - 0.5, w, h, r, false) < 0.1);
        assert!(notch_coverage(0.5, 0.5, w, h, r, true) < 0.1);
        assert_eq!(notch_coverage(0.5, h - 0.5, w, h, r, true), 1.0);
    }

    #[test]
    fn fade_blends_between_background_and_pixel() {
        let base = (10, 20, 30);
        let p = 0x00C8_C8C8;
        assert_eq!(blend_toward(p, base, 1.0), p);
        assert_eq!(blend_toward(p, base, 0.0), 10 << 16 | 20 << 8 | 30);
        let half = blend_toward(p, base, 0.5);
        assert_eq!((half >> 16) & 0xFF, 105);
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
        assert!(ease(0.25) < 0.25 && ease(0.75) > 0.75);
    }

    #[test]
    fn temperature_sits_after_the_dots_and_is_hit() {
        let dots = [(0, true), (1, false)];
        let width = bar_width(1.0, 30, &dots, 0, 40);
        let l = Layout::new(&Inputs { scale: 1.0, width, height: bar_h(1.0), flip: false, clock_w: 40, temp_w: 30, dots: &dots, panel: None });
        assert!(l.temp.x >= l.dots[1].r.x + l.dots[1].r.w && l.temp.x + l.temp.w <= l.label.x + 1);
        assert_eq!(l.hit(l.temp.x + 1, l.temp.y + 1), Some(Hit::Temp));
        let none = Layout::new(&Inputs { scale: 1.0, width, height: bar_h(1.0), flip: false, clock_w: 40, temp_w: 0, dots: &dots, panel: None });
        assert_eq!(none.temp.w, 0);
    }

    #[test]
    fn dots_hit_their_workspace_and_the_rest_is_surface() {
        let l = inputs(false, None, &[(0, true), (2, false)]);
        let d = &l.dots[1];
        assert_eq!(l.hit(d.r.x + 1, 5), Some(Hit::Workspace(2)));
        assert_eq!(l.hit(l.clock.x + 1, 5), Some(Hit::Clock));
        assert_eq!(l.pin.w, 0, "sin panel no hay botón de pin");
        assert_eq!(l.hit(-1, 5), None);
    }

    #[test]
    fn the_focused_workspace_cycles_and_the_right_button_picks_a_layout() {
        use Switch::*;
        assert_eq!(switch(Hit::Workspace(1), 1, false, None), Some(CycleMode));
        assert_eq!(switch(Hit::Workspace(2), 1, false, None), Some(Focus(2)));
        assert_eq!(switch(Hit::Workspace(1), 1, true, None), Some(LayoutMenu(None)));
        assert_eq!(switch(Hit::Workspace(2), 1, true, None), Some(LayoutMenu(Some(2))));
        assert_eq!(switch(Hit::Clock, 1, true, None), None);
        // segundo clic de un doble clic, con komorebi atrasado o ya al día
        assert_eq!(switch(Hit::Workspace(2), 1, false, Some(2)), None);
        assert_eq!(switch(Hit::Workspace(2), 2, false, Some(2)), None);
        assert_eq!(switch(Hit::Workspace(1), 1, false, Some(2)), Some(Focus(1)));
        assert_eq!(switch(Hit::Workspace(2), 1, true, Some(2)), Some(LayoutMenu(Some(2))));
        assert_eq!(switch(Hit::Workspace(2), 2, true, Some(2)), Some(LayoutMenu(None)));
        assert_eq!(switch(Hit::Workspace(2), 2, true, Some(3)), Some(LayoutMenu(Some(2))));
    }

    #[test]
    fn each_mode_has_its_own_shape() {
        let at = |x, y| [Mode::Tiling, Mode::Scrolling, Mode::Floating].map(|m| mark_coverage(m, x, y, 10.0));
        assert_eq!(at(5.0, 5.0), [1.0; 3]);
        let [square, circle, triangle] = at(0.5, 0.5);
        assert!(square > 0.0 && circle == 0.0 && triangle == 0.0);
        let [square, circle, triangle] = at(1.0, 9.0);
        assert!(square == 1.0 && circle < 0.5 && triangle > 0.5);
        assert_eq!(at(5.0, 0.5)[1], at(5.0, 9.5)[1]);
    }

    #[test]
    fn panel_controls_are_hit() {
        let shape = PanelShape { media: true, weather: true, agenda: 2, joins: 0b10, notes: true, ..Default::default() };
        let l = inputs(false, Some(shape), &[(0, true), (1, false)]);
        let p = l.panel.as_ref().unwrap();
        assert_eq!(l.hit(p.toggle.x + 2, p.toggle.y + 2), Some(Hit::Toggle));
        assert_eq!(l.hit(p.prev.x + 2, p.prev.y + 2), Some(Hit::Prev));
        assert_eq!(l.hit(p.next.x + 2, p.next.y + 2), Some(Hit::Next));
        assert_eq!(l.hit(p.title.x + 2, p.title.y + 2), Some(Hit::Surface));
        assert_eq!(l.hit(l.pin.x + 2, l.pin.y + 2), Some(Hit::Pin));
        assert_eq!(l.hit(p.weather.x + 2, p.weather.y + 2), Some(Hit::Weather));
        assert_eq!((p.join[0].w, l.hit(p.join[1].x + 2, p.join[1].y + 2)), (0, Some(Hit::Join(1))));
        assert!(p.agenda[1].x + p.agenda[1].w <= p.join[1].x);
        assert!(l.pin.x + l.pin.w <= l.clock.x && l.label.x + l.label.w <= l.pin.x);
    }

    #[test]
    fn todays_first_event_stays_on_top_when_the_island_is_at_the_bottom() {
        let shape = PanelShape { agenda: 3, joins: 0b001, ..Default::default() };
        let l = inputs(true, Some(shape), &[]);
        let p = l.panel.as_ref().unwrap();
        let (first, last) = (l.place(p.agenda[0]), l.place(p.agenda[2]));
        assert!(first.y < last.y);
        let join = l.place(p.join[0]);
        assert_eq!((join.y - first.y, l.hit(join.x + 2, join.y + 2)), ((first.h - join.h) / 2, Some(Hit::Join(0))));
    }

    #[test]
    fn the_calendar_setup_hits_every_control_and_stays_inside() {
        for (scale, flip) in [(1.0, false), (1.5, true)] {
            let shape = PanelShape { setup: Some(2), ..Default::default() };
            let (width, height) = (px(PANEL_W_DIP, scale), bar_h(scale) + panel_height(scale, shape));
            let l = Layout::new(&Inputs { scale, width, height, flip, clock_w: px(40, scale), temp_w: 0, dots: &[], panel: Some(shape) });
            let p = l.panel.as_ref().unwrap();
            let at = |r: R| {
                let r = l.place(r);
                assert!(r.x >= 0 && r.x + r.w <= width && r.y >= 0 && r.y + r.h <= height, "{r:?} fuera de {width}x{height}");
                l.hit(r.x + 2, r.y + 2)
            };
            assert_eq!(at(p.back), Some(Hit::Back));
            assert_eq!(at(p.remove[1]), Some(Hit::Remove(1)));
            assert_eq!(at(p.paste), Some(Hit::Paste));
            assert_eq!(at(p.providers[4]), Some(Hit::Provider(4)));
            assert_eq!(at(p.help), Some(Hit::Surface));
            assert!(l.place(p.cal_title).y < l.place(p.help).y);
        }
    }

    #[test]
    fn the_calendar_setup_is_never_shorter_than_the_view_it_replaces() {
        let month = panel_height(1.0, PanelShape { cal_rows: 5, agenda: 3, world: true, ..Default::default() });
        let setup = PanelShape { setup: Some(0), floor: month, ..Default::default() };
        assert!(panel_height(1.0, PanelShape { floor: 0, ..setup }) < month);
        assert_eq!(panel_height(1.0, setup), month);
    }

    #[test]
    fn flip_mirrors_hit_testing_and_placement() {
        let shape = PanelShape { media: true, weather: true, ..Default::default() };
        let l = inputs(true, Some(shape), &[(0, true)]);
        let p = l.panel.as_ref().unwrap();
        let placed = l.place(p.toggle);
        assert_eq!(l.hit(placed.x + 2, placed.y + 2), Some(Hit::Toggle));
        assert!(l.place(R::new(0, 0, 1, l.bar_h)).y > l.place(p.toggle).y);
    }

    #[test]
    fn everything_stays_inside_the_box_at_any_scale() {
        for scale in [1.0, 1.5, 2.0] {
            let dots = [(0, false), (1, true), (2, false)];
            let shape = Some(PanelShape { media: true, cover: true, weather: true, agenda: 3, joins: 0b111, notes: true, hero: Some(true), ..Default::default() });
            let width = px(PANEL_W_DIP, scale);
            let height = bar_h(scale) + panel_height(scale, shape.unwrap());
            let l = Layout::new(&Inputs { scale, width, height, flip: false, clock_w: px(40, scale), temp_w: 0, dots: &dots, panel: shape });
            let p = l.panel.as_ref().unwrap();
            let rects = [p.cover, p.title, p.artist, p.weather, p.weather_title, p.weather_range, p.prev, p.toggle, p.next, p.notes, p.hero, p.hero_join, l.clock].into_iter().chain(p.agenda.iter().chain(&p.join).copied());
            for r in rects {
                assert!(r.x >= 0 && r.w >= 0 && r.x + r.w <= width && r.y >= 0 && r.y + r.h <= height, "{r:?} fuera de {width}x{height} a {scale}");
            }
            assert!((p.cover.w, p.cover.h) == (px(MEDIA_DIP, scale), px(MEDIA_DIP, scale)) && p.cover.x + p.cover.w < p.title.x && p.title.w > px(80, scale));
            assert!(l.label.x + l.label.w <= l.clock.x, "la etiqueta pisa el reloj a {scale}");
        }
    }

    #[test]
    fn calendar_panel_hits_cells_and_stays_inside_in_both_orientations() {
        for (scale, flip, hero, agenda) in [(1.0, false, None, 3), (1.0, true, Some(true), 3), (1.5, true, None, 0), (1.5, false, Some(false), 3)] {
            let shape = PanelShape { cal_rows: 5, agenda, world: true, hero, ..Default::default() };
            let width = px(PANEL_W_DIP, scale);
            let height = bar_h(scale) + panel_height(scale, shape);
            let l = Layout::new(&Inputs { scale, width, height, flip, clock_w: px(40, scale), temp_w: 0, dots: &[(0, true)], panel: Some(shape) });
            let p = l.panel.as_ref().unwrap();
            assert_eq!((p.cal_cells.len(), p.cal_heads.len(), p.agenda.len()), (35, 7, agenda));
            for (n, c) in p.cal_cells.iter().enumerate() {
                let r = l.place(*c);
                assert_eq!(l.hit(r.x + 2, r.y + 2), Some(Hit::CalCell(n)), "celda {n} flip={flip}");
            }
            let n = l.place(p.cal_next);
            assert_eq!(l.hit(n.x + 2, n.y + 2), Some(Hit::CalNext));
            let pv = l.place(p.cal_prev);
            assert_eq!(l.hit(pv.x + 2, pv.y + 2), Some(Hit::CalPrev));
            if hero == Some(true) {
                let j = l.place(p.hero_join);
                assert_eq!(l.hit(j.x + 2, j.y + 2), Some(Hit::HeroJoin));
                assert!(l.place(p.hero).y < l.place(p.cal_title).y, "la reunión queda arriba del mes");
            }
            for r in [p.hero, p.hero_join, p.cal_title, p.cal_prev, p.cal_next, p.world, p.manage].into_iter().chain(p.cal_heads.iter().copied()).chain(p.cal_cells.iter().copied()).chain(p.agenda.iter().copied()).filter(|r| r.w > 0) {
                let r = l.place(r);
                assert!(r.x >= 0 && r.x + r.w <= width && r.y >= 0 && r.y + r.h <= height, "{r:?} fuera de {width}x{height}");
            }
            let last = l.place(p.agenda.last().copied().unwrap_or(p.manage));
            assert!(l.place(p.cal_title).y < last.y, "el título queda arriba de la agenda en flip={flip}");
        }
    }

    #[test]
    fn panel_grows_with_its_sections() {
        let base = panel_height(1.0, PanelShape::default());
        for shape in [PanelShape { media: true, ..Default::default() }, PanelShape { agenda: 1, ..Default::default() }, PanelShape { weather: true, ..Default::default() }, PanelShape { notes: true, ..Default::default() }] {
            assert!(panel_height(1.0, shape) > base, "{shape:?}");
        }
    }
}
