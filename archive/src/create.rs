//! Making archives. The new file is deleted by Windows until it is whole, so a cancel, a failure or a
//! crash leaves nothing, and it never replaces an existing one. Only a crash while a set of parts is being
//! named can leave some of them.

use crate::{Control, Error, Result, archive::{free_bytes, largest_file}, names, publish::{move_beside, move_new, taken}, sevenz::memory_budget, tar::Codec};
use flate2::{Compress, Compression, FlushCompress};
use rayon::prelude::*;
use sevenz_rust2::{
    ArchiveEntry, ArchiveWriter, EncoderConfiguration, EncoderMethod, Password, SourceReader,
    encoder_options::{AesEncoderOptions, Lzma2Options},
};
use std::{
    collections::HashSet,
    fs::{self, File, Metadata},
    io::{self, BufWriter, Cursor, Read, Seek, SeekFrom, Write},
    os::windows::{fs::{FileExt, MetadataExt, OpenOptionsExt}, io::AsRawHandle},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{FILETIME, GENERIC_READ, GENERIC_WRITE, SYSTEMTIME},
    Storage::FileSystem::{DELETE, FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle},
    System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
};
use zip::{AesMode, CompressionMethod, DateTime, ZipArchive, ZipWriter, write::SimpleFileOptions};

const BLOCK: usize = 1 << 20;
/// Read-only, hidden, system, folder and archive.
const KEPT_ATTRIBUTES: u32 = 0x37;
/// Bytes of small files being compressed at once.
const IN_FLIGHT: u64 = 256 << 20;
/// From here a file is split in blocks among the cores.
const BIG: u64 = 32 << 20;
/// A 7z solid block: what has to be read again to reach its last file.
const SOLID: u64 = 1 << 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Zip,
    SevenZ,
    /// Only `Gz`, `Xz` and `Zst` are made.
    Tar(Codec),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Store,
    Fast,
    Normal,
    Max,
}

pub struct Item {
    pub path: PathBuf,
    /// The name inside the archive, with `/`.
    pub name: String,
    pub dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub attributes: u32,
}

/// What is going to be packed, listed before starting so its size can be shown.
#[derive(Default)]
pub struct Items {
    pub list: Vec<Item>,
    pub files: u64,
    pub bytes: u64,
    /// Links, which are not followed.
    pub skipped: Vec<PathBuf>,
    /// Files that could not be opened, left out.
    pub unreadable: Vec<PathBuf>,
}

pub struct Options<'a> {
    pub kind: Kind,
    pub level: Level,
    /// zip and 7z only.
    pub password: Option<&'a str>,
    /// 7z only: the names are encrypted too.
    pub hide_names: bool,
    /// Cuts the archive in files of this many bytes, when it does not fit in one.
    pub part: Option<u64>,
}

/// Everything under `sources`, each under its own name. Links are left out.
pub fn gather(sources: &[PathBuf], control: &Control) -> Result<Items> {
    let mut items = Items::default();
    let mut taken = HashSet::new();
    for source in sources {
        let metadata = fs::symlink_metadata(source)?;
        let own = source.file_name().map_or_else(|| "disk".into(), |n| n.to_string_lossy().into_owned());
        let mut name = own.clone();
        let mut number = 1;
        while !taken.insert(name.to_lowercase()) {
            number += 1;
            name = names::numbered(&own, number, metadata.is_dir());
        }
        walk(source.clone(), name, metadata, &mut items, control)?;
    }
    let locked: HashSet<PathBuf> = items.list.par_iter().filter(|i| !i.dir && File::open(&i.path).is_err()).map(|i| i.path.clone()).collect();
    if !locked.is_empty() {
        items.list.retain(|item| {
            let kept = !locked.contains(&item.path);
            if !kept {
                items.files -= 1;
                items.bytes -= item.size;
                items.unreadable.push(item.path.clone());
            }
            kept
        });
    }
    Ok(items)
}

