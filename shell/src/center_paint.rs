// Colores y dibujo del panel: la paleta sale del theme con contraste garantizado y el lienzo aplica la escala.
use crate::dock::{blend, draw_label, draw_paragraph, fill_round_a, premul, raster};
use crate::layout::{px, R};
use crate::text::{BOLD, REGULAR};
use crate::theme::{contrasting_color, mix, readable, rgb, Theme};
use windows::Win32::Graphics::Gdi::{DRAW_TEXT_FORMAT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_RIGHT, DT_SINGLELINE, DT_VCENTER};

type Color = (u8, u8, u8);

const TEXT_MIN: f64 = 4.5;
const MARK_MIN: f64 = 3.0;
const ICONS_FONT: &str = "Segoe Fluent Icons";

// `muted` no se usa: en varios themes es un gris de texto y deja ilegible lo que se escriba encima.
pub struct Palette {
    pub bg: Color,
    pub raised: Color,
    pub lifted: Color,
    pub selected: Color,
    pub behind: [Color; 2],
    pub text: Color,
    pub dim: Color,
    pub disabled: Color,
    pub accent: Color,
    pub accent_lifted: Color,
    pub on_accent: Color,
    pub heading: Color,
    pub ring: Color,
    pub edge: Color,
}

impl Palette {
    pub fn new(theme: &Theme) -> Palette {
        let (bg, fg, accent) = (rgb(&theme.background), rgb(&theme.foreground), rgb(&theme.accent));
        let raised = mix(fg, bg, 0.06);
        let lifted = mix(fg, bg, 0.11);
        let selected = mix(accent, bg, 0.16);
        let surfaces = [bg, raised, lifted, selected];
        let fill = readable(accent, &[bg], MARK_MIN);
        let on_accent = contrasting_color(fill);
        // el realce se aleja del texto que lleva encima, así nunca le resta contraste
        let away = if on_accent == (0, 0, 0) { (255, 255, 255) } else { (0, 0, 0) };
        Palette {
            bg,
            raised,
            lifted,
            selected,
            behind: [mix(fg, bg, 0.16), mix(fg, bg, 0.10)],
            text: readable(fg, &surfaces, TEXT_MIN),
            dim: readable(mix(fg, bg, 0.72), &surfaces, TEXT_MIN),
            disabled: mix(fg, bg, 0.45),
            accent: fill,
            accent_lifted: mix(away, fill, 0.14),
            on_accent,
            heading: readable(accent, &[bg], TEXT_MIN),
            ring: readable(accent, &[bg, selected], MARK_MIN),
            edge: readable(mix(fg, bg, 0.35), &[bg], MARK_MIN),
        }
    }
}

pub struct Canvas<'a> {
    pub buf: &'a mut [u32],
    pub size: (i32, i32),
    pub scale: f32,
    pub family: &'a str,
}

impl Canvas<'_> {
    pub fn px(&self, dip: i32) -> i32 {
        px(dip, self.scale)
    }

    pub fn fill(&mut self, r: R, radius: i32, color: Color) {
        self.tint(r, radius, color, 1.0);
    }

    pub fn tint(&mut self, r: R, radius: i32, color: Color, alpha: f32) {
        if alpha > 0.0 {
            fill_round_a(self.buf, self.size.0, self.size.1, r, radius, color, alpha);
        }
    }

    // Contorno redondeado de `width` px por dentro de `r`.
    pub fn ring(&mut self, r: R, radius: i32, width: f32, color: Color) {
        let radius = (crate::tune::corner(radius, r.w.min(r.h)) as f32).min(r.w.min(r.h) as f32 / 2.0);
        let (hx, hy) = (r.w as f32 / 2.0, r.h as f32 / 2.0);
        let (stride, rows) = self.size;
        let (left, right) = (r.x.max(0), (r.x + r.w).min(stride));
        // fuera de las esquinas solo los costados tienen contorno
        let side = radius.max(width).ceil() as i32 + 1;
        for y in r.y.max(0)..(r.y + r.h).min(rows) {
            let straight = y - r.y >= side && r.y + r.h - 1 - y >= side;
            let (skip, resume) = if straight { ((r.x + side).min(right), (r.x + r.w - side).max(r.x + side)) } else { (right, right) };
            for x in (left..skip).chain(resume.max(left)..right) {
                let qx = ((x - r.x) as f32 + 0.5 - hx).abs() - (hx - radius);
                let qy = ((y - r.y) as f32 + 0.5 - hy).abs() - (hy - radius);
                let distance = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - radius;
                let cover = (0.5 - distance).clamp(0.0, 1.0) * (distance + width + 0.5).clamp(0.0, 1.0);
                if cover > 0.0 {
                    blend(&mut self.buf[(y * stride + x) as usize], premul(color, cover));
                }
            }
        }
    }

    fn line(&mut self, r: R, text: &str, color: Color, size: i32, weight: i32, align: DRAW_TEXT_FORMAT) {
        let format = align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS;
        unsafe { raster(self.buf, self.size.0, self.size.1, r, text, self.family, self.scale, color, size, weight, format) }
    }

    pub fn title(&mut self, r: R, text: &str, color: Color, size: i32) {
        self.line(r, text, color, size, BOLD, DT_LEFT);
    }

    pub fn left(&mut self, r: R, text: &str, color: Color, size: i32) {
        self.line(r, text, color, size, REGULAR, DT_LEFT);
    }

    pub fn right(&mut self, r: R, text: &str, color: Color, size: i32) {
        self.line(r, text, color, size, REGULAR, DT_RIGHT);
    }

    pub fn centered(&mut self, r: R, text: &str, color: Color, size: i32) {
        self.line(r, text, color, size, REGULAR, DT_CENTER);
    }

    pub fn glyph(&mut self, r: R, glyph: &str, color: Color, size: i32) {
        unsafe { draw_label(self.buf, self.size.0, self.size.1, r, glyph, ICONS_FONT, self.scale, color, size) }
    }

    pub fn paragraph(&mut self, r: R, text: &str, color: Color, size: i32) {
        unsafe { draw_paragraph(self.buf, self.size.0, self.size.1, r, text, self.family, self.scale, color, size) }
    }

    // `pixels` es BGRA premultiplicado de `at.w`×`at.h`; las esquinas se recortan a `radius`.
    pub fn image(&mut self, at: R, radius: i32, pixels: &[u32]) {
        if pixels.len() != (at.w.max(0) * at.h.max(0)) as usize {
            return;
        }
        self.paste(at, rounded(at.w, at.h, radius, pixels));
    }

    // Compone una capa de `at.w` de ancho sobre el lienzo, recortando lo que quede afuera.
    pub fn paste(&mut self, at: R, layer: impl IntoIterator<Item = u32>) {
        if at.w <= 0 {
            return;
        }
        for (n, pixel) in layer.into_iter().enumerate() {
            let (x, y) = (at.x + n as i32 % at.w, at.y + n as i32 / at.w);
            if pixel != 0 && x >= 0 && y >= 0 && x < self.size.0 && y < self.size.1 {
                blend(&mut self.buf[(y * self.size.0 + x) as usize], pixel);
            }
        }
    }
}

