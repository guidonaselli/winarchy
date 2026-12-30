//! What Files shows for archive work: the strip at the foot, the questions, and what each one answers.

use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::Ordering},
    time::{Duration, Instant},
};
use winarchy_archive::{Control, Format};
use winarchy_archive::{Codec, Conflict, create::{Kind, Level}};
use windows_reactor::*;

use crate::edit::{Change, Edit, same_time};
use crate::inside::{self, Index, Opened};
use crate::jobs::{self, Compress, End, Extract, Folder, Only, Question, Report, Shared, Then, Trouble, Work};
use crate::style::*;
use crate::directory::{Entry, format_time};
use crate::theme::Theme;
use crate::{Explorer, Message, Place, SidebarDrop, Undo, clipboard, scroll, caption, i18n::{tr, tr_dynamic}, settings, shell, text, title, wrapped_text};

const TICK: Duration = Duration::from_millis(200);
// a job shorter than this never shows a strip that would only flash
const SHOW_AFTER: Duration = Duration::from_millis(300);
const RESULT_STAYS: Duration = Duration::from_secs(8);
const KINDS: [(&str, Kind); 5] = [("zip", Kind::Zip), ("7z", Kind::SevenZ), ("tar.gz", Kind::Tar(Codec::Gz)), ("tar.xz", Kind::Tar(Codec::Xz)), ("tar.zst", Kind::Tar(Codec::Zst))];
const LEVELS: [(&str, Level); 4] = [("Fast", Level::Fast), ("Normal", Level::Normal), ("Maximum", Level::Max), ("Store without compressing", Level::Store)];
/// The last one is what fits in a FAT32 drive.
const PARTS: [(&str, Option<u64>); 5] = [("In one file", None), ("10 MB", Some(10 << 20)), ("100 MB", Some(100 << 20)), ("1 GB", Some(1 << 30)), ("4 GB (FAT32)", Some(4092 << 20))];
// more names than this are decided all together
const ONE_BY_ONE: usize = 100;
const PROBLEMS_SHOWN: usize = 200;
const INDEXES_KEPT: usize = 4;
/// How long a drag may hold the window while what it carries is unpacked.
const DRAG_WAIT: Duration = Duration::from_millis(200);
/// How long a selection has to last before it is unpacked only to be previewed.
const PEEK_AFTER: Duration = Duration::from_millis(150);
/// How often the copies opened from an archive are looked at.
const WATCH_EVERY: Duration = Duration::from_secs(2);
const OFFER_SETTLES: Duration = Duration::from_millis(600);
/// Code pages of the names in old zips; the first is whatever the archive suggests.
const PAGES: [(&str, Option<u32>); 10] = [
    ("Automatic names", None),
    ("437 · US", Some(437)),
    ("850 · Latin", Some(850)),
    ("1252 · Windows", Some(1252)),
    ("932 · 日本語", Some(932)),
    ("936 · 简体中文", Some(936)),
    ("949 · 한국어", Some(949)),
    ("950 · 繁體中文", Some(950)),
    ("1251 · Кириллица", Some(1251)),
    ("866 · Кириллица DOS", Some(866)),
];

/// Marks the dialog's own controls, so that Tab can be brought back when it leaves them.
pub const DIALOG_ID: &str = "dialog";

#[derive(Clone)]
pub enum Msg {
    Here(Folder),
    ToDialog,
    /// Goes inside a file that is an archive under another name.
    Browse,
    Names(Option<usize>),
    Quick,
    CompressDialog,
    Test,
    Forget,
    Tick,
    Pause(u64),
    Cancel(u64),
    StartNow(u64),
    ToggleQueue,
    OpenResult,
    UndoResult,
    Details,
    DismissResult,
    Text(Field, String),
    Flag(Flag, bool),
    Pick(Pick, Option<usize>),
    Recent(PathBuf),
    Sized(u64, Option<(u64, u64)>),
    /// Copies that a window already gone left open.
    Found(Vec<Opened>),
    /// A copy opened from an archive was saved.
    /// A copy, and whether its archive is still there.
    Saved(PathBuf, bool),
    Apart(PathBuf, Option<inside::Stat>, Result<PathBuf, String>),
    Accept(Choice),
    Dismiss,
}

#[derive(Clone, Copy)]
pub enum Field {
    Destination,
    Name,
    Password,
    Repeat,
}

#[derive(Clone, Copy)]
pub enum Flag {
    OwnFolder,
    OpenAfter,
    Recycle,
    Show,
    HideNames,
    Each,
    More,
    Into,
    Remember,
    OneByOne,
}

#[derive(Clone, Copy)]
pub enum Pick {
    Format,
    Level,
    Part,
    Name(usize),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Choice {
    /// The dialog's own action.
    Main,
    OnlyThis,
    Replace,
    Skip,
    KeepBoth,
    Apart,
    Background,
    CancelAll,
}

pub struct Job {
    id: u64,
    work: Work,
    shared: Arc<Shared>,
    /// What earlier attempts of the same request already did.
    before: Report,
    started: Instant,
    seen: (u64, Instant),
    speed: f64,
    paused: bool,
    /// Keeps the copy of an archive that was inside another for as long as this reads it.
    _source: Option<Arc<Index>>,
}

struct Outcome {
    heading: String,
    report: Report,
    /// The undo entry of this job.
    undo: Option<u64>,
    /// Stays until closed: something was left out or went wrong.
    sticky: bool,
    at: Instant,
}

pub struct ExtractTo {
    archives: Vec<PathBuf>,
    to: String,
    own: bool,
    open: bool,
    recycle: bool,
    recent: Vec<PathBuf>,
    only: Option<Only>,
    page: Option<u32>,
}

pub struct CompressTo {
    sources: Vec<PathBuf>,
    folder: PathBuf,
    name: String,
    kind: usize,
    level: usize,
    password: String,
    repeat: String,
    show: bool,
    hide_names: bool,
    part: usize,
    each: bool,
    recycle: bool,
    more: bool,
    /// Add to the archive that already has that name.
    into: bool,
    /// Files and bytes, once counted; `Some(None)` when something there cannot be read.
    size: Option<Option<(u64, u64)>>,
    sizing: u64,
    _counting: CancelOnDrop,
}

impl CompressTo {
    /// The archive already there with that name, when these can be added to it.
    fn there(&self) -> Option<PathBuf> {
        let kind = KINDS.get(self.kind)?.1;
        let archive = self.folder.join(format!("{}{}", self.name.trim(), jobs::extension(kind)));
        (matches!(kind, Kind::Zip | Kind::SevenZ) && !self.each && self.part == 0 && archive.is_file()).then_some(archive)
    }
}

/// The count stops with the dialog that asked for it.
struct CancelOnDrop(Arc<Control>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

pub struct Asked {
    id: u64,
    work: Work,
    before: Report,
    question: Question,
    password: String,
    remember: bool,
    picks: Option<Vec<usize>>,
}

pub enum Dialog {
    ExtractTo(ExtractTo),
    Compress(CompressTo),
    Asked(Box<Asked>),
    /// A program inside an archive, which may need the files that came with it.
    Program(PathBuf),
    /// A copy that was saved, and whether its archive is still there to take it back.
    Saved(PathBuf, bool),
    Close,
    Details(Vec<String>),
}

/// The copy that the preview of an item inside an archive is read from.
struct Peek {
    path: PathBuf,
    copy: Option<PathBuf>,
    _reading: CancelOnDrop,
}

fn discard(copy: &Path) {
    if let Some(folder) = copy.parent() {
        let _ = std::fs::remove_dir_all(folder);
    }
}

impl Drop for Peek {
    fn drop(&mut self) {
        if let Some(copy) = &self.copy {
            discard(copy);
        }
    }
}

// compressors read in bursts: timing a stall as zero speed promises thousands of hours
fn sample(speed: f64, seen: (u64, Instant), done: u64, now: Instant) -> (f64, (u64, Instant)) {
    let span = now.duration_since(seen.1).as_secs_f64();
    // nothing has moved yet: time spent queued or scanning is not slowness either
    if speed == 0.0 && done == seen.0 {
        return (speed, (done, now));
    }
    if done <= seen.0 || span < 1.0 {
        return (speed, seen);
    }
    let latest = (done - seen.0) as f64 / span;
    (if speed == 0.0 { latest } else { speed * 0.8 + latest * 0.2 }, (done, now))
}

#[derive(Default)]
pub struct Archives {
    jobs: Vec<Job>,
    pub dialog: Option<Dialog>,
    asked: VecDeque<Asked>,
    outcome: Option<Outcome>,
    passwords: Vec<String>,
    /// Passwords to save if the job with that number gets in.
    remember: HashMap<u64, String>,
    next: u64,
    ticking: bool,
    queue_open: bool,
    hidden: bool,
    quitting: bool,
    /// Something failed while the question about closing was up.
    unseen: bool,
    /// The archives gone into, the latest first.
    indexes: Vec<Arc<Index>>,
    /// The code page chosen for the names of an archive.
    pages: HashMap<PathBuf, u32>,
    /// The place being opened, known to be inside an archive but still not listed.
    unread: Option<PathBuf>,
    peek: Option<Peek>,
    /// The copies opened from archives, looked at while the window is open.
    opened: Arc<Mutex<Vec<Opened>>>,
    watching: bool,
    /// When the question about a saved copy came up, which nobody asked for.
    offered: Option<Instant>,
    /// The drag under way carries no files, only a picture of them.
    ghost: bool,
}

fn schedule_focus(context: &ComponentContext<Explorer>) {
    let _task = context.spawn_background(|_| {
        std::thread::sleep(Duration::from_millis(DIALOG_FOCUS_DELAY_MS));
        Message::FocusDialog(false)
    });
}

impl Archives {
    pub fn hidden(&self) -> bool {
        self.hidden
    }

    /// The person is looking at the window again: nothing closes it or answers for them.
    pub fn shown_again(&mut self) {
        (self.hidden, self.quitting) = (false, false);
        if !self.busy() && self.asking_to_close() {
            self.dialog = None;
        }
    }

    pub fn unanswered(&self) -> bool {
        !self.asked.is_empty()
    }

    pub fn asking_to_close(&self) -> bool {
        matches!(self.dialog, Some(Dialog::Close))
    }

    /// Closing would lose a question or a failure that came up under the question about closing.
    pub fn must_stay(&self) -> bool {
        self.asking_to_close() && (self.unanswered() || self.unseen)
    }

    pub fn busy(&self) -> bool {
        // going into an archive writes nothing that a closed window would leave halfway
        self.jobs.iter().any(|job| !matches!(job.work, Work::Open(..)))
    }
}

/// Whether Files can open it, judged by the name; what it really is gets read from the content.
pub fn is_archive(path: &Path) -> bool {
    let name = path.file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default();
    let name = jobs::whole(&name);
    [".zip", ".7z", ".rar", ".tar", ".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.zst", ".tar.bz2", ".tbz2", ".tzst", ".gz", ".xz", ".zst", ".bz2", ".cbz", ".cbr", ".cb7"]
        .iter()
        .any(|end| name.ends_with(end) && name.len() > end.len())
}

/// Whether what is dropped on it goes inside.
pub fn takes_files(path: &Path) -> bool {
    path.extension().is_some_and(|kind| ["zip", "7z"].iter().any(|known| kind.eq_ignore_ascii_case(known)))
}

/// Files that open as something else, and are or may hold an archive.
pub fn may_be_archive(path: &Path) -> bool {
    let kinds = ["exe", "jar", "apk", "epub", "docx", "xlsx", "pptx", "odt", "ods", "odp", "xpi", "vsix", "nupkg", "whl", "001"];
    path.extension().is_some_and(|kind| kinds.iter().any(|known| kind.eq_ignore_ascii_case(known)))
}

fn is_program(path: &Path) -> bool {
    let kinds = ["exe", "com", "bat", "cmd", "msi", "scr", "ps1", "vbs", "js", "wsf", "hta", "chm", "msp", "msix", "msixbundle", "appx", "appxbundle", "appinstaller", "appref-ms", "lnk", "jar", "reg", "msc", "cpl", "pif", "vbe", "jse", "wsh", "url", "py", "pyw", "ahk"];
    path.extension().is_some_and(|kind| kinds.iter().any(|known| kind.eq_ignore_ascii_case(known)))
}

/// Work the person is waiting for, which does not queue behind a long extraction.
fn quick(work: &Work) -> bool {
    match work {
        Work::Open(..) => true,
        Work::Extract(extract) => extract.then != Then::Keep,
        _ => false,
    }
}

pub fn records() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("winarchy").join("extractions"))
}