fn walk(path: PathBuf, name: String, metadata: Metadata, items: &mut Items, control: &Control) -> Result<()> {
    control.advance(0)?;
    if metadata.file_type().is_symlink() {
        items.skipped.push(path);
        return Ok(());
    }
    let dir = metadata.is_dir();
    let leftover = path.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Thumbs.db") || n.eq_ignore_ascii_case("desktop.ini"));
    // chosen by hand it is wanted, and an original may be recycled once it is packed
    if leftover && !dir && name.contains('/') {
        return Ok(());
    }
    let size = if dir { 0 } else { metadata.len() };
    items.files += u64::from(!dir);
    items.bytes += size;
    items.list.push(Item { path: path.clone(), name: name.clone(), dir, size, modified: metadata.modified().ok(), attributes: metadata.file_attributes() & KEPT_ATTRIBUTES });
    if dir {
        let mut children = fs::read_dir(&path)?.collect::<io::Result<Vec<_>>>()?;
        children.sort_by_key(fs::DirEntry::file_name);
        for child in children {
            let metadata = child.metadata()?;
            walk(child.path(), format!("{name}/{}", child.file_name().to_string_lossy()), metadata, items, control)?;
        }
    }
    Ok(())
}

fn doomed(file: &File, delete: bool) -> bool {
    let info = FILE_DISPOSITION_INFO { DeleteFile: delete };
    unsafe { SetFileInformationByHandle(file.as_raw_handle(), FileDispositionInfo, (&raw const info).cast(), size_of_val(&info) as u32) != 0 }
}

/// The new archive, in one file or in as many as it needs.
pub(crate) struct Output {
    temporary: PathBuf,
    files: Vec<(PathBuf, File)>,
    part: u64,
    position: u64,
    /// Windows deletes them all with this process until they are whole.
    deleting: bool,
}

impl Output {
    fn new(temporary: &Path, part: Option<u64>) -> io::Result<Self> {
        let mut output = Self { temporary: temporary.to_path_buf(), files: Vec::new(), part: part.unwrap_or(u64::MAX).max(1), position: 0, deleting: true };
        output.grow()?;
        Ok(output)
    }

    fn grow(&mut self) -> io::Result<()> {
        let path = if self.files.is_empty() { self.temporary.clone() } else { self.temporary.with_extension(format!("{}.tmp", self.files.len())) };
        let file = fs::OpenOptions::new().access_mode(GENERIC_READ | GENERIC_WRITE | DELETE).create_new(true).open(&path)?;
        self.deleting &= doomed(&file, true);
        self.files.push((path, file));
        Ok(())
    }

    /// The files `write` made, or nothing at all when it fails or is canceled.
    pub(crate) fn make<T: Send>(temporary: &Path, part: Option<u64>, control: &Control, write: impl FnOnce(&mut Self) -> Result<T> + Send) -> Result<(Vec<PathBuf>, T)> {
        let mut output = Self::new(temporary, part)?;
        let written = rayon::ThreadPoolBuilder::new()
            .build()
            .map_err(|e| Error::Io(io::Error::other(e)))
            // its own pool: a paused job sleeps inside its threads
            .and_then(|pool| pool.install(|| write(&mut output)))
            .and_then(|value| Ok(control.advance(0).map(|()| value)?));
        match written {
            Ok(value) => Ok((output.keep()?, value)),
            Err(error) => {
                let (deleting, files) = (output.deleting, output.files);
                let paths: Vec<PathBuf> = files.into_iter().map(|(path, _)| path).collect();
                if !deleting {
                    discard(&paths);
                }
                Err(error)
            }
        }
    }

    /// The temporary files, closed, that from now on stay unless someone deletes them.
    fn keep(self) -> io::Result<Vec<PathBuf>> {
        let kept = !self.deleting || self.files.iter().all(|(_, file)| doomed(file, false));
        let error = io::Error::last_os_error();
        let paths = self.files.into_iter().map(|(path, _)| path).collect::<Vec<_>>();
        if kept {
            return Ok(paths);
        }
        discard(&paths);
        Err(error)
    }
}

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        let index = (self.position / self.part) as usize;
        while self.files.len() <= index {
            self.grow()?;
        }
        let at = self.position % self.part;
        let most = bytes.len().min(usize::try_from(self.part - at).unwrap_or(usize::MAX));
        let count = self.files[index].1.seek_write(&bytes[..most], at)?;
        self.position += count as u64;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for Output {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let target = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::Current(by) => self.position.checked_add_signed(by),
            SeekFrom::End(by) => {
                let last = self.files[self.files.len() - 1].1.metadata()?.len();
                ((self.files.len() as u64 - 1) * self.part + last).checked_add_signed(by)
            }
        };
        self.position = target.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        Ok(self.position)
    }
}

