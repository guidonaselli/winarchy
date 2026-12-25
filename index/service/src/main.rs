#![cfg(windows)]
//! winarchy-index.exe: el índice de archivos como servicio de Windows. Solo lee los discos y contesta búsquedas.
mod pipe;
mod search;
mod volumes;

use fmf_runtime::engine::{Engine, EngineConfig, EngineEvent};
use index_client::channel::Event;
use index_client::{Fault, Health, PIPE, Reply, Request, ask};
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use windows_service::service::{ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::{define_windows_service, service_dispatcher};

const SERVICE: &str = "WinarchyIndex";
const VOLUMES_EVERY: Duration = Duration::from_secs(30);
// un disco que falla se vuelve a intentar cada 10 min, o apenas reaparece
const RETRY_TURNS: u32 = 20;
const LOG_MAX: u64 = 1024 * 1024;
const STOP_HINT: Duration = Duration::from_secs(60);

static SID: OnceLock<String> = OnceLock::new();

type Outcome<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args[..] {
        ["service", sid] => {
            let _ = SID.set(sid.to_owned());
            service_dispatcher::start(SERVICE, ffi_service_main).map_err(Into::into)
        }
        ["status"] => status(),
        ["run", sid, pipe, dir, ref volumes @ ..] => run(sid, pipe, dir, volumes),
        _ => Err("winarchy-index service <SID> | status | run <SID> <pipe> <dir> [C: D: ...]".into()),
    };
    if let Err(e) = done {
        eprintln!("winarchy-index: {e}");
        std::process::exit(1);
    }
}

fn status() -> Outcome<()> {
    match ask(&Request::Status, Duration::from_secs(2)) {
        Ok(Reply::Status(volumes)) => {
            for v in volumes {
                let health = match v.health {
                    Health::Ready => "ready",
                    Health::Reading => "reading",
                    Health::Failed => "failed",
                };
                println!("{}\t{health}\t{}", v.label, v.entries);
            }
            Ok(())
        }
        Ok(_) => Err("version".into()),
        Err(Fault::Missing) => Err("missing".into()),
        Err(Fault::Late) => Err("late".into()),
        Err(Fault::Untrusted) => Err("untrusted".into()),
        Err(Fault::Io(e)) => Err(e.into()),
    }
}

// Para probar sin instalar nada: hasta que se cierre la entrada.
fn run(sid: &str, pipe: &str, dir: &str, volumes: &[&str]) -> Outcome<()> {
    tracing_subscriber::fmt().with_writer(std::io::stderr).init();
    let stop = Arc::new(Event::new()?);
    let on_eof = stop.clone();
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        on_eof.set();
    });
    let only = (!volumes.is_empty()).then(|| volumes.iter().map(|v| (*v).to_owned()).collect());
    let options = Options { sid: sid.to_owned(), pipe: pipe.to_owned(), dir: dir.into(), only, system: false, log: None };
    serve(&options, &stop, || println!("serving"), || println!("stopping"))
}

struct Options {
    sid: String,
    pipe: String,
    dir: PathBuf,
    only: Option<Vec<String>>,
    system: bool,
    log: Option<PathBuf>,
}

// Solo lectura y escritura para el usuario: con más podría crear otra instancia y contestar en lugar del servicio.
pub fn pipe_sddl(sid: &str, system: bool) -> String {
    let owner = if system { "O:SYG:SYD:P(A;;GA;;;SY)" } else { "D:P(A;;GA;;;OW)" };
    format!("{owner}(A;;{:#x};;;{sid})", index_client::CLIENT_ACCESS)
}

fn serve(options: &Options, stop: &Arc<Event>, on_ready: impl FnOnce(), on_stopping: impl FnOnce()) -> Outcome<()> {
    let engine = Engine::new(EngineConfig { index_dir: options.dir.clone() })?;
    engine.set_event_sink(Some(Arc::new(|event: &EngineEvent| match event {
        EngineEvent::VolumeReady { volume, entries } => tracing::info!(volume, entries, "ready"),
        EngineEvent::RescanStarted { volume } => tracing::info!(volume, "reading again"),
        EngineEvent::VolumeFailed { volume, message } => tracing::warn!(volume, message, "failed"),
        _ => {}
    })));
    let of = engine.clone();
    let handler: pipe::Handler = Arc::new(move |request| search::answer(&of, request));
    let workers = pipe::serve(&options.pipe, &pipe_sddl(&options.sid, options.system), stop, &handler)?;
    on_ready();
    let (mut before, mut turn) = (Vec::new(), 0u32);
    loop {
        let volumes = options.only.clone().unwrap_or_else(volumes::internal);
        let due = due(&volumes, &before, turn);
        match engine.index_start(&due) {
            Ok(_) => (before, turn) = (volumes, turn.wrapping_add(1)),
            // un disco que se fue en el medio frena a todos: se vuelve a pedir en la próxima vuelta
            Err(e) => tracing::warn!(error = %e, "volumes"),
        }
        if let Some(log) = &options.log
            && log.metadata().is_ok_and(|m| m.len() > LOG_MAX)
        {
            empty(log);
        }
        if stop.wait(VOLUMES_EVERY) {
            break;
        }
    }
    on_stopping();
    for w in workers {
        let _ = w.join();
    }
    // cada disco guarda su foto al terminar
    engine.shutdown();
    tracing::info!("stopped");
    Ok(())
}

