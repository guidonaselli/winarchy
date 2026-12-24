//! Archive work off the interface thread: one job at a time on the whole PC, with progress, pause and cancel.

use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, Ordering}},
    time::{Duration, SystemTime},
};
use crate::i18n::tr;
use winarchy_archive::{
    Archive, Conflict, Control, Error, Layout, Request, Skip,
    create::{self, Items, Kind, Level, Options},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Folder {
    /// A single top item comes out as it is, anything else in a folder named after the archive.
    Smart,
    Own,
    /// Straight into the destination.
    Loose,
}

#[derive(Clone, PartialEq)]
pub struct Extract {
    pub archives: Vec<PathBuf>,
    /// `None` is beside each archive.
    pub to: Option<PathBuf>,
    pub folder: Folder,
    /// What to do with names already taken when `Loose`; `None` asks first.
    pub conflict: Option<Conflict>,
    /// One by one, over `conflict`.
    pub choices: HashMap<PathBuf, Conflict>,
    pub recycle_after: bool,
    pub open_after: bool,
    /// Both hold for the first archive only.
    pub salvage: bool,
    pub trusted: bool,
}

impl Extract {
    pub fn here(archives: Vec<PathBuf>, folder: Folder) -> Self {
        Self { archives, to: None, folder, conflict: None, choices: HashMap::new(), recycle_after: false, open_after: false, salvage: false, trusted: false }
    }
}

#[derive(Clone, PartialEq)]
pub struct Compress {
    pub sources: Vec<PathBuf>,
    pub folder: PathBuf,
    /// Without the extension.
    pub name: String,
    pub kind: Kind,
    pub level: Level,
    pub password: Option<String>,
    pub hide_names: bool,
    pub each: bool,
    pub recycle_originals: bool,
}

#[derive(Clone, PartialEq)]
pub enum Work {
    Extract(Extract),
    Compress(Compress),
    Test(Vec<PathBuf>),
}

impl Work {
    /// What the strip calls it, and what makes two requests the same one.
    pub fn sources(&self) -> &[PathBuf] {
        match self {
            Work::Extract(extract) => &extract.archives,
            Work::Compress(compress) => &compress.sources,
            Work::Test(archives) => archives,
        }
    }
}

/// Something only the person can decide. The work that is left waits with it.
#[derive(Debug, PartialEq)]
pub enum Question {
    Password { archive: PathBuf, wrong: bool },
    Suspicious { archive: PathBuf, files: u64, bytes: u64 },
    Damaged { archive: PathBuf, why: String },
    Conflicts { archive: PathBuf, taken: Vec<Taken> },
}

#[derive(Debug)]
pub enum End {
    Done,
    Ask(Question),
    Failed(Trouble),
    Canceled,
}

#[derive(Debug)]
pub enum Trouble {
    DiskFull,
    Damaged(String),
    Unsupported(String),
    Other(String),
}

/// A name already taken, with what the archive would put there.
#[derive(Debug, Clone, PartialEq)]
pub struct Taken {
    pub path: PathBuf,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

/// A file or a folder as it was left, so that Undo only takes back what nobody touched since.
pub type Snapshot = Vec<(PathBuf, u64, Option<SystemTime>)>;

pub fn snapshot(path: &Path) -> Snapshot {
    let mut seen = Vec::new();
    let mut pending = vec![path.to_path_buf()];
    while let Some(path) = pending.pop() {
        let Ok(metadata) = path.symlink_metadata() else { continue };
        if metadata.is_dir() {
            pending.extend(fs::read_dir(&path).into_iter().flatten().flatten().map(|entry| entry.path()));
            // a folder's own date moves when anything inside does
            seen.push((path, 0, None));
        } else {
            seen.push((path, metadata.len(), metadata.modified().ok()));
        }
    }
    seen.sort();
    seen
}

#[derive(Debug, Default)]
pub struct Report {
    /// What exists now and did not before.
    pub made: Vec<(PathBuf, Snapshot)>,
    /// The folder `Open` goes to.
    pub folder: Option<PathBuf>,
    pub replaced: usize,
    pub skipped: usize,
    /// Left out, unreadable or damaged, one line each.
    pub problems: Vec<String>,
    pub recycled: usize,
    /// Archives read and found whole.
    pub sound: usize,
}

impl Report {
    /// Nothing that was there before is gone, so removing what was made is a full undo.
    pub fn undoable(&self) -> bool {
        !self.made.is_empty() && self.replaced == 0 && self.recycled == 0
    }
}

#[derive(Default)]
pub struct Shared {
    pub control: Control,
    /// Bytes of the current item, zero when unknown, and the count of bytes done before it.
    pub total: AtomicU64,
    pub base: AtomicU64,
    pub item: Mutex<String>,
    pub waiting: AtomicBool,
    pub start_now: AtomicBool,
    pub end: Mutex<Option<(Work, Report, End)>>,
}

impl Shared {
    fn begin(&self, path: &Path, total: u64) {
        *self.item.lock().unwrap() = path.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        self.base.store(self.control.done(), Ordering::Relaxed);
        self.total.store(total, Ordering::Relaxed);
    }
}

pub struct Environment {
    pub records: PathBuf,
    pub passwords: Vec<String>,
    /// Sends to the Recycle Bin; false when the person or Windows said no.
    pub recycle: fn(&[PathBuf]) -> bool,
    /// The name of the folder for what could be saved from a damaged archive.
    pub incomplete: &'static str,
}

static QUEUE: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());
static LIVE: Mutex<Vec<Arc<Shared>>> = Mutex::new(Vec::new());

/// For a session that is ending: stops everything and gives it a moment to clear up after itself.
pub fn cancel_all(wait: Duration) {
    let until = std::time::Instant::now() + wait;
    for shared in LIVE.lock().unwrap().iter() {
        shared.control.cancel();
    }
    while !LIVE.lock().unwrap().is_empty() && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn start(id: u64, work: Work, environment: Environment) -> Arc<Shared> {
    let shared = Arc::new(Shared::default());
    shared.waiting.store(true, Ordering::Relaxed);
    QUEUE.lock().unwrap().insert(id);
    LIVE.lock().unwrap().push(shared.clone());
    let thread = shared.clone();
    std::thread::spawn(move || {
        let turn = Turn::wait(id, &thread);
        QUEUE.lock().unwrap().remove(&id);
        thread.waiting.store(false, Ordering::Relaxed);
        let (mut work, mut report) = (work, Report::default());
        let end = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&mut work, &mut report, &thread, &environment))) {
            Ok(Ok(())) => End::Done,
            Ok(Err(end)) => end,
            Err(_) => End::Failed(Trouble::Other("internal error".into())),
        };
        drop(turn);
        LIVE.lock().unwrap().retain(|other| !Arc::ptr_eq(other, &thread));
        *thread.end.lock().unwrap() = Some((work, report, end));
    });
    shared
}

