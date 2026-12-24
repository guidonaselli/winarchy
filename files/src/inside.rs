//! What is inside an archive, shown as folders. A place in there is the archive's path followed by the path inside
//! it, which no real folder can have because the archive is a file.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, atomic::{AtomicU64, Ordering}},
};
use winarchy_archive::{Archive, Conflict, Control, Error, Format, Layout, Request, UNKNOWN};

use crate::directory::{self, Entry};

const HIDDEN: u32 = 2;
/// Above this, a compressed tar takes long enough to list that it needs progress and a way out.
const LISTED_AT_ONCE: u64 = 16 << 20;
/// What may be unpacked only to show a preview.
const PEEK_LIMIT: u64 = 64 << 20;

/// Size and date of every file of the archive, to know that the index still describes it.
type Stamp = Vec<(u64, Option<std::time::SystemTime>)>;

fn stamp(file: &Path) -> Option<Stamp> {
    let of = |part: &PathBuf| part.metadata().ok().filter(fs::Metadata::is_file).map(|metadata| (metadata.len(), metadata.modified().ok()));
    winarchy_archive::parts(file).iter().map(of).collect()
}

pub struct Index {
    /// The place it is shown at. An archive inside another one has no file there.
    pub root: PathBuf,
    /// The file that is read: `disk`, or the copy of an archive that was inside it.
    pub file: PathBuf,
    /// The archive on disk that holds it.
    pub disk: PathBuf,
    stamp: Option<Stamp>,
    copy: Option<PathBuf>,
    pub format: Format,
    pub files: u64,
    pub bytes: u64,
    pub encrypted: bool,
    /// Links and names that Windows cannot hold, which are never shown nor extracted.
    pub left_out: usize,
    pub comment: String,
    pub guessed_names: bool,
    pub page: Option<u32>,
    folders: HashMap<PathBuf, Vec<Entry>>,
}

impl std::fmt::Debug for Index {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Index").field("root", &self.root).field("files", &self.files).finish()
    }
}

impl Drop for Index {
    fn drop(&mut self) {
        if let Some(copy) = &self.copy {
            let _ = fs::remove_dir_all(copy);
        }
    }
}

fn interior(entry: &winarchy_archive::Entry) -> PathBuf {
    entry.path.iter().collect()
}

impl Index {
    fn read(root: PathBuf, file: PathBuf, disk: PathBuf, copy: Option<PathBuf>, passwords: &[String], page: Option<u32>, control: &Control) -> winarchy_archive::Result<Self> {
        let stamp = stamp(&disk);
        let archive = match Archive::open_in(&file, passwords, true, page, control) {
            Ok(archive) => archive,
            Err(error) => {
                if let Some(copy) = &copy {
                    let _ = fs::remove_dir_all(copy);
                }
                return Err(error);
            }
        };
        let cost = archive.cost(None);
        let mut index = Self {
            stamp,
            format: archive.format,
            files: cost.files,
            bytes: cost.bytes,
            encrypted: false,
            left_out: 0,
            comment: archive.comment().trim().to_owned(),
            guessed_names: archive.guessed_names(),
            page,
            folders: HashMap::from([(PathBuf::new(), Vec::new())]),
            root,
            file,
            disk,
            copy,
        };
        let mut known: HashMap<PathBuf, usize> = HashMap::with_capacity(archive.entries().len());
        for entry in archive.entries() {
            index.encrypted |= entry.encrypted;
            if entry.skip.is_some() || entry.path.is_empty() {
                index.left_out += 1;
                continue;
            }
            let path = interior(entry);
            let shown = Entry {
                name: entry.path.last().cloned().unwrap_or_default(),
                path: index.root.join(&path),
                is_directory: entry.dir,
                hidden: entry.attributes & HIDDEN != 0,
                attributes: entry.attributes,
                created: None,
                size: if entry.size == UNKNOWN { 0 } else { entry.size },
                modified: entry.modified,
            };
            index.put(path, shown, &mut known);
        }
        Ok(index)
    }

