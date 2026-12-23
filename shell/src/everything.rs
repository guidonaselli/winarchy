// Cliente de Everything por WM_COPYDATA, en su propio hilo. Solo importa el último pedido: uno nuevo descarta al anterior.
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

const ENGINE: PCWSTR = w!("EVERYTHING_TASKBAR_NOTIFICATION");
const IPC: u32 = WM_USER;
const IS_DB_LOADED: usize = 401;
const COPYDATA_QUERY2W: usize = 18;
const NAME_AND_PATH: u32 = 1 | 2;
const SORT_NEWEST: u32 = 14;
const IS_FOLDER: u32 = 1;
const WM_ASK: u32 = WM_APP + 1;
const WM_NEXT: u32 = WM_APP + 2;
const T_LATE: usize = 1;
const LATE_MS: u32 = 1500;
const SEND_MS: u32 = 300;
const MAX: u32 = 60;
// con menos resultados que estos se busca también donde casi nunca hay un documento
const ENOUGH: usize = 5;
const NOISE: &str = r#" !"\AppData\" !"\ProgramData\" !"\node_modules\" !"\.git\" !"\$Recycle.Bin\" !"C:\Windows\" !"C:\Program Files" !"\target\debug\" !"\target\release\" !"\__pycache__\""#;

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub name: String,
    pub folder: String,
    pub is_folder: bool,
}

impl Found {
    pub fn path(&self) -> String {
        format!("{}{}{}", self.folder, if self.folder.is_empty() || self.folder.ends_with('\\') { "" } else { "\\" }, self.name)
    }
}

pub struct Answer {
    pub text: String,
    // None: Everything no corre, todavía carga su índice o no contestó
    pub found: Option<Vec<Found>>,
    // falso: lo que empieza igual ya está y viene más
    pub done: bool,
}

type Deliver = Box<dyn Fn(Answer) + Send>;

static ASKED: Mutex<Option<String>> = Mutex::new(None);
static WORKER: OnceLock<isize> = OnceLock::new();

pub fn start(deliver: Deliver) {
    std::thread::spawn(move || unsafe { run(deliver) });
}

pub fn ask(text: &str) {
    *ASKED.lock().unwrap() = Some(text.to_owned());
    if let Some(&h) = WORKER.get() {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), WM_ASK, WPARAM(0), LPARAM(0));
        }
    }
}

#[derive(Default)]
struct Worker {
    deliver: Option<Rc<dyn Fn(Answer)>>,
    text: String,
    stage: usize,
    // número del pedido en curso; 0 = ninguno
    id: u32,
    last_id: u32,
    found: Vec<Found>,
}

thread_local! {
    static STATE: RefCell<Worker> = RefCell::new(Worker::default());
}

unsafe fn run(deliver: Deliver) {
    // los íconos por tipo se cargan en este hilo
    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    let Ok(inst) = GetModuleHandleW(PCWSTR::null()) else { return };
    let class = w!("WinarchyShellFileSearch");
    RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: class, ..Default::default() });
    let Ok(h) = CreateWindowExW(WINDOW_EX_STYLE(0), class, PCWSTR::null(), WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, inst, None) else { return };
    STATE.with(|s| s.borrow_mut().deliver = Some(Rc::from(deliver as Box<dyn Fn(Answer)>)));
    let _ = WORKER.set(h.0 as isize);
    // un pedido pudo llegar antes de que existiera la ventana
    let _ = PostMessageW(h, WM_ASK, WPARAM(0), LPARAM(0));
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        DispatchMessageW(&msg);
    }
}

// Entre comillas nada de lo escrito es un operador de Everything.
fn quoted(text: &str) -> String {
    text.split_whitespace().map(|t| format!("\"{}\"", t.replace('"', ""))).filter(|t| t != "\"\"").collect::<Vec<_>>().join(" ")
}

// Lo que empieza igual va aparte: entre miles de coincidencias recientes, un nombre exacto pero viejo quedaría afuera.
fn search(text: &str, stage: usize) -> String {
    let words = quoted(text);
    match stage {
        0 => format!("startwith:\"{}\"{NOISE}", text.trim().replace('"', "")),
        1 => format!("{words}{NOISE}"),
        _ => words,
    }
}