/// The single turn shared with other Files windows, and the PC kept awake while it lasts.
struct Turn(windows::Win32::Foundation::HANDLE, bool);

impl Turn {
    fn wait(id: u64, shared: &Shared) -> Self {
        use windows::Win32::{Foundation::WAIT_TIMEOUT, System::Power, System::Threading};
        // SAFETY: a named mutex owned and released by this same thread.
        let mutex = unsafe { Threading::CreateMutexW(None, false, windows::core::w!("Local\\WinarchyFiles.Archive")) }.unwrap_or_default();
        let mut owned = false;
        while !shared.control.canceled() && !shared.start_now.load(Ordering::Relaxed) && !mutex.is_invalid() {
            let mine = QUEUE.lock().unwrap().first() == Some(&id);
            if mine && unsafe { Threading::WaitForSingleObject(mutex, 0) } != WAIT_TIMEOUT {
                owned = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        unsafe { Power::SetThreadExecutionState(Power::ES_CONTINUOUS | Power::ES_SYSTEM_REQUIRED) };
        Turn(mutex, owned)
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        use windows::Win32::{Foundation::CloseHandle, System::Power, System::Threading::ReleaseMutex};
        // SAFETY: the handle is ours and released only if this thread took it.
        unsafe {
            Power::SetThreadExecutionState(Power::ES_CONTINUOUS);
            if self.1 {
                let _ = ReleaseMutex(self.0);
            }
            let _ = CloseHandle(self.0);
        }
    }
}

fn ended(error: Error) -> End {
    match error {
        Error::Canceled => End::Canceled,
        Error::DiskFull => End::Failed(Trouble::DiskFull),
        Error::Damaged(what) => End::Failed(Trouble::Damaged(what)),
        Error::Unsupported(what) => End::Failed(Trouble::Unsupported(what)),
        other => End::Failed(Trouble::Other(other.to_string())),
    }
}

fn about(archive: &Path, error: Error) -> End {
    let archive = archive.to_path_buf();
    match error {
        Error::NeedPassword => End::Ask(Question::Password { archive, wrong: false }),
        Error::WrongPassword => End::Ask(Question::Password { archive, wrong: true }),
        other => ended(other),
    }
}

/// The archive's name without what says it is an archive.
pub fn stem(archive: &Path) -> String {
    let stem = archive.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = stem.strip_suffix(".tar").unwrap_or(&stem).trim_end_matches(['.', ' ']);
    if stem.is_empty() { "archive".to_owned() } else { stem.to_owned() }
}

pub fn extension(kind: Kind) -> &'static str {
    use winarchy_archive::Codec;
    match kind {
        Kind::Zip => ".zip",
        Kind::SevenZ => ".7z",
        Kind::Tar(Codec::Xz) => ".tar.xz",
        Kind::Tar(Codec::Zst) => ".tar.zst",
        Kind::Tar(_) => ".tar.gz",
    }
}

// What the person has to be asked before writing straight into a folder that may already hold these names.
fn taken_names(archive: &Archive, destination: &Path) -> Vec<Taken> {
    let mut seen = std::collections::BTreeMap::new();
    for entry in archive.entries().iter().filter(|entry| entry.skip.is_none() && !entry.path.is_empty()) {
        let target = entry.path.iter().fold(destination.to_path_buf(), |path, part| path.join(part));
        let Ok(there) = target.symlink_metadata() else { continue };
        if !(entry.dir && there.is_dir()) {
            seen.insert(target, (entry.size, entry.modified));
        }
    }
    seen.into_iter().map(|(path, (size, modified))| Taken { path, size, modified }).collect()
}

fn run(work: &mut Work, report: &mut Report, shared: &Shared, environment: &Environment) -> Result<(), End> {
    shared.control.advance(0).map_err(|_| End::Canceled)?;
    match work {
        Work::Extract(extract) => unpack(extract, report, shared, environment),
        Work::Compress(compress) => pack(compress, report, shared, environment),
        Work::Test(archives) => {
            while let Some(path) = archives.first().cloned() {
                shared.begin(&path, 0);
                let archive = Archive::open(&path, &environment.passwords, true, &shared.control).map_err(|e| about(&path, e))?;
                shared.begin(&path, archive.cost(None).bytes);
                let damaged = archive.test(&environment.passwords, &shared.control).map_err(|e| about(&path, e))?;
                if damaged.is_empty() {
                    report.sound += 1;
                }
                report.problems.extend(damaged.iter().map(|damage| format!("{}: {}: {}", shown(&path), damage.name, damage.why)));
                archives.remove(0);
            }
            Ok(())
        }
    }
}

fn left_out(why: Skip) -> &'static str {
    match why {
        Skip::Outside => tr("points outside the folder"),
        Skip::Link => tr("links are not extracted"),
        Skip::Special => tr("not a file or a folder"),
    }
}

