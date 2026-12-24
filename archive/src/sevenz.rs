//! 7z: solid blocks are decoded in order, so blocks go one per core and a single block gets all of them,
//! within a quarter of the memory of the PC.

use crate::{Checked, Damage, Entry, Error, Result, Skip, Target, source::Source};
use sevenz_rust2::{Archive, BlockDecoder, EncoderMethod, Password};
use std::{
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::SystemTime,
};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

const MOST_MEMORY: u64 = 2 << 30;

pub struct SevenZ {
    pub(crate) archive: Archive,
    pub(crate) source: Source,
    pub(crate) password: String,
    pub entries: Vec<Entry>,
    /// The list itself needed the password.
    pub encrypted_names: bool,
}

pub(crate) fn memory_budget() -> u64 {
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    unsafe { GlobalMemoryStatusEx(&mut status) };
    (status.ullTotalPhys / 4).clamp(64 << 20, MOST_MEMORY)
}

pub(crate) fn failure(error: sevenz_rust2::Error) -> Error {
    use sevenz_rust2::Error as E;
    match error {
        E::PasswordRequired => Error::NeedPassword,
        E::MaybeBadPassword(_) => Error::WrongPassword,
        E::Io(error, _) | E::FileOpen(error, _) => match error.kind() {
            io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof | io::ErrorKind::InvalidInput => Error::Damaged(error.to_string()),
            _ => error.into(),
        },
        E::UnsupportedCompressionMethod(method) => Error::Unsupported(format!("compression method {method}")),
        E::Unsupported(what) => Error::Unsupported(what.into_owned()),
        E::MaxMemLimited { max_kb, actaul_kb } => Error::Unsupported(format!("it needs {actaul_kb} KB of memory to open and the limit is {max_kb}")),
        other => Error::Damaged(other.to_string()),
    }
}

/// The dictionary a block asks its decoder to hold.
fn dictionary(archive: &Archive, block: usize) -> u64 {
    let size = |coder: &sevenz_rust2::Coder| {
        let properties = coder.properties();
        match coder.encoder_method_id() {
            id if id == EncoderMethod::ID_LZMA2 => properties.first().map_or(0, |&p| if p > 40 { u64::from(u32::MAX) } else { (2 | u64::from(p & 1)) << (p / 2 + 11) }),
            id if id == EncoderMethod::ID_LZMA => properties.get(1..5).map_or(0, |b| u64::from(u32::from_le_bytes(b.try_into().unwrap()))),
            _ => 0,
        }
    };
    archive.blocks[block].coders.iter().map(size).max().unwrap_or(0)
}

pub(crate) fn protected(archive: &Archive, block: usize) -> bool {
    archive.blocks[block].coders.iter().any(|coder| coder.encoder_method_id() == EncoderMethod::ID_AES256_SHA256)
}

/// The signature header carries a sum of its own, so a stray match inside a program is not taken.
pub(crate) fn header_at(bytes: &[u8]) -> bool {
    bytes.starts_with(&[b'7', b'z', 0xBC, 0xAF, 0x27, 0x1C]) && bytes.len() >= 32 && crc32fast::hash(&bytes[12..32]) == u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]])
}

// Zero, unless this is a program with the archive behind it.
fn start_of(path: &Path) -> Result<u64> {
    let mut start = Vec::new();
    Source::open(path)?.take(8 << 20).read_to_end(&mut start)?;
    let found = start.starts_with(b"MZ").then(|| (1..start.len()).find(|&at| header_at(&start[at..]))).flatten();
    Ok(found.unwrap_or(0) as u64)
}

