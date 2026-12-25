// Baja las fuentes de noticias con el curl de Windows en hilos propios; la ventana solo lee lo guardado.
use crate::extras::unix_now;
use crate::ics::curl_quoted;
use crate::news_model::{parse, Feed, Source};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const WORKERS: usize = 4;
const BODY_BYTES: u64 = 4_000_000;
const READ_KEPT: usize = 2000;

#[derive(Default)]
pub struct Store {
    pub feeds: HashMap<String, Feed>,
    // direcciones leídas, de la más vieja a la más nueva
    pub read: Vec<String>,
}

pub static STORE: Mutex<Option<Store>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);
static SAVING: Mutex<()> = Mutex::new(());

pub fn busy() -> bool {
    BUSY.load(Ordering::Relaxed)
}

fn cache_path(state: &Path) -> PathBuf {
    state.join("news-cache.json")
}

fn read_path(state: &Path) -> PathBuf {
    state.join("news-read.json")
}

fn save(path: &Path, value: &impl serde::Serialize) {
    let draft = path.with_extension("tmp");
    if let Ok(json) = serde_json::to_vec(value) {
        if let Err(e) = std::fs::write(&draft, json).and_then(|()| std::fs::rename(&draft, path)) {
            crate::dock_menu::log(&format!("news: {} not saved: {e}", path.display()));
        }
    }
}

// La primera vez lee lo guardado; un archivo roto es lo mismo que ninguno.
pub fn with_store<R>(state: &Path, f: impl FnOnce(&mut Store) -> R) -> R {
    fn load<T: serde::de::DeserializeOwned + Default>(path: &Path) -> T {
        std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
    }
    let mut store = STORE.lock().unwrap();
    f(store.get_or_insert_with(|| Store { feeds: load(&cache_path(state)), read: load(&read_path(state)) }))
}

pub fn mark(state: &Path, urls: &[String], read: bool) {
    // de a uno: dos marcas a la vez podrían guardar la lista vieja al final
    let _turn = SAVING.lock().unwrap();
    let list = with_store(state, |s| {
        s.read.retain(|u| !urls.contains(u));
        if read {
            s.read.extend_from_slice(urls);
        }
        let extra = s.read.len().saturating_sub(READ_KEPT);
        s.read.drain(..extra);
        s.read.clone()
    });
    save(&read_path(state), &list);
}

#[derive(PartialEq, Debug)]
pub enum Answer {
    Fresh { body: String, validator: String },
    Same,
    Failed,
}

fn system_curl() -> PathBuf {
    let mut buf = [0u16; 260];
    let n = unsafe { windows::Win32::System::SystemInformation::GetSystemDirectoryW(Some(&mut buf)) } as usize;
    PathBuf::from(String::from_utf16_lossy(&buf[..n.min(buf.len())])).join("curl.exe")
}

fn text_of(body: &[u8]) -> String {
    let head = String::from_utf8_lossy(&body[..body.len().min(200)]).to_ascii_lowercase();
    if head.contains("iso-8859-1") || head.contains("windows-1252") {
        // la web lee ISO-8859-1 como windows-1252, que tiene las comillas y rayas tipográficas
        const HIGH: [char; 32] = ['€', ' ', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', ' ', 'Ž', ' ', ' ', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', ' ', 'ž', 'Ÿ'];
        return body.iter().map(|b| if (0x80..0xA0).contains(b) { HIGH[usize::from(*b) - 0x80] } else { *b as char }).collect();
    }
    String::from_utf8_lossy(body).into_owned()
}

// Un solo validador, la fecha si la hay: con el ETag solo, un sitio de la lista manda siempre todo de nuevo.
fn validator(etag: &str, modified: &str) -> String {
    let clean = |s: &str| s.trim().chars().filter(|c| !c.is_control()).take(300).collect::<String>();
    match (clean(modified), clean(etag)) {
        (date, _) if !date.is_empty() => format!("If-Modified-Since: {date}"),
        (_, tag) if !tag.is_empty() => format!("If-None-Match: {tag}"),
        _ => String::new(),
    }
}

