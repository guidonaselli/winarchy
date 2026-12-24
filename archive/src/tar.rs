//! tar, plain or inside a compressor, and a single compressed file. Both are read from start to end.

use crate::{Checked, Damage, Entry, Error, Result, Skip, Target, UNKNOWN, source::Source};
use std::{
    cell::Cell,
    io::{self, BufReader, Read, Seek, Write},
    path::Path,
    rc::Rc,
    time::{Duration, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    Plain,
    Gz,
    Xz,
    Zst,
    Bz2,
}

impl Codec {
    pub fn of(start: &[u8]) -> Self {
        match start {
            [0x1F, 0x8B, ..] => Self::Gz,
            [0xFD, b'7', b'z', b'X', b'Z', 0, ..] => Self::Xz,
            [0x28, 0xB5, 0x2F, 0xFD, ..] => Self::Zst,
            [b'B', b'Z', b'h', b'1'..=b'9', ..] => Self::Bz2,
            _ => Self::Plain,
        }
    }

    pub(crate) fn open(self, path: &Path) -> Result<Box<dyn Read>> {
        let file = BufReader::with_capacity(64 << 10, Source::open(path)?);
        Ok(match self {
            Self::Plain => Box::new(file),
            // several streams one after another are one file
            Self::Gz => Box::new(flate2::read::MultiGzDecoder::new(file)),
            Self::Xz => Box::new(lzma_rust2::XzReader::new(file, true)),
            Self::Zst => Box::new(zstd::stream::read::Decoder::with_buffer(file)?),
            Self::Bz2 => Box::new(bzip2::read::MultiBzDecoder::new(file)),
        })
    }
}

/// The tar crate holds long names and extended headers whole: this bounds what it reads to find an entry.
struct Metered<R>(R, Rc<Cell<u64>>);

impl<R: Read> Read for Metered<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.1.get() == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "a header is far too large"));
        }
        let most = self.1.get().min(out.len() as u64) as usize;
        let count = self.0.read(&mut out[..most])?;
        self.1.set(self.1.get() - count as u64);
        Ok(count)
    }
}

const HEADERS: u64 = 4 << 20;

/// What may be read to reach the entry after one of `size` bytes.
fn past(size: u64) -> u64 {
    size.saturating_add(511 + HEADERS)
}

fn read_failure(error: io::Error) -> Error {
    if error.get_ref().is_some_and(|inner| inner.is::<crate::Marker>()) {
        return error.into();
    }
    match error.kind() {
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof | io::ErrorKind::InvalidInput | io::ErrorKind::Other => Error::Damaged(error.to_string()),
        _ => error.into(),
    }
}

/// True when the decompressed content starts like a tar.
pub(crate) fn holds_tar(codec: Codec, path: &Path) -> bool {
    let mut block = [0; 512];
    codec.open(path).ok().is_some_and(|mut reader| reader.read_exact(&mut block).is_ok()) && &block[257..262] == b"ustar"
}

fn pour(reader: &mut dyn Read, output: &mut dyn Write) -> Result<()> {
    let mut block = vec![0; 64 << 10];
    loop {
        match reader.read(&mut block) {
            Ok(0) => return Ok(()),
            Ok(count) => output.write_all(&block[..count])?,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(read_failure(error)),
        }
    }
}

pub struct Tar {
    codec: Codec,
    path: std::path::PathBuf,
    /// A single compressed file, not a tar.
    single: bool,
    pub entries: Vec<Entry>,
    /// The list stops where the archive stops making sense.
    pub cut: Option<String>,
}

fn entry_of<R: Read>(item: &tar::Entry<R>) -> Entry {
    let header = item.header();
    let kind = header.entry_type();
    let mut entry = Entry::new(&String::from_utf8_lossy(&item.path_bytes()), kind.is_dir(), item.size());
    entry.modified = header.mtime().ok().and_then(|seconds| UNIX_EPOCH.checked_add(Duration::from_secs(seconds)));
    if kind.is_symlink() || kind.is_hard_link() {
        entry.skip = Some(Skip::Link);
    } else if !kind.is_file() && !kind.is_dir() && !kind.is_contiguous() && !kind.is_gnu_sparse() {
        entry.skip = Some(Skip::Special);
    }
    entry
}

