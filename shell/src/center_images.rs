// Íconos y fotos del panel, cargados en un hilo aparte: el shell y el disco pueden tardar.
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use windows::core::PCWSTR;
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};

pub const FILE_BYTES: u64 = 8 << 20;
const FILE_PIXELS: u64 = 4096 * 4096;
const DRIVE_REMOTE: u32 = 4;

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Source {
    App(String),
    File(String),
}

pub type Request = (Source, i32, i32);

#[derive(Clone)]
enum Slot {
    Loading,
    Failed,
    Ready(Arc<Vec<u32>>),
}

#[derive(Default)]
struct Cache {
    slots: HashMap<Request, Slot>,
    queue: Vec<Request>,
    loading: bool,
    // a quién avisar: el último que pidió, aunque el hilo haya arrancado por otro
    ready: Option<fn()>,
}

pub struct Images {
    cache: LazyLock<Mutex<Cache>>,
    pending: AtomicBool,
}

impl Images {
    const fn new() -> Images {
        Images { cache: LazyLock::new(Default::default), pending: AtomicBool::new(false) }
    }

    pub fn cached(&self, source: &Source, w: i32, h: i32) -> Option<Arc<Vec<u32>>> {
        match self.cache.lock().unwrap().slots.get(&(source.clone(), w, h))? {
            Slot::Ready(pixels) => Some(pixels.clone()),
            _ => None,
        }
    }

    // El panel ya repintó: el próximo aviso vuelve a hacer falta.
    pub fn seen(&self) {
        self.pending.store(false, Ordering::Release);
    }

    // Al reabrir se vuelve a probar lo que falló: la foto podía estar a medio escribir o el shell sin terminar de arrancar.
    pub fn retry_failed(&self) {
        self.cache.lock().unwrap().slots.retain(|_, slot| !matches!(slot, Slot::Failed));
    }

    // Carga lo que falte y olvida lo que ya no se pide; `ready` avisa una vez por cada repintado pendiente.
    pub fn want(&'static self, wanted: HashSet<Request>, ready: fn()) {
        let mut cache = self.cache.lock().unwrap();
        cache.slots.retain(|request, _| wanted.contains(request));
        cache.queue.retain(|request| wanted.contains(request));
        for request in wanted {
            if !cache.slots.contains_key(&request) {
                cache.slots.insert(request.clone(), Slot::Loading);
                cache.queue.push(request);
            }
        }
        cache.ready = Some(ready);
        // un solo hilo, que termina cuando no queda nada pendiente
        if !cache.queue.is_empty() && !std::mem::replace(&mut cache.loading, true) {
            std::thread::spawn(move || unsafe { self.load_queued() });
        }
    }

    unsafe fn load_queued(&self) {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        loop {
            let request = {
                let mut cache = self.cache.lock().unwrap();
                let next = cache.queue.pop();
                cache.loading = next.is_some();
                next
            };
            let Some(request) = request else { break };
            let (source, w, h) = &request;
            let found = match source {
                Source::File(path) => load_file(path, *w, *h),
                Source::App(app) if app.is_empty() => None,
                Source::App(app) => crate::dock::fetch_icon(&crate::wpn::open_target(app), *w).map(|icon| crate::start::scale_icon(&icon, *w)),
            };
            let loaded = found.is_some();
            let ready = {
                let mut cache = self.cache.lock().unwrap();
                if let Some(slot) = cache.slots.get_mut(&request) {
                    *slot = found.map_or(Slot::Failed, |pixels| Slot::Ready(Arc::new(pixels)));
                }
                cache.ready
            };
            if loaded && !self.pending.swap(true, Ordering::AcqRel) {
                if let Some(ready) = ready {
                    ready();
                }
            }
        }
        CoUninitialize();
    }
}

// Los paneles que no conviven comparten una; las noticias llevan la suya para no descartar la ajena.
static PANELS: Images = Images::new();
pub static NEWS: Images = Images::new();

pub fn cached(source: &Source, w: i32, h: i32) -> Option<Arc<Vec<u32>>> {
    PANELS.cached(source, w, h)
}

pub fn seen() {
    PANELS.seen();
}

pub fn retry_failed() {
    PANELS.retry_failed();
}