fn shown(path: &Path) -> String {
    path.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

/// Adds what was just made; a folder that received some of it is as this job left it again.
pub fn made_more(made: &mut Vec<(PathBuf, Snapshot)>, more: Vec<(PathBuf, Snapshot)>) {
    for (path, left) in made.iter_mut() {
        if more.iter().any(|(new, _)| new.starts_with(&path)) {
            *left = snapshot(path);
        }
    }
    made.extend(more);
}

fn unpack(extract: &mut Extract, report: &mut Report, shared: &Shared, environment: &Environment) -> Result<(), End> {
    while let Some(path) = extract.archives.first().cloned() {
        shared.begin(&path, 0);
        let archive = Archive::open(&path, &environment.passwords, true, &shared.control).map_err(|e| about(&path, e))?;
        let cost = archive.cost(None);
        if cost.suspicious && !extract.trusted {
            return Err(End::Ask(Question::Suspicious { archive: path, files: cost.files, bytes: cost.bytes }));
        }
        let destination = extract.to.clone().or_else(|| path.parent().map(Path::to_path_buf)).ok_or_else(|| End::Failed(Trouble::Other("no destination".into())))?;
        if extract.folder == Folder::Loose && extract.conflict.is_none() {
            let taken = taken_names(&archive, &destination);
            if !taken.is_empty() {
                return Err(End::Ask(Question::Conflicts { archive: path, taken }));
            }
        }
        let name = stem(&path);
        let layout = match extract.folder {
            Folder::Smart => Layout::Smart { name: &name },
            Folder::Own => Layout::Folder { name: &name },
            Folder::Loose if !extract.choices.is_empty() => Layout::Chosen(&extract.choices),
            Folder::Loose => Layout::Into(extract.conflict.unwrap_or(Conflict::KeepBoth)),
        };
        let salvaged = format!("{name} ({})", environment.incomplete);
        shared.begin(&path, cost.bytes);
        let summary = archive
            .extract(
                Request {
                    destination: &destination,
                    layout,
                    selection: None,
                    passwords: &environment.passwords,
                    salvage: extract.salvage.then_some(&salvaged),
                    trusted: extract.trusted,
                    records: &environment.records,
                },
                &shared.control,
            )
            .map_err(|error| match error {
                Error::Damaged(why) if !extract.salvage => End::Ask(Question::Damaged { archive: path.clone(), why }),
                other => about(&path, other),
            })?;
        report.folder = match (&extract.folder, summary.published.created.first()) {
            (Folder::Loose, _) => Some(destination.clone()),
            (_, Some(made)) if made.is_dir() => Some(made.clone()),
            _ => Some(destination.clone()),
        };
        made_more(&mut report.made, summary.published.created.iter().map(|made| (made.clone(), snapshot(made))).collect());
        report.replaced += summary.published.replaced;
        report.skipped += summary.published.skipped;
        let clean = summary.omitted.is_empty() && summary.damaged.is_empty() && summary.published.skipped == 0;
        let file = shown(&path);
        report.problems.extend(summary.omitted.iter().map(|(entry, why)| format!("{file}: {entry}: {}", left_out(*why))));
        report.problems.extend(summary.damaged.iter().map(|damage| format!("{file}: {}: {}", damage.name, damage.why)));
        drop(archive);
        // only an archive that gave up everything it had
        if extract.recycle_after && clean && (environment.recycle)(std::slice::from_ref(&path)) {
            report.recycled += 1;
        }
        extract.archives.remove(0);
        // an answer about one archive's names says nothing about the next one's
        extract.conflict = None;
        extract.choices.clear();
        extract.salvage = false;
        extract.trusted = false;
    }
    Ok(())
}

fn pack(compress: &mut Compress, report: &mut Report, shared: &Shared, environment: &Environment) -> Result<(), End> {
    while !compress.sources.is_empty() {
        let group = if compress.each { vec![compress.sources[0].clone()] } else { compress.sources.clone() };
        let name = if compress.each { own_name(&group[0]) } else { compress.name.clone() };
        shared.begin(&group[0], 0);
        let items = create::gather(&group, &shared.control).map_err(ended)?;
        shared.begin(&group[0], items.bytes);
        let options = Options { kind: compress.kind, level: compress.level, password: compress.password.as_deref(), hide_names: compress.hide_names };
        let wanted = compress.folder.join(format!("{name}{}", extension(compress.kind)));
        let made = create::create(&items, &wanted, &options, &shared.control).map_err(ended)?;
        report.folder = Some(compress.folder.clone());
        report.made.push((made.clone(), snapshot(&made)));
        report.problems.extend(items.unreadable.iter().map(|path| format!("{}: {}", path.display(), tr("could not be read"))));
        report.problems.extend(items.skipped.iter().map(|path| format!("{}: {}", path.display(), tr("links are not followed"))));
        if compress.recycle_originals && items.unreadable.is_empty() && items.skipped.is_empty() {
            shared.begin(&made, items.bytes);
            if holds(&made, compress.password.as_deref(), &items, &group, &shared.control).map_err(ended)? && (environment.recycle)(&group) {
                report.recycled += group.len();
            } else {
                report.problems.push(format!("{name}: {}", tr("the originals stay, the archive could not be confirmed")));
            }
        }
        if compress.each {
            compress.sources.remove(0);
        } else {
            compress.sources.clear();
        }
    }
    Ok(())
}

/// The whole archive reads back, and nothing was changed, added or removed in the originals meanwhile.
fn holds(made: &Path, password: Option<&str>, items: &Items, sources: &[PathBuf], control: &Control) -> winarchy_archive::Result<bool> {
    let passwords: Vec<String> = password.into_iter().map(str::to_owned).collect();
    let archive = Archive::open(made, &passwords, false, control)?;
    if !archive.test(&passwords, control)?.is_empty() || archive.entries().iter().filter(|entry| !entry.dir).count() as u64 != items.files {
        return Ok(false);
    }
    let again = create::gather(sources, control)?;
    let seen = |items: &Items| items.list.iter().map(|item| (item.name.clone(), item.size, item.modified.filter(|_| !item.dir))).collect::<Vec<_>>();
    Ok(again.unreadable.is_empty() && again.skipped.is_empty() && seen(&again) == seen(items))
}

/// The name a single source gives its archive: a folder keeps its dots, a file loses its extension.
pub fn own_name(source: &Path) -> String {
    let name = if source.is_dir() { source.file_name() } else { source.file_stem() };
    name.map_or_else(|| "archive".to_owned(), |name| name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("winarchy-jobs-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(path.join("in")).unwrap();
            fs::write(path.join("in").join("a.txt"), "alpha").unwrap();
            fs::write(path.join("in").join("b.txt"), "beta").unwrap();
            Self(path)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn finish(temp: &Temp, work: Work, passwords: &[&str]) -> (Work, Report, End) {
        static ID: AtomicU64 = AtomicU64::new(1);
        let environment = Environment {
            records: temp.0.join("records"),
            passwords: passwords.iter().map(|p| (*p).to_owned()).collect(),
            recycle: |paths| paths.iter().all(|path| if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) }.is_ok()),
            incomplete: "incomplete",
        };
        let shared = start(ID.fetch_add(1, Ordering::Relaxed), work, environment);
        loop {
            if let Some(end) = shared.end.lock().unwrap().take() {
                return end;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn compress(temp: &Temp, sources: &[&str], password: Option<&str>) -> Compress {
        Compress {
            sources: sources.iter().map(|name| temp.0.join(name)).collect(),
            folder: temp.0.clone(),
            name: "pack".into(),
            kind: Kind::Zip,
            level: Level::Fast,
            password: password.map(str::to_owned),
            hide_names: false,
            each: false,
            recycle_originals: false,
        }
    }

    #[test]
    fn replacing_in_one_archive_is_asked_again_for_the_next() {
        let temp = Temp::new("two");
        for name in ["one", "two"] {
            let mut work = compress(&temp, &["in"], None);
            work.name = name.into();
            let (_, _, end) = finish(&temp, Work::Compress(work), &[]);
            assert!(matches!(end, End::Done), "{end:?}");
        }
        let out = temp.0.join("out");
        fs::create_dir_all(out.join("in")).unwrap();
        fs::write(out.join("in").join("a.txt"), "mine").unwrap();
        let mut work = Extract::here(vec![temp.0.join("one.zip"), temp.0.join("two.zip")], Folder::Loose);
        work.to = Some(out.clone());
        let (work, _, end) = finish(&temp, Work::Extract(work), &[]);
        assert!(matches!(end, End::Ask(Question::Conflicts { .. })), "{end:?}");
        let Work::Extract(mut work) = work else { unreachable!() };
        work.conflict = Some(Conflict::Replace);
        let (_, _, end) = finish(&temp, Work::Extract(work), &[]);
        assert!(matches!(end, End::Ask(Question::Conflicts { archive, .. }) if archive.ends_with("two.zip")));
    }

    #[test]
    fn compress_then_extract_asking_for_the_password_and_the_names_taken() {
        let temp = Temp::new("round");
        let (_, made, end) = finish(&temp, Work::Compress(compress(&temp, &["in"], Some("clave"))), &[]);
        assert!(matches!(end, End::Done) && made.undoable(), "{end:?}");
        let archive = temp.0.join("pack.zip");
        let out = temp.0.join("out");
        fs::create_dir_all(out.join("in")).unwrap();
        fs::write(out.join("in").join("a.txt"), "old").unwrap();
        let mut extract = Extract::here(vec![archive.clone()], Folder::Loose);
        extract.to = Some(out.clone());
        let (work, _, end) = finish(&temp, Work::Extract(extract), &[]);
        let End::Ask(Question::Conflicts { taken, .. }) = end else { panic!("{end:?}") };
        assert_eq!(taken.iter().map(|taken| (&taken.path, taken.size)).collect::<Vec<_>>(), [(&out.join("in").join("a.txt"), 5)]);
        let Work::Extract(mut extract) = work else { unreachable!() };
        extract.conflict = Some(Conflict::Skip);
        let (work, _, end) = finish(&temp, Work::Extract(extract), &[]);
        assert!(matches!(end, End::Ask(Question::Password { wrong: false, .. })), "{end:?}");
        let (_, report, end) = finish(&temp, work, &["clave"]);
        assert!(matches!(end, End::Done), "{end:?}");
        assert_eq!((report.skipped, fs::read_to_string(out.join("in").join("a.txt")).unwrap()), (1, "old".to_owned()));
        assert_eq!(fs::read_to_string(out.join("in").join("b.txt")).unwrap(), "beta");
    }

    #[test]
    fn originals_go_only_after_the_archive_reads_back_and_a_changed_result_is_not_undone() {
        let temp = Temp::new("recycle");
        let mut work = compress(&temp, &["in"], None);
        work.recycle_originals = true;
        let (_, report, end) = finish(&temp, Work::Compress(work), &[]);
        assert!(matches!(end, End::Done), "{end:?}");
        assert!(report.recycled == 1 && !report.undoable() && !temp.0.join("in").exists());
        let mut extract = Extract::here(vec![temp.0.join("pack.zip")], Folder::Smart);
        extract.recycle_after = true;
        let (_, report, end) = finish(&temp, Work::Extract(extract), &[]);
        assert!(matches!(end, End::Done) && !temp.0.join("pack.zip").exists(), "{end:?}");
        let (made, before) = &report.made[0];
        assert_eq!(&snapshot(made), before);
        fs::write(made.join("c.txt"), "mine").unwrap();
        assert_ne!(&snapshot(made), before);
    }

    #[test]
    fn a_canceled_job_leaves_nothing() {
        let temp = Temp::new("cancel");
        let environment = Environment { records: temp.0.join("records"), passwords: Vec::new(), recycle: |_| false, incomplete: "incomplete" };
        let held = start(0, Work::Compress(compress(&temp, &["in"], None)), environment);
        held.control.cancel();
        while held.end.lock().unwrap().is_none() {
            std::thread::sleep(Duration::from_millis(10));
        }
        let ended = held.end.lock().unwrap().take().unwrap();
        // a job this small may already be over
        assert!(matches!(ended.2, End::Canceled) != temp.0.join("pack.zip").exists());
    }

    #[test]
    fn names_lose_only_what_says_archive() {
        assert_eq!(stem(Path::new("a.tar.gz")), "a");
        assert_eq!(stem(Path::new("photos.2024.zip")), "photos.2024");
        assert_eq!(stem(Path::new("..zip")), "archive");
    }
}
