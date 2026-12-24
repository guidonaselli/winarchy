//! zip: the list comes from the central directory, and files are decompressed one per core.

use crate::{Checked, Damage, Entry, Error, Result, Skip, Target, names, source::Source};
use std::{
    io::{self, Read, Write},
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    Globalization::{
        GetLocaleInfoEx, LOCALE_IDEFAULTANSICODEPAGE, LOCALE_IDEFAULTCODEPAGE, LOCALE_RETURN_NUMBER, MultiByteToWideChar, WC_NO_BEST_FIT_CHARS,
        WideCharToMultiByte,
    },
    System::Time::{SystemTimeToFileTime, TzSpecificLocalTimeToSystemTime},
};
use zip::{DateTime, HasZipMetadata, ZipArchive, result::ZipError};

pub struct Zip {
    pub(crate) archive: ZipArchive<Source>,
    pub entries: Vec<Entry>,
    pub comment: String,
    /// Names that appear more than once: only the last of each can be read.
    pub repeated: bool,
    /// Some name does not say how it was written, so its letters are a guess.
    pub guessed: bool,
    /// The code page asked for, to read it again in the same way.
    pub(crate) page: Option<u32>,
}

/// The old code page of this PC's language, even when Windows itself is set to UTF-8.
fn oem_page() -> u32 {
    code_page(LOCALE_IDEFAULTCODEPAGE)
}

fn code_page(which: u32) -> u32 {
    let mut page = 0u32;
    let size = (size_of::<u32>() / size_of::<u16>()) as i32;
    let read = unsafe { GetLocaleInfoEx(windows_sys::w!("!x-sys-default-locale"), which | LOCALE_RETURN_NUMBER, (&raw mut page).cast(), size) };
    if read == 0 || page <= 1 || page == 65001 { 437 } else { page }
}

/// A zip does not say how its password was encoded: ours are UTF-8, other programs use the code page of their PC.
fn spellings(passwords: &[String]) -> Vec<Vec<u8>> {
    let mut all: Vec<Vec<u8>> = Vec::new();
    for password in passwords {
        let wide: Vec<u16> = password.encode_utf16().collect();
        let old = [code_page(LOCALE_IDEFAULTANSICODEPAGE), oem_page()].map(|page| encode(page, &wide));
        for bytes in std::iter::once(Some(password.as_bytes().to_vec())).chain(old).flatten() {
            if !all.contains(&bytes) {
                all.push(bytes);
            }
        }
    }
    all
}

/// `None` when the code page lacks one of the characters.
fn encode(page: u32, wide: &[u16]) -> Option<Vec<u8>> {
    let mut bytes = vec![0u8; wide.len() * 4];
    let mut lossy = 0;
    let count = unsafe {
        WideCharToMultiByte(page, WC_NO_BEST_FIT_CHARS, wide.as_ptr(), wide.len() as i32, bytes.as_mut_ptr(), bytes.len() as i32, std::ptr::null(), &mut lossy)
    };
    bytes.truncate(count.max(0) as usize);
    (count > 0 && lossy == 0).then_some(bytes)
}

/// Names without the UTF-8 flag are UTF-8 anyway, or else in the code page of the PC that packed them.
pub(crate) fn decode(raw: &[u8]) -> String {
    decode_in(raw, oem_page())
}

fn decode_in(raw: &[u8], page: u32) -> String {
    if let Ok(text) = std::str::from_utf8(raw) {
        return text.to_string();
    }
    let mut wide = vec![0u16; raw.len()];
    let count = unsafe { MultiByteToWideChar(page, 0, raw.as_ptr(), raw.len() as i32, wide.as_mut_ptr(), wide.len() as i32) };
    String::from_utf16_lossy(&wide[..count.max(0) as usize])
}

/// The date of a zip entry is the wall clock of whoever packed it.
fn local(time: DateTime) -> Option<SystemTime> {
    let wall = SYSTEMTIME {
        wYear: time.year(),
        wMonth: time.month().into(),
        wDay: time.day().into(),
        wHour: time.hour().into(),
        wMinute: time.minute().into(),
        wSecond: time.second().into(),
        ..unsafe { std::mem::zeroed() }
    };
    let mut utc: SYSTEMTIME = unsafe { std::mem::zeroed() };
    let mut ticks: FILETIME = unsafe { std::mem::zeroed() };
    if unsafe { TzSpecificLocalTimeToSystemTime(std::ptr::null(), &wall, &mut utc) } == 0 || unsafe { SystemTimeToFileTime(&utc, &mut ticks) } == 0 {
        return None;
    }
    let since_1601 = u64::from(ticks.dwHighDateTime) << 32 | u64::from(ticks.dwLowDateTime);
    let since_1970 = since_1601.checked_sub(116_444_736_000_000_000)?;
    Some(UNIX_EPOCH + Duration::from_nanos(since_1970.saturating_mul(100)))
}

fn failure(error: ZipError) -> Error {
    match error {
        ZipError::Io(error) => match error.kind() {
            io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => Error::Damaged(error.to_string()),
            _ => error.into(),
        },
        ZipError::InvalidPassword => Error::WrongPassword,
        ZipError::CompressionMethodNotSupported(method) => Error::Unsupported(format!("compression method {method}")),
        ZipError::UnsupportedArchive(what) if what == ZipError::PASSWORD_REQUIRED => Error::NeedPassword,
        ZipError::UnsupportedArchive(what) => Error::Unsupported(what.into()),
        other => Error::Damaged(other.to_string()),
    }
}