pub fn want(wanted: HashSet<Request>, ready: fn()) {
    PANELS.want(wanted, ready);
}

// El decodificador se elige por los primeros bytes: así un archivo ajeno nunca llega a un códec de terceros.
fn decoder_for(head: [u8; 4]) -> Option<windows::core::GUID> {
    match head {
        [0x89, b'P', b'N', b'G'] => Some(CLSID_WICPngDecoder),
        [0xff, 0xd8, 0xff, _] => Some(CLSID_WICJpegDecoder),
        [b'G', b'I', b'F', b'8'] => Some(CLSID_WICGifDecoder),
        [b'B', b'M', ..] => Some(CLSID_WICBmpDecoder),
        _ => None,
    }
}

// Recorte del centro con la proporción pedida, escalado a `w`×`h` en BGRA premultiplicado. La ruta la elige quien
// manda el toast: se limita el disco, el tamaño, los píxeles y el formato, que WIC reconoce por el contenido.
pub unsafe fn load_file(path: &str, w: i32, h: i32) -> Option<Vec<u32>> {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let root: Vec<u16> = wide.iter().copied().take(3).chain(std::iter::once(0)).collect();
    if w <= 0 || h <= 0 || GetDriveTypeW(PCWSTR(root.as_ptr())) == DRIVE_REMOTE {
        return None;
    }
    std::fs::metadata(path).ok().filter(|m| m.is_file() && m.len() <= FILE_BYTES)?;
    let mut head = [0u8; 4];
    std::fs::File::open(path).ok()?.read_exact(&mut head).ok()?;
    let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
    let stream = factory.CreateStream().ok()?;
    stream.InitializeFromFilename(PCWSTR(wide.as_ptr()), GENERIC_READ.0).ok()?;
    decode(&factory, &stream, head, w, h)
}

pub unsafe fn load_bytes(bytes: &[u8], w: i32, h: i32) -> Option<Vec<u32>> {
    let head = *bytes.first_chunk::<4>().filter(|_| w > 0 && h > 0 && bytes.len() as u64 <= FILE_BYTES)?;
    let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
    let stream = factory.CreateStream().ok()?;
    stream.InitializeFromMemory(bytes).ok()?;
    decode(&factory, &stream, head, w, h)
}

unsafe fn decode(factory: &IWICImagingFactory, stream: &IWICStream, head: [u8; 4], w: i32, h: i32) -> Option<Vec<u32>> {
    let codec = decoder_for(head)?;
    let decoder: IWICBitmapDecoder = CoCreateInstance(&codec, None, CLSCTX_INPROC_SERVER).ok()?;
    decoder.Initialize(stream, WICDecodeMetadataCacheOnDemand).ok()?;
    let frame = decoder.GetFrame(0).ok()?;
    let (mut width, mut height) = (0u32, 0u32);
    frame.GetSize(&mut width, &mut height).ok()?;
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > FILE_PIXELS {
        return None;
    }
    let (wide_ratio, tall_ratio) = (u64::from(width) * h as u64, u64::from(height) * w as u64);
    let (crop_w, crop_h) = if wide_ratio > tall_ratio { ((tall_ratio / h as u64) as u32, height) } else { (width, (wide_ratio / w as u64) as u32) };
    let (crop_w, crop_h) = (crop_w.max(1), crop_h.max(1));
    let clipper = factory.CreateBitmapClipper().ok()?;
    clipper.Initialize(&frame, &WICRect { X: ((width - crop_w) / 2) as i32, Y: ((height - crop_h) / 2) as i32, Width: crop_w as i32, Height: crop_h as i32 }).ok()?;
    let scaler = factory.CreateBitmapScaler().ok()?;
    scaler.Initialize(&clipper, w as u32, h as u32, WICBitmapInterpolationModeFant).ok()?;
    let converter = factory.CreateFormatConverter().ok()?;
    converter.Initialize(&scaler, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
    let mut bytes = vec![0u8; (w * h * 4) as usize];
    converter.CopyPixels(std::ptr::null(), w as u32 * 4, &mut bytes).ok()?;
    Some(bytes.as_chunks::<4>().0.iter().map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]])).collect())
}