impl SevenZ {
    pub fn open(path: &Path, passwords: &[String]) -> Result<Self> {
        let mut source = Source::open(path)?.skipping(start_of(path)?);
        let limit = (memory_budget() >> 10) as usize;
        let mut attempt = |password: &str| {
            source.seek(SeekFrom::Start(0))?;
            Archive::read_with_memory_limit(&mut source, &Password::from(password), limit).map_err(failure)
        };
        let (archive, password, encrypted_names) = match attempt("") {
            Ok(archive) => (archive, String::new(), false),
            Err(Error::NeedPassword | Error::WrongPassword) => {
                let mut found = None;
                for password in passwords {
                    match attempt(password) {
                        Ok(archive) => {
                            found = Some((archive, password.clone(), true));
                            break;
                        }
                        // a wrong one yields noise, which reads as damage as often as a bad password
                        Err(Error::NeedPassword | Error::WrongPassword | Error::Damaged(_) | Error::Unsupported(_)) => {}
                        Err(error) => return Err(error),
                    }
                }
                found.ok_or(if passwords.is_empty() { Error::NeedPassword } else { Error::WrongPassword })?
            }
            Err(error) => return Err(error),
        };
        let entries = archive
            .files
            .iter()
            .enumerate()
            .map(|(index, file)| {
                let mut entry = Entry::new(file.name(), file.is_directory(), file.size());
                entry.packed = file.compressed_size;
                entry.modified = file.has_last_modified_date.then(|| SystemTime::from(file.last_modified_date));
                entry.encrypted = archive.stream_map.file_block_index[index].is_some_and(|block| protected(&archive, block));
                if file.has_windows_attributes {
                    entry.attributes = file.windows_attributes & 3;
                    // reparse points, and the Unix symlinks p7zip stores in the high half
                    if file.windows_attributes & 0x400 != 0 || file.windows_attributes >> 16 & 0xF000 == 0xA000 {
                        entry.skip = Some(Skip::Link);
                    }
                }
                if file.is_anti_item {
                    entry.skip = Some(Skip::Special);
                }
                entry
            })
            .collect();
        Ok(Self { archive, source, password, entries, encrypted_names })
    }