    fn put(&mut self, path: PathBuf, entry: Entry, known: &mut HashMap<PathBuf, usize>) {
        let parent = path.parent().map(Path::to_path_buf).unwrap_or_default();
        // many archives name only the files, never the folders that hold them
        if !self.folders.contains_key(&parent) {
            let name = parent.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            let folder = Entry { name, path: self.root.join(&parent), is_directory: true, hidden: false, attributes: 0, created: None, size: 0, modified: None };
            self.put(parent.clone(), folder, known);
        }
        if entry.is_directory {
            self.folders.entry(path.clone()).or_default();
        }
        let siblings = self.folders.get_mut(&parent).expect("added above");
        match known.get(&path) {
            // the last one with a name is the one that comes out, but a folder that holds something stays a folder
            Some(&at) if entry.is_directory || !siblings[at].is_directory => siblings[at] = entry,
            Some(_) => {}
            None => {
                known.insert(path, siblings.len());
                siblings.push(entry);
            }
        }
    }

    pub fn covers(&self, path: &Path) -> bool {
        path.starts_with(&self.root)
    }

    /// The path inside the archive, empty at its top.
    pub fn interior<'a>(&self, path: &'a Path) -> &'a Path {
        path.strip_prefix(&self.root).unwrap_or(Path::new(""))
    }

    pub fn list(&self, path: &Path) -> Option<&Vec<Entry>> {
        self.folders.get(self.interior(path))
    }

    pub fn is_folder(&self, path: &Path) -> bool {
        self.covers(path) && self.list(path).is_some()
    }

    fn fresh(&self) -> bool {
        self.stamp.is_some() && stamp(&self.disk) == self.stamp
    }

    /// The file met on the way to `interior`, which has to be an archive for the way to go on.
    fn file_towards(&self, interior: &Path) -> Option<PathBuf> {
        let mut steps: Vec<&Path> = interior.ancestors().filter(|step| !step.as_os_str().is_empty()).collect();
        steps.reverse();
        let step = steps.into_iter().find(|step| !self.folders.contains_key(*step))?;
        let siblings = self.folders.get(step.parent()?)?;
        siblings.iter().any(|entry| !entry.is_directory && entry.path == self.root.join(step)).then(|| step.to_path_buf())
    }
}

/// The archive on disk that `path` goes through, and the rest of the way.
pub fn locate(path: &Path) -> Option<(PathBuf, PathBuf)> {
    for step in path.ancestors() {
        if let Ok(metadata) = step.metadata() {
            return metadata.is_file().then(|| (step.to_path_buf(), path.strip_prefix(step).map(Path::to_path_buf).unwrap_or_default()));
        }
    }
    None
}

/// Reads the archive `path` is in, going through the ones that are inside others.
pub fn open(path: &Path, passwords: &[String], page: Option<u32>, records: &Path, control: &Control) -> winarchy_archive::Result<Index> {
    let missing = || Error::Io(io::ErrorKind::NotFound.into());
    let (disk, mut rest) = locate(path).ok_or_else(missing)?;
    let mut index = Index::read(disk.clone(), disk.clone(), disk.clone(), None, passwords, page, control)?;
    while let Some(inner) = index.file_towards(&rest) {
        let folder = scratch()?;
        let copied = extract_one(&index, &inner, &folder, passwords, records, None, control);
        let file = match copied {
            Ok(file) => file,
            Err(error) => {
                let _ = fs::remove_dir_all(&folder);
                return Err(error);
            }
        };
        rest = rest.strip_prefix(&inner).map(Path::to_path_buf).unwrap_or_default();
        index = Index::read(index.root.join(&inner), file, disk.clone(), Some(folder), passwords, page, control)?;
    }
    if index.folders.contains_key(&rest) { Ok(index) } else { Err(missing()) }
}