pub(crate) fn discard(paths: &[PathBuf]) {
    for path in paths {
        let _ = fs::remove_file(path);
    }
}

/// Names the parts `name.001`, `name.002`... beside whatever is there, never joining another set.
fn move_parts(parts: &[PathBuf], folder: &Path, name: &str) -> Result<PathBuf> {
    'names: for number in 1..=10_000 {
        let base = if number == 1 { name.to_owned() } else { names::numbered(name, number, false) };
        let start = format!("{base}.").to_lowercase();
        for there in fs::read_dir(folder)? {
            let there = there?.file_name().to_string_lossy().to_lowercase();
            if there.strip_prefix(&start).is_some_and(|end| end.len() >= 3 && end.bytes().all(|b| b.is_ascii_digit())) {
                continue 'names;
            }
        }
        let to = |index: usize| folder.join(format!("{base}.{:03}", index + 1));
        for (index, part) in parts.iter().enumerate() {
            if let Err(error) = move_new(part, &to(index)) {
                let lost = taken(&to(index));
                for (back, part) in parts[..index].iter().enumerate() {
                    if move_new(&to(back), part).is_err() {
                        let _ = fs::remove_file(to(back));
                    }
                }
                if lost {
                    continue 'names;
                }
                return Err(error.into());
            }
        }
        return Ok(to(0));
    }
    Err(Error::Unsupported(format!("too many copies of {name}")))
}

pub(crate) fn temporary_in(folder: &Path) -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    sweep(folder);
    // Windows gives the same process number again, and a killed process leaves its file
    let now = std::time::UNIX_EPOCH.elapsed().map_or(0, |age| age.as_nanos());
    folder.join(format!("{TEMPORARY}{}-{now:x}-{}.tmp", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)))
}

const TEMPORARY: &str = ".winarchy-new-";

/// Deletes what a killed process left in the folder: over a day old and open nowhere.
fn sweep(folder: &Path) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let ours = name.to_str().is_some_and(|name| name.starts_with(TEMPORARY) && name.ends_with(".tmp"));
        let old = || entry.metadata().is_ok_and(|m| m.is_file() && m.modified().is_ok_and(|at| at.elapsed().is_ok_and(|age| age > std::time::Duration::from_secs(86_400))));
        if ours && old() && File::options().read(true).share_mode(0).open(entry.path()).is_ok() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Creates the archive at `destination`, or beside it with a number when that name is taken.
/// The path returned is the one used, or the first when it was cut in parts.
pub fn create(items: &Items, destination: &Path, options: &Options, control: &Control) -> Result<PathBuf> {
    let folder = destination.parent().ok_or_else(|| Error::Unsupported("there is no folder to write to".into()))?;
    let temporary = temporary_in(folder);
    let name = destination.file_name().unwrap_or_default().to_string_lossy();
    let (made, ()) = Output::make(&temporary, options.part, control, |output| write(items, output, &temporary, options, control)).map_err(|error| match error {
        // a FAT disk says that it is full when only the file is
        Error::DiskFull if largest_file(folder).is_some_and(|limit| free_bytes(folder) > Some(limit)) => Error::TooBig(name.to_string()),
        error => error,
    })?;
    let moved = if let [one] = &made[..] { move_beside(one, folder, &name, false) } else { move_parts(&made, folder, &name) };
    moved.inspect_err(|_| discard(&made))
}

fn write(items: &Items, file: &mut Output, temporary: &Path, options: &Options, control: &Control) -> Result<()> {
    // gathered before the new file existed, so it is never part of itself
    let list: Vec<&Item> = items.list.iter().collect();
    match options.kind {
        Kind::Zip => zip(&list, file, temporary, options, control),
        Kind::SevenZ => seven(&list, file, options, control),
        Kind::Tar(codec) => tar(&list, file, codec, options.level, control),
    }
}

// Reading with progress and cancellation; a failure names the file.
struct Counted<'a> {
    file: Option<File>,
    path: &'a Path,
    control: &'a Control,
}

impl<'a> Counted<'a> {
    fn new(path: &'a Path, control: &'a Control) -> Self {
        Self { file: None, path, control }
    }
}

