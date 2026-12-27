// Volumen por app y salidas de audio. Todo requiere COM inicializado en el hilo que llama: la interfaz lo pide por `system`.
use crate::metrics;
use std::sync::Arc;
use windows::core::{Interface, GUID, HRESULT, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, S_OK};
use windows::Win32::Media::Audio::{eCommunications, eConsole, eMultimedia, eRender, AudioSessionStateActive, AudioSessionStateExpired, IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, DEVICE_STATE_ACTIVE};
use windows::Win32::Storage::EnhancedStorage::PKEY_FileDescription;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
use windows::Win32::UI::Shell::{IShellItem2, SHCreateItemFromParsingName};

// el menú no se desplaza: el resto queda en el mezclador de Windows
const MAX_APPS: usize = 6;

#[derive(Clone, PartialEq, Debug)]
pub struct App {
    pub exe: Arc<str>,
    pub name: String,
    pub level: f32,
    pub muted: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Output {
    pub id: Arc<str>,
    pub name: String,
    pub current: bool,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Mixer {
    pub outputs: Vec<Output>,
    pub apps: Vec<App>,
}

struct Found {
    exe: String,
    level: f32,
    muted: bool,
    active: bool,
}

// Una app abre varias sesiones: van juntas por ejecutable, primero las que suenan.
fn group(mut found: Vec<Found>) -> Vec<Found> {
    found.sort_by_key(|f| !f.active);
    let mut apps: Vec<Found> = Vec::new();
    for f in found {
        match apps.iter_mut().find(|a| a.exe.eq_ignore_ascii_case(&f.exe)) {
            Some(app) => app.muted &= f.muted,
            None => apps.push(f),
        }
    }
    apps.truncate(MAX_APPS);
    apps
}

unsafe fn owned(raw: PWSTR) -> Option<String> {
    let text = raw.to_string().ok();
    CoTaskMemFree(Some(raw.0 as *const _));
    text.filter(|t| !t.trim().is_empty())
}

unsafe fn exe_of(pid: u32) -> Option<String> {
    let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let mut buf = [0u16; 1024];
    let mut n = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
    let _ = CloseHandle(process);
    ok.then(|| String::from_utf16_lossy(&buf[..n as usize]))
}

unsafe fn app_name(exe: &str) -> String {
    let wide: Vec<u16> = exe.encode_utf16().chain(std::iter::once(0)).collect();
    SHCreateItemFromParsingName::<_, _, IShellItem2>(PCWSTR(wide.as_ptr()), None)
        .and_then(|item| item.GetString(&PKEY_FileDescription))
        .ok()
        .and_then(|name| owned(name))
        .unwrap_or_else(|| std::path::Path::new(exe).file_stem().unwrap_or_default().to_string_lossy().into_owned())
}

unsafe fn sessions() -> Vec<(String, bool, ISimpleAudioVolume)> {
    let Some(manager) = metrics::default_device().and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None).ok()) else { return Vec::new() };
    let Ok(list) = manager.GetSessionEnumerator() else { return Vec::new() };
    (0..list.GetCount().unwrap_or(0))
        .filter_map(|i| {
            let session: IAudioSessionControl2 = list.GetSession(i).ok()?.cast().ok()?;
            let state = session.GetState().ok()?;
            // los sonidos del sistema no son una app: su nivel está en el mezclador
            if state == AudioSessionStateExpired || session.IsSystemSoundsSession() == S_OK {
                return None;
            }
            Some((exe_of(session.GetProcessId().ok()?)?, state == AudioSessionStateActive, session.cast().ok()?))
        })
        .collect()
}

fn apps() -> Vec<App> {
    unsafe {
        let found = sessions().into_iter().filter_map(|(exe, active, volume)| Some(Found { exe, active, level: volume.GetMasterVolume().ok()?, muted: volume.GetMute().ok()?.as_bool() })).collect();
        group(found).into_iter().map(|f| App { name: app_name(&f.exe), exe: f.exe.into(), level: f.level, muted: f.muted }).collect()
    }
}

unsafe fn each(exe: &str, apply: impl Fn(&ISimpleAudioVolume) -> windows::core::Result<()>) {
    for (_, _, volume) in sessions().iter().filter(|(e, ..)| e.eq_ignore_ascii_case(exe)) {
        let _ = apply(volume);
    }
}

