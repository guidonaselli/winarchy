//! Changing what a zip or a 7z holds: what each request becomes for the engine, and what has to be asked first.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime},
};
use winarchy_archive::{Archive, Conflict, Entry, Error, create::{self, Items, Level}, names};

use crate::{i18n::tr, inside::{self, Stamp}, jobs::{self, End, Environment, Question, Report, Shared, Taken, Trouble}};

/// Above this much to pack again, it is worth asking before starting.
const SLOW: u64 = 512 << 20;
/// A zip keeps the time in steps of two seconds.
const SAME_TIME: Duration = Duration::from_secs(2);

#[derive(Clone, PartialEq)]
pub struct Edit {
    pub archive: PathBuf,
    /// The folder of the archive it happens in, which stays even when it ends up empty.
    pub into: PathBuf,
    pub change: Change,
    /// How the archive was when the person saw what is in it.
    pub seen: Option<Stamp>,
    pub level: Level,
    /// The code page of the names of an old zip.
    pub page: Option<u32>,
    /// What to do with names already taken; `None` asks first.
    pub conflict: Option<Conflict>,
    /// One by one, over `conflict`.
    pub choices: HashMap<PathBuf, Conflict>,
    /// The person knows it will take long.
    pub slow: bool,
}

/// The paths inside the archive are the ones shown.
#[derive(Clone, PartialEq)]
pub enum Change {
    Add { sources: Vec<PathBuf>, recycle: bool },
    Remove(Vec<PathBuf>),
    Rename(Vec<(PathBuf, PathBuf)>),
    Folder(PathBuf),
    /// Puts back a file that was opened from the archive, whose size and date there were `was`.
    Update { copy: PathBuf, name: PathBuf, was: (u64, Option<SystemTime>) },
}

impl Edit {
    pub fn new(archive: PathBuf, into: PathBuf, change: Change) -> Self {
        Self { archive, into, change, seen: None, level: Level::Normal, page: None, conflict: None, choices: HashMap::new(), slow: false }
    }
}

/// Whether two dates are the same one, as far as an archive can tell.
pub fn same_time(one: Option<SystemTime>, other: Option<SystemTime>) -> bool {
    one.zip(other).is_none_or(|(one, other)| one.duration_since(other).or_else(|_| other.duration_since(one)).unwrap_or_default() <= SAME_TIME)
}

fn slashed(path: &Path) -> String {
    path.iter().map(|part| part.to_string_lossy()).collect::<Vec<_>>().join("/")
}

fn joined(folder: &str, name: &str) -> String {
    if folder.is_empty() { name.to_owned() } else { format!("{folder}/{name}") }
}

fn within(name: &str, folder: &str) -> bool {
    name.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn say(what: &str, name: &str) -> End {
    End::Failed(Trouble::Other(if name.is_empty() { what.to_owned() } else { format!("{what}: {name}") }))
}

fn failed(archive: &Path, error: Error) -> End {
    use std::io::ErrorKind;
    match error {
        Error::Io(error) => match error.kind() {
            ErrorKind::AlreadyExists => say(tr("that name is already in the archive"), &error.to_string()),
            ErrorKind::InvalidFilename => say(tr("Windows does not accept that name"), &error.to_string()),
            ErrorKind::ResourceBusy => say(tr("another program changed the archive meanwhile"), ""),
            ErrorKind::PermissionDenied => say(tr("the archive is read-only or another program is using it"), ""),
            _ => jobs::ended(Error::Io(error)),
        },
        other => jobs::about(archive, other),
    }
}

/// A name of the archive, or one this same job is giving out.
struct There {
    name: String,
    dir: bool,
    size: u64,
    modified: Option<SystemTime>,
    entry: Option<usize>,
    fresh: bool,
}

/// By name without case, as Windows sees them, with the folders no entry names.
fn listed<'a>(entries: impl Iterator<Item = (usize, &'a Entry)>) -> HashMap<String, There> {
    let mut there: HashMap<String, There> = HashMap::new();
    for (index, entry) in entries.filter(|(_, entry)| !entry.path.is_empty()) {
        let name = entry.path.join("/");
        for (at, _) in name.match_indices('/') {
            let folder = &name[..at];
            there.entry(folder.to_lowercase()).or_insert_with(|| There { name: folder.to_owned(), dir: true, size: 0, modified: None, entry: None, fresh: false });
        }
        there.insert(name.to_lowercase(), There { dir: entry.dir, size: entry.size, modified: entry.modified, entry: Some(index), fresh: false, name });
    }
    there
}

