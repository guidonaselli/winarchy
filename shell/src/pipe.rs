use serde::Deserialize;
use serde_json::{json, Value};
use std::io::Write;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile, FILE_FLAGS_AND_ATTRIBUTES, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::*;

const VERSION: u32 = 1;

pub fn pipe_name(session_id: u32) -> String {
    format!(r"\\.\pipe\winarchy-shell-{session_id}")
}

#[derive(Deserialize)]
struct Request {
    v: u32,
    id: Value,
    cmd: String,
    #[serde(default)]
    params: Value,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Island {
    pub title: String,
    pub detail: String,
    pub progress: Option<f64>,
    pub expires: Option<std::time::Instant>,
}

impl Island {
    pub fn expired(&self, now: std::time::Instant) -> bool {
        self.expires.is_some_and(|at| now >= at)
    }
}

pub static ISLAND: std::sync::Mutex<Option<Island>> = std::sync::Mutex::new(None);

// Ventanas del conmutador de Alt+Tab (hwnd) y la seleccionada; las ordena AHK, la shell solo las dibuja.
pub static SWITCHER: std::sync::Mutex<(Vec<isize>, usize)> = std::sync::Mutex::new((Vec::new(), 0));

const MAX_SWITCHER: usize = 64;
const MAX_TTL_MS: u64 = 60_000;

fn switcher_from(params: &Value) -> Option<(Vec<isize>, usize)> {
    let wins = params.get("windows")?.as_array()?;
    if wins.is_empty() || wins.len() > MAX_SWITCHER {
        return None;
    }
    let wins = wins.iter().map(|v| v.as_i64().filter(|h| *h > 0).map(|h| h as isize)).collect::<Option<Vec<_>>>()?;
    let index = usize::try_from(params.get("index")?.as_u64()?).ok().filter(|i| *i < wins.len())?;
    Some((wins, index))
}

const MAX_TEXT: usize = 120;

// Solo campos estructurados y acotados: el cliente nunca dibuja UI arbitraria.
fn island_from(params: &Value) -> Result<Island, &'static str> {
    let text = |k: &str| match params.get(k) {
        None => Ok(String::new()),
        Some(Value::String(s)) if s.chars().count() <= MAX_TEXT => Ok(s.clone()),
        _ => Err("bad field"),
    };
    let progress = match params.get("progress") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(p) if (0.0..=1.0).contains(&p) => Some(p),
            _ => return Err("bad field"),
        },
    };
    // la duración la lleva la shell: quien presenta puede reiniciarse antes de poder descartarla
    let expires = match params.get("ttl_ms") {
        None => None,
        Some(v) => match v.as_u64() {
            Some(ms) if (1..=MAX_TTL_MS).contains(&ms) => Some(std::time::Instant::now() + std::time::Duration::from_millis(ms)),
            _ => return Err("bad field"),
        },
    };
    Ok(Island { title: text("title")?, detail: text("detail")?, progress, expires })
}

pub enum Command {
    Reload,
    Quit,
    Restart,
    ReturnToExplorer,
    Redraw,
    Expand,
    Tray,
    Start,
    TrayDismiss,
    ToggleDesktop,
    ToggleClock,
    Notifications,
    DockFocus,
    DockPin(usize),
    SwitcherShow,
    SwitcherHide,
    FocusWindow(isize),
}

// Un cliente por vez; el hilo de UI recibe Reload/Quit por `dispatch`, nunca bloquea acá.
pub fn serve(session_id: u32, dispatch: impl Fn(Command) + Send + 'static) {
    std::thread::spawn(move || unsafe {
        let name = pipe_name(session_id).encode_utf16().chain(std::iter::once(0)).collect::<Vec<_>>();
        // Solo el dueño del proceso (el usuario) puede abrir la tubería.
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let ok = ConvertStringSecurityDescriptorToSecurityDescriptorW(w!("D:P(A;;GA;;;OW)"), SDDL_REVISION_1, &mut sd, None);
        if ok.is_err() {
            return;
        }
        let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
        loop {
            let h = CreateNamedPipeW(
                PCWSTR(name.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(PIPE_ACCESS_DUPLEX.0),
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                4096,
                4096,
                0,
                Some(&sa),
            );
            if h.is_invalid() {
                return;
            }
            if ConnectNamedPipe(h, None).is_ok() || GetLastError() == ERROR_PIPE_CONNECTED {
                session(h, &dispatch);
            }
            let _ = DisconnectNamedPipe(h);
            let _ = CloseHandle(h);
        }
    });
}

unsafe fn session(h: HANDLE, dispatch: &impl Fn(Command)) {
    let mut pending = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        let mut n = 0u32;
        if ReadFile(h, Some(&mut buf), Some(&mut n), None).is_err() || n == 0 {
            return;
        }
        pending.extend_from_slice(&buf[..n as usize]);
        while let Some(i) = pending.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = pending.drain(..=i).collect();
            let mut reply = handle(&line, dispatch).to_string().into_bytes();
            reply.write_all(b"\n").ok();
            let mut w = 0u32;
            if WriteFile(h, Some(&reply), Some(&mut w), None).is_err() {
                return;
            }
        }
        if pending.len() > 64 * 1024 {
            return;
        }
    }
}