fn extract_one(index: &Index, inner: &Path, to: &Path, passwords: &[String], records: &Path, limit: Option<u64>, control: &Control) -> winarchy_archive::Result<PathBuf> {
    let archive = Archive::open_in(&index.file, passwords, true, index.page, control)?;
    // of repeated names, the last is the one shown
    let at = archive.entries().iter().rposition(|entry| !entry.dir && entry.skip.is_none() && interior(entry) == inner).ok_or_else(|| Error::Io(io::ErrorKind::NotFound.into()))?;
    if limit.is_some_and(|limit| archive.cost_to_reach(at) > limit) {
        return Err(Error::Unsupported("too big".into()));
    }
    let request = Request {
        destination: to,
        layout: Layout::Into(Conflict::KeepBoth),
        selection: Some(&[at]),
        inside: inner.parent().unwrap_or(Path::new("")),
        passwords,
        salvage: None,
        trusted: false,
        records,
    };
    archive.extract(request, control)?.published.created.into_iter().next().ok_or_else(|| Error::Io(io::ErrorKind::NotFound.into()))
}

/// Unpacks one small file only to look at it.
pub fn peek(index: &Index, path: &Path, passwords: &[String], records: &Path, control: &Control) -> Option<PathBuf> {
    let folder = scratch().ok()?;
    let copied = extract_one(index, index.interior(path), &folder, passwords, records, Some(PEEK_LIMIT), control);
    if copied.is_err() {
        let _ = fs::remove_dir_all(&folder);
    }
    copied.ok()
}

#[derive(Clone)]
pub enum Listing {
    Folder(Vec<Entry>),
    Within(Arc<Index>, Vec<Entry>),
    /// It needs a password, or long enough to deserve progress and Cancel.
    Slow,
}

/// What there is at `path`, a folder or a place inside an archive.
pub fn list(path: &Path, known: &[Arc<Index>], passwords: impl FnOnce() -> Vec<String>, page: Option<u32>) -> Result<Listing, String> {
    let failed = |error: &dyn std::fmt::Display| format!("{}: {error}", path.display());
    let unread = |file: &Path, error| format!("{}: {}", file.file_name().unwrap_or(file.as_os_str()).to_string_lossy(), crate::archive_view::told(error));
    let deepest = known.iter().filter(|index| index.covers(path) && index.fresh()).max_by_key(|index| index.root.components().count());
    if let Some(index) = deepest {
        if let Some(entries) = index.list(path) {
            return Ok(Listing::Within(index.clone(), entries.clone()));
        }
        if index.file_towards(index.interior(path)).is_some() {
            return Ok(Listing::Slow);
        }
    }
    let error = match directory::read(&path.to_path_buf()) {
        Ok(entries) => return Ok(Listing::Folder(entries)),
        Err(error) => error,
    };
    let Some((file, rest)) = locate(path) else { return Err(failed(&error)) };
    let format = winarchy_archive::detect(&file, true).map_err(|error| unread(&file, error))?;
    if matches!(format, Format::Tar(codec) if codec != winarchy_archive::Codec::Plain) && stamp(&file).is_some_and(|parts| parts.iter().map(|(size, _)| size).sum::<u64>() > LISTED_AT_ONCE) {
        return Ok(Listing::Slow);
    }
    match Index::read(file.clone(), file.clone(), file.clone(), None, &passwords(), page, &Control::default()) {
        Ok(index) if index.folders.contains_key(&rest) => {
            let index = Arc::new(index);
            let entries = index.folders[&rest].clone();
            Ok(Listing::Within(index, entries))
        }
        Ok(index) if index.file_towards(&rest).is_some() => Ok(Listing::Slow),
        Ok(_) => Err(failed(&io::Error::from(io::ErrorKind::NotFound))),
        Err(Error::NeedPassword | Error::WrongPassword) => Ok(Listing::Slow),
        Err(error) => Err(unread(&file, error)),
    }
}