// Lo que devuelve curl, o nada si falla o pasa de `limit`. Dirección y cabecera van por la entrada, no por la línea
// de comandos, que cualquier proceso puede ver.
fn curl(url: &str, condition: &str, protocol: &str, limit: u64, report: &str) -> Option<Vec<u8>> {
    let mut config = format!("url = {}\n", curl_quoted(url));
    if !condition.is_empty() {
        config += &format!("header = {}\n", curl_quoted(condition));
    }
    let mut child = Command::new(system_curl())
        .args(["-q", "-g", "-sL", "--max-redirs", "5", "--compressed", "--connect-timeout", "5", "--max-time", "12", "--proto", protocol, "--proto-redir", protocol])
        .args(["--max-filesize", &limit.to_string(), "-A", "Mozilla/5.0 (compatible; feed reader)", "-w", report, "-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;
    let sent = child.stdin.take().is_some_and(|mut pipe| pipe.write_all(config.as_bytes()).is_ok());
    let mut out = Vec::new();
    let whole = sent && child.stdout.take().is_some_and(|pipe| pipe.take(limit + 1).read_to_end(&mut out).is_ok()) && out.len() as u64 <= limit;
    if !whole {
        let _ = child.kill();
    }
    (child.wait().is_ok_and(|status| status.success()) && whole).then_some(out)
}

// El cuerpo de una respuesta 200.
pub fn bytes(url: &str, protocol: &str, limit: u64) -> Option<Vec<u8>> {
    let mut out = curl(url, "", protocol, limit, "%{http_code}")?;
    let body = out.len().checked_sub(3)?;
    (out.split_off(body) == b"200").then_some(out)
}

pub fn download(url: &str, condition: &str, protocol: &str) -> Answer {
    let Some(out) = curl(url, condition, protocol, BODY_BYTES, "\n%{http_code}\n%header{etag}\n%header{last-modified}") else { return Answer::Failed };
    let mut parts = out.rsplitn(4, |b| *b == b'\n');
    let mut line = || parts.next().map(|p| String::from_utf8_lossy(p).trim().to_string()).unwrap_or_default();
    let (modified, etag, status) = (line(), line(), line());
    match (status.as_str(), parts.next()) {
        ("200", Some(body)) => Answer::Fresh { body: text_of(body), validator: validator(&etag, &modified) },
        ("304", _) => Answer::Same,
        _ => Answer::Failed,
    }
}

// Un fallo conserva las notas que ya había.
pub fn apply(feed: &mut Feed, answer: Answer, now: i64) {
    feed.tried = now;
    let items = match answer {
        Answer::Fresh { body, validator } => parse(&body, &feed.items, now).map(|items| (items, validator)),
        Answer::Same => Some((std::mem::take(&mut feed.items), std::mem::take(&mut feed.validator))),
        Answer::Failed => None,
    };
    match items {
        Some((items, validator)) => (feed.items, feed.validator, feed.updated, feed.failures) = (items, validator, now, 0),
        None => feed.failures = (feed.failures + 1).min(30),
    }
}

// Pide lo que ya venció de ese alcance, de a cuatro; `changed` avisa desde otro hilo cada vez que llega algo y al terminar.
pub fn refresh(state: &Path, sources: &[Source], scope: &str, forced: bool, protocol: &'static str, changed: fn()) {
    let now = unix_now();
    let due: Vec<Source> = with_store(state, |s| sources.iter().filter(|src| src.scope == scope && s.feeds.get(&src.id).is_none_or(|f| f.url != src.url || f.due(now, forced))).cloned().collect());
    if due.is_empty() || BUSY.swap(true, Ordering::Relaxed) {
        return;
    }
    let (state, known) = (state.to_path_buf(), sources.iter().map(|s| s.id.clone()).collect::<Vec<_>>());
    let work = move || {
        let next = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..WORKERS.min(due.len()) {
                scope.spawn(|| {
                    while let Some(source) = due.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let mut feed = with_store(&state, |s| s.feeds.get(&source.id).cloned()).filter(|f| f.url == source.url).unwrap_or_else(|| Feed { url: source.url.clone(), ..Feed::default() });
                        // lo guardado sin fotos se pide entero una vez
                        let condition = if feed.items.iter().any(|i| i.image.is_none()) { "" } else { &feed.validator };
                        let answer = download(&source.url, condition, protocol);
                        apply(&mut feed, answer, unix_now());
                        with_store(&state, |s| s.feeds.insert(source.id.clone(), feed));
                        changed();
                    }
                });
            }
        });
        let kept = with_store(&state, |s| {
            s.feeds.retain(|id, _| known.contains(id));
            s.feeds.clone()
        });
        save(&cache_path(&state), &kept);
        BUSY.store(false, Ordering::Relaxed);
        changed();
    };
    if std::thread::Builder::new().spawn(work).is_err() {
        BUSY.store(false, Ordering::Relaxed);
    }
}

#[cfg(test)]
#[path = "news_fetch_tests.rs"]
mod tests;
