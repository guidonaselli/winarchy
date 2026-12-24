//! Winarchy's archive engine: readers hand entries and bytes to one writer that owns every safety rule.
#![cfg(windows)]

mod archive;
pub mod create;
pub mod edit;
pub mod names;
pub mod publish;
pub mod rar;
pub mod sink;
pub mod sevenz;
mod source;
pub mod tar;
pub mod zip;

pub use archive::{Archive, Cost, Format, Request, Summary, detect};
pub use publish::{Conflict, Layout, Published};
pub use source::parts;
pub use tar::Codec;

use std::{
    fmt, io,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime},
};

#[derive(Debug)]
pub enum Error {
    Canceled,
    NeedPassword,
    WrongPassword,
    Damaged(String),
    Unsupported(String),
    /// The name of a part that is not beside the others.
    Missing(String),
    DiskFull,
    /// What does not fit in one file of a FAT disk.
    TooBig(String),
    Io(io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Canceled => f.write_str("canceled"),
            Self::NeedPassword => f.write_str("a password is needed"),
            Self::WrongPassword => f.write_str("wrong password"),
            Self::Damaged(why) => write!(f, "the archive is damaged: {why}"),
            Self::Unsupported(what) => write!(f, "not supported: {what}"),
            Self::Missing(part) => write!(f, "a part is missing: {part}"),
            Self::DiskFull => f.write_str("the disk is full"),
            Self::TooBig(what) => write!(f, "this disk (FAT32) does not take files over 4 GB: {what}"),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        // ERROR_HANDLE_DISK_FULL and ERROR_DISK_FULL
        if matches!(error.raw_os_error(), Some(39 | 112)) {
            return Self::DiskFull;
        }
        match error.get_ref().and_then(|inner| inner.downcast_ref::<Marker>()) {
            Some(Marker::Canceled) => Self::Canceled,
            Some(Marker::Oversize) => Self::Damaged(error.to_string()),
            None => Self::Io(error),
        }
    }
}

// Carries what happened through the `io::Read` and `io::Write` of third-party decoders.
#[derive(Debug)]
enum Marker {
    Canceled,
    Oversize,
}

impl fmt::Display for Marker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Canceled => "canceled",
            Self::Oversize => "an entry is bigger than the archive declares",
        })
    }
}

impl std::error::Error for Marker {}

/// What the interface shares with a running job: it cancels, pauses and reads the progress.
#[derive(Default)]
pub struct Control {
    cancel: Arc<AtomicBool>,
    pause: AtomicBool,
    done: AtomicU64,
}

impl Control {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn set_paused(&self, paused: bool) {
        self.pause.store(paused, Ordering::Relaxed);
    }

    pub fn done(&self) -> u64 {
        self.done.load(Ordering::Relaxed)
    }

    pub fn canceled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Another one that stops with this one and counts apart.
    pub(crate) fn quiet(&self) -> Self {
        Self { cancel: self.cancel.clone(), ..Default::default() }
    }

    /// The raw flag, for an encoder that polls one itself.
    pub(crate) fn flag(&self) -> Arc<AtomicBool> {
        self.cancel.clone()
    }

    /// Counts `bytes`, waits while paused and fails once canceled. Every block read or written goes through here.
    pub fn advance(&self, bytes: u64) -> io::Result<()> {
        self.done.fetch_add(bytes, Ordering::Relaxed);
        while self.pause.load(Ordering::Relaxed) && !self.canceled() {
            std::thread::sleep(Duration::from_millis(50));
        }
        if self.canceled() {
            return Err(io::Error::other(Marker::Canceled));
        }
        Ok(())
    }
}

/// Lets a cancel or a pause cut in while a decoder runs through data nobody is written.
pub(crate) struct Checked<'c, R>(pub R, pub &'c dyn Fn() -> Result<()>);

impl<R: io::Read> io::Read for Checked<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        match (self.1)() {
            Ok(()) => self.0.read(out),
            Err(Error::Canceled) => Err(io::Error::other(Marker::Canceled)),
            Err(error) => Err(io::Error::other(error)),
        }
    }
}

/// Why an entry is not written to disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    Outside,
    Link,
    Special,
}

/// The size of an entry whose format does not say it.
pub const UNKNOWN: u64 = u64::MAX;

#[derive(Clone, Debug)]
pub struct Entry {
    /// Safe path components, ready to be created under a folder. Empty when `skip` says so.
    pub path: Vec<String>,
    /// The name as the archive has it, safe to show.
    pub shown: String,
    pub dir: bool,
    pub size: u64,
    pub packed: u64,
    pub modified: Option<SystemTime>,
    /// Windows read-only and hidden bits.
    pub attributes: u32,
    pub encrypted: bool,
    pub skip: Option<Skip>,
}

impl Entry {
    pub fn new(name: &str, dir: bool, size: u64) -> Self {
        let (path, skip) = match names::clean(name) {
            Some(path) => (path, None),
            None => (Vec::new(), Some(Skip::Outside)),
        };
        Self { path, shown: names::shown(name), dir, size, packed: 0, modified: None, attributes: 0, encrypted: false, skip }
    }
}

/// Where extracted entries go: the disk, or nowhere when an archive is only being tested.
pub trait Target: Sync {
    /// Fails once the job is canceled, for work that writes nothing.
    fn check(&self) -> Result<()>;
    fn directory(&self, entry: &Entry) -> Result<()>;
    fn file<'t>(&'t self, entry: &Entry) -> Result<Box<dyn Output + 't>>;
}

pub trait Output: io::Write {
    /// Keeps the file. Dropped without this, it never existed.
    fn finish(self: Box<Self>) -> Result<()>;
}

/// An entry that could not be read while the rest of the archive can.
#[derive(Debug)]
pub struct Damage {
    pub name: String,
    pub why: String,
}

/// Reads everything and checks every sum without writing.
pub struct Nowhere<'a>(pub &'a Control);

struct Discard<'a>(&'a Control, u64, u64);

impl Target for Nowhere<'_> {
    fn check(&self) -> Result<()> {
        Ok(self.0.advance(0)?)
    }

    fn directory(&self, _: &Entry) -> Result<()> {
        Ok(())
    }

    fn file<'t>(&'t self, entry: &Entry) -> Result<Box<dyn Output + 't>> {
        Ok(Box::new(Discard(self.0, entry.size, entry.size)))
    }
}

impl io::Write for Discard<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() as u64 > self.1 {
            return Err(io::Error::other(Marker::Oversize));
        }
        self.1 -= bytes.len() as u64;
        self.0.advance(bytes.len() as u64)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Output for Discard<'_> {
    fn finish(self: Box<Self>) -> Result<()> {
        if self.1 != 0 && self.2 != UNKNOWN {
            return Err(Error::Damaged("an entry is shorter than declared".into()));
        }
        Ok(())
    }
}
