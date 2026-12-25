// Calendarios dados de alta: el enlace es secreto y se guarda cifrado con DPAPI en `state/`.

use crate::ics;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Calendar {
    pub url: String,
    pub name: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Problem {
    NotALink,
    Unreachable,
    NotACalendar,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Status {
    Checking,
    Added(usize),
    Failed(Problem),
    NotSaved,
}

struct Store {
    path: PathBuf,
    list: Vec<Calendar>,
}

static STORE: Mutex<Store> = Mutex::new(Store { path: PathBuf::new(), list: Vec::new() });
pub static STATUS: Mutex<Option<Status>> = Mutex::new(None);

// El texto copiado, si es un enlace que se puede pedir: `webcal` es https con otro nombre.
pub fn link(text: &str) -> Option<String> {
    let text = text.trim();
    if text.len() > 2048 || text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let rest = ["https://", "webcal://", "webcals://"].iter().find_map(|p| text.get(..p.len()).filter(|s| s.eq_ignore_ascii_case(p)).map(|_| &text[p.len()..]))?;
    (!rest.is_empty()).then(|| format!("https://{rest}"))
}

fn name_of(url: &str, body: &str) -> String {
    let named = body.lines().find_map(|l| l.trim_end().strip_prefix("X-WR-CALNAME:")).map(str::trim).filter(|n| !n.is_empty());
    if let Some(name) = named {
        return name.replace('\\', "");
    }
    let host = url.trim_start_matches("https://").split(['/', '?', '#']).next().unwrap_or_default();
    let known = [("google.com", "Google"), ("outlook.com", "Outlook"), ("office365.com", "Outlook"), ("office.com", "Outlook"), ("icloud.com", "iCloud"), ("todoist.com", "Todoist")];
    known.iter().find(|(d, _)| host == *d || host.ends_with(&format!(".{d}"))).map_or_else(|| host.to_string(), |k| k.1.to_string())
}

// Baja el enlace y confirma que sea un calendario; devuelve cuántos eventos trae.
pub fn check(text: &str, fetch: impl Fn(&str) -> Option<String>) -> Result<(Calendar, usize), Problem> {
    let url = link(text).ok_or(Problem::NotALink)?;
    let body = fetch(&url).ok_or(Problem::Unreachable)?;
    if !body.contains("BEGIN:VCALENDAR") {
        return Err(Problem::NotACalendar);
    }
    let count = ics::Feed::parse(&body, "Etc/UTC").len();
    Ok((Calendar { name: name_of(&url, &body), url }, count))
}

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr() as *mut u8 }
}

// DPAPI: solo el mismo usuario en la misma máquina puede leerlo.
fn crypt(bytes: &[u8], protect: bool) -> io::Result<Vec<u8>> {
    let (input, mut out) = (blob(bytes), CRYPT_INTEGER_BLOB::default());
    // SAFETY: `input` presta `bytes` durante la llamada y `out` se copia antes de liberarlo
    unsafe {
        if protect {
            CryptProtectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        }
        .map_err(io::Error::other)?;
        let data = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(HLOCAL(out.pbData.cast()));
        Ok(data)
    }
}

