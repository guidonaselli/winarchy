// Copies many small files with several threads. Originals are only read, and nothing gets its final name until all of it is copied.
use std::{
    cell::Cell,
    collections::HashSet,
    ffi::c_void,
    fs, io,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path, PathBuf, Prefix},
    sync::{
        Mutex,
        atomic::{AtomicI32, AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, HLOCAL, LocalFree},
        Security::{ACE_HEADER, ACL, Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT}, DACL_SECURITY_INFORMATION, GetAce, NO_PROPAGATE_INHERIT_ACE, PSECURITY_DESCRIPTOR},
        Storage::{
            CloudFilters::{CF_SYNC_ROOT_BASIC_INFO, CF_SYNC_ROOT_INFO_BASIC, CfGetSyncRootInfoByPath},
            FileSystem::*,
        },
    },
    core::{GUID, HSTRING, PCWSTR},
};

// Windows takes about 2 ms per file: below this nobody notices.
const MIN_FILES: usize = 200;
const THREADS: usize = 8;
const TICK: Duration = Duration::from_millis(50);
// An antivirus or the indexer can hold a new file for a moment.
const PUBLISH_PATIENCE: Duration = Duration::from_secs(3);
const DRIVE_FIXED: u32 = 3;
const PREFIX: &str = ".winarchy-copy-";
const UNUSUAL: u32 = FILE_ATTRIBUTE_REPARSE_POINT.0
    | FILE_ATTRIBUTE_ENCRYPTED.0
    | FILE_ATTRIBUTE_SPARSE_FILE.0
    | FILE_ATTRIBUTE_OFFLINE.0
    | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Copied,
    Canceled,
    // What is still to be copied, for Windows to do, and why.
    Windows(Vec<PathBuf>, String),
}

struct Plan {
    destination: PathBuf,
    // (original, path inside the staging folder); a folder comes before what it holds
    folders: Vec<(PathBuf, PathBuf)>,
    files: Vec<(PathBuf, PathBuf)>,
    bytes: u64,
}

enum Stop {
    Canceled,
    Windows(String),
}

impl<E: std::fmt::Display> From<E> for Stop {
    fn from(error: E) -> Self {
        Stop::Windows(error.to_string())
    }
}

// `tick` gets the bytes copied and the total, and answers whether to go on.
pub fn copy(paths: &[PathBuf], destination: &Path, records: &Path, tick: &mut dyn FnMut(u64, u64) -> bool) -> Outcome {
    let planned = plan(paths, destination, MIN_FILES, tick);
    let mut pending = paths.to_vec();
    match planned.and_then(|plan| run(&plan, records, &mut pending, tick)) {
        Ok(()) => Outcome::Copied,
        Err(Stop::Canceled) => Outcome::Canceled,
        Err(Stop::Windows(reason)) => Outcome::Windows(pending, reason),
    }
}

fn plan(paths: &[PathBuf], destination: &Path, min_files: usize, tick: &mut dyn FnMut(u64, u64) -> bool) -> Result<Plan, Stop> {
    let destination = destination.canonicalize()?;
    let mut volumes = HashSet::new();
    supported_folder(&destination)?;
    volumes.insert(destination.clone());
    // the staging folder needs one right and publishing the other: C:\ gives only the first
    fs::OpenOptions::new().access_mode((FILE_ADD_FILE | FILE_ADD_SUBDIRECTORY).0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0).open(&destination)?;
    if single_level_permissions(&destination)? {
        return Err("permissions that stop at one level".into());
    }
    let mut plan = Plan { destination, folders: Vec::new(), files: Vec::new(), bytes: 0 };
    let mut space = 0;
    let mut waiting = Vec::new();
    for path in paths {
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else { return Err("a whole drive".into()) };
        let parent = parent.canonicalize()?;
        if volumes.insert(parent.clone()) {
            supported_folder(&parent)?;
        }
        // Windows copies a saved page together with its folder
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("htm") || e.eq_ignore_ascii_case("html")) {
            return Err("a saved web page".into());
        }
        if plan.destination.join(name).symlink_metadata().is_ok() {
            return Err("the name is taken".into());
        }
        let source = parent.join(name);
        if plan.destination.starts_with(source.canonicalize()?) {
            return Err("a folder into itself".into());
        }
        waiting.push((source.symlink_metadata()?, source, PathBuf::from(name)));
    }
    while let Some((found, source, inside)) = waiting.pop() {
        if found.file_attributes() & UNUSUAL != 0 {
            return Err("links, encrypted, sparse or cloud files".into());
        }
        if !found.is_dir() {
            plan.bytes += found.len();
            space += found.len().next_multiple_of(4096);
            plan.files.push((source, inside));
            continue;
        }
        if !tick(0, 0) {
            return Err(Stop::Canceled);
        }
        for entry in fs::read_dir(&source)? {
            let entry = entry?;
            waiting.push((entry.metadata()?, entry.path(), inside.join(entry.file_name())));
        }
        plan.folders.push((source, inside));
    }
    if plan.files.len() < min_files {
        return Err("few files".into());
    }
    let mut free = 0;
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(plan.destination.as_path()), Some(&mut free), None, None)? };
    if free <= space {
        return Err("not enough space".into());
    }
    Ok(plan)
}