/// A plain tar says that it is whole with two empty records.
pub(crate) fn ends(path: &Path) -> Result<bool> {
    let mut source = Source::open(path)?;
    let mut end = Vec::new();
    if source.seek(io::SeekFrom::End(-1024)).is_ok() {
        source.read_to_end(&mut end)?;
    }
    Ok(end.len() == 1024 && end.iter().all(|&byte| byte == 0))
}

// What a listing may hold in memory.
const MOST: usize = 2_000_000;

impl Tar {
    /// Lists a tar, which means reading it all; `check` is where a long one is canceled.
    pub fn open(path: &Path, codec: Codec, check: &dyn Fn() -> Result<()>) -> Result<Self> {
        let mut entries = Vec::new();
        let mut cut = None;
        let allowed = Rc::new(Cell::new(HEADERS));
        let mut archive = tar::Archive::new(Metered(Checked(codec.open(path)?, check), allowed.clone()));
        for item in archive.entries().map_err(read_failure)? {
            check()?;
            if entries.len() >= MOST {
                return Err(Error::Unsupported("too many entries to list".into()));
            }
            match item {
                Ok(item) => {
                    let entry = entry_of(&item);
                    allowed.set(past(entry.size));
                    entries.push(entry);
                }
                Err(error) => {
                    cut = Some(error.to_string());
                    break;
                }
            }
        }
        if let Some(why) = cut.clone().filter(|_| entries.is_empty()) {
            return Err(Error::Damaged(why));
        }
        Ok(Self { codec, path: path.to_path_buf(), single: false, entries, cut })
    }

    /// A lone `.gz`, `.xz`, `.zst` or `.bz2`: one file, named after the archive.
    pub fn single(path: &Path, codec: Codec) -> Self {
        let name = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        let mut entry = Entry::new(&name, false, UNKNOWN);
        entry.packed = path.metadata().map_or(0, |m| m.len());
        entry.modified = path.metadata().and_then(|m| m.modified()).ok();
        Self { codec, path: path.to_path_buf(), single: true, entries: vec![entry], cut: None }
    }

    /// `limit` stops a lone file, whose size is not declared, from growing without end.
    pub fn extract(&self, wanted: &dyn Fn(usize) -> bool, limit: u64, target: &dyn Target) -> Result<Vec<Damage>> {
        let mut damaged = Vec::new();
        let mut reader = self.codec.open(&self.path)?;
        if self.single {
            if wanted(0) {
                let entry = &self.entries[0];
                let mut output = target.file(entry)?;
                let mut limited = (&mut reader).take(limit);
                match pour(&mut limited, &mut output).and_then(|()| match limited.limit() {
                    0 => Err(Error::Unsupported("it expands far more than usual".into())),
                    _ => Ok(()),
                }) {
                    Ok(()) => output.finish()?,
                    Err(error @ Error::Damaged(_)) => damaged.push(Damage { name: entry.shown.clone(), why: error.to_string() }),
                    Err(error) => return Err(error),
                }
            }
            return Ok(damaged);
        }
        let Some(last) = (0..self.entries.len()).rev().find(|&i| wanted(i) && self.entries[i].skip.is_none()) else { return Ok(damaged) };
        let check = || target.check();
        let allowed = Rc::new(Cell::new(HEADERS));
        let mut archive = tar::Archive::new(Metered(Checked(reader, &check), allowed.clone()));
        let mut items = archive.entries().map_err(read_failure)?;
        for index in 0..=last {
            target.check()?;
            let entry = &self.entries[index];
            let next = items.next();
            // its data is read or skipped from here to the next header
            allowed.set(past(entry.size));
            let result = match next {
                Some(Ok(mut item)) if wanted(index) && entry.skip.is_none() => {
                    if entry.dir {
                        target.directory(entry)
                    } else {
                        let mut output = target.file(entry)?;
                        pour(&mut item, &mut output).and_then(|()| output.finish())
                    }
                }
                Some(Ok(_)) => Ok(()),
                Some(Err(error)) => Err(read_failure(error)),
                None => Err(Error::Damaged("the archive ends early".into())),
            };
            match result {
                Ok(()) => {}
                Err(error @ Error::Damaged(_)) => {
                    // nothing can be found past a broken spot
                    damaged.extend((index..=last).filter(|&i| wanted(i)).map(|i| Damage { name: self.entries[i].shown.clone(), why: error.to_string() }));
                    break;
                }
                Err(error) => return Err(error),
            }
        }
        if let Some(why) = &self.cut {
            damaged.push(Damage { name: self.path.display().to_string(), why: why.clone() });
        }
        Ok(damaged)
    }
}
