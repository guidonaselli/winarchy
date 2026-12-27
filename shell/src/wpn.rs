// Lee la base del servicio de notificaciones (WNS): sin Explorer ni identidad de paquete UserNotificationListener
// no concede acceso y ShellExperienceHost no corre para dibujar toasts. winsqlite3.dll viene con Windows y se carga en runtime.
// shortcut: título, cuerpo e imagen local de cada toast; sin botones; el clic lo resuelve `toast_activation`.

use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use crate::news_model::decode;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use windows::core::{w, PCSTR};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

const SQLITE_ROW: c_int = 100;
const SQLITE_DONE: c_int = 101;
const OPEN_READONLY_URI: c_int = 0x01 | 0x40;
pub const UNIX_TO_FILETIME: u64 = 116_444_736_000_000_000;
const POLL: std::time::Duration = std::time::Duration::from_secs(2);
const TOAST_TIMEOUT_MS: u32 = 7000;
const DISMISSED: &str = "notifications-dismissed.json";
const QUIET_FLAG: &str = "notifications-quiet";

// `(llegada, id)`: identifica un aviso entre lecturas y en el archivo de descartados.
pub type Key = (i64, i64);


#[derive(Default)]
struct Store {
    live: Vec<Toast>,
    // lo que se lista, con las copias que cada aviso representa
    shown: Vec<(Toast, Vec<Key>)>,
    dismissed: HashSet<Key>,
    state_dir: Option<PathBuf>,
    read: bool,
    unsaved: bool,
    failing: bool,
}

static STORE: std::sync::LazyLock<std::sync::Mutex<Store>> = std::sync::LazyLock::new(Default::default);
// el disco se toca fuera del candado de la lista; este otro mantiene las escrituras en orden
static DISK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static QUIET: AtomicBool = AtomicBool::new(false);
static REVISION: AtomicU64 = AtomicU64::new(0);
static BADGES: std::sync::LazyLock<std::sync::Mutex<HashMap<String, Badge>>> = std::sync::LazyLock::new(Default::default);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Badge {
    Count(u32),
    Glyph(String),
}

pub fn badges() -> HashMap<String, Badge> {
    BADGES.lock().unwrap().clone()
}

fn badge_value(xml: &str) -> Option<Badge> {
    let tag = xml.split("<badge").nth(1)?.split('>').next()?;
    let value = attribute(tag, "value")?;
    if let Ok(count) = value.parse::<u32>() {
        return (count > 0).then_some(Badge::Count(count));
    }
    ["activity", "alarm", "alert", "attention", "available", "away", "busy", "error", "newMessage", "paused", "playing", "unavailable"]
        .iter().find(|glyph| glyph.eq_ignore_ascii_case(value))
        .map(|glyph| Badge::Glyph((*glyph).to_string()))
}

fn live_badges(uri: &str, now: u64) -> Option<HashMap<String, Badge>> {
    unsafe {
        let db = Sqlite::open(uri)?;
        let mut found = HashMap::new();
        db.each("SELECT h.PrimaryId, CAST(n.Payload AS TEXT), n.ExpiryTime FROM Notification n JOIN NotificationHandler h ON h.RecordId=n.HandlerId WHERE n.Type='badge' ORDER BY n.ArrivalTime, n.Id", |s| {
            let column = |i| {
                let p = (db.text)(s, i);
                if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
            };
            let app = canonical_app_id(column(0)).to_lowercase();
            if !app.is_empty() {
                let expiry = (db.int64)(s, 2);
                if let Some(badge) = badge_value(&column(1)).filter(|_| expiry == 0 || expiry > now as i64) {
                    found.insert(app, badge);
                } else {
                    found.remove(&app);
                }
            }
        })?;
        Some(found)
    }
}

impl Store {
    // Lectura nueva de la base: saca lo descartado y olvida los descartados que el servicio ya no conserva.
    fn refresh(&mut self, all: &[Toast]) -> bool {
        let before = self.dismissed.len();
        self.dismissed.retain(|key| all.iter().any(|t| t.key() == *key));
        self.unsaved |= self.dismissed.len() != before;
        let live: Vec<Toast> = all.iter().rev().filter(|t| !self.dismissed.contains(&t.key())).cloned().collect();
        let changed = !self.read || live != self.live;
        (self.live, self.read) = (live, true);
        if changed {
            self.collapse();
        }
        changed
    }

    // Una app puede repetir el mismo aviso (en cada arranque, o dos veces seguidas): se ve solo el más nuevo.
    fn collapse(&mut self) {
        self.shown.clear();
        for toast in &self.live {
            match self.shown.iter_mut().find(|(t, _)| t.repeats(toast)) {
                Some((_, copies)) => copies.push(toast.key()),
                None => self.shown.push((toast.clone(), Vec::new())),
            }
        }
    }

    // Descartar un aviso descarta también sus copias, o la anterior ocuparía su lugar.
    fn dismiss(&mut self, keys: &[Key]) {
        let gone: Vec<Key> = self.shown.iter()
            .map(|(t, copies)| copies.iter().copied().chain([t.key()]).collect::<Vec<_>>())
            .filter(|group| group.iter().any(|key| keys.contains(key)))
            .flatten().chain(keys.iter().copied()).collect();
        self.live.retain(|t| !gone.contains(&t.key()));
        self.shown.retain(|(t, _)| !gone.contains(&t.key()));
        self.dismissed.extend(gone);
        self.unsaved = true;
    }