fn supported_folder(folder: &Path) -> Result<(), Stop> {
    let Some(Component::Prefix(prefix)) = folder.components().next() else { return Err("not a drive".into()) };
    let Prefix::VerbatimDisk(letter) = prefix.kind() else { return Err("not a drive".into()) };
    let root = HSTRING::from(format!("{}:\\", letter as char));
    let mut system = [0u16; 16];
    unsafe { GetVolumeInformationW(&root, None, None, None, None, Some(&mut system))? };
    if unsafe { GetDriveTypeW(&root) } != DRIVE_FIXED || !String::from_utf16_lossy(&system).starts_with("NTFS\0") {
        return Err("not a local NTFS drive".into());
    }
    let mut info = CF_SYNC_ROOT_BASIC_INFO::default();
    let size = size_of_val(&info) as u32;
    if unsafe { CfGetSyncRootInfoByPath(&HSTRING::from(folder), CF_SYNC_ROOT_INFO_BASIC, (&raw mut info).cast(), size, None) }.is_ok() {
        return Err("a folder synced with the cloud".into());
    }
    Ok(())
}

// Such permissions would reach the staging folder and not what is inside it.
fn single_level_permissions(folder: &Path) -> io::Result<bool> {
    let mut list: *mut ACL = std::ptr::null_mut();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe {
        GetNamedSecurityInfoW(&HSTRING::from(folder), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, None, None, Some(&mut list), None, &mut descriptor).ok()?;
        let count = if list.is_null() { 0 } else { u32::from((*list).AceCount) };
        let found = (0..count).any(|index| {
            let mut entry: *mut c_void = std::ptr::null_mut();
            GetAce(list, index, &mut entry).is_ok() && u32::from((*entry.cast::<ACE_HEADER>()).AceFlags) & NO_PROPAGATE_INHERIT_ACE.0 != 0
        });
        LocalFree(Some(HLOCAL(descriptor.0)));
        Ok(found)
    }
}

// A hidden folder for what is not finished yet, written down so a later start removes it if this process dies.
pub struct Staging {
    pub path: PathBuf,
    record: PathBuf,
    lock: Option<fs::File>,
}

impl Staging {
    pub fn new(folder: &Path, records: &Path) -> io::Result<Staging> {
        let id = format!("{:?}", GUID::new().map_err(io::Error::other)?);
        let path = folder.join(format!("{PREFIX}{id}"));
        fs::create_dir_all(records)?;
        let record = records.join(id);
        let mut lock = fs::File::create_new(&record)?;
        lock.lock()?;
        io::Write::write_all(&mut lock, serde_json::to_string(&path)?.as_bytes())?;
        lock.sync_all()?;
        let staging = Staging { path, record, lock: Some(lock) };
        fs::create_dir(&staging.path)?;
        // past 260 characters only the `\\?\` form works
        unsafe { SetFileAttributesW(&HSTRING::from(staging.path.canonicalize()?.as_path()), FILE_ATTRIBUTE_HIDDEN) }.map_err(io::Error::other)?;
        Ok(staging)
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        // what could not be removed now is removed when Files starts
        if remove(&self.path) {
            drop(self.lock.take());
            let _ = fs::remove_file(&self.record);
        }
    }
}

fn run(plan: &Plan, records: &Path, pending: &mut Vec<PathBuf>, tick: &mut dyn FnMut(u64, u64) -> bool) -> Result<(), Stop> {
    let staging = Staging::new(&plan.destination, records)?;
    fill(plan, &staging.path, tick)?;
    publish(plan, &staging.path, pending, tick)
}