fn handle(line: &[u8], dispatch: &impl Fn(Command)) -> Value {
    let Ok(req) = serde_json::from_slice::<Request>(line) else {
        return json!({"v": VERSION, "id": null, "ok": false, "error": "bad request"});
    };
    let ok = |extra: Value| {
        let mut r = json!({"v": VERSION, "id": req.id, "ok": true});
        if let (Some(r), Some(e)) = (r.as_object_mut(), extra.as_object()) {
            r.extend(e.clone());
        }
        r
    };
    if req.v != VERSION {
        return json!({"v": VERSION, "id": req.id, "ok": false, "error": "unsupported version"});
    }
    match req.cmd.as_str() {
        "ping" => ok(json!({"pong": true})),
        "version" => ok(json!({"shell": env!("CARGO_PKG_VERSION")})),
        "hello" => ok(json!({"shell": env!("CARGO_PKG_VERSION"), "caps": ["island", "assistant"]})),
        "island.present" | "island.update" => match island_from(&req.params) {
            Ok(i) => {
                *ISLAND.lock().unwrap() = Some(i);
                dispatch(Command::Redraw);
                ok(json!({}))
            }
            Err(e) => json!({"v": VERSION, "id": req.id, "ok": false, "error": e}),
        },
        // El asistente (proceso aparte) publica su estado; la isla solo lo dibuja.
        "assistant.state" => match req.params["state"].as_str().and_then(crate::spirit::Assist::parse) {
            Some(a) => {
                crate::spirit::set(a);
                dispatch(Command::Redraw);
                ok(json!({}))
            }
            None => json!({"v": VERSION, "id": req.id, "ok": false, "error": "bad state"}),
        },
        "island.expand" => {
            dispatch(Command::Expand);
            ok(json!({}))
        }
        "dock.focus" => {
            dispatch(Command::DockFocus);
            ok(json!({}))
        }
        "dock.pin" => match req.params["n"].as_u64().filter(|n| (1..=9).contains(n)) {
            Some(n) => {
                dispatch(Command::DockPin(n as usize));
                ok(json!({}))
            }
            None => json!({"v": VERSION, "id": req.id, "ok": false, "error": "bad n"}),
        },
        "notifications.recent" => {
            dispatch(Command::Notifications);
            ok(json!({}))
        }
        "start.toggle" => {
            dispatch(Command::Start);
            ok(json!({}))
        }
        "switcher.show" => match switcher_from(&req.params) {
            Some(state) => {
                *SWITCHER.lock().unwrap() = state;
                dispatch(Command::SwitcherShow);
                ok(json!({}))
            }
            None => json!({"v": VERSION, "id": req.id, "ok": false, "error": "bad switcher"}),
        },
        "switcher.hide" => {
            dispatch(Command::SwitcherHide);
            ok(json!({}))
        }
        "window.focus" => match req.params["hwnd"].as_i64().filter(|h| *h > 0) {
            Some(h) => {
                dispatch(Command::FocusWindow(h as isize));
                ok(json!({}))
            }
            None => json!({"v": VERSION, "id": req.id, "ok": false, "error": "bad hwnd"}),
        },
        "dock.tray" => {
            dispatch(Command::Tray);
            ok(json!({}))
        }
        "dock.tray.dismiss" => {
            dispatch(Command::TrayDismiss);
            ok(json!({}))
        }
        "clock.toggle" => {
            dispatch(Command::ToggleClock);
            ok(json!({}))
        }
        "desktop.toggle" => {
            dispatch(Command::ToggleDesktop);
            ok(json!({}))
        }
        "island.dismiss" => {
            *ISLAND.lock().unwrap() = None;
            dispatch(Command::Redraw);
            ok(json!({}))
        }
        // Sin UI de confirmación todavía: se deniega siempre.
        "confirm.request" | "capture.request" => ok(json!({"result": "denied"})),
        "reload" => {
            dispatch(Command::Reload);
            ok(json!({}))
        }
        "quit" => {
            dispatch(Command::Quit);
            ok(json!({}))
        }
        "restart" => {
            dispatch(Command::Restart);
            ok(json!({}))
        }
        "return" => {
            dispatch(Command::ReturnToExplorer);
            ok(json!({}))
        }
        other => json!({"v": VERSION, "id": req.id, "ok": false, "error": format!("unknown command {other}")}),
    }
}