fn named(path: &Path, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

impl Read for Counted<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.file.is_none() {
            self.file = Some(File::open(self.path).map_err(|e| named(self.path, e))?);
        }
        let count = self.file.as_mut().map_or(Ok(0), |f| f.read(out)).map_err(|e| named(self.path, e))?;
        self.control.advance(count as u64)?;
        Ok(count)
    }
}

/// Whether trying to compress is worth it: photos, videos and archives are not. Looks at spots along the file, whose
/// start may not be like the rest, and not at its tail, where videos keep an index that does shrink.
fn shrinks(mut file: impl Read + Seek, size: u64) -> io::Result<bool> {
    const SPOT: u64 = 1 << 14;
    let mut sample = Vec::with_capacity(5 * SPOT as usize);
    if size <= 5 * SPOT {
        file.read_to_end(&mut sample)?;
    } else {
        for spot in 0..5 {
            file.seek(SeekFrom::Start(size / 5 * spot))?;
            file.by_ref().take(SPOT).read_to_end(&mut sample)?;
        }
    }
    if sample.len() < 1024 {
        return Ok(true);
    }
    let mut out = Vec::with_capacity(sample.len());
    let mut deflate = Compress::new(Compression::fast(), false);
    let done = deflate.compress_vec(&sample, &mut out, FlushCompress::Finish);
    Ok(matches!(done, Ok(flate2::Status::StreamEnd)) && out.len() < sample.len() / 100 * 96)
}

fn deflate_level(level: Level) -> u32 {
    match level {
        Level::Store => 0,
        Level::Fast => 1,
        Level::Normal => 6,
        Level::Max => 9,
    }
}

// ---- zip ----

pub(crate) fn zip_failure(error: zip::result::ZipError) -> Error {
    match error {
        zip::result::ZipError::Io(error) => error.into(),
        other => Error::Io(io::Error::other(other)),
    }
}

/// The wall clock of this PC, which is what a zip stores.
pub(crate) fn dos_time(time: Option<SystemTime>) -> DateTime {
    let convert = || {
        let since_1970 = time?.duration_since(UNIX_EPOCH).ok()?;
        let ticks = since_1970.as_nanos() as u64 / 100 + 116_444_736_000_000_000;
        let ticks = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
        let mut utc: SYSTEMTIME = unsafe { std::mem::zeroed() };
        let mut wall: SYSTEMTIME = unsafe { std::mem::zeroed() };
        let converted = unsafe { FileTimeToSystemTime(&ticks, &mut utc) != 0 && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut wall) != 0 };
        converted.then_some(())?;
        DateTime::from_date_and_time(wall.wYear, wall.wMonth as u8, wall.wDay as u8, wall.wHour as u8, wall.wMinute as u8, wall.wSecond as u8).ok()
    };
    convert().unwrap_or_default()
}

/// What a zip keeps of a file: what Windows reads below and what the others do above.
pub(crate) fn external(attributes: u32) -> u32 {
    (if attributes & 0x10 != 0 { 0o40755 } else { 0o100644 }) << 16 | attributes
}

fn zip_options(item: &Item, level: Level, compress: bool) -> SimpleFileOptions {
    let method = if compress && level != Level::Store { CompressionMethod::Deflated } else { CompressionMethod::Stored };
    let options = SimpleFileOptions::default().compression_method(method).last_modified_time(dos_time(item.modified)).external_attributes(external(item.attributes));
    if method == CompressionMethod::Deflated { options.compression_level(Some(deflate_level(level).into())) } else { options }
}

fn start<W: Write + Seek>(writer: &mut ZipWriter<W>, item: &Item, options: &Options, compress: bool, large: bool) -> Result<()> {
    let base = zip_options(item, options.level, compress).large_file(large);
    match options.password {
        Some(password) => writer.start_file(&item.name, base.with_aes_encryption(AesMode::Aes256, password)),
        None => writer.start_file(&item.name, base),
    }
    .map_err(zip_failure)
}

fn zip(list: &[&Item], file: &mut Output, temporary: &Path, options: &Options, control: &Control) -> Result<()> {
    let mut main = ZipWriter::new(BufWriter::with_capacity(BLOCK, file));
    zip_into(&mut main, list, temporary, options, control)?;
    main.finish().map_err(zip_failure)?.flush()?;
    Ok(())
}

