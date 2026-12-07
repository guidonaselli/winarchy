// "Show in folder" (SHOpenFolderAndSelectItems) looks for the folder in Windows' IShellWindows table and hands the item to
// the view registered there. Each tab's folder is registered, so Windows selects in this window instead of starting another.
use std::path::{Path, PathBuf};
use std::rc::Rc;

use windows::{
    Win32::{
        Foundation::{E_NOINTERFACE, E_NOTIMPL, HWND, LPARAM, RECT, RPC_E_DISCONNECTED, SHANDLE_PTR, S_FALSE, VARIANT_BOOL, VARIANT_TRUE},
        System::{
            Com::{CLSCTX_ALL, CoCreateInstance, DISPATCH_FLAGS, DISPPARAMS, EXCEPINFO, IDispatch, IDispatch_Impl, IServiceProvider, IServiceProvider_Impl, ITypeInfo},
            Ole::IOleWindow_Impl,
            Threading::{GetCurrentProcessId, GetCurrentThreadId},
            Variant::{InitVariantFromBuffer, VARIANT},
        },
        UI::{
            Controls::LPFNSVADDPROPSHEETPAGE,
            Shell::{
                Common::ITEMIDLIST, FOLDERSETTINGS, ILCombine, ILCreateFromPathW, ILFree, ILGetSize, IShellBrowser, IShellView, IShellView_Impl, IShellWindows, IWebBrowser_Impl, IWebBrowserApp,
                IWebBrowserApp_Impl, SHGetPathFromIDListEx, SWC_BROWSER, ShellWindows, _SVGIO,
            },
            WindowsAndMessaging::{EnumWindows, GetClassNameW, GetWindowThreadProcessId, MSG},
        },
    },
    core::{BOOL, BSTR, GUID, HRESULT, HSTRING, IUnknownImpl, Interface, PCWSTR, Ref, Result, implement},
};

// Called on the UI thread with the registered folder, the item to select and whether it replaces the selection.
pub type Reveal = Rc<dyn Fn(PathBuf, PathBuf, bool)>;

const SVSI_DESELECTOTHERS: u32 = 0x4;
const SERVER_UNAVAILABLE: HRESULT = HRESULT(0x800706BAu32 as i32);
const WINDOW_CLASS: &str = "WinUIDesktopWin32WindowClass";

pub struct Registry {
    windows: IShellWindows,
    window: HWND,
    reveal: Reveal,
    // None: registering failed, not retried while the folder stays open
    entries: Vec<(PathBuf, Option<i32>)>,
}

impl Registry {
    // None until the process has its window.
    pub fn new(reveal: Reveal) -> Option<Self> {
        let window = own_window()?;
        let windows = unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_ALL) }.ok()?;
        Some(Self { windows, window, reveal, entries: Vec::new() })
    }

    // shortcut: parsing a folder on a stalled network drive blocks the UI thread, move it to a worker if that is ever seen
    // false when the server is gone and the registry has to be rebuilt
    pub fn sync(&mut self, folders: &[PathBuf]) -> bool {
        let windows = &self.windows;
        self.entries.retain(|(folder, cookie)| {
            let keep = folders.contains(folder);
            if let (false, Some(cookie)) = (keep, cookie) {
                let _ = unsafe { windows.Revoke(*cookie) };
            }
            keep
        });
        for folder in folders {
            if !self.entries.iter().any(|(known, _)| known == folder) {
                match self.register(folder) {
                    Err(error) if error.code() == RPC_E_DISCONNECTED || error.code() == SERVER_UNAVAILABLE => return false,
                    outcome => self.entries.push((folder.clone(), outcome.ok())),
                }
            }
        }
        true
    }

    fn register(&self, folder: &Path) -> Result<i32> {
        let location = Pidl::parse(folder)?;
        let view: IWebBrowserApp = View { folder: folder.to_path_buf(), window: self.window, reveal: self.reveal.clone() }.into();
        let view: IDispatch = view.cast()?;
        unsafe {
            let bytes = InitVariantFromBuffer(location.0.cast(), ILGetSize(Some(location.0)))?;
            // pending first: a caller that started this process looks the folder up the moment the window registers
            let _ = self.windows.RegisterPending(GetCurrentThreadId() as i32, &bytes, &VARIANT::default(), SWC_BROWSER);
            let cookie = self.windows.Register(&view, self.window.0 as usize as i32, SWC_BROWSER)?;
            if let Err(error) = self.windows.OnNavigate(cookie, &bytes) {
                let _ = self.windows.Revoke(cookie);
                return Err(error);
            }
            // without it Windows does not find the entry
            let _ = self.windows.OnActivated(cookie, VARIANT_TRUE);
            // releases a caller that started this process and is waiting for the folder
            let _ = self.windows.OnCreated(cookie, &view);
            Ok(cookie)
        }
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        let _ = self.sync(&[]);
    }
}

