//! What Files shows for archive work: the strip at the foot, the questions, and what each one answers.

use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};
use winarchy_archive::Control;
use winarchy_archive::{Codec, Conflict, create::{Kind, Level}};
use windows_reactor::*;

use crate::jobs::{self, Compress, End, Extract, Folder, Question, Report, Shared, Trouble, Work};
use crate::style::*;
use crate::directory::format_time;
use crate::theme::Theme;
use crate::{Explorer, Message, Place, Undo, caption, i18n::tr, settings, shell, text, title, wrapped_text};

const TICK: Duration = Duration::from_millis(200);
// a job shorter than this never shows a strip that would only flash
const SHOW_AFTER: Duration = Duration::from_millis(300);
const RESULT_STAYS: Duration = Duration::from_secs(8);
const KINDS: [(&str, Kind); 5] = [("zip", Kind::Zip), ("7z", Kind::SevenZ), ("tar.gz", Kind::Tar(Codec::Gz)), ("tar.xz", Kind::Tar(Codec::Xz)), ("tar.zst", Kind::Tar(Codec::Zst))];
const LEVELS: [(&str, Level); 4] = [("Fast", Level::Fast), ("Normal", Level::Normal), ("Maximum", Level::Max), ("Store without compressing", Level::Store)];
// more names than this are decided all together
const ONE_BY_ONE: usize = 100;
const PROBLEMS_SHOWN: usize = 200;

/// Marks the dialog's own controls, so that Tab can be brought back when it leaves them.
pub const DIALOG_ID: &str = "dialog";

#[derive(Clone)]
pub enum Msg {
    Here(Folder),
    ToDialog,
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
    Remember,
    OneByOne,
}

#[derive(Clone, Copy)]
pub enum Pick {
    Format,
    Level,
    Name(usize),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Choice {
    /// The dialog's own action.
    Main,
    Replace,
    Skip,
    KeepBoth,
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
    each: bool,
    recycle: bool,
    more: bool,
    /// Files and bytes, once counted; `Some(None)` when something there cannot be read.
    size: Option<Option<(u64, u64)>>,
    sizing: u64,
    _counting: CancelOnDrop,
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
    Asked(Asked),
    Close,
    Details(Vec<String>),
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
}

fn schedule_focus(context: &ComponentContext<Explorer>) {
    let _task = context.spawn_background(|_| {
        std::thread::sleep(Duration::from_millis(DIALOG_FOCUS_DELAY_MS));
        Message::FocusDialog(false)
    });
}

impl Archives {
    pub fn busy(&self) -> bool {
        !self.jobs.is_empty()
    }
}

/// Whether Files can open it, judged by the name; what it really is gets read from the content.
pub fn is_archive(path: &Path) -> bool {
    let name = path.file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default();
    [".zip", ".7z", ".rar", ".tar", ".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.zst", ".tar.bz2", ".gz", ".xz", ".zst", ".bz2", ".cbz", ".cbr", ".cb7"]
        .iter()
        .any(|end| name.ends_with(end) && name.len() > end.len())
}

pub fn records() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("winarchy").join("extractions"))
}

fn saved_passwords() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("winarchy").join("archive-passwords"))
}

fn recycle(paths: &[PathBuf]) -> bool {
    shell::recycle(paths) == Ok(true)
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
            };
            (heading, false)
        }
        End::Canceled if report.made.is_empty() => return None,
        End::Canceled => (format!("{} · {} {what}", tr("Canceled"), tr("kept")), true),
        End::Failed(trouble) => {
            let why = match trouble {
                Trouble::DiskFull => tr("There is not enough space on the disk").to_owned(),
                Trouble::Damaged(what) => format!("{}: {what}", tr("The archive is damaged")),
                Trouble::Unsupported(what) => format!("{}: {what}", tr("Cannot be done with this archive")),
                Trouble::Other(what) => what,
            };
            (format!("{}: {why}", tr("Archive failed")), true)
        }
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
}

