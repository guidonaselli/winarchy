//! Apagar y reiniciar como el menú de Windows.

use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_SHUTDOWN_IS_SCHEDULED, ERROR_SHUTDOWN_USERS_LOGGED_ON, ERROR_SUCCESS, HANDLE, LUID};
use windows::Win32::Security::{AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::System::Shutdown::{InitiateShutdownW, SHTDN_REASON_FLAG_PLANNED, SHUTDOWN_ARSO, SHUTDOWN_FLAGS, SHUTDOWN_POWEROFF, SHUTDOWN_RESTART, SHUTDOWN_RESTARTAPPS};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

// ARSO inicia la sesión bloqueada al prender; las apps solo se reabren si el usuario lo pidió en Windows
fn flags(restart: bool, restart_apps: bool) -> SHUTDOWN_FLAGS {
    let base = SHUTDOWN_ARSO | if restart { SHUTDOWN_RESTART } else { SHUTDOWN_POWEROFF };
    if restart_apps { base | SHUTDOWN_RESTARTAPPS } else { base }
}

fn restart_apps() -> bool {
    let (mut value, mut size) = (0u32, 4u32);
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, w!(r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon"), w!("RestartApps"), RRF_RT_REG_DWORD, None, Some((&mut value as *mut u32).cast()), Some(&mut size)) == ERROR_SUCCESS && value == 1
    }
}

fn enable_shutdown_privilege() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut luid = LUID::default();
        let found = LookupPrivilegeValueW(None, w!("SeShutdownPrivilege"), &mut luid).is_ok();
        let privileges = TOKEN_PRIVILEGES { PrivilegeCount: 1, Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }] };
        // AdjustTokenPrivileges devuelve éxito aunque no asigne: hay que mirar el último error
        let enabled = found && AdjustTokenPrivileges(token, false, Some(&privileges), 0, None, None).is_ok() && GetLastError() == ERROR_SUCCESS;
        let _ = CloseHandle(token);
        enabled
    }
}

pub(crate) fn off(restart: bool) {
    enable_shutdown_privilege();
    let code = unsafe { InitiateShutdownW(None, None, 0, flags(restart, restart_apps()), SHTDN_REASON_FLAG_PLANNED) };
    if code == 0 {
        return;
    }
    if let Some(host) = crate::HOST.get() {
        crate::boot_log(&host.root, &format!("shutdown refused: InitiateShutdownW={code}"));
    }
    let Some(verb) = fallback_verb(code, restart) else {
        crate::notify(crate::i18n::t(crate::i18n::K::PowerRefused));
        return;
    };
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("shutdown.exe").args([verb, "/t", "0"]).creation_flags(0x0800_0000).spawn();
}

// con otra sesión abierta o un apagado programado, shutdown.exe fallaría igual sin avisar
fn fallback_verb(code: u32, restart: bool) -> Option<&'static str> {
    if code == ERROR_SHUTDOWN_USERS_LOGGED_ON.0 || code == ERROR_SHUTDOWN_IS_SCHEDULED.0 {
        return None;
    }
    Some(if restart { "/r" } else { "/s" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_ask_for_sign_in_and_reopen_apps_only_when_asked() {
        assert_eq!(flags(false, false).0, 0x2008);
        assert_eq!(flags(true, false).0, 0x2004);
        assert_eq!(flags(true, true).0, 0x2084);
    }

    #[test]
    fn a_refusal_falls_back_to_the_same_action_unless_it_would_fail_too() {
        assert_eq!(fallback_verb(5, false), Some("/s"));
        assert_eq!(fallback_verb(5, true), Some("/r"));
        assert_eq!(fallback_verb(1190, false), None);
        assert_eq!(fallback_verb(1191, true), None);
    }

    #[test]
    fn the_shutdown_privilege_can_be_enabled() {
        assert!(enable_shutdown_privilege());
    }
}
