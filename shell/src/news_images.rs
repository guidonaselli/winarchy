// Miniaturas de las noticias: se bajan junto con los titulares (nunca al mirar) y se guardan ya achicadas.
use crate::news_fetch::bytes;
use crate::news_model::IMAGE_WIDTH;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use windows::core::HSTRING;
use windows::Win32::Foundation::GENERIC_WRITE;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};

pub const PER_FETCH: usize = 60;
pub const HEIGHT: u32 = IMAGE_WIDTH * 9 / 16;
const KEPT: usize = 200;
const BYTES: u64 = 2_000_000;
const WORKERS: usize = 4;

static BUSY: AtomicBool = AtomicBool::new(false);
// lo que no se pudo bajar no se vuelve a pedir hasta reabrir el panel o actualizar
static FAILED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

fn folder(state: &Path) -> PathBuf {
    state.join("news-images")
}

pub fn path(state: &Path, url: &str) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut hash);
    folder(state).join(format!("{:016x}.jpg", hash.finish()))
}

// Solo JPEG y PNG llegan a un decodificador.
fn picture(body: &[u8]) -> bool {
    body.starts_with(&[0xff, 0xd8, 0xff]) || body.starts_with(b"\x89PNG")
}

unsafe fn write_jpeg(to: &Path, pixels: &[u32], w: u32, h: u32) -> windows::core::Result<()> {
    let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
    let stream = factory.CreateStream()?;
    stream.InitializeFromFilename(&HSTRING::from(to.as_os_str()), GENERIC_WRITE.0)?;
    let encoder = factory.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
    encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
    let (mut frame, mut options) = (None, None);
    encoder.CreateNewFrame(&mut frame, &mut options)?;
    let frame = frame.ok_or_else(windows::core::Error::empty)?;
    frame.Initialize(options.as_ref())?;
    frame.SetSize(w, h)?;
    let mut format = GUID_WICPixelFormat24bppBGR;
    frame.SetPixelFormat(&mut format)?;
    let bgr: Vec<u8> = pixels.iter().flat_map(|p| [*p as u8, (p >> 8) as u8, (p >> 16) as u8]).collect();
    frame.WritePixels(h, w * 3, &bgr)?;
    frame.Commit()?;
    encoder.Commit()?;
    Ok(())
}

fn save(state: &Path, url: &str, protocol: &str) -> bool {
    let Some(body) = bytes(url, protocol, BYTES).filter(|b| picture(b)) else { return false };
    let target = path(state, url);
    let (raw, draft) = (target.with_extension("raw"), target.with_extension("tmp"));
    let done = std::fs::write(&raw, body).is_ok()
        && unsafe { raw.to_str().and_then(|r| crate::center_images::load_file(r, IMAGE_WIDTH as i32, HEIGHT as i32)) }
            .is_some_and(|pixels| unsafe { write_jpeg(&draft, &pixels, IMAGE_WIDTH, HEIGHT) }.is_ok())
        && std::fs::rename(&draft, &target).is_ok();
    let _ = std::fs::remove_file(raw);
    let _ = std::fs::remove_file(draft);
    done
}

// Quedan las `kept` más nuevas.
fn prune(folder: &Path, kept: usize) {
    let mut files: Vec<_> = std::fs::read_dir(folder).into_iter().flatten().flatten().filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path()))).collect();
    files.sort_by_key(|(when, _)| std::cmp::Reverse(*when));
    for (_, old) in files.into_iter().skip(kept) {
        let _ = std::fs::remove_file(old);
    }
}

// Sin red al abrir no puede esconder las fotos hasta reiniciar.
pub fn forget_failures() {
    FAILED.lock().unwrap().clear();
}

pub fn failed(url: &str) -> bool {
    FAILED.lock().unwrap().contains(url)
}

// Baja en segundo plano lo que todavía no está; `changed` avisa por cada foto guardada.
pub fn fetch(state: &Path, urls: Vec<String>, protocol: &'static str, changed: fn()) {
    let missing: Vec<String> = {
        let failed = FAILED.lock().unwrap();
        let mut seen = HashSet::new();
        // el tope va después de descartar lo que ya está: cada tanda avanza sobre la anterior
        urls.into_iter().filter(|u| !failed.contains(u) && !path(state, u).exists() && seen.insert(u.clone())).take(PER_FETCH).collect()
    };
    if missing.is_empty() || BUSY.swap(true, Ordering::Relaxed) {
        return;
    }
    let state = state.to_path_buf();
    let work = move || {
        let _ = std::fs::create_dir_all(folder(&state));
        let next = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..WORKERS.min(missing.len()) {
                scope.spawn(|| unsafe {
                    let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
                    while let Some(url) = missing.get(next.fetch_add(1, Ordering::Relaxed)) {
                        if save(&state, url, protocol) {
                            changed();
                        } else {
                            FAILED.lock().unwrap().insert(url.clone());
                        }
                    }
                    if com {
                        CoUninitialize();
                    }
                });
            }
        });
        prune(&folder(&state), KEPT);
        BUSY.store(false, Ordering::Relaxed);
        // el filtro pudo cambiar mientras bajaba lo anterior
        changed();
    };
    if std::thread::Builder::new().spawn(work).is_err() {
        BUSY.store(false, Ordering::Relaxed);
    }
}

#[cfg(test)]
#[path = "news_images_tests.rs"]
mod tests;