impl Explorer {
    fn chosen(&self) -> Vec<PathBuf> {
        let mut chosen: Vec<PathBuf> = self.selected.iter().cloned().collect();
        chosen.sort();
        chosen
    }

    fn chosen_archives(&self) -> Vec<PathBuf> {
        self.chosen().into_iter().filter(|path| is_archive(path) && path.is_file()).collect()
    }

    /// Whether anything is open that owns the keyboard.
    pub fn archive_dialog(&self) -> bool {
        self.archives.dialog.is_some()
    }

    fn submit(&mut self, work: Work, before: Report, context: &ComponentContext<Self>) {
        // the same request twice, from a double click or a held key, is one job
        if self.archives.jobs.iter().any(|job| job.work == work) {
            return;
        }
        let Some(records) = records() else { return };
        let mut passwords = self.archives.passwords.clone();
        passwords.extend(saved_passwords().map(|file| shell::unprotect_lines(&file)).unwrap_or_default());
        let environment = jobs::Environment { records, passwords, recycle, incomplete: tr("incomplete") };
        self.archives.next += 1;
        let id = self.archives.next;
        let shared = jobs::start(id, work.clone(), environment);
        let now = Instant::now();
        self.archives.jobs.push(Job { id, work, shared, before, started: now, seen: (0, now), speed: 0.0, paused: false });
        self.archives.outcome = None;
        shell::guard_close(true);
        self.tick(context);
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
        }
    }

    // What the person sees of a request that is over, and what of it they can undo.
    fn conclude(&mut self, id: u64, work: &Work, total: Report, end: End, context: &ComponentContext<Self>) {
        let touched = total.made.iter().map(|(path, _)| path.clone()).chain(total.folder.clone()).chain(work.sources().iter().cloned()).any(|path| path.parent() == Some(&self.path) || path == self.path);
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
            let span = now.duration_since(job.seen.1).as_secs_f64();
            if span >= 0.2 {
                let speed = (done.saturating_sub(job.seen.0)) as f64 / span;
                job.speed = if job.speed == 0.0 { speed } else { job.speed * 0.8 + speed * 0.2 };
                job.seen = (done, now);
            }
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
                self.archives.asked.push_front(asked);
            }
            self.open_dialog(Dialog::Close, context);
        }
        // with nothing running, closing just drops the question
        if shell::close_requested() && !self.archives.busy() {
            self.archives.dialog = None;
            self.archives.asked.clear();
        }
        if self.archives.dialog.is_none() && let Some(asked) = self.archives.asked.pop_front() {
            self.open_dialog(Dialog::Asked(asked), context);
        }
        let waiting = self.archives.dialog.is_some() || !self.archives.asked.is_empty();
        let report = !self.archives.quitting && (waiting || self.archives.outcome.as_ref().is_some_and(|outcome| outcome.sticky));
        if self.archives.hidden && report {
            self.archives.hidden = false;
            shell::show_window(true);
        }
        if !self.archives.busy() && !waiting {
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
        if self.archives.busy() || waiting || self.archives.outcome.as_ref().is_some_and(|outcome| !outcome.sticky) {
            self.tick(context);
        }
    }

    pub fn archive_message(&mut self, message: Msg, context: &ComponentContext<Self>) {
        // the keys reach here where the menu entries are disabled
        if self.view == Place::RecycleBin && matches!(message, Msg::Here(_) | Msg::Test | Msg::ToDialog | Msg::Quick | Msg::CompressDialog) {
            return;
        }
        match message {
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
                    let dialog = ExtractTo { to: self.path.to_string_lossy().into_owned(), own: true, open: false, recycle: false, recent, archives };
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
                let work = Compress { sources, folder: self.path.clone(), name, kind: Kind::Zip, level: Level::Normal, password: None, hide_names: false, each: false, recycle_originals: false };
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
                let dialog = CompressTo { sources, folder: self.path.clone(), name, kind, level, password: String::new(), repeat: String::new(), show: false, hide_names: false, each: false, recycle: false, more: false, size: None, sizing, _counting: CancelOnDrop(counting) };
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
                if let Some(file) = saved_passwords() {
                    let _ = std::fs::remove_file(file);
                }
                self.status = tr("Saved passwords forgotten").to_owned();
                self.has_error = false;
            }
            Msg::Tick => self.on_tick(context),
            Msg::Pause(id) => {
                if let Some(job) = self.archives.jobs.iter_mut().find(|job| job.id == id) {
                    job.paused = !job.paused;
                    job.shared.control.set_paused(job.paused);
                    job.speed = 0.0;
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
            Msg::Accept(choice) => self.accept(choice, context),
            Msg::Dismiss => {
                match self.archives.dialog.take() {
                    Some(Dialog::Close) => shell::stay_open(),
                    // what had already come out is still reported and can be undone
                    Some(Dialog::Asked(asked)) if !asked.before.made.is_empty() => {
                        self.conclude(asked.id, &asked.work, asked.before, End::Canceled, context);
                    }
                    _ => {}
                }
                self.tick(context);
            }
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
                self.submit(Work::Extract(work), Report::default(), context);
            }
            Dialog::Compress(dialog) => {
                let (label, kind) = KINDS[dialog.kind.min(KINDS.len() - 1)];
                let (level_label, level) = LEVELS[dialog.level.min(LEVELS.len() - 1)];
                let locked = matches!(kind, Kind::Zip | Kind::SevenZ);
                let name = dialog.name.trim().to_owned();
                if !dialog.each && winarchy_archive::names::component(&name) != name || locked && !dialog.password.is_empty() && dialog.password != dialog.repeat && !dialog.show {
                    self.archives.dialog = Some(Dialog::Compress(dialog));
                    return;
                }
                self.store(move |saved| {
                    saved.compress_format = label.to_owned();
                    saved.compress_level = level_label.to_owned();
                });
                let password = Some(dialog.password).filter(|password| locked && !password.is_empty());
                let hide_names = kind == Kind::SevenZ && password.is_some() && dialog.hide_names;
                let recycle_originals = dialog.recycle && shell::has_recycle_bin(&dialog.folder);
                let work = Compress { sources: dialog.sources, folder: dialog.folder, name, kind, level, password, hide_names, each: dialog.each, recycle_originals };
                self.submit(Work::Compress(work), Report::default(), context);
            }
            Dialog::Asked(mut asked) => {
                match (&asked.question, &mut asked.work) {
                    (Question::Password { .. }, _) => {
                        if asked.password.is_empty() {
                            self.archives.dialog = Some(Dialog::Asked(asked));
                            return;
                        }
                        self.archives.passwords.retain(|known| *known != asked.password);
                        self.archives.passwords.insert(0, asked.password.clone());
                    }
                    (Question::Suspicious { .. }, Work::Extract(extract)) => extract.trusted = true,
                    (Question::Damaged { .. }, Work::Extract(extract)) => extract.salvage = true,
                    (Question::Conflicts { taken, .. }, Work::Extract(extract)) => {
                        let conflict = |index: usize| [Conflict::Replace, Conflict::Skip, Conflict::KeepBoth][index.min(2)];
                        extract.conflict = Some(match choice {
                            Choice::Replace => Conflict::Replace,
                            Choice::Skip => Conflict::Skip,
                            _ => Conflict::KeepBoth,
                        });
                        extract.choices = match &asked.picks {
                            Some(picks) if choice == Choice::Main => taken.iter().map(|taken| taken.path.clone()).zip(picks.iter().map(|&pick| conflict(pick))).collect(),
                            _ => HashMap::new(),
                        };
                    }
                    _ => {}
                }
                if asked.remember && !asked.password.is_empty() {
                    // the job about to be submitted takes the next number
                    self.archives.remember.insert(self.archives.next + 1, asked.password);
                }
                self.submit(asked.work, asked.before, context);
            }
            Dialog::Close => {
                if choice == Choice::CancelAll {
                    for job in &self.archives.jobs {
                        job.shared.control.cancel();
                    }
                    self.archives.asked.clear();
                    self.archives.quitting = true;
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
        let active = self.archives.jobs.iter().position(|job| !job.shared.waiting.load(Ordering::Relaxed)).unwrap_or(0);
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
                body.push(check(tr("Send the archive to the Recycle Bin if nothing fails"), dialog.recycle, Flag::Recycle));
                (tr("Extract to").to_owned(), body, vec![cancel(tr("Cancel")), action(tr("Extract"), Choice::Main, true)])
            }
            Dialog::Compress(dialog) => {
                let kind = KINDS[dialog.kind.min(KINDS.len() - 1)].1;
                let locked = matches!(kind, Kind::Zip | Kind::SevenZ);
                let counted = dialog.size.map_or_else(|| tr("Counting…").to_owned(), |size| size.map_or_else(|| tr("Size unknown").to_owned(), |(files, size)| format!("{files} {} · {}", tr(if files == 1 { "file" } else { "files" }), bytes(size))));
                let mut body = vec![note(format!("{} · {counted}", label_of(&dialog.sources)))];
                if !dialog.each {
                    body.push(field(tr("Name"), &dialog.name, Field::Name, true));
                    if winarchy_archive::names::component(dialog.name.trim()) != dialog.name.trim() {
                        body.push(wrapped_text(tr("That name cannot be used"), theme.map(Theme::urgent), 1).into());
                    }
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
                    (tr("Password needed").to_owned(), body, vec![cancel(tr("Cancel")), action(tr("Extract"), Choice::Main, true)])
                }
                Question::Suspicious { archive, files, bytes: size } => {
                    let body = vec![note(format!("{}: {files} {} · {}. {}", label_of(std::slice::from_ref(archive)), tr(if *files == 1 { "file" } else { "files" }), bytes(*size), tr("It expands far more than usual; extract only if you trust it.")))];
                    (tr("Very large contents").to_owned(), body, vec![cancel(tr("Cancel")), action(tr("Extract anyway"), Choice::Main, true)])
                }
                Question::Damaged { archive, why } => {
                    let body = vec![note(format!("{}\n{why}", label_of(std::slice::from_ref(archive))))];
                    (tr("The archive is damaged").to_owned(), body, vec![cancel(tr("Cancel")), action(tr("Extract what can be read"), Choice::Main, true)])
                }
                Question::Conflicts { archive, taken } => {
                    let mut body = vec![note(format!("{}: {} {}", label_of(std::slice::from_ref(archive)), taken.len(), tr("names are already taken in that folder")))];
                    if taken.len() <= ONE_BY_ONE {
                        body.push(check(tr("Decide one by one"), asked.picks.is_some(), Flag::OneByOne));
                    }
                    let buttons = if let Some(picks) = &asked.picks {
                        let options: Vec<String> = ["Replace", "Skip", "Keep both"].iter().map(|label| tr(label).to_owned()).collect();
                        let rows: Vec<KeyedView> = taken.iter().zip(picks).enumerate().map(|(row, (taken, &pick))| {
                            let there = taken.path.symlink_metadata().map(|there| format!("{}, {}", bytes(there.len()), format_time(there.modified().ok()))).unwrap_or_default();
                            let coming = format!("{}, {}", bytes(taken.size), format_time(taken.modified));
                            let heading = format!("{}\n{} {there}\n{} {coming}", label_of(std::slice::from_ref(&taken.path)), tr("there now:"), tr("in the archive:"));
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
            Dialog::Close => {
                let body = vec![note(tr("Archive work is still running.").to_owned())];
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
        body.push(StackPanel::new().orientation(Orientation::Horizontal).spacing(ROW_GAP).horizontal_alignment(HorizontalAlignment::Right).keyed_children(buttons.into_iter().enumerate().map(|(index, button)| KeyedView::new(index, button))));
        let card = Border::new()
            .width(DIALOG_WIDE.min(self.window_width - 2.0 * WINDOW_MARGIN))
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