    fn restore(&mut self, toast: Toast) {
        if self.dismissed.remove(&toast.key()) {
            self.unsaved = true;
            // la lista va de la más nueva a la más vieja
            let at = self.live.partition_point(|t| t.key() > toast.key());
            self.live.insert(at, toast);
            self.collapse();
        }
    }

    fn load(&mut self, state_dir: &Path) {
        let path = state_dir.join(DISMISSED);
        self.dismissed = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                // se aparta para que el próximo descarte no lo pise
                let _ = std::fs::rename(&path, path.with_extension("bad"));
                log(state_dir, &format!("notifications: unreadable dismissed list, kept as .bad: {e}"));
                HashSet::new()
            }),
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    log(state_dir, &format!("notifications: cannot read the dismissed list: {e}"));
                }
                HashSet::new()
            }
        };
        self.state_dir = Some(state_dir.to_path_buf());
    }

    // Anota cómo salió un guardado; devuelve si hay que registrarlo: solo al empezar a fallar, no en cada reintento.
    fn saved(&mut self, ok: bool) -> bool {
        self.unsaved |= !ok;
        !std::mem::replace(&mut self.failing, !ok) && !ok
    }

    fn pending(&mut self) -> Option<(PathBuf, Vec<u8>)> {
        let dir = self.state_dir.clone()?;
        std::mem::take(&mut self.unsaved).then(|| serde_json::to_vec(&self.dismissed).ok().map(|bytes| (dir, bytes)))?
    }
}

fn log(state_dir: &Path, text: &str) {
    if let Some(root) = state_dir.parent() {
        crate::boot_log(root, text);
    }
}

fn write_dismissed(dir: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temp = dir.join(format!("{DISMISSED}.tmp"));
    std::fs::write(&temp, bytes)?;
    std::fs::rename(temp, dir.join(DISMISSED))
}

fn flush() {
    let _order = DISK.lock().unwrap();
    let job = STORE.lock().unwrap().pending();
    let Some((dir, bytes)) = job else { return };
    let failed = write_dismissed(&dir, &bytes).err();
    let first = STORE.lock().unwrap().saved(failed.is_none());
    if let Some(e) = failed.filter(|_| first) {
        log(&dir, &format!("notifications: cannot save the dismissed list: {e}"));
    }
}

// Notificaciones vigentes y no descartadas, de la más nueva a la más vieja; las refresca el hilo del relay.
pub fn latest() -> Vec<Toast> {
    STORE.lock().unwrap().shown.iter().map(|(toast, _)| toast.clone()).collect()
}

// Cuántas muestra el panel; `None` si el relay no corre o todavía no leyó la base.
pub fn visible_count() -> Option<usize> {
    let store = STORE.lock().unwrap();
    store.read.then(|| store.shown.len())
}

// Cambia cada vez que cambia la lista visible, por la base o por un descarte.
pub fn revision() -> u64 {
    REVISION.load(Ordering::Relaxed)
}

fn changed() {
    REVISION.fetch_add(1, Ordering::Relaxed);
    crate::center::notify();
}

pub fn dismiss(keys: &[Key]) {
    STORE.lock().unwrap().dismiss(keys);
    changed();
    std::thread::spawn(flush);
}

pub fn restore(toast: Toast) {
    STORE.lock().unwrap().restore(toast);
    changed();
    std::thread::spawn(flush);
}

// No molestar: no se asoma ningún aviso, tampoco los globos de la bandeja; los toasts siguen entrando al panel.
pub fn quiet() -> bool {
    QUIET.load(Ordering::Relaxed)
}

pub fn set_quiet(on: bool) {
    QUIET.store(on, Ordering::Relaxed);
    if on {
        // la cola de la bandeja avanza descartando, incluido el aviso que está a la vista
        crate::tray_notifications::start();
    }
    std::thread::spawn(|| {
        let _order = DISK.lock().unwrap();
        let Some(dir) = STORE.lock().unwrap().state_dir.clone() else { return };
        let flag = dir.join(QUIET_FLAG);
        let done = if quiet() { std::fs::write(flag, b"") } else { std::fs::remove_file(flag) };
        if let Some(e) = done.err().filter(|e| e.kind() != std::io::ErrorKind::NotFound) {
            log(&dir, &format!("notifications: cannot save do not disturb: {e}"));
        }
    });
}

pub fn open_toast(toast: &Toast) -> Option<String> {
    toast.link.clone().filter(|link| registered_protocol(link)).or_else(|| toast.app.as_deref().map(open_target))
}

fn scheme(link: &str) -> Option<&str> {
    let (scheme, _) = link.split_once(':')?;
    let valid = scheme.len() > 1 && scheme.starts_with(|c: char| c.is_ascii_alphabetic()) && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    // `file:` y `shell:` abren programas del disco; Windows tampoco los sigue desde un aviso
    (valid && !["file", "shell"].iter().any(|s| scheme.eq_ignore_ascii_case(s))).then_some(scheme)
}

