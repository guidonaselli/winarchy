//! The only code that creates extracted files. Everything is opened relative to a folder handle that is held
//! without delete sharing, so nothing on the way can be swapped for a link while a job runs.

use crate::{Control, Entry, Error, Result, Target, names};
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Write},
    os::windows::{ffi::OsStrExt, io::{AsRawHandle, FromRawHandle}},
    path::Path,
    ptr::{null, null_mut},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN_IF, FILE_OPEN_REPARSE_POINT, FILE_OVERWRITE_IF, FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile},
    },
    Win32::{
        Foundation::{GENERIC_WRITE, HANDLE, RtlNtStatusToDosError, UNICODE_STRING},
        Storage::FileSystem::*,
        System::IO::IO_STATUS_BLOCK,
    },
};

const DIRECTORY_ACCESS: u32 = FILE_LIST_DIRECTORY | FILE_ADD_FILE | FILE_ADD_SUBDIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES | SYNCHRONIZE;
const TRIES: u32 = 1000;

fn open_at(parent: &File, name: &str, access: u32, share: u32, disposition: u32, options: u32) -> io::Result<File> {
    let mut wide: Vec<u16> = name.encode_utf16().collect();
    let length = (wide.len() * 2) as u16;
    let text = UNICODE_STRING { Length: length, MaximumLength: length, Buffer: wide.as_mut_ptr() };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.as_raw_handle(),
        ObjectName: &text,
        Attributes: 0x40, // OBJ_CASE_INSENSITIVE
        SecurityDescriptor: null(),
        SecurityQualityOfService: null(),
    };
    let mut handle: HANDLE = null_mut();
    let mut block: IO_STATUS_BLOCK = unsafe { std::mem::zeroed() };
    let status = unsafe {
        NtCreateFile(&mut handle, access, &attributes, &mut block, null(), FILE_ATTRIBUTE_NORMAL, share, disposition, options | FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_REPARSE_POINT, null(), 0)
    };
    if status < 0 {
        return Err(io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32));
    }
    Ok(unsafe { File::from_raw_handle(handle) })
}

fn information(file: &File) -> io::Result<BY_HANDLE_FILE_INFORMATION> {
    let mut info = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(info)
}

/// A real folder, never a link to one.
fn open_folder(path: &Path) -> io::Result<File> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let handle = unsafe {
        CreateFileW(wide.as_ptr(), DIRECTORY_ACCESS, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, null_mut())
    };
    if handle as isize == -1 {
        return Err(io::Error::last_os_error());
    }
    let folder = unsafe { File::from_raw_handle(handle) };
    plain_folder(&folder)?;
    Ok(folder)
}

fn plain_folder(folder: &File) -> io::Result<()> {
    let attributes = information(folder)?.dwFileAttributes;
    if attributes & FILE_ATTRIBUTE_DIRECTORY == 0 || attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::other("a link or a file is where a folder was expected"));
    }
    Ok(())
}

fn ticks(time: SystemTime) -> i64 {
    // FILETIME counts 100 ns from 1601
    let since = time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() / 100);
    i64::try_from(since).unwrap_or(0).saturating_add(116_444_736_000_000_000)
}

fn stamp(file: &File, modified: Option<SystemTime>, attributes: u32) {
    let mut info: FILE_BASIC_INFO = unsafe { std::mem::zeroed() };
    info.LastWriteTime = modified.map_or(0, ticks);
    info.FileAttributes = attributes & (FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_HIDDEN);
    // a filesystem that cannot take a date or an attribute still holds the content
    unsafe { SetFileInformationByHandle(file.as_raw_handle(), FileBasicInfo, (&raw const info).cast(), size_of::<FILE_BASIC_INFO>() as u32) };
}

struct Folder {
    handle: File,
    modified: Option<SystemTime>,
    attributes: u32,
}

pub struct Sink<'a> {
    root: Arc<File>,
    folders: Mutex<HashMap<String, Arc<Mutex<Folder>>>>,
    /// The archive's `Zone.Identifier`, copied to every file.
    mark: Option<Vec<u8>>,
    control: &'a Control,
    renamed: Mutex<Vec<String>>,
}

impl<'a> Sink<'a> {
    pub fn new(folder: &Path, mark: Option<Vec<u8>>, control: &'a Control) -> Result<Self> {
        Ok(Self { root: Arc::new(open_folder(folder)?), folders: Mutex::default(), mark, control, renamed: Mutex::default() })
    }

    /// Entries that got another name because theirs was taken or Windows would not keep it.
    pub fn renamed(&self) -> Vec<String> {
        self.renamed.lock().unwrap().clone()
    }