/// This process's own folder for copies, and the file kept open that says it is alive.
static OWN: OnceLock<Mutex<Option<(PathBuf, File)>>> = OnceLock::new();
const LOCK: &str = ".lock";
const MADE: &str = ".made";

fn copies() -> Option<PathBuf> {
    if cfg!(test) {
        return Some(std::env::temp_dir().join("winarchy-open-tests"));
    }
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("winarchy").join("open"))
}

/// A new empty folder for copies, which goes away with this window or, if it crashed, when Files opens again.
pub fn scratch() -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut own = OWN.get_or_init(Mutex::default).lock().unwrap();
    if own.is_none() {
        let id = format!("{}-{:x}", std::process::id(), std::time::UNIX_EPOCH.elapsed().map_or(0, |age| age.as_nanos()));
        let folder = copies().ok_or(io::ErrorKind::NotFound)?.join(id);
        fs::create_dir_all(&folder)?;
        let lock = File::options().write(true).create_new(true).share_mode(0).open(folder.join(LOCK))?;
        *own = Some((folder, lock));
    }
    let folder = own.as_ref().expect("set above").0.join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir(&folder)?;
    Ok(folder)
}

type Line = (PathBuf, u64, Option<std::time::SystemTime>);

fn files_in(folder: &Path) -> Vec<Line> {
    crate::jobs::snapshot(folder).into_iter().filter(|(path, _, _)| path.is_file() && path.file_name().is_none_or(|name| name != MADE)).collect()
}

fn made_line((path, size, modified): &Line) -> String {
    let nanos = modified.and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |age| age.as_nanos());
    format!("{size} {nanos} {}\n", path.display())
}

/// Writes down how each copy came out, so that one somebody changed later is never deleted.
pub fn note(folder: &Path) -> io::Result<()> {
    let mut made = File::create(folder.join(MADE))?;
    made.write_all(files_in(folder).iter().map(made_line).collect::<String>().as_bytes())
}

/// Deletes the copies nobody changed, and what a copy cut short left. True when nothing is left.
fn clean(folder: &Path, in_use: &[PathBuf]) -> bool {
    let mut empty = true;
    for item in fs::read_dir(folder).into_iter().flatten().flatten().map(|item| item.path()).filter(|item| item.is_dir()) {
        if in_use.iter().any(|path| path.starts_with(&item)) {
            empty = false;
            continue;
        }
        let made = fs::read_to_string(item.join(MADE)).unwrap_or_default();
        let known: std::collections::HashSet<&str> = made.lines().collect();
        let changed: Vec<Line> = files_in(&item).into_iter().filter(|line| !made.is_empty() && !known.contains(made_line(line).trim_end_matches('\n'))).collect();
        if changed.is_empty() {
            empty &= fs::remove_dir_all(&item).is_ok();
            continue;
        }
        empty = false;
        for (path, _, _) in files_in(&item).iter().filter(|line| !changed.contains(line)) {
            let _ = fs::remove_file(path);
        }
    }
    empty
}