struct Pidl(*mut ITEMIDLIST);

impl Pidl {
    fn parse(path: &Path) -> Result<Self> {
        let pidl = unsafe { ILCreateFromPathW(&HSTRING::from(path.as_os_str())) };
        if pidl.is_null() { Err(E_NOTIMPL.into()) } else { Ok(Self(pidl)) }
    }
}

impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe { ILFree(Some(self.0)) };
    }
}

// The full path of `child`, an item id relative to `folder`.
fn child_path(folder: &Path, child: *const ITEMIDLIST) -> Option<PathBuf> {
    let parent = Pidl::parse(folder).ok()?;
    let mut buffer = [0u16; 32768];
    unsafe {
        let full = ILCombine(Some(parent.0), Some(child));
        if full.is_null() {
            return None;
        }
        let found = SHGetPathFromIDListEx(full, &mut buffer, Default::default()).as_bool();
        ILFree(Some(full));
        found.then(|| PathBuf::from(String::from_utf16_lossy(&buffer[..buffer.iter().position(|unit| *unit == 0).unwrap_or(0)])))
    }
}

fn own_window() -> Option<HWND> {
    unsafe extern "system" fn find(window: HWND, data: LPARAM) -> BOOL {
        let mut process = 0;
        let mut name = [0u16; 64];
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut process));
            let length = GetClassNameW(window, &mut name) as usize;
            if process == GetCurrentProcessId() && String::from_utf16_lossy(&name[..length]) == WINDOW_CLASS {
                *(data.0 as *mut HWND) = window;
                return false.into();
            }
        }
        true.into()
    }
    let mut window = HWND::default();
    let _ = unsafe { EnumWindows(Some(find), LPARAM(&mut window as *mut HWND as isize)) };
    (!window.0.is_null()).then_some(window)
}

// Only HWND, Document, QueryService and SelectItem are used by Windows (measured); the rest of the interfaces is unimplemented.
#[implement(IWebBrowserApp, IServiceProvider, IShellView)]
struct View {
    folder: PathBuf,
    window: HWND,
    reveal: Reveal,
}

fn unsupported<T>() -> Result<T> {
    Err(E_NOTIMPL.into())
}

impl IServiceProvider_Impl for View_Impl {
    fn QueryService(&self, _service: *const GUID, riid: *const GUID, object: *mut *mut core::ffi::c_void) -> Result<()> {
        let view: IShellView = self.to_interface();
        unsafe { view.query(riid, object).ok().map_err(|_| E_NOINTERFACE.into()) }
    }
}