fn registered_protocol(link: &str) -> bool {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CLASSES_ROOT, RRF_RT_ANY};
    scheme(link).is_some_and(|s| unsafe { RegGetValueW(HKEY_CLASSES_ROOT, &windows::core::HSTRING::from(s), w!("URL Protocol"), RRF_RT_ANY, None, None, None) }.is_ok())
}

// El destino que la app le puso al aviso, si es un enlace y no un argumento que solo ella entiende.
fn toast_link(xml: &str) -> Option<String> {
    let (tag, _) = xml.split_once("<toast")?.1.split_once('>')?;
    let link = decode(attribute(tag, "launch").filter(|_| attribute(tag, "activationType").is_some_and(|t| t.eq_ignore_ascii_case("protocol")))?);
    scheme(&link).is_some().then_some(link)
}

// Un `>` entre comillas no cierra la etiqueta.
fn toast_tag(xml: &str) -> Option<&str> {
    let rest = xml.split_once("<toast")?.1;
    let mut quote = None;
    let end = rest.find(|c| match quote {
        Some(q) => {
            if c == q {
                quote = None;
            }
            false
        }
        None => {
            quote = Some(c).filter(|c| matches!(c, '"' | '\''));
            c == '>'
        }
    })?;
    Some(&rest[..end])
}

