// Estilo visual de las superficies: island (plano), terminal, glass, liquid-glass y retro.
use crate::layout::R;
use crate::theme::{contrast, mix, readable, rgb, Theme};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;

type Rgb = (u8, u8, u8);

const INK_DARK: Rgb = (14, 15, 24);
const INK_LIGHT: Rgb = (248, 249, 255);
const CLEAR_TINT: f32 = 0.10;
// los paneles se ven borrosos: se guardan a un cuarto de resolución
const FROST_SCALE: i32 = 4;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Style {
    Island,
    Terminal,
    Glass,
    Liquid,
    Retro,
}

impl Style {
    pub fn of(theme: &Theme) -> Style {
        match theme.style.as_str() {
            "terminal" => Style::Terminal,
            "glass" => Style::Glass,
            "liquid-glass" => Style::Liquid,
            "retro" => Style::Retro,
            _ => Style::Island,
        }
    }

    pub fn square(self) -> bool {
        matches!(self, Style::Terminal | Style::Retro)
    }
}

/// Qué va detrás del vidrio de una superficie.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Backdrop {
    /// Menú o panel: lo que tapa al abrirse.
    Popup,
    /// Dock o cluster que se esconden: lo que tapan al asomarse.
    Reveal,
    /// Barra siempre a la vista: el wallpaper.
    Bar,
}

/// Foto de un rect de pantalla, guardada a 1/`k` de resolución.
pub struct Strip {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub k: i32,
    pub px: Vec<u32>,
}

impl Strip {
    // lo que cae fuera de la foto repite el borde
    fn texel(&self, x: i32, y: i32) -> u32 {
        self.px[(y.clamp(0, self.h - 1) * self.w + x.clamp(0, self.w - 1)) as usize]
    }

    // color en el punto de pantalla (`sx`, `sy`)
    fn at(&self, sx: i32, sy: i32) -> [f32; 3] {
        if self.k == 1 {
            return channels(self.texel(sx - self.x, sy - self.y));
        }
        let k = self.k as f32;
        let (fx, fy) = ((sx - self.x) as f32 / k - 0.5, (sy - self.y) as f32 / k - 0.5);
        let (x, y) = (fx.floor() as i32, fy.floor() as i32);
        let (tx, ty) = (fx - x as f32, fy - y as f32);
        let [a, b, c, d] = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(i, j)| channels(self.texel(x + i, y + j)));
        std::array::from_fn(|n| (a[n] * (1.0 - tx) + b[n] * tx) * (1.0 - ty) + (c[n] * (1.0 - tx) + d[n] * tx) * ty)
    }

    // una foto que no cubre todo estiraría su borde sobre lo que falta
    fn contains(&self, area: R) -> bool {
        self.x <= area.x && self.y <= area.y && area.x + area.w <= self.x + self.w * self.k && area.y + area.h <= self.y + self.h * self.k
    }
}

fn channels(p: u32) -> [f32; 3] {
    [(p >> 16 & 255) as f32, (p >> 8 & 255) as f32, (p & 255) as f32]
}

fn pack(c: [f32; 3]) -> u32 {
    (c[0].round() as u32) << 16 | (c[1].round() as u32) << 8 | c[2].round() as u32
}

fn shrink(src: &Strip, k: i32) -> Strip {
    let (w, h) = ((src.w + k - 1) / k, (src.h + k - 1) / k);
    let mut px = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0.0f32; 3];
            for j in 0..k {
                for i in 0..k {
                    let c = channels(src.texel(x * k + i, y * k + j));
                    (0..3).for_each(|n| sum[n] += c[n]);
                }
            }
            px.push(pack(sum.map(|v| v / (k * k) as f32)));
        }
    }
    Strip { x: src.x, y: src.y, w, h, k, px }
}

// tres pasadas de caja por eje se aproximan a una gaussiana
fn blur(mut strip: Strip, radius: i32) -> Strip {
    let n = (2 * radius + 1) as f32;
    for pass in 0..6 {
        let across = pass % 2 == 0;
        let (lines, len) = if across { (strip.h, strip.w) } else { (strip.w, strip.h) };
        let mut out = strip.px.clone();
        for line in 0..lines {
            let index = |i: i32| {
                let i = i.clamp(0, len - 1);
                (if across { line * strip.w + i } else { i * strip.w + line }) as usize
            };
            let mut sum = [0.0f32; 3];
            for i in -radius..=radius {
                let c = channels(strip.px[index(i)]);
                (0..3).for_each(|k| sum[k] += c[k]);
            }
            for i in 0..len {
                out[index(i)] = pack(sum.map(|v| (v / n).clamp(0.0, 255.0)));
                let (gone, next) = (channels(strip.px[index(i - radius)]), channels(strip.px[index(i + radius + 1)]));
                (0..3).for_each(|k| sum[k] += next[k] - gone[k]);
            }
        }
        strip.px = out;
    }
    strip
}