fn fill(plan: &Plan, staging: &Path, tick: &mut dyn FnMut(u64, u64) -> bool) -> Result<(), Stop> {
    for (source, inside) in &plan.folders {
        unsafe { CreateDirectoryExW(&HSTRING::from(source.as_path()), &HSTRING::from(staging.join(inside).as_path()), None)? };
    }
    let next = AtomicUsize::new(0);
    let copied = AtomicU64::new(0);
    let stop = AtomicI32::new(0);
    let failure = Mutex::new(None);
    let mut canceled = false;
    std::thread::scope(|scope| {
        let (alive, finished) = mpsc::channel::<()>();
        for _ in 0..THREADS {
            let alive = alive.clone();
            let (next, copied, stop, failure) = (&next, &copied, &stop, &failure);
            scope.spawn(move || {
                let _alive = alive;
                while stop.load(Ordering::Relaxed) == 0 {
                    let Some((source, inside)) = plan.files.get(next.fetch_add(1, Ordering::Relaxed)) else { break };
                    if let Err(error) = copy_file(source, &staging.join(inside), copied, stop) {
                        stop.store(1, Ordering::Relaxed);
                        failure.lock().unwrap().get_or_insert(error);
                    }
                }
            });
        }
        drop(alive);
        while finished.recv_timeout(TICK) == Err(mpsc::RecvTimeoutError::Timeout) {
            if !canceled && !tick(copied.load(Ordering::Relaxed), plan.bytes) {
                canceled = true;
                stop.store(1, Ordering::Relaxed);
            }
        }
    });
    if canceled {
        return Err(Stop::Canceled);
    }
    if let Some(error) = failure.into_inner().unwrap() {
        return Err(error.into());
    }
    // the date of a folder changes with each thing put in it, so it goes last
    for (source, inside) in &plan.folders {
        let times = fs::FileTimes::new().set_modified(fs::metadata(source)?.modified()?);
        fs::OpenOptions::new().access_mode(FILE_WRITE_ATTRIBUTES.0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0).open(staging.join(inside))?.set_times(times)?;
    }
    Ok(())
}

struct Meter<'a> {
    copied: &'a AtomicU64,
    seen: Cell<u64>,
}

unsafe extern "system" fn on_progress(_: i64, done: i64, _: i64, _: i64, _: u32, _: LPPROGRESS_ROUTINE_CALLBACK_REASON, _: HANDLE, _: HANDLE, data: *const c_void) -> COPYPROGRESSROUTINE_PROGRESS {
    // SAFETY: `copy_file` keeps the meter alive for as long as the copy runs, on this same thread.
    let meter = unsafe { &*data.cast::<Meter>() };
    meter.copied.fetch_add(done as u64 - meter.seen.replace(done as u64), Ordering::Relaxed);
    PROGRESS_CONTINUE
}

fn copy_file(source: &Path, target: &Path, copied: &AtomicU64, stop: &AtomicI32) -> windows::core::Result<()> {
    let meter = Meter { copied, seen: Cell::new(0) };
    unsafe {
        CopyFileExW(&HSTRING::from(source), &HSTRING::from(target), Some(on_progress), Some((&raw const meter).cast()), Some(stop.as_ptr().cast()), COPY_FILE_FAIL_IF_EXISTS)
    }
}

fn publish(plan: &Plan, staging: &Path, pending: &mut Vec<PathBuf>, tick: &mut dyn FnMut(u64, u64) -> bool) -> Result<(), Stop> {
    let wide = |path: PathBuf| -> Vec<u16> { path.as_os_str().encode_wide().chain(Some(0)).collect() };
    let deadline = Instant::now() + PUBLISH_PATIENCE;
    if !tick(plan.bytes, plan.bytes) {
        return Err(Stop::Canceled);
    }
    while let Some(name) = pending.last().and_then(|path| path.file_name()) {
        let (from, to) = (wide(staging.join(name)), wide(plan.destination.join(name)));
        // without MOVEFILE_REPLACE_EXISTING a name that showed up meanwhile is never overwritten
        match unsafe { MoveFileExW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()), MOVE_FILE_FLAGS(0)) } {
            Ok(()) => {
                pending.pop();
            }
            Err(error) if Instant::now() > deadline || plan.destination.join(name).symlink_metadata().is_ok() => return Err(error.into()),
            Err(_) => {
                std::thread::sleep(TICK);
                if !tick(plan.bytes, plan.bytes) {
                    return Err(Stop::Canceled);
                }
            }
        }
    }
    Ok(())
}

// False while something may be left: an unplugged drive can come back.
fn remove(staging: &Path) -> bool {
    fs::remove_dir_all(staging).is_ok() || (!staging.exists() && staging.parent().is_some_and(Path::is_dir))
}

pub fn records() -> Option<PathBuf> {
    Some(crate::settings::location()?.with_file_name("copies"))
}

const NEWBORN: std::time::Duration = std::time::Duration::from_secs(60);

