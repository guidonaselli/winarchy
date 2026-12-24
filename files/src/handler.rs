// Makes Files the program Windows starts for folders (Win+R, `start`, shortcuts to folders) by writing per-user class
// overrides. Machine-wide keys are never touched, and the previous state is saved so it can be put back exactly.

const CLASSES: [&str; 3] = ["Folder", "Directory", "Drive"];
const USER_CLASSES: &str = r"Software\Classes";
const BACKUP: &str = r"Software\Winarchy\Files\HandlerBackup";
// stored for a value that did not exist, so restoring can tell it apart from an empty one
const ABSENT: &str = "\u{0}absent";

#[cfg(windows)]
mod registry {
    use windows::{
        Win32::{
            Foundation::ERROR_SUCCESS,
            System::Registry::{
                HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegDeleteTreeW,
                RegDeleteValueW, RegOpenKeyExW, RegQueryInfoKeyW, RegQueryValueExW, RegSetValueExW,
            },
        },
        core::PCWSTR,
    };

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    pub fn set(key: &str, name: &str, value: &str) -> Result<(), String> {
        unsafe {
            let mut handle = HKEY::default();
            RegCreateKeyExW(HKEY_CURRENT_USER, PCWSTR(wide(key).as_ptr()), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut handle, None)
                .ok()
                .map_err(|error| format!("{key}: {error}"))?;
            let data: Vec<u8> = wide(value).iter().flat_map(|unit| unit.to_le_bytes()).collect();
            let result = RegSetValueExW(handle, PCWSTR(wide(name).as_ptr()), None, REG_SZ, Some(&data)).ok().map_err(|error| format!("{key}: {error}"));
            let _ = RegCloseKey(handle);
            result
        }
    }

    pub fn get(key: &str, name: &str) -> Option<String> {
        unsafe {
            let mut handle = HKEY::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(wide(key).as_ptr()), None, KEY_READ, &mut handle) != ERROR_SUCCESS {
                return None;
            }
            let mut size = 0u32;
            let name = wide(name);
            let probe = RegQueryValueExW(handle, PCWSTR(name.as_ptr()), None, None, None, Some(&mut size));
            let mut buffer = vec![0u8; size as usize];
            let found = probe == ERROR_SUCCESS
                && RegQueryValueExW(handle, PCWSTR(name.as_ptr()), None, None, Some(buffer.as_mut_ptr()), Some(&mut size)) == ERROR_SUCCESS;
            let _ = RegCloseKey(handle);
            found.then(|| {
                let units: Vec<u16> = buffer[..size as usize].as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
                String::from_utf16_lossy(&units).trim_end_matches('\0').to_owned()
            })
        }
    }

    pub fn delete_tree(key: &str) {
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(wide(key).as_ptr()));
        }
    }

    pub fn delete_value(key: &str, name: &str) {
        unsafe {
            let mut handle = HKEY::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(wide(key).as_ptr()), None, KEY_WRITE, &mut handle) == ERROR_SUCCESS {
                let _ = RegDeleteValueW(handle, PCWSTR(wide(name).as_ptr()));
                let _ = RegCloseKey(handle);
            }
        }
    }

    // Entries added by other programs survive: RegDeleteKeyW alone would take their values.
    pub fn delete_if_empty(key: &str) {
        unsafe {
            let mut handle = HKEY::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(wide(key).as_ptr()), None, KEY_READ, &mut handle) != ERROR_SUCCESS {
                return;
            }
            let (mut keys, mut values) = (0, 0);
            let asked = RegQueryInfoKeyW(handle, None, None, None, Some(&mut keys), None, None, Some(&mut values), None, None, None, None);
            let _ = RegCloseKey(handle);
            if asked != ERROR_SUCCESS || keys + values > 0 {
                return;
            }
            let _ = RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(wide(key).as_ptr()));
        }
    }
}

#[cfg(not(windows))]
mod registry {
    pub fn set(_: &str, _: &str, _: &str) -> Result<(), String> {
        Err("The folder handler is supported only on Windows".to_owned())
    }
    pub fn get(_: &str, _: &str) -> Option<String> {
        None
    }
    pub fn delete_tree(_: &str) {}
    pub fn delete_value(_: &str, _: &str) {}
    pub fn delete_if_empty(_: &str) {}
}

fn command_line(exe: &std::path::Path) -> String {
    format!("\"{}\" \"%1\"", exe.display())
}