#[derive(Default)]
struct Settled {
    replaced: Vec<usize>,
    skipped: usize,
    /// The names it gave at the top of the folder shown.
    top: Vec<String>,
    /// Names that only the person can decide about.
    taken: Vec<Taken>,
}

/// Gives each item its name inside the archive.
fn settle(edit: &Edit, entries: &[Entry], items: &mut Items) -> Settled {
    let mut there = listed(entries.iter().enumerate());
    let mut settled = Settled::default();
    // where each folder that is being added ended up; `None` when it was skipped
    let mut homes: HashMap<String, Option<String>> = HashMap::from([(String::new(), Some(slashed(&edit.into)))]);
    let list = std::mem::take(&mut items.list);
    for mut item in list {
        let (parent, last) = item.name.rsplit_once('/').unwrap_or(("", &item.name));
        let at_top = parent.is_empty();
        let Some(home) = homes.get(parent).cloned().flatten() else {
            items.files -= u64::from(!item.dir);
            items.bytes -= item.size;
            homes.insert(item.name, None);
            continue;
        };
        let last = names::component(last);
        let wanted = joined(&home, &last);
        let mut name = Some(wanted.clone());
        if let Some(old) = there.get(&wanted.to_lowercase()) {
            let shown = edit.archive.join(old.name.replace('/', "\\"));
            let decision = edit.choices.get(&shown).copied().or(edit.conflict);
            if old.dir && item.dir {
                name = Some(old.name.clone());
            } else if decision == Some(Conflict::Skip) && !old.fresh {
                name = None;
            } else if decision == Some(Conflict::KeepBoth) || old.fresh || old.dir != item.dir {
                name = (2..).map(|number| joined(&home, &names::numbered(&last, number, item.dir))).find(|name| !there.contains_key(&name.to_lowercase()));
            } else if decision == Some(Conflict::Replace) {
                settled.replaced.extend(old.entry);
            } else {
                settled.taken.push(Taken { path: shown, size: item.size, modified: item.modified, there: Some((old.size, old.modified)) });
            }
        }
        if item.dir {
            homes.insert(item.name.clone(), name.clone());
        }
        let Some(name) = name else {
            settled.skipped += 1;
            items.files -= u64::from(!item.dir);
            items.bytes -= item.size;
            continue;
        };
        if at_top {
            settled.top.push(name.clone());
        }
        // a folder that is already there has nothing to add by itself
        if !there.get(&name.to_lowercase()).is_some_and(|old| old.dir) {
            there.insert(name.to_lowercase(), There { name: name.clone(), dir: item.dir, size: item.size, modified: item.modified, entry: None, fresh: true });
            item.name = name;
            items.list.push(item);
        }
    }
    settled
}

fn renamed(entries: &[Entry], pairs: &[(PathBuf, PathBuf)]) -> Result<Vec<(usize, String)>, End> {
    let pairs: Vec<(String, String)> = pairs.iter().map(|(from, to)| (slashed(from), slashed(to))).collect();
    let mut names = Vec::new();
    let mut moved = HashSet::new();
    for (index, entry) in entries.iter().enumerate() {
        let name = entry.path.join("/");
        if let Some((from, to)) = pairs.iter().find(|(from, _)| within(&name, from)) {
            moved.insert(index);
            names.push((index, format!("{to}{}", &name[from.len()..])));
        }
    }
    let mut taken = listed(entries.iter().enumerate().filter(|(index, _)| !moved.contains(index)));
    for (from, to) in &pairs {
        if !entries.iter().any(|entry| within(&entry.path.join("/"), from)) {
            return Err(say(tr("it is no longer in the archive"), from));
        }
        if taken.insert(to.to_lowercase(), There { name: to.clone(), dir: false, size: 0, modified: None, entry: None, fresh: true }).is_some() {
            return Err(say(tr("that name is already in the archive"), to));
        }
    }
    Ok(names)
}

/// What this window's own edits turned each archive into, oldest first.
static OURS: Mutex<Vec<(PathBuf, Stamp, Stamp)>> = Mutex::new(Vec::new());