// Removes what a copy left behind when its process was killed. Only what this app wrote down, never what it finds by name.
pub fn clean_up(records: &Path) {
    let Ok(entries) = fs::read_dir(records) else { return };
    for record in entries.flatten().map(|entry| entry.path()) {
        let Ok(file) = fs::OpenOptions::new().read(true).write(true).open(&record) else { continue };
        // locked: that copy is still running in another window
        if file.try_lock().is_err() {
            continue;
        }
        let staging = io::read_to_string(&file).ok().and_then(|text| serde_json::from_str::<PathBuf>(&text).ok());
        // recién creado por otra ventana, que todavía no lo bloqueó ni lo escribió
        if file.metadata().is_ok_and(|m| m.len() == 0 && m.modified().is_ok_and(|at| at.elapsed().is_ok_and(|age| age < NEWBORN))) {
            continue;
        }
        let ours = staging.filter(|path| path.file_name().zip(record.file_name()).is_some_and(|(name, id)| name.to_str() == Some(&format!("{PREFIX}{}", id.display()))));
        let done = ours.is_none_or(|path| remove(&path));
        drop(file);
        if done {
            let _ = fs::remove_file(&record);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeMap, os::windows::process::CommandExt, process::Command, sync::atomic::AtomicBool};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("winarchy-copy-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(long(&folder));
            for part in ["from", "to"] {
                fs::create_dir_all(folder.join(part)).unwrap();
            }
            Scratch(folder.canonicalize().unwrap())
        }
        fn at(&self, inside: &str) -> PathBuf {
            self.0.join(inside)
        }
        fn copy(&self, names: &[&str], tick: &mut dyn FnMut(u64, u64) -> bool) -> Outcome {
            copy(&names.iter().map(|name| self.at("from").join(name)).collect::<Vec<_>>(), &self.at("to"), &self.at("records"), tick)
        }
        fn records(&self) -> usize {
            fs::read_dir(self.at("records")).map_or(0, |entries| entries.count())
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn long(path: &Path) -> PathBuf {
        path.canonicalize().unwrap_or_else(|_| path.to_owned())
    }

    fn many(folder: &Path, count: usize) {
        for index in 0..count {
            let inside = folder.join(format!("d{}", index % 10));
            if index < 10 {
                fs::create_dir_all(&inside).unwrap();
            }
            fs::write(inside.join(format!("{index}.txt")), format!("{index}").repeat(index % 700)).unwrap();
        }
    }

    // Path inside -> attributes, date, content.
    type Tree = BTreeMap<PathBuf, (u32, u64, Vec<u8>)>;

    fn tree(root: &Path) -> Tree {
        let mut found = BTreeMap::new();
        let mut waiting = vec![root.to_owned()];
        while let Some(folder) = waiting.pop() {
            for entry in fs::read_dir(&folder).unwrap().flatten() {
                // what the listing says about dates can be stale
                let data = fs::symlink_metadata(entry.path()).unwrap();
                let content = if data.is_dir() { waiting.push(entry.path()); Vec::new() } else { fs::read(entry.path()).unwrap() };
                found.insert(entry.path().strip_prefix(root).unwrap().to_owned(), (data.file_attributes(), data.last_write_time(), content));
            }
        }
        found
    }

    #[track_caller]
    fn same(ours: &Tree, original: &Tree) {
        let brief = |tree: &Tree, path: &PathBuf| tree.get(path).map(|(attributes, date, content)| (*attributes, *date, content.len()));
        let differ: Vec<_> = ours.keys().chain(original.keys()).filter(|path| ours.get(*path) != original.get(*path)).map(|path| (path, brief(ours, path), brief(original, path))).take(5).collect();
        assert!(differ.is_empty(), "{differ:?}");
    }

    fn permissions(path: &Path) -> String {
        let script = format!("(Get-Acl -LiteralPath '{}').Sddl", path.display().to_string().trim_start_matches(r"\\?\"));
        String::from_utf8(Command::new("powershell.exe").args(["-NoProfile", "-Command", &script]).creation_flags(0x0800_0000).output().unwrap().stdout).unwrap()
    }

    fn reason(outcome: Outcome) -> String {
        match outcome {
            Outcome::Windows(_, reason) => reason,
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn the_result_is_the_same_as_windows() {
        let scratch = Scratch::new("same");
        let from = scratch.at("from");
        let source = from.join("Año 🚀");
        many(&source, 600);
        fs::create_dir(source.join("empty")).unwrap();
        fs::write(source.join("zero"), "").unwrap();
        fs::write(source.join("big"), vec![7; 9_000_000]).unwrap();
        let deep = (0..8).fold(source.clone(), |path, _| path.join("p".repeat(40)));
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("deep.txt"), "deep").unwrap();
        fs::write(source.join("d1").join("note.txt"), "x").unwrap();
        fs::write(PathBuf::from(format!("{}:Zone.Identifier", source.join("d1").join("note.txt").display())), "[ZoneTransfer]").unwrap();
        for (name, bits) in [("zero", FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_READONLY), ("d2", FILE_ATTRIBUTE_HIDDEN), ("d3", FILE_ATTRIBUTE_READONLY)] {
            unsafe { SetFileAttributesW(&HSTRING::from(source.join(name).as_path()), bits).unwrap() };
        }
        let old = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        for (name, access) in [("big", GENERIC_WRITE), ("d1", FILE_WRITE_ATTRIBUTES.0), ("d4", FILE_WRITE_ATTRIBUTES.0)] {
            fs::OpenOptions::new().access_mode(access).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0).open(source.join(name)).unwrap().set_times(fs::FileTimes::new().set_modified(old)).unwrap();
        }
        fs::create_dir(scratch.at("windows")).unwrap();
        let plain = |path: PathBuf| PathBuf::from(path.to_str().unwrap().trim_start_matches(r"\\?\"));
        assert_eq!(crate::shell::transfer_with(&[plain(source.clone())], &plain(scratch.at("windows")), false, false), Ok(true));

        assert_eq!(scratch.copy(&["Año 🚀"], &mut |_, _| true), Outcome::Copied);

        let (ours, windows) = (tree(&scratch.at("to")), tree(&scratch.at("windows")));
        assert_eq!(ours.keys().collect::<Vec<_>>(), windows.keys().collect::<Vec<_>>());
        for (path, (attributes, date, content)) in &windows {
            assert!((ours[path].0, &ours[path].2) == (*attributes, content), "{}", path.display());
            assert!(content.is_empty() || ours[path].1 == *date, "{}", path.display());
        }
        // Windows keeps the date of a folder too, except when it holds other folders
        same(&ours, &tree(&from));
        let stream = PathBuf::from(format!("{}:Zone.Identifier", scratch.at("to").join("Año 🚀").join("d1").join("note.txt").display()));
        assert_eq!(fs::read_to_string(stream).unwrap(), "[ZoneTransfer]");
        for inside in ["Año 🚀", "Año 🚀\\d1\\note.txt"] {
            assert_eq!(permissions(&scratch.at("to").join(inside)), permissions(&scratch.at("windows").join(inside)), "{inside}");
        }
        assert_eq!(scratch.records(), 0);
    }

    const GENERIC_WRITE: u32 = 0x4000_0000;

    #[test]
    fn loose_files_and_names_windows_does_not_like() {
        let scratch = Scratch::new("loose");
        let names: Vec<String> = (0..600).map(|index| format!("{index}.txt")).collect();
        for name in &names {
            fs::write(scratch.at("from").join(name), name).unwrap();
        }
        fs::create_dir(scratch.at("from").join("odd")).unwrap();
        fs::write(scratch.at("from").join("odd").join("dot."), "dot").unwrap();
        fs::write(scratch.at("from").join("odd").join("n".repeat(255)), "long").unwrap();
        let mut all: Vec<&str> = names.iter().map(String::as_str).collect();
        all.push("odd");
        assert_eq!(scratch.copy(&all, &mut |_, _| true), Outcome::Copied);
        same(&tree(&scratch.at("to")), &tree(&scratch.at("from")));
    }

    #[test]
    fn what_is_left_to_windows() {
        let scratch = Scratch::new("reasons");
        let (from, to) = (scratch.at("from"), scratch.at("to"));
        many(&from.join("tree"), 600);
        let mut on = |_: u64, _: u64| true;
        let mut ask = |names: &[&str]| reason(scratch.copy(names, &mut on));

        many(&from.join("small"), 199);
        assert_eq!(ask(&["small"]), "few files");
        fs::write(from.join("page.HTML"), "").unwrap();
        assert_eq!(ask(&["tree", "page.HTML"]), "a saved web page");
        fs::write(to.join("TREE"), "mine").unwrap();
        assert_eq!(ask(&["tree"]), "the name is taken");
        assert_eq!(fs::read(to.join("TREE")).unwrap(), b"mine");
        fs::remove_file(to.join("TREE")).unwrap();

        let link = |kind: &str, link: &Path, target: &Path| {
            let plain = |path: &Path| path.display().to_string().trim_start_matches(r"\\?\").to_owned();
            assert!(Command::new("cmd").args(["/c", "mklink", kind, &plain(link), &plain(target)]).output().unwrap().status.success());
        };
        link("/J", &from.join("tree").join("d5").join("loop"), &from.join("tree"));
        assert_eq!(ask(&["tree"]), "links, encrypted, sparse or cloud files");
        fs::remove_dir(from.join("tree").join("d5").join("loop")).unwrap();
        // through a junction, the folder that really holds the copy is inside the original
        link("/J", &scratch.at("side"), &from.join("tree").join("d5"));
        assert_eq!(reason(copy(&[from.join("tree")], &scratch.at("side"), &scratch.at("records"), &mut |_, _| true)), "a folder into itself");
        fs::remove_dir(scratch.at("side")).unwrap();

        let sparse = from.join("tree").join("sparse");
        fs::write(&sparse, "x").unwrap();
        assert!(Command::new("fsutil").args(["sparse", "setflag"]).arg(sparse.to_str().unwrap().trim_start_matches(r"\\?\")).output().unwrap().status.success());
        assert_eq!(reason(scratch.copy(&["tree"], &mut |_, _| true)), "links, encrypted, sparse or cloud files");
        fs::remove_file(&sparse).unwrap();

        assert_eq!(reason(copy(&[PathBuf::from(r"C:\")], &to, &scratch.at("records"), &mut |_, _| true)), "a whole drive");
        assert_eq!(reason(copy(&[from.join("tree")], Path::new(r"\\localhost\C$\Windows\Temp"), &scratch.at("records"), &mut |_, _| true)), "not a drive");

        let grant = |what: &str| {
            let plain = to.display().to_string();
            assert!(Command::new("icacls").arg(plain.trim_start_matches(r"\\?\")).args(what.split(' ')).output().unwrap().status.success());
        };
        grant("/grant *S-1-1-0:(OI)(CI)(NP)R");
        assert_eq!(reason(scratch.copy(&["tree"], &mut |_, _| true)), "permissions that stop at one level");
        grant("/remove *S-1-1-0");
        grant("/deny *S-1-1-0:(WD)");
        assert!(reason(scratch.copy(&["tree"], &mut |_, _| true)).contains("denied") || reason(scratch.copy(&["tree"], &mut |_, _| true)).contains("denegado"));
        grant("/remove:d *S-1-1-0");

        assert_eq!((fs::read_dir(&to).unwrap().count(), scratch.records()), (0, 0));
        assert_eq!(scratch.copy(&["tree"], &mut |_, _| true), Outcome::Copied);
    }

    #[test]
    fn two_names_that_clash_publish_nothing() {
        let scratch = Scratch::new("clash");
        many(&scratch.at("from").join("tree"), 600);
        for folder in ["one", "two"] {
            fs::create_dir(scratch.at(folder)).unwrap();
        }
        fs::write(scratch.at("one").join("x.txt"), "1").unwrap();
        fs::write(scratch.at("two").join("X.txt"), "2").unwrap();
        let paths = [scratch.at("one").join("x.txt"), scratch.at("two").join("X.txt"), scratch.at("from").join("tree")];
        let Outcome::Windows(rest, _) = copy(&paths, &scratch.at("to"), &scratch.at("records"), &mut |_, _| true) else { panic!("copied") };
        assert_eq!(rest, paths);
        assert_eq!((fs::read_dir(scratch.at("to")).unwrap().count(), scratch.records()), (0, 0));
    }

    #[test]
    fn a_name_that_shows_up_meanwhile_is_not_overwritten() {
        let scratch = Scratch::new("meanwhile");
        many(&scratch.at("from").join("a"), 300);
        many(&scratch.at("from").join("b"), 300);
        let mine = scratch.at("to").join("a");
        let outcome = scratch.copy(&["a", "b"], &mut |done, total| {
            if total > 0 && done == total {
                fs::write(&mine, "mine").unwrap();
            }
            true
        });
        let Outcome::Windows(rest, _) = outcome else { panic!("{outcome:?}") };
        assert_eq!(rest, [scratch.at("from").join("a")]);
        assert_eq!(fs::read(&mine).unwrap(), b"mine");
        same(&tree(&scratch.at("to").join("b")), &tree(&scratch.at("from").join("b")));
        assert_eq!(fs::read_dir(scratch.at("to")).unwrap().count(), 2);
    }

    // An antivirus: a copied file stays open, without letting anyone rename its folder.
    fn with_a_file_held(name: &str, hold: Duration) -> (Scratch, Outcome) {
        let scratch = Scratch::new(name);
        many(&scratch.at("from").join("tree"), 600);
        let to = scratch.at("to");
        let mut held = None;
        let outcome = scratch.copy(&["tree"], &mut |done, total| {
            if total > 0 && done == total && held.is_none() {
                let staging = fs::read_dir(&to).unwrap().flatten().next().unwrap().path();
                let file = fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0).open(staging.join("tree").join("d1").join("1.txt")).unwrap();
                held = Some((file, Instant::now()));
            }
            if held.as_ref().is_some_and(|(_, since)| since.elapsed() > hold) {
                held = None;
                return !hold.is_zero();
            }
            true
        });
        drop(held);
        (scratch, outcome)
    }

    #[test]
    fn a_file_held_for_a_moment_only_delays_the_end() {
        let (scratch, outcome) = with_a_file_held("held", Duration::from_millis(700));
        assert_eq!(outcome, Outcome::Copied);
        same(&tree(&scratch.at("to")), &tree(&scratch.at("from")));
        assert_eq!(scratch.records(), 0);
    }

    #[test]
    fn a_file_held_forever_goes_to_windows_and_is_cleaned_later() {
        let (scratch, outcome) = with_a_file_held("stuck", Duration::from_secs(60));
        let Outcome::Windows(rest, _) = outcome else { panic!("{outcome:?}") };
        assert_eq!(rest, [scratch.at("from").join("tree")]);
        clean_up(&scratch.at("records"));
        assert_eq!((fs::read_dir(scratch.at("to")).unwrap().count(), scratch.records()), (0, 0));
    }

    #[test]
    fn an_original_in_use_goes_to_windows() {
        let scratch = Scratch::new("busy");
        many(&scratch.at("from").join("tree"), 600);
        let _busy = fs::OpenOptions::new().read(true).share_mode(0).open(scratch.at("from").join("tree").join("d3").join("3.txt")).unwrap();
        assert!(matches!(scratch.copy(&["tree"], &mut |_, _| true), Outcome::Windows(..)));
        assert_eq!((fs::read_dir(scratch.at("to")).unwrap().count(), scratch.records()), (0, 0));
    }

    #[test]
    fn canceling_leaves_nothing() {
        let scratch = Scratch::new("cancel");
        many(&scratch.at("from").join("tree"), 1500);
        fs::write(scratch.at("from").join("tree").join("big"), vec![1; 200_000_000]).unwrap();
        for stage in 0..3 {
            let outcome = scratch.copy(&["tree"], &mut |done, total| match stage {
                0 => total > 0,
                1 => total == 0,
                _ => total == 0 || done < total,
            });
            assert_eq!(outcome, Outcome::Canceled, "{stage}");
            assert_eq!((fs::read_dir(scratch.at("to")).unwrap().count(), scratch.records()), (0, 0), "{stage}");
        }
    }

    #[test]
    fn two_copies_at_once_and_a_clean_up_in_between() {
        let scratch = Scratch::new("both");
        many(&scratch.at("from").join("a"), 800);
        many(&scratch.at("from").join("b"), 800);
        let (records, cleaned) = (scratch.at("records"), AtomicBool::new(false));
        std::thread::scope(|scope| {
            let one = scope.spawn(|| scratch.copy(&["a"], &mut |done, total| {
                if total > 0 && done == total {
                    clean_up(&records);
                    cleaned.store(true, Ordering::Relaxed);
                }
                true
            }));
            let two = scope.spawn(|| scratch.copy(&["b"], &mut |_, _| true));
            assert_eq!((one.join().unwrap(), two.join().unwrap()), (Outcome::Copied, Outcome::Copied));
        });
        assert!(cleaned.into_inner());
        same(&tree(&scratch.at("to")), &tree(&scratch.at("from")));
        assert_eq!(scratch.records(), 0);
    }

    #[test]
    fn clean_up_only_touches_what_was_written_down() {
        let scratch = Scratch::new("ours");
        let records = scratch.at("records");
        fs::create_dir(&records).unwrap();
        let foreign = scratch.at("to").join(format!("{PREFIX}not-written-down"));
        fs::create_dir(&foreign).unwrap();
        fs::write(records.join("lie"), serde_json::to_string(&scratch.at("from")).unwrap()).unwrap();
        fs::write(records.join("broken"), "{").unwrap();
        fs::write(records.join("newborn"), "").unwrap();
        fs::write(records.join("empty"), "").unwrap();
        fs::File::options().write(true).open(records.join("empty")).unwrap().set_modified(std::time::SystemTime::now() - NEWBORN * 2).unwrap();
        let away = Path::new(r"Q:\nowhere").join(format!("{PREFIX}away"));
        fs::write(records.join("away"), serde_json::to_string(&away).unwrap()).unwrap();
        clean_up(&records);
        assert!(foreign.is_dir() && scratch.at("from").is_dir());
        assert_eq!(fs::read_dir(&records).unwrap().flatten().map(|entry| entry.file_name()).collect::<Vec<_>>(), ["away", "newborn"]);
    }

    #[test]
    #[ignore = "a copy in a process of its own, for a_killed_process_never_leaves_half_a_file and tests/sandbox/Probe-Copy.ps1"]
    fn victim() {
        let base = PathBuf::from(std::env::var_os("WINARCHY_COPY_VICTIM").unwrap());
        let to = std::env::var_os("WINARCHY_COPY_TO").map_or_else(|| base.join("to"), PathBuf::from);
        println!("go");
        let start = std::time::Instant::now();
        let outcome = copy(&["a", "b", "c"].map(|name| base.join("from").join(name)), &to, &base.join("records"), &mut |_, _| true);
        println!("{outcome:?} in {} ms", start.elapsed().as_millis());
    }

    #[test]
    #[ignore = "for tests/sandbox/Probe-Copy.ps1"]
    fn clean() {
        clean_up(&PathBuf::from(std::env::var_os("WINARCHY_COPY_VICTIM").unwrap()).join("records"));
    }

    #[test]
    fn a_killed_process_never_leaves_half_a_file() {
        let scratch = Scratch::new("killed");
        for name in ["a", "b", "c"] {
            many(&scratch.at("from").join(name), 300);
        }
        let originals = tree(&scratch.at("from"));
        let (mut interrupted, mut published) = (0, 0);
        for round in 0..50u64 {
            let mut victim = Command::new(std::env::current_exe().unwrap())
                .args(["--ignored", "--exact", "copy::tests::victim", "--nocapture"])
                .env("WINARCHY_COPY_VICTIM", &scratch.0)
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            let mut lines = io::BufRead::lines(io::BufReader::new(victim.stdout.take().unwrap()));
            assert!(lines.any(|line| line.unwrap().ends_with("go")));
            std::thread::sleep(Duration::from_millis(round * 6));
            let _ = victim.kill();
            victim.wait().unwrap();

            interrupted += usize::from(scratch.records() > 0);
            // killed before writing its record: that empty file only goes once it is old
            for record in fs::read_dir(scratch.at("records")).into_iter().flatten().flatten() {
                fs::File::options().write(true).open(record.path()).unwrap().set_modified(std::time::SystemTime::now() - NEWBORN * 2).unwrap();
            }
            clean_up(&scratch.at("records"));
            assert_eq!(scratch.records(), 0, "round {round}");
            for (path, data) in tree(&scratch.at("to")) {
                assert!(originals.get(&path) == Some(&data), "round {round}: {}", path.display());
            }
            for name in ["a", "b", "c"] {
                let copied = scratch.at("to").join(name);
                if copied.exists() {
                    published += 1;
                    assert!(tree(&copied) == tree(&scratch.at("from").join(name)), "round {round}: {name}");
                    fs::remove_dir_all(copied).unwrap();
                }
            }
            assert_eq!(fs::read_dir(scratch.at("to")).unwrap().count(), 0, "round {round}");
        }
        assert!(tree(&scratch.at("from")) == originals);
        println!("{interrupted} of 50 were cut in the middle, {published} of 150 folders were complete");
        assert!(interrupted >= 10);
    }

    #[test]
    #[ignore = "minutes long: speed against Windows, WINARCHY_COPY_FILES files of 4 KB"]
    fn speed() {
        let count = std::env::var("WINARCHY_COPY_FILES").ok().and_then(|text| text.parse().ok()).unwrap_or(5000);
        let scratch = Scratch::new("speed");
        let source = scratch.at("from").join("tree");
        for index in 0..count {
            let folder = source.join(format!("d{}", index % 50));
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join(format!("{index}.bin")), [index as u8; 4096]).unwrap();
        }
        let plain = |path: PathBuf| PathBuf::from(path.to_str().unwrap().trim_start_matches(r"\\?\"));
        for round in 0..5 {
            let started = Instant::now();
            assert_eq!(scratch.copy(&["tree"], &mut |_, _| true), Outcome::Copied);
            let ours = started.elapsed();
            fs::remove_dir_all(scratch.at("to").join("tree")).unwrap();
            let started = Instant::now();
            assert_eq!(crate::shell::transfer_with(&[plain(source.clone())], &plain(scratch.at("to")), false, false), Ok(true));
            println!("{round}: ours {ours:?}, Windows {:?}", started.elapsed());
            fs::remove_dir_all(scratch.at("to").join("tree")).unwrap();
        }
    }
}