impl IShellView_Impl for View_Impl {
    fn SelectItem(&self, item: *const ITEMIDLIST, flags: u32) -> Result<()> {
        // joined to the tab's own folder, so it compares equal to the listing whatever casing the caller used
        if let Some(path) = child_path(&self.folder, item).and_then(|path| path.file_name().map(|name| self.folder.join(name))) {
            (self.reveal)(self.folder.clone(), path, flags & SVSI_DESELECTOTHERS != 0);
        }
        Ok(())
    }
    fn TranslateAccelerator(&self, _: *const MSG) -> HRESULT {
        S_FALSE
    }
    fn EnableModeless(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
    fn UIActivate(&self, _: u32) -> Result<()> {
        Ok(())
    }
    fn Refresh(&self) -> Result<()> {
        Ok(())
    }
    fn CreateViewWindow(&self, _: Ref<IShellView>, _: *const FOLDERSETTINGS, _: Ref<IShellBrowser>, _: *const RECT) -> Result<HWND> {
        unsupported()
    }
    fn DestroyViewWindow(&self) -> Result<()> {
        unsupported()
    }
    fn GetCurrentInfo(&self) -> Result<FOLDERSETTINGS> {
        unsupported()
    }
    fn AddPropertySheetPages(&self, _: u32, _: LPFNSVADDPROPSHEETPAGE, _: LPARAM) -> Result<()> {
        unsupported()
    }
    fn SaveViewState(&self) -> Result<()> {
        Ok(())
    }
    fn GetItemObject(&self, _: &_SVGIO, _: *const GUID, _: *mut *mut core::ffi::c_void) -> Result<()> {
        unsupported()
    }
}

impl IOleWindow_Impl for View_Impl {
    fn GetWindow(&self) -> Result<HWND> {
        Ok(self.window)
    }
    fn ContextSensitiveHelp(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}

impl IDispatch_Impl for View_Impl {
    fn GetTypeInfoCount(&self) -> Result<u32> {
        Ok(0)
    }
    fn GetTypeInfo(&self, _: u32, _: u32) -> Result<ITypeInfo> {
        unsupported()
    }
    fn GetIDsOfNames(&self, _: *const GUID, _: *const PCWSTR, _: u32, _: u32, _: *mut i32) -> Result<()> {
        unsupported()
    }
    fn Invoke(&self, _: i32, _: *const GUID, _: u32, _: DISPATCH_FLAGS, _: *const DISPPARAMS, _: *mut VARIANT, _: *mut EXCEPINFO, _: *mut u32) -> Result<()> {
        unsupported()
    }
}

impl IWebBrowserApp_Impl for View_Impl {
    fn HWND(&self) -> Result<SHANDLE_PTR> {
        Ok(SHANDLE_PTR(self.window.0 as _))
    }
    fn Quit(&self) -> Result<()> {
        unsupported()
    }
    fn ClientToWindow(&self, _: *mut i32, _: *mut i32) -> Result<()> {
        unsupported()
    }
    fn PutProperty(&self, _: &BSTR, _: &VARIANT) -> Result<()> {
        unsupported()
    }
    fn GetProperty(&self, _: &BSTR) -> Result<VARIANT> {
        unsupported()
    }
    fn Name(&self) -> Result<BSTR> {
        Ok(BSTR::from("Winarchy Files"))
    }
    fn FullName(&self) -> Result<BSTR> {
        unsupported()
    }
    fn Path(&self) -> Result<BSTR> {
        unsupported()
    }
    fn Visible(&self) -> Result<VARIANT_BOOL> {
        Ok(VARIANT_TRUE)
    }
    fn SetVisible(&self, _: VARIANT_BOOL) -> Result<()> {
        unsupported()
    }
    fn StatusBar(&self) -> Result<VARIANT_BOOL> {
        unsupported()
    }
    fn SetStatusBar(&self, _: VARIANT_BOOL) -> Result<()> {
        unsupported()
    }
    fn StatusText(&self) -> Result<BSTR> {
        unsupported()
    }
    fn SetStatusText(&self, _: &BSTR) -> Result<()> {
        unsupported()
    }
    fn ToolBar(&self) -> Result<i32> {
        unsupported()
    }
    fn SetToolBar(&self, _: i32) -> Result<()> {
        unsupported()
    }
    fn MenuBar(&self) -> Result<VARIANT_BOOL> {
        unsupported()
    }
    fn SetMenuBar(&self, _: VARIANT_BOOL) -> Result<()> {
        unsupported()
    }
    fn FullScreen(&self) -> Result<VARIANT_BOOL> {
        unsupported()
    }
    fn SetFullScreen(&self, _: VARIANT_BOOL) -> Result<()> {
        unsupported()
    }
}

impl IWebBrowser_Impl for View_Impl {
    fn Document(&self) -> Result<IDispatch> {
        let app: IWebBrowserApp = self.to_interface();
        app.cast()
    }
    fn GoBack(&self) -> Result<()> {
        unsupported()
    }
    fn GoForward(&self) -> Result<()> {
        unsupported()
    }
    fn GoHome(&self) -> Result<()> {
        unsupported()
    }
    fn GoSearch(&self) -> Result<()> {
        unsupported()
    }
    fn Navigate(&self, _: &BSTR, _: *const VARIANT, _: *const VARIANT, _: *const VARIANT, _: *const VARIANT) -> Result<()> {
        unsupported()
    }
    fn Refresh(&self) -> Result<()> {
        unsupported()
    }
    fn Refresh2(&self, _: *const VARIANT) -> Result<()> {
        unsupported()
    }
    fn Stop(&self) -> Result<()> {
        unsupported()
    }
    fn Application(&self) -> Result<IDispatch> {
        unsupported()
    }
    fn Parent(&self) -> Result<IDispatch> {
        unsupported()
    }
    fn Container(&self) -> Result<IDispatch> {
        unsupported()
    }
    fn TopLevelContainer(&self) -> Result<VARIANT_BOOL> {
        unsupported()
    }
    fn Type(&self) -> Result<BSTR> {
        unsupported()
    }
    fn Left(&self) -> Result<i32> {
        unsupported()
    }
    fn SetLeft(&self, _: i32) -> Result<()> {
        unsupported()
    }
    fn Top(&self) -> Result<i32> {
        unsupported()
    }
    fn SetTop(&self, _: i32) -> Result<()> {
        unsupported()
    }
    fn Width(&self) -> Result<i32> {
        unsupported()
    }
    fn SetWidth(&self, _: i32) -> Result<()> {
        unsupported()
    }
    fn Height(&self) -> Result<i32> {
        unsupported()
    }
    fn SetHeight(&self, _: i32) -> Result<()> {
        unsupported()
    }
    fn LocationName(&self) -> Result<BSTR> {
        unsupported()
    }
    fn LocationURL(&self) -> Result<BSTR> {
        unsupported()
    }
    fn Busy(&self) -> Result<VARIANT_BOOL> {
        Ok(VARIANT_BOOL(0))
    }
}
