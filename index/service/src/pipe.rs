// Cuatro instancias fijas de la tubería, un hilo cada una y un pedido por conexión.
use index_client::Reply;
use index_client::channel::{Channel, Event};
use std::io::{Error, Result};
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Pipes::*;

const INSTANCES: u32 = 4;
const BUFFER: u32 = 64 * 1024;
// por lado: un cliente que se cuelga ocupa su instancia este tiempo y nada más
const PATIENCE: Duration = Duration::from_secs(1);

pub type Handler = Arc<dyn Fn(&[u8]) -> Reply + Send + Sync>;

pub struct Descriptor(*mut core::ffi::c_void);

impl Descriptor {
    pub fn new(sddl: &str) -> Result<Self> {
        let mut sd = std::ptr::null_mut();
        let ok = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(wide(sddl).as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut()) };
        if ok == 0 { Err(Error::last_os_error()) } else { Ok(Self(sd)) }
    }

    pub fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: self.0, bInheritHandle: 0 }
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        unsafe { LocalFree(self.0) };
    }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

// Las cuatro existen antes de atender: si otro programa ya ocupó el nombre, falla acá y no a mitad de camino.
pub fn serve(name: &str, sddl: &str, stop: &Arc<Event>, handler: &Handler) -> Result<Vec<JoinHandle<()>>> {
    let descriptor = Descriptor::new(sddl)?;
    let attributes = descriptor.attributes();
    let path = wide(name);
    let pipes = (0..INSTANCES)
        .map(|i| {
            let first = if i == 0 { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
            let mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
            let h = unsafe { CreateNamedPipeW(path.as_ptr(), PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | first, mode, INSTANCES, BUFFER, BUFFER, 0, &attributes) };
            if h == INVALID_HANDLE_VALUE { Err(Error::last_os_error()) } else { Ok(unsafe { OwnedHandle::from_raw_handle(h) }) }
        })
        .collect::<Result<Vec<_>>>()?;
    pipes
        .into_iter()
        .map(|pipe| {
            let (stop, handler) = (stop.clone(), handler.clone());
            std::thread::Builder::new().name("index-pipe".into()).spawn(move || match Channel::new(pipe, Some(&stop)) {
                Ok(channel) => work(channel, &stop, &handler),
                Err(e) => tracing::error!(error = %e, "pipe worker lost"),
            })
        })
        .collect()
}

fn work(mut channel: Channel, stop: &Event, handler: &Handler) {
    loop {
        channel.deadline = None;
        let connected = channel.wait(|ov| unsafe { ConnectNamedPipe(channel.raw(), ov) });
        if stop.wait(Duration::ZERO) {
            return;
        }
        match connected.map_err(|e| e.raw_os_error().unwrap_or(0) as u32) {
            Ok(_) | Err(ERROR_PIPE_CONNECTED) => {
                let _ = exchange(&mut channel, handler);
            }
            // llegó y se fue antes de que lo atendieran
            Err(ERROR_NO_DATA) => {}
            Err(e) => {
                tracing::warn!(error = e, "pipe connect");
                stop.wait(Duration::from_millis(200));
            }
        }
        unsafe { DisconnectNamedPipe(channel.raw()) };
    }
}

fn exchange(channel: &mut Channel, handler: &Handler) -> Result<()> {
    channel.within(PATIENCE);
    let request = channel.receive(index_client::MAX_REQUEST)?;
    let reply = catch_unwind(AssertUnwindSafe(|| handler(&request))).unwrap_or_else(|_| {
        tracing::error!("a search panicked");
        Reply::Refused
    });
    channel.within(PATIENCE);
    channel.send(&reply.encode())?;
    // desconectar descarta lo que el cliente todavía no leyó: se espera a que cierre
    channel.read(&mut [0])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use index_client::{Fault, MAX_REPLY, Request, Row, ask_at};
    use std::fs::{File, OpenOptions};
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Instant;

    const MINE: &str = "D:P(A;;GA;;;OW)";
    static NEXT: AtomicU32 = AtomicU32::new(0);

    struct Running {
        name: String,
        stop: Arc<Event>,
        workers: Vec<JoinHandle<()>>,
    }

    impl Running {
        fn new(handler: impl Fn(&[u8]) -> Reply + Send + Sync + 'static) -> Self {
            let name = format!(r"\\.\pipe\winarchy-index-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
            let stop = Arc::new(Event::new().unwrap());
            let handler: Handler = Arc::new(handler);
            let workers = serve(&name, MINE, &stop, &handler).unwrap();
            Self { name, stop, workers }
        }

        fn ask(&self, ms: u64) -> std::result::Result<Reply, Fault> {
            ask_at(&self.name, false, &Request::Status, Duration::from_millis(ms))
        }

        // como un cliente de verdad: con las cuatro ocupadas, espera su turno
        fn raw(&self) -> File {
            loop {
                match OpenOptions::new().read(true).write(true).open(&self.name) {
                    Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                        assert_ne!(unsafe { WaitNamedPipeW(wide(&self.name).as_ptr(), 3000) }, 0, "never freed");
                    }
                    other => return other.unwrap(),
                }
            }
        }

        fn stop(self) -> Duration {
            let at = Instant::now();
            self.stop.set();
            for w in self.workers {
                w.join().unwrap();
            }
            at.elapsed()
        }
    }

    #[test]
    fn many_at_once_all_get_their_own_answer() {
        let s = Running::new(|r| match Request::decode(r) {
            Some(Request::Search { text, .. }) => Reply::Rows { rows: vec![Row { folder: vec![], name: text.encode_utf16().collect(), is_folder: false }], complete: true, unread: false },
            _ => Reply::Refused,
        });
        std::thread::scope(|t| {
            for i in 0..16 {
                let name = &s.name;
                t.spawn(move || {
                    for n in 0..100 {
                        let text = format!("{i}-{n}");
                        let request = Request::Search { text: text.clone(), folder: String::new(), limit: 1 };
                        let Reply::Rows { rows, .. } = ask_at(name, false, &request, Duration::from_secs(10)).unwrap() else { panic!() };
                        assert_eq!(rows[0].path().to_str(), Some(&*text));
                    }
                });
            }
        });
        assert!(s.stop() < PATIENCE);
    }

    #[test]
    fn a_full_reply_arrives_whole() {
        let row = Row { folder: vec![0x61; 1000], name: vec![0x62; 40], is_folder: false };
        let full = Reply::Rows { rows: vec![row; 500], complete: true, unread: false };
        let sent = full.clone();
        let s = Running::new(move |_| sent.clone());
        assert!(full.encode().len() > MAX_REPLY / 2);
        assert_eq!(s.ask(2000).unwrap(), full);
        s.stop();
    }

    #[test]
    fn hung_clients_are_dropped_and_the_next_one_is_served() {
        let s = Running::new(|_| Reply::NotCovered);
        let hung: Vec<File> = (0..INSTANCES).map(|_| s.raw()).collect();
        assert!(matches!(s.ask(200), Err(Fault::Late)));
        assert_eq!(s.ask(3000).unwrap(), Reply::NotCovered);
        drop(hung);
        // a mitad de una trama
        let mut half = s.raw();
        half.write_all(&[9, 0, 0, 0, 1]).unwrap();
        assert_eq!(s.ask(3000).unwrap(), Reply::NotCovered);
        s.stop();
    }

    #[test]
    fn garbage_closes_the_connection_and_a_panic_does_not_lose_the_worker() {
        let s = Running::new(|r| if r.is_empty() { panic!("on purpose") } else { Reply::NotCovered });
        for _ in 0..INSTANCES * 2 {
            let mut huge = s.raw();
            huge.write_all(&u32::MAX.to_le_bytes()).unwrap();
            assert!(!matches!(huge.read(&mut [0; 8]), Ok(n) if n > 0));
            let mut empty = s.raw();
            empty.write_all(&[0; 4]).unwrap();
            let mut len = [0; 4];
            empty.read_exact(&mut len).unwrap();
            // conectar y cerrar sin decir nada
            drop(s.raw());
        }
        assert_eq!(s.ask(3000).unwrap(), Reply::NotCovered);
        s.stop();
    }

    #[test]
    fn stopping_does_not_wait_for_a_silent_client() {
        let s = Running::new(|_| Reply::NotCovered);
        let _silent = s.raw();
        std::thread::sleep(Duration::from_millis(50));
        assert!(s.stop() < PATIENCE / 2);
    }

    #[test]
    fn a_taken_name_fails_at_start_and_a_foreign_service_is_not_trusted() {
        let s = Running::new(|_| Reply::NotCovered);
        let handler: Handler = Arc::new(|_| Reply::Refused);
        assert!(serve(&s.name, MINE, &s.stop, &handler).is_err());
        assert!(matches!(ask_at(&s.name, true, &Request::Status, Duration::from_secs(1)), Err(Fault::Untrusted)));
        s.stop();
        assert!(matches!(ask_at(r"\\.\pipe\winarchy-index-nobody", true, &Request::Status, Duration::from_secs(1)), Err(Fault::Missing)));
    }
}
