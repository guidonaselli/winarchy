//! One door for every format: what an archive is, what is inside, and extracting it safely.

use crate::{
    Control, Damage, Entry, Error, Nowhere, Result, Target,
    publish::{Layout, Published, Staging},
    rar::Rar,
    sevenz::SevenZ,
    sink::Sink,
    source::{self, Source},
    tar::{self, Codec, Tar},
    zip::Zip,
};
use std::{
    fs::File,
    io::Read,
    os::windows::ffi::OsStrExt,
    path::Path,
};
use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetVolumeInformationW, GetVolumePathNameW};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Zip,
    SevenZ,
    Rar,
    Tar(Codec),
    Single(Codec),
}

/// By content, never by the extension. Self-extracting programs count when `embedded`.
pub fn detect(path: &Path, embedded: bool) -> Result<Format> {
    let mut start = Vec::with_capacity(1 << 16);
    Source::open(path)?.take(if embedded { 8 << 20 } else { 1 << 16 }).read_to_end(&mut start)?;
    let signature = |at: &[u8]| match at {
        [b'P', b'K', 3 | 5 | 7, 4 | 6 | 8, ..] => Some(Format::Zip),
        [b'7', b'z', 0xBC, 0xAF, 0x27, 0x1C, ..] => Some(Format::SevenZ),
        [b'R', b'a', b'r', b'!', 0x1A, 7, ..] | [b'R', b'E', 0x7E, 0x5E, ..] => Some(Format::Rar),
        _ => None,
    };
    if let Some(format) = signature(&start) {
        return Ok(format);
    }
    match Codec::of(&start) {
        Codec::Plain if start.get(257..262) == Some(b"ustar") => return Ok(Format::Tar(Codec::Plain)),
        Codec::Plain => {}
        codec => return Ok(if tar::holds_tar(codec, path) { Format::Tar(codec) } else { Format::Single(codec) }),
    }
    // a zip with something in front of it, or a self-extracting program
    if start.starts_with(b"MZ") && embedded {
        if let Some(format) = (1..start.len()).find_map(|at| signature(&start[at..]).filter(|&f| f != Format::Zip)) {
            return Ok(format);
        }
        if ::zip::ZipArchive::new(Source::open(path)?).is_ok() {
            return Ok(Format::Zip);
        }
    }
    Err(Error::Unsupported("this file is not a known archive".into()))
}

pub(crate) enum Reader {
    Zip(Zip),
    SevenZ(Box<SevenZ>),
    Tar(Tar),
    Rar(Rar),
}

pub struct Archive {
    pub format: Format,
    pub(crate) reader: Reader,
    parts: Vec<std::path::PathBuf>,
}

/// What a person has to agree to before an extraction starts.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Cost {
    pub files: u64,
    /// Zero for entries whose size the format does not say.
    pub bytes: u64,
    pub packed: u64,
    /// So many files, or so much out of so little, that it may be a bomb.
    pub suspicious: bool,
}

#[derive(Debug, Default)]
pub struct Summary {
    pub published: Published,
    pub damaged: Vec<Damage>,
    /// Entries left out because writing them would be unsafe, with the reason.
    pub omitted: Vec<(String, crate::Skip)>,
    pub renamed: Vec<String>,
}

pub struct Request<'a> {
    pub destination: &'a Path,
    pub layout: Layout<'a>,
    /// Indexes into `entries`; `None` is all of them.
    pub selection: Option<&'a [usize]>,
    /// The folder of the archive the selection was made in: its contents land in the destination, not the folder.
    pub inside: &'a Path,
    pub passwords: &'a [String],
    /// Keeps what can be read when some entries cannot, in a folder called like this.
    pub salvage: Option<&'a str>,
    /// The person saw `Cost::suspicious` and went on.
    pub trusted: bool,
    /// Where the crash journals live.
    pub records: &'a Path,
}

pub(crate) fn free_bytes(folder: &Path) -> Option<u64> {
    let wide: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    (unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) } != 0).then_some(free)
}