pub fn set_app(exe: &str, percent: u32) {
    unsafe {
        each(exe, |v| {
            v.SetMute(false, std::ptr::null())?;
            v.SetMasterVolume(percent.min(100) as f32 / 100.0, std::ptr::null())
        })
    }
}

pub fn mute_app(exe: &str, on: bool) {
    unsafe { each(exe, |v| v.SetMute(on, std::ptr::null())) }
}

const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };

unsafe fn output(device: &IMMDevice, current: &str) -> Option<Output> {
    let id = owned(device.GetId().ok()?)?;
    let value = device.OpenPropertyStore(STGM_READ).ok()?.GetValue(&PKEY_DEVICE_FRIENDLY_NAME).ok()?;
    let name = owned(windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc(&value).ok()?)?;
    Some(Output { current: id == current, id: id.into(), name })
}

fn outputs() -> Vec<Output> {
    unsafe {
        let current = metrics::default_device().and_then(|d| owned(d.GetId().ok()?)).unwrap_or_default();
        let Ok(list) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL).and_then(|e| e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)) else { return Vec::new() };
        (0..list.GetCount().unwrap_or(0)).filter_map(|i| output(&list.Item(i).ok()?, &current)).collect()
    }
}

pub fn read() -> Mixer {
    Mixer { outputs: outputs(), apps: apps() }
}

// Sin documentar, pero es lo único que cambia la salida por defecto; solo se usa el método de la posición 13.
#[windows_core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: windows_core::IUnknown {
    unsafe fn slot3(&self) -> HRESULT;
    unsafe fn slot4(&self) -> HRESULT;
    unsafe fn slot5(&self) -> HRESULT;
    unsafe fn slot6(&self) -> HRESULT;
    unsafe fn slot7(&self) -> HRESULT;
    unsafe fn slot8(&self) -> HRESULT;
    unsafe fn slot9(&self) -> HRESULT;
    unsafe fn slot10(&self) -> HRESULT;
    unsafe fn slot11(&self) -> HRESULT;
    unsafe fn slot12(&self) -> HRESULT;
    unsafe fn set_default_endpoint(&self, id: PCWSTR, role: i32) -> HRESULT;
}

const POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

// false si Windows no la cambió: quien llama ofrece Configuración.
pub fn switch_output(id: &str) -> bool {
    let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let Ok(policy) = CoCreateInstance::<_, IPolicyConfig>(&POLICY_CONFIG, None, CLSCTX_ALL) else { return false };
        [eConsole, eMultimedia, eCommunications].iter().all(|role| policy.set_default_endpoint(PCWSTR(wide.as_ptr()), role.0).is_ok())
            && metrics::default_device().and_then(|d| owned(d.GetId().ok()?)).is_some_and(|now| now == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(exe: &str, active: bool, muted: bool) -> Found {
        Found { exe: exe.into(), level: 0.5, muted, active }
    }

    #[test]
    fn sessions_of_one_program_are_one_app_and_the_ones_playing_go_first() {
        let apps = group(vec![found(r"C:\idle.exe", false, false), found(r"C:\Web.exe", false, true), found(r"C:\web.exe", true, false), found(r"C:\chat.exe", true, true)]);
        assert_eq!(apps.iter().map(|a| (a.exe.as_str(), a.muted)).collect::<Vec<_>>(), [(r"C:\web.exe", false), (r"C:\chat.exe", true), (r"C:\idle.exe", false)]);
    }

    #[test]
    fn the_apps_that_do_not_fit_are_the_quiet_ones() {
        let mut list: Vec<_> = (0..8).map(|i| found(&format!("quiet{i}.exe"), false, false)).collect();
        list.push(found("playing.exe", true, false));
        let apps = group(list);
        assert_eq!((apps.len(), apps[0].exe.as_str()), (MAX_APPS, "playing.exe"));
    }

    #[test]
    fn an_output_that_does_not_exist_is_reported_as_not_switched() {
        crate::system::com_init();
        assert!(!switch_output("{0.0.0.00000000}.{00000000-0000-0000-0000-000000000000}"));
    }

    // Lo que hay en esta máquina, solo lectura: `cargo test this_machine_mixer -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn this_machine_mixer() {
        crate::system::com_init();
        for _ in 0..3 {
            let started = std::time::Instant::now();
            let mixer = read();
            println!("{} ms {mixer:#?}", started.elapsed().as_millis());
        }
    }
}