/// Turno de las pruebas que escriben o pintan el estado global de la isla.
#[cfg(test)]
pub static TEST_GLOBALS: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipe_names_are_scoped_to_the_windows_session() {
        assert_eq!(pipe_name(1), r"\\.\pipe\winarchy-shell-1");
        assert_eq!(pipe_name(42), r"\\.\pipe\winarchy-shell-42");
        assert_ne!(pipe_name(1), pipe_name(42));
    }

    #[test]
    fn dock_focus_dispatches_and_acknowledges_request() {
        let called = std::cell::Cell::new(0);
        let response = handle(br#"{"v":1,"id":7,"cmd":"dock.focus"}"#, &|command| {
            assert!(matches!(command, Command::DockFocus));
            called.set(called.get() + 1);
        });
        assert_eq!(called.get(), 1);
        assert_eq!(response, json!({"v": 1, "id": 7, "ok": true}));
    }

    #[test]
    fn restart_dispatches_without_changing_quit_semantics() {
        let commands = std::cell::RefCell::new(Vec::new());
        let dispatch = |command| commands.borrow_mut().push(match command {
            Command::Restart => "restart",
            Command::Quit => "quit",
            Command::ReturnToExplorer => "return",
            _ => "other",
        });
        handle(br#"{"v":1,"id":1,"cmd":"restart"}"#, &dispatch);
        handle(br#"{"v":1,"id":2,"cmd":"quit"}"#, &dispatch);
        handle(br#"{"v":1,"id":3,"cmd":"return"}"#, &dispatch);
        assert_eq!(*commands.borrow(), ["restart", "quit", "return"]);
    }

    #[test]
    fn answers_ping_and_rejects_garbage() {
        let r = handle(br#"{"v":1,"id":7,"cmd":"ping"}"#, &|_| {});
        assert_eq!(r["ok"], true);
        assert_eq!(r["id"], 7);
        assert_eq!(handle(b"nope", &|_| {})["ok"], false);
        assert_eq!(handle(br#"{"v":2,"id":1,"cmd":"ping"}"#, &|_| {})["ok"], false);
        assert_eq!(handle(br#"{"v":1,"id":1,"cmd":"zzz"}"#, &|_| {})["ok"], false);
    }

    #[test]
    fn an_island_with_a_time_to_live_expires_without_a_dismiss() {
        let island = island_from(&json!({"title": "hi", "ttl_ms": 6000})).unwrap();
        let due = island.expires.unwrap();
        assert!(!island.expired(due - std::time::Duration::from_millis(1)));
        assert!(island.expired(due));
        assert!(island_from(&json!({"title": "hi"})).unwrap().expires.is_none());
        for bad in [json!({"ttl_ms": 0}), json!({"ttl_ms": 60001}), json!({"ttl_ms": "6000"})] {
            assert!(island_from(&bad).is_err());
        }
    }

    #[test]
    fn island_validates_fields_and_confirm_denies() {
        let _turn = TEST_GLOBALS.lock().unwrap_or_else(|e| e.into_inner());
        let r = handle(br#"{"v":1,"id":1,"cmd":"island.present","params":{"title":"hi","progress":0.5}}"#, &|_| {});
        assert_eq!(r["ok"], true);
        assert_eq!(ISLAND.lock().unwrap().as_ref().unwrap().title, "hi");
        assert_eq!(handle(br#"{"v":1,"id":1,"cmd":"island.update","params":{"progress":2}}"#, &|_| {})["ok"], false);
        assert_eq!(handle(br#"{"v":1,"id":1,"cmd":"island.dismiss"}"#, &|_| {})["ok"], true);
        assert!(ISLAND.lock().unwrap().is_none());
        assert_eq!(handle(br#"{"v":1,"id":1,"cmd":"assistant.state","params":{"state":"thinking"}}"#, &|_| {})["ok"], true);
        assert_eq!(crate::spirit::current().0, crate::spirit::Assist::Thinking);
        assert_eq!(handle(br#"{"v":1,"id":1,"cmd":"assistant.state","params":{"state":"dancing"}}"#, &|_| {})["ok"], false);
        handle(br#"{"v":1,"id":1,"cmd":"assistant.state","params":{"state":"idle"}}"#, &|_| {});
        assert_eq!(crate::spirit::current().0, crate::spirit::Assist::Idle);
        assert_eq!(handle(br#"{"v":1,"id":1,"cmd":"confirm.request"}"#, &|_| {})["result"], "denied");
        let called = std::cell::Cell::new(false);
        assert_eq!(handle(br#"{"v":1,"id":1,"cmd":"dock.tray"}"#, &|c| { assert!(matches!(c, Command::Tray)); called.set(true); })["ok"], true);
        assert_eq!(handle(br#"{"v":1,"id":1,"cmd":"switcher.show","params":{"windows":[10,20,30],"index":2}}"#, &|c| assert!(matches!(c, Command::SwitcherShow)))["ok"], true);
        assert_eq!(*SWITCHER.lock().unwrap(), (vec![10, 20, 30], 2));
        for bad in [r#"{"windows":[],"index":0}"#, r#"{"windows":[1,2],"index":2}"#, r#"{"windows":[1,"x"],"index":0}"#, r#"{"windows":[-5],"index":0}"#, r#"{"index":0}"#] {
            let req = format!(r#"{{"v":1,"id":1,"cmd":"switcher.show","params":{bad}}}"#);
            assert_eq!(handle(req.as_bytes(), &|_| panic!("dispatched"))["ok"], false);
        }
        assert_eq!(handle(br#"{"v":1,"id":1,"cmd":"start.toggle"}"#, &|c| assert!(matches!(c, Command::Start)))["ok"], true);
        assert!(called.get());
        called.set(false);
        assert_eq!(handle(br#"{"v":1,"id":1,"cmd":"dock.tray.dismiss"}"#, &|c| { assert!(matches!(c, Command::TrayDismiss)); called.set(true); })["ok"], true);
        assert_eq!(handle(br#"{"v":1,"id":1,"cmd":"notifications.recent"}"#, &|c| assert!(matches!(c, Command::Notifications)))["ok"], true);
        assert_eq!(handle(br#"{"v":1,"id":1,"cmd":"clock.toggle"}"#, &|c| assert!(matches!(c, Command::ToggleClock)))["ok"], true);
        assert_eq!(handle(br#"{"v":1,"id":1,"cmd":"desktop.toggle"}"#, &|c| assert!(matches!(c, Command::ToggleDesktop)))["ok"], true);
        assert!(called.get());
    }

    #[test]
    fn window_focus_validates_the_handle_and_dispatches_it() {
        let got = std::cell::Cell::new(0);
        let focus = |line: &[u8]| handle(line, &|c| if let Command::FocusWindow(h) = c { got.set(h) });
        assert_eq!(focus(br#"{"v":1,"id":1,"cmd":"window.focus","params":{"hwnd":42}}"#)["ok"], true);
        assert_eq!(got.get(), 42);
        assert_eq!(focus(br#"{"v":1,"id":1,"cmd":"window.focus","params":{"hwnd":0}}"#)["ok"], false);
    }

    #[test]
    fn dock_pin_validates_the_slot_and_dispatches_it() {
        let got = std::cell::Cell::new(0);
        let r = handle(br#"{"v":1,"id":1,"cmd":"dock.pin","params":{"n":3}}"#, &|c| if let Command::DockPin(n) = c { got.set(n) });
        assert_eq!((r["ok"].as_bool(), got.get()), (Some(true), 3));
        assert_eq!(handle(br#"{"v":1,"id":1,"cmd":"dock.pin","params":{"n":0}}"#, &|_| {})["ok"], false);
        assert_eq!(handle(br#"{"v":1,"id":1,"cmd":"dock.pin","params":{"n":10}}"#, &|_| {})["ok"], false);
        assert_eq!(handle(br#"{"v":1,"id":1,"cmd":"dock.pin"}"#, &|_| {})["ok"], false);
    }
}