fn toast_argument(xml: &str) -> Option<String> {
    let tag = toast_tag(xml)?;
    let protocol = attribute(tag, "activationType").is_some_and(|t| t.eq_ignore_ascii_case("protocol"));
    // sin `launch` Windows también avisa a la app, con un argumento vacío
    (!protocol).then(|| decode(attribute(tag, "launch").unwrap_or_default()))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Toast {
    pub id: i64,
    pub arrival: i64,
    pub title: String,
    pub text: String,
    pub app: Option<String>,
    pub photo: Option<Photo>,
    pub image: Option<String>,
    pub link: Option<String>,
    // lo que recibe la app al hacer clic; excluye a `link`
    pub argument: Option<String>,
}

impl Toast {
    pub fn key(&self) -> Key {
        (self.arrival, self.id)
    }

    pub fn repeats(&self, other: &Toast) -> bool {
        (&self.app, &self.title, &self.text, &self.link) == (&other.app, &other.title, &other.text, &other.link)
            && same_image(self.image.as_deref(), other.image.as_deref())
    }
}

// Cada copia puede traer la misma imagen en un temporal propio; una que ya no está no distingue nada.
// Solo se leen discos fijos: uno de red caído dejaría esperando a quien pide el panel.
fn same_image(a: Option<&str>, b: Option<&str>) -> bool {
    let (Some(a), Some(b)) = (a, b) else { return a == b };
    let fixed = |path: &str| matches!(path.as_bytes(), [letter, b':', ..] if fixed_drive(*letter));
    let size = |path| std::fs::metadata(path).map(|m| m.len());
    a == b || fixed(a) && fixed(b) && match (size(a), size(b)) {
        (Ok(x), Ok(y)) => x == y && matches!((std::fs::read(a), std::fs::read(b)), (Ok(x), Ok(y)) if x == y),
        _ => true,
    }
}

// Imagen que la app puso en lugar de su logo (foto de contacto), siempre un archivo de un disco local.
#[derive(Clone, Debug, PartialEq)]
pub struct Photo {
    pub path: String,
    pub round: bool,
}

struct Sqlite {
    prepare: unsafe extern "system" fn(*mut c_void, *const c_char, c_int, *mut *mut c_void, *mut *const c_char) -> c_int,
    step: unsafe extern "system" fn(*mut c_void) -> c_int,
    int64: unsafe extern "system" fn(*mut c_void, c_int) -> i64,
    text: unsafe extern "system" fn(*mut c_void, c_int) -> *const c_char,
    finalize: unsafe extern "system" fn(*mut c_void) -> c_int,
    close: unsafe extern "system" fn(*mut c_void) -> c_int,
    db: *mut c_void,
}

impl Sqlite {
    unsafe fn open(uri: &str) -> Option<Sqlite> {
        let lib = LoadLibraryW(w!("winsqlite3.dll")).ok()?;
        let sym = |name: &[u8]| GetProcAddress(lib, PCSTR(name.as_ptr()));
        type Open = unsafe extern "system" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int;
        let open: Open = std::mem::transmute(sym(b"sqlite3_open_v2\0")?);
        let mut s = Sqlite {
            prepare: std::mem::transmute(sym(b"sqlite3_prepare_v2\0")?),
            step: std::mem::transmute(sym(b"sqlite3_step\0")?),
            int64: std::mem::transmute(sym(b"sqlite3_column_int64\0")?),
            text: std::mem::transmute(sym(b"sqlite3_column_text\0")?),
            finalize: std::mem::transmute(sym(b"sqlite3_finalize\0")?),
            close: std::mem::transmute(sym(b"sqlite3_close\0")?),
            db: std::ptr::null_mut(),
        };
        let uri = CString::new(uri).ok()?;
        if open(uri.as_ptr(), &mut s.db, OPEN_READONLY_URI, std::ptr::null()) != 0 {
            (s.close)(s.db);
            return None;
        }
        Some(s)
    }

    // Llama a `row` por cada fila con el statement posicionado en ella.
    unsafe fn each(&self, sql: &str, mut row: impl FnMut(*mut c_void)) -> Option<()> {
        let sql = CString::new(sql).ok()?;
        let mut stmt = std::ptr::null_mut();
        if (self.prepare)(self.db, sql.as_ptr(), -1, &mut stmt, std::ptr::null_mut()) != 0 {
            return None;
        }
        let mut status = (self.step)(stmt);
        while status == SQLITE_ROW {
            row(stmt);
            status = (self.step)(stmt);
        }
        (self.finalize)(stmt);
        // una lectura cortada (base ocupada) no vale como lista completa
        (status == SQLITE_DONE).then_some(())
    }
}

impl Drop for Sqlite {
    fn drop(&mut self) {
        unsafe { (self.close)(self.db) };
    }
}

fn database_uri() -> Option<String> {
    let local = std::env::var("LOCALAPPDATA").ok()?;
    Some(format!("file:///{}/Microsoft/Windows/Notifications/wpndatabase.db?mode=ro", local.replace('\\', "/")))
}

fn now_filetime() -> Option<u64> {
    Some(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() * 10_000_000 + UNIX_TO_FILETIME)
}

// Marca de escritura de la base y su WAL: cambia cuando llega o se descarta una notificación.
pub fn stamp() -> [Option<(std::time::SystemTime, u64)>; 2] {
    let dir = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Notifications");
    ["wpndatabase.db", "wpndatabase.db-wal"].map(|file| std::fs::metadata(dir.join(file)).ok().and_then(|m| Some((m.modified().ok()?, m.len()))))
}

pub fn toast_count() -> Option<usize> {
    count_toasts(&database_uri()?, now_filetime()?)
}

fn count_toasts(uri: &str, now: u64) -> Option<usize> {
    unsafe {
        let db = Sqlite::open(uri)?;
        let mut count = None;
        db.each(&format!("SELECT COUNT(*) FROM Notification WHERE Type='toast' AND (ExpiryTime=0 OR ExpiryTime>{now})"), |s| count = Some((db.int64)(s, 0) as usize))?;
        count
    }
}

// Toasts que no vencieron, del más viejo al más nuevo.
fn live_toasts(uri: &str, now: u64) -> Option<Vec<Toast>> {
    unsafe {
        let db = Sqlite::open(uri)?;
        let mut found = Vec::new();
        db.each(&format!("SELECT n.ArrivalTime, CAST(n.Payload AS TEXT), h.PrimaryId, n.Id FROM Notification n LEFT JOIN NotificationHandler h ON h.RecordId=n.HandlerId WHERE n.Type='toast' AND (n.ExpiryTime=0 OR n.ExpiryTime>{now}) ORDER BY n.ArrivalTime"), |s| {
            let column = |i| {
                let p = (db.text)(s, i);
                if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
            };
            let payload = column(1);
            let (title, text) = toast_texts(&payload);
            let app = Some(canonical_app_id(column(2))).filter(|a| !a.is_empty());
            found.push(Toast { id: (db.int64)(s, 3), arrival: (db.int64)(s, 0), title, text, app, photo: toast_photo(&payload), image: toast_image(&payload), link: toast_link(&payload), argument: toast_argument(&payload) });
        })?;
        Some(found)
    }
}

// Etiquetas `<image>` del toast que apuntan a un disco local (una ruta de red o una URL no se abren): (etiqueta, ruta).
fn local_images(xml: &str) -> impl Iterator<Item = (&str, String)> {
    xml.split("<image").skip(1).filter_map(|rest| {
        let (tag, _) = rest.split_once('>')?;
        let src = decode(attribute(tag, "src")?);
        let path = match src.get(..8) {
            Some(scheme) if scheme.eq_ignore_ascii_case("file:///") => percent_decode(&src[8..]),
            _ => src,
        }
        .replace('/', "\\");
        let bytes = path.as_bytes();
        let local = bytes.len() > 3 && bytes[0].is_ascii_alphabetic() && &bytes[1..3] == b":\\";
        local.then_some((tag, path))
    })
}

fn placed_as(tag: &str, wanted: &str) -> bool {
    attribute(tag, "placement").is_some_and(|p| p.eq_ignore_ascii_case(wanted))
}

// La imagen que reemplaza al logo de la app.
fn toast_photo(xml: &str) -> Option<Photo> {
    let (tag, path) = local_images(xml).find(|(tag, _)| placed_as(tag, "appLogoOverride"))?;
    Some(Photo { round: attribute(tag, "hint-crop").is_some_and(|c| c.eq_ignore_ascii_case("circle")), path })
}

// La imagen que acompaña al mensaje: la destacada o una dentro del texto.
fn toast_image(xml: &str) -> Option<String> {
    local_images(xml).find(|(tag, _)| attribute(tag, "placement").is_none() || placed_as(tag, "hero") || placed_as(tag, "inline")).map(|(_, path)| path)
}

pub(crate) fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = tag;
    loop {
        let at = rest.find(name)?;
        let standalone = rest[..at].ends_with(|c: char| c.is_whitespace());
        rest = &rest[at + name.len()..];
        let Some(value) = rest.trim_start().strip_prefix('=').map(str::trim_start).filter(|_| standalone) else { continue };
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        return value[1..].split_once(quote).map(|(v, _)| v);
    }
}