pub fn rounded(w: i32, h: i32, radius: i32, pixels: &[u32]) -> Vec<u32> {
    let mut mask = vec![0u32; pixels.len()];
    fill_round_a(&mut mask, w, h, R { x: 0, y: 0, w, h }, radius, (0, 0, 0), 1.0);
    let cut = |(pixel, cover): (&u32, &u32)| {
        let channel = |shift: u32| ((pixel >> shift) & 255) * (cover >> 24) / 255;
        channel(24) << 24 | channel(16) << 16 | channel(8) << 8 | channel(0)
    };
    pixels.iter().zip(&mask).map(cut).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::contrast;

    #[test]
    fn the_ring_paints_all_four_sides_and_leaves_the_middle() {
        let mut buf = vec![0u32; 40 * 30];
        let mut canvas = Canvas { buf: &mut buf, size: (40, 30), scale: 1.0, family: "" };
        canvas.ring(R { x: 0, y: 0, w: 40, h: 30 }, 8, 1.0, (255, 255, 255));
        for (x, y) in [(20, 0), (20, 29), (0, 15), (39, 15)] {
            assert!(buf[y * 40 + x] >> 24 > 200, "({x},{y})");
        }
        assert_eq!((buf[15 * 40 + 20], buf[15 * 40 + 2], buf[0]), (0, 0, 0));
    }

    #[test]
    fn every_shipped_theme_stays_readable() {
        let themes = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../themes");
        let mut checked = 0;
        for entry in std::fs::read_dir(&themes).unwrap().flatten() {
            let Ok(file) = std::fs::read_to_string(entry.path().join("theme.toml")) else { continue };
            let color = |key: &str| file.lines().find_map(|l| l.strip_prefix(key)?.trim_start().strip_prefix('=')?.split('"').nth(1)).map(str::to_string);
            let (Some(background), Some(foreground), Some(accent)) = (color("background"), color("foreground"), color("accent")) else { continue };
            let name = entry.file_name().to_string_lossy().into_owned();
            let p = Palette::new(&Theme { background, foreground, accent, ..Theme::default() });
            for ground in [p.bg, p.raised, p.lifted, p.selected] {
                assert!(contrast(p.text, ground) >= TEXT_MIN && contrast(p.dim, ground) >= TEXT_MIN, "{name}: texto sobre {ground:?}");
            }
            assert!(contrast(p.on_accent, p.accent) >= TEXT_MIN && contrast(p.on_accent, p.accent_lifted) >= TEXT_MIN, "{name}: sobre el acento");
            assert!(contrast(p.heading, p.bg) >= TEXT_MIN, "{name}: encabezado");
            for mark in [p.ring, p.edge, p.accent] {
                assert!(contrast(mark, p.bg) >= MARK_MIN, "{name}: marca {mark:?}");
            }
            assert!(contrast(p.ring, p.selected) >= MARK_MIN, "{name}: contorno de la fila elegida");
            checked += 1;
        }
        assert!(checked >= 20, "{checked}");
    }
}