fn load(path: &Path) -> io::Result<Vec<Calendar>> {
    match std::fs::read(path) {
        Ok(data) => serde_json::from_slice(&crypt(&data, false)?).map_err(io::Error::other),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

fn save(path: &Path, list: &[Calendar]) -> io::Result<()> {
    // Un archivo que no se puede leer no se pisa sin dejar copia.
    if load(path).is_err() {
        std::fs::copy(path, path.with_extension("bad"))?;
    }
    let data = crypt(&serde_json::to_vec(list).map_err(io::Error::other)?, true)?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(tmp, path)
}

fn change(store: &mut Store, edit: impl FnOnce(&mut Vec<Calendar>)) -> io::Result<()> {
    // del disco: si al arrancar no se pudo leer, guardar lo de memoria borraría los demás
    let mut list = match load(&store.path) {
        Ok(list) => list,
        // `Other` es contenido ilegible; un fallo de lectura no debe terminar pisando el archivo
        Err(e) if e.kind() == io::ErrorKind::Other => store.list.clone(),
        Err(e) => return Err(e),
    };
    edit(&mut list);
    save(&store.path, &list)?;
    store.list = list;
    Ok(())
}

fn merge(list: &mut Vec<Calendar>, new: Calendar) {
    match list.iter_mut().find(|c| c.url == new.url) {
        Some(old) => *old = new,
        None => list.push(new),
    }
}

// Pasa la clave `calendar` de user.json al archivo cifrado; solo la borra si quedó guardada.
fn migrate(store: &mut Store, user_json: &Path) -> io::Result<()> {
    let Ok(text) = std::fs::read_to_string(user_json) else { return Ok(()) };
    let Ok(serde_json::Value::Object(mut user)) = serde_json::from_str(&text) else { return Ok(()) };
    let Some(value) = user.remove("calendar") else { return Ok(()) };
    let urls = match value {
        serde_json::Value::Array(a) => a,
        one => vec![one],
    };
    let urls: Vec<String> = urls.iter().filter_map(|v| v.as_str().and_then(link)).collect();
    if urls.is_empty() {
        return Ok(());
    }
    change(store, |list| {
        for url in urls {
            if !list.iter().any(|c| c.url == url) {
                list.push(Calendar { name: name_of(&url, ""), url });
            }
        }
    })?;
    std::fs::write(user_json, serde_json::to_string_pretty(&user).map_err(io::Error::other)?)
}

pub fn init(state_dir: &Path) {
    let mut store = STORE.lock().unwrap();
    store.path = state_dir.join("calendars.dat");
    store.list = load(&store.path).unwrap_or_default();
}

pub fn migrate_user_json(user_json: &Path) -> io::Result<()> {
    let mut store = STORE.lock().unwrap();
    if store.path.as_os_str().is_empty() {
        return Ok(());
    }
    migrate(&mut store, user_json)
}

pub fn list() -> Vec<Calendar> {
    STORE.lock().unwrap().list.clone()
}

pub fn add(calendar: Calendar) -> io::Result<()> {
    change(&mut STORE.lock().unwrap(), |list| merge(list, calendar))
}

pub fn remove(index: usize) -> io::Result<()> {
    change(&mut STORE.lock().unwrap(), |list| {
        if index < list.len() {
            list.remove(index);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ICS: &str = "BEGIN:VCALENDAR\r\nX-WR-CALNAME:Trabajo\r\nBEGIN:VEVENT\r\nDTSTART:20261108T100000\r\nSUMMARY:a\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nDTSTART:20261109T100000\r\nSUMMARY:b\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    #[test]
    fn a_pasted_text_is_checked_before_it_is_accepted() {
        for bad in ["", "hola", "http://a.com/x.ics", "file:///c:/x.ics", "https://a.com/x y", "https://", "ñ"] {
            assert_eq!(check(bad, |_| panic!("no se pide")), Err(Problem::NotALink), "{bad}");
        }
        assert_eq!(check("https://a.com/x", |_| None), Err(Problem::Unreachable));
        assert_eq!(check("https://a.com/x", |_| Some("<html>login</html>".into())), Err(Problem::NotACalendar));
        let (calendar, count) = check("  webcal://p1.icloud.com/x  ", |u| (u == "https://p1.icloud.com/x").then(|| ICS.into())).unwrap();
        assert_eq!((calendar.name.as_str(), count), ("Trabajo", 2));
        assert_eq!(name_of("https://calendar.google.com/a", ""), "Google");
        assert_eq!(name_of("https://notgoogle.com/a", ""), "notgoogle.com");
    }

    #[test]
    fn links_are_stored_encrypted_and_the_user_json_key_is_migrated() {
        let dir = std::env::temp_dir().join(format!("winarchy-calendars-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let user = dir.join("user.json");
        std::fs::write(&user, r#"{"calendar":["https://calendar.google.com/secreto/basic.ics","nada"],"clocks":[]}"#).unwrap();
        let mut store = Store { path: dir.join("calendars.dat"), list: Vec::new() };
        migrate(&mut store, &user).unwrap();
        assert_eq!(std::fs::read_to_string(&user).unwrap().replace(char::is_whitespace, ""), r#"{"clocks":[]}"#);
        let raw = std::fs::read(&store.path).unwrap();
        assert!(!raw.windows(7).any(|w| w == b"secreto"), "la URL no queda en texto plano");
        assert_eq!(load(&store.path).unwrap(), store.list);
        assert_eq!(store.list.len(), 1);
        store.list.clear();
        change(&mut store, |l| l.push(Calendar { name: "otro".into(), url: "https://a.com/x".into() })).unwrap();
        assert_eq!(store.list.len(), 2, "lo guardado no se pierde si la memoria quedó vacía");
        std::fs::write(&store.path, b"roto").unwrap();
        change(&mut store, |l| l.clear()).unwrap();
        assert_eq!(std::fs::read(dir.join("calendars.bad")).unwrap(), b"roto");
        assert!(load(&store.path).unwrap().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