pub(crate) fn zip_into<W: Write + Seek>(main: &mut ZipWriter<W>, list: &[&Item], temporary: &Path, options: &Options, control: &Control) -> Result<()> {
    let level = options.level;
    let worth = |item: &Item| -> Result<bool> {
        let worth = File::open(&item.path).and_then(|file| shrinks(file, item.size)).map_err(|e| named(&item.path, e))?;
        Ok(level != Level::Store && worth)
    };
    // each small file becomes a zip of one entry on its own core, and is then copied as it is
    let small = |item: &&Item| -> Result<Vec<u8>> {
        let mut data = Vec::with_capacity(item.size as usize);
        // bounded, since a file that grew past it would be held whole in memory
        Counted::new(&item.path, control).take(BIG + 1).read_to_end(&mut data)?;
        if data.len() as u64 > BIG {
            return Err(Error::Io(named(&item.path, io::Error::other("it changed while being packed"))));
        }
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        start(&mut writer, item, options, shrinks(Cursor::new(&data), data.len() as u64)?, false)?;
        writer.write_all(&data)?;
        Ok(writer.finish().map_err(zip_failure)?.into_inner())
    };
    // folders first, so they do not cut the batches of small files
    for item in list.iter().filter(|i| i.dir) {
        main.add_directory(&item.name, zip_options(item, level, false)).map_err(zip_failure)?;
    }
    let list: Vec<&Item> = list.iter().copied().filter(|i| !i.dir).collect();
    let mut next = 0;
    while next < list.len() {
        let item = list[next];
        if item.size > BIG {
            let compress = worth(item)?;
            if compress && options.password.is_none() {
                // a few at once, so one is read while another is being compressed
                let mut wave = vec![(next, item)];
                while wave.len() < 4 && let Some(&other) = list.get(next + wave.len()) && other.size > BIG && worth(other)? {
                    wave.push((next + wave.len(), other));
                }
                let spool = |at: usize| temporary.with_extension(format!("{at}.spool"));
                let done: Vec<Result<Mini>> = wave.par_iter().map(|&(at, item)| big(item, &spool(at), level, control)).collect();
                for (&(at, _), mini) in wave.iter().zip(done) {
                    let mut one = ZipArchive::new(io::BufReader::with_capacity(BLOCK, mini?)).map_err(zip_failure)?;
                    main.raw_copy_file(one.by_index_raw(0).map_err(zip_failure)?).map_err(zip_failure)?;
                    // already gone, unless the disk refused to delete it on close
                    let _ = fs::remove_file(spool(at));
                }
                next += wave.len();
            } else {
                start(main, item, options, compress, true)?;
                let mut input = Counted::new(&item.path, control);
                let mut block = vec![0; BLOCK];
                loop {
                    let count = input.read(&mut block)?;
                    if count == 0 {
                        break;
                    }
                    main.write_all(&block[..count])?;
                }
                next += 1;
            }
        } else {
            let (mut end, mut total) = (next, 0);
            while end < list.len() && end - next < 4096 && list[end].size <= BIG && (end == next || total + list[end].size <= IN_FLIGHT) {
                total += list[end].size;
                end += 1;
            }
            let done: Vec<Result<Vec<u8>>> = list[next..end].par_iter().map(small).collect();
            for bytes in done {
                let mut one = ZipArchive::new(Cursor::new(bytes?)).map_err(zip_failure)?;
                main.raw_copy_file(one.by_index_raw(0).map_err(zip_failure)?).map_err(zip_failure)?;
            }
            next = end;
        }
        control.advance(0)?;
    }
    Ok(())
}

/// A block deflated on its own, ending on a byte boundary so the next one can follow it.
fn deflate_block(block: &[u8], level: u32, last: bool) -> io::Result<(Vec<u8>, crc32fast::Hasher)> {
    let mut deflate = Compress::new(Compression::new(level), false);
    // the fastest level has no way to store a block as it is, so data that does not shrink grows
    let mut out = Vec::with_capacity(block.len() + block.len() / 8 + 1024);
    let flush = if last { FlushCompress::Finish } else { FlushCompress::Sync };
    let status = deflate.compress_vec(block, &mut out, flush).map_err(io::Error::other)?;
    let ended = !last || status == flate2::Status::StreamEnd;
    if deflate.total_in() != block.len() as u64 || !ended || out.len() == out.capacity() {
        return Err(io::Error::other("a block did not fit once compressed"));
    }
    let mut crc = crc32fast::Hasher::new();
    crc.update(block);
    Ok((out, crc))
}

