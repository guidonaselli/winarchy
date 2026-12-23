// Todo texto visible de la shell vive en esta tabla, en inglés y español: agregar un idioma o un texto sin
// completar ambas columnas no compila. El idioma sale de WINARCHY_LANG, de `state/lang`
// (`winarchy lang`) o del de pantalla de Windows, en ese orden, y se relee en cada tick.
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use windows::Win32::Globalization::GetUserDefaultUILanguage;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En,
    Es,
}

macro_rules! messages {
    ($($key:ident => ($en:expr, $es:expr)),* $(,)?) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum K { $($key),* }

        impl K {
            #[cfg(test)]
            const ALL: &'static [K] = &[$(K::$key),*];

            fn text(self, lang: Lang) -> &'static str {
                match (self, lang) { $((K::$key, Lang::En) => $en, (K::$key, Lang::Es) => $es),* }
            }
        }
    };
}

messages! {
    Listening => ("Listening", "Escuchando"),
    Thinking => ("Thinking", "Pensando"),
    Speaking => ("Speaking", "Hablando"),
    Error => ("Error", "Error"),
    Vol => ("VOL", "VOL"),
    Bri => ("BRI", "BRI"),
    MuteOsd => ("MUTE", "SILENCIO"),
    MuteValue => ("mute", "silencio"),
    LowBattery => ("Low battery", "Batería baja"),
    DriveConnected => ("Drive", "Unidad"),
    EjectFromFiles => ("eject from Files", "se expulsa desde Files"),
    InputLanguage => ("Input language", "Idioma de entrada"),
    UwpUnavailable => ("UWP apps need Explorer for now", "Las apps UWP necesitan Explorer por ahora"),
    LaunchFailed => ("Could not open the app", "No se pudo abrir la app"),
    Battery => ("BAT", "BAT"),
    NotificationDismiss => ("Dismiss notification", "Descartar notificación"),
    AppBadge => ("App badge", "Insignia de la aplicación"),
    MenuOpen => ("Open", "Abrir"),
    MenuNewWindow => ("New window", "Nueva ventana"),
    MenuElevate => ("Run as administrator", "Ejecutar como administrador"),
    MenuPin => ("Pin to dock", "Anclar al dock"),
    MenuUnpin => ("Unpin from dock", "Desanclar del dock"),
    MenuWindowOptions => ("Window options", "Opciones de ventana"),
    MenuClose => ("Close window", "Cerrar ventana"),
    MenuCloseAll => ("Close all windows", "Cerrar todas las ventanas"),
    MenuEndTask => ("End task", "Finalizar tarea"),
    EndTaskFailed => ("Windows could not end the task", "Windows no pudo finalizar la tarea"),
    StartMenu => ("Start · right-click: Winarchy menu", "Inicio · clic derecho: menú de Winarchy"),
    Start => ("Start", "Inicio"),
    CenterQuiet => ("Do not disturb", "No molestar"),
    CenterClear => ("Clear all", "Borrar todo"),
    CenterClearApp => ("Clear app", "Borrar app"),
    CenterAll => ("All", "Todas"),
    CenterNow => ("Just now", "Recién"),
    CenterToday => ("Earlier today", "Hoy"),
    CenterOlder => ("Earlier", "Antes"),
    CenterMore => ("more", "más"),
    CenterLess => ("show less", "ver menos"),
    CenterDismiss => ("Dismiss", "Descartar"),
    CenterEmpty => ("No notifications", "Sin notificaciones"),
    CenterHint => ("↑↓ move · ←→ stack · 1-9 filter\nEnter open · Del dismiss", "↑↓ mover · ←→ pila · 1-9 filtro\nEnter abrir · Supr descartar"),
    CenterEmptyNote => ("New ones show up here", "Las nuevas aparecen acá"),
    CenterQuietOn => ("Do not disturb is on", "No molestar está activado"),
    MenuSearch => ("Search apps and actions", "Buscar apps y acciones"),
    MenuSearchHere => ("Search here", "Buscar acá"),
    MenuKeysRoot => ("Enter open   Esc close", "Enter abrir   Esc cerrar"),
    MenuKeysInside => ("Enter open   ← back", "Enter abrir   ← volver"),
    MenuKeysSearch => ("Enter open   Esc clear", "Enter abrir   Esc borrar"),
    MenuConfirm => ("Enter again to confirm", "Enter otra vez para confirmar"),
    MenuNothing => ("No matches", "Sin resultados"),
    MenuEmpty => ("Nothing here", "No hay nada acá"),
    MenuFiles => ("Files", "Archivos"),
    MenuFilesDown => ("Files: Everything is not answering", "Archivos: Everything no responde"),
    MenuTypeFiles => ("Type the name of a file or folder", "Escribí el nombre de un archivo o carpeta"),
    MenuMore => ("Ctrl+Enter more", "Ctrl+Enter más"),
    MenuReveal => ("Open file location", "Abrir ubicación"),
    MenuCopyPath => ("Copy path", "Copiar ruta"),
    MenuPicture => ("Preparing preview…", "Preparando la vista previa…"),
    MenuNoPicture => ("No preview", "Sin vista previa"),
    MenuWaiting => ("Loading…", "Cargando…"),
    StartSearch => ("Type to search apps", "Escribí para buscar apps"),
    StartPinned => ("Pinned", "Anclado"),
    StartAllApps => ("All apps  >", "Todas las apps  >"),
    StartBack => ("<  Pinned", "<  Anclado"),
    StartNoResults => ("No apps found", "No hay apps"),
    StartPlacesHint => ("Drop folders or files on the logo to pin them here", "Soltá carpetas o archivos sobre el logo para anclarlos acá"),
    StartPin => ("Pin to Start", "Anclar a Inicio"),
    StartUnpin => ("Unpin from Start", "Desanclar de Inicio"),
    StartUngroup => ("Ungroup", "Desagrupar"),
    StartLeaveGroup => ("Remove from group", "Sacar del grupo"),
    StartGroupPrevious => ("Group with the previous one", "Agrupar con el anterior"),
    StartGroupName => ("Group", "Grupo"),
    PowerLock => ("Lock", "Bloquear"),
    PowerSleep => ("Sleep", "Suspender"),
    PowerShutdown => ("Shut down", "Apagar"),
    PowerRestart => ("Restart", "Reiniciar"),
    PowerSignOut => ("Sign out", "Cerrar sesión"),
    PowerRefused => ("Windows refused: another user is signed in or a shutdown is pending", "Windows lo rechazó: hay otro usuario con sesión o un apagado pendiente"),
    MoreApps => ("More applications", "Más aplicaciones"),
    Applications => ("Applications", "Aplicaciones"),
    SystemTray => ("System tray", "Bandeja del sistema"),
    PinToBar => ("Show in the bar", "Mostrar en la barra"),
    UnpinFromBar => ("Remove from the bar", "Quitar de la barra"),
    ShowDesktop => ("Show desktop", "Mostrar escritorio"),
    MenuSoundSettings => ("Sound settings", "Configuración de sonido"),
    MenuVolumeMixer => ("Open volume mixer", "Abrir mezclador de volumen"),
    MenuMute => ("Mute / unmute", "Silenciar / activar sonido"),
    MenuNetworkSettings => ("Network & Internet settings", "Configuración de red e Internet"),
    MenuWifiSettings => ("Wi-Fi settings", "Configuración de Wi-Fi"),
    MenuBluetoothSettings => ("Bluetooth & devices", "Bluetooth y dispositivos"),
    MenuDisplaySettings => ("Display & brightness", "Pantalla y brillo"),
    MenuNetworkConnections => ("Network connections", "Conexiones de red"),
    WifiConnected => ("connected", "conectado"),
    WifiOpen => ("open", "abierta"),
    WifiFailed => ("could not connect", "no se pudo conectar"),
    WifiPassword => ("Network password", "Contraseña de la red"),
    WifiDenied => ("Wi-Fi list needs the location permission", "La lista Wi-Fi necesita el permiso de ubicación"),
    MenuPowerSettings => ("Power & sleep settings", "Configuración de energía y suspensión"),
    MenuDateTime => ("Adjust date and time", "Ajustar fecha y hora"),
    MenuNotificationSettings => ("Notification settings", "Configuración de notificaciones"),
    BarFull => ("The bar is full", "La barra está llena"),
    NetOff => ("NET off", "SIN RED"),
    Online => ("Online", "Conectado"),
    Offline => ("Offline", "Sin conexión"),
    Charging => ("charging", "cargando"),
    VolumeTitle => ("Volume", "Volumen"),
    QuickSettings => ("Quick settings", "Configuración rápida"),
    DateTime => ("Date and time", "Fecha y hora"),
    Workspace => ("WS", "ESCRITORIO"),
    BarName => ("Winarchy bar", "Barra de Winarchy"),
    UwpDegraded => ("Store apps are unavailable until the next sign-in", "Las apps de la Store no abren hasta el próximo inicio de sesión"),
    PinPanel => ("Keep panel open", "Dejar el panel abierto"),
    MediaPrevious => ("Previous track", "Pista anterior"),
    MediaPlayPause => ("Play or pause", "Reproducir o pausar"),
    MediaNext => ("Next track", "Pista siguiente"),
    PreviousMonth => ("Previous month", "Mes anterior"),
    NextMonth => ("Next month", "Mes siguiente"),
    Layout => ("LAYOUT", "DISEÑO"),
    ModeTiling => ("TILING", "MOSAICO"),
    ModeScrolling => ("SCROLL", "DESLIZAR"),
    ModeFloating => ("FLOAT", "LIBRE"),
    FlagGame => ("GAME", "JUEGO"),
    FlagAwake => ("AWAKE", "DESPIERTO"),
    FlagUpdate => ("UPDATE", "ACTUALIZAR"),
    Feels => ("Feels", "Sensación"),
    Rain => ("Rain", "Lluvia"),
    Humidity => ("Humidity", "Humedad"),
    Wind => ("Wind", "Viento"),
    CondClear => ("Clear", "Despejado"),
    CondPartlyCloudy => ("Partly cloudy", "Algo nublado"),
    CondOvercast => ("Overcast", "Nublado"),
    CondFog => ("Fog", "Niebla"),
    CondDrizzle => ("Drizzle", "Llovizna"),
    CondRain => ("Rain", "Lluvia"),
    CondSnow => ("Snow", "Nieve"),
    CondShowers => ("Showers", "Chubascos"),
    CondSnowShowers => ("Snow showers", "Chubascos de nieve"),
    CondThunderstorm => ("Thunderstorm", "Tormenta"),
    NoEvents => ("No events", "Sin eventos"),
    RecentNotifications => ("Notifications", "Notificaciones"),
    AllDay => ("All day", "Todo el día"),
    NoCalendar => ("Add a calendar URL in user.json", "Agregá la URL del calendario en user.json"),
    More => ("more", "más"),
    Now => ("now", "ahora"),
}