fn saved_passwords() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("winarchy").join("archive-passwords"))
}

/// The passwords typed in this window and the ones saved on this PC.
pub fn with_saved(mut passwords: Vec<String>) -> Vec<String> {
    passwords.extend(saved_passwords().map(|file| shell::unprotect_lines(&file)).unwrap_or_default());
    passwords
}

fn recycle(paths: &[PathBuf]) -> bool {
    // elsewhere Windows would delete them for good
    paths.iter().all(|path| shell::has_recycle_bin(path)) && shell::recycle(paths) == Ok(true)
}

pub fn bytes(count: u64) -> String {
    let mut value = count as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if value < 1024.0 {
            return if unit == "B" { format!("{count} B") } else { format!("{value:.1} {unit}") };
        }
        value /= 1024.0;
    }
    format!("{value:.1} TB")
}

fn remaining(seconds: f64) -> String {
    let seconds = seconds.ceil() as u64;
    match seconds {
        0..60 => format!("{seconds} s"),
        60..3600 => format!("{} min {} s", seconds / 60, seconds % 60),
        _ => format!("{} h {} min", seconds / 3600, seconds % 3600 / 60),
    }
}

fn label_of(paths: &[PathBuf]) -> String {
    match paths {
        [one] => one.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
        _ => format!("{} {}", paths.len(), tr("items")),
    }
}

fn verb(work: &Work) -> &'static str {
    match work {
        Work::Extract(_) => tr("Extracting"),
        Work::Compress(_) => tr("Compressing"),
        Work::Test(_) => tr("Testing"),
        Work::Open(..) => tr("Opening"),
        Work::Edit(_) => tr("Updating"),
    }
}

/// What went wrong, in the user's language.
pub fn told(error: winarchy_archive::Error) -> String {
    match jobs::ended(error) {
        End::Failed(trouble) => why(trouble),
        _ => tr("Canceled").to_owned(),
    }
}

fn why(trouble: Trouble) -> String {
    match trouble {
        Trouble::DiskFull => tr("There is not enough space on the disk").to_owned(),
        Trouble::Damaged(what) => format!("{}: {what}", tr("The archive is damaged"), what = tr_dynamic(&what)),
        Trouble::Unsupported(what) => format!("{}: {what}", tr("Cannot be done with this archive"), what = tr_dynamic(&what)),
        Trouble::Other(what) => what,
    }
}

fn outcome_of(work: &Work, report: Report, end: End) -> Option<Outcome> {
    let what = label_of(&report.made.iter().map(|(path, _)| path.clone()).collect::<Vec<_>>());
    let (heading, failed) = match end {
        End::Done => {
            let heading = match work {
                Work::Extract(_) if report.made.is_empty() => format!("{} · {} {}", tr("Extracted"), report.replaced, tr("replaced")),
                Work::Extract(_) => format!("{} {what}", tr("Extracted")),
                Work::Compress(_) => format!("{} {what}", tr("Created")),
                Work::Test(_) if report.problems.is_empty() => format!("{} · {}", report.sound, tr("checked, no errors")),
                Work::Test(_) => tr("The test found errors").to_owned(),
                Work::Open(..) => return None,
                Work::Edit(edit) => {
                    if report.skipped > 0 && report.touched.is_empty() {
                        return Some(Outcome { heading: tr("Nothing changed").to_owned(), report, undo: None, sticky: false, at: Instant::now() });
                    }
                    let replaced = if report.replaced > 0 { format!(" · {} {}", report.replaced, tr("replaced")) } else { String::new() };
                    format!("{} {}{replaced}", tr("Updated"), label_of(std::slice::from_ref(&edit.archive)))
                }
            };
            (heading, false)
        }
        End::Canceled if report.made.is_empty() => return None,
        End::Canceled => (format!("{} · {} {what}", tr("Canceled"), tr("kept")), true),
        End::Failed(trouble) => (format!("{}: {}", tr("Archive failed"), why(trouble)), true),
        End::Ask(_) => return None,
    };
    let mut heading = heading;
    for (count, label) in [(report.skipped, "skipped"), (report.problems.len(), "with problems"), (report.recycled, "sent to the Recycle Bin")] {
        if count > 0 {
            heading.push_str(&format!(" · {count} {}", tr(label)));
        }
    }
    let sticky = failed || !report.problems.is_empty();
    Some(Outcome { heading, report, undo: None, sticky, at: Instant::now() })
}

fn absorb(into: &mut Report, more: Report) {
    jobs::made_more(&mut into.made, more.made);
    into.folder = more.folder.or_else(|| into.folder.take());
    into.replaced += more.replaced;
    into.skipped += more.skipped;
    into.problems.extend(more.problems);
    into.recycled += more.recycled;
    into.sound += more.sound;
    into.index = more.index.or_else(|| into.index.take());
    into.touched.extend(more.touched);
}

impl Explorer {
    fn chosen(&self) -> Vec<PathBuf> {
        let mut chosen: Vec<PathBuf> = self.selected.iter().cloned().collect();
        chosen.sort();
        chosen
    }

    fn chosen_archives(&self) -> Vec<PathBuf> {
        let mut archives: Vec<PathBuf> = self.chosen().into_iter().filter(|path| is_archive(path) && path.is_file()).collect();
        if archives.len() > 1 {
            // the parts of a set are one archive
            let mut seen = std::collections::HashSet::new();
            archives.retain(|path| winarchy_archive::parts(path).first().is_some_and(|first| seen.insert(first.as_os_str().to_ascii_lowercase())));
        }
        archives
    }

    /// Whether anything is open that owns the keyboard.
    pub fn archive_dialog(&self) -> bool {
        self.archives.dialog.is_some()
    }

    fn submit(&mut self, work: Work, before: Report, context: &ComponentContext<Self>) {
        // the same request twice, from a double click or a held key, is one job
        if self.archives.jobs.iter().any(|job| job.work == work && !job.shared.control.canceled()) {
            return;
        }
        let quick = quick(&work);
        let source = self.archives.indexes.iter().find(|index| work.sources().contains(&index.file)).cloned();
        let Some((id, shared)) = self.launch(work.clone()) else { return };
        let now = Instant::now();
        self.archives.jobs.push(Job { id, work, shared, before, started: now, seen: (0, now), speed: 0.0, paused: false, _source: source });
        if !quick {
            self.archives.outcome = None;
        }
        if self.archives.busy() {
            shell::guard_close(true);
        }
        self.tick(context);
    }

    fn launch(&mut self, work: Work) -> Option<(u64, Arc<Shared>)> {
        let environment = jobs::Environment { records: records()?, passwords: with_saved(self.archives.passwords.clone()), recycle, incomplete: tr("incomplete") };
        self.archives.next += 1;
        let quick = quick(&work);
        let shared = jobs::start(self.archives.next, work, environment);
        shared.start_now.store(quick, Ordering::Relaxed);
        Some((self.archives.next, shared))
    }

    /// The archive the window is inside of.
    fn here(&self) -> Option<&Arc<Index>> {
        self.archives.indexes.iter().filter(|index| index.is_folder(&self.path)).max_by_key(|index| index.root.components().count())
    }

    pub fn acts_inside(&self) -> bool {
        self.view == Place::Folder && (self.archives.unread.as_ref() == Some(&self.path) || self.here().is_some())
    }

    pub fn extract_beside(&mut self, archive: PathBuf, context: &ComponentContext<Self>) {
        self.submit(Work::Extract(Extract::here(vec![archive], Folder::Smart)), Report::default(), context);
    }