thread_local! { static KEPT: RefCell<HashMap<(isize, i32), (u64, Rc<Strip>)>> = Default::default(); }

static GENERATION: AtomicU64 = AtomicU64::new(0);

static GLASS: AtomicBool = AtomicBool::new(false);

pub fn glass_in_use() -> bool {
    GLASS.load(Relaxed)
}

/// El wallpaper cambió: lo copiado de él ya no sirve.
pub fn forget() {
    GENERATION.fetch_add(1, Relaxed);
}

/// Cambia con el wallpaper; entra en las firmas de repintado.
pub fn generation() -> u64 {
    GENERATION.load(Relaxed)
}

/// La ventana se destruyó o soltó su superficie.
pub fn release(hwnd: HWND) {
    KEPT.with(|c| c.borrow_mut().retain(|(h, _), _| *h != hwnd.0 as isize));
}

/// Si hay que repintar las barras porque cambió lo que se ve detrás del vidrio.
pub unsafe fn wallpaper_changed(theme: &Theme) -> bool {
    thread_local! {
        static STAMP: RefCell<Option<(std::path::PathBuf, Option<std::time::SystemTime>)>> = Default::default();
        static SEEN: std::cell::Cell<u64> = Default::default();
    }
    let glass = matches!(Style::of(theme), Style::Glass | Style::Liquid);
    GLASS.store(glass, Relaxed);
    if !glass {
        return false;
    }
    let now = crate::desktop::wallpaper_stamp();
    STAMP.with(|last| {
        let mut last = last.borrow_mut();
        if last.as_ref() != Some(&now) {
            if last.is_some() {
                forget();
            }
            *last = Some(now);
        }
    });
    SEEN.replace(generation()) != generation()
}

unsafe fn copy(area: R, draw: impl Fn(HDC) -> bool) -> Option<Strip> {
    let mut surface = crate::surface::Surface::new((area.w, area.h))?;
    if !draw(surface.dc) {
        return None;
    }
    let _ = GdiFlush();
    Some(Strip { x: area.x, y: area.y, w: area.w, h: area.h, k: 1, px: surface.pixels().to_vec() })
}

unsafe fn screen(area: R) -> Option<Strip> {
    copy(area, |dc| {
        let from = GetDC(None);
        let copied = BitBlt(dc, 0, 0, area.w, area.h, from, area.x, area.y, SRCCOPY).is_ok();
        ReleaseDC(None, from);
        copied
    })
}

// Solo oculta se puede fotografiar sin salir en la foto; si no hay foto que sirva, lo de atrás es el wallpaper.
unsafe fn behind(hwnd: HWND, area: R, k: i32, scale: f32, backdrop: Backdrop) -> Option<Rc<Strip>> {
    if area.w <= 0 || area.h <= 0 {
        return None;
    }
    let key = (hwnd.0 as isize, k);
    let snapshot = backdrop != Backdrop::Bar && !IsWindowVisible(hwnd).as_bool();
    let now = generation();
    if !snapshot {
        if let Some(kept) = KEPT.with(|c| c.borrow().get(&key).filter(|(made, s)| *made == now && s.contains(area)).map(|(_, s)| s.clone())) {
            return Some(kept);
        }
    }
    let raw = if snapshot { screen(area) } else { copy(area, |dc| crate::desktop::paint_wallpaper(dc, area)) }?;
    let soft = if k == 1 { blur(raw, (2.0 * scale).round() as i32) } else { blur(shrink(&raw, k), 3) };
    let soft = Rc::new(soft);
    KEPT.with(|c| c.borrow_mut().insert(key, (now, soft.clone())));
    Some(soft)
}

// El tinte más transparente que deja leer el texto del theme sobre lo más claro y lo más oscuro de atrás.
fn frost_alpha(theme: &Theme, back: &Strip) -> f32 {
    let luma = |p: &&u32| {
        let c = channels(**p);
        (299.0 * c[0] + 587.0 * c[1] + 114.0 * c[2]) as u32
    };
    let ends = [back.px.iter().min_by_key(luma), back.px.iter().max_by_key(luma)];
    let (bg, fg, muted) = (rgb(&theme.background), rgb(&theme.foreground), rgb(&theme.muted));
    let readable_at = |a: f32| {
        ends.iter().flatten().all(|p| {
            let c = channels(**p);
            let under = mix(bg, (c[0] as u8, c[1] as u8, c[2] as u8), a);
            contrast(fg, under) >= 4.5 && contrast(muted, under) >= 3.0
        })
    };
    [0.70, 0.76, 0.82, 0.88, 0.94].into_iter().find(|a| readable_at(*a)).unwrap_or(0.97)
}