fn request(reply: HWND, id: u32, search: &str) -> Vec<u8> {
    [reply.0 as usize as u32, id, 0, 0, MAX, NAME_AND_PATH, SORT_NEWEST]
        .iter()
        .flat_map(|n| n.to_le_bytes())
        .chain(search.encode_utf16().chain([0]).flat_map(u16::to_le_bytes))
        .collect()
}

// Lo manda otro proceso: todo desplazamiento y largo se comprueba.
fn parse(data: &[u8]) -> Option<Vec<Found>> {
    let word = |at: usize| Some(u32::from_le_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?));
    let text = |at: usize| {
        let len = word(at)? as usize;
        let start = at + 4;
        let bytes = data.get(start..start.checked_add(len.checked_mul(2)?)?)?;
        let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
        Some((String::from_utf16_lossy(&units), start + len * 2 + 2))
    };
    if word(12)? != NAME_AND_PATH {
        return None;
    }
    (0..word(4)?.min(MAX) as usize)
        .map(|i| {
            let (flags, at) = (word(20 + i * 8)?, word(24 + i * 8)? as usize);
            let (name, next) = text(at)?;
            Some(Found { name, folder: text(next)?.0, is_folder: flags & IS_FOLDER != 0 })
        })
        .collect()
}

unsafe fn deliver(reached: bool, done: bool) {
    let (to, answer) = STATE.with(|s| {
        let s = s.borrow();
        (s.deliver.clone(), Answer { text: s.text.clone(), found: reached.then(|| s.found.clone()), done })
    });
    // sin el estado tomado: quien recibe puede atender mensajes de esta misma ventana
    if let Some(to) = to {
        to(answer);
    }
}

unsafe fn finish(h: HWND, reached: bool) {
    let _ = KillTimer(h, T_LATE);
    STATE.with(|s| s.borrow_mut().id = 0);
    deliver(reached, true);
}

