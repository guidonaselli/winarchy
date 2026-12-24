//! A read-only view of the archive that many threads can use: each clone keeps its own position and buffer.

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    os::windows::fs::{FileExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::Arc,
};

const BUFFER: usize = 64 << 10;

/// The place of a file in a set cut in parts, from 1, and the name of any other part.
type Place = (u32, Box<dyn Fn(u32) -> PathBuf>);

/// `x.7z.001`; `x.part1.rar`; `x.rar`, which may go on in `x.r00`, `x.r01`...
fn place_of(path: &Path) -> Option<Place> {
    let name = path.file_name()?.to_str()?.to_owned();
    let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit()).then(|| text.parse::<u32>().ok()).flatten().filter(|&n| n > 0);
    let folder = path.to_path_buf();
    let (stem, end) = name.rsplit_once('.')?;
    if end.len() >= 3 && !stem.is_empty() && let Some(number) = digits(end) {
        let stem = stem.to_owned();
        let width = if end.starts_with('0') { end.len() } else { 3 };
        let part: Box<dyn Fn(u32) -> PathBuf> = Box::new(move |n| folder.with_file_name(format!("{stem}.{n:0width$}")));
        // a file that only happens to end in a number is no part of anything
        return (end.starts_with('0') || part(1).is_file()).then_some((number, part));
    }
    if !end.eq_ignore_ascii_case("rar") {
        return None;
    }
    if let Some(at) = stem.to_ascii_lowercase().rfind(".part")
        && let Some(number) = digits(&stem[at + 5..])
    {
        let (start, end, width) = (name[..at + 5].to_owned(), name[stem.len()..].to_owned(), stem.len() - at - 5);
        return Some((number, Box::new(move |n| folder.with_file_name(format!("{start}{n:0width$}{end}")))));
    }
    Some((1, Box::new(move |n| match n.checked_sub(2) {
        None => folder.clone(),
        Some(n) => folder.with_extension(format!("{}{:02}", char::from(b'r' + (n / 100).min(8) as u8), n % 100)),
    })))
}

fn together(part: &dyn Fn(u32) -> PathBuf) -> Vec<PathBuf> {
    (1..100_000).map(part).take_while(|p| p.is_file()).collect()
}

/// Every file of the archive `path` belongs to, in order, up to the first that is not there.
pub fn parts(path: &Path) -> Vec<PathBuf> {
    let found = place_of(path).map(|(_, part)| together(&part)).unwrap_or_default();
    if found.is_empty() { vec![path.to_path_buf()] } else { found }
}

fn shown(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// The part that is not there although others after it are.
pub(crate) fn gap(path: &Path) -> Option<String> {
    let (number, part) = place_of(path)?;
    let next = together(&part).len() as u32 + 1;
    let numbered = !shown(path).to_ascii_lowercase().ends_with(".rar");
    // shortcut: looks ten parts ahead, a longer hole reads as an archive cut short
    (number > next || numbered && (next + 1..next + 10).any(|n| part(n).is_file())).then(|| shown(&part(next)))
}

/// The part that would come after the last one there is.
pub(crate) fn following(path: &Path) -> Option<String> {
    let (_, part) = place_of(path)?;
    Some(shown(&part(together(&part).len() as u32 + 1)))
}

/// The same for an archive that did not open: the last part of a set is the one shorter than the first.
pub(crate) fn cut_short(path: &Path) -> Option<String> {
    let parts = parts(path);
    let length = |path: &PathBuf| path.metadata().map(|m| m.len()).ok();
    (length(parts.last()?) == length(parts.first()?)).then(|| following(path)).flatten()
}

pub struct Source {
    /// Where each part begins, and the part.
    files: Arc<Vec<(u64, File)>>,
    length: u64,
    position: u64,
    buffer: Vec<u8>,
    start: u64,
    /// Where the archive begins inside the file.
    base: u64,
}

impl Source {
    /// Others can read the archive meanwhile but not write or delete it.
    pub fn open(path: &Path) -> io::Result<Self> {
        let (mut files, mut length) = (Vec::new(), 0);
        for part in parts(path) {
            let file = open_shared(part)?;
            let size = file.metadata()?.len();
            files.push((length, file));
            length += size;
        }
        Ok(Self { files: Arc::new(files), length, position: 0, buffer: Vec::new(), start: 0, base: 0 })
    }

    /// Reads from `base` on, as if the file started there.
    pub fn skipping(mut self, base: u64) -> Self {
        self.length = self.length.saturating_sub(base);
        self.base = base;
        self
    }

    fn read_at(&self, out: &mut [u8], at: u64) -> io::Result<usize> {
        let index = self.files.partition_point(|(start, _)| *start <= at) - 1;
        let (start, file) = &self.files[index];
        let most = self.files.get(index + 1).map_or(out.len(), |(next, _)| out.len().min((next - at) as usize));
        file.seek_read(&mut out[..most], at - start)
    }
}

/// Others may read it meanwhile, never change it.
pub(crate) fn open_shared(path: impl AsRef<Path>) -> io::Result<File> {
    std::fs::OpenOptions::new().read(true).share_mode(1).open(path)
}

impl Clone for Source {
    fn clone(&self) -> Self {
        Self { files: self.files.clone(), length: self.length, position: 0, buffer: Vec::new(), start: 0, base: self.base }
    }
}

impl Read for Source {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let buffered = self.position.checked_sub(self.start).filter(|&at| at < self.buffer.len() as u64);
        let read = match buffered {
            Some(at) => {
                let rest = &self.buffer[at as usize..];
                let count = rest.len().min(out.len());
                out[..count].copy_from_slice(&rest[..count]);
                count
            }
            None if out.len() >= BUFFER => self.read_at(out, self.base + self.position)?,
            None => {
                let mut buffer = std::mem::take(&mut self.buffer);
                buffer.resize(BUFFER, 0);
                let count = self.read_at(&mut buffer, self.base + self.position)?;
                buffer.truncate(count);
                self.buffer = buffer;
                self.start = self.position;
                let taken = count.min(out.len());
                out[..taken].copy_from_slice(&self.buffer[..taken]);
                taken
            }
        };
        self.position += read as u64;
        Ok(read)
    }
}

impl Seek for Source {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let target = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(by) => self.length.checked_add_signed(by),
            SeekFrom::Current(by) => self.position.checked_add_signed(by),
        };
        self.position = target.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        Ok(self.position)
    }
}
