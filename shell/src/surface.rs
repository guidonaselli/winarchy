// Superficie GDI que cada ventana layered conserva entre cuadros.
use std::cell::RefCell;
use std::collections::HashMap;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::*;

pub struct Surface {
    pub dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    pub size: (i32, i32),
}

impl Surface {
    pub unsafe fn new(size: (i32, i32)) -> Option<Surface> {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(screen);
        ReleaseDC(None, screen);
        if dc.is_invalid() {
            return None;
        }
        let bmi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: size.0, biHeight: -size.1, biPlanes: 1, biBitCount: 32, biCompression: 0, ..Default::default() }, ..Default::default() };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return None;
        };
        let old = SelectObject(dc, bitmap);
        Some(Surface { dc, bitmap, old, bits: bits as *mut u32, size })
    }

    pub fn pixels(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.size.0 * self.size.1) as usize) }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap);
            let _ = DeleteDC(self.dc);
        }
    }
}

thread_local! {
    // None mientras la superficie está prestada; sin entrada, soltada
    static KEPT: RefCell<HashMap<isize, Option<Surface>>> = Default::default();
}

// Préstamo de la superficie de una ventana; vuelve a guardarse al soltarlo.
pub struct Frame {
    key: isize,
    surface: Option<Surface>,
}

impl std::ops::Deref for Frame {
    type Target = Surface;
    fn deref(&self) -> &Surface {
        self.surface.as_ref().expect("a frame holds its surface until dropped")
    }
}

impl std::ops::DerefMut for Frame {
    fn deref_mut(&mut self) -> &mut Surface {
        self.surface.as_mut().expect("a frame holds its surface until dropped")
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        let surface = self.surface.take();
        // soltada durante el préstamo (ventana oculta o destruida): no vuelve a guardarse
        KEPT.with(|kept| {
            if let Some(slot) = kept.borrow_mut().get_mut(&self.key) {
                *slot = surface;
            }
        });
    }
}

unsafe fn lease(hwnd: HWND, size: (i32, i32), fits: impl Fn((i32, i32)) -> bool, wanted: impl Fn((i32, i32)) -> (i32, i32)) -> Option<Frame> {
    let key = hwnd.0 as isize;
    // se saca del mapa: un repintado reentrante crea la suya en vez de escribir sobre esta
    let held = KEPT.with(|kept| kept.borrow_mut().insert(key, None)).flatten();
    let mut surface = match held {
        Some(surface) if fits(surface.size) => surface,
        held => Surface::new(wanted(held.map_or((0, 0), |s| s.size)))?,
    };
    // GDI puede tener dibujo pendiente del cuadro anterior sobre los mismos píxeles
    let _ = GdiFlush();
    let used = (surface.size.0 * size.1) as usize;
    surface.pixels()[..used].fill(0);
    Some(Frame { key, surface: Some(surface) })
}

/// Cuadro limpio del tamaño exacto pedido; para ventanas que no cambian de tamaño al animarse.
pub unsafe fn frame(hwnd: HWND, size: (i32, i32)) -> Option<Frame> {
    lease(hwnd, size, |held| held == size, |_| size)
}

/// Cuadro limpio de al menos el tamaño pedido, que solo crece: quien dibuja usa `size.0` como ancho de fila.
pub unsafe fn growing_frame(hwnd: HWND, size: (i32, i32)) -> Option<Frame> {
    lease(hwnd, size, |held| held.0 >= size.0 && held.1 >= size.1, |held| (size.0.max(held.0), size.1.max(held.1)))
}

/// Lo último dibujado en una ventana, para volver a presentarlo sin recomponer.
pub fn dc(hwnd: HWND) -> Option<HDC> {
    KEPT.with(|kept| kept.borrow().get(&(hwnd.0 as isize))?.as_ref().map(|s| s.dc))
}

/// Suelta la superficie de una ventana que se oculta o se destruye.
pub fn release(hwnd: HWND) {
    crate::skin::release(hwnd);
    KEPT.with(|kept| kept.borrow_mut().remove(&(hwnd.0 as isize)));
}

/// Copia de lo último pintado en una ventana: píxeles y tamaño de su superficie.
#[cfg(test)]
pub fn painted(hwnd: HWND) -> Option<(Vec<u32>, (i32, i32))> {
    KEPT.with(|kept| kept.borrow_mut().get_mut(&(hwnd.0 as isize)).and_then(Option::as_mut).map(|s| (s.pixels().to_vec(), s.size)))
}

#[cfg(test)]
pub fn poke(hwnd: HWND, pixel: u32) {
    KEPT.with(|kept| kept.borrow_mut().get_mut(&(hwnd.0 as isize)).and_then(Option::as_mut).unwrap().pixels()[0] = pixel);
}

/// Compara el cuadro de una ventana con superficie justa y con una más grande que lo pintado.
#[cfg(test)]
pub unsafe fn assert_same_on_a_larger_surface(hwnd: HWND, mut paint: impl FnMut()) {
    release(hwnd);
    paint();
    let (fresh, (w, h)) = painted(hwnd).expect("painted");
    release(hwnd);
    drop(growing_frame(hwnd, (w + 120, h + 40)));
    paint();
    let (grown, size) = painted(hwnd).expect("painted");
    assert_eq!(size, (w + 120, h + 40));
    assert!(fresh.iter().any(|p| *p != fresh[0]), "nothing but one color was painted");
    for y in 0..h as usize {
        let (a, b) = (&fresh[y * w as usize..][..w as usize], &grown[y * size.0 as usize..][..w as usize]);
        assert_eq!(a, b, "row {y} of {w}x{h}");
    }
    release(hwnd);
}

/// Vuelca píxeles a un BMP sobre un fondo liso, para mirar lo pintado.
#[cfg(test)]
pub fn write_bmp(path: &std::path::Path, buf: &[u32], (w, h): (i32, i32), backdrop: u32) {
    let mut file = Vec::with_capacity(54 + buf.len() * 4);
    file.extend_from_slice(b"BM");
    for v in [54 + (w * h * 4), 0, 54, 40, w, -h] {
        file.extend_from_slice(&v.to_le_bytes());
    }
    file.extend_from_slice(&[1, 0, 32, 0]);
    file.extend_from_slice(&[0; 24]);
    for p in buf {
        let mut under = 0xFF00_0000 | backdrop;
        crate::dock::blend(&mut under, *p);
        file.extend_from_slice(&under.to_le_bytes());
    }
    std::fs::write(path, file).unwrap();
}

#[cfg(test)]
#[path = "surface_tests.rs"]
mod tests;
