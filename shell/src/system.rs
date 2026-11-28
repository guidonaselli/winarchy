// Estado del sistema que muestran la isla y el cluster del dock, muestreado fuera del hilo de UI:
// las llamadas a COM y a WinRT pueden bloquear y la UI solo lee la última foto.
use crate::i18n::{t, K};
use crate::metrics;
use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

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

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Audio {
    Adjust(i32),
    Set(u32),
    ToggleMute,
}

static AUDIO: OnceLock<Sender<Audio>> = OnceLock::new();

// lo que va a quedar, para que la interfaz lo pinte sin esperar al servicio de audio
fn expected(volume: Option<(u32, bool)>, command: Audio) -> Option<(u32, bool)> {
    volume.map(|(level, muted)| match command {
        Audio::Adjust(delta) => ((level as i32 + delta).clamp(0, 100) as u32, false),
        Audio::Set(percent) => (percent.min(100), false),
        Audio::ToggleMute => (level, !muted),
    })
}

// arrastrar el deslizador encola decenas por segundo: aplicarlos de a uno atrasa el volumen
fn coalesce(commands: impl IntoIterator<Item = Audio>) -> Vec<Audio> {
    let mut merged: Vec<Audio> = Vec::new();
    for command in commands {
        match (merged.last_mut(), command) {
            (Some(Audio::Set(last)), Audio::Set(percent)) => *last = percent,
            // en sentidos opuestos el tope de 0 o 100 cambiaría el resultado
            (Some(Audio::Adjust(last)), Audio::Adjust(delta)) if last.signum() == delta.signum() => *last += delta,
            _ => merged.push(command),
        }
    }
    merged
}

// las llamadas de audio son RPC al servicio: se mandan al hilo de muestreo para no frenar la interfaz
pub fn audio(command: Audio) {
    let mut current = CURRENT.lock().unwrap();
    current.volume = expected(current.volume, command);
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

// El volumen se lee 4 veces por segundo para que el OSD siga a las teclas; lo demás, una vez por segundo.
pub fn spawn(on_change: impl Fn() + Send + 'static) {
    let (sender, commands) = std::sync::mpsc::channel();
    let _ = AUDIO.set(sender);
    std::thread::spawn(move || {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let mut n = 0u32;
        let mut endpoint = None;
        let mut toasts_stamp = None;
        let mut warned = 0u8;
        loop {
            let mut next = snapshot();
            // el dispositivo por defecto puede cambiar: se vuelve a pedir una vez por segundo
            if n % SLOW_EVERY == 0 {
                endpoint = metrics::endpoint();
            }
            next.volume = endpoint.as_ref().and_then(metrics::read_volume);
            next.input = metrics::input_language();
            if n % SLOW_EVERY == 0 {
                next.online = metrics::online();
                next.battery = metrics::battery();
                // con Explorer el aviso ya lo da Windows
                if crate::HOST.get().is_some_and(|h| h.session_shell) {
                    if let Some(pct) = battery_alert(next.battery, metrics::battery_levels, &mut warned) {
                        crate::notify(&format!("{} · {pct}%", t(K::LowBattery)));
                    }
                }
                // contar cuesta ~23 ms de CPU (COM): solo cuando la base de notificaciones cambió
                let stamp = Some(crate::wpn::stamp());
                if n % EXPIRY_EVERY == 0 || stamp != toasts_stamp {
                    toasts_stamp = stamp;
                    next.notifications = metrics::notification_count();
                }
            }
            n = n.wrapping_add(1);
            let changed = std::mem::replace(&mut *CURRENT.lock().unwrap(), next) != next;
            if changed {
                on_change();
            }
            let deadline = Instant::now() + Duration::from_millis(VOLUME_MS);
            while let Ok(first) = commands.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                let device = metrics::endpoint();
                if let Some(device) = &device {
                    for command in coalesce(std::iter::once(first).chain(commands.try_iter())) {
                        let _ = match command {
                            Audio::Adjust(delta) => metrics::adjust_volume(device, delta),
                            Audio::Set(percent) => metrics::set_volume(device, percent),
                            Audio::ToggleMute => metrics::toggle_mute(device),
                        };
                    }
                }
                CURRENT.lock().unwrap().volume = device.as_ref().and_then(metrics::read_volume);
                on_change();
                // un arrastre largo no puede dejar sin muestrear lo demás
                if Instant::now() >= deadline {
                    break;
                }
            }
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
    }

    #[test]
    fn an_audio_command_shows_its_result_before_the_service_answers() {
        assert_eq!(expected(Some((50, true)), Audio::Adjust(2)), Some((52, false)));
        assert_eq!(expected(Some((1, false)), Audio::Adjust(-5)), Some((0, false)));
        assert_eq!(expected(Some((10, true)), Audio::Set(130)), Some((100, false)));
        assert_eq!(expected(Some((10, false)), Audio::ToggleMute), Some((10, true)));
        assert_eq!(expected(None, Audio::ToggleMute), None);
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
