// Texto con DirectWrite: Direct2D lo dibuja sobre transparente, se guarda y se compone sobre el fondo.
use crate::layout::R;
use std::cell::RefCell;
use std::collections::HashMap;
use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{BOOL, D2DERR_RECREATE_TARGET, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;

pub const REGULAR: i32 = 400;
pub const BOLD: i32 = 700;
// en tamaños chicos Bold queda más liviano que el de GDI sobre fondo oscuro: ahí el énfasis usa ExtraBold
const SMALL_BOLD: i32 = 800;
const SMALL_BOLD_BELOW_PX: i32 = 24;
// por debajo de este tamaño los trazos se ajustan al píxel; por encima se respetan las formas de la fuente
const SNAP_BELOW_PX: i32 = 14;
// shortcut: al llenarse se vacía entera; pasar a LRU si un panel abierto no entra
const CACHE_BYTES: usize = 8 << 20;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    text: String,
    family: String,
    font_px: i32,
    weight: i32,
    color: (u8, u8, u8),
    format: u32,
    size: (i32, i32),
}

struct Engine {
    write: IDWriteFactory,
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    snapped: IDWriteRenderingParams,
    smooth: IDWriteRenderingParams,
    plain: IDWriteTypography,
    scratch: Option<Scratch>,
    drawn: HashMap<Key, Vec<u32>>,
    held: usize,
    faces: HashMap<String, (String, Option<i32>)>,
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
        Ok(Engine { write, target, brush, snapped, smooth, plain, scratch: None, drawn: HashMap::new(), held: 0, faces: HashMap::new() })
    }

    // Los themes pueden nombrar una cara como en GDI ("Segoe UI Semibold"); DirectWrite pide familia y peso.
    unsafe fn face(&self, name: &str) -> Result<(String, Option<i32>)> {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let mut fonts = None;
        self.write.GetSystemFontCollection(&mut fonts, false)?;
        let (mut index, mut exists) = (0, BOOL::default());
        if let Some(fonts) = fonts {
            fonts.FindFamilyName(PCWSTR(wide.as_ptr()), &mut index, &mut exists)?;
        }
        let mut logfont = LOGFONTW::default();
        if exists.as_bool() || wide.len() > logfont.lfFaceName.len() {
            return Ok((name.into(), None));
        }
        logfont.lfFaceName[..wide.len()].copy_from_slice(&wide);
        let Ok(font) = self.write.GetGdiInterop()?.CreateFontFromLOGFONT(&logfont) else { return Ok((name.into(), None)) };
        let names = font.GetFontFamily()?.GetFamilyNames()?;
        let mut family = vec![0u16; names.GetStringLength(0)? as usize + 1];
        names.GetString(0, &mut family)?;
        Ok((String::from_utf16_lossy(&family[..family.len() - 1]), Some(font.GetWeight().0)))
    }

    unsafe fn layout(&mut self, text: &str, family: &str, font_px: i32, weight: i32, size: (i32, i32), format: DRAW_TEXT_FORMAT) -> Result<IDWriteTextLayout> {
        let has = |flag: DRAW_TEXT_FORMAT| format.0 & flag.0 != 0;
        if !self.faces.contains_key(family) {
            let face = self.face(family)?;
            self.faces.insert(family.into(), face);
        }
        let (family, own) = &self.faces[family];
        let weight = match weight {
            BOLD if font_px < SMALL_BOLD_BELOW_PX => SMALL_BOLD,
            BOLD => BOLD,
            _ => own.unwrap_or(weight),
        };
        let family: Vec<u16> = family.encode_utf16().chain(std::iter::once(0)).collect();
        let breaks = |c: u16| matches!(c, 10..=13 | 0x85 | 0x2028 | 0x2029);
        let text: Vec<u16> = text.encode_utf16().map(|c| if has(DT_SINGLELINE) && breaks(c) { 32 } else { c }).collect();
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

    // El alfa premultiplicado no depende del fondo (suavizado en grises): por eso el resultado se puede reusar.
    unsafe fn raster(&mut self, key: &Key) -> Result<Vec<u32>> {
        let (w, h) = key.size;
        let layout = self.layout(&key.text, &key.family, key.font_px, key.weight, key.size, DRAW_TEXT_FORMAT(key.format))?;
        let held = self.scratch.as_ref().map_or((0, 0), |s| s.size);
        if w > held.0 || h > held.1 {
            self.scratch = Scratch::new((w.max(held.0), h.max(held.1)));
        }
        let s = self.scratch.as_ref().ok_or_else(windows::core::Error::from_win32)?;
        let wide_row = s.size.0 as usize;
        let pixels = std::slice::from_raw_parts_mut(s.bits, wide_row * h as usize);
        pixels.fill(0);
        let channel = |c: u8| f32::from(c) / 255.0;
        self.brush.SetColor(&D2D1_COLOR_F { r: channel(key.color.0), g: channel(key.color.1), b: channel(key.color.2), a: 1.0 });
        self.target.BindDC(s.dc, &RECT { left: 0, top: 0, right: w, bottom: h })?;
        self.target.SetTextRenderingParams(if key.font_px < SNAP_BELOW_PX { &self.snapped } else { &self.smooth });
        self.target.BeginDraw();
        let options = D2D1_DRAW_TEXT_OPTIONS(D2D1_DRAW_TEXT_OPTIONS_CLIP.0 | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT.0);
        self.target.DrawTextLayout(D2D_POINT_2F::default(), &layout, &self.brush, options);
        self.target.EndDraw(None, None)?;
        let _ = GdiFlush();
        Ok(pixels.chunks(wide_row).flat_map(|row| &row[..w as usize]).copied().collect())
    }

    unsafe fn draw(&mut self, buf: &mut [u32], (stride, rows): (i32, i32), cell: R, key: Key) -> Result<()> {
        let (left, right) = (cell.x.max(0), (cell.x + cell.w).min(stride));
        let (top, bottom) = (cell.y.max(0), (cell.y + cell.h).min(rows));
        if right <= left || bottom <= top {
            return Ok(());
        }
        if !self.drawn.contains_key(&key) {
            let pixels = self.raster(&key)?;
            if self.held + pixels.len() * 4 > CACHE_BYTES {
                self.drawn.clear();
                self.held = 0;
            }
            self.held += pixels.len() * 4;
            self.drawn.insert(key.clone(), pixels);
        }
        let pixels = &self.drawn[&key];
        let run = (right - left) as usize;
        for y in top..bottom {
            let from = ((y - cell.y) * cell.w + left - cell.x) as usize;
            let to = (y * stride + left) as usize;
            for (dst, src) in buf[to..to + run].iter_mut().zip(&pixels[from..from + run]) {
                if *src != 0 {
                    crate::dock::blend(dst, *src);
                }
            }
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

thread_local! { static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) }; }

// Direct2D released by the TLS destructor during ExitProcess crashes on software rendering (WARP).
pub fn release() {
    ENGINE.with(|engine| engine.borrow_mut().take());
}

fn with_engine<T>(f: impl FnOnce(&mut Engine) -> Result<T>) -> Option<T> {
    ENGINE.with(|engine| {
        let mut engine = engine.borrow_mut();
        if engine.is_none() {
            *engine = unsafe { Engine::new() }.map_err(|error| report(&error)).ok();
        }
        f(engine.as_mut()?)
            .map_err(|error| {
                report(&error);
                if error.code() == D2DERR_RECREATE_TARGET {
                    *engine = None;
                }
            })
            .ok()
    })
}

fn report(error: &windows::core::Error) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if let Some(host) = crate::HOST.get() {
            crate::boot_log(&host.root, &format!("text: {error}"));
        }
    });
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn draw(buf: &mut [u32], size: (i32, i32), cell: R, text: &str, family: &str, font_px: i32, weight: i32, color: (u8, u8, u8), format: DRAW_TEXT_FORMAT) {
    if text.is_empty() || cell.w <= 0 || cell.h <= 0 {
        return;
    }
    let key = Key { text: text.into(), family: family.into(), font_px, weight, color, format: format.0, size: (cell.w, cell.h) };
    with_engine(|e| e.draw(buf, size, cell, key));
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
    fn a_cached_text_looks_like_a_fresh_one_on_another_background() {
        let cell = R { x: 0, y: 0, w: 120, h: 30 };
        let paint = move |ground: u32| {
            let mut buf = vec![ground; 120 * 30];
            unsafe { draw(&mut buf, (120, 30), cell, "Hola ✅", FAMILY, 16, 400, (230, 200, 160), DT_LEFT | DT_SINGLELINE) };
            buf
        };
        let fresh = std::thread::spawn(move || paint(0xFFE0_E0E0)).join().unwrap();
        paint(0xFF20_2020);
        assert_eq!(paint(0xFFE0_E0E0), fresh);
    }

    #[test]
    fn a_gdi_face_name_keeps_its_weight() {
        let width = |family, weight| unsafe { measure("Notification settings", family, 20, weight, 0, DT_SINGLELINE) };
        assert_eq!(width("Segoe UI Semibold", REGULAR), width(FAMILY, 600));
        assert_ne!(width(FAMILY, REGULAR), width(FAMILY, 600));
    }

    #[test]
    fn single_line_text_ignores_unicode_line_breaks() {
        let height = |text| unsafe { measure(text, FAMILY, 16, REGULAR, 0, DT_SINGLELINE).1 };
        assert_eq!(height("uno\u{2028}dos\u{2029}tres\r\ncuatro"), height("uno"));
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