pub fn register(exe: &std::path::Path) -> Result<(), String> {
    register_at(USER_CLASSES, BACKUP, exe)
}

pub fn unregister() -> Result<(), String> {
    unregister_at(USER_CLASSES, BACKUP)
}

pub fn is_registered(exe: &std::path::Path) -> bool {
    CLASSES.iter().all(|class| registry::get(&format!(r"{USER_CLASSES}\{class}\shell\open\command"), "").as_deref() == Some(command_line(exe).as_str()))
}

fn register_at(classes: &str, backup: &str, exe: &std::path::Path) -> Result<(), String> {
    for class in CLASSES {
        let shell = format!(r"{classes}\{class}\shell");
        let command = format!(r"{shell}\open\command");
        let saved = format!(r"{backup}\{class}");
        // a second registration must not replace the saved original with our own entries
        if registry::get(&saved, "shell").is_none() {
            // `shell` goes last: its presence marks a complete backup
            registry::set(&saved, "command", &registry::get(&command, "").unwrap_or_else(|| ABSENT.to_owned()))?;
            registry::set(&saved, "shell", &registry::get(&shell, "").unwrap_or_else(|| ABSENT.to_owned()))?;
        }
        registry::set(&shell, "", "open")?;
        registry::set(&command, "", &command_line(exe))?;
    }
    Ok(())
}

fn unregister_at(classes: &str, backup: &str) -> Result<(), String> {
    for class in CLASSES {
        let shell = format!(r"{classes}\{class}\shell");
        let command = format!(r"{shell}\open\command");
        let saved = format!(r"{backup}\{class}");
        let (Some(shell_default), Some(command_default)) = (registry::get(&saved, "shell"), registry::get(&saved, "command")) else {
            continue;
        };
        if command_default == ABSENT {
            registry::delete_tree(&format!(r"{shell}\open"));
        } else {
            registry::set(&command, "", &command_default)?;
        }
        if shell_default == ABSENT {
            registry::delete_value(&shell, "");
            registry::delete_if_empty(&shell);
        } else {
            registry::set(&shell, "", &shell_default)?;
        }
        registry::delete_tree(&saved);
    }
    registry::delete_if_empty(backup);
    Ok(())
}

/// What Files offers to open. Windows keeps the choice of the default program to the person.
const ARCHIVES: [&str; 14] = [".zip", ".7z", ".rar", ".tar", ".gz", ".tgz", ".xz", ".txz", ".zst", ".tzst", ".bz2", ".tbz2", ".001", ".cbz"];
const PROGRAM: &str = "Winarchy.Archive";
pub const APP_NAME: &str = "Winarchy Files";

/// Only adds entries of its own, so there is nothing of anyone else to save or put back.
pub fn register_archives(exe: &std::path::Path) -> Result<(), String> {
    register_archives_at("Software", exe)?;
    crate::shell::associations_changed();
    Ok(())
}

pub fn unregister_archives() {
    unregister_archives_at("Software");
    crate::shell::associations_changed();
}

fn register_archives_at(software: &str, exe: &std::path::Path) -> Result<(), String> {
    let program = format!(r"{software}\Classes\{PROGRAM}");
    let capabilities = format!(r"{software}\Winarchy\Files\Capabilities");
    registry::set(&program, "", crate::i18n::tr("Compressed archive"))?;
    registry::set(&format!(r"{program}\DefaultIcon"), "", &format!("\"{}\",0", exe.display()))?;
    registry::set(&format!(r"{program}\shell\open\command"), "", &format!("\"{}\" --archive \"%1\"", exe.display()))?;
    registry::set(&capabilities, "ApplicationName", APP_NAME)?;
    registry::set(&capabilities, "ApplicationDescription", crate::i18n::tr("Files and archives"))?;
    for kind in ARCHIVES {
        registry::set(&format!(r"{capabilities}\FileAssociations"), kind, PROGRAM)?;
        registry::set(&format!(r"{software}\Classes\{kind}\OpenWithProgids"), PROGRAM, "")?;
    }
    registry::set(&format!(r"{software}\RegisteredApplications"), APP_NAME, &capabilities)
}

