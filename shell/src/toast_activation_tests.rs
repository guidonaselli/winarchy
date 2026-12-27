use super::*;
use std::sync::mpsc::{channel, Sender};
use windows::core::{implement, Interface, IUnknown};
use windows::Win32::Foundation::{BOOL, CLASS_E_NOAGGREGATION};
use windows::Win32::System::Com::{CoRegisterClassObject, CoRevokeClassObject, IClassFactory, IClassFactory_Impl, IPersistFile, CLSCTX_INPROC_SERVER, REGCLS_MULTIPLEUSE};
use windows::Win32::UI::Notifications::{INotificationActivationCallback_Impl, NOTIFICATION_USER_INPUT_DATA};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

const APP: &str = "Winarchy.Test.Activator";

#[implement(INotificationActivationCallback)]
struct App(Sender<(String, String)>);

impl INotificationActivationCallback_Impl for App_Impl {
    fn Activate(&self, app: &PCWSTR, argument: &PCWSTR, _: *const NOTIFICATION_USER_INPUT_DATA, _: u32) -> windows::core::Result<()> {
        let _ = unsafe { self.0.send((app.to_string().unwrap(), argument.to_string().unwrap())) };
        Ok(())
    }
}

#[implement(IClassFactory)]
struct Factory(Sender<(String, String)>);

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Option<&IUnknown>, iid: *const GUID, object: *mut *mut std::ffi::c_void) -> windows::core::Result<()> {
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let app: IUnknown = App(self.0.clone()).into();
        unsafe { app.query(iid, object).ok() }
    }
    fn LockServer(&self, _: BOOL) -> windows::core::Result<()> {
        Ok(())
    }
}

#[test]
fn the_app_that_sent_the_toast_gets_its_argument() {
    let class = GUID::new().unwrap();
    let (sender, received) = channel();
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
        let factory: IClassFactory = Factory(sender).into();
        let cookie = CoRegisterClassObject(&class, &factory, CLSCTX_LOCAL_SERVER, REGCLS_MULTIPLEUSE).unwrap();
        activate(class, APP, "0|1|Default|https://example.com/").unwrap();
        CoRevokeClassObject(cookie).unwrap();
        CoUninitialize();
    }
    assert_eq!(received.try_recv().unwrap(), (APP.to_owned(), "0|1|Default|https://example.com/".to_owned()));
}

#[test]
fn a_window_left_hidden_in_front_is_brought_to_view() {
    let found = |before, reads: &[(isize, bool)]| {
        let mut reads = reads.iter().copied().chain(std::iter::repeat(*reads.last().unwrap()));
        hidden_in_front(before, || reads.next().unwrap())
    };
    assert_eq!(found(1, &[(1, false), (2, true), (2, true)]), Some(2));
    // komorebi la siguió, o la app ya estaba a la vista
    assert_eq!(found(1, &[(2, true), (2, false)]), None);
    assert_eq!(found(1, &[(2, false)]), None);
    // la que ya estaba al frente antes del clic no es la que abrió el aviso
    assert_eq!(found(1, &[(1, true)]), None);
}

#[test]
fn the_activator_comes_from_the_shortcut_with_the_same_app_id() {
    use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_AppUserModel_ToastActivatorCLSID};
    use windows::Win32::System::Com::StructuredStorage::InitPropVariantFromCLSID;
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    let class = GUID::new().unwrap();
    let root = std::env::temp_dir().join(format!("winarchy-toast-activator-{class:?}"));
    let folder = root.join("Vendor");
    std::fs::create_dir_all(&folder).unwrap();
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        link.SetPath(w!(r"C:\Windows\notepad.exe")).unwrap();
        let store: IPropertyStore = link.cast().unwrap();
        store.SetValue(&PKEY_AppUserModel_ID, &APP.into()).unwrap();
        store.SetValue(&PKEY_AppUserModel_ToastActivatorCLSID, &InitPropVariantFromCLSID(&class).unwrap()).unwrap();
        store.Commit().unwrap();
        link.cast::<IPersistFile>().unwrap().Save(&HSTRING::from(folder.join("app.lnk").as_os_str()), true).unwrap();
    }
    let found = (shortcut_activator(&root, APP), shortcut_activator(&root, "Winarchy.Test.Other"));
    unsafe { CoUninitialize() };
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(found, (Some(class), None));
}

#[test]
fn a_store_app_declares_its_activator_in_its_own_part_of_the_manifest() {
    let xml = r#"<Package><Applications><Application Id="Main" Executable="a.exe"><Extensions><desktop:Extension Category="windows.toastNotificationActivation">
        <desktop:ToastNotificationActivation ToastActivatorCLSID="BEBD6A5E-1B14-4a57-a195-c772d28b6d15" /></desktop:Extension></Extensions></Application>
        <Application
          Id="Tool" Executable="b.exe"/></Applications></Package>"#;
    assert_eq!(manifest_activator(xml, "main"), Some(GUID::from_u128(0xbebd6a5e_1b14_4a57_a195_c772d28b6d15)));
    assert_eq!(manifest_activator(xml, "Tool"), None);
    assert_eq!(manifest_activator(xml, "Other"), None);
}

#[test]
#[ignore = "muestra el activador de una app instalada en esta máquina: TOAST_APP"]
fn print_the_activator_of_an_installed_app() {
    println!("{:?}", activator(&std::env::var("TOAST_APP").unwrap_or_default()));
}