/// Whether only this window touched the archive since it was seen.
fn as_seen(archive: &Path, seen: &Stamp, now: &Stamp) -> bool {
    let ours = OURS.lock().unwrap();
    now == ours.iter().filter(|(path, ..)| path == archive).fold(seen, |at, (_, before, after)| if at == before { after } else { at })
}

pub fn run(edit: &Edit, report: &mut Report, shared: &Shared, environment: &Environment) -> Result<(), End> {
    let failed = |error| failed(&edit.archive, error);
    let control = &shared.control;
    shared.begin(&edit.archive, 0);
    let before_all = inside::stamp(&edit.archive);
    // the same name may now be something the person never saw
    if let (Change::Remove(_) | Change::Rename(_), Some(seen), Some(now)) = (&edit.change, &edit.seen, &before_all)
        && !as_seen(&edit.archive, seen, now)
    {
        return Err(say(tr("another program changed the archive meanwhile"), ""));
    }
    let archive = Archive::open_in(&edit.archive, &environment.passwords, true, edit.page, control).map_err(failed)?;
    if let Some(why) = archive.read_only() {
        return Err(End::Failed(Trouble::Unsupported(why.to_owned())));
    }
    let entries = archive.entries();
    let into = slashed(&edit.into);
    let mut folders: Vec<String> = Some(into.clone()).into_iter().filter(|into| !into.is_empty()).collect();
    let (mut items, mut remove, mut rename) = (Items::default(), Vec::new(), Vec::new());
    let (mut settled, mut before) = (Settled::default(), Vec::new());
    match &edit.change {
        Change::Add { sources, .. } => {
            items = create::gather(sources, control).map_err(failed)?;
            before = jobs::seen(&items);
            settled = settle(edit, entries, &mut items);
        }
        Change::Update { copy, name, was } => {
            items = create::gather(std::slice::from_ref(copy), control).map_err(failed)?;
            let Some(item) = items.list.first_mut() else {
                return Err(say(tr("could not be read"), &jobs::shown(copy)));
            };
            item.name = jobs::shown(name);
            report.packed = Some((item.size, item.modified));
            let name = slashed(name);
            let mut edit = edit.clone();
            if entries.iter().any(|entry| entry.path.join("/") == name && entry.size == was.0 && same_time(entry.modified, was.1)) {
                edit.conflict = Some(Conflict::Replace);
            }
            settled = settle(&edit, entries, &mut items);
        }
        Change::Remove(paths) => {
            let gone: Vec<String> = paths.iter().map(|path| slashed(path)).collect();
            remove = entries.iter().enumerate().filter(|(_, entry)| gone.iter().any(|gone| within(&entry.path.join("/"), gone))).map(|(index, _)| index).collect();
            if remove.is_empty() {
                return Err(say(tr("it is no longer in the archive"), gone.first().map_or("", String::as_str)));
            }
        }
        Change::Rename(pairs) => {
            rename = renamed(entries, pairs)?;
            settled.top = pairs.iter().map(|(_, to)| slashed(to)).collect();
        }
        Change::Folder(path) => {
            let name = slashed(path);
            if listed(entries.iter().enumerate()).contains_key(&name.to_lowercase()) {
                return Err(say(tr("that name is already in the archive"), &name));
            }
            settled.top = vec![name.clone()];
            folders.push(name);
        }
    }
    if !settled.taken.is_empty() {
        return Err(End::Ask(Question::Conflicts { archive: edit.archive.clone(), taken: settled.taken }));
    }
    let gone: Vec<usize> = remove.iter().chain(&settled.replaced).copied().collect();
    let again = archive.repacked(&gone);
    if again > SLOW && !edit.slow {
        return Err(End::Ask(Question::Repacks { archive: edit.archive.clone(), bytes: again }));
    }
    let adds = matches!(edit.change, Change::Add { .. } | Change::Update { .. });
    if !(adds && items.list.is_empty()) {
        let size = edit.archive.metadata().map_or(0, |metadata| metadata.len());
        shared.begin(&edit.archive, size + items.bytes + again);
        archive.edit(&winarchy_archive::edit::Edit { remove: &remove, rename: &rename, add: &items, folders: &folders, level: edit.level }, &environment.passwords, control).map_err(failed)?;
        if let Some((before, after)) = before_all.zip(inside::stamp(&edit.archive)) {
            OURS.lock().unwrap().push((edit.archive.clone(), before, after));
        }
    }
    report.replaced += settled.replaced.len();
    report.skipped += settled.skipped;
    report.touched.extend(settled.top.iter().map(|name| edit.archive.join(name.replace('/', "\\"))));
    report.left_out(&items);
    if let Change::Add { sources, recycle: true } = &edit.change {
        let whole = settled.skipped == 0 && items.unreadable.is_empty() && items.skipped.is_empty();
        if whole && jobs::unchanged(&before, sources, control).map_err(failed)? && (environment.recycle)(sources) {
            report.recycled += sources.len();
        } else {
            report.problems.push(format!("{}: {}", jobs::shown(&edit.archive), tr("the originals stay where they were")));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::{Work, tests::{Temp, compress, finish}};
    use std::{fs, io::Read};
    use winarchy_archive::{Control, create::Kind};

    /// `pack.zip` or `pack.7z` with `in/a.txt` and `in/b.txt`.
    fn packed(name: &str, kind: Kind, password: Option<&str>) -> (Temp, PathBuf) {
        let temp = Temp::new(&format!("edit-{name}"));
        let mut work = compress(&temp, &["in"], password);
        work.kind = kind;
        let (_, report, end) = finish(&temp, Work::Compress(work), &[]);
        assert!(matches!(end, End::Done), "{end:?}");
        let archive = report.made[0].0.clone();
        (temp, archive)
    }

    fn run(temp: &Temp, edit: Edit) -> (Edit, Report, End) {
        match finish(temp, Work::Edit(edit), &[]) {
            (Work::Edit(edit), report, end) => (edit, report, end),
            _ => unreachable!(),
        }
    }

    fn done(temp: &Temp, edit: Edit) -> Report {
        let (_, report, end) = run(temp, edit);
        assert!(matches!(end, End::Done), "{end:?}");
        report
    }

    fn names(archive: &Path) -> Vec<String> {
        let open = Archive::open_in(archive, &[], true, None, &Control::default()).unwrap();
        let mut names: Vec<_> = open.entries().iter().map(|entry| entry.path.join("/") + if entry.dir { "/" } else { "" }).collect();
        names.sort();
        names
    }

    fn text(temp: &Temp, archive: &Path, name: &str) -> String {
        let to = temp.0.join("read");
        let _ = fs::remove_dir_all(&to);
        fs::create_dir(&to).unwrap();
        let mut work = jobs::Extract::here(vec![archive.to_path_buf()], jobs::Folder::Loose);
        work.to = Some(to.clone());
        let (_, _, end) = finish(temp, Work::Extract(work), &[]);
        assert!(matches!(end, End::Done), "{end:?}");
        let mut text = String::new();
        fs::File::open(to.join(name)).unwrap().read_to_string(&mut text).unwrap();
        text
    }

    fn add(archive: &Path, into: &str, source: PathBuf) -> Edit {
        Edit::new(archive.to_path_buf(), into.into(), Change::Add { sources: vec![source], recycle: false })
    }

    #[test]
    fn a_name_already_there_is_asked_and_each_answer_does_what_it_says() {
        for kind in [Kind::Zip, Kind::SevenZ] {
            let (temp, archive) = packed("taken", kind, None);
            let new = temp.0.join("A.txt");
            fs::write(&new, "omega!").unwrap();
            let (_, _, end) = run(&temp, add(&archive, "in", new.clone()));
            let End::Ask(Question::Conflicts { taken, .. }) = end else { panic!("{end:?}") };
            assert_eq!((taken.len(), &taken[0].path, taken[0].size, taken[0].there.unwrap().0), (1, &archive.join("in").join("a.txt"), 6, 5));

            let report = done(&temp, Edit { conflict: Some(Conflict::Skip), ..add(&archive, "in", new.clone()) });
            assert_eq!((report.skipped, report.replaced, text(&temp, &archive, "in/a.txt").as_str()), (1, 0, "alpha"));
            let report = done(&temp, Edit { conflict: Some(Conflict::KeepBoth), ..add(&archive, "in", new.clone()) });
            assert_eq!(report.touched, [archive.join("in").join("A (2).txt")]);
            assert_eq!(text(&temp, &archive, "in/a.txt"), "alpha");
            let report = done(&temp, Edit { conflict: Some(Conflict::Replace), ..add(&archive, "in", new) });
            assert_eq!((report.replaced, text(&temp, &archive, "in/a.txt").as_str()), (1, "omega!"));
            assert_eq!(names(&archive).iter().filter(|name| name.eq_ignore_ascii_case("in/a.txt")).count(), 1);
        }
    }

    #[test]
    fn a_folder_joins_the_one_already_there() {
        let (temp, archive) = packed("merge", Kind::Zip, None);
        let other = temp.0.join("other").join("IN");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("c.txt"), "gamma").unwrap();
        let report = done(&temp, add(&archive, "", other));
        assert_eq!(report.touched, [archive.join("in")]);
        assert_eq!(names(&archive).into_iter().filter(|name| !name.ends_with('/')).collect::<Vec<_>>(), ["in/a.txt", "in/b.txt", "in/c.txt"]);
    }

    #[test]
    fn names_can_be_swapped_and_change_only_their_case_but_never_land_on_another() {
        for kind in [Kind::Zip, Kind::SevenZ] {
            let (temp, archive) = packed("rename", kind, None);
            let rename = |pairs: &[(&str, &str)]| Edit::new(archive.clone(), "in".into(), Change::Rename(pairs.iter().map(|(from, to)| (from.into(), to.into())).collect()));
            done(&temp, rename(&[("in/a.txt", "in/b.txt"), ("in/b.txt", "in/a.txt")]));
            assert_eq!((text(&temp, &archive, "in/a.txt"), text(&temp, &archive, "in/b.txt")), ("beta".into(), "alpha".into()));
            done(&temp, rename(&[("in/a.txt", "in/A.TXT")]));
            assert!(names(&archive).contains(&"in/A.TXT".to_owned()));
            let before = fs::read(&archive).unwrap();
            for pairs in [&[("in/A.TXT", "in/B.txt")][..], &[("in/gone.txt", "in/c.txt")], &[("in/A.TXT", "in/c.txt"), ("in/b.txt", "in/C.txt")]] {
                let (_, _, end) = run(&temp, rename(pairs));
                assert!(matches!(end, End::Failed(_)), "{end:?}");
            }
            assert_eq!(fs::read(&archive).unwrap(), before);
            done(&temp, Edit { into: PathBuf::new(), ..rename(&[("in", "out")]) });
            assert!(names(&archive).iter().all(|name| name.starts_with("out")));
        }
    }

    #[test]
    fn emptying_a_folder_keeps_it_and_everything_can_go() {
        for kind in [Kind::Zip, Kind::SevenZ] {
            let (temp, archive) = packed("remove", kind, None);
            done(&temp, Edit::new(archive.clone(), "in".into(), Change::Remove(vec!["in/a.txt".into(), "in/b.txt".into()])));
            assert_eq!(names(&archive), ["in/"]);
            done(&temp, Edit::new(archive.clone(), PathBuf::new(), Change::Remove(vec!["in".into()])));
            assert!(names(&archive).is_empty());
            let (_, _, end) = run(&temp, Edit::new(archive.clone(), PathBuf::new(), Change::Remove(vec!["in".into()])));
            assert!(matches!(end, End::Failed(_)), "{end:?}");
            // and what is left still takes files
            done(&temp, add(&archive, "", temp.0.join("in")));
            assert_eq!(text(&temp, &archive, "in/a.txt"), "alpha");
        }
    }

    #[test]
    fn what_another_program_changed_is_not_removed_nor_renamed() {
        let (temp, archive) = packed("meanwhile", Kind::Zip, None);
        let ask = |seen: Option<Stamp>, change| Edit { seen, ..Edit::new(archive.clone(), PathBuf::new(), change) };
        let first = inside::stamp(&archive);
        let rename = Change::Rename(vec![("in/a.txt".into(), "in/c.txt".into())]);
        done(&temp, ask(first.clone(), rename));
        // asked before the list showed the rename, which was this window's own
        done(&temp, ask(first, Change::Remove(vec!["in/b.txt".into()])));
        let seen = inside::stamp(&archive);
        fs::write(&archive, fs::read(&archive).unwrap()).unwrap();
        for change in [Change::Remove(vec!["in/c.txt".into()]), Change::Rename(vec![("in/c.txt".into(), "in/d.txt".into())])] {
            let (_, _, end) = run(&temp, ask(seen.clone(), change));
            assert!(matches!(end, End::Failed(_)), "{end:?}");
        }
    }

    #[test]
    fn a_new_folder_needs_a_free_name() {
        for kind in [Kind::Zip, Kind::SevenZ] {
            let (temp, archive) = packed("folder", kind, None);
            let folder = |name: &str| Edit::new(archive.clone(), PathBuf::new(), Change::Folder(name.into()));
            assert_eq!(done(&temp, folder("new")).touched, [archive.join("new")]);
            assert!(names(&archive).contains(&"new/".to_owned()));
            let open = Archive::open_in(&archive, &[], true, None, &Control::default()).unwrap();
            let made = open.entries().iter().find(|entry| entry.path == ["new"]).unwrap().modified.unwrap();
            assert!(SystemTime::now().duration_since(made).unwrap_or_default() < Duration::from_secs(60));
            for name in ["NEW", "in"] {
                assert!(matches!(run(&temp, folder(name)).2, End::Failed(_)));
            }
        }
    }

    #[test]
    fn a_saved_copy_goes_back_and_asks_when_the_archive_has_something_else_now() {
        for kind in [Kind::Zip, Kind::SevenZ] {
            let (temp, archive) = packed("update", kind, None);
            let was = Archive::open_in(&archive, &[], true, None, &Control::default()).unwrap().entries().iter().find(|entry| entry.path.join("/") == "in/a.txt").map(|entry| (entry.size, entry.modified)).unwrap();
            let copy = temp.0.join("a.txt");
            fs::write(&copy, "changed").unwrap();
            let update = |was| Edit::new(archive.clone(), "in".into(), Change::Update { copy: copy.clone(), name: "in/a.txt".into(), was });
            assert_eq!(done(&temp, update(was)).touched, [archive.join("in").join("a.txt")]);
            assert_eq!(text(&temp, &archive, "in/a.txt"), "changed");
            fs::write(&copy, "changed again").unwrap();
            let (_, _, end) = run(&temp, update(was));
            assert!(matches!(end, End::Ask(Question::Conflicts { .. })), "{end:?}");
            assert_eq!(text(&temp, &archive, "in/a.txt"), "changed");
            done(&temp, Edit::new(archive.clone(), "in".into(), Change::Remove(vec!["in/a.txt".into()])));
            done(&temp, update(was));
            assert_eq!(text(&temp, &archive, "in/a.txt"), "changed again");
        }
    }

    #[test]
    fn what_was_cut_goes_only_when_all_of_it_is_inside() {
        let (temp, archive) = packed("cut", Kind::Zip, None);
        let cut = |conflict| Edit { conflict, ..Edit::new(archive.clone(), PathBuf::new(), Change::Add { sources: vec![temp.0.join("in")], recycle: true }) };
        let report = done(&temp, cut(Some(Conflict::Skip)));
        assert!(report.recycled == 0 && !report.problems.is_empty() && temp.0.join("in").join("a.txt").exists());
        let report = done(&temp, cut(Some(Conflict::Replace)));
        assert!(report.recycled == 1 && !temp.0.join("in").exists());
    }

    #[test]
    fn a_tar_is_refused_and_a_password_is_asked() {
        let (temp, archive) = packed("tar", Kind::Tar(winarchy_archive::Codec::Gz), None);
        let before = fs::read(&archive).unwrap();
        let (_, _, end) = run(&temp, add(&archive, "", temp.0.join("in")));
        assert!(matches!(end, End::Failed(Trouble::Unsupported(_))), "{end:?}");
        assert_eq!(fs::read(&archive).unwrap(), before);

        let (temp, archive) = packed("locked", Kind::Zip, Some("clave"));
        let edit = Edit { conflict: Some(Conflict::KeepBoth), ..add(&archive, "in", temp.0.join("in").join("a.txt")) };
        let (_, _, end) = run(&temp, edit.clone());
        assert!(matches!(end, End::Ask(Question::Password { wrong: false, .. })), "{end:?}");
        let (_, _, end) = finish(&temp, Work::Edit(edit), &["clave"]);
        assert!(matches!(end, End::Done), "{end:?}");
        let open = Archive::open_in(&archive, &["clave".into()], true, None, &Control::default()).unwrap();
        assert!(open.entries().iter().filter(|entry| !entry.dir).all(|entry| entry.encrypted));
    }
}