fn percent_decode(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        let escaped = (b == b'%').then(|| {
            let mut ahead = bytes.clone();
            let value = (ahead.next()? as char).to_digit(16)? * 16 + (ahead.next()? as char).to_digit(16)?;
            bytes = ahead;
            Some(value as u8)
        });
        out.push(escaped.flatten().unwrap_or(b));
    }
    String::from_utf8_lossy(&out).into_owned()
}

// PrimaryId es una ruta de exe, un id de carpeta conocida ({GUID}\resto) o un AUMID; este último se abre con shell:AppsFolder.
pub fn app_label(app: &str) -> String {
    let id = app.split('!').next().unwrap_or(app);
    let last = id.rsplit(['\\', '/']).next().unwrap_or(id);
    let name = last.strip_suffix(".exe").or_else(|| last.strip_suffix(".EXE")).unwrap_or(last);
    name.rsplit('.').next().unwrap_or(name).to_string()
}

// cargar un recurso de otra ruta puede colgar el hilo de interfaz si es de red
fn fixed_drive(letter: u8) -> bool {
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    const DRIVE_FIXED: u32 = 3;
    let root = windows::core::HSTRING::from(format!("{}:\\", letter as char));
    unsafe { GetDriveTypeW(&root) == DRIVE_FIXED }
}

fn local_indirect(source: &str, fixed: impl Fn(u8) -> bool) -> bool {
    let Some(rest) = source.strip_prefix('@') else { return false };
    let (path, packaged) = match rest.strip_prefix('{') {
        Some(resource) => (resource.split('?').next().unwrap_or_default(), true),
        None => (rest, false),
    };
    let lower = path.to_ascii_lowercase();
    // el registro devuelve las REG_EXPAND_SZ ya expandidas; una REG_SZ trae la variable
    let system = [r"%systemroot%\", r"%windir%\", r"%programfiles%\", r"%programfiles(x86)%\"].iter().any(|prefix| lower.starts_with(prefix));
    let b = path.as_bytes();
    let drive = b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' && fixed(b[0].to_ascii_uppercase());
    // "@{" también admite el nombre de un paquete
    system || drive || (packaged && !path.contains(['\\', '/', ':']))
}

// Nombre que registra una app sin acceso en el Inicio para firmar sus toasts.
pub fn registered_name(app: &str) -> Option<String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    if app.is_empty() || app.contains('\\') {
        return None;
    }
    let key = HSTRING::from(format!(r"Software\Classes\AppUserModelId\{app}"));
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|hive| {
        let mut buf = [0u16; 512];
        let mut len = std::mem::size_of_val(&buf) as u32;
        let rc = unsafe { RegGetValueW(hive, &key, windows::core::w!("DisplayName"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut len)) };
        if rc.is_err() {
            return None;
        }
        // "@archivo,-id" apunta al texto localizado
        if buf[0] == u16::from(b'@') {
            let source = buf;
            let end = source.iter().position(|c| *c == 0).unwrap_or(source.len());
            if !local_indirect(&String::from_utf16_lossy(&source[..end]), fixed_drive) {
                return None;
            }
            unsafe { windows::Win32::UI::Shell::SHLoadIndirectString(PCWSTR(source.as_ptr()), &mut buf, None) }.ok()?;
        }
        let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
        let name: String = String::from_utf16_lossy(&buf[..end]).trim().chars().take(TITLE_CHARS).collect();
        (!name.is_empty()).then_some(name)
    })
}

// Algunas apps (FanControl) registran su id de carpeta conocida con "/"; se unifica al leerlo para que panel, avisos y badges vean una sola forma.
fn canonical_app_id(raw: String) -> String {
    if raw.starts_with('{') { raw.replace('/', "\\") } else { raw }
}

pub fn open_target(app: &str) -> String {
    let resolved = app.strip_prefix('{').and_then(|r| r.split_once("}\\")).and_then(|(guid, rest)| {
        // try_from entra en pánico con una cadena inválida
        let well_formed = guid.len() == 36 && guid.chars().enumerate().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { c == '-' } else { c.is_ascii_hexdigit() });
        let id = well_formed.then(|| windows::core::GUID::from(guid))?;
        let dir = unsafe { windows::Win32::UI::Shell::SHGetKnownFolderPath(&id, windows::Win32::UI::Shell::KF_FLAG_DEFAULT, None) }.ok()?;
        let dir = unsafe { dir.to_string() }.ok()?;
        Some(std::path::Path::new(&dir).join(rest).to_string_lossy().into_owned())
    });
    let path = resolved.as_deref().unwrap_or(app);
    if std::path::Path::new(path).is_file() { path.to_string() } else { format!(r"shell:AppsFolder\{app}") }
}

// el texto lo elige quien manda el toast y su alto se dibuja entero
const TITLE_CHARS: usize = 200;
const BODY_CHARS: usize = 1000;
const BODY_LINES: usize = 20;

