// Texto con DirectWrite: Direct2D lo dibuja sobre una copia del fondo real de la celda.
use crate::layout::R;
use std::cell::RefCell;
use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;

pub const REGULAR: i32 = 400;
// Bold queda más liviano que el de GDI sobre fondo oscuro: el énfasis usa ExtraBold
pub const BOLD: i32 = 800;
// por debajo de este tamaño los trazos se ajustan al píxel; por encima se respetan las formas de la fuente
const SNAP_BELOW_PX: i32 = 14;

struct Engine {
    write: IDWriteFactory,
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    snapped: IDWriteRenderingParams,
    smooth: IDWriteRenderingParams,
    plain: IDWriteTypography,
    scratch: Option<Scratch>,
}

impl Engine {
    unsafe fn new() -> Result<Engine> {
        let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let draw: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        // las ventanas son layered: el alfa por píxel obliga a suavizado en grises
        let target = draw.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        })?;
        target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let brush = target.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?;
        let monitor = write.CreateRenderingParams()?;
        let params = |mode| write.CreateCustomRenderingParams(monitor.GetGamma(), monitor.GetEnhancedContrast(), 0.0, monitor.GetPixelGeometry(), mode);
        let (snapped, smooth) = (params(DWRITE_RENDERING_MODE_GDI_NATURAL)?, params(DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC)?);
        // los avisos son texto ajeno: las ligaduras de las fuentes mono cambiarían cómo se lee
        let plain = write.CreateTypography()?;
        for tag in [DWRITE_FONT_FEATURE_TAG_STANDARD_LIGATURES, DWRITE_FONT_FEATURE_TAG_CONTEXTUAL_ALTERNATES] {
            plain.AddFontFeature(DWRITE_FONT_FEATURE { nameTag: tag, parameter: 0 })?;
        }
        Ok(Engine { write, target, brush, snapped, smooth, plain, scratch: None })
    }

    unsafe fn layout(&self, text: &str, family: &str, font_px: i32, weight: i32, size: (i32, i32), format: DRAW_TEXT_FORMAT) -> Result<IDWriteTextLayout> {
        let has = |flag: DRAW_TEXT_FORMAT| format.0 & flag.0 != 0;
        let family: Vec<u16> = family.encode_utf16().chain(std::iter::once(0)).collect();
        let text: Vec<u16> = text.encode_utf16().map(|c| if has(DT_SINGLELINE) && (c == 10 || c == 13) { 32 } else { c }).collect();
        let style = self.write.CreateTextFormat(PCWSTR(family.as_ptr()), None, DWRITE_FONT_WEIGHT(weight), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, font_px as f32, w!("en-us"))?;
        style.SetWordWrapping(if has(DT_WORDBREAK) { DWRITE_WORD_WRAPPING_EMERGENCY_BREAK } else { DWRITE_WORD_WRAPPING_NO_WRAP })?;
        style.SetTextAlignment(if has(DT_CENTER) { DWRITE_TEXT_ALIGNMENT_CENTER } else if has(DT_RIGHT) { DWRITE_TEXT_ALIGNMENT_TRAILING } else { DWRITE_TEXT_ALIGNMENT_LEADING })?;
        style.SetParagraphAlignment(if has(DT_VCENTER) { DWRITE_PARAGRAPH_ALIGNMENT_CENTER } else if has(DT_BOTTOM) { DWRITE_PARAGRAPH_ALIGNMENT_FAR } else { DWRITE_PARAGRAPH_ALIGNMENT_NEAR })?;
        if has(DT_END_ELLIPSIS) {
            let sign = self.write.CreateEllipsisTrimmingSign(&style)?;
            style.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, &sign)?;
        }
        let (width, height) = (size.0 as f32, size.1 as f32);
        let layout = if font_px < SNAP_BELOW_PX {
            self.write.CreateGdiCompatibleTextLayout(&text, &style, width, height, 1.0, None, true)?
        } else {
            self.write.CreateTextLayout(&text, &style, width, height)?
        };
        layout.SetTypography(&self.plain, DWRITE_TEXT_RANGE { startPosition: 0, length: text.len() as u32 })?;
        Ok(layout)
    }

    unsafe fn draw(&mut self, buf: &mut [u32], (stride, rows): (i32, i32), cell: R, layout: &IDWriteTextLayout, color: (u8, u8, u8), font_px: i32) -> Result<()> {
        let held = self.scratch.as_ref().map_or((0, 0), |s| s.size);
        if cell.w > held.0 || cell.h > held.1 {
            self.scratch = Scratch::new((cell.w.max(held.0), cell.h.max(held.1)));
        }
        let Some(s) = self.scratch.as_ref() else { return Ok(()) };
        let wide_row = s.size.0 as usize;
        let pixels = std::slice::from_raw_parts_mut(s.bits, wide_row * cell.h as usize);
        let (left, right) = (cell.x.max(0), (cell.x + cell.w).min(stride));
        let (top, bottom) = (cell.y.max(0), (cell.y + cell.h).min(rows));
        if right <= left || bottom <= top {
            return Ok(());
        }
        let run = (right - left) as usize;
        let at = |y: i32| ((y - cell.y) as usize * wide_row + (left - cell.x) as usize, (y * stride + left) as usize);
        pixels.fill(0);
        for y in top..bottom {
            let (from, to) = at(y);
            pixels[from..from + run].copy_from_slice(&buf[to..to + run]);
        }
        let channel = |c: u8| f32::from(c) / 255.0;
        self.brush.SetColor(&D2D1_COLOR_F { r: channel(color.0), g: channel(color.1), b: channel(color.2), a: 1.0 });
        self.target.BindDC(s.dc, &RECT { left: 0, top: 0, right: cell.w, bottom: cell.h })?;
        self.target.SetTextRenderingParams(if font_px < SNAP_BELOW_PX { &self.snapped } else { &self.smooth });
        self.target.BeginDraw();
        let options = D2D1_DRAW_TEXT_OPTIONS(D2D1_DRAW_TEXT_OPTIONS_CLIP.0 | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT.0);
        self.target.DrawTextLayout(D2D_POINT_2F::default(), layout, &self.brush, options);
        self.target.EndDraw(None, None)?;
        for y in top..bottom {
            let (from, to) = at(y);
            buf[to..to + run].copy_from_slice(&pixels[from..from + run]);
        }
        Ok(())
    }
}