pub struct Skin {
    pub style: Style,
    at: R,
    back: Option<Rc<Strip>>,
    tint: f32,
    clear: bool,
    accent: Rgb,
    bg: Rgb,
}

impl Skin {
    /// El estilo para la superficie `hwnd` que va en `at` (pantalla).
    pub unsafe fn of(theme: &Theme, hwnd: HWND, at: R, scale: f32, backdrop: Backdrop) -> Skin {
        let style = Style::of(theme);
        let clear = backdrop != Backdrop::Popup && style == Style::Liquid;
        let back = matches!(style, Style::Glass | Style::Liquid).then(|| behind(hwnd, at, if clear { 1 } else { FROST_SCALE }, scale, backdrop)).flatten();
        let tint = match &back {
            Some(_) if clear => CLEAR_TINT,
            Some(back) => frost_alpha(theme, back),
            None => 1.0,
        };
        Skin { style, at, back, tint, clear, accent: rgb(&theme.accent), bg: rgb(&theme.background) }
    }

    /// Solo el marco del estilo, para ventanas opacas.
    pub fn flat(theme: &Theme) -> Skin {
        Skin { style: Style::of(theme), at: R { x: 0, y: 0, w: 0, h: 0 }, back: None, tint: 1.0, clear: false, accent: rgb(&theme.accent), bg: rgb(&theme.background) }
    }

    /// La superficie quedó en (`x`, `y`) dentro del área fotografiada.
    pub fn place(mut self, x: i32, y: i32) -> Skin {
        (self.at.x, self.at.y) = (x, y);
        self
    }

    pub fn glass(&self) -> bool {
        self.back.is_some()
    }

    /// Las superficies planas llevan el contorno de 1 px; los demás estilos traen el suyo.
    pub fn ring(&self) -> bool {
        self.style == Style::Island || (matches!(self.style, Style::Glass | Style::Liquid) && !self.glass())
    }

    /// Opacidad del fondo propio; `flat` es la del estilo plano.
    pub fn alpha(&self, flat: f32) -> f32 {
        match self.style {
            Style::Terminal | Style::Retro => 1.0,
            _ if self.glass() => self.tint,
            _ => flat,
        }
    }

    /// Termina el fondo ya pintado con `alpha`: compone lo de atrás o dibuja el marco del estilo.
    pub fn finish(&self, buf: &mut [u32], stride: i32, size: (i32, i32), radius: i32, scale: f32) {
        match self.style {
            Style::Terminal => {
                let t = (2.0 * scale).round() as i32;
                frame(buf, stride, size, 0, t, self.accent, self.accent);
            }
            Style::Retro => {
                let t = scale.round().max(1.0) as i32;
                let (dark, light, shade) = (mix((0, 0, 0), self.bg, 0.6), mix((255, 255, 255), self.bg, 0.4), mix((0, 0, 0), self.bg, 0.45));
                frame(buf, stride, size, 0, t, dark, dark);
                frame(buf, stride, size, t, 2 * t, light, shade);
                let (w, h) = size;
                for y in 3 * t..(5 * t).min(h) {
                    for x in 3 * t..w - 3 * t {
                        buf[(y * stride + x) as usize] = solid(self.accent);
                    }
                }
            }
            _ => {
                if let Some(back) = &self.back {
                    self.compose(back, buf, stride, size, radius, scale);
                }
            }
        }
    }