// Primer y segundo <text> del binding del toast: título y cuerpo.
fn toast_texts(xml: &str) -> (String, String) {
    let mut texts = Vec::new();
    let mut rest = xml;
    while let Some(open) = rest.find("<text") {
        rest = &rest[open + 5..];
        let Some(gt) = rest.find('>') else { break };
        if rest[..gt].ends_with('/') {
            continue;
        }
        let body = &rest[gt + 1..];
        let Some(end) = body.find("</text>") else { break };
        texts.push(decode(body[..end].trim()));
        rest = &body[end..];
    }
    let mut it = texts.into_iter().filter(|t| !t.is_empty());
    let title = it.next().unwrap_or_default().chars().take(TITLE_CHARS).collect();
    let body = it.collect::<Vec<_>>().join("\n").lines().take(BODY_LINES).collect::<Vec<_>>().join("\n");
    (title, body.chars().take(BODY_CHARS).collect())
}

// Muestra los toasts nuevos con el popup propio de la bandeja y mantiene la lista del panel.
// Parte de la última llegada para no repetir los viejos.
pub fn start_badges() {
    let Some(uri) = database_uri() else { return };
    std::thread::spawn(move || {
        loop {
            if let Some(next) = now_filetime().and_then(|now| live_badges(&uri, now)) {
                let changed = {
                    let mut current = BADGES.lock().unwrap();
                    if *current == next { false } else { *current = next; true }
                };
                if changed { crate::dock::notify_taskbar(); }
            }
            std::thread::sleep(POLL);
        }
    });
}

pub fn start_relay(state_dir: &Path) {
    STORE.lock().unwrap().load(state_dir);
    QUIET.store(state_dir.join(QUIET_FLAG).is_file(), Ordering::Relaxed);
    let Some(uri) = database_uri() else { return };
    std::thread::spawn(move || {
        let mut last = None;
        loop {
            if let Some(all) = now_filetime().and_then(|now| live_toasts(&uri, now)) {
                let refreshed = STORE.lock().unwrap().refresh(&all);
                if refreshed {
                    changed();
                }
                flush();
                let newest = all.last().map_or(0, |t| t.arrival);
                if let Some(seen) = last {
                    for toast in all.into_iter().filter(|t| t.arrival > seen) {
                        crate::tray::submit_toast(toast, TOAST_TIMEOUT_MS);
                    }
                }
                last = Some(newest.max(last.unwrap_or(0)));
            }
            std::thread::sleep(POLL);
        }
    });
}

