// Estado del sistema que muestran la isla y el cluster del dock, muestreado fuera del hilo de UI:
// las llamadas a COM y a WinRT pueden bloquear y la UI solo lee la última foto.
use crate::i18n::{t, K};
use crate::{metrics, mixer};
use std::sync::mpsc::{RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl};
use windows::Win32::Media::Audio::AUDIO_VOLUME_NOTIFICATION_DATA;
use windows_core::implement;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Snapshot {
    pub volume: Option<(u32, bool)>,
    pub online: Option<bool>,
    pub battery: Option<(u8, bool)>,
    // código del idioma de la ventana en primer plano; None con uno solo
    pub input: Option<[u16; 2]>,
    pub notifications: Option<usize>,
}

static CURRENT: Mutex<Snapshot> = Mutex::new(Snapshot { volume: None, online: None, battery: None, input: None, notifications: None });

pub fn snapshot() -> Snapshot {
    *CURRENT.lock().unwrap()
}

#[derive(Clone, PartialEq, Debug)]
pub enum Audio {
    Adjust(i32),
    Set(u32),
    ToggleMute,
    // una app, por su ejecutable
    SetApp(Arc<str>, u32),
    MuteApp(Arc<str>, bool),
    Output(Arc<str>),
    // el nivel cambió por fuera: solo despierta al hilo para leerlo
    Refresh,
}

#[implement(IAudioEndpointVolumeCallback)]
struct VolumeCallback(Sender<Audio>);

impl IAudioEndpointVolumeCallback_Impl for VolumeCallback_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> windows_core::Result<()> {
        let _ = self.0.send(Audio::Refresh);
        Ok(())
    }
}

// avisos del dispositivo por defecto: sin ellos el nivel se conoce por sondeo y el aviso llega tarde
struct VolumeWatch {
    id: String,
    device: IAudioEndpointVolume,
    callback: IAudioEndpointVolumeCallback,
}

impl VolumeWatch {
    fn new(id: String, device: IAudioEndpointVolume, sender: Sender<Audio>) -> Option<Self> {
        let callback: IAudioEndpointVolumeCallback = VolumeCallback(sender).into();
        unsafe { device.RegisterControlChangeNotify(&callback).ok()? };
        Some(Self { id, device, callback })
    }
}

impl Drop for VolumeWatch {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.UnregisterControlChangeNotify(&self.callback);
        }
    }
}

static AUDIO: OnceLock<Sender<Audio>> = OnceLock::new();

// lo que va a quedar, para que la interfaz lo pinte sin esperar al servicio de audio
fn expected(volume: Option<(u32, bool)>, command: &Audio) -> Option<(u32, bool)> {
    volume.map(|(level, muted)| match command {
        Audio::Adjust(delta) => ((level as i32 + delta).clamp(0, 100) as u32, false),
        Audio::Set(percent) => (*percent.min(&100), false),
        Audio::ToggleMute => (level, !muted),
        _ => (level, muted),
    })
}

// arrastrar el deslizador encola decenas por segundo: aplicarlos de a uno atrasa el volumen
fn coalesce(commands: impl IntoIterator<Item = Audio>) -> Vec<Audio> {
    let mut merged: Vec<Audio> = Vec::new();
    for command in commands {
        match (merged.last_mut(), command) {
            // intercalado entre dos Set impediría juntarlos
            (_, Audio::Refresh) => {}
            (Some(Audio::Set(last)), Audio::Set(percent)) => *last = percent,
            (Some(Audio::SetApp(app, last)), Audio::SetApp(exe, percent)) if *app == exe => *last = percent,
            // en sentidos opuestos el tope de 0 o 100 cambiaría el resultado
            (Some(Audio::Adjust(last)), Audio::Adjust(delta)) if last.signum() == delta.signum() => *last += delta,
            (_, command) => merged.push(command),
        }
    }
    merged
}

