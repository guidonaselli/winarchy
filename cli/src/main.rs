// winarchy.exe: le pasa el comando al pwsh residente (module/Winarchy/Private/CliServer.cs) y, si no puede atenderlo, lo corre como winarchy.cmd.
use std::ffi::{c_void, OsString};
use std::fs::{File, OpenOptions};
use std::io::{IsTerminal, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::process::{exit, Command};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{LocalFree, ERROR_PIPE_BUSY, HANDLE};
use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
use windows_sys::Win32::Security::{
    EqualSid, GetTokenInformation, TokenElevation, TokenUser, OWNER_SECURITY_INFORMATION, TOKEN_ELEVATION, TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
use windows_sys::Win32::System::Console::{
    GetConsoleMode, GetConsoleOutputCP, GetConsoleScreenBufferInfo, SetConsoleCtrlHandler, SetConsoleMode,
    CONSOLE_SCREEN_BUFFER_INFO, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

// sube junto con CliServer.Protocol: con otra versión el servidor rechaza y se usa el camino de siempre
const PROTOCOL: u8 = 1;
const OUTPUT: u8 = 1;
const ACCEPTED: u8 = 2;
const EXIT: u8 = 3;
const UTF8: u32 = 65001;
// lo que tarda el servidor en quedar libre después de un comando
const BUSY_WAIT: Duration = Duration::from_millis(100);
// GetCurrentProcessToken()
const OWN_TOKEN: HANDLE = -4isize as HANDLE;

fn main() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let exe = std::env::current_exe().unwrap_or_default();
    let bin = exe.parent().unwrap_or(Path::new("."));
    let code = served(bin.parent().unwrap_or(bin), &args).unwrap_or_else(|| classic(bin, &args));
    exit(code)
}

// None: el comando no empezó y se puede correr de la otra forma
fn served(root: &Path, args: &[OsString]) -> Option<i32> {
    if elevated() {
        return None;
    }
    let mut pipe = connect()?;
    if !own_pipe(&pipe) {
        return None;
    }
    let tty = std::io::stdout().is_terminal();
    let (width, code_page) = console(tty);
    let color = tty && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty());
    let request = request(root.to_str()?, std::env::current_dir().ok()?.to_str()?, args, color, width, code_page)?;
    // lo que abra el comando ya no es hijo de esta terminal
    unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    pipe.write_all(&request).ok()?;
    if frame(&mut pipe).ok()?.0 != ACCEPTED {
        return None;
    }
    let mut out = std::io::stdout().lock();
    loop {
        match frame(&mut pipe) {
            // sin lector (`| head`) el comando igual termina, como con pwsh
            Ok((OUTPUT, data)) => drop(out.write_all(&data).and_then(|()| out.flush())),
            Ok((EXIT, code)) if code.len() == 4 => return Some(i32::from_le_bytes([code[0], code[1], code[2], code[3]])),
            _ => {
                eprintln!("  [XX] The Winarchy background process stopped before the command finished; it was not run again.");
                return Some(1);
            }
        }
    }
}

fn connect() -> Option<File> {
    let mut session = 0;
    unsafe { ProcessIdToSessionId(std::process::id(), &mut session) };
    let name = std::env::var("WINARCHY_TEST_PIPE").unwrap_or_else(|_| format!("winarchy-cli-{session}"));
    let path = format!(r"\\.\pipe\{name}");
    let start = Instant::now();
    loop {
        // SECURITY_IDENTIFICATION: quien haya creado la tubería no puede actuar como este usuario
        match OpenOptions::new().read(true).write(true).security_qos_flags(SECURITY_IDENTIFICATION).open(&path) {
            Ok(pipe) => return Some(pipe),
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && start.elapsed() < BUSY_WAIT => {
                std::thread::sleep(Duration::from_millis(1))
            }
            Err(_) => return None,
        }
    }
}

fn request(root: &str, cwd: &str, args: &[OsString], color: bool, width: u32, code_page: u32) -> Option<Vec<u8>> {
    let mut b = vec![PROTOCOL, color as u8];
    b.extend(width.to_le_bytes());
    b.extend(code_page.to_le_bytes());
    text(&mut b, root);
    text(&mut b, cwd);
    b.extend((args.len() as u32).to_le_bytes());
    for arg in args {
        text(&mut b, arg.to_str()?);
    }
    // cmd guarda la carpeta de cada disco en variables que empiezan con "="
    let vars: Vec<_> = std::env::vars_os().filter(|(k, _)| !k.to_string_lossy().starts_with('=')).collect();
    b.extend((vars.len() as u32).to_le_bytes());
    for (key, value) in &vars {
        text(&mut b, &key.to_string_lossy());
        text(&mut b, &value.to_string_lossy());
    }
    let mut message = (b.len() as u32).to_le_bytes().to_vec();
    message.extend(b);
    Some(message)
}

fn text(to: &mut Vec<u8>, s: &str) {
    to.extend((s.len() as u32).to_le_bytes());
    to.extend(s.as_bytes());
}

fn frame(from: &mut impl Read) -> std::io::Result<(u8, Vec<u8>)> {
    let mut head = [0; 5];
    from.read_exact(&mut head)?;
    let mut data = vec![0; u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize];
    from.read_exact(&mut data)?;
    Ok((head[0], data))
}

fn elevated() -> bool {
    let mut token = TOKEN_ELEVATION { TokenIsElevated: 1 };
    let mut size = size_of::<TOKEN_ELEVATION>() as u32;
    unsafe { GetTokenInformation(OWN_TOKEN, TokenElevation, (&raw mut token).cast(), size, &mut size) };
    token.TokenIsElevated != 0
}

// el pedido lleva el entorno entero: solo se le manda a un proceso de este usuario
fn own_pipe(pipe: &File) -> bool {
    let mut user = [0usize; 32];
    let mut size = size_of_val(&user) as u32;
    let mut owner = std::ptr::null_mut::<c_void>();
    let mut descriptor = std::ptr::null_mut::<c_void>();
    unsafe {
        let ok = GetTokenInformation(OWN_TOKEN, TokenUser, user.as_mut_ptr().cast(), size, &mut size) != 0
            && GetSecurityInfo(
                pipe.as_raw_handle(),
                SE_KERNEL_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut descriptor,
            ) == 0
            && !owner.is_null()
            && EqualSid(owner, (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid) != 0;
        LocalFree(descriptor);
        ok
    }
}

// ancho de la consola y codificación que espera quien lee la salida
fn console(tty: bool) -> (u32, u32) {
    let mut info: CONSOLE_SCREEN_BUFFER_INFO = unsafe { std::mem::zeroed() };
    let mut mode = 0;
    // CONOUT$ y no stdout: el ancho vale también con la salida redirigida
    let Ok(screen) = OpenOptions::new().read(true).write(true).open("CONOUT$") else { return (120, UTF8) };
    unsafe {
        let handle = screen.as_raw_handle();
        if tty && GetConsoleMode(handle, &mut mode) != 0 {
            SetConsoleMode(handle, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
        }
        let width = if GetConsoleScreenBufferInfo(handle, &mut info) != 0 { info.dwSize.X as u32 } else { 120 };
        let code_page = if tty { UTF8 } else { GetConsoleOutputCP() };
        (width, if code_page == 0 { UTF8 } else { code_page })
    }
}

fn classic(bin: &Path, args: &[OsString]) -> i32 {
    // Ctrl+C lo resuelve pwsh; acá solo se espera su código
    unsafe extern "system" fn wait_for_child(_: u32) -> i32 {
        1
    }
    unsafe { SetConsoleCtrlHandler(Some(wait_for_child), 1) };
    for shell in ["pwsh", "powershell"] {
        let run = Command::new(shell)
            .args(["-NoLogo", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(bin.join("winarchy.ps1"))
            .args(args)
            .status();
        match run {
            Ok(status) => return status.code().unwrap_or(1),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                eprintln!("  [XX] {shell}: {e}");
                return 1;
            }
        }
    }
    eprintln!("  [XX] PowerShell was not found.");
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_carries_its_length_and_every_argument() {
        let args = ["theme".into(), "set".into(), "año nuevo".into(), "".into()];
        let r = request(r"C:\w", r"C:\", &args, true, 90, 850).unwrap();
        assert_eq!(u32::from_le_bytes(r[..4].try_into().unwrap()) as usize, r.len() - 4);
        assert_eq!(r[4..6], [PROTOCOL, 1]);
        assert_eq!(r[6..14], [90, 0, 0, 0, 0x52, 3, 0, 0]);
        let mut said = vec![];
        ["theme", "set", "año nuevo", ""].iter().for_each(|a| text(&mut said, a));
        assert!(r.windows(said.len()).any(|w| w == said));
    }

    #[test]
    fn a_cut_frame_is_an_error_and_not_an_exit_code() {
        assert_eq!(frame(&mut &[EXIT, 4, 0, 0, 0, 3, 0, 0, 0][..]).unwrap(), (EXIT, vec![3, 0, 0, 0]));
        assert!(frame(&mut &[EXIT, 4, 0, 0, 0, 3][..]).is_err());
        assert!(frame(&mut &[OUTPUT][..]).is_err());
    }
}
