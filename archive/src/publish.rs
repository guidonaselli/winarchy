//! Extraction happens in a hidden folder next to the destination and is moved into place at the end.
//! A journal says what to put back if the process dies half way. Nothing it did not write is ever removed.

use crate::{Error, Result, names};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{ErrorKind, Read, Seek, SeekFrom, Write},
    os::windows::{ffi::OsStrExt, fs::{FileTimesExt, MetadataExt}},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Security::{DACL_SECURITY_INFORMATION, GetFileSecurityW, SetFileSecurityW},
    Storage::FileSystem::{
        FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_ENCRYPTED, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_NOT_CONTENT_INDEXED, FILE_ATTRIBUTE_SYSTEM, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        MoveFileExW, SetFileAttributesW,
    },
};

const PREFIX: &str = ".winarchy-extract-";
// an antivirus may hold a file just written for a moment
const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conflict {
    Replace,
    Skip,
    KeepBoth,
}

pub enum Layout<'a> {
    /// A single top item as it is, otherwise a folder called `name`.
    Smart { name: &'a str },
    /// Always a folder called `name`.
    Folder { name: &'a str },
    /// Straight into the destination, deciding what happens to names that are taken.
    Into(Conflict),
    /// Like `Into`, one choice per taken path; a path not listed keeps both.
    Chosen(&'a std::collections::HashMap<PathBuf, Conflict>),
}

#[derive(Debug, Default)]
pub struct Published {
    /// What now exists and did not before: what Undo sends to the Recycle Bin.
    pub created: Vec<PathBuf>,
    pub replaced: usize,
    pub skipped: usize,
}

type Stamp = (u64, std::time::SystemTime);

fn stamp_of(path: &Path) -> Option<Stamp> {
    path.symlink_metadata().ok().and_then(|m| Some((m.len(), m.modified().ok()?)))
}

#[derive(Serialize, Deserialize)]
enum Line {
    Staging(PathBuf),
    /// Target, where its original waits, what the job was about to put there, and from where.
    Apart(PathBuf, PathBuf, Option<Stamp>, #[serde(default)] Option<PathBuf>),
    Done,
}

pub struct Staging {
    pub folder: PathBuf,
    destination: PathBuf,
    record: PathBuf,
    journal: Option<File>,
    /// What a merge added; taken back if the rest of it fails.
    added: Vec<PathBuf>,
}

// The raw calls, unlike std, stop at 260 characters without the verbatim prefix.
fn wide(path: &Path) -> Vec<u16> {
    let mut text: Vec<u16> = path.as_os_str().encode_wide().collect();
    if text.len() >= 248 && !text.starts_with(&[92, 92, 63, 92]) && let Ok(full) = std::path::absolute(path) {
        let full: Vec<u16> = full.as_os_str().encode_wide().collect();
        let (prefix, skip) = if full.starts_with(&[92, 92]) { (r"\\?\UNC\", 2) } else { (r"\\?\", 0) };
        text = prefix.encode_utf16().chain(full[skip..].iter().copied()).collect();
    }
    text.push(0);
    text
}

fn set_attributes(path: &Path, attributes: u32) {
    unsafe { SetFileAttributesW(wide(path).as_ptr(), attributes) };
}

/// Never overwrites: a name that showed up meanwhile is an error.
pub(crate) fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    let deadline = Instant::now() + PATIENCE;
    loop {
        if unsafe { MoveFileExW(wide(from).as_ptr(), wide(to).as_ptr(), 0) } != 0 {
            return Ok(());
        }
        let error = std::io::Error::last_os_error();
        if Instant::now() > deadline || to.symlink_metadata().is_ok() {
            return Err(error);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The permissions of a file, or `None` where the disk has none.
fn rights(path: &Path) -> Option<Vec<u8>> {
    let path = wide(path);
    let mut needed = 0;
    unsafe { GetFileSecurityW(path.as_ptr(), DACL_SECURITY_INFORMATION, std::ptr::null_mut(), 0, &mut needed) };
    // u64 inside so the descriptor is aligned
    let mut held = vec![0_u64; (needed as usize).div_ceil(8)];
    let read = needed > 0 && unsafe { GetFileSecurityW(path.as_ptr(), DACL_SECURITY_INFORMATION, held.as_mut_ptr().cast(), needed, &mut needed) } != 0;
    read.then(|| held.iter().flat_map(|part| part.to_ne_bytes()).collect())
}

/// Puts `new` in the place of `old`, with its permissions, creation date, attributes and Internet mark.
/// `ReplaceFileW` does all that, but killed half way it leaves no file under that name.
/// Refuses when `old` is no longer as it was in `before`.
pub(crate) fn replace(new: &Path, old: &Path, before: &Metadata) -> std::io::Result<()> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let mark = |path: &Path| {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        stream
    };
    match fs::read(mark(old)) {
        Ok(bytes) => fs::write(mark(new), bytes)?,
        // there is none, or the disk cannot have it
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::InvalidFilename | ErrorKind::InvalidInput | ErrorKind::Unsupported) => {}
        Err(error) => return Err(error),
    }
    let file = OpenOptions::new().write(true).open(new)?;
    file.set_times(fs::FileTimes::new().set_created(before.created()?))?;
    file.sync_all()?;
    drop(file);
    if let Some(wanted) = rights(old)
        && rights(new).as_ref() != Some(&wanted)
    {
        let aligned: Vec<u64> = wanted.as_chunks().0.iter().map(|part| u64::from_ne_bytes(*part)).collect();
        if unsafe { SetFileSecurityW(wide(new).as_ptr(), DACL_SECURITY_INFORMATION, aligned.as_ptr().cast_mut().cast()) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    set_attributes(new, before.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED));
    let deadline = Instant::now() + PATIENCE;
    loop {
        let error = {
            let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
            let now = old.metadata()?;
            if now.len() != before.len() || now.modified()? != before.modified()? {
                return Err(std::io::Error::new(ErrorKind::ResourceBusy, "the archive changed meanwhile"));
            }
            if unsafe { MoveFileExW(wide(new).as_ptr(), wide(old).as_ptr(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) } != 0 {
                return Ok(());
            }
            std::io::Error::last_os_error()
        };
        if Instant::now() > deadline {
            return Err(error);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub(crate) fn encrypted(path: &Path) -> bool {
    path.metadata().is_ok_and(|found| found.file_attributes() & FILE_ATTRIBUTE_ENCRYPTED != 0)
}

pub(crate) fn taken(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// Moves `from` to `folder\name`, or to `name (2)` and so on.
pub(crate) fn move_beside(from: &Path, folder: &Path, name: &str, dir: bool) -> Result<PathBuf> {
    let mut to = folder.join(name);
    let mut number = 1;
    loop {
        if !taken(&to) {
            match move_new(from, &to) {
                Ok(()) => return Ok(to),
                Err(error) if !taken(&to) => return Err(error.into()),
                Err(_) => {}
            }
        }
        number += 1;
        if number > 10_000 {
            return Err(Error::Unsupported(format!("too many copies of {name}")));
        }
        to = folder.join(names::numbered(name, number, dir));
    }
}

fn is_plain_folder(path: &Path) -> bool {
    // links only: cloud folders are reparse points too, and are merged into
    path.symlink_metadata().is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
}

impl Staging {
    pub fn new(destination: &Path, records: &Path) -> Result<Self> {
        fs::create_dir_all(records)?;
        let id = format!("{}-{:x}", std::process::id(), std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos()));
        let record = records.join(&id);
        let mut journal = OpenOptions::new().read(true).append(true).create_new(true).open(&record)?;
        journal.lock()?;
        let folder = destination.join(format!("{PREFIX}{id}"));
        write_line(&mut journal, &Line::Staging(folder.clone()))?;
        if let Err(error) = fs::create_dir(&folder) {
            drop(journal);
            let _ = fs::remove_file(&record);
            return Err(error.into());
        }
        set_attributes(&folder, FILE_ATTRIBUTE_HIDDEN);
        Ok(Self { folder, destination: destination.to_path_buf(), record, journal: Some(journal), added: Vec::new() })
    }

    pub fn publish(mut self, layout: Layout, inside: &Path) -> Result<Published> {
        let mut published = Published::default();
        let inner = self.folder.join(inside);
        // two folders that differ only in case do not both keep their name
        let root = if is_plain_folder(&inner) { inner } else { self.folder.clone() };
        let items: Vec<fs::DirEntry> = fs::read_dir(&root)?.collect::<std::io::Result<_>>()?;
        match layout {
            Layout::Smart { .. } if items.len() == 1 => {
                let name = items[0].file_name().to_string_lossy().into_owned();
                let dir = items[0].file_type()?.is_dir();
                published.created.push(move_beside(&items[0].path(), &self.destination, &name, dir)?);
            }
            Layout::Smart { name } | Layout::Folder { name } => {
                set_attributes(&root, FILE_ATTRIBUTE_NORMAL);
                published.created.push(move_beside(&root, &self.destination, &names::component(name), true)?);
            }
            Layout::Into(conflict) => self.merge_all(&root, &|_| conflict, &mut published)?,
            Layout::Chosen(choices) => self.merge_all(&root, &|target| choices.get(target).copied().unwrap_or(Conflict::KeepBoth), &mut published)?,
        }
        self.commit();
        Ok(published)
    }

    fn apart(&self) -> PathBuf {
        let mut name = self.folder.clone().into_os_string();
        name.push("-old");
        name.into()
    }

    fn merge_all(&mut self, from: &Path, conflict: &dyn Fn(&Path) -> Conflict, published: &mut Published) -> Result<()> {
        let apart = self.apart();
        let to = self.destination.clone();
        self.merge(from, &to, conflict, &apart, published)
    }

    fn merge(&mut self, from: &Path, to: &Path, conflict: &dyn Fn(&Path) -> Conflict, apart: &Path, published: &mut Published) -> Result<()> {
        for item in fs::read_dir(from)?.collect::<std::io::Result<Vec<_>>>()? {
            let (source, target) = (item.path(), to.join(item.file_name()));
            let name = item.file_name().to_string_lossy().into_owned();
            let dir = item.file_type()?.is_dir();
            if !taken(&target) {
                move_new(&source, &target)?;
                self.added.push(target.clone());
                published.created.push(target);
            } else if dir && is_plain_folder(&target) {
                self.merge(&source, &target, conflict, apart, published)?;
            } else {
                let same_kind = !dir && target.symlink_metadata().is_ok_and(|m| m.is_file());
                match conflict(&target) {
                    Conflict::Skip => published.skipped += 1,
                    Conflict::Replace if same_kind => {
                        fs::create_dir_all(apart)?;
                        let old = apart.join(format!("{}", published.replaced));
                        write_line(self.journal.as_mut().unwrap(), &Line::Apart(target.clone(), old.clone(), stamp_of(&source), Some(source.clone())))?;
                        move_new(&target, &old)?;
                        move_new(&source, &target)?;
                        published.replaced += 1;
                    }
                    _ => {
                        let target = move_beside(&source, to, &name, dir)?;
                        self.added.push(target.clone());
                        published.created.push(target);
                    }
                }
            }
        }
        Ok(())
    }

    fn commit(&mut self) {
        let Some(mut journal) = self.journal.take() else { return };
        let done = write_line(&mut journal, &Line::Done).is_ok();
        drop(journal);
        if done && discard(&self.apart()) && discard(&self.folder) {
            let _ = fs::remove_file(&self.record);
        }
    }
}

impl Drop for Staging {
    // canceled or failed: put back what was set aside and remove only what was extracted
    fn drop(&mut self) {
        if let Some(journal) = self.journal.take() {
            // only in this process: after a crash they stay, since someone may have changed them since
            for (index, path) in self.added.iter().enumerate() {
                let _ = move_new(path, &self.folder.join(format!(".added-{index}")));
            }
            roll_back(&self.record, &journal, false);
        }
    }
}

fn write_line(journal: &mut File, line: &Line) -> Result<()> {
    let mut text = serde_json::to_vec(line).map_err(std::io::Error::from)?;
    text.push(b'\n');
    journal.write_all(&text)?;
    journal.sync_data()?;
    Ok(())
}

/// True once `path` is gone. Read-only files the archive declared are cleared first.
fn discard(path: &Path) -> bool {
    fs::remove_dir_all(path).is_ok() || !taken(path)
}

fn ours(path: &Path, record: &Path, suffix: &str) -> bool {
    path.file_name().zip(record.file_name()).is_some_and(|(name, id)| name.to_str() == Some(&format!("{PREFIX}{}{suffix}", id.to_string_lossy())))
}

// `crashed`: time has passed since the job died, so what it left may have been changed by hand.
fn roll_back(record: &Path, mut journal: &File, crashed: bool) {
    let mut text = Vec::new();
    // a journal that cannot be read is left for another time
    if journal.seek(SeekFrom::Start(0)).and_then(|_| journal.read_to_end(&mut text)).is_err() {
        return;
    }
    let lines: Vec<Line> = text.split(|&b| b == b'\n').filter_map(|line| serde_json::from_slice(line).ok()).collect();
    let Some(staging) = lines.iter().find_map(|line| match line {
        Line::Staging(path) if ours(path, record, "") => Some(path.clone()),
        _ => None,
    }) else {
        let _ = fs::remove_file(record);
        return;
    };
    // the drive is not there: nothing can be told apart from gone
    if !staging.parent().is_some_and(Path::is_dir) {
        return;
    }
    let done = lines.iter().any(|line| matches!(line, Line::Done));
    let mut apart = staging.clone().into_os_string();
    apart.push("-old");
    let apart = PathBuf::from(apart);
    // originals were set aside and neither folder is here: another drive may be using the letter
    if !done && !taken(&staging) && !taken(&apart) && lines.iter().any(|line| matches!(line, Line::Apart(..))) {
        return;
    }
    let mut clean = true;
    for (index, line) in lines.iter().enumerate().rev() {
        let Line::Apart(target, old, put, source) = line else { continue };
        if done || !taken(old) || !old.starts_with(&apart) {
            continue;
        }
        // what the job put there goes back to staging before the original returns
        let destination = staging.parent().unwrap_or(&staging);
        // journals of 3.5 and before do not name the source
        let source = source.clone().or_else(|| target.strip_prefix(destination).ok().map(|inside| staging.join(inside)));
        let moved = source.is_some_and(|source| !taken(&source));
        let changed = crashed && put.is_some() && stamp_of(target) != *put;
        if taken(target) && (!moved || changed) {
            // not ours, or edited since: the original comes back beside it
            let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            clean &= target.parent().is_some_and(|folder| move_beside(old, folder, &name, false).is_ok());
            continue;
        }
        if taken(target) && move_new(target, &staging.join(format!(".returned-{index}"))).is_err() {
            clean = false;
            continue;
        }
        clean &= move_new(old, target).is_ok();
    }
    // the folder of originals is only removed empty, unless the job finished
    clean &= if done { discard(&apart) } else { fs::remove_dir(&apart).is_ok() || !taken(&apart) };
    if clean && discard(&staging) {
        let _ = fs::remove_file(record);
    }
}

/// Undoes what killed jobs left. Only what a journal names, never what is found by name.
pub fn recover(records: &Path) {
    let Ok(entries) = fs::read_dir(records) else { return };
    for record in entries.flatten().map(|entry| entry.path()) {
        let Ok(file) = OpenOptions::new().read(true).append(true).open(&record) else { continue };
        // locked: that job is still running
        if file.try_lock().is_err() {
            continue;
        }
        let newborn = file.metadata().is_ok_and(|m| m.len() == 0 && m.modified().is_ok_and(|at| at.elapsed().is_ok_and(|age| age < Duration::from_secs(60))));
        if !newborn {
            // the lock is held until the end, so no one else works on this journal
            roll_back(&record, &file, true);
        }
    }
}