impl Zip {
    /// `page`: the code page for names that are not UTF-8, instead of the one of this PC.
    pub fn open(path: &Path, page: Option<u32>) -> Result<Self> {
        let asked = page;
        let page = page.unwrap_or_else(oem_page);
        let mut guessed = false;
        let source = Source::open(path)?;
        let archive = ZipArchive::new(source).map_err(failure)?;
        let mut entries = Vec::with_capacity(archive.len());
        let metadata = archive.metadata();
        for index in 0..archive.len() {
            let item = metadata.entry(index).map_err(failure)?;
            guessed |= std::str::from_utf8(item.name_raw()).is_err();
            let name = decode_in(item.name_raw(), page);
            let mut entry = Entry::new(&name, item.is_dir(), item.size());
            entry.packed = item.compressed_size();
            entry.encrypted = item.encrypted();
            entry.modified = item.last_modified().and_then(local);
            // the DOS bits: read-only and hidden
            entry.attributes = item.external_attributes() & 3;
            if item.is_symlink() {
                entry.skip = Some(Skip::Link);
            }
            entries.push(entry);
        }
        let comment = names::shown(&decode_in(archive.comment(), page));
        let repeated = archive.has_duplicate_names();
        Ok(Self { archive, entries, comment, repeated, guessed, page: asked })
    }

    /// The first password that opens `index`. A wrong ZipCrypto one passes 1 in 256 times, so it reads to the sum.
    fn password(&self, archive: &mut ZipArchive<Source>, index: usize, passwords: &[String], check: &dyn Fn() -> Result<()>) -> Result<Vec<u8>> {
        for password in spellings(passwords) {
            match archive.by_index_decrypt(index, &password) {
                Ok(mut file) => {
                    let aes = file.get_metadata().aes_settings().is_some();
                    let sound = aes || io::copy(&mut Checked(&mut file, check), &mut io::sink()).is_ok();
                    check()?;
                    if sound {
                        return Ok(password);
                    }
                }
                Err(ZipError::InvalidPassword) => {}
                Err(error) => return Err(failure(error)),
            }
        }
        Err(if passwords.is_empty() { Error::NeedPassword } else { Error::WrongPassword })
    }

    /// Fails before anything is written when no password opens the smallest protected file wanted.
    pub fn check_password(&self, wanted: &dyn Fn(usize) -> bool, passwords: &[String], check: &dyn Fn() -> Result<()>) -> Result<()> {
        let smallest = self.entries.iter().enumerate().filter(|(i, e)| e.encrypted && !e.dir && wanted(*i)).min_by_key(|(_, e)| e.packed);
        match smallest {
            Some((index, _)) => self.password(&mut self.archive.clone(), index, passwords, check).map(drop),
            None => Ok(()),
        }
    }

    fn one(&self, archive: &mut ZipArchive<Source>, index: usize, passwords: &[String], target: &dyn Target) -> Result<()> {
        let entry = &self.entries[index];
        // ZipCrypto lets 1 in 256 wrong passwords in, and only the sum at the end tells
        let mut weak = false;
        let mut file = if entry.encrypted {
            let mut all = spellings(passwords);
            let password = if all.len() == 1 { all.remove(0) } else { self.password(archive, index, passwords, &|| target.check())? };
            let file = archive.by_index_decrypt(index, &password).map_err(failure)?;
            weak = file.get_metadata().aes_settings().is_none();
            file
        } else {
            archive.by_index(index).map_err(failure)?
        };
        let mut output = target.file(entry)?;
        let mut block = vec![0; 64 << 10];
        loop {
            // reading checks the sum at the end; writing is where cancel, pause and the size limit live
            let count = match file.read(&mut block) {
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if matches!(error.kind(), io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof | io::ErrorKind::InvalidInput | io::ErrorKind::Other) => {
                    return Err(if weak { Error::WrongPassword } else { Error::Damaged(error.to_string()) });
                }
                Err(error) => return Err(error.into()),
            };
            if count == 0 {
                break;
            }
            output.write_all(&block[..count])?;
        }
        output.finish()
    }

    pub fn extract(&self, wanted: &(dyn Fn(usize) -> bool + Sync), passwords: &[String], target: &dyn Target) -> Result<Vec<Damage>> {
        self.check_password(wanted, passwords, &|| target.check())?;
        let picked: Vec<usize> = (0..self.entries.len()).filter(|&i| wanted(i) && self.entries[i].skip.is_none()).collect();
        for &index in picked.iter().filter(|&&i| self.entries[i].dir) {
            target.directory(&self.entries[index])?;
        }
        let files: Vec<usize> = picked.into_iter().filter(|&i| !self.entries[i].dir).collect();
        let next = AtomicUsize::new(0);
        let damaged = Mutex::new(Vec::new());
        let stopped: Mutex<Option<Error>> = Mutex::default();
        let workers = std::thread::available_parallelism().map_or(4, usize::from).min(files.len().max(1));
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    let mut archive = self.archive.clone();
                    while stopped.lock().unwrap().is_none() {
                        let Some(&index) = files.get(next.fetch_add(1, Ordering::Relaxed)) else { break };
                        match self.one(&mut archive, index, passwords, target) {
                            Ok(()) => {}
                            // one bad entry does not spoil the others; anything else ends the job
                            Err(error @ (Error::Damaged(_) | Error::Unsupported(_))) => {
                                damaged.lock().unwrap().push(Damage { name: self.entries[index].shown.clone(), why: error.to_string() });
                            }
                            Err(error) => {
                                stopped.lock().unwrap().get_or_insert(error);
                            }
                        }
                    }
                });
            }
        });
        match stopped.into_inner().unwrap() {
            Some(error) => Err(error),
            None => Ok(damaged.into_inner().unwrap()),
        }
    }
}