// Bitmap de cada hilo sobre el que dibuja Direct2D: crece hasta el texto más grande y se reutiliza.
struct Scratch {
    dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u32,
    size: (i32, i32),
}

impl Scratch {
    unsafe fn new(size: (i32, i32)) -> Option<Scratch> {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(screen);
        ReleaseDC(None, screen);
        // sin DC no se guarda nada: el próximo texto vuelve a intentar
        if dc.is_invalid() {
            return None;
        }
        let bmi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: size.0, biHeight: -size.1, biPlanes: 1, biBitCount: 32, biCompression: 0, ..Default::default() }, ..Default::default() };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return None;
        };
        SelectObject(dc, bitmap);
        Some(Scratch { dc, bitmap, bits: bits as *mut u32, size })
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap);
        }
    }
}

fn with_engine<T>(f: impl FnOnce(&mut Engine) -> Result<T>) -> Option<T> {
    thread_local! { static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) }; }
    ENGINE.with(|engine| {
        let mut engine = engine.borrow_mut();
        if engine.is_none() {
            *engine = unsafe { Engine::new() }.ok();
        }
        f(engine.as_mut()?).ok()
    })
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn draw(buf: &mut [u32], size: (i32, i32), cell: R, text: &str, family: &str, font_px: i32, weight: i32, color: (u8, u8, u8), format: DRAW_TEXT_FORMAT) {
    if text.is_empty() || cell.w <= 0 || cell.h <= 0 {
        return;
    }
    with_engine(|e| {
        let layout = e.layout(text, family, font_px, weight, (cell.w, cell.h), format)?;
        e.draw(buf, size, cell, &layout, color, font_px)
    });
}

/// Ancho y alto en px que ocupa el texto; sin `DT_WORDBREAK` el ancho disponible no lo corta.
pub unsafe fn measure(text: &str, family: &str, font_px: i32, weight: i32, width: i32, format: DRAW_TEXT_FORMAT) -> (i32, i32) {
    if text.is_empty() {
        return (0, 0);
    }
    with_engine(|e| {
        let layout = e.layout(text, family, font_px, weight, (width, i32::from(u16::MAX)), format)?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        layout.GetMetrics(&mut metrics)?;
        Ok((metrics.widthIncludingTrailingWhitespace.ceil() as i32, metrics.height.ceil() as i32))
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAMILY: &str = "Segoe UI";

    #[test]
    fn it_draws_over_the_background_and_stays_inside_the_cell() {
        let ground = 0xFF20_2020u32;
        let mut buf = vec![ground; 120 * 40];
        unsafe { draw(&mut buf, (120, 40), R { x: 10, y: 5, w: 100, h: 30 }, "Hola", FAMILY, 16, 400, (255, 255, 255), DT_LEFT | DT_SINGLELINE) };
        assert!(buf.iter().any(|p| *p != ground));
        assert!(buf.iter().all(|p| p >> 24 == 255));
        let outside = |(i, _): &(usize, &u32)| !((10..110).contains(&(i % 120)) && (5..35).contains(&(i / 120)));
        assert!(buf.iter().enumerate().filter(outside).all(|(_, p)| *p == ground));
    }

    #[test]
    fn a_cell_hanging_off_the_canvas_is_clipped() {
        let mut buf = vec![0u32; 30 * 20];
        unsafe { draw(&mut buf, (30, 20), R { x: -10, y: -4, w: 100, h: 40 }, "Hola mundo", FAMILY, 16, 400, (255, 255, 255), DT_LEFT | DT_SINGLELINE) };
        assert!(buf.iter().any(|p| *p != 0));
    }

    #[test]
    fn measuring_wraps_only_when_asked() {
        let text = "una frase larga que no entra en una sola línea";
        let (one, wrapped) = unsafe { (measure(text, FAMILY, 14, 400, 80, DT_SINGLELINE), measure(text, FAMILY, 14, 400, 80, DT_WORDBREAK)) };
        assert!(one.0 > 80, "{one:?}");
        // el ancho incluye el espacio que cuelga al final de cada línea cortada
        let space = unsafe { measure("a a", FAMILY, 14, 400, 80, DT_SINGLELINE).0 - measure("aa", FAMILY, 14, 400, 80, DT_SINGLELINE).0 };
        assert!(wrapped.0 <= 80 + space && wrapped.1 >= one.1 * 3, "{wrapped:?}");
    }
}