pub const MONTHS: [[&str; 12]; 2] = [
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"],
    ["Enero", "Febrero", "Marzo", "Abril", "Mayo", "Junio", "Julio", "Agosto", "Septiembre", "Octubre", "Noviembre", "Diciembre"],
];

// Iniciales de lunes a domingo.
pub const WEEKDAYS: [[&str; 7]; 2] = [["M", "T", "W", "T", "F", "S", "S"], ["L", "M", "M", "J", "V", "S", "D"]];

pub fn month_name(m: u32, lang: Lang) -> &'static str {
    MONTHS[lang as usize][m as usize - 1]
}

pub fn weekday_initial(wd: usize, lang: Lang) -> &'static str {
    WEEKDAYS[lang as usize][wd]
}

// `es` solo si el idioma pedido (o el de pantalla de Windows) es español; cualquier otro cae en inglés.
pub fn lang_of(locale: &str) -> Lang {
    if locale.to_lowercase().starts_with("es") { Lang::Es } else { Lang::En }
}

// el idioma de pantalla, no el formato regional; 0x0A es español en los 10 bits bajos del LANGID
fn display_locale(langid: u16) -> &'static str {
    if langid & 0x3ff == 0x0a { "es" } else { "en" }
}

fn resolve(env: Option<&str>, saved: Option<&str>, langid: u16) -> Lang {
    let saved = saved.map(str::trim).filter(|s| matches!(*s, "es" | "en"));
    lang_of(env.filter(|s| !s.is_empty()).or(saved).unwrap_or(display_locale(langid)))
}