fn unregister_archives_at(software: &str) {
    registry::delete_value(&format!(r"{software}\RegisteredApplications"), APP_NAME);
    registry::delete_tree(&format!(r"{software}\Winarchy\Files\Capabilities"));
    registry::delete_tree(&format!(r"{software}\Classes\{PROGRAM}"));
    for kind in ARCHIVES {
        let own = format!(r"{software}\Classes\{kind}");
        registry::delete_value(&format!(r"{own}\OpenWithProgids"), PROGRAM);
        registry::delete_if_empty(&format!(r"{own}\OpenWithProgids"));
        registry::delete_if_empty(&own);
    }
    for parent in [r"Winarchy\Files", "Winarchy"] {
        registry::delete_if_empty(&format!(r"{software}\{parent}"));
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn archives_register_beside_the_others_and_leave_no_trace() {
        const SOFTWARE: &str = r"Software\Winarchy\TestArchives";
        registry::delete_tree(SOFTWARE);
        let zip = format!(r"{SOFTWARE}\Classes\.zip\OpenWithProgids");
        registry::set(&zip, "WinRAR.ZIP", "").unwrap();
        registry::set(&format!(r"{SOFTWARE}\Classes\.rar"), "", "WinRAR").unwrap();
        let exe = std::path::Path::new(r"C:\Files app\winarchy-files.exe");
        register_archives_at(SOFTWARE, exe).unwrap();
        register_archives_at(SOFTWARE, exe).unwrap();
        assert_eq!(registry::get(&format!(r"{SOFTWARE}\Classes\{PROGRAM}\shell\open\command"), "").unwrap(), r#""C:\Files app\winarchy-files.exe" --archive "%1""#);
        let capabilities = registry::get(&format!(r"{SOFTWARE}\RegisteredApplications"), APP_NAME).unwrap();
        assert_eq!(registry::get(&format!(r"{capabilities}\FileAssociations"), ".7z").as_deref(), Some(PROGRAM));
        assert_eq!(registry::get(&zip, PROGRAM).as_deref(), Some(""));
        assert_eq!(registry::get(&format!(r"{SOFTWARE}\Classes\.rar"), "").as_deref(), Some("WinRAR"));
        unregister_archives_at(SOFTWARE);
        assert_eq!((registry::get(&zip, "WinRAR.ZIP").as_deref(), registry::get(&zip, PROGRAM)), (Some(""), None));
        assert_eq!(registry::get(&format!(r"{SOFTWARE}\Classes\.rar"), "").as_deref(), Some("WinRAR"));
        assert!(registry::get(&format!(r"{SOFTWARE}\Classes\.7z\OpenWithProgids"), PROGRAM).is_none() && registry::get(&capabilities, "ApplicationName").is_none());
        registry::delete_tree(SOFTWARE);
    }

    const TEST_CLASSES: &str = r"Software\Winarchy\Test\Classes";
    const TEST_BACKUP: &str = r"Software\Winarchy\Test\Backup";

    #[test]
    fn register_then_unregister_restores_the_previous_state() {
        let exe = std::path::Path::new(r"C:\Apps\Files\files.exe");
        registry::delete_tree(r"Software\Winarchy\Test");
        registry::set(&format!(r"{TEST_CLASSES}\Directory\shell\open\command"), "", r#""C:\Other\other.exe" "%1""#).unwrap();

        register_at(TEST_CLASSES, TEST_BACKUP, exe).unwrap();
        register_at(TEST_CLASSES, TEST_BACKUP, exe).unwrap();
        assert_eq!(registry::get(&format!(r"{TEST_CLASSES}\Folder\shell\open\command"), "").as_deref(), Some(r#""C:\Apps\Files\files.exe" "%1""#));
        assert_eq!(registry::get(&format!(r"{TEST_CLASSES}\Drive\shell"), "").as_deref(), Some("open"));

        unregister_at(TEST_CLASSES, TEST_BACKUP).unwrap();
        assert_eq!(registry::get(&format!(r"{TEST_CLASSES}\Directory\shell\open\command"), "").as_deref(), Some(r#""C:\Other\other.exe" "%1""#));
        assert_eq!(registry::get(&format!(r"{TEST_CLASSES}\Folder\shell\open\command"), ""), None);
        assert_eq!(registry::get(&format!(r"{TEST_CLASSES}\Drive\shell"), ""), None);
        assert_eq!(registry::get(&format!(r"{TEST_BACKUP}\Folder"), "shell"), None);
        registry::delete_tree(r"Software\Winarchy\Test");
    }
}