// las llamadas de audio son RPC al servicio: van a su propio hilo para no frenar la interfaz
pub fn audio(command: Audio) {
    let mut current = CURRENT.lock().unwrap();
    current.volume = expected(current.volume, &command);
    drop(current);
    if let Some(sender) = AUDIO.get() {
        let _ = sender.send(command);
    }
}

const VOLUME_MS: u64 = 250;
const SLOW_EVERY: u32 = 4;
// Las notificaciones vencen solas, sin escribir en la base: se recuentan igual cada 30 s.
const EXPIRY_EVERY: u32 = 120;

// avisa una vez al cruzar cada umbral; enchufar el cargador rearma los dos
fn battery_alert(battery: Option<(u8, bool)>, levels: impl FnOnce() -> (u8, u8), warned: &mut u8) -> Option<u8> {
    let Some((pct, false)) = battery else {
        *warned = 0;
        return None;
    };
    let (low, critical) = levels();
    let level = if pct <= critical { 2 } else { u8::from(pct <= low) };
    (level > *warned).then(|| {
        *warned = level;
        pct
    })
}

pub(crate) fn com_init() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
}

// `.get()` espera el aviso de que terminó, que Windows a veces no manda, y no vuelve más: acá se mira el estado, con tope.
pub(crate) fn finished<T: windows::core::RuntimeType + 'static>(op: &windows::Foundation::IAsyncOperation<T>) -> windows::core::Result<T> {
    let from = std::time::Instant::now();
    while op.Status()? == windows::Foundation::AsyncStatus::Started {
        if from.elapsed() > Duration::from_secs(2) {
            let _ = op.Cancel();
            return Err(windows::Win32::Foundation::ERROR_TIMEOUT.into());
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    op.GetResults()
}

// El volumen se lee 4 veces por segundo para que el OSD siga a las teclas; lo demás, una vez por segundo.
pub fn spawn(on_change: impl Fn() + Send + Copy + 'static) {
    let (sender, commands) = std::sync::mpsc::channel();
    let _ = AUDIO.set(sender.clone());
    // todo el audio en su propio hilo: un servicio colgado no frena el muestreo, ni al revés
    std::thread::spawn(move || {
        com_init();
        let mut endpoint = None;
        let mut watch: Option<VolumeWatch> = None;
        let mut checked: Option<std::time::Instant> = None;
        loop {
            let mut applied = false;
            match commands.recv_timeout(Duration::from_millis(VOLUME_MS)) {
                Ok(first) => {
                    let batch = coalesce(std::iter::once(first).chain(commands.try_iter()));
                    applied = !batch.is_empty();
                    if applied || endpoint.is_none() {
                        endpoint = metrics::endpoint();
                    }
                    if let Some(device) = &endpoint {
                        for command in batch {
                            match command {
                                Audio::Adjust(delta) => drop(metrics::adjust_volume(device, delta)),
                                Audio::Set(percent) => drop(metrics::set_volume(device, percent)),
                                Audio::ToggleMute => drop(metrics::toggle_mute(device)),
                                Audio::SetApp(exe, percent) => mixer::set_app(&exe, percent),
                                Audio::MuteApp(exe, on) => mixer::mute_app(&exe, on),
                                Audio::Output(id) => {
                                    if !mixer::switch_output(&id) {
                                        crate::dock_menu::launch("ms-settings:sound", "");
                                    }
                                    checked = None;
                                }
                                Audio::Refresh => {}
                            }
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            // por reloj y no por vueltas: una ráfaga de avisos no puede postergar la revisión
            if checked.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
                checked = Some(std::time::Instant::now());
                let output = metrics::default_output();
                endpoint = output.as_ref().map(|(_, device)| device.clone());
                // una suscripción que ya no se puede leer (servicio de audio reiniciado) se rehace
                let alive = watch.as_ref().is_some_and(|w| metrics::read_volume(&w.device).is_some() && output.as_ref().is_some_and(|(id, _)| *id == w.id));
                if !alive {
                    watch = output.and_then(|(id, device)| VolumeWatch::new(id, device, sender.clone()));
                }
            }
            let volume = endpoint.as_ref().and_then(metrics::read_volume);
            let changed = std::mem::replace(&mut CURRENT.lock().unwrap().volume, volume) != volume;
            // tras un comando se repinta igual: la foto ya tenía el valor esperado
            if changed || applied {
                on_change();
            }
        }
    });
    std::thread::spawn(move || {
        com_init();
        let mut n = 0u32;
        let mut toasts_stamp = None;
        let mut warned = 0u8;
        loop {
            let mut next = snapshot();
            next.input = metrics::input_language();
            if n.is_multiple_of(SLOW_EVERY) {
                next.online = metrics::online();
                next.battery = metrics::battery();
                // con Explorer el aviso ya lo da Windows
                if crate::HOST.get().is_some_and(|h| h.session_shell) {
                    if let Some(pct) = battery_alert(next.battery, metrics::battery_levels, &mut warned) {
                        crate::notify(&format!("{} · {pct}%", t(K::LowBattery)));
                    }
                }
                // contar cuesta ~23 ms de CPU (COM): solo cuando la base de notificaciones cambió
                let stamp = Some((crate::wpn::stamp(), crate::wpn::revision()));
                if n.is_multiple_of(EXPIRY_EVERY) || stamp != toasts_stamp {
                    toasts_stamp = stamp;
                    next.notifications = metrics::notification_count();
                }
            }
            n = n.wrapping_add(1);
            let changed = {
                let mut current = CURRENT.lock().unwrap();
                next.volume = current.volume;
                std::mem::replace(&mut *current, next) != next
            };
            if changed {
                on_change();
            }
            std::thread::sleep(Duration::from_millis(VOLUME_MS));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_audio_commands_collapse_without_reordering() {
        use Audio::{Adjust, Set, ToggleMute};
        assert_eq!(coalesce([Set(10), Set(20), Set(30)]), [Set(30)]);
        assert_eq!(coalesce([Adjust(2), Adjust(2), ToggleMute, Adjust(-1), Set(5)]), [Adjust(4), ToggleMute, Adjust(-1), Set(5)]);
        assert_eq!(coalesce([Adjust(5), Adjust(-5)]), [Adjust(5), Adjust(-5)]);
        assert_eq!(coalesce([Set(10), Audio::Refresh, Set(20)]), [Set(20)]);
        assert_eq!(coalesce([Audio::Refresh]), []);
        let app = |exe: &str, percent| Audio::SetApp(exe.into(), percent);
        assert_eq!(coalesce([app("a", 1), app("a", 2), app("b", 3), app("a", 4)]), [app("a", 2), app("b", 3), app("a", 4)]);
    }

    #[test]
    fn an_audio_command_shows_its_result_before_the_service_answers() {
        assert_eq!(expected(Some((50, true)), &Audio::Adjust(2)), Some((52, false)));
        assert_eq!(expected(Some((1, false)), &Audio::Adjust(-5)), Some((0, false)));
        assert_eq!(expected(Some((10, true)), &Audio::Set(130)), Some((100, false)));
        assert_eq!(expected(Some((10, false)), &Audio::ToggleMute), Some((10, true)));
        assert_eq!(expected(None, &Audio::ToggleMute), None);
        assert_eq!(expected(Some((10, true)), &Audio::SetApp("a".into(), 90)), Some((10, true)));
    }

    #[test]
    fn low_battery_warns_once_per_threshold_and_rearms_on_power() {
        let mut warned = 0;
        let mut at = |b| battery_alert(b, || (10, 5), &mut warned);
        assert_eq!(at(None), None);
        assert_eq!(at(Some((40, false))), None);
        assert_eq!(at(Some((10, false))), Some(10));
        assert_eq!(at(Some((9, false))), None);
        assert_eq!(at(Some((11, false))), None);
        assert_eq!(at(Some((10, false))), None);
        assert_eq!(at(Some((5, false))), Some(5));
        assert_eq!(at(Some((4, false))), None);
        assert_eq!(at(Some((4, true))), None);
        assert_eq!(at(Some((4, false))), Some(4));
    }
}
