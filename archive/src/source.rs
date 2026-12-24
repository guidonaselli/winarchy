//! A read-only view of the archive that many threads can use: each clone keeps its own position and buffer.

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    os::windows::fs::{FileExt, OpenOptionsExt},
    path::Path,
    sync::Arc,
};

const BUFFER: usize = 64 << 10;

pub struct Source {
    file: Arc<File>,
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
        let file = open_shared(path)?;
        let length = file.metadata()?.len();
        Ok(Self { file: Arc::new(file), length, position: 0, buffer: Vec::new(), start: 0, base: 0 })
    }

    /// Reads from `base` on, as if the file started there.
    pub fn skipping(mut self, base: u64) -> Self {
        self.length = self.length.saturating_sub(base);
        self.base = base;
        self
    }
}

/// Others may read it meanwhile, never change it.
pub(crate) fn open_shared(path: impl AsRef<Path>) -> io::Result<File> {
    std::fs::OpenOptions::new().read(true).share_mode(1).open(path)
}

impl Clone for Source {
    fn clone(&self) -> Self {
        Self { file: self.file.clone(), length: self.length, position: 0, buffer: Vec::new(), start: 0, base: self.base }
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
            None if out.len() >= BUFFER => self.file.seek_read(out, self.base + self.position)?,
            None => {
                self.buffer.resize(BUFFER, 0);
                let count = self.file.seek_read(&mut self.buffer, self.base + self.position)?;
                self.buffer.truncate(count);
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