// Header, deflated body (in a file) and directory: a zip of one entry that can be copied into another.
struct Mini {
    head: Vec<u8>,
    body: File,
    body_length: u64,
    tail: Vec<u8>,
    position: u64,
}

impl Read for Mini {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let head = self.head.len() as u64;
        let count = if self.position < head {
            (&self.head[self.position as usize..]).read(out)?
        } else if self.position < head + self.body_length {
            self.body.seek(SeekFrom::Start(self.position - head))?;
            let most = out.len().min((head + self.body_length - self.position) as usize);
            self.body.read(&mut out[..most])?
        } else {
            let at = (self.position - head - self.body_length) as usize;
            (&self.tail[at.min(self.tail.len())..]).read(out)?
        };
        self.position += count as u64;
        Ok(count)
    }
}

impl Seek for Mini {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let length = self.head.len() as u64 + self.body_length + self.tail.len() as u64;
        self.position = match to {
            SeekFrom::Start(at) => at,
            SeekFrom::End(by) => length.saturating_add_signed(by),
            SeekFrom::Current(by) => self.position.saturating_add_signed(by),
        };
        Ok(self.position)
    }
}

fn le(to: &mut Vec<u8>, value: u64, bytes: usize) {
    to.extend_from_slice(&value.to_le_bytes()[..bytes]);
}

fn mini(name: &str, modified: DateTime, body: File, body_length: u64, size: u64, crc: u32) -> Mini {
    let zip64 = size >= u64::from(u32::MAX) || body_length >= u64::from(u32::MAX);
    let capped = |value: u64| if zip64 { u64::from(u32::MAX) } else { value };
    let mut extra = Vec::new();
    if zip64 {
        for (value, bytes) in [(1, 2), (16, 2), (size, 8), (body_length, 8)] {
            le(&mut extra, value, bytes);
        }
    }
    let time = u64::from(modified.timepart()) | u64::from(modified.datepart()) << 16;
    let common = |to: &mut Vec<u8>| {
        // version needed, UTF-8 names, deflate
        for value in [45, 0x800, 8] {
            le(to, value, 2);
        }
        for value in [time, u64::from(crc), capped(body_length), capped(size)] {
            le(to, value, 4);
        }
        le(to, name.len() as u64, 2);
        le(to, extra.len() as u64, 2);
    };
    let mut head = b"PK\x03\x04".to_vec();
    common(&mut head);
    head.extend_from_slice(name.as_bytes());
    head.extend_from_slice(&extra);
    let mut directory = b"PK\x01\x02".to_vec();
    le(&mut directory, 45, 2);
    common(&mut directory);
    directory.extend_from_slice(&[0; 14]);
    directory.extend_from_slice(name.as_bytes());
    directory.extend_from_slice(&extra);
    let at = head.len() as u64 + body_length;
    let length = directory.len() as u64;
    let mut tail = directory;
    if at >= u64::from(u32::MAX) {
        tail.extend_from_slice(b"PK\x06\x06");
        for (value, bytes) in [(44, 8), (45, 2), (45, 2), (0, 8), (1, 8), (1, 8), (length, 8), (at, 8)] {
            le(&mut tail, value, bytes);
        }
        tail.extend_from_slice(b"PK\x06\x07");
        for (value, bytes) in [(0, 4), (at + length, 8), (1, 4)] {
            le(&mut tail, value, bytes);
        }
    }
    tail.extend_from_slice(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
    for (value, bytes) in [(length, 4), (at.min(u64::from(u32::MAX)), 4), (0, 2)] {
        le(&mut tail, value, bytes);
    }
    Mini { head, body, body_length, tail, position: 0 }
}

/// Deflates a big file in blocks, all cores at once, into a scratch file that dies with its handle.
fn big(item: &Item, spool: &Path, level: Level, control: &Control) -> Result<Mini> {
    let mut out = fs::OpenOptions::new().access_mode(GENERIC_READ | GENERIC_WRITE | DELETE).create_new(true).open(spool)?;
    doomed(&out, true);
    let mut input = Counted::new(&item.path, control);
    let cores = std::thread::available_parallelism().map_or(4, usize::from);
    let (mut crc, mut size, mut length) = (crc32fast::Hasher::new(), 0, 0);
    let mut ahead = Vec::new();
    loop {
        // one block is read ahead, to know which is the last
        let mut group = Vec::new();
        let mut last = false;
        while group.len() < cores && !last {
            if ahead.is_empty() && size == 0 && group.is_empty() {
                (&mut input).take(BLOCK as u64).read_to_end(&mut ahead)?;
            }
            let block = std::mem::take(&mut ahead);
            (&mut input).take(BLOCK as u64).read_to_end(&mut ahead)?;
            last = ahead.is_empty();
            group.push((block, last));
        }
        size += group.iter().map(|(b, _)| b.len() as u64).sum::<u64>();
        let parts: Vec<_> = group.par_iter().map(|(block, last)| deflate_block(block, deflate_level(level), *last)).collect();
        for part in parts {
            let (bytes, part) = part?;
            crc.combine(&part);
            out.write_all(&bytes)?;
            length += bytes.len() as u64;
        }
        if last {
            break;
        }
    }
    Ok(mini(&item.name, dos_time(item.modified), out, length, size, crc.finalize()))
}

// ---- 7z ----

pub(crate) fn seven_failure(error: sevenz_rust2::Error, control: &Control) -> Error {
    if control.canceled() {
        return Error::Canceled;
    }
    match error {
        sevenz_rust2::Error::Io(error, _) | sevenz_rust2::Error::FileOpen(error, _) => error.into(),
        other => Error::Io(io::Error::other(other.to_string())),
    }
}

pub(crate) fn seven_methods(level: Level, total: u64, password: Option<&str>, control: &Control) -> Vec<EncoderConfiguration> {
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get() as u64);
    // level, block each core takes, and about what each core needs
    let (preset, chunk, per_core) = match level {
        Level::Store => (0, 0, 1),
        Level::Fast => (1, 4 << 20, 40 << 20),
        // 4 and not 5, whose dictionary does not let a block be smaller than 8 MB: a few files would go through one core
        Level::Normal => (4, (total / 8).clamp(4 << 20, 8 << 20), 160 << 20),
        Level::Max => (9, 64 << 20, 1100_u64 << 20),
    };
    let mut methods: Vec<EncoderConfiguration> = vec![if level == Level::Store {
        EncoderMethod::COPY.into()
    } else {
        let mut lzma = Lzma2Options::from_level_mt(preset, (memory_budget() / per_core).clamp(1, cores) as u32, chunk);
        if level == Level::Normal {
            // the rest of level 5
            lzma.set_dictionary_size(chunk as u32);
            lzma.set_nice_len(32);
        }
        lzma.set_cancellation(control.flag());
        lzma.into()
    }];
    if let Some(password) = password {
        methods.insert(0, AesEncoderOptions::new(Password::from(password)).into());
    }
    methods
}