    /// Why the archive shown cannot be changed.
    pub fn read_only_here(&self) -> Option<&'static str> {
        self.here().and_then(|index| index.read_only)
    }

    pub fn changeable(&self) -> bool {
        self.here().is_some_and(|index| index.read_only.is_none())
    }

    /// A change in the folder shown of the archive the window is inside of.
    pub fn change_here(&self, change: Change) -> Option<Edit> {
        let index = self.here()?;
        Some(Edit { page: index.page, seen: index.stamp.clone(), ..Edit::new(index.disk.clone(), index.interior(&self.path).to_path_buf(), change) })
    }

    pub fn inside_path(&self, path: &Path) -> PathBuf {
        self.here().map(|index| index.interior(path).to_path_buf()).unwrap_or_default()
    }

    pub fn edit_archive(&mut self, edit: Option<Edit>, context: &ComponentContext<Self>) -> bool {
        let Some(edit) = edit else { return false };
        let lower = |path: &Path| PathBuf::from(path.as_os_str().to_ascii_lowercase());
        if matches!(&edit.change, Change::Add { sources, .. } if sources.iter().any(|source| lower(&edit.archive).starts_with(lower(source)))) {
            self.status = tr("An archive cannot go inside itself").to_owned();
            self.has_error = true;
            return false;
        }
        // its copy could keep the archive open
        self.archives.peek = None;
        self.submit(Work::Edit(edit), Report::default(), context);
        true
    }

    // What an edit that is over changes in the window, beyond saying so.
    fn edited(&mut self, edit: &Edit, total: &Report, end: &End, context: &ComponentContext<Self>) {
        let interior = |path: &PathBuf| path.strip_prefix(&edit.archive).map(Path::to_path_buf).unwrap_or_default();
        match &edit.change {
            Change::Update { copy, .. } => {
                if let (End::Done, Some(name), Some(packed)) = (end, total.touched.first(), total.packed)
                    && let Some(opened) = self.archives.opened.lock().unwrap().iter_mut().find(|opened| opened.file == *copy)
                {
                    opened.went_back(interior(name), packed);
                }
            }
            Change::Rename(pairs) if matches!(end, End::Done) => {
                self.archives.opened.lock().unwrap().iter_mut().for_each(|opened| opened.renamed(&edit.archive, pairs));
            }
            Change::Add { sources, recycle: true } if total.recycled > 0 => {
                if matches!(clipboard::get_files(), Ok(Some((paths, true))) if paths == *sources) {
                    self.clipboard.clear();
                    clipboard::clear();
                }
            }
            _ => {}
        }
        if self.view == Place::Folder && self.path.starts_with(&edit.archive) {
            if self.prompt.is_none() && self.menu.is_none() && self.asking.is_none() {
                self.revealing = total.touched.iter().filter(|path| path.parent() == Some(&self.path)).cloned().collect();
            }
            self.queue_load(self.path.clone(), context);
        }
    }

    // Sleeps off the interface thread until a copy is saved, so that an idle window draws nothing.
    fn watch_opened(&mut self, context: &ComponentContext<Self>) {
        if self.archives.watching || self.archives.opened.lock().unwrap().is_empty() {
            return;
        }
        self.archives.watching = true;
        let opened = self.archives.opened.clone();
        let _task = context.spawn_background(move |cancel| {
            loop {
                std::thread::sleep(WATCH_EVERY);
                if cancel.is_cancelled() {
                    return Message::Ignore;
                }
                let saved = opened.lock().unwrap().iter_mut().find_map(|opened| opened.saved(inside::stat(&opened.file)).then(|| (opened.file.clone(), opened.origin.archive.clone())));
                if let Some((file, archive)) = saved {
                    return Message::Archive(Msg::Saved(file, archive.is_file()));
                }
            }
        });
    }

    fn with_opened<T>(&self, file: &Path, act: impl FnOnce(&mut Opened) -> T) -> Option<T> {
        self.archives.opened.lock().unwrap().iter_mut().find(|opened| opened.file == file).map(act)
    }

    fn save_apart(&self, file: PathBuf, context: &ComponentContext<Self>) {
        let Some(opened) = self.with_opened(&file, |opened| opened.clone()) else { return };
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
        let folders: Vec<PathBuf> = opened.origin.archive.parent().map(Path::to_path_buf).into_iter().chain(home).collect();
        let _task = context.spawn_background(move |_| Message::Archive(Msg::Apart(file, inside::stat(&opened.file), opened.save_apart(&folders).map_err(|error| error.to_string()))));
    }

    pub fn is_folder(&self, path: &Path) -> bool {
        self.acts_inside() && self.here().is_some_and(|index| index.is_folder(path)) || path.is_dir()
    }

    /// What listing `path` may need: the archives already read, the passwords, and the code page of the names.
    pub fn for_listing(&self, path: &Path) -> (Vec<Arc<Index>>, Vec<String>, Option<u32>) {
        let page = self.archives.pages.iter().find(|(archive, _)| path.starts_with(archive)).map(|(_, page)| *page);
        (self.archives.indexes.clone(), self.archives.passwords.clone(), page)
    }

    pub fn take_listing(&mut self, listing: inside::Listing) -> Vec<Entry> {
        self.archives.unread = None;
        match listing {
            inside::Listing::Folder(entries) => {
                let path = &self.path;
                self.archives.indexes.retain(|index| !index.covers(path));
                entries
            }
            inside::Listing::Within(index, entries) => {
                self.keep_index(index);
                entries
            }
            inside::Listing::Slow => Vec::new(),
        }
    }

    fn keep_index(&mut self, index: Arc<Index>) {
        self.archives.indexes.retain(|known| known.root != index.root);
        self.archives.indexes.insert(0, index);
        self.archives.indexes.truncate(INDEXES_KEPT);
    }

    pub fn open_slowly(&mut self, context: &ComponentContext<Self>) {
        self.archives.unread = Some(self.path.clone());
        let page = self.for_listing(&self.path).2;
        self.submit(Work::Open(vec![self.path.clone()], page), Report::default(), context);
    }

    /// Going elsewhere gives up on a place that was still being read.
    pub fn leave_slow_opening(&mut self, to: &Path) {
        let left = |work: &Work| matches!(work, Work::Open(places, _) if places[0] != to);
        for job in self.archives.jobs.iter().filter(|job| left(&job.work)) {
            job.shared.control.cancel();
        }
        self.archives.asked.retain(|asked| !left(&asked.work));
        if matches!(&self.archives.dialog, Some(Dialog::Asked(asked)) if left(&asked.work)) {
            self.archives.dialog = None;
        }
        self.archives.unread = None;
        self.archives.peek = None;
    }

    /// A place inside an archive that could not be read is left, saying why, instead of staying in it.
    pub fn turn_back(&mut self, why: String, failed: bool, context: &ComponentContext<Self>) {
        let place = self.path.clone();
        if self.back.is_empty() {
            if let Some(parent) = inside::locate(&place).and_then(|(file, _)| file.parent().map(Path::to_path_buf)) {
                self.load_path(parent, context);
            }
        } else {
            self.update(Message::Back, context);
        }
        (self.notice, self.has_error) = (Some(why), failed);
    }

    /// What is chosen inside the archive, or all of the folder shown when nothing is.
    fn chosen_inside(&self) -> Option<(Arc<Index>, Only)> {
        let index = self.here()?.clone();
        let only = Only { inside: index.interior(&self.path).to_path_buf(), chosen: self.chosen().iter().map(|path| index.interior(path).to_path_buf()).collect() };
        Some((index, only))
    }

    fn unpack_copy(&mut self, only: Only, then: Then, context: &ComponentContext<Self>) {
        let Some(index) = self.here().cloned() else { return };
        let mut work = Extract { conflict: Some(Conflict::KeepBoth), only: Some(only), page: index.page, then, ..Extract::here(vec![index.file.clone()], Folder::Loose) };
        // each request gets its own folder, so a repeated one is told by everything else
        let repeated = self.archives.jobs.iter().any(|job| matches!(&job.work, Work::Extract(running) if !job.shared.control.canceled() && Extract { to: None, ..running.clone() } == work));
        if repeated {
            return;
        }
        match inside::scratch() {
            Ok(folder) => {
                work.to = Some(folder);
                self.submit(Work::Extract(work), Report::default(), context);
            }
            Err(error) => {
                self.status = error.to_string();
                self.has_error = true;
            }
        }
    }

    pub fn copy_from_inside(&mut self, context: &ComponentContext<Self>) {
        if !self.selected.is_empty() && let Some((_, only)) = self.chosen_inside() {
            self.unpack_copy(only, Then::Clip, context);
        }
    }

    pub fn open_from_inside(&mut self, path: PathBuf, context: &ComponentContext<Self>) {
        if is_program(&path) {
            self.open_dialog(Dialog::Program(path), context);
            return;
        }
        if !self.changeable() {
            self.unpack_one(&path, Then::Open, context);
            return;
        }
        // the copy already open may hold changes that are still to be saved
        let name = self.inside_path(&path);
        let shown = self.entries.iter().find(|entry| entry.path == path).map(|entry| (entry.size, entry.modified));
        let open = self.here().zip(shown).and_then(|(index, (size, modified))| {
            let same = |opened: &&Opened| opened.origin.archive == index.disk && opened.origin.name == name && opened.origin.was.0 == size && same_time(opened.origin.was.1, modified) && opened.file.is_file();
            self.archives.opened.lock().unwrap().iter().find(same).map(|opened| opened.file.clone())
        });
        match open.map(|file| shell::open(&file)) {
            Some(Err(error)) => (self.status, self.has_error) = (error, true),
            Some(Ok(())) => {}
            None => self.unpack_one(&path, Then::Edit, context),
        }
    }

    fn unpack_one(&mut self, path: &Path, then: Then, context: &ComponentContext<Self>) {
        let Some(inner) = self.here().map(|index| index.interior(path).to_path_buf()) else { return };
        let only = Only { inside: inner.parent().map(Path::to_path_buf).unwrap_or_default(), chosen: vec![inner] };
        self.unpack_copy(only, then, context);
    }

    /// Unpacks the selection for a drag, if it can be done before the wait is noticed.
    pub fn copies_for_drag(&mut self) -> Option<Vec<PathBuf>> {
        self.archives.ghost = true;
        let (index, only) = self.chosen_inside()?;
        let work = Extract { to: Some(inside::scratch().ok()?), conflict: Some(Conflict::KeepBoth), only: Some(only), page: index.page, then: Then::Clip, ..Extract::here(vec![index.file.clone()], Folder::Loose) };
        let (_, shared) = self.launch(Work::Extract(work))?;
        let started = Instant::now();
        while started.elapsed() < DRAG_WAIT {
            if let Some((_, report, end)) = shared.end.lock().unwrap().take() {
                let copies: Vec<PathBuf> = report.made.into_iter().map(|(path, _)| path).collect();
                self.archives.ghost = !matches!(end, End::Done) || copies.is_empty();
                return (!self.archives.ghost).then_some(copies);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        shared.control.cancel();
        None
    }

    pub fn drop_from_inside(&mut self, (x, y): (i32, i32), context: &ComponentContext<Self>) {
        match scroll::locate(x, y) {
            Some((dip_x, _, name, _)) if dip_x >= 0.0 && dip_x < self.sidebar_width => {
                // nothing inside an archive can be pinned, so the whole folder row takes it
                if let SidebarDrop::Into(folder) = self.sidebar_drop(&name, 0.5)
                    && let Some((index, only)) = self.chosen_inside()
                {
                    let work = Extract { to: Some(folder), only: Some(only), page: index.page, ..Extract::here(vec![index.file.clone()], Folder::Loose) };
                    self.submit(Work::Extract(work), Report::default(), context);
                }
            }
            Some((_, _, name, _)) if self.changeable() => {
                let folder = self.entries.iter().find(|entry| entry.is_directory && entry.name == name && !self.selected.contains(&entry.path)).map(|entry| self.inside_path(&entry.path));
                if let Some(folder) = folder {
                    let moved = self.chosen().iter().map(|path| (self.inside_path(path), folder.join(path.file_name().unwrap_or_default()))).collect();
                    self.edit_archive(self.change_here(Change::Rename(moved)), context);
                }
            }
            None if self.archives.ghost => {
                self.status = tr("That cannot be dragged straight out of the archive: use Copy and paste it there").to_owned();
            }
            _ => {}
        }
    }

    /// The file an item is previewed from: itself, or its copy when it is inside an archive.
    pub fn preview_copy(&self, entry: &Entry) -> Option<Entry> {
        if !self.acts_inside() {
            return Some(entry.clone());
        }
        let copy = self.archives.peek.as_ref().filter(|peek| peek.path == entry.path)?.copy.clone()?;
        Some(Entry { path: copy, ..entry.clone() })
    }

    /// Starts unpacking the selected item for its preview, or drops what is no longer selected.
    pub fn peek(&mut self, context: &ComponentContext<Self>) {
        let wanted = match self.selected.iter().collect::<Vec<_>>()[..] {
            [path] if !self.pane_hidden() && self.view == Place::Folder && self.archives.indexes.iter().any(|index| index.covers(path)) => {
                self.entries.iter().find(|entry| entry.path == *path && !entry.is_directory && entry.size > 0).map(|entry| entry.path.clone())
            }
            _ => None,
        };
        if self.archives.peek.as_ref().map(|peek| &peek.path) == wanted.as_ref() {
            return;
        }
        self.archives.peek = None;
        let (Some(path), Some(index), Some(records)) = (wanted, self.here().cloned(), records()) else { return };
        let control = Arc::new(Control::default());
        self.archives.peek = Some(Peek { path: path.clone(), copy: None, _reading: CancelOnDrop(control.clone()) });
        let passwords = self.archives.passwords.clone();
        let _task = context.spawn_background(move |_| {
            std::thread::sleep(PEEK_AFTER);
            let copy = if control.canceled() { None } else { inside::peek(&index, &path, &with_saved(passwords), &records, &control) };
            Message::Peeked(path, copy)
        });
    }

    pub fn peeked(&mut self, path: PathBuf, copy: Option<PathBuf>) {
        let Some(copy) = copy else { return };
        match &mut self.archives.peek {
            Some(peek) if peek.path == path && peek.copy.is_none() => {
                peek.copy = Some(copy);
                let status = self.status.clone();
                self.refresh_status();
                self.status = status;
            }
            _ => discard(&copy),
        }
    }

    fn tick(&mut self, context: &ComponentContext<Self>) {
        if !std::mem::replace(&mut self.archives.ticking, true) {
            let _task = context.spawn_background(|_| {
                std::thread::sleep(TICK);
                Message::Archive(Msg::Tick)
            });
        }
    }

    fn finish(&mut self, job: Job, context: &ComponentContext<Self>) {
        let Some((work, report, end)) = job.shared.end.lock().unwrap().take() else { return };
        let mut total = job.before;
        absorb(&mut total, report);
        // a password is kept only once it has opened the archive: a question may come before that
        let pending = self.archives.remember.remove(&job.id);
        let end = match end {
            End::Ask(question) if !self.archives.quitting => {
                let pending = pending.filter(|_| !matches!(question, jobs::Question::Password { .. }));
                let (remember, password) = (pending.is_some(), pending.unwrap_or_default());
                self.archives.asked.push_back(Asked { id: job.id, work, before: total, question, password, remember, picks: None });
                return;
            }
            End::Ask(_) => End::Canceled,
            End::Done => {
                if let Some(password) = pending {
                    self.save_password(password);
                }
                End::Done
            }
            // of several archives, say which one failed
            End::Failed(trouble) if job.work.sources().len() > 1 => {
                let name = label_of(&work.sources()[..work.sources().len().min(1)]);
                let named = |what: String| format!("{name}: {what}");
                End::Failed(match trouble {
                    jobs::Trouble::Other(what) => jobs::Trouble::Other(named(what)),
                    jobs::Trouble::Damaged(what) => jobs::Trouble::Damaged(named(what)),
                    jobs::Trouble::Unsupported(what) => jobs::Trouble::Unsupported(named(what)),
                    jobs::Trouble::DiskFull => jobs::Trouble::DiskFull,
                })
            }
            end => end,
        };
        self.conclude(job.id, &job.work, total, end, context);
    }

    fn save_password(&mut self, password: String) {
        let Some(file) = saved_passwords() else { return };
        let mut known = shell::unprotect_lines(&file);
        known.retain(|line| *line != password);
        known.insert(0, password);
        if let Err(error) = shell::protect_lines(&file, &known) {
            self.status = format!("{}: {error}", tr("The password was not saved"));
            self.has_error = true;
            self.archives.unseen |= self.archives.asking_to_close();
        }
    }

    // What the person sees of a request that is over, and what of it they can undo.
    fn conclude(&mut self, id: u64, work: &Work, mut total: Report, end: End, context: &ComponentContext<Self>) {
        if let Work::Open(places, _) = work {
            let again = self.archives.jobs.iter().any(|job| job.id != id && !job.shared.control.canceled() && matches!(&job.work, Work::Open(others, _) if others[0] == places[0]));
            let waiting = self.view == Place::Folder && places[0] == self.path && !again;
            if let Some(index) = total.index.take() {
                self.keep_index(index);
            }
            match end {
                _ if !waiting => {}
                End::Done => self.queue_load(self.path.clone(), context),
                End::Failed(trouble) => self.turn_back(why(trouble), true, context),
                _ => self.turn_back(tr("Canceled").to_owned(), false, context),
            }
            return;
        }
        if let Work::Extract(Extract { then, to: Some(to), .. }) = work
            && *then != Then::Keep
        {
            let made: Vec<PathBuf> = total.made.drain(..).map(|(path, _)| path).collect();
            total.folder = None;
            if matches!(end, End::Done) {
                let done = match then {
                    Then::Edit => made.first().map(|file| {
                        self.archives.opened.lock().unwrap().extend(Opened::read(to, None));
                        shell::open(file)
                    }),
                    Then::Open => made.first().map(|file| shell::open(file)),
                    Then::Run(program) => Some(shell::open(&to.join(program))),
                    _ => Some(clipboard::set_files(&made, false)),
                };
                match done {
                    Some(Err(error)) => {
                        (self.status, self.has_error) = (error, true);
                        self.archives.unseen |= self.archives.asking_to_close();
                    }
                    Some(Ok(())) if *then == Then::Clip => self.status = format!("{} {}", tr("Copied:"), label_of(&made)),
                    _ => {}
                }
                if total.problems.is_empty() {
                    return;
                }
            }
        }
        if let Work::Edit(edit) = work {
            self.edited(edit, &total, &end, context);
        }
        let touched = !self.acts_inside() && total.made.iter().map(|(path, _)| path.clone()).chain(total.folder.clone()).chain(work.sources().iter().cloned()).any(|path| path.parent() == Some(&self.path) || path == self.path);
        let Some(mut outcome) = outcome_of(work, total, end) else {
            if touched && self.view == Place::Folder {
                self.queue_load(self.path.clone(), context);
            }
            return;
        };
        if outcome.report.undoable() {
            outcome.undo = Some(id);
            self.record(Undo::Extracted(id, outcome.report.made.clone()));
        }
        if touched && self.view == Place::Folder {
            // selected only when the person has not moved on meanwhile
            // nor under a name being typed or a question about the selection
            let busy = self.prompt.is_some() || self.menu.is_some() || self.asking.is_some();
            let untouched = !busy && (self.selected.is_empty() || self.selected.iter().eq(work.sources().iter()) || work.sources().iter().all(|source| self.selected.contains(source)));
            if untouched && !outcome.report.made.is_empty() {
                self.selected = outcome.report.made.iter().map(|(path, _)| path.clone()).filter(|path| path.parent() == Some(&self.path)).collect();
            }
            self.queue_load(self.path.clone(), context);
        }
        if let (Work::Extract(extract), Some(folder)) = (work, outcome.report.folder.clone())
            && extract.open_after
            && !outcome.sticky
        {
            self.update(Message::OpenFolder(folder), context);
        }
        outcome.at = Instant::now();
        self.archives.unseen |= outcome.sticky && self.archives.asking_to_close();
        // a problem already on screen is not replaced by good news
        if self.archives.outcome.as_ref().is_none_or(|shown| !shown.sticky || outcome.sticky) {
            self.archives.outcome = Some(outcome);
        }
        shell::flash_if_behind();
    }

    fn on_tick(&mut self, context: &ComponentContext<Self>) {
        self.archives.ticking = false;
        let now = Instant::now();
        for job in &mut self.archives.jobs {
            let done = job.shared.control.done();
            (job.speed, job.seen) = sample(job.speed, job.seen, done, now);
        }
        let mut index = 0;
        while index < self.archives.jobs.len() {
            if self.archives.jobs[index].shared.end.lock().unwrap().is_some() {
                let job = self.archives.jobs.remove(index);
                self.finish(job, context);
            } else {
                index += 1;
            }
        }
        if shell::close_requested() && self.archives.busy() && !matches!(self.archives.dialog, Some(Dialog::Close)) {
            if let Some(Dialog::Asked(asked)) = self.archives.dialog.take() {
                self.archives.asked.push_front(*asked);
            }
            self.archives.unseen = false;
            self.open_dialog(Dialog::Close, context);
        }
        if !self.archives.busy() && self.converting.is_none() && self.archives.must_stay() {
            shell::stay_open();
            self.archives.dialog = None;
        }
        // with nothing running, closing just drops the question
        if shell::close_requested() && !self.archives.busy() && self.converting.is_none() {
            self.archives.dialog = None;
            self.archives.asked.clear();
        }
        // an error from the conversion can have kept the window open under the question
        if !self.archives.busy() && self.converting.is_none() && self.archives.asking_to_close() {
            self.archives.dialog = None;
        }
        if self.archives.dialog.is_none() && let Some(asked) = self.archives.asked.pop_front() {
            self.open_dialog(Dialog::Asked(Box::new(asked)), context);
        }
        let waiting = self.archives.dialog.is_some() || !self.archives.asked.is_empty();
        let report = !self.archives.quitting && (waiting || self.archives.outcome.as_ref().is_some_and(|outcome| outcome.sticky));
        if self.archives.hidden && report {
            self.archives.hidden = false;
            shell::show_window(true);
        }
        if !self.archives.busy() && !waiting && self.converting.is_none() {
            // a close asked for while the last job was ending has nothing left to wait for
            let closing = shell::close_requested();
            shell::guard_close(false);
            if self.archives.hidden || closing {
                shell::close_window();
                return;
            }
        }
        if self.archives.outcome.as_ref().is_some_and(|outcome| !outcome.sticky && outcome.at.elapsed() > RESULT_STAYS) {
            self.archives.outcome = None;
        }
        if !self.archives.jobs.is_empty() || waiting || self.archives.outcome.as_ref().is_some_and(|outcome| !outcome.sticky) {
            self.tick(context);
        }
    }

    pub fn archive_message(&mut self, message: Msg, context: &ComponentContext<Self>) {
        // the keys reach here where the menu entries are disabled
        if self.view == Place::RecycleBin && matches!(message, Msg::Here(_) | Msg::Test | Msg::ToDialog | Msg::Quick | Msg::CompressDialog) {
            return;
        }
        match message {
            Msg::Found(left) => self.archives.opened.lock().unwrap().extend(left),
            Msg::Saved(file, there) => {
                self.archives.watching = false;
                // asked about while its archive changes, the answer would be about a copy or a name that no longer holds
                let archive = self.with_opened(&file, |opened| opened.origin.archive.clone());
                let changing = self.archives.jobs.iter().any(|job| matches!(&job.work, Work::Edit(edit) if Some(&edit.archive) == archive.as_ref()));
                let busy = changing || self.archives.dialog.is_some() || self.archives.hidden || !self.archives.asked.is_empty() || self.prompt.is_some() || self.menu.is_some() || self.asking.is_some() || self.editing_address;
                if !busy {
                    self.open_dialog(Dialog::Saved(file, there), context);
                    self.archives.offered = Some(Instant::now());
                    shell::flash_if_behind();
                }
            }
            Msg::Apart(file, safe, result) => match result {
                Ok(saved) => {
                    self.with_opened(&file, |opened| safe.map(|safe| opened.kept(safe)));
                    self.status = format!("{} {}", tr("Saved:"), saved.display());
                    self.has_error = false;
                }
                Err(error) => {
                    // it stays where it is, and is offered again the next time it is saved
                    self.status = format!("{}: {error} · {}", tr("The copy was not saved"), file.display());
                    self.has_error = true;
                }
            },
            Msg::Here(folder) if self.acts_inside() => {
                if let Some((index, only)) = self.chosen_inside() {
                    let work = Extract { to: index.disk.parent().map(Path::to_path_buf), only: Some(only), page: index.page, ..Extract::here(vec![index.file.clone()], folder) };
                    self.submit(Work::Extract(work), Report::default(), context);
                }
            }
            Msg::Test if self.acts_inside() => {
                if let Some(file) = self.here().map(|index| index.file.clone()) {
                    self.submit(Work::Test(vec![file]), Report::default(), context);
                }
            }
            Msg::ToDialog if self.acts_inside() => {
                if let Some((index, only)) = self.chosen_inside() {
                    let to = index.disk.parent().map(|folder| folder.to_string_lossy().into_owned()).unwrap_or_default();
                    let dialog = ExtractTo { to, own: true, open: false, recycle: false, recent: settings::load().extract_to, archives: vec![index.file.clone()], only: Some(only), page: index.page };
                    self.open_dialog(Dialog::ExtractTo(dialog), context);
                }
            }
            Msg::Browse => {
                if let [path] = &self.chosen()[..] {
                    self.navigate(path.clone(), context);
                }
            }
            Msg::Names(at) => {
                let Some((_, page)) = at.and_then(|at| PAGES.get(at)) else { return };
                let Some(index) = self.here().filter(|index| index.page != *page).cloned() else { return };
                match page {
                    Some(page) => self.archives.pages.insert(index.disk.clone(), *page),
                    None => self.archives.pages.remove(&index.disk),
                };
                // the folders inside may be called something else now
                self.archives.indexes.retain(|known| known.disk != index.disk);
                self.load_path(index.disk.clone(), context);
            }
            Msg::Here(folder) => {
                let archives = self.chosen_archives();
                if !archives.is_empty() {
                    self.submit(Work::Extract(Extract::here(archives, folder)), Report::default(), context);
                }
            }
            Msg::Test => {
                let archives = self.chosen_archives();
                if !archives.is_empty() {
                    self.submit(Work::Test(archives), Report::default(), context);
                }
            }
            Msg::ToDialog => {
                let archives = self.chosen_archives();
                if !archives.is_empty() {
                    let recent = settings::load().extract_to;
                    let dialog = ExtractTo { to: self.path.to_string_lossy().into_owned(), own: true, open: false, recycle: false, recent, archives, only: None, page: None };
                    self.open_dialog(Dialog::ExtractTo(dialog), context);
                }
            }
            Msg::Quick => {
                let sources = self.chosen();
                if sources.is_empty() {
                    return;
                }
                let name = match &sources[..] {
                    [one] => jobs::own_name(one),
                    _ => self.path.file_name().map_or_else(|| "archive".to_owned(), |name| name.to_string_lossy().into_owned()),
                };
                let work = Compress { sources, folder: self.path.clone(), name, kind: Kind::Zip, level: Level::Normal, password: None, hide_names: false, part: None, each: false, recycle_originals: false };
                self.submit(Work::Compress(work), Report::default(), context);
            }
            Msg::CompressDialog => {
                let sources = self.chosen();
                if sources.is_empty() {
                    return;
                }
                let name = match &sources[..] {
                    [one] => jobs::own_name(one),
                    _ => self.path.file_name().map_or_else(|| "archive".to_owned(), |name| name.to_string_lossy().into_owned()),
                };
                let saved = settings::load();
                let kind = KINDS.iter().position(|(label, _)| *label == saved.compress_format).unwrap_or(0);
                let level = LEVELS.iter().position(|(label, _)| *label == saved.compress_level).unwrap_or(1);
                self.archives.next += 1;
                let sizing = self.archives.next;
                let counted = sources.clone();
                let counting = Arc::new(Control::default());
                let control = counting.clone();
                let _task = context.spawn_background(move |_| {
                    let items = winarchy_archive::create::gather(&counted, &control).ok();
                    Message::Archive(Msg::Sized(sizing, items.map(|items| (items.files, items.bytes))))
                });
                let dialog = CompressTo { sources, folder: self.path.clone(), name, kind, level, password: String::new(), repeat: String::new(), show: false, hide_names: false, part: 0, each: false, recycle: false, more: false, into: false, size: None, sizing, _counting: CancelOnDrop(counting) };
                self.open_dialog(Dialog::Compress(dialog), context);
            }
            Msg::Sized(sizing, size) => {
                if let Some(Dialog::Compress(dialog)) = &mut self.archives.dialog
                    && dialog.sizing == sizing
                {
                    dialog.size = Some(size);
                }
            }
            Msg::Forget => {
                self.archives.passwords.clear();
                let gone = saved_passwords().map_or(Ok(()), std::fs::remove_file);
                let failed = gone.err().filter(|error| error.kind() != std::io::ErrorKind::NotFound);
                self.has_error = failed.is_some();
                self.status = failed.map_or_else(|| tr("Saved passwords forgotten").to_owned(), |error| format!("{}: {error}", tr("The saved passwords were not deleted")));
            }
            Msg::Tick => self.on_tick(context),
            Msg::Pause(id) => {
                if let Some(job) = self.archives.jobs.iter_mut().find(|job| job.id == id) {
                    job.paused = !job.paused;
                    job.shared.control.set_paused(job.paused);
                    job.speed = 0.0;
                    job.seen = (job.shared.control.done(), Instant::now());
                }
            }
            Msg::Cancel(id) => {
                if let Some(job) = self.archives.jobs.iter().find(|job| job.id == id) {
                    job.shared.control.cancel();
                }
            }
            Msg::StartNow(id) => {
                if let Some(job) = self.archives.jobs.iter().find(|job| job.id == id) {
                    job.shared.start_now.store(true, Ordering::Relaxed);
                }
            }
            Msg::ToggleQueue => self.archives.queue_open = !self.archives.queue_open,
            Msg::OpenResult => {
                if let Some(outcome) = self.archives.outcome.take()
                    && let Some(folder) = outcome.report.folder
                {
                    if folder == self.path {
                        self.selected = outcome.report.made.into_iter().map(|(path, _)| path).collect();
                        self.refresh_status();
                    } else {
                        self.update(Message::OpenFolder(folder), context);
                    }
                }
            }
            Msg::UndoResult => {
                if let Some(id) = self.archives.outcome.as_ref().and_then(|outcome| outcome.undo)
                    && !(self.deleting || self.transferring)
                    && let Some(at) = self.undo.iter().position(|undo| matches!(undo, Undo::Extracted(job, _) if *job == id))
                {
                    // this job's own entry, whatever was done after it
                    let entry = self.undo.remove(at);
                    self.undo.push(entry);
                    self.archives.outcome = None;
                    self.update(Message::Undo, context);
                }
            }
            Msg::Details => {
                if let Some(outcome) = &self.archives.outcome {
                    let problems = outcome.report.problems.clone();
                    self.open_dialog(Dialog::Details(problems), context);
                }
            }
            Msg::DismissResult => self.archives.outcome = None,
            Msg::Text(field, value) => match (&mut self.archives.dialog, field) {
                (Some(Dialog::ExtractTo(dialog)), Field::Destination) => dialog.to = value,
                (Some(Dialog::Compress(dialog)), Field::Name) => dialog.name = value,
                (Some(Dialog::Compress(dialog)), Field::Password) => dialog.password = value,
                (Some(Dialog::Compress(dialog)), Field::Repeat) => dialog.repeat = value,
                (Some(Dialog::Asked(dialog)), Field::Password) => dialog.password = value,
                _ => {}
            },
            Msg::Flag(flag, on) => match (&mut self.archives.dialog, flag) {
                (Some(Dialog::ExtractTo(dialog)), Flag::OwnFolder) => dialog.own = on,
                (Some(Dialog::ExtractTo(dialog)), Flag::OpenAfter) => dialog.open = on,
                (Some(Dialog::ExtractTo(dialog)), Flag::Recycle) => dialog.recycle = on,
                (Some(Dialog::Compress(dialog)), Flag::Show) => dialog.show = on,
                (Some(Dialog::Compress(dialog)), Flag::HideNames) => dialog.hide_names = on,
                (Some(Dialog::Compress(dialog)), Flag::Each) => dialog.each = on,
                (Some(Dialog::Compress(dialog)), Flag::Recycle) => dialog.recycle = on,
                (Some(Dialog::Compress(dialog)), Flag::More) => dialog.more = on,
                (Some(Dialog::Compress(dialog)), Flag::Into) => dialog.into = on,
                (Some(Dialog::Asked(dialog)), Flag::Remember) => dialog.remember = on,
                (Some(Dialog::Asked(dialog)), Flag::OneByOne) => {
                    dialog.picks = match &dialog.question {
                        Question::Conflicts { taken, .. } if on => Some(vec![2; taken.len()]),
                        _ => None,
                    };
                }
                _ => {}
            },
            Msg::Pick(pick, Some(index)) => match (&mut self.archives.dialog, pick) {
                (Some(Dialog::Compress(dialog)), Pick::Format) => dialog.kind = index,
                (Some(Dialog::Compress(dialog)), Pick::Level) => dialog.level = index,
                (Some(Dialog::Compress(dialog)), Pick::Part) => dialog.part = index,
                (Some(Dialog::Asked(dialog)), Pick::Name(row)) => {
                    if let Some(slot) = dialog.picks.as_mut().and_then(|picks| picks.get_mut(row)) {
                        *slot = index;
                    }
                }
                _ => {}
            },
            Msg::Pick(_, None) => {}
            Msg::Recent(path) => {
                if let Some(Dialog::ExtractTo(dialog)) = &mut self.archives.dialog {
                    dialog.to = path.to_string_lossy().into_owned();
                }
            }
            // a key or a click meant for what was there before the question came up
            Msg::Accept(_) if matches!(self.archives.dialog, Some(Dialog::Saved(..))) && self.archives.offered.is_some_and(|at| at.elapsed() < OFFER_SETTLES) => {}
            Msg::Accept(choice) => self.accept(choice, context),
            Msg::Dismiss => {
                match self.archives.dialog.take() {
                    Some(Dialog::Close) => {
                        shell::stay_open();
                        // going back also takes back the earlier try the conversion counted
                        if let Some(converting) = &mut self.converting {
                            converting.close_asked = false;
                        }
                    }
                    Some(Dialog::Saved(file, _)) => {
                        self.with_opened(&file, Opened::declined);
                        self.status = format!("{} {}", tr("The changed copy stays in:"), file.display());
                        self.has_error = false;
                    }
                    // what had already come out is still reported and can be undone
                    Some(Dialog::Asked(asked)) if !asked.before.made.is_empty() || matches!(asked.work, Work::Open(..)) => {
                        let asked = *asked;
                        self.conclude(asked.id, &asked.work, asked.before, End::Canceled, context);
                    }
                    _ => {}
                }
                self.tick(context);
            }
        }
        if self.archives.dialog.is_none() {
            self.watch_opened(context);
        }
    }

    fn open_dialog(&mut self, dialog: Dialog, context: &ComponentContext<Self>) {
        self.close_menu();
        self.archives.dialog = Some(dialog);
        schedule_focus(context);
    }

    /// Puts focus on the dialog's first control, or on Cancel when `back` or when it has no field.
    pub fn focus_dialog(&self, back: bool, context: &ComponentContext<Self>) {
        // a reference to a control that is not on screen says so instead of taking focus
        if back || !self.dialog_ref.request_focus() && !self.password_ref.request_focus() {
            // on a busy machine the delay can end before the dialog is drawn
            if !self.cancel_ref.request_focus() && self.archive_dialog() {
                schedule_focus(context);
            }
        }
    }

    /// Enter and the dialog's main button.
    fn accept(&mut self, choice: Choice, context: &ComponentContext<Self>) {
        let Some(dialog) = self.archives.dialog.take() else { return };
        match dialog {
            Dialog::ExtractTo(dialog) => {
                let to = PathBuf::from(dialog.to.trim());
                if !to.is_absolute() || !to.is_dir() && std::fs::create_dir_all(&to).is_err() {
                    self.status = tr("That destination cannot be used").to_owned();
                    self.has_error = true;
                    self.archives.dialog = Some(Dialog::ExtractTo(dialog));
                    return;
                }
                let recent = to.clone();
                self.store(move |saved| {
                    saved.extract_to.retain(|path| *path != recent);
                    saved.extract_to.insert(0, recent);
                    saved.extract_to.truncate(4);
                });
                let mut work = Extract::here(dialog.archives, if dialog.own { Folder::Own } else { Folder::Loose });
                work.to = Some(to);
                work.open_after = dialog.open;
                work.recycle_after = dialog.recycle;
                (work.only, work.page) = (dialog.only, dialog.page);
                self.submit(Work::Extract(work), Report::default(), context);
            }
            Dialog::Compress(dialog) => {
                let (label, kind) = KINDS[dialog.kind.min(KINDS.len() - 1)];
                let (level_label, level) = LEVELS[dialog.level.min(LEVELS.len() - 1)];
                let locked = matches!(kind, Kind::Zip | Kind::SevenZ);
                let name = dialog.name.trim().to_owned();
                if !dialog.each && winarchy_archive::names::component(&name) != name || locked && !(dialog.into && dialog.there().is_some()) && !dialog.password.is_empty() && dialog.password != dialog.repeat && !dialog.show {
                    self.archives.dialog = Some(Dialog::Compress(dialog));
                    return;
                }
                self.store(move |saved| {
                    saved.compress_format = label.to_owned();
                    saved.compress_level = level_label.to_owned();
                });
                if dialog.into && let Some(archive) = dialog.there() {
                    let edit = Edit { level, ..Edit::new(archive, PathBuf::new(), Change::Add { sources: dialog.sources.clone(), recycle: dialog.recycle }) };
                    if !self.edit_archive(Some(edit), context) {
                        self.archives.dialog = Some(Dialog::Compress(dialog));
                    }
                    return;
                }
                let password = Some(dialog.password).filter(|password| locked && !password.is_empty());
                let hide_names = kind == Kind::SevenZ && password.is_some() && dialog.hide_names;
                let recycle_originals = dialog.recycle && shell::has_recycle_bin(&dialog.folder);
                let work = Compress { sources: dialog.sources, folder: dialog.folder, name, kind, level, password, hide_names, part: PARTS[dialog.part.min(PARTS.len() - 1)].1, each: dialog.each, recycle_originals };
                self.submit(Work::Compress(work), Report::default(), context);
            }
            Dialog::Asked(asked) => {
                let mut asked = *asked;
                match (&asked.question, &mut asked.work) {
                    (Question::Password { .. }, _) => {
                        if asked.password.is_empty() {
                            self.archives.dialog = Some(Dialog::Asked(Box::new(asked)));
                            return;
                        }
                        self.archives.passwords.retain(|known| *known != asked.password);
                        self.archives.passwords.insert(0, asked.password.clone());
                    }
                    (Question::Suspicious { .. }, Work::Extract(extract)) => extract.trusted = true,
                    (Question::Damaged { .. }, Work::Extract(extract)) => extract.salvage = true,
                    (Question::Repacks { .. }, Work::Edit(edit)) => edit.slow = true,
                    (Question::Conflicts { taken, .. }, work) => {
                        let conflict = |index: usize| [Conflict::Replace, Conflict::Skip, Conflict::KeepBoth][index.min(2)];
                        let all = Some(match choice {
                            Choice::Replace => Conflict::Replace,
                            Choice::Skip => Conflict::Skip,
                            _ => Conflict::KeepBoth,
                        });
                        let choices = match &asked.picks {
                            Some(picks) if choice == Choice::Main => taken.iter().map(|taken| taken.path.clone()).zip(picks.iter().map(|&pick| conflict(pick))).collect(),
                            _ => HashMap::new(),
                        };
                        match work {
                            Work::Extract(extract) => (extract.conflict, extract.choices) = (all, choices),
                            Work::Edit(edit) => (edit.conflict, edit.choices) = (all, choices),
                            _ => {}
                        }
                    }
                    _ => {}
                }
                if asked.remember && !asked.password.is_empty() {
                    // the job about to be submitted takes the next number
                    self.archives.remember.insert(self.archives.next + 1, asked.password);
                }
                self.submit(asked.work, asked.before, context);
            }
            Dialog::Program(path) => {
                if choice == Choice::OnlyThis {
                    let name = path.file_name().map(PathBuf::from).unwrap_or_default();
                    self.unpack_one(&path, Then::Run(name), context);
                } else if let Some(inner) = self.here().map(|index| index.interior(&path).to_path_buf()) {
                    self.unpack_copy(Only::default(), Then::Run(inner), context);
                }
            }
            Dialog::Saved(file, there) => {
                let Some(origin) = self.with_opened(&file, |opened| {
                    opened.settle();
                    opened.origin.clone()
                }) else {
                    return;
                };
                if there && choice == Choice::Main {
                    let into = origin.name.parent().map(Path::to_path_buf).unwrap_or_default();
                    let edit = Edit { page: origin.page, ..Edit::new(origin.archive, into, Change::Update { copy: file, name: origin.name, was: origin.was }) };
                    self.edit_archive(Some(edit), context);
                } else {
                    self.save_apart(file, context);
                }
            }
            Dialog::Close => {
                if choice == Choice::CancelAll {
                    for job in &self.archives.jobs {
                        job.shared.control.cancel();
                    }
                    self.archives.asked.clear();
                    self.archives.quitting = true;
                    if let Some(converting) = &self.converting {
                        converting.progress.cancel.store(true, Ordering::Relaxed);
                    }
                } else {
                    // a paused job behind a hidden window could never be resumed
                    for job in &mut self.archives.jobs {
                        job.paused = false;
                        job.shared.control.set_paused(false);
                    }
                }
                shell::stay_open();
                self.archives.hidden = true;
                shell::show_window(false);
                self.tick(context);
            }
            Dialog::Details(_) => {}
        }
    }

    pub fn convert_tick(&self, context: &ComponentContext<Self>) {
        let _task = context.spawn_background(|_| {
            std::thread::sleep(TICK);
            Message::ConvertTick
        });
    }

    pub fn convert_strip(&self, context: &ViewContext<Self>) -> Option<View> {
        let converting = self.converting.as_ref()?;
        let theme = self.theme.as_ref();
        let permille = converting.progress.permille.load(Ordering::Relaxed);
        let done = converting.progress.file.load(Ordering::Relaxed);
        let mut detail = format!("{} / {}", done + 1, converting.total);
        if permille > 0 {
            detail.push_str(&format!(" · {} %", permille / 10));
        }
        if converting.close_asked {
            detail = tr("Still converting. Close again to cancel and exit.").to_owned();
        }
        let bar = ProgressBar::new().minimum(0.0).maximum(1000.0).value(f64::from(permille)).is_indeterminate(permille == 0);
        let cancel = Button::new().automation_name(tr("Cancel")).on_click(context.message(Message::CancelConvert)).content(text(tr("Cancel"), None));
        Some(strip_row(text(tr("Converting…"), theme.map(Theme::foreground)), caption(&detail, theme.map(Theme::muted)), vec![cancel], Some(bar.into())))
    }

    /// The strip at the foot of the window, when there is something to show.
    pub fn archive_strip(&self, context: &ViewContext<Self>) -> Option<View> {
        let theme = self.theme.as_ref();
        let foreground = theme.map(Theme::foreground);
        let muted = theme.map(Theme::muted);
        let narrow = self.window_width < COMPACT_BELOW;
        let button = |label: &'static str, message: Msg| -> View {
            Button::new().automation_name(tr(label)).on_click(context.message(Message::Archive(message))).content(text(tr(label), None))
        };
        let mut rows: Vec<KeyedView> = Vec::new();
        let active = self.archives.jobs.iter().rposition(|job| !job.shared.waiting.load(Ordering::Relaxed)).unwrap_or(0);
        if let Some(job) = self.archives.jobs.get(active).filter(|job| job.started.elapsed() >= SHOW_AFTER) {
            let shared = &job.shared;
            let waiting = shared.waiting.load(Ordering::Relaxed);
            let total = shared.total.load(Ordering::Relaxed);
            let done = shared.control.done().saturating_sub(shared.base.load(Ordering::Relaxed));
            let share = (total > 0).then(|| (done.min(total) as f64 / total as f64) * 100.0);
            let item = shared.item.lock().unwrap().clone();
            let name = if item.is_empty() { label_of(job.work.sources()) } else { item };
            let mut state = format!("{} {name}", verb(&job.work));
            if waiting {
                state = format!("{} · {name}", tr("Waiting for another window"));
            } else if job.paused {
                state.push_str(&format!(" · {}", tr("Paused")));
            }
            let mut detail = share.map_or_else(|| bytes(done), |share| format!("{share:.0} %"));
            if !narrow && !waiting && !job.paused && job.speed > 0.0 {
                detail.push_str(&format!(" · {}/s", bytes(job.speed as u64)));
                if total > done {
                    detail.push_str(&format!(" · {}", remaining((total - done) as f64 / job.speed)));
                }
            }
            let bar = ProgressBar::new().minimum(0.0).maximum(100.0).value(share.unwrap_or(0.0)).is_indeterminate(share.is_none() && !waiting && !job.paused).show_paused(job.paused);
            let id = job.id;
            let mut buttons: Vec<View> = Vec::new();
            if waiting {
                buttons.push(button("Start now", Msg::StartNow(id)));
            } else if !narrow {
                buttons.push(button(if job.paused { "Resume" } else { "Pause" }, Msg::Pause(id)));
            }
            buttons.push(button("Cancel", Msg::Cancel(id)));
            let queued = self.archives.jobs.len() - 1;
            if queued > 0 {
                let label = format!("{queued} {}", tr("waiting"));
                buttons.push(Button::new().style(ButtonStyle::Subtle).automation_name(label.clone()).on_click(context.message(Message::Archive(Msg::ToggleQueue))).content(text(&label, muted)));
            }
            rows.push(KeyedView::new(0usize, strip_row(text(&state, foreground), caption(&detail, muted), buttons, Some(bar.into()))));
            if self.archives.queue_open {
                for (index, other) in self.archives.jobs.iter().enumerate().filter(|&(index, _)| index != active) {
                    let line = text(&format!("{} {}", verb(&other.work), label_of(other.work.sources())), muted);
                    let buttons = vec![button("Start now", Msg::StartNow(other.id)), button("Cancel", Msg::Cancel(other.id))];
                    rows.push(KeyedView::new(1 + index, strip_row(line, caption("", None), buttons, None)));
                }
            }
        }
        if self.view == Place::Folder && let Some(index) = self.here() {
            let format = match index.format {
                Format::Zip => "ZIP",
                Format::SevenZ => "7Z",
                Format::Rar => "RAR",
                Format::Tar(_) => "TAR",
                Format::Single(_) => tr("Compressed file"),
            };
            let mut line = format!("{format} · {} {}", index.files, tr(if index.files == 1 { "file" } else { "files" }));
            if index.bytes > 0 {
                line.push_str(&format!(" · {}", bytes(index.bytes)));
            }
            if index.encrypted {
                line.push_str(&format!(" · {}", tr("With password")));
            }
            if index.left_out > 0 {
                line.push_str(&format!(" · {} {}", index.left_out, tr("not shown: links or unusable names")));
            }
            let mut buttons = vec![button("Extract here", Msg::Here(Folder::Smart))];
            if index.guessed_names {
                let current = PAGES.iter().position(|(_, page)| *page == index.page).unwrap_or(0);
                let names = ComboBox::new().automation_name(tr("Language of the names")).items_source(PAGES.iter().map(|(label, _)| tr(label).to_owned()).collect::<Vec<_>>()).selected_index(current).on_selection_changed(context.callback(|at| Message::Archive(Msg::Names(at))));
                buttons.insert(0, names.into());
            }
            let comment = index.comment.lines().find(|line| !line.trim().is_empty()).unwrap_or_default().trim();
            rows.insert(0, KeyedView::new(2000usize, strip_row(wrapped_text(&line, foreground, 2), caption(comment, muted), buttons, None)));
        }
        if let Some(outcome) = &self.archives.outcome {
            let mut buttons: Vec<View> = Vec::new();
            if outcome.report.folder.is_some() && !outcome.report.made.is_empty() {
                buttons.push(button("Open", Msg::OpenResult));
            }
            if outcome.undo.is_some() {
                buttons.push(button("Undo", Msg::UndoResult));
            }
            if !outcome.report.problems.is_empty() {
                buttons.push(button("Show details", Msg::Details));
            }
            buttons.push(button("Close", Msg::DismissResult));
            let color = if outcome.sticky { theme.map(Theme::urgent) } else { foreground };
            rows.push(KeyedView::new(1000usize, strip_row(wrapped_text(&outcome.heading, color, 2), caption("", None), buttons, None)));
        }
        (!rows.is_empty()).then(|| StackPanel::new().spacing(ROW_GAP).keyed_children(rows))
    }

    /// The dialog that is open, if any.
    pub fn archive_dialog_view(&self, context: &ViewContext<Self>) -> Option<View> {
        let dialog = self.archives.dialog.as_ref()?;
        let theme = self.theme.as_ref();
        let foreground = theme.map(Theme::foreground);
        let muted = theme.map(Theme::muted);
        let send = |message: Msg| context.message(Message::Archive(message));
        let action = |label: &str, choice: Choice, accent: bool| -> View {
            let button = Button::new().automation_id(DIALOG_ID).automation_name(label).on_click(send(Msg::Accept(choice)));
            let button = if accent { button.style(ButtonStyle::Accent) } else { button };
            button.content(text(label, None))
        };
        let cancel = |label: &str| -> View {
            Button::new().element_ref(&self.cancel_ref).automation_id(DIALOG_ID).automation_name(label).on_click(send(Msg::Dismiss)).content(text(label, foreground))
        };
        let check = |label: &str, on: bool, flag: Flag| -> View {
            CheckBox::new().automation_id(DIALOG_ID).automation_name(label).is_checked(on).on_is_checked_changed(context.callback(move |on| Message::Archive(Msg::Flag(flag, on)))).content(text(label, foreground))
        };
        let field = |label: &str, value: &str, which: Field, first: bool| -> View {
            let input = TextBox::new().automation_id(DIALOG_ID).automation_name(label).text(value).on_text_changed(context.callback(move |value| Message::Archive(Msg::Text(which, value))));
            let input = if first { input.element_ref(&self.dialog_ref) } else { input };
            StackPanel::new().spacing(TIGHT_GAP).children((caption(label, muted), input))
        };
        let secret = |label: &str, value: &str, which: Field, show: bool, first: bool| -> View {
            if show {
                return field(label, value, which, first);
            }
            let input = PasswordBox::new().automation_id(DIALOG_ID).automation_name(label).password(value).on_password_changed(context.callback(move |value| Message::Archive(Msg::Text(which, value))));
            let input = if first { input.element_ref(&self.password_ref) } else { input };
            StackPanel::new().spacing(TIGHT_GAP).children((caption(label, muted), input))
        };
        let choose = |label: &str, options: Vec<String>, current: usize, pick: Pick| -> View {
            let list = ComboBox::new().automation_id(DIALOG_ID).automation_name(label).items_source(options).selected_index(current).on_selection_changed(context.callback(move |index| Message::Archive(Msg::Pick(pick, index))));
            StackPanel::new().spacing(TIGHT_GAP).children((caption(label, muted), list))
        };
        let note = |value: String| -> View { wrapped_text(&value, foreground, DIALOG_LINES).into() };

        let (heading, mut body, buttons): (String, Vec<View>, Vec<View>) = match dialog {
            Dialog::ExtractTo(dialog) => {
                let mut body = vec![note(label_of(&dialog.archives)), field(tr("Destination folder"), &dialog.to, Field::Destination, true)];
                body.extend(dialog.recent.iter().map(|path| {
                    let label = path.to_string_lossy().into_owned();
                    Button::new().automation_id(DIALOG_ID).style(ButtonStyle::Subtle).automation_name(label.clone()).on_click(send(Msg::Recent(path.clone()))).content(caption(&label, muted))
                }));
                body.push(check(tr("In a folder of its own"), dialog.own, Flag::OwnFolder));
                body.push(check(tr("Open the folder when done"), dialog.open, Flag::OpenAfter));
                if dialog.only.is_none() {
                    body.push(check(tr("Send the archive to the Recycle Bin if nothing fails"), dialog.recycle, Flag::Recycle));
                }
                (tr("Extract to").to_owned(), body, vec![cancel(tr("Cancel")), action(tr("Extract"), Choice::Main, true)])
            }
            Dialog::Compress(dialog) => {
                let kind = KINDS[dialog.kind.min(KINDS.len() - 1)].1;
                let there = dialog.there().is_some();
                let locked = matches!(kind, Kind::Zip | Kind::SevenZ) && !(there && dialog.into);
                let counted = dialog.size.map_or_else(|| tr("Counting…").to_owned(), |size| size.map_or_else(|| tr("Size unknown").to_owned(), |(files, size)| format!("{files} {} · {}", tr(if files == 1 { "file" } else { "files" }), bytes(size))));
                let mut body = vec![note(format!("{} · {counted}", label_of(&dialog.sources)))];
                if !dialog.each {
                    body.push(field(tr("Name"), &dialog.name, Field::Name, true));
                    if winarchy_archive::names::component(dialog.name.trim()) != dialog.name.trim() {
                        body.push(wrapped_text(tr("That name cannot be used"), theme.map(Theme::urgent), 1).into());
                    }
                }
                if there {
                    body.push(check(tr("Add to the one that is already there"), dialog.into, Flag::Into));
                }
                body.push(choose(tr("Format"), KINDS.iter().map(|(label, _)| (*label).to_owned()).collect(), dialog.kind, Pick::Format));
                body.push(choose(tr("Level"), LEVELS.iter().map(|(label, _)| tr(label).to_owned()).collect(), dialog.level, Pick::Level));
                if locked {
                    body.push(secret(tr("Password (optional)"), &dialog.password, Field::Password, dialog.show, false));
                    if !dialog.password.is_empty() {
                        if !dialog.show {
                            body.push(secret(tr("Repeat the password"), &dialog.repeat, Field::Repeat, false, false));
                            if !dialog.repeat.is_empty() && dialog.repeat != dialog.password {
                                body.push(wrapped_text(tr("The passwords differ"), theme.map(Theme::urgent), 1).into());
                            }
                        }
                        body.push(check(tr("Show the password"), dialog.show, Flag::Show));
                        if kind == Kind::SevenZ {
                            body.push(check(tr("Hide the file names too"), dialog.hide_names, Flag::HideNames));
                        } else {
                            body.push(note(tr("Windows Explorer cannot open a zip with this password; Files, 7-Zip and WinRAR can").to_owned()));
                        }
                    }
                }
                body.push(check(tr("More options"), dialog.more, Flag::More));
                if dialog.more {
                    body.push(choose(tr("Split in parts"), PARTS.iter().map(|(label, _)| tr(label).to_owned()).collect(), dialog.part, Pick::Part));
                    if dialog.sources.len() > 1 {
                        body.push(check(tr("One archive per item"), dialog.each, Flag::Each));
                    }
                    if shell::has_recycle_bin(&dialog.folder) {
                        body.push(check(tr("Send the originals to the Recycle Bin once checked"), dialog.recycle, Flag::Recycle));
                    }
                }
                (tr("Compress").to_owned(), body, vec![cancel(tr("Cancel")), action(tr("Compress"), Choice::Main, true)])
            }
            Dialog::Asked(asked) => match &asked.question {
                Question::Password { archive, wrong } => {
                    let mut body = vec![note(label_of(std::slice::from_ref(archive)))];
                    if *wrong {
                        body.push(wrapped_text(tr("Wrong password"), theme.map(Theme::urgent), 1).into());
                    }
                    body.push(secret(tr("Password"), &asked.password, Field::Password, false, true));
                    body.push(check(tr("Remember it on this PC"), asked.remember, Flag::Remember));
                    (tr("Password needed").to_owned(), body, vec![cancel(tr("Cancel")), action(tr(if matches!(asked.work, Work::Extract(_)) { "Extract" } else { "Continue" }), Choice::Main, true)])
                }
                Question::Suspicious { archive, files, bytes: size } => {
                    let body = vec![note(format!("{}: {files} {} · {}. {}", label_of(std::slice::from_ref(archive)), tr(if *files == 1 { "file" } else { "files" }), bytes(*size), tr("It expands far more than usual; extract only if you trust it.")))];
                    (tr("Very large contents").to_owned(), body, vec![cancel(tr("Cancel")), action(tr("Extract anyway"), Choice::Main, true)])
                }
                Question::Damaged { archive, why } => {
                    let body = vec![note(format!("{}\n{why}", label_of(std::slice::from_ref(archive))))];
                    (tr("The archive is damaged").to_owned(), body, vec![cancel(tr("Cancel")), action(tr("Extract what can be read"), Choice::Main, true)])
                }
                Question::Repacks { archive, bytes: size } => {
                    let body = vec![note(format!("{}: {} {}. {}", label_of(std::slice::from_ref(archive)), tr("this means packing again"), bytes(*size), tr("It can take a while.")))];
                    (tr("Change the archive?").to_owned(), body, vec![cancel(tr("Cancel")), action(tr("Continue"), Choice::Main, true)])
                }
                Question::Conflicts { archive, taken } => {
                    let mut body = vec![note(format!("{}: {} {}", label_of(std::slice::from_ref(archive)), taken.len(), tr(if taken.len() == 1 { "name is already taken in that folder" } else { "names are already taken in that folder" })))];
                    if taken.len() <= ONE_BY_ONE {
                        body.push(check(tr("Decide one by one"), asked.picks.is_some(), Flag::OneByOne));
                    }
                    let buttons = if let Some(picks) = &asked.picks {
                        let options: Vec<String> = ["Replace", "Skip", "Keep both"].iter().map(|label| tr(label).to_owned()).collect();
                        let rows: Vec<KeyedView> = taken.iter().zip(picks).enumerate().map(|(row, (taken, &pick))| {
                            let old = taken.there.or_else(|| taken.path.symlink_metadata().ok().map(|there| (there.len(), there.modified().ok())));
                            let there = old.map(|(size, modified)| format!("{}, {}", bytes(size), format_time(modified))).unwrap_or_default();
                            let (now, new) = if taken.there.is_some() { (tr("in the archive:"), tr("being added:")) } else { (tr("there now:"), tr("in the archive:")) };
                            let coming = format!("{}, {}", bytes(taken.size), format_time(taken.modified));
                            let heading = format!("{}\n{now} {there}\n{new} {coming}", label_of(std::slice::from_ref(&taken.path)));
                            KeyedView::new(row, choose(&heading, options.clone(), pick, Pick::Name(row)))
                        }).collect();
                        body.push(ScrollViewer::new().max_height(DIALOG_LIST_HEIGHT).content(StackPanel::new().spacing(ROW_GAP).keyed_children(rows)));
                        vec![cancel(tr("Cancel")), action(tr("Continue"), Choice::Main, true)]
                    } else {
                        vec![cancel(tr("Cancel")), action(tr("Skip"), Choice::Skip, false), action(tr("Replace"), Choice::Replace, false), action(tr("Keep both"), Choice::KeepBoth, true)]
                    };
                    (tr("Names already taken").to_owned(), body, buttons)
                }
            },
            Dialog::Program(path) => {
                let body = vec![note(label_of(std::slice::from_ref(path))), note(tr("A program usually needs the files that came with it.").to_owned())];
                (tr("Open a program from the archive").to_owned(), body, vec![cancel(tr("Cancel")), action(tr("Only this file"), Choice::OnlyThis, false), action(tr("Extract all and open"), Choice::Main, true)])
            }
            Dialog::Saved(file, there) => {
                let archive = self.with_opened(file, |opened| opened.origin.archive.clone()).unwrap_or_default();
                let mut body = vec![note(format!("{}\n{} {}", label_of(std::slice::from_ref(file)), tr("It was opened from"), label_of(std::slice::from_ref(&archive))))];
                let mut buttons = vec![cancel(tr("Not now")), action(tr("Save a copy apart"), Choice::Apart, !there)];
                if *there {
                    buttons.push(action(tr("Update in the archive"), Choice::Main, true));
                } else {
                    body.push(note(tr("That archive is no longer there.").to_owned()));
                }
                (tr("The file was changed").to_owned(), body, buttons)
            }
            Dialog::Close => {
                let body = vec![note(tr(match (self.archives.busy(), self.converting.is_some()) {
                    (true, true) => "Archive work and a conversion are still running.",
                    (false, true) => "A conversion is still running.",
                    _ => "Archive work is still running.",
                }).to_owned())];
                (tr("Close Files?").to_owned(), body, vec![cancel(tr("Go back")), action(tr("Cancel and close"), Choice::CancelAll, false), action(tr("Finish in the background"), Choice::Background, true)])
            }
            Dialog::Details(problems) => {
                let mut lines = problems.iter().take(PROBLEMS_SHOWN).cloned().collect::<Vec<_>>().join("\n");
                if problems.len() > PROBLEMS_SHOWN {
                    lines.push_str(&format!("\n… {} {}", problems.len() - PROBLEMS_SHOWN, tr("more")));
                }
                let list = ScrollViewer::new().max_height(DIALOG_LIST_HEIGHT).content(TextBlock::new().text(lines).text_wrapping(TextWrapping::Wrap).font_size(FONT_CAPTION));
                (tr("What was left out").to_owned(), vec![list], vec![cancel(tr("Close"))])
            }
        };
        body.insert(0, title(&heading, foreground).into());
        let room = self.window_width - 2.0 * WINDOW_MARGIN;
        // in a narrow tile three long labels do not fit side by side
        let (direction, side) = if room < DIALOG_WIDE { (Orientation::Vertical, HorizontalAlignment::Stretch) } else { (Orientation::Horizontal, HorizontalAlignment::Right) };
        body.push(StackPanel::new().orientation(direction).spacing(ROW_GAP).horizontal_alignment(side).keyed_children(buttons.into_iter().enumerate().map(|(index, button)| KeyedView::new(index, button))));
        let card = Border::new()
            .width(DIALOG_WIDE.min(room))
            .horizontal_alignment(HorizontalAlignment::Center)
            .vertical_alignment(VerticalAlignment::Center)
            .corner_radius(CornerRadius::uniform(MENU_RADIUS))
            .border_thickness(Thickness::new(DIVIDER, DIVIDER, DIVIDER, DIVIDER))
            .border_brush_optional(muted)
            .background_optional(theme.map(Theme::surface))
            .content(ScrollViewer::new().content(StackPanel::new().spacing(DIALOG_GAP).margin(Thickness::new(DIALOG_PADDING, DIALOG_PADDING, DIALOG_PADDING, DIALOG_PADDING)).keyed_children(body.into_iter().enumerate().map(|(index, view)| KeyedView::new(index, view)))));
        // a click outside is swallowed, not taken as Cancel: what was typed would be lost
        let backdrop = Border::new().opacity(DIALOG_DIM).background_optional(theme.map(Theme::background)).on_pointer_pressed(context.callback(|_: PointerEventInfo| Message::Ignore));
        Some(Grid::new().children((backdrop, card)))
    }
}

