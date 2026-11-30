// Microbenchmarks del camino caliente de la shell. Corren solo a pedido:
//   cargo test --release --offline bench_ -- --ignored --nocapture --test-threads=1
use crate::dock::{fill_round_a, hit_test, layout_for};
use crate::layout::R;
use std::hint::black_box;
use std::time::Instant;

fn median_ns(iters: u32, mut f: impl FnMut()) -> f64 {
    let mut runs: Vec<f64> = (0..15)
        .map(|_| {
            let t = Instant::now();
            for _ in 0..iters {
                f();
            }
            t.elapsed().as_nanos() as f64 / iters as f64
        })
        .collect();
    runs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    runs[runs.len() / 2]
}

#[test]
#[ignore]
fn bench_layout_for_30_apps_on_4k() {
    let ns = median_ns(20_000, || {
        black_box(layout_for(black_box(30), 2.0, (0, 0, 3840, 2160), true, 6, true));
    });
    println!("BENCH layout_for(30 apps, 4K, scale 2.0): {ns:.0} ns");
}

#[test]
#[ignore]
fn bench_hit_test_30_apps() {
    let l = layout_for(30, 1.0, (0, 0, 1920, 1080), true, 6, true);
    let (x, y) = (l.bar.x + l.cells[20].x + 4, l.bar.y + l.cells[20].y + 4);
    let ns = median_ns(200_000, || {
        black_box(hit_test(black_box(&l), black_box(x), black_box(y)));
    });
    println!("BENCH hit_test(30 apps): {ns:.0} ns");
}

#[test]
#[ignore]
fn bench_fill_round_dock_pill() {
    for (label, scale) in [("100%", 1.0f32), ("200%", 2.0)] {
        let l = layout_for(12, scale, (0, 0, 3840, 2160), true, 6, true);
        let (w, h) = (l.bar.w, l.bar.h);
        let mut buf = vec![0u32; (w * h) as usize];
        let ns = median_ns(500, || {
            fill_round_a(black_box(&mut buf), w, h, R { x: 0, y: 0, w, h }, h / 2, (24, 26, 32), 0.82);
        });
        println!("BENCH fill_round_a(dock pill {w}x{h} @{label}): {:.1} us", ns / 1000.0);
    }
}

// Lo que cuesta por cuadro crear la superficie frente a reutilizarla, en los tamaños reales.
#[test]
#[ignore]
fn bench_surface_per_frame() {
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::Win32::Foundation::*;
    use windows::core::w;
    let sizes = [("island 100%", 260, 34), ("island 200%", 520, 68), ("dock 100%", 800, 64), ("dock 200%", 1600, 128), ("menu 150%", 360, 420), ("start 100%", 640, 720), ("start 200%", 1280, 1440)];
    for (label, w, h) in sizes {
        unsafe {
            let hwnd = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW, w!("STATIC"), w!(""), WS_POPUP, -32000, -32000, w, h, None, None, None, None).unwrap();
            let bmi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let frame = |dc: HDC, bits: *mut std::ffi::c_void| {
                let buf = std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize);
                buf.fill(0);
                fill_round_a(black_box(buf), w, h, R { x: 0, y: 0, w, h }, 12, (24, 26, 32), 0.9);
                let (size, src) = (SIZE { cx: w, cy: h }, POINT::default());
                let bf = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
                let _ = UpdateLayeredWindow(hwnd, None, None, Some(&size), dc, Some(&src), COLORREF(0), Some(&bf), ULW_ALPHA);
            };
            let fresh = median_ns(100, || {
                let screen = GetDC(None);
                let dc = CreateCompatibleDC(screen);
                let mut bits = std::ptr::null_mut();
                let dib = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
                let old = SelectObject(dc, dib);
                frame(dc, bits);
                SelectObject(dc, old);
                let _ = DeleteObject(dib);
                let _ = DeleteDC(dc);
                ReleaseDC(None, screen);
            });
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(screen);
            let mut bits = std::ptr::null_mut();
            let dib = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            let old = SelectObject(dc, dib);
            let kept = median_ns(100, || {
                let _ = GdiFlush();
                frame(dc, bits);
            });
            SelectObject(dc, old);
            let _ = DeleteObject(dib);
            let _ = DeleteDC(dc);
            ReleaseDC(None, screen);
            let notch = median_ns(100, || {
                let mask: Vec<f32> = (0..h * w).map(|i| crate::layout::notch_coverage((i % w) as f32 + 0.5, (i / w) as f32 + 0.5, w as f32, h as f32, 16.0, false)).collect();
                black_box(mask);
            });
            println!("BENCH surface {label} {w}x{h}: fresh {:.0} us, kept {:.0} us, notch mask {:.0} us", fresh / 1000.0, kept / 1000.0, notch / 1000.0);
            let _ = DestroyWindow(hwnd);
        }
    }
    unsafe {
        let family: Vec<u16> = "JetBrainsMono Nerd Font".encode_utf16().chain(std::iter::once(0)).collect();
        let fonts = median_ns(1000, || {
            for size in [13, 11, 14] {
                let font = CreateFontW(-size, 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, CLEARTYPE_QUALITY.0 as u32, 0, windows::core::PCWSTR(family.as_ptr()));
                let _ = DeleteObject(black_box(font));
            }
        });
        println!("BENCH three fonts create+delete: {:.1} us", fonts / 1000.0);
    }
}
