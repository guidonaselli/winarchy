#![cfg(windows)]
//! Cliente del índice de archivos: un pedido por conexión, con plazo, y solo contra un servicio de SYSTEM.
pub mod channel;
mod protocol;

pub use protocol::*;

use channel::Channel;
use std::io::{Error, ErrorKind};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
use windows_sys::Win32::Security::{IsWellKnownSid, OWNER_SECURITY_INFORMATION, WinLocalSystemSid};
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Pipes::WaitNamedPipeW;

pub const PIPE: &str = r"\\.\pipe\winarchy-index";
// lectura y escritura, sin FILE_CREATE_PIPE_INSTANCE: quien consulta no puede hacerse pasar por el servicio
pub const CLIENT_ACCESS: u32 = 0x0012_019B;

#[derive(Debug)]
pub enum Fault {
    // no está instalado, está detenido o este usuario no puede usarlo
    Missing,
    // no contestó a tiempo
    Late,
    // la tubería la abrió otro programa, o lo que contestó no se entiende
    Untrusted,
    Io(Error),
}

impl From<Error> for Fault {
    fn from(e: Error) -> Self {
        if e.kind() == ErrorKind::TimedOut { Self::Late } else { Self::Io(e) }
    }
}

pub fn ask(request: &Request, time: Duration) -> Result<Reply, Fault> {
    ask_at(PIPE, true, request, time)
}

// system: exigir que la tubería sea del servicio; falso solo contra una copia de prueba
pub fn ask_at(pipe: &str, system: bool, request: &Request, time: Duration) -> Result<Reply, Fault> {
    let body = request.encode();
    if body.len() > MAX_REQUEST {
        return Ok(Reply::Refused);
    }
    let deadline = Instant::now() + time;
    let handle = open(pipe, deadline)?;
    if system && !owned_by_system(&handle) {
        return Err(Fault::Untrusted);
    }
    let mut channel = Channel::new(handle, None)?;
    channel.deadline = Some(deadline);
    channel.send(&body)?;
    Reply::decode(&channel.receive(MAX_REPLY)?).ok_or(Fault::Untrusted)
}

fn open(pipe: &str, deadline: Instant) -> Result<OwnedHandle, Fault> {
    let name: Vec<u16> = pipe.encode_utf16().chain([0]).collect();
    loop {
        let flags = FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION;
        let h = unsafe { CreateFileW(name.as_ptr(), CLIENT_ACCESS, 0, std::ptr::null(), OPEN_EXISTING, flags, std::ptr::null_mut()) };
        if h != INVALID_HANDLE_VALUE {
            return Ok(unsafe { OwnedHandle::from_raw_handle(h) });
        }
        match unsafe { GetLastError() } {
            ERROR_PIPE_BUSY => {
                let left = deadline.saturating_duration_since(Instant::now()).as_millis() as u32;
                // 0 sería el plazo que eligió el servidor
                if left == 0 || unsafe { WaitNamedPipeW(name.as_ptr(), left) } == 0 && Instant::now() >= deadline {
                    return Err(Fault::Late);
                }
            }
            ERROR_FILE_NOT_FOUND | ERROR_ACCESS_DENIED => return Err(Fault::Missing),
            e => return Err(Fault::Io(Error::from_raw_os_error(e as i32))),
        }
    }
}

fn owned_by_system(pipe: &OwnedHandle) -> bool {
    let (mut owner, mut sd) = (std::ptr::null_mut(), std::ptr::null_mut());
    unsafe {
        let ok = GetSecurityInfo(
            pipe.as_raw_handle(),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut sd,
        ) == 0;
        let system = ok && !owner.is_null() && IsWellKnownSid(owner, WinLocalSystemSid) != 0;
        LocalFree(sd);
        system
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(text: &str, folder: &str) -> (Vec<String>, bool, f64) {
        let at = Instant::now();
        let request = Request::Search { text: text.into(), folder: folder.into(), limit: 60 };
        let Reply::Rows { rows, complete, .. } = ask(&request, Duration::from_secs(2)).unwrap() else { panic!("{text}: not covered") };
        (rows.iter().map(|r| r.path().to_string_lossy().into_owned()).collect(), complete, at.elapsed().as_secs_f64() * 1000.0)
    }

    // cargo test -p index-client --release installed -- --ignored --nocapture
    #[test]
    #[ignore = "needs the WinarchyIndex service running"]
    fn the_installed_service_answers() {
        let words = ["r", "re", "rea", "readme", "presupuesto", "informe 2026", "Cargo.toml", "año", "zzqqxx", "a", ".pdf", "winarchy", "foto", r"shell\src", "*.rs", "notepad.exe"];
        let mut times = Vec::new();
        for round in 0..20 {
            for text in words {
                let (rows, complete, ms) = find(text, "");
                times.push(ms);
                if round == 0 {
                    println!("{ms:6.1} ms {:3} {complete} {text:14} {:?}", rows.len(), rows.first());
                }
            }
        }
        times.sort_by(f64::total_cmp);
        let at = |p: usize| times[(times.len() - 1) * p / 100];
        println!("p50 {:.1} p95 {:.1} p99 {:.1} max {:.1} ms", at(50), at(95), at(99), at(100));

        // lo que se crea, se renombra y se borra se ve
        let dir = std::env::temp_dir().join(format!("winarchy-index-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let folder = dir.to_str().unwrap();
        let seen = |name: &str, want: bool| {
            let at = Instant::now();
            while find(name, folder).0.is_empty() == want {
                assert!(at.elapsed() < Duration::from_secs(5), "{name} {want}");
                std::thread::sleep(Duration::from_millis(10));
            }
            at.elapsed().as_millis()
        };
        let mut late: Vec<u128> = Vec::new();
        for i in 0..10 {
            let (a, b) = (format!("uno{i}.txt"), format!("dos{i}.txt"));
            std::fs::write(dir.join(&a), "x").unwrap();
            late.push(seen(&a, true));
            std::fs::rename(dir.join(&a), dir.join(&b)).unwrap();
            late.push(seen(&b, true));
            std::fs::remove_file(dir.join(&b)).unwrap();
            late.push(seen(&b, false));
        }
        std::fs::remove_dir(&dir).unwrap();
        println!("visible after (ms): {late:?}");
    }
}