const UNREAD: u8 = u8::MAX;
static LANG: AtomicU8 = AtomicU8::new(UNREAD);

// true si el idioma cambió respecto del que ya se estaba usando
pub fn refresh(root: Option<&Path>) -> bool {
    let env = std::env::var("WINARCHY_LANG").ok();
    let saved = match root.map(|r| std::fs::read_to_string(r.join("state").join("lang"))) {
        // ocupado por quien lo escribe: el próximo tick lo lee
        Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound && LANG.load(Ordering::Relaxed) != UNREAD => return false,
        found => found.and_then(Result::ok),
    };
    let now = resolve(env.as_deref(), saved.as_deref(), unsafe { GetUserDefaultUILanguage() }) as u8;
    let before = LANG.swap(now, Ordering::Relaxed);
    before != UNREAD && before != now
}

pub fn lang() -> Lang {
    if LANG.load(Ordering::Relaxed) == UNREAD {
        refresh(None);
    }
    if LANG.load(Ordering::Relaxed) == Lang::Es as u8 { Lang::Es } else { Lang::En }
}

pub fn t_in(k: K, lang: Lang) -> &'static str {
    k.text(lang)
}

pub fn t(k: K) -> &'static str {
    k.text(lang())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_language_is_spanish_for_any_spanish_region() {
        assert_eq!(display_locale(0x2c0a), "es");
        assert_eq!(display_locale(0x0c0a), "es");
        assert_eq!(display_locale(0x0409), "en");
    }

    #[test]
    fn spanish_only_for_spanish_locales() {
        assert_eq!(lang_of("es-AR"), Lang::Es);
        assert_eq!(lang_of("ES"), Lang::Es);
        assert_eq!(lang_of("en-US"), Lang::En);
        assert_eq!(lang_of("pt-BR"), Lang::En);
        assert_eq!(lang_of(""), Lang::En);
    }

    #[test]
    fn the_variable_wins_over_the_saved_language_and_that_over_windows() {
        assert_eq!(resolve(Some("en"), Some("es"), 0x0c0a), Lang::En);
        assert_eq!(resolve(None, Some("es\r\n"), 0x0409), Lang::Es);
        assert_eq!(resolve(Some(""), Some("en"), 0x0c0a), Lang::En);
        assert_eq!(resolve(None, None, 0x0c0a), Lang::Es);
        assert_eq!(resolve(None, Some("auto"), 0x0409), Lang::En);
        assert_eq!(resolve(None, Some(""), 0x0c0a), Lang::Es);
    }

    #[test]
    fn brand_button_names_start_and_the_winarchy_context_menu_in_both_languages() {
        assert_eq!(t_in(K::StartMenu, Lang::En), "Start · right-click: Winarchy menu");
        assert_eq!(t_in(K::StartMenu, Lang::Es), "Inicio · clic derecho: menú de Winarchy");
    }

    #[test]
    fn every_text_exists_in_both_languages() {
        for k in K::ALL {
            assert!(!t_in(*k, Lang::En).is_empty() && !t_in(*k, Lang::Es).is_empty(), "{k:?}");
        }
        assert_eq!(t_in(K::Speaking, Lang::Es), "Hablando");
        assert_eq!(t_in(K::Speaking, Lang::En), "Speaking");
    }
}