/// Clears the copies of windows that are gone. `leaving` includes this one's own.
pub fn sweep(leaving: bool) {
    // a clipboard another program holds may name these copies: they wait for the next time
    let Ok(held) = crate::clipboard::get_files() else { return };
    let in_use = held.map(|(paths, _)| paths).unwrap_or_default();
    if leaving && let Some(own) = OWN.get() {
        *own.lock().unwrap() = None;
    }
    for folder in copies().and_then(|copies| fs::read_dir(copies).ok()).into_iter().flatten().flatten().map(|item| item.path()) {
        // held: that window is still open
        let Ok(lock) = File::options().write(true).share_mode(0).open(folder.join(LOCK)) else { continue };
        if clean(&folder, &in_use) {
            drop(lock);
            let _ = fs::remove_dir_all(&folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("winarchy-inside-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn pack(&self, name: &str, items: &[&str]) -> PathBuf {
            let made = std::process::Command::new("C:/Windows/System32/tar.exe").arg("-C").arg(&self.0).args(["-a", "-cf"]).arg(self.0.join(name)).args(items).status().unwrap();
            assert!(made.success());
            self.0.join(name)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn names(entries: &[Entry]) -> Vec<(&str, bool)> {
        let mut names: Vec<_> = entries.iter().map(|entry| (entry.name.as_str(), entry.is_directory)).collect();
        names.sort();
        names
    }

    fn within(path: &Path, known: &[Arc<Index>]) -> (Arc<Index>, Vec<Entry>) {
        match list(path, known, Vec::new, None) {
            Ok(Listing::Within(index, entries)) => (index, entries),
            Ok(_) => panic!("not listed as an archive"),
            Err(error) => panic!("{error}"),
        }
    }

    #[test]
    fn folders_that_the_archive_never_names_are_shown_and_missing_ones_are_errors() {
        let temp = Temp::new("implied");
        fs::create_dir_all(temp.0.join("one/two")).unwrap();
        fs::write(temp.0.join("one/two/a.txt"), "alpha").unwrap();
        let tar = temp.pack("a.tar", &["one/two/a.txt"]);
        let (index, top) = within(&tar, &[]);
        assert_eq!(names(&top), [("one", true)]);
        let (_, deep) = within(&tar.join("one").join("two"), std::slice::from_ref(&index));
        assert_eq!(names(&deep), [("a.txt", false)]);
        assert_eq!(deep[0].path, tar.join("one").join("two").join("a.txt"));
        assert!(index.is_folder(&tar.join("one")) && !index.is_folder(&deep[0].path));
        assert!(list(&tar.join("three"), &[index], Vec::new, None).is_err());
        assert!(matches!(list(&temp.0, &[], Vec::new, None), Ok(Listing::Folder(_))));
        fs::write(temp.0.join("not.zip"), "plain text").unwrap();
        assert!(list(&temp.0.join("not.zip"), &[], Vec::new, None).is_err());
    }

    #[test]
    fn an_archive_that_changed_on_disk_is_read_again() {
        let temp = Temp::new("fresh");
        fs::write(temp.0.join("a.txt"), "alpha").unwrap();
        fs::write(temp.0.join("b.txt"), "beta").unwrap();
        let tar = temp.pack("a.tar", &["a.txt"]);
        let (index, _) = within(&tar, &[]);
        std::thread::sleep(std::time::Duration::from_millis(20));
        temp.pack("a.tar", &["a.txt", "b.txt"]);
        assert_eq!(within(&tar, &[index]).1.len(), 2);
    }

    #[test]
    fn a_set_that_lost_a_part_is_read_again() {
        let temp = Temp::new("lost");
        fs::write(temp.0.join("a.txt"), "x".repeat(2000)).unwrap();
        let whole = fs::read(temp.pack("a.tar", &["a.txt"])).unwrap();
        let (first, second) = (temp.0.join("b.tar.001"), temp.0.join("b.tar.002"));
        fs::write(&first, &whole[..1024]).unwrap();
        fs::write(&second, &whole[1024..]).unwrap();
        let (index, _) = within(&first, &[]);
        assert!(index.fresh());
        fs::remove_file(second).unwrap();
        assert!(!index.fresh());
    }

    #[test]
    fn an_archive_inside_another_is_gone_into_and_its_copy_goes_with_it() {
        let temp = Temp::new("nested");
        fs::write(temp.0.join("a.txt"), "alpha").unwrap();
        temp.pack("inner.zip", &["a.txt"]);
        let outer = temp.pack("outer.zip", &["inner.zip"]);
        let place = outer.join("inner.zip");
        assert!(matches!(list(&place, &[], Vec::new, None), Ok(Listing::Slow)));
        let index = open(&place, &[], None, &temp.0.join("records"), &Control::default()).unwrap();
        assert_eq!((names(index.list(&place).unwrap()), &index.disk), (vec![("a.txt", false)], &outer));
        let seen = peek(&index, &place.join("a.txt"), &[], &temp.0.join("records"), &Control::default()).unwrap();
        assert_eq!(fs::read_to_string(&seen).unwrap(), "alpha");
        fs::remove_dir_all(seen.parent().unwrap()).unwrap();
        let copy = index.file.clone();
        assert!(copy.exists() && copy != outer);
        drop(index);
        assert!(!copy.exists());
    }

    #[test]
    fn cleaning_keeps_what_was_edited_and_what_the_clipboard_holds() {
        let temp = Temp::new("clean");
        for name in ["0", "1", "2"] {
            fs::create_dir(temp.0.join(name)).unwrap();
            fs::write(temp.0.join(name).join("a.txt"), "alpha").unwrap();
            fs::write(temp.0.join(name).join("b.txt"), "beta").unwrap();
            note(&temp.0.join(name)).unwrap();
        }
        fs::write(temp.0.join("1").join("a.txt"), "edited by someone").unwrap();
        let in_use = [temp.0.join("2").join("a.txt")];
        assert!(!clean(&temp.0, &in_use));
        assert!(!temp.0.join("0").exists());
        assert_eq!(fs::read_to_string(temp.0.join("1").join("a.txt")).unwrap(), "edited by someone");
        assert!(!temp.0.join("1").join("b.txt").exists());
        assert!(temp.0.join("2").join("b.txt").exists());
    }

    #[test]
    fn the_copies_of_an_open_window_are_not_swept() {
        let folder = scratch().unwrap();
        fs::write(folder.join("a.txt"), "alpha").unwrap();
        note(&folder).unwrap();
        sweep(false);
        assert!(folder.join("a.txt").exists());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn read_only_copies_can_be_cleaned() {
        let temp = Temp::new("readonly");
        fs::create_dir(temp.0.join("0")).unwrap();
        let file = temp.0.join("0").join("a.txt");
        fs::write(&file, "alpha").unwrap();
        let mut permissions = file.metadata().unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&file, permissions).unwrap();
        note(&temp.0.join("0")).unwrap();
        assert!(clean(&temp.0, &[]));
        assert!(!file.exists());
    }

    #[test]
    fn a_hundred_thousand_entries_are_listed_at_once() {
        let temp = Temp::new("many");
        let mut tar = Vec::with_capacity(100_001 * 512);
        for at in 0..100_000 {
            let mut header = [0u8; 512];
            let name = format!("folder{}/sub{}/file{at}.txt", at % 100, at % 7);
            header[..name.len()].copy_from_slice(name.as_bytes());
            header[100..108].copy_from_slice(b"0000644\0");
            header[124..136].copy_from_slice(b"00000000000\0");
            header[136..148].copy_from_slice(b"00000000000\0");
            header[148..156].copy_from_slice(b"        ");
            header[156] = b'0';
            header[257..265].copy_from_slice(b"ustar\x0000");
            let sum: u32 = header.iter().map(|&byte| u32::from(byte)).sum();
            header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
            tar.extend_from_slice(&header);
        }
        tar.extend_from_slice(&[0; 1024]);
        fs::write(temp.0.join("many.tar"), tar).unwrap();
        let started = std::time::Instant::now();
        let (index, top) = within(&temp.0.join("many.tar"), &[]);
        let first = started.elapsed();
        let (_, deep) = within(&temp.0.join("many.tar").join("folder1").join("sub1"), std::slice::from_ref(&index));
        println!("read {first:?}, then {:?}", started.elapsed() - first);
        assert_eq!((index.files, top.len(), deep.len()), (100_000, 100, 143));
        assert!(first < std::time::Duration::from_secs(5), "{first:?}");
    }
}
