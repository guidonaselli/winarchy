// El argumento de un toast solo lo entiende la app que lo mandó: Windows se lo entrega a su activador COM y, sin Explorer, le toca a la shell.

use crate::dock_menu::{activate_with_deadline, launch_or, ACTIVATION_DEADLINE};
use crate::wpn::{self, Toast};
use std::path::{Path, PathBuf};
use windows::core::{w, GUID, HSTRING, PCWSTR};
use windows::Win32::System::Com::{CoAllowSetForegroundWindow, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED};
use windows::Win32::UI::Notifications::INotificationActivationCallback;
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

// Abierto es atendido: sale del panel, y vuelve si no abre.
pub fn open(toast: Toast, target: String) {
    wpn::dismiss(&[toast.key()]);
    let sent = toast.app.clone().zip(toast.argument.clone());
    let failed: Box<dyn FnOnce() + Send> = Box::new(move || wpn::restore(toast));
    let Some((app, argument)) = sent else { return launch_or(&target, "", failed) };
    let before = unsafe { GetForegroundWindow() }.0 as isize;
    std::thread::spawn(move || {
        let Some(class) = activator(&app) else { return launch_or(&target, "", failed) };
        let name = app.clone();
        match activate_with_deadline(move || activate(class, &app, &argument).map_err(|e| e.code().0), ACTIVATION_DEADLINE) {
            Ok(()) => {
                if let Some(hidden) = hidden_in_front(before, foreground) {
                    crate::komorebi::bring_to_front(hidden);
                }
            }
            Err(Some(code)) => {
                log(&format!("toast activation failed: {name} hr=0x{:08X}", code as u32));
                launch_or(&target, "", failed);
            }
            // un plazo vencido puede completar después: abrir la app además daría dos ventanas
            Err(None) => {
                log(&format!("toast activation failed: {name} timeout"));
                crate::notify(crate::i18n::t(crate::i18n::K::LaunchFailed));
                failed();
            }
        }
    });
}

fn foreground() -> (isize, bool) {
    std::thread::sleep(std::time::Duration::from_millis(50));
    let front = unsafe { GetForegroundWindow() };
    (front.0 as isize, unsafe { crate::dock::off_view(front) })
}

// La app puede tomar el foco con su ventana escondida en otro workspace, y komorebi no siempre la sigue.
// Dos lecturas seguidas: en medio de un cambio de workspace la de antes figura al frente y escondida un instante.
fn hidden_in_front(before: isize, mut front: impl FnMut() -> (isize, bool)) -> Option<isize> {
    let mut last = None;
    for _ in 0..20 {
        let (window, hidden) = front();
        let found = (hidden && window != before).then_some(window);
        if found.is_some() && found == last {
            return found;
        }
        last = found;
    }
    None
}

fn log(text: &str) {
    if let Some(host) = crate::HOST.get() {
        crate::boot_log(&host.root, text);
    }
}

fn activate(class: GUID, app: &str, argument: &str) -> windows::core::Result<()> {
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED);
        let sent = CoCreateInstance::<_, INotificationActivationCallback>(&class, None, CLSCTX_LOCAL_SERVER).and_then(|callback| {
            // el clic fue en la shell: sin cederlo, la app no puede traer su ventana al frente
            if let Err(e) = CoAllowSetForegroundWindow(&callback, None) {
                log(&format!("toast activation: {app} may open behind, hr=0x{:08X}", e.code().0 as u32));
            }
            callback.Activate(&HSTRING::from(app), &HSTRING::from(argument), &[])
        });
        if com.is_ok() {
            CoUninitialize();
        }
        sent
    }
}

fn activator(app: &str) -> Option<GUID> {
    use windows::Win32::UI::Shell::{FOLDERID_CommonStartMenu, FOLDERID_StartMenu, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    if let Some((family, id)) = app.split_once('!') {
        return package_folders(family).iter().find_map(|folder| manifest_activator(&std::fs::read_to_string(folder.join("AppxManifest.xml")).ok()?, id));
    }
    registered_activator(app).or_else(|| unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED);
        let found = [FOLDERID_StartMenu, FOLDERID_CommonStartMenu].iter().find_map(|id| {
            let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
            let folder = path.to_string().ok();
            CoTaskMemFree(Some(path.0.cast()));
            shortcut_activator(Path::new(&folder?), app)
        });
        if com.is_ok() {
            CoUninitialize();
        }
        found
    })
}