fn strip_row(line: impl Into<View>, detail: impl Into<View>, buttons: Vec<View>, bar: Option<View>) -> View {
    let buttons = StackPanel::new()
        .orientation(Orientation::Horizontal)
        .spacing(ROW_GAP)
        .grid_column(1)
        .vertical_alignment(VerticalAlignment::Center)
        .keyed_children(buttons.into_iter().enumerate().map(|(index, button)| KeyedView::new(index, button)));
    let mut lines: Vec<View> = vec![line.into()];
    lines.extend(bar);
    lines.push(detail.into());
    let lines = StackPanel::new().grid_column(0).spacing(TIGHT_GAP).vertical_alignment(VerticalAlignment::Center).keyed_children(lines.into_iter().enumerate().map(|(index, view)| KeyedView::new(index, view)));
    Grid::new().columns([GridLength::STAR, GridLength::Auto]).column_spacing(COLUMN_GAP).children((lines, buttons))
}

#[cfg(test)]
mod speed_tests {
    use super::*;

    #[test]
    fn a_stall_does_not_count_as_slowness() {
        let start = Instant::now();
        let at = |seconds| start + std::time::Duration::from_secs(seconds);
        let (speed, seen) = sample(0.0, (0, start), 100, at(1));
        let (speed, seen) = sample(speed, seen, 100, at(60));
        assert_eq!((speed, seen.0), (100.0, 100));
        // the next burst is timed over the whole wait
        assert_eq!(sample(speed, seen, 690, at(60)).0, 82.0);
        let (speed, seen) = sample(0.0, (0, start), 0, at(600));
        assert_eq!(sample(speed, seen, 100, at(601)).0, 100.0);
    }
}

#[cfg(test)]
mod close_tests {
    use super::*;

    #[test]
    fn keeps_the_window_only_for_what_came_up_under_the_close_question() {
        let mut archives = Archives { dialog: Some(Dialog::Close), ..Default::default() };
        assert!(!archives.must_stay());
        archives.unseen = true;
        assert!(archives.must_stay());
        archives.unseen = false;
        archives.asked.push_back(Asked { id: 1, work: Work::Open(vec!["a.zip".into()], None), before: Report::default(), question: jobs::Question::Password { archive: "a.zip".into(), wrong: false }, password: String::new(), remember: false, picks: None });
        assert!(archives.must_stay());
        archives.dialog = None;
        assert!(!archives.must_stay());
    }
}