// index_start vuelve a intentar los que ya conoce y fallaron, así que no se le nombran en cada vuelta.
fn due(volumes: &[String], before: &[String], turn: u32) -> Vec<String> {
    volumes.iter().filter(|v| turn.is_multiple_of(RETRY_TURNS) || !before.contains(v)).cloned().collect()
}

define_windows_service!(ffi_service_main, service_main);

fn service_main(_: Vec<OsString>) {
    let Ok(stop) = Event::new().map(Arc::new) else { return };
    let on_stop = stop.clone();
    let handler = move |control| match control {
        ServiceControl::Stop | ServiceControl::Preshutdown => {
            on_stop.set();
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let Ok(handle) = service_control_handler::register(SERVICE, handler) else { return };
    let tell = |state, exit| {
        let running = state == ServiceState::Running;
        let _ = handle.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: if running { ServiceControlAccept::STOP | ServiceControlAccept::PRESHUTDOWN } else { ServiceControlAccept::empty() },
            exit_code: ServiceExitCode::Win32(exit),
            checkpoint: 0,
            wait_hint: if running || state == ServiceState::Stopped { Duration::ZERO } else { STOP_HINT },
            process_id: None,
        });
    };
    tell(ServiceState::StartPending, 0);
    let served = installed(&stop, || tell(ServiceState::Running, 0), || tell(ServiceState::StopPending, 0));
    if let Err(e) = &served {
        tracing::error!(error = %e, "the service cannot run");
    }
    tell(ServiceState::Stopped, u32::from(served.is_err()));
}

// Windows corre los servicios a velocidad de ahorro, y ahí una búsqueda tarda el doble.
fn full_speed() {
    use windows_sys::Win32::System::Threading::*;
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: 0,
    };
    unsafe { SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, (&raw const state).cast(), size_of_val(&state) as u32) };
}

fn installed(stop: &Arc<Event>, on_ready: impl FnOnce(), on_stopping: impl FnOnce()) -> Outcome<()> {
    full_speed();
    let sid = SID.get().ok_or("no user")?.clone();
    let dir = std::env::current_exe()?.parent().ok_or("no folder")?.join("data");
    create_private(&dir)?;
    let path = dir.join("index.log");
    let log = OpenOptions::new().create(true).append(true).open(&path)?;
    let _ = tracing_subscriber::fmt().with_ansi(false).with_writer(Mutex::new(log)).try_init();
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "starting");
    let options = Options { sid, pipe: PIPE.into(), dir, only: None, system: true, log: Some(path) };
    serve(&options, stop, on_ready, on_stopping)
}

// El que escribe abre para agregar, y así Windows no le deja recortar: hace falta otro.
fn empty(log: &Path) {
    let _ = OpenOptions::new().write(true).truncate(true).open(log);
}

// Los nombres de todos los archivos quedan ahí: ni siquiera se listan sin ser administrador.
fn create_private(dir: &Path) -> Outcome<()> {
    let descriptor = pipe::Descriptor::new("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)")?;
    let path = pipe::wide(dir.to_str().ok_or("folder name")?);
    let made = unsafe { windows_sys::Win32::Storage::FileSystem::CreateDirectoryW(path.as_ptr(), &descriptor.attributes()) } != 0;
    if made || dir.is_dir() { Ok(()) } else { Err(std::io::Error::last_os_error().into()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_disk_that_fails_is_not_read_again_on_every_turn() {
        let named = |labels: &[&str]| labels.iter().map(|l| (*l).to_owned()).collect::<Vec<_>>();
        let (both, one) = (named(&["C:", "D:"]), named(&["C:"]));
        assert_eq!(due(&both, &[], 0), both);
        assert_eq!(due(&both, &both, 1), named(&[]));
        assert_eq!(due(&both, &one, 2), named(&["D:"]), "a disk that comes back is read at once");
        assert_eq!(due(&both, &both, RETRY_TURNS), both);
    }

    #[test]
    fn the_log_is_emptied_while_it_is_being_written() {
        let path = std::env::temp_dir().join(format!("wi-log-{}.log", std::process::id()));
        let mut writer = OpenOptions::new().create(true).append(true).open(&path).unwrap();
        writer.write_all(b"old").unwrap();
        empty(&path);
        writer.write_all(b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        std::fs::remove_file(&path).unwrap();
    }
}
