use super::*;
use crate::dock::fill_round_a;

fn flat(w: i32, h: i32, color: u32) -> Strip {
    Strip { x: 0, y: 0, w, h, k: 1, px: vec![color; (w * h) as usize] }
}

fn themed(style: &str) -> Theme {
    Theme { style: style.into(), ..Theme::dark().with_readable_muted() }
}

fn skin(style: &str, back: Option<Strip>, clear: bool) -> Skin {
    let theme = themed(style);
    let tint = match &back {
        Some(_) if clear => CLEAR_TINT,
        Some(b) => frost_alpha(&theme, b),
        None => 1.0,
    };
    Skin { style: Style::of(&theme), at: R { x: 0, y: 0, w: 200, h: 48 }, back: back.map(Rc::new), tint, clear, accent: (255, 0, 0), bg: (26, 27, 38) }
}

fn pill(skin: &Skin, radius: i32) -> Vec<u32> {
    let mut buf = vec![0u32; 200 * 48];
    fill_round_a(&mut buf, 200, 48, R { x: 0, y: 0, w: 200, h: 48 }, radius, skin.bg, skin.alpha(1.0));
    skin.finish(&mut buf, 200, (200, 48), radius, 1.0);
    buf
}

#[test]
fn liquid_glass_is_opaque_inside_and_clear_at_the_corners() {
    let s = skin("liquid-glass", Some(flat(200, 48, 0x80_40_40)), true);
    let buf = pill(&s, 20);
    assert_eq!(buf[24 * 200 + 100] >> 24, 255);
    assert_eq!(buf[0], 0);
    let red = |p: u32| p >> 16 & 255;
    assert!(red(buf[200 + 100]) > red(buf[24 * 200 + 100]), "no highlight on the rim");
}

#[test]
fn the_rim_bends_what_is_behind() {
    let mut back = flat(200, 48, 0);
    back.px[..200 * 24].fill(0xFF_FF_FF);
    let buf = pill(&skin("liquid-glass", Some(back), true), 20);
    assert!(buf[45 * 200 + 100] & 255 > 80, "the bottom rim should pull in what is above it");
}

#[test]
fn frost_gets_denser_when_the_backdrop_would_hide_the_text() {
    let theme = themed("glass");
    let calm = frost_alpha(&theme, &flat(8, 8, 0x1a_1b_26));
    let harsh = frost_alpha(&theme, &flat(8, 8, 0xFF_FF_FF));
    assert!(harsh > calm, "{harsh} <= {calm}");
}

#[test]
fn square_styles_draw_their_own_frame() {
    let terminal = pill(&skin("terminal", None, false), 0);
    assert_eq!(terminal[100], 0xFFFF_0000);
    assert_eq!(terminal[24 * 200 + 100], 0xFF1A_1B26);
    let retro = pill(&skin("retro", None, false), 0);
    assert_ne!(retro[200 * 2 + 100], retro[200 * 45 + 100], "the bevel needs a light and a shaded side");
    assert_eq!(retro[200 * 3 + 100], 0xFFFF_0000);
}

#[test]
fn ink_follows_the_backdrop() {
    let cell = R { x: 0, y: 0, w: 4, h: 4 };
    assert_eq!(ink(&[0xFFFF_FFFF; 16], 4, cell), INK_DARK);
    assert_eq!(ink(&[0xFF10_1020; 16], 4, cell), INK_LIGHT);
}

#[test]
fn shrinking_and_blurring_keep_a_flat_color() {
    let soft = blur(shrink(&flat(17, 9, 0x40_80_c0), 4), 3);
    assert_eq!((soft.w, soft.h), (5, 3));
    assert!(soft.at(8, 4).iter().zip([64.0, 128.0, 192.0]).all(|(a, b)| (a - b).abs() < 1.0));
}

#[test]
fn a_cached_backdrop_is_reused_only_while_it_covers_the_whole_surface() {
    let strip = Strip { x: 100, y: 0, w: 50, h: 10, k: 4, px: vec![0; 500] };
    assert!(strip.contains(R { x: 100, y: 0, w: 200, h: 40 }));
    assert!(!strip.contains(R { x: 99, y: 0, w: 200, h: 40 }));
    assert!(!strip.contains(R { x: 100, y: 0, w: 201, h: 40 }));
}

#[test]
fn the_wallpaper_is_painted_without_a_desktop_window() {
    unsafe {
        let area = R { x: 0, y: 0, w: 32, h: 8 };
        let waiting = std::time::Instant::now();
        // se decodifica en otro hilo: los primeros cuadros vuelven vacíos
        while copy(area, |dc| crate::desktop::paint_wallpaper(dc, area)).is_none() {
            assert!(waiting.elapsed().as_secs() < 30);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}