/// The largest file the disk of `folder` takes, when that is a limit worth telling.
pub(crate) fn largest_file(folder: &Path) -> Option<u64> {
    let wide: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let (mut root, mut system) = ([0u16; 512], [0u16; 32]);
    use std::ptr::null_mut;
    let known = unsafe {
        GetVolumePathNameW(wide.as_ptr(), root.as_mut_ptr(), root.len() as u32) != 0
            && GetVolumeInformationW(root.as_ptr(), null_mut(), 0, null_mut(), null_mut(), null_mut(), system.as_mut_ptr(), system.len() as u32) != 0
    };
    (known && String::from_utf16_lossy(&system).starts_with("FAT")).then_some(u32::MAX.into())
}

fn mark_of(archive: &Path) -> Option<Vec<u8>> {
    let mut stream = archive.as_os_str().to_os_string();
    stream.push(":Zone.Identifier");
    let mut mark = Vec::new();
    File::open(stream).ok()?.take(64 << 10).read_to_end(&mut mark).ok()?;
    Some(mark)
}

impl Archive {
    pub fn open(path: &Path, passwords: &[String], embedded: bool, control: &Control) -> Result<Self> {
        Self::open_in(path, passwords, embedded, None, control)
    }

    /// `page`: the code page of the names of an old zip.
    pub fn open_in(path: &Path, passwords: &[String], embedded: bool, page: Option<u32>, control: &Control) -> Result<Self> {
        if let Some(part) = source::gap(path) {
            return Err(Error::Missing(part));
        }
        let found = detect(path, embedded);
        let format = found.as_ref().ok().copied();
        found.and_then(|format| Self::read(path, format, passwords, page, control)).map_err(|error| match error {
            Error::Canceled | Error::NeedPassword | Error::WrongPassword | Error::Missing(_) | Error::DiskFull => error,
            // the last piece of such a set seldom starts like a zip
            _ if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) && path.with_extension("z01").is_file() => {
                Error::Unsupported("this zip is split in .z01 parts, which only WinRAR and 7-Zip join".into())
            }
            Error::Unsupported(_) => error,
            Error::Io(ref why) if why.kind() != std::io::ErrorKind::UnexpectedEof => error,
            _ if matches!(format, None | Some(Format::Rar)) => error,
            _ => source::cut_short(path).map_or(error, Error::Missing),
        })
    }

    fn read(path: &Path, format: Format, passwords: &[String], page: Option<u32>, control: &Control) -> Result<Self> {
        let reader = match format {
            Format::Zip => Reader::Zip(Zip::open(path, page)?),
            Format::SevenZ => Reader::SevenZ(Box::new(SevenZ::open(path, passwords)?)),
            Format::Tar(codec) => {
                let tar = Tar::open(path, codec, &|| Ok(control.advance(0)?))?;
                if (tar.cut.is_some() || codec == Codec::Plain && !tar::ends(path)?)
                    && let Some(part) = source::cut_short(path)
                {
                    return Err(Error::Missing(part));
                }
                Reader::Tar(tar)
            }
            Format::Single(codec) => Reader::Tar(Tar::single(path, codec)),
            Format::Rar => Reader::Rar(Rar::open(path, passwords, &|| Ok(control.advance(0)?))?),
        };
        let parts = if let Reader::Rar(rar) = &reader { rar.volumes.clone() } else { source::parts(path) };
        Ok(Self { format, reader, parts })
    }

    /// The files it was read from, and no other that is only named like them.
    pub fn parts(&self) -> &[std::path::PathBuf] {
        &self.parts
    }

    pub fn entries(&self) -> &[Entry] {
        match &self.reader {
            Reader::Zip(zip) => &zip.entries,
            Reader::SevenZ(seven) => &seven.entries,
            Reader::Tar(tar) => &tar.entries,
            Reader::Rar(rar) => &rar.entries,
        }
    }

    pub fn comment(&self) -> &str {
        match &self.reader {
            Reader::Zip(zip) => &zip.comment,
            _ => "",
        }
    }

    /// The letters of some name are a guess, so another code page may read them better.
    pub fn guessed_names(&self) -> bool {
        matches!(&self.reader, Reader::Zip(zip) if zip.guessed)
    }

    /// Only a zip reaches one entry without unpacking what comes before it.
    pub fn cost_to_reach(&self, index: usize) -> u64 {
        let entries = self.entries();
        let read = if matches!(self.reader, Reader::Zip(_)) { &entries[index..=index] } else { &entries[..=index] };
        read.iter().filter(|entry| !entry.dir).fold(0, |sum: u64, entry| sum.saturating_add(entry.size))
    }

    pub fn cost(&self, selection: Option<&[usize]>) -> Cost {
        let wanted = wanted(selection, self.entries().len());
        let mut cost = Cost::default();
        for (_, entry) in self.entries().iter().enumerate().filter(|&(i, e)| wanted[i] && !e.dir) {
            cost.files += 1;
            cost.bytes = cost.bytes.saturating_add(if entry.size == crate::UNKNOWN { 0 } else { entry.size });
        }
        cost.packed = self.parts.iter().filter_map(|part| part.metadata().ok()).map(|m| m.len()).sum();
        cost.suspicious = wanted.iter().filter(|&&w| w).count() > 1_000_000 || cost.bytes > 10 << 30 && cost.bytes / cost.packed.max(1) > 200;
        cost
    }

    pub(crate) fn pour(&self, wanted: &[bool], passwords: &[String], limit: u64, target: &dyn Target) -> Result<Vec<Damage>> {
        let pick = |i: usize| wanted[i];
        match &self.reader {
            Reader::Zip(zip) => zip.extract(&pick, passwords, target),
            Reader::SevenZ(seven) => seven.extract(&pick, passwords, target),
            Reader::Tar(tar) => tar.extract(&pick, limit, target),
            Reader::Rar(rar) => rar.extract(&pick, passwords, target),
        }
    }

    /// Reads everything and checks every sum without writing anything.
    pub fn test(&self, passwords: &[String], control: &Control) -> Result<Vec<Damage>> {
        self.pour(&wanted(None, self.entries().len()), passwords, u64::MAX, &Nowhere(control))
    }

    /// Everything goes to a hidden folder first: a canceled, failed or damaged extraction leaves nothing,
    /// unless the caller asked to salvage what can be read.
    pub fn extract(&self, request: Request, control: &Control) -> Result<Summary> {
        let wanted = wanted(request.selection, self.entries().len());
        let cost = self.cost(request.selection);
        if cost.suspicious && !request.trusted {
            return Err(Error::Unsupported("it expands far more than usual".into()));
        }
        if free_bytes(request.destination).is_some_and(|free| free < cost.bytes) {
            return Err(Error::DiskFull);
        }
        if let Some(limit) = largest_file(request.destination)
            && let Some((_, entry)) = self.entries().iter().enumerate().find(|&(i, e)| wanted[i] && e.size != crate::UNKNOWN && e.size > limit)
        {
            return Err(Error::TooBig(entry.shown.clone()));
        }
        let omitted = self.entries().iter().enumerate().filter(|&(i, _)| wanted[i]).filter_map(|(_, e)| Some((e.shown.clone(), e.skip?))).collect();
        let staging = Staging::new(request.destination, request.records)?;
        let sink = Sink::new(&staging.folder, mark_of(&self.parts[0]), control)?;
        let limit = if request.trusted { u64::MAX } else { cost.packed.saturating_mul(200).max(10 << 30) };
        let damaged = self.pour(&wanted, request.passwords, limit, &sink)?;
        let renamed = sink.renamed();
        sink.close();
        let layout = match (damaged.first(), request.salvage) {
            (Some(first), None) => return Err(Error::Damaged(if first.name.is_empty() { first.why.clone() } else { format!("{}: {}", first.name, first.why) })),
            (Some(_), Some(name)) => Layout::Folder { name },
            _ => request.layout,
        };
        control.advance(0)?;
        Ok(Summary { published: staging.publish(layout, request.inside)?, damaged, omitted, renamed })
    }
}

fn wanted(selection: Option<&[usize]>, count: usize) -> Vec<bool> {
    let mut wanted = vec![selection.is_none(); count];
    for &index in selection.unwrap_or_default() {
        if let Some(slot) = wanted.get_mut(index) {
            *slot = true;
        }
    }
    wanted
}
