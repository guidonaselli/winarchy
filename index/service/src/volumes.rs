// Discos internos NTFS. Un disco que se puede desenchufar queda afuera: leer su diario impediría expulsarlo.
use fmf_runtime::engine::Engine;
use std::fs::OpenOptions;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::*;
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;

pub fn internal() -> Vec<String> {
    let system = system_drive();
    Engine::list_ntfs_volumes().into_iter().filter(|v| Some(v) == system.as_ref() || !bus(v).is_some_and(detachable)).collect()
}

fn detachable(bus: i32) -> bool {
    [BusTypeUsb, BusType1394, BusTypeSd, BusTypeMmc, BusTypeVirtual, BusTypeFileBackedVirtual].contains(&bus)
}

fn system_drive() -> Option<String> {
    let mut path = [0; 260];
    let len = unsafe { GetSystemWindowsDirectoryW(path.as_mut_ptr(), 260) } as usize;
    path.get(..2).filter(|_| len > 2).map(String::from_utf16_lossy)
}

fn bus(volume: &str) -> Option<i32> {
    let file = OpenOptions::new().access_mode(0).share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE).open(format!(r"\\.\{volume}")).ok()?;
    let query = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceProperty, QueryType: PropertyStandardQuery, AdditionalParameters: [0] };
    let mut out = STORAGE_DEVICE_DESCRIPTOR::default();
    let mut got = 0;
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&raw const query).cast(),
            size_of_val(&query) as u32,
            (&raw mut out).cast(),
            size_of_val(&out) as u32,
            &mut got,
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(out.BusType)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_disk_is_always_there_and_what_can_be_unplugged_is_not() {
        let system = system_drive().unwrap();
        assert!(internal().contains(&system));
        assert!(bus(&system).is_some());
        assert!(detachable(BusTypeUsb) && !detachable(BusTypeNvme) && !detachable(BusTypeSata) && !detachable(BusTypeRAID));
    }
}