fn seven(list: &[&Item], file: &mut Output, options: &Options, control: &Control) -> Result<()> {
    let mut writer = ArchiveWriter::new(file).map_err(|e| seven_failure(e, control))?;
    writer.set_content_methods(seven_methods(options.level, list.iter().map(|i| i.size).sum(), options.password, control));
    writer.set_encrypt_header(options.password.is_some() && options.hide_names);
    seven_into(&mut writer, list, control)?;
    writer.finish()?;
    Ok(())
}

pub(crate) fn seven_into<W: Write + Seek>(writer: &mut ArchiveWriter<W>, list: &[&Item], control: &Control) -> Result<()> {
    let failed = |e| seven_failure(e, control);
    let entry = |item: &Item| ArchiveEntry { has_windows_attributes: true, windows_attributes: item.attributes, ..ArchiveEntry::from_path(&item.path, item.name.clone()) };
    for item in list.iter().filter(|i| i.dir || i.size == 0) {
        writer.push_archive_entry::<&[u8]>(entry(item), None).map_err(failed)?;
        control.advance(0)?;
    }
    // alike files together compress better
    let mut files: Vec<&&Item> = list.iter().filter(|i| !i.dir && i.size > 0).collect();
    files.sort_by_cached_key(|item| (item.path.extension().map(|e| e.to_ascii_lowercase()), item.name.to_lowercase()));
    let mut next = 0;
    while next < files.len() {
        let (mut end, mut total) = (next, 0);
        while end < files.len() && (end == next || total + files[end].size <= SOLID) {
            total += files[end].size;
            end += 1;
        }
        let entries = files[next..end].iter().map(|i| entry(i)).collect();
        let readers = files[next..end].iter().map(|i| SourceReader::new(Counted::new(&i.path, control))).collect();
        writer.push_archive_entries(entries, readers).map_err(failed)?;
        next = end;
    }
    Ok(())
}