    fn folder(&self, path: &[String]) -> Result<Option<Arc<Mutex<Folder>>>> {
        let mut parent: Option<Arc<Mutex<Folder>>> = None;
        let mut key = String::new();
        let mut folders = self.folders.lock().unwrap();
        for part in path {
            key.push_str(&part.to_lowercase());
            key.push('\\');
            if let Some(known) = folders.get(&key) {
                parent = Some(known.clone());
                continue;
            }
            let held = parent.as_ref().map(|folder| folder.lock().unwrap());
            let above = held.as_ref().map_or(&*self.root, |folder| &folder.handle);
            let mut attempt = part.clone();
            let mut number = 1;
            let handle = loop {
                match open_at(above, &attempt, DIRECTORY_ACCESS, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_OPEN_IF, FILE_DIRECTORY_FILE) {
                    Ok(handle) => break handle,
                    // a file already has that name
                    Err(_) if number < TRIES && open_at(above, &attempt, FILE_READ_ATTRIBUTES | SYNCHRONIZE, 7, windows_sys::Wdk::Storage::FileSystem::FILE_OPEN, FILE_NON_DIRECTORY_FILE).is_ok() => {
                        number += 1;
                        attempt = names::numbered(part, number, true);
                    }
                    Err(error) => return Err(error.into()),
                }
            };
            drop(held);
            plain_folder(&handle)?;
            if number > 1 {
                self.renamed.lock().unwrap().push(attempt);
            }
            let folder = Arc::new(Mutex::new(Folder { handle, modified: None, attributes: 0 }));
            folders.insert(key.clone(), folder.clone());
            parent = Some(folder);
        }
        Ok(parent)
    }

    fn make_directory(&self, entry: &Entry) -> Result<()> {
        self.control.advance(0)?;
        if let Some(folder) = self.folder(&entry.path)? {
            let mut folder = folder.lock().unwrap();
            folder.modified = entry.modified;
            folder.attributes = entry.attributes;
        }
        Ok(())
    }

    fn make_file(&self, entry: &Entry) -> Result<Output<'a, '_>> {
        self.control.advance(0)?;
        let (name, above) = entry.path.split_last().ok_or_else(|| Error::Unsupported("an entry without a name".into()))?;
        let folder = self.folder(above)?;
        let held = folder.as_ref().map(|folder| folder.lock().unwrap());
        let parent = held.as_ref().map_or(&*self.root, |folder| &folder.handle);
        let mut attempt = name.clone();
        let mut number = 1;
        let file = loop {
            match open_at(parent, &attempt, GENERIC_WRITE | DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE, FILE_SHARE_READ, FILE_CREATE, FILE_NON_DIRECTORY_FILE) {
                Ok(file) => break file,
                // ERROR_FILE_EXISTS, ERROR_ALREADY_EXISTS, or a folder with that name
                Err(error) if number < TRIES && matches!(error.raw_os_error(), Some(80 | 183 | 5)) => {
                    number += 1;
                    attempt = names::numbered(name, number, false);
                }
                Err(error) => return Err(error.into()),
            }
        };
        drop(held);
        if number > 1 {
            self.renamed.lock().unwrap().push(attempt.clone());
        }
        Ok(Output { sink: self, file: Some(file), folder, name: attempt, size: entry.size, written: 0, modified: entry.modified, attributes: entry.attributes })
    }

    /// Dates and attributes of folders go last: writing inside one changes its date.
    pub fn close(self) {
        for folder in self.folders.lock().unwrap().values() {
            let folder = folder.lock().unwrap();
            stamp(&folder.handle, folder.modified, folder.attributes);
        }
    }
}

impl Target for Sink<'_> {
    fn check(&self) -> Result<()> {
        Ok(self.control.advance(0)?)
    }

    fn directory(&self, entry: &Entry) -> Result<()> {
        self.make_directory(entry)
    }

    fn file<'t>(&'t self, entry: &Entry) -> Result<Box<dyn crate::Output + 't>> {
        Ok(Box::new(self.make_file(entry)?))
    }
}

struct Output<'a, 's> {
    sink: &'s Sink<'a>,
    file: Option<File>,
    folder: Option<Arc<Mutex<Folder>>>,
    name: String,
    size: u64,
    written: u64,
    modified: Option<SystemTime>,
    attributes: u32,
}

impl Write for Output<'_, '_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let block = &bytes[..bytes.len().min(1 << 20)];
        // more bytes than declared is how a bomb hides its size
        if self.written + block.len() as u64 > self.size {
            return Err(io::Error::other(crate::Marker::Oversize));
        }
        self.sink.control.advance(block.len() as u64)?;
        self.file.as_mut().unwrap().write_all(block)?;
        self.written += block.len() as u64;
        Ok(block.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl crate::Output for Output<'_, '_> {
    fn finish(mut self: Box<Self>) -> Result<()> {
        if self.written != self.size && self.size != crate::UNKNOWN {
            return Err(Error::Damaged(format!("{} is shorter than declared", self.name)));
        }
        if let Some(mark) = &self.sink.mark {
            let held = self.folder.as_ref().map(|folder| folder.lock().unwrap());
            let parent = held.as_ref().map_or(&*self.sink.root, |folder| &folder.handle);
            // FAT and some shares have no streams
            if let Ok(mut stream) = open_at(parent, &format!("{}:Zone.Identifier", self.name), GENERIC_WRITE | SYNCHRONIZE, 0, FILE_OVERWRITE_IF, FILE_NON_DIRECTORY_FILE) {
                stream.write_all(mark)?;
            }
        }
        let file = self.file.take().unwrap();
        stamp(&file, self.modified, self.attributes);
        Ok(())
    }
}

impl Drop for Output<'_, '_> {
    fn drop(&mut self) {
        if let Some(file) = &self.file {
            let info = FILE_DISPOSITION_INFO { DeleteFile: true };
            unsafe { SetFileInformationByHandle(file.as_raw_handle(), FileDispositionInfo, (&raw const info).cast(), size_of::<FILE_DISPOSITION_INFO>() as u32) };
        }
    }
}