    // salida = capa propia + fondo bajo lo que le falta de opacidad
    fn compose(&self, back: &Strip, buf: &mut [u32], stride: i32, (w, h): (i32, i32), radius: i32, scale: f32) {
        let r = (crate::tune::corner(radius, w.min(h)) as f32).min(w.min(h) as f32 / 2.0);
        let (hw, hh) = (w as f32 / 2.0, h as f32 / 2.0);
        let edge = (28.0 * scale).min(hh);
        let full = (self.tint * 255.0) as u32 as f32;
        for row in 0..h {
            for col in 0..w {
                let i = (row * stride + col) as usize;
                let own = buf[i];
                let a = (own >> 24) as f32;
                if a == 0.0 || a == 255.0 {
                    continue;
                }
                let cover = (a / full).min(1.0);
                let (px, py) = (col as f32 + 0.5 - hw, row as f32 + 0.5 - hh);
                let (qx, qy) = (px.abs() - (hw - r), py.abs() - (hh - r));
                let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
                let (nx, ny) = if qx > 0.0 && qy > 0.0 {
                    let len = qx.hypot(qy);
                    (qx / len * px.signum(), qy / len * py.signum())
                } else if qx > qy {
                    (px.signum(), 0.0)
                } else {
                    (0.0, py.signum())
                };
                let t = (1.0 + d / edge).clamp(0.0, 1.0);
                let (sx, sy) = (self.at.x + col, self.at.y + row);
                let c = if self.clear {
                    // refracción: el borde trae lo de adentro, cada canal un poco distinto
                    let push = 34.0 * scale * t * t * t;
                    let spread = [1.08, 1.0, 0.92];
                    std::array::from_fn(|k| back.at((sx as f32 - nx * push * spread[k]).round() as i32, (sy as f32 - ny * push * spread[k]).round() as i32)[k])
                } else {
                    back.at(sx, sy)
                };
                let luma = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
                let light = (nx * -0.55 + ny * -0.83).abs();
                let strength = if self.clear { 0.9 } else { 0.35 };
                let rim = (-((d + 1.2) / 1.1).powi(2)).exp() * (0.25 + 0.75 * light.powi(3)) * strength;
                let shine = (rim + if self.clear { t.powi(6) * light * light * 0.2 } else { 0.0 }).clamp(0.0, 1.0);
                let under = cover - a / 255.0;
                let mut out = ((cover * 255.0).round() as u32) << 24;
                for (k, c) in c.into_iter().enumerate() {
                    let v = (luma + (c - luma) * 1.35).clamp(0.0, 255.0);
                    let v = (own >> (16 - 8 * k) & 255) as f32 + v * under.max(0.0);
                    let v = v + (255.0 * cover - v).max(0.0) * shine;
                    out |= (v.round() as u32).min(255) << (16 - 8 * k);
                }
                buf[i] = out;
            }
        }
    }

    /// El theme con la tinta que se lee sobre el vidrio claro ya pintado; sin cambios en los demás estilos.
    pub fn inked(&self, mut theme: Theme, buf: &[u32], stride: i32, size: (i32, i32)) -> Theme {
        if !(self.clear && self.glass()) {
            return theme;
        }
        let (ink, under) = ink_over(buf, stride, R { x: 0, y: 0, w: size.0, h: size.1 });
        let hex = |(r, g, b): Rgb| format!("#{r:02x}{g:02x}{b:02x}");
        theme.accent = hex(readable(rgb(&theme.accent), &[under], 3.0));
        theme.foreground = hex(ink);
        theme.muted = hex(mix(ink, under, 0.75));
        theme.background = hex(under);
        theme
    }
}

fn solid((r, g, b): Rgb) -> u32 {
    0xFF00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32
}

// marco cuadrado de `width` px a `inset` del borde: arriba e izquierda en `light`, abajo y derecha en `shade`
fn frame(buf: &mut [u32], stride: i32, (w, h): (i32, i32), inset: i32, width: i32, light: Rgb, shade: Rgb) {
    for y in inset..h - inset {
        for x in inset..w - inset {
            let (left, top, right, bottom) = (x - inset, y - inset, w - 1 - inset - x, h - 1 - inset - y);
            if left.min(top).min(right).min(bottom) < width {
                buf[(y * stride + x) as usize] = solid(if right.min(bottom) < left.min(top) { shade } else { light });
            }
        }
    }
}

// tinta que mejor se lee sobre el promedio de `cell`, y ese promedio
fn ink_over(buf: &[u32], stride: i32, cell: R) -> (Rgb, Rgb) {
    let mut sum = [0.0f32; 3];
    let mut n = 0.0f32;
    for y in cell.y.max(0)..cell.y + cell.h {
        for x in cell.x.max(0)..(cell.x + cell.w).min(stride) {
            let Some(p) = buf.get((y * stride + x) as usize) else { continue };
            let c = channels(*p);
            (0..3).for_each(|k| sum[k] += c[k]);
            n += 1.0;
        }
    }
    let under = ((sum[0] / n.max(1.0)) as u8, (sum[1] / n.max(1.0)) as u8, (sum[2] / n.max(1.0)) as u8);
    (if contrast(INK_DARK, under) > contrast(INK_LIGHT, under) { INK_DARK } else { INK_LIGHT }, under)
}

pub fn ink(buf: &[u32], stride: i32, cell: R) -> Rgb {
    ink_over(buf, stride, cell).0
}

#[cfg(test)]
#[path = "skin_tests.rs"]
mod tests;