// ---- tar ----

// Each block is compressed on its own core into a whole gzip member, xz stream or zstd frame, which
// decoders join back.
struct Blocks<'a, W: Write> {
    out: W,
    held: Vec<u8>,
    codec: Codec,
    level: u32,
    block: usize,
    together: usize,
    control: &'a Control,
}

// The block goes in by pieces so a cancel does not wait for the whole of it.
fn feed<E: Write>(mut encoder: E, block: &[u8], control: &Control) -> io::Result<E> {
    for piece in block.chunks(1 << 16) {
        control.advance(0)?;
        encoder.write_all(piece)?;
    }
    control.advance(0)?;
    Ok(encoder)
}

impl<W: Write> Blocks<'_, W> {
    fn drain(&mut self) -> io::Result<()> {
        let (codec, level, control) = (self.codec, self.level, self.control);
        let parts: Vec<io::Result<Vec<u8>>> = self
            .held
            .par_chunks(self.block)
            .map(|block| match codec {
                Codec::Xz => {
                    let encoder = lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(level))?;
                    feed(encoder, block, control)?.finish()
                }
                Codec::Zst => {
                    let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), level as i32)?;
                    encoder.include_checksum(true)?;
                    feed(encoder, block, control)?.finish()
                }
                _ => feed(flate2::write::GzEncoder::new(Vec::new(), Compression::new(level)), block, control)?.finish(),
            })
            .collect();
        for part in parts {
            self.out.write_all(&part?)?;
        }
        self.held.clear();
        Ok(())
    }
}

impl<W: Write> Write for Blocks<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.held.extend_from_slice(bytes);
        if self.held.len() >= self.together * self.block {
            self.drain()?;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.drain()?;
        self.out.flush()
    }
}

fn pack<W: Write>(list: &[&Item], out: W, control: &Control) -> Result<W> {
    let mut tar = tar::Builder::new(out);
    for item in list {
        let mut header = tar::Header::new_gnu();
        header.set_mtime(item.modified.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs()));
        header.set_entry_type(if item.dir { tar::EntryType::Directory } else { tar::EntryType::Regular });
        header.set_mode(if item.dir { 0o755 } else { 0o644 });
        header.set_size(item.size);
        if item.dir {
            tar.append_data(&mut header, format!("{}/", item.name), io::empty())?;
            control.advance(0)?;
        } else {
            // the header already said the size: a file that grows is cut there, one that shrinks is an error
            let mut input = Counted::new(&item.path, control).take(item.size);
            tar.append_data(&mut header, &item.name, &mut input)?;
            if input.limit() > 0 {
                return Err(Error::Io(named(&item.path, io::Error::other("it changed while being packed"))));
            }
        }
    }
    Ok(tar.into_inner()?)
}

fn tar(list: &[&Item], file: &mut Output, codec: Codec, level: Level, control: &Control) -> Result<()> {
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get() as u64);
    let level = match level {
        Level::Store => Level::Fast,
        other => other,
    };
    let i = match level {
        Level::Max => 2,
        Level::Normal => 1,
        _ => 0,
    };
    // level of the codec, size of each block and about what each core needs to do one
    let (level, block, per_core): (u32, usize, u64) = match codec {
        Codec::Gz => (deflate_level(level), BLOCK, 4 << 20),
        Codec::Xz => ([1, 6, 9][i], [16, 16, 64][i] << 20, [40, 120, 900][i] << 20),
        Codec::Zst => ([1, 3, 19][i], [8, 8, 32][i] << 20, [32, 32, 200][i] << 20),
        Codec::Plain | Codec::Bz2 => return Err(Error::Unsupported("that kind of archive is only read".into())),
    };
    let workers = (memory_budget() / per_core).clamp(1, cores) as usize;
    let together = if codec == Codec::Gz { workers * 4 } else { workers };
    let out = BufWriter::with_capacity(BLOCK, file);
    let blocks = Blocks { out, held: Vec::new(), codec, level, block, together, control };
    pack(list, blocks, control)?.flush()?;
    Ok(())
}