fn package_folders(family: &str) -> Vec<PathBuf> {
    use windows::core::PWSTR;
    use windows::Win32::Storage::Packaging::Appx::{GetPackagePathByFullName, GetPackagesByPackageFamily};
    let family = HSTRING::from(family);
    let (mut count, mut len) = (0, 0);
    unsafe {
        // la primera llamada solo da los tamaños
        let _ = GetPackagesByPackageFamily(&family, &mut count, None, &mut len, PWSTR::null());
        let (mut names, mut text) = (vec![PWSTR::null(); count as usize], vec![0u16; len as usize]);
        if count == 0 || GetPackagesByPackageFamily(&family, &mut count, Some(names.as_mut_ptr()), &mut len, PWSTR(text.as_mut_ptr())).is_err() {
            return Vec::new();
        }
        names.iter().take(count as usize).filter_map(|name| {
            let mut path = [0u16; 1024];
            let mut len = path.len() as u32;
            GetPackagePathByFullName(PCWSTR(name.0), &mut len, PWSTR(path.as_mut_ptr())).ok().ok()?;
            Some(PCWSTR(path.as_ptr()).to_string().ok()?.into())
        }).collect()
    }
}

fn manifest_activator(xml: &str, id: &str) -> Option<GUID> {
    let app = xml.split("<Application").skip(1).find(|app| {
        app.starts_with(char::is_whitespace) && app.split('>').next().and_then(|tag| wpn::attribute(tag, "Id")).is_some_and(|found| found.eq_ignore_ascii_case(id))
    })?;
    let (_, rest) = app.split_once("ToastNotificationActivation")?;
    parse_class(wpn::attribute(rest.split('>').next()?, "ToastActivatorCLSID")?)
}

// el manifiesto lo trae sin llaves y el registro con ellas
fn parse_class(text: &str) -> Option<GUID> {
    let text = text.trim().trim_start_matches('{').trim_end_matches('}');
    unsafe { windows::Win32::System::Com::CLSIDFromString(&HSTRING::from(format!("{{{text}}}"))) }.ok()
}

fn registered_activator(app: &str) -> Option<GUID> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    // un id con ruta se registra con "/", porque "\" separa claves
    let key = HSTRING::from(format!(r"Software\Classes\AppUserModelId\{}", app.replace('\\', "/")));
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|hive| unsafe {
        let mut text = [0u16; 64];
        let mut len = std::mem::size_of_val(&text) as u32;
        RegGetValueW(hive, &key, w!("CustomActivator"), RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut len)).ok().ok()?;
        parse_class(&PCWSTR(text.as_ptr()).to_string().ok()?)
    })
}

fn shortcut_activator(folder: &Path, app: &str) -> Option<GUID> {
    use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ToastActivatorCLSID;
    use windows::Win32::System::Com::StructuredStorage::PropVariantToGUID;
    use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreFromParsingName, GPS_DEFAULT};
    if app.is_empty() {
        return None;
    }
    let wanted: Vec<u8> = app.encode_utf16().flat_map(u16::to_le_bytes).collect();
    std::fs::read_dir(folder).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            return shortcut_activator(&path, app);
        }
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
            return None;
        }
        // leer propiedades cuesta milisegundos por acceso directo: solo se abre el que nombra a la app
        let named = std::fs::read(&path).is_ok_and(|bytes| bytes.windows(wanted.len()).any(|part| part.eq_ignore_ascii_case(&wanted)));
        if !named {
            return None;
        }
        unsafe {
            let store: IPropertyStore = SHGetPropertyStoreFromParsingName(&HSTRING::from(path.as_os_str()), None, GPS_DEFAULT).ok()?;
            crate::dock::variant_string(&store).filter(|id| id.eq_ignore_ascii_case(app))?;
            // sin la propiedad devuelve el GUID nulo, no un error
            PropVariantToGUID(&store.GetValue(&PKEY_AppUserModel_ToastActivatorCLSID).ok()?).ok().filter(|class| *class != GUID::zeroed())
        }
    })
}

#[cfg(test)]
#[path = "toast_activation_tests.rs"]
mod tests;