unsafe fn send(h: HWND) {
    let (id, text) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.last_id = s.last_id.wrapping_add(1).max(1);
        s.id = s.last_id;
        (s.id, search(&s.text, s.stage))
    });
    let data = request(h, id, &text);
    let copy = COPYDATASTRUCT { dwData: COPYDATA_QUERY2W, cbData: data.len() as u32, lpData: data.as_ptr() as *mut _ };
    let ask = |m: u32, wp: usize, lp: isize| {
        let engine = FindWindowW(ENGINE, PCWSTR::null()).ok()?;
        let mut result = 0usize;
        (SendMessageTimeoutW(engine, m, WPARAM(wp), LPARAM(lp), SMTO_ABORTIFHUNG, SEND_MS, Some(&mut result)).0 != 0 && result != 0).then_some(())
    };
    let sent = ask(IPC, IS_DB_LOADED, 0).and_then(|_| ask(WM_COPYDATA, h.0 as usize, &copy as *const _ as isize));
    // la respuesta puede haber llegado mientras se mandaba
    if STATE.with(|s| s.borrow().id) != id {
        return;
    }
    if sent.is_some() {
        SetTimer(h, T_LATE, LATE_MS, None);
    } else {
        finish(h, false);
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_ASK => {
            let Some(text) = ASKED.lock().unwrap().take() else { return LRESULT(0) };
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                (s.text, s.stage, s.id) = (text, 0, 0);
                s.found.clear();
            });
            if STATE.with(|s| quoted(&s.borrow().text).is_empty()) {
                finish(h, true);
            } else {
                send(h);
            }
        }
        WM_COPYDATA => {
            let copy = &*(lp.0 as *const COPYDATASTRUCT);
            if copy.lpData.is_null() || copy.dwData == 0 || STATE.with(|s| s.borrow().id as usize) != copy.dwData {
                return LRESULT(0);
            }
            let found = parse(std::slice::from_raw_parts(copy.lpData as *const u8, copy.cbData as usize)).unwrap_or_default();
            let done = STATE.with(|s| {
                let mut s = s.borrow_mut();
                for f in found {
                    if !s.found.contains(&f) {
                        s.found.push(f);
                    }
                }
                s.id = 0;
                s.stage += 1;
                // una sola letra está en casi todos los nombres: alcanza con los que empiezan con ella
                s.stage > 2 || s.stage == 2 && s.found.len() >= ENOUGH || s.stage == 1 && s.found.len() >= ENOUGH && s.text.trim().chars().count() == 1
            });
            let _ = KillTimer(h, T_LATE);
            // Everything espera a que esto vuelva: lo que sigue va por la cola
            let _ = PostMessageW(h, WM_NEXT, WPARAM(done as usize), LPARAM(copy.dwData as isize));
            return LRESULT(1);
        }
        WM_NEXT if STATE.with(|s| s.borrow().last_id as isize) == lp.0 => {
            if wp.0 != 0 {
                finish(h, true);
            } else {
                deliver(true, false);
                send(h);
            }
        }
        WM_NEXT => {}
        WM_TIMER if wp.0 == T_LATE => {
            if STATE.with(|s| s.borrow().id) != 0 {
                finish(h, false);
            }
        }
        _ => return DefWindowProcW(h, m, wp, lp),
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(rows: &[(&str, &str, u32)]) -> Vec<u8> {
        let mut head: Vec<u32> = vec![rows.len() as u32, rows.len() as u32, 0, NAME_AND_PATH, SORT_NEWEST];
        let mut body = Vec::new();
        for (name, folder, flags) in rows {
            head.extend([*flags, (20 + rows.len() * 8 + body.len()) as u32]);
            for text in [name, folder] {
                let units: Vec<u16> = text.encode_utf16().collect();
                body.extend((units.len() as u32).to_le_bytes());
                body.extend(units.iter().chain([&0]).flat_map(|u| u.to_le_bytes()));
            }
        }
        head.iter().flat_map(|n| n.to_le_bytes()).chain(body).collect()
    }

    #[test]
    fn a_reply_is_read_and_a_broken_one_never_reads_outside() {
        let data = reply(&[("año.txt", r"D:\Mis cosas", 0), ("D:", "", 1)]);
        let found = parse(&data).unwrap();
        assert_eq!((found[0].path().as_str(), found[0].is_folder), (r"D:\Mis cosas\año.txt", false));
        assert_eq!((found[1].path().as_str(), found[1].is_folder), ("D:", true));
        for len in 0..data.len() - 2 {
            assert_eq!(parse(&data[..len]), None, "cut at {len}");
        }
        for at in 0..data.len() {
            let mut bad = data.clone();
            bad[at] = 0xFF;
            let _ = parse(&bad);
        }
    }

    #[test]
    fn what_is_typed_never_becomes_an_operator() {
        assert_eq!(quoted(r#" plan "2026  !x|y "#), r#""plan" "2026" "!x|y""#);
        assert_eq!(quoted(r#" " "" "#), "");
        assert!(search("size:>1", 0).starts_with(r#"startwith:"size:>1" "#));
        assert_eq!(search("size:>1", 2), r#""size:>1""#);
    }

    // cargo test everything_answers -- --ignored --nocapture
    #[test]
    #[ignore = "needs Everything running with its index loaded"]
    fn everything_answers() {
        let (tx, rx) = std::sync::mpsc::channel();
        start(Box::new(move |a| tx.send(a).unwrap()));
        std::thread::sleep(std::time::Duration::from_millis(200));
        let mut times = Vec::new();
        for text in ["r", "re", "rea", "readme", "presupuesto", "informe 2026", "Cargo.toml", "año", "zzqqxx", "a", ".pdf", "winarchy", "foto", r"Winarchy\shell\src", "*.rs", "notepad.exe"] {
            let at = std::time::Instant::now();
            ask(text);
            let mut a = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
            let first = at.elapsed().as_secs_f32() * 1000.0;
            while !a.done {
                a = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
            }
            times.push(first);
            print!("all {:6.1} first ", at.elapsed().as_secs_f32() * 1000.0);
            let found = a.found.expect("Everything did not answer");
            assert_eq!(a.text, text);
            println!("{:6.1} ms {:3} {text:20} {:?}", times.last().unwrap(), found.len(), found.first().map(|f| &f.name));
        }
        times.sort_by(f32::total_cmp);
        println!("first results: p50 {:.0} ms, max {:.0} ms", times[times.len() / 2], times[times.len() - 1]);
        for text in ["p", "pr", "pre", "pres"] {
            ask(text);
        }
        let last = std::iter::from_fn(|| rx.recv_timeout(std::time::Duration::from_secs(1)).ok()).last().unwrap();
        assert_eq!(last.text, "pres");
    }
}