#[cfg(test)]
#[path = "wpn_badge_tests.rs"]
mod badge_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_database_yields_none() {
        assert_eq!(count_toasts("file:///C:/definitely/not/here.db?mode=ro", 0), None);
        assert_eq!(live_toasts("file:///C:/definitely/not/here.db?mode=ro", 0), None);
    }

    #[test]
    fn an_unregistered_or_path_like_app_has_no_registered_name() {
        for app in ["", "Winarchy.Missing.App", r"C:\x\app.exe"] {
            assert_eq!(registered_name(app), None, "{app}");
        }
    }

    #[test]
    fn a_huge_toast_text_is_cut() {
        let xml = format!("<text>{}</text><text>{}</text>", "t".repeat(900), "line\n".repeat(500));
        let (title, body) = toast_texts(&xml);
        assert_eq!((title.len(), body.lines().count()), (TITLE_CHARS, BODY_LINES));
        assert_eq!(toast_texts(&format!("<text>a</text><text>{}</text>", "é".repeat(3000))).1.chars().count(), BODY_CHARS);
    }

    #[test]
    fn toast_title_and_body_come_from_the_generic_binding() {
        let xml = r#"<toast launch="x"><visual><binding template="ToastGeneric"><text>GeForce &amp; Co</text><text hint-maxLines="2">Update available</text><image src="C:\a.png"/></binding></visual></toast>"#;
        assert_eq!(toast_texts(xml), ("GeForce & Co".to_string(), "Update available".to_string()));
    }

    #[test]
    fn only_a_local_logo_override_becomes_the_photo() {
        let with = |image: &str| toast_photo(&format!("<toast><visual><binding>{image}</binding></visual></toast>"));
        let photo = |path: &str, round| Some(Photo { path: path.to_string(), round });
        assert_eq!(with(r#"<image placement="hero" src="C:\h.png"/><image placement="appLogoOverride" hint-crop="circle" src="C:\a &amp; b.png"/>"#), photo(r"C:\a & b.png", true));
        assert_eq!(with(r#"<image src='file:///D:/x%20y%2.png' placement='appLogoOverride'/>"#), photo(r"D:\x y%2.png", false));
        for src in [r"\\server\share\a.png", "https://example.com/a.png", "ms-appdata:///local/a.png", "file://server/a.png", "file:////server/a.png", "//server/a.png", "a.png", ""] {
            assert_eq!(with(&format!(r#"<image placement="appLogoOverride" src="{src}"/>"#)), None, "{src}");
        }
        assert_eq!(with(r#"<image src="C:\a.png"/>"#), None);
    }

    #[test]
    fn the_message_image_is_the_hero_or_an_inline_one() {
        let xml = r#"<image placement="appLogoOverride" src="C:\logo.png"/><image src="https://x/y.png"/><image placement="hero" src="C:\h.png"/><image src="C:\i.png"/>"#;
        assert_eq!(toast_image(xml), Some(r"C:\h.png".to_string()));
        assert_eq!(toast_image(r#"<image placement="appLogoOverride" src="C:\logo.png"/>"#), None);
    }

    #[test]
    fn a_restored_notification_is_listed_again_in_its_place() {
        let mut store = Store::default();
        let all = [1, 2, 3].map(|id| Toast { id, arrival: id * 10, title: id.to_string(), ..Default::default() });
        store.refresh(&all);
        let listed = store.live.clone();
        store.dismiss(&[all[1].key()]);
        store.restore(all[1].clone());
        assert_eq!(store.live, listed);
        assert!(!store.refresh(&all));
    }

    fn notice(id: i64, text: &str) -> Toast {
        Toast { id, arrival: id * 10, app: Some("App".into()), title: "Aviso".into(), text: text.into(), ..Default::default() }
    }

    fn shown(store: &Store) -> Vec<i64> {
        store.shown.iter().map(|(t, _)| t.id).collect()
    }

    #[test]
    fn an_identical_notification_is_listed_once_and_leaves_with_its_copies() {
        let mut store = Store::default();
        let mut all = vec![notice(1, "x"), notice(2, "y"), notice(3, "x"), notice(4, "x")];
        store.refresh(&all);
        assert_eq!(shown(&store), [4, 2]);
        store.dismiss(&[all[3].key()]);
        assert_eq!(shown(&store), [2]);
        assert!(!store.refresh(&all));
        store.restore(all[3].clone());
        assert_eq!(shown(&store), [4, 2]);
        // el globo de una copia vieja también atiende a la nueva
        store.dismiss(&[all[3].key()]);
        all.extend([notice(5, "x"), notice(6, "x")]);
        store.refresh(&all);
        assert_eq!(shown(&store), [6, 2]);
        store.dismiss(&[all[4].key()]);
        assert_eq!(shown(&store), [2]);
        // descartado antes de que el panel lo leyera
        store.dismiss(&[notice(7, "z").key()]);
        all.push(notice(7, "z"));
        store.refresh(&all);
        assert_eq!(shown(&store), [2]);
    }

    #[test]
    fn notifications_that_differ_in_anything_visible_are_not_copies() {
        let base = notice(1, "x");
        assert!(base.repeats(&notice(2, "x")));
        for other in [notice(2, "y"), Toast { title: "Otro".into(), ..base.clone() }, Toast { app: None, ..base.clone() },
            Toast { link: Some("a:b".into()), ..base.clone() }, Toast { image: Some("C:/x.png".into()), ..base.clone() }] {
            assert!(!base.repeats(&other), "{other:?}");
        }
        let dir = std::env::temp_dir().join(format!("winarchy-wpn-image-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let with = |name: &str, bytes: Option<&[u8]>| {
            let path = dir.join(name);
            if let Some(bytes) = bytes { std::fs::write(&path, bytes).unwrap(); }
            Toast { image: Some(path.to_string_lossy().into_owned()), ..base.clone() }
        };
        let (a, copy, other, longer, missing) = (with("a", Some(b"11")), with("b", Some(b"11")), with("c", Some(b"22")), with("d", Some(b"111")), with("e", None));
        assert!(a.repeats(&copy) && a.repeats(&missing));
        assert!(!a.repeats(&other) && !a.repeats(&longer));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_system_drive_is_fixed() {
        let drive = std::env::var("SystemDrive").unwrap();
        assert!(fixed_drive(drive.as_bytes()[0]));
    }

    #[test]
    fn a_registered_name_never_loads_from_the_network() {
        for source in ["@{Pkg_1.0_x64__abc?ms-resource://Pkg/Resources/Name}", r"@%SystemRoot%\system32\x.dll,-1", r"@%ProgramFiles%\a\b.dll,-2", r"@C:\WINDOWS\system32\shell32.dll,-51561", r"@{C:\WINDOWS\SystemApps\a\resources.pri?ms-resource://a/b}"] {
            assert!(local_indirect(source, |drive| drive == b'C'), "{source}");
        }
        for source in [r"@\\server\share\x.dll,-1", "@//server/x.dll,-1", r"@%SHARE%\x.dll,-1", "@x.dll,-1", r"@{\\server\share\r.pri?ms-resource://a/b}", r"@Z:\x.dll,-1", r"@{z:\r.pri?ms-resource://a/b}"] {
            assert!(!local_indirect(source, |drive| drive == b'C'), "{source}");
        }
    }

    #[test]
    fn a_failing_save_is_logged_once_and_retried() {
        let mut store = Store::default();
        assert!(store.saved(false) && store.unsaved);
        assert!(!store.saved(false));
        assert!(!store.saved(true));
        assert!(store.saved(false));
    }

    #[test]
    fn an_unreadable_dismissed_list_is_set_aside() {
        let dir = std::env::temp_dir().join(format!("winarchy-wpn-bad-{}", std::process::id())).join("state");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(DISMISSED), b"{oops").unwrap();
        let mut store = Store::default();
        store.load(&dir);
        assert!(store.dismissed.is_empty() && dir.join(DISMISSED).with_extension("bad").is_file());
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn dismissed_toasts_stay_hidden_across_restarts_until_the_service_drops_them() {
        let dir = std::env::temp_dir().join(format!("winarchy-wpn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let toast = |n: i64| Toast { id: n, arrival: n, title: n.to_string(), ..Default::default() };
        let all = [toast(1), toast(2), toast(3)];
        let mut store = Store::default();
        store.load(&dir);
        assert!(store.refresh(&all));
        assert!(!store.refresh(&all));
        assert_eq!(store.live.iter().map(|t| t.id).collect::<Vec<_>>(), [3, 2, 1]);
        store.dismiss(&[toast(2).key()]);
        let (target, bytes) = store.pending().unwrap();
        write_dismissed(&target, &bytes).unwrap();
        assert!(store.pending().is_none());
        let mut again = Store::default();
        again.load(&dir);
        again.refresh(&all);
        assert_eq!(again.live.iter().map(|t| t.id).collect::<Vec<_>>(), [3, 1]);
        again.refresh(&all[2..]);
        let (target, bytes) = again.pending().unwrap();
        write_dismissed(&target, &bytes).unwrap();
        let mut pruned = Store::default();
        pruned.load(&dir);
        assert!(pruned.dismissed.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn app_label_is_the_readable_tail_of_the_app_id() {
        assert_eq!(app_label("Microsoft.WindowsStore_8wekyb3d8bbwe!App"), "WindowsStore_8wekyb3d8bbwe");
        assert_eq!(app_label(r"C:\Program Files\Slack\slack.exe"), "slack");
    }

    #[test]
    fn a_toast_opens_its_app_by_path_or_aumid() {
        let exe = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        assert_eq!(open_target(&exe), exe);
        assert!(open_target(r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe").to_lowercase().ends_with(r"v1.0\powershell.exe"));
        assert_eq!(canonical_app_id("{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}/FanControl/FanControl.exe".into()), r"{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\FanControl\FanControl.exe");
        assert_eq!(canonical_app_id("Microsoft.Windows/App!x".into()), "Microsoft.Windows/App!x");
        assert_eq!(open_target(r"{not-a-guid}\x.exe"), r"shell:AppsFolder\{not-a-guid}\x.exe");
        assert_eq!(open_target("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"), r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App");
    }

    #[test]
    fn a_toast_opens_its_link_only_when_windows_would_follow_it() {
        let link = |attributes: &str| toast_link(&format!("<toast {attributes}><visual/></toast>"));
        assert_eq!(link(r#"launch="nv-app:x?a=1&amp;b=2" activationType="protocol""#).as_deref(), Some("nv-app:x?a=1&b=2"));
        assert_eq!(link(r#"activationType='Protocol' launch='https://example.com/>'"#), None, "a tag cut by `>` is not followed");
        for launch in ["ms:x", r"C:\Windows\notepad.exe", "file:///C:/a.exe", "Shell:Startup", "notepad.exe", "", ":x", "1a:x", "a b:x"] {
            assert_eq!(link(&format!(r#"launch="{launch}" activationType="protocol""#)).is_some(), launch == "ms:x", "{launch}");
        }
        assert_eq!(link(r#"launch="https://example.com""#), None, "without the type it is an argument for the app");
        let toast = |link: &str| Toast { app: Some("App!x".into()), link: Some(link.into()), ..Default::default() };
        assert_eq!(open_toast(&toast("https://example.com")).as_deref(), Some("https://example.com"));
        assert_eq!(open_toast(&toast("winarchy-no-such-scheme:x")).as_deref(), Some(r"shell:AppsFolder\App!x"));
    }

    #[test]
    fn a_launch_that_is_not_a_protocol_is_an_argument_for_the_app() {
        let argument = |attributes: &str| toast_argument(&format!("<toast {attributes}><visual/></toast>"));
        assert_eq!(argument(r#"launch="0|1|Default|https://example.com/?a=1&amp;b=2|n#x" displayTimestamp="2026-01-01""#).as_deref(), Some("0|1|Default|https://example.com/?a=1&b=2|n#x"));
        assert_eq!(argument(r#"launch="a=b" activationType="foreground""#).as_deref(), Some("a=b"));
        assert_eq!(argument(r#"launch="https://example.com" activationType="protocol""#), None);
        assert_eq!(argument("launch=\"it&#39;s&#x9;&quot;x&quot;\"").as_deref(), Some("it's\t\"x\""));
        assert_eq!(argument("").as_deref(), Some(""));
        assert_eq!(argument(r#"launch="path=a->b""#).as_deref(), Some("path=a->b"));
        assert_eq!(argument(r#"launch="app:a->b" activationType="protocol""#), None);
    }

    #[test]
    fn a_toast_without_text_is_empty() {
        assert_eq!(toast_texts("<badge value=\"1\"/>"), (String::new(), String::new()));
    }

    #[test]
    #[ignore = "lee la base real del servicio de notificaciones de esta máquina"]
    fn reads_the_real_database() {
        assert!(toast_count().is_some());
        assert!(live_toasts(&database_uri().unwrap(), now_filetime().unwrap()).is_some());
    }
}