    /// One thread, within the memory this PC can spare.
    pub(crate) fn decoder<'a>(&'a self, block: usize, password: &'a Password, source: &'a mut Source) -> BlockDecoder<'a, Source> {
        BlockDecoder::new_with_memory_limit(1, (memory_budget() >> 10) as usize, block, &self.archive, password, source)
    }

    /// Which of several passwords opens a protected block: its first file has to decode and match its sum.
    pub(crate) fn password_of(&self, block: usize, passwords: &[String], check: &dyn Fn() -> Result<()>) -> Result<Password> {
        for password in passwords {
            let password = Password::from(password.as_str());
            let mut source = self.source.clone();
            let decoder = self.decoder(block, &password, &mut source);
            let sound = decoder.for_each_entries(&mut |_, reader| Ok(io::copy(&mut Checked(reader, check), &mut io::sink()).map(|_| false)?)).is_ok();
            check()?;
            if sound {
                return Ok(password);
            }
        }
        Err(Error::WrongPassword)
    }

    fn block(&self, block: usize, threads: u32, password: &Password, wanted: &(dyn Fn(usize) -> bool + Sync), target: &dyn Target, damaged: &Mutex<Vec<Damage>>) -> Result<()> {
        let first = self.archive.stream_map.block_first_file_index[block];
        let mut source = self.source.clone();
        let decoder = if threads == 1 {
            self.decoder(block, password, &mut source)
        } else {
            BlockDecoder::new(threads, block, &self.archive, password, &mut source)
        };
        let mine = decoder.entries().len();
        let Some(last) = (first..first + mine).rev().find(|&i| wanted(i) && self.entries[i].skip.is_none()) else { return Ok(()) };
        let mut index = first;
        let mut current = first;
        let mut failed: Option<Error> = None;
        let mut buffer = vec![0; 64 << 10];
        let decoded = decoder.for_each_entries(&mut |_, reader| {
            current = index;
            index += 1;
            let entry = &self.entries[current];
            let take = wanted(current) && entry.skip.is_none() && !entry.dir;
            // what comes before a wanted entry has to be decoded anyway, with cancel still looked at
            let result = (|| -> Result<()> {
                let mut output = take.then(|| target.file(entry)).transpose()?;
                loop {
                    let count = reader.read(&mut buffer)?;
                    if count == 0 {
                        break;
                    }
                    match &mut output {
                        Some(output) => output.write_all(&buffer[..count])?,
                        None => target.check()?,
                    }
                }
                output.map_or(Ok(()), |output| output.finish())
            })();
            match result {
                Ok(()) => Ok(current < last),
                Err(error) => {
                    failed = Some(error);
                    Ok(false)
                }
            }
        });
        let broken = match (failed, decoded) {
            (Some(error @ (Error::Canceled | Error::DiskFull)), _) => return Err(error),
            (Some(Error::Io(error)), _) if !matches!(error.kind(), io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof | io::ErrorKind::InvalidInput | io::ErrorKind::Other) => return Err(error.into()),
            (Some(error), _) => error,
            (None, Err(error)) => failure(error),
            (None, Ok(_)) => return Ok(()),
        };
        if protected(&self.archive, block) && matches!(broken, Error::WrongPassword | Error::Damaged(_) | Error::Io(_)) {
            return Err(Error::WrongPassword);
        }
        // past a broken spot a solid block gives nothing more
        let mut damaged = damaged.lock().unwrap();
        for i in (current..=last).filter(|&i| wanted(i) && !self.entries[i].dir) {
            damaged.push(Damage { name: self.entries[i].shown.clone(), why: broken.to_string() });
        }
        Ok(())
    }

    pub fn extract(&self, wanted: &(dyn Fn(usize) -> bool + Sync), passwords: &[String], target: &dyn Target) -> Result<Vec<Damage>> {
        let needs = (0..self.entries.len()).any(|i| wanted(i) && self.entries[i].encrypted);
        let password = match passwords.first() {
            _ if !self.password.is_empty() => self.password.clone(),
            Some(password) => password.clone(),
            None if needs => return Err(Error::NeedPassword),
            None => String::new(),
        };
        let password = Password::from(password.as_str());
        for (index, entry) in self.entries.iter().enumerate().filter(|&(i, e)| wanted(i) && e.skip.is_none()) {
            if entry.dir {
                target.directory(entry)?;
            } else if self.archive.stream_map.file_block_index[index].is_none() {
                target.file(entry)?.finish()?;
            }
        }
        let blocks = self.archive.blocks.len();
        let cores = std::thread::available_parallelism().map_or(4, usize::from) as u64;
        let budget = memory_budget();
        let largest = (0..blocks).map(|b| dictionary(&self.archive, b)).max().unwrap_or(0).max(1 << 20);
        let workers = (budget / (largest + (8 << 20))).clamp(1, cores).min(blocks.max(1) as u64);
        // a multithreaded decoder has no limit of its own: it takes several dictionaries per thread
        let threads = if workers == 1 { (budget / (largest * 6)).clamp(1, cores) as u32 } else { 1 };
        let next = AtomicUsize::new(0);
        let damaged = Mutex::new(Vec::new());
        let stopped: Mutex<Option<Error>> = Mutex::default();
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    while stopped.lock().unwrap().is_none() {
                        let block = next.fetch_add(1, Ordering::Relaxed);
                        if block >= blocks {
                            break;
                        }
                        let used = |i: usize| self.archive.stream_map.file_block_index[i] == Some(block) && wanted(i);
                        let one_of_several = passwords.len() > 1 && protected(&self.archive, block) && (0..self.entries.len()).any(used);
                        let own = one_of_several.then(|| self.password_of(block, passwords, &|| target.check())).transpose();
                        let result = own.and_then(|own| self.block(block, threads, own.as_ref().unwrap_or(&password), wanted, target, &damaged));
                        if let Err(error) = result {
                            stopped.lock().unwrap().get_or_insert(error);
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
