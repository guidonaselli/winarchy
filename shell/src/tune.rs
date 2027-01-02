// Ajustes del usuario (`config/shell/user.json`): factores sobre las medidas del código, que un update no toca.
use crate::theme::Theme;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

// Las tres duraciones de la shell: responder al puntero, abrir o reacomodar, y entrar en escena.
pub const HOVER_MS: f32 = 120.0;
pub const OPEN_MS: f32 = 160.0;
pub const ENTRY_MS: f32 = 220.0;

static DENSITY: AtomicU32 = AtomicU32::new(100);
static RADIUS: AtomicU32 = AtomicU32::new(100);
static MOTION: AtomicU32 = AtomicU32::new(100);
static SQUARE: AtomicBool = AtomicBool::new(false);

// fuera de rango (o NaN) cae en el límite: un valor mal escrito no deja la interfaz inusable
fn percent(factor: f32, min: u32, max: u32) -> u32 {
    ((factor * 100.0).round() as u32).clamp(min, max)
}

fn scaled(value: i32, percent: u32) -> i32 {
    (value as f32 * percent as f32 / 100.0).round() as i32
}

// pastillas y círculos no cambian de forma: solo se escala un radio menor que la mitad del lado
fn rounded(radius: i32, side: i32, percent: u32) -> i32 {
    if radius >= side / 2 { radius } else { scaled(radius, percent).min(side / 2) }
}

pub fn apply(theme: &Theme) {
    DENSITY.store(percent(theme.ui_density, 90, 130), Relaxed);
    RADIUS.store(percent(theme.ui_radius, 0, 200), Relaxed);
    MOTION.store(percent(theme.ui_motion, 50, 200), Relaxed);
    SQUARE.store(crate::skin::Style::of(theme).square(), Relaxed);
}

// alto de filas y separación entre bloques, en DIP
pub fn space(dip: i32) -> i32 {
    scaled(dip, DENSITY.load(Relaxed))
}

pub fn corner(radius: i32, side: i32) -> i32 {
    if SQUARE.load(Relaxed) {
        return 0;
    }
    rounded(radius, side, RADIUS.load(Relaxed))
}

// para formas que no son pastilla aunque el radio llegue a la mitad (la isla, regiones de ventana)
pub fn radius(radius: i32) -> i32 {
    if SQUARE.load(Relaxed) {
        return 0;
    }
    scaled(radius, RADIUS.load(Relaxed))
}

pub fn speed() -> f32 {
    MOTION.load(Relaxed) as f32 / 100.0
}

pub fn ms(duration: f32) -> f32 {
    duration / speed()
}

// sin `apply`: los factores son globales y los demás tests miden con los de fábrica
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factors_are_clamped_and_pills_keep_their_shape() {
        assert_eq!((percent(1.0, 90, 130), percent(9.0, 90, 130), percent(-1.0, 90, 130), percent(f32::NAN, 90, 130)), (100, 130, 90, 90));
        assert_eq!(scaled(30, 130), 39);
        assert_eq!((rounded(8, 40, 0), rounded(8, 40, 200), rounded(12, 24, 0), rounded(18, 40, 200)), (0, 16, 12, 20));
        // lados impares: `side / 2` trunca y sigue siendo pastilla o círculo
        assert_eq!((rounded(1, 3, 0), rounded(11, 23, 0)), (1, 11));
    }
}
