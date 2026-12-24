mod common;

use common::*;
use std::{fs, io::Write, os::windows::fs::OpenOptionsExt, path::{Path, PathBuf}};
use winarchy_archive::{
    Conflict, Error, Layout,
    publish::{Staging, recover},
};

fn put(folder: &std::path::Path, name: &str, bytes: &[u8]) {
    let path = folder.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn staged(temp: &Temp, files: &[(&str, &[u8])]) -> Staging {
    let staging = Staging::new(&temp.dest, &temp.records).unwrap();
    for (name, bytes) in files {
        put(&staging.folder, name, bytes);
    }
    staging
}

#[test]
fn smart_publishes_a_single_item_as_it_is() {
    let temp = Temp::new();
    let published = staged(&temp, &[("only/a.txt", b"a")]).publish(Layout::Smart { name: "pack" }, Path::new("")).unwrap();

    assert_eq!(published.created, [temp.dest.join("only")]);
    assert_eq!(snapshot(&temp.dest), tree(&[("only", None), ("only/a.txt", Some(b"a"))]));
    assert_eq!(snapshot(&temp.records), tree(&[]));
}

#[test]
fn smart_publishes_several_items_in_a_visible_folder() {
    use std::os::windows::fs::MetadataExt;
    let temp = Temp::new();
    staged(&temp, &[("a.txt", b"a"), ("b.txt", b"b")]).publish(Layout::Smart { name: "pack" }, Path::new("")).unwrap();

    assert_eq!(snapshot(&temp.dest), tree(&[("pack", None), ("pack/a.txt", Some(b"a")), ("pack/b.txt", Some(b"b"))]));
    assert_eq!(temp.dest.join("pack").metadata().unwrap().file_attributes() & 2, 0);
}

#[test]
fn smart_numbers_a_taken_folder_name() {
    let temp = Temp::new();
    put(&temp.dest, "pack/old.txt", b"old");
    let published = staged(&temp, &[("a.txt", b"a"), ("b.txt", b"b")]).publish(Layout::Smart { name: "pack" }, Path::new("")).unwrap();

    assert_eq!(published.created, [temp.dest.join("pack (2)")]);
    assert_eq!(
        snapshot(&temp.dest),
        tree(&[("pack", None), ("pack (2)", None), ("pack (2)/a.txt", Some(b"a")), ("pack (2)/b.txt", Some(b"b")), ("pack/old.txt", Some(b"old"))]),
    );
}

#[test]
fn smart_numbers_a_taken_single_file_before_its_extension() {
    let temp = Temp::new();
    put(&temp.dest, "a.txt", b"old");
    staged(&temp, &[("a.txt", b"new")]).publish(Layout::Smart { name: "pack" }, Path::new("")).unwrap();

    assert_eq!(snapshot(&temp.dest), tree(&[("a (2).txt", Some(b"new")), ("a.txt", Some(b"old"))]));
}

fn into(conflict: Conflict) -> (Temp, winarchy_archive::Published) {
    let temp = Temp::new();
    put(&temp.dest, "a.txt", b"old");
    put(&temp.dest, "d/b.txt", b"old");
    let published = staged(&temp, &[("a.txt", b"new"), ("d/b.txt", b"new"), ("d/c.txt", b"new")]).publish(Layout::Into(conflict), Path::new("")).unwrap();
    assert_eq!(snapshot(&temp.records), tree(&[]));
    (temp, published)
}

#[test]
fn into_replace_overwrites_and_merges_folders() {
    let (temp, published) = into(Conflict::Replace);

    assert_eq!((published.replaced, published.skipped, published.created), (2, 0, vec![temp.dest.join("d").join("c.txt")]));
    assert_eq!(snapshot(&temp.dest), tree(&[("a.txt", Some(b"new")), ("d", None), ("d/b.txt", Some(b"new")), ("d/c.txt", Some(b"new"))]));
}

#[test]
fn into_skip_keeps_what_was_there() {
    let (temp, published) = into(Conflict::Skip);

    assert_eq!((published.replaced, published.skipped), (0, 2));
    assert_eq!(snapshot(&temp.dest), tree(&[("a.txt", Some(b"old")), ("d", None), ("d/b.txt", Some(b"old")), ("d/c.txt", Some(b"new"))]));
}

#[test]
fn into_keep_both_numbers_the_new_ones() {
    let (temp, published) = into(Conflict::KeepBoth);

    assert_eq!(published.created.len(), 3);
    assert_eq!(
        snapshot(&temp.dest),
        tree(&[
            ("a (2).txt", Some(b"new")),
            ("a.txt", Some(b"old")),
            ("d", None),
            ("d/b (2).txt", Some(b"new")),
            ("d/b.txt", Some(b"old")),
            ("d/c.txt", Some(b"new")),
        ]),
    );
}

#[test]
fn replace_never_puts_a_file_where_a_folder_is() {
    let temp = Temp::new();
    put(&temp.dest, "x/inside.txt", b"old");
    staged(&temp, &[("x", b"new")]).publish(Layout::Into(Conflict::Replace), Path::new("")).unwrap();

    assert_eq!(snapshot(&temp.dest), tree(&[("x", None), ("x (2)", Some(b"new")), ("x/inside.txt", Some(b"old"))]));
}

#[test]
fn dropping_an_unpublished_staging_removes_it() {
    let temp = Temp::new();
    put(&temp.dest, "a.txt", b"old");
    drop(staged(&temp, &[("a.txt", b"new")]));

    assert_eq!(snapshot(&temp.dest), tree(&[("a.txt", Some(b"old"))]));
    assert_eq!(snapshot(&temp.records), tree(&[]));
}

/// A publish with Replace that fails on `c.txt` because someone holds it open.
fn failed_publish() -> Temp {
    let temp = Temp::new();
    put(&temp.dest, "b.txt", b"old b");
    put(&temp.dest, "c.txt", b"old c");
    let staging = staged(&temp, &[("a.txt", b"new a"), ("b.txt", b"new b"), ("c.txt", b"new c")]);
    let held = fs::OpenOptions::new().read(true).share_mode(1).open(temp.dest.join("c.txt")).unwrap();

    let result = staging.publish(Layout::Into(Conflict::Replace), Path::new(""));

    assert!(matches!(result, Err(Error::Io(_))), "{result:?}");
    drop(held);
    temp
}

#[test]
fn a_failed_replace_puts_the_originals_back() {
    let temp = failed_publish();

    assert_eq!(fs::read(temp.dest.join("b.txt")).unwrap(), b"old b");
    assert_eq!(fs::read(temp.dest.join("c.txt")).unwrap(), b"old c");
}

#[test]
fn a_failed_publish_leaves_the_destination_as_it_was() {
    let temp = failed_publish();

    assert_eq!(snapshot(&temp.dest), tree(&[("b.txt", Some(b"old b")), ("c.txt", Some(b"old c"))]));
}

const ID: &str = "4242-abc";

/// What a killed job leaves: originals `a.txt` and `b.txt`, their replacements staged, and a journal.
struct Killed {
    temp: Temp,
    staging: PathBuf,
    apart: PathBuf,
    record: PathBuf,
}

impl Killed {
    fn new() -> Self {
        let temp = Temp::new();
        let staging = temp.dest.join(format!(".winarchy-extract-{ID}"));
        let apart = temp.dest.join(format!(".winarchy-extract-{ID}-old"));
        let record = temp.records.join(ID);
        put(&temp.dest, "a.txt", b"old a");
        put(&temp.dest, "b.txt", b"old b");
        put(&staging, "a.txt", b"new a");
        put(&staging, "b.txt", b"new b");
        let killed = Self { temp, staging, apart, record };
        killed.log(serde_json::json!({ "Staging": killed.staging }));
        killed
    }

    fn log(&self, line: serde_json::Value) {
        let mut journal = fs::OpenOptions::new().append(true).create(true).open(&self.record).unwrap();
        writeln!(journal, "{line}").unwrap();
    }

    fn intend(&self, name: &str, index: usize) {
        fs::create_dir_all(&self.apart).unwrap();
        let new = fs::metadata(self.staging.join(name)).unwrap();
        let put = (new.len(), new.modified().unwrap());
        self.log(serde_json::json!({ "Apart": [self.temp.dest.join(name), self.apart.join(index.to_string()), put] }));
    }

    fn set_apart(&self, name: &str, index: usize) {
        fs::rename(self.temp.dest.join(name), self.apart.join(index.to_string())).unwrap();
    }

    fn put_new(&self, name: &str) {
        fs::rename(self.staging.join(name), self.temp.dest.join(name)).unwrap();
    }

    fn assert_recovers_to(&self, a: &[u8], b: &[u8]) {
        recover(&self.temp.records);
        assert_eq!(snapshot(&self.temp.dest), tree(&[("a.txt", Some(a)), ("b.txt", Some(b))]));
        assert_eq!(snapshot(&self.temp.records), tree(&[]));
    }
}

#[test]
fn the_journal_written_here_is_the_one_publish_writes() {
    let temp = Temp::new();
    let staging = staged(&temp, &[]);
    let record = fs::read_dir(&temp.records).unwrap().next().unwrap().unwrap().path();
    let id = record.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(staging.folder, temp.dest.join(format!(".winarchy-extract-{id}")));
    std::mem::forget(staging);
    // still locked by the forgotten handle, so it reads as a running job
    recover(&temp.records);
    assert!(record.exists());
}

#[test]
fn killed_after_staging_was_written() {
    Killed::new().assert_recovers_to(b"old a", b"old b");
}

#[test]
fn killed_before_the_staging_folder_existed() {
    let killed = Killed::new();
    fs::remove_dir_all(&killed.staging).unwrap();
    killed.assert_recovers_to(b"old a", b"old b");
}

#[test]
fn killed_after_the_intent_to_set_apart() {
    let killed = Killed::new();
    killed.intend("a.txt", 0);
    killed.assert_recovers_to(b"old a", b"old b");
}

#[test]
fn killed_with_the_original_set_apart() {
    let killed = Killed::new();
    killed.intend("a.txt", 0);
    killed.set_apart("a.txt", 0);
    killed.assert_recovers_to(b"old a", b"old b");
}

#[test]
fn killed_with_the_new_file_in_place() {
    let killed = Killed::new();
    killed.intend("a.txt", 0);
    killed.set_apart("a.txt", 0);
    killed.put_new("a.txt");
    killed.assert_recovers_to(b"old a", b"old b");
}

#[test]
fn killed_half_way_through_the_second_item() {
    let killed = Killed::new();
    killed.intend("a.txt", 0);
    killed.set_apart("a.txt", 0);
    killed.put_new("a.txt");
    killed.intend("b.txt", 1);
    killed.set_apart("b.txt", 1);
    killed.assert_recovers_to(b"old a", b"old b");
}

#[test]
fn killed_in_the_middle_of_writing_a_journal_line() {
    let killed = Killed::new();
    killed.intend("a.txt", 0);
    killed.set_apart("a.txt", 0);
    killed.put_new("a.txt");
    fs::OpenOptions::new().append(true).open(&killed.record).unwrap().write_all(br#"{"Apart":["C:\\tr"#).unwrap();
    killed.assert_recovers_to(b"old a", b"old b");
}

#[test]
fn killed_while_recovering() {
    let killed = Killed::new();
    killed.intend("a.txt", 0);
    killed.set_apart("a.txt", 0);
    killed.put_new("a.txt");
    fs::rename(killed.temp.dest.join("a.txt"), killed.staging.join(".returned-1")).unwrap();
    killed.assert_recovers_to(b"old a", b"old b");
}

fn finished() -> Killed {
    let killed = Killed::new();
    for (index, name) in ["a.txt", "b.txt"].into_iter().enumerate() {
        killed.intend(name, index);
        killed.set_apart(name, index);
        killed.put_new(name);
    }
    killed.log(serde_json::json!("Done"));
    killed
}

#[test]
fn killed_after_done_keeps_the_new_files() {
    finished().assert_recovers_to(b"new a", b"new b");
}

#[test]
fn killed_while_cleaning_after_done_keeps_the_new_files() {
    let killed = finished();
    fs::remove_dir_all(&killed.apart).unwrap();
    killed.assert_recovers_to(b"new a", b"new b");
}

#[test]
fn what_someone_else_put_in_the_way_of_a_selection_is_kept() {
    let killed = Killed::new();
    // chosen from a folder of the archive, so it waits deeper than where it goes
    let source = killed.staging.join("sub").join("a.txt");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::rename(killed.staging.join("a.txt"), &source).unwrap();
    fs::create_dir_all(&killed.apart).unwrap();
    let new = fs::metadata(&source).unwrap();
    let (target, old) = (killed.temp.dest.join("a.txt"), killed.apart.join("0"));
    killed.log(serde_json::json!({ "Apart": [target, old, (new.len(), new.modified().unwrap()), source] }));
    killed.set_apart("a.txt", 0);
    fs::copy(&source, &target).unwrap();
    fs::File::options().write(true).open(&target).unwrap().set_modified(new.modified().unwrap()).unwrap();

    recover(&killed.temp.records);

    assert_eq!(fs::read(&target).unwrap(), b"new a");
    assert!(snapshot(&killed.temp.dest).values().any(|kept| kept.as_deref() == Some(b"old a".as_slice())));
}

#[test]
fn a_journal_of_a_running_job_is_left_alone() {
    let killed = Killed::new();
    killed.intend("a.txt", 0);
    killed.set_apart("a.txt", 0);
    let running = fs::OpenOptions::new().read(true).append(true).open(&killed.record).unwrap();
    running.lock().unwrap();

    recover(&killed.temp.records);

    assert!(!killed.temp.dest.join("a.txt").exists());
    assert!(killed.staging.exists());
    drop(running);
    killed.assert_recovers_to(b"old a", b"old b");
}

#[test]
fn a_journal_whose_destination_is_not_reachable_is_kept() {
    let temp = Temp::new();
    let staging = temp.root.join("missing-drive").join(format!(".winarchy-extract-{ID}"));
    let line = serde_json::json!({ "Staging": staging });
    let record = temp.records.join(ID);
    fs::write(&record, format!("{line}\n")).unwrap();

    recover(&temp.records);

    assert_eq!(fs::read_to_string(&record).unwrap(), format!("{line}\n"));
}

#[test]
fn a_file_edited_after_the_crash_stays_and_the_original_returns_beside_it() {
    let killed = Killed::new();
    killed.intend("a.txt", 0);
    killed.set_apart("a.txt", 0);
    killed.put_new("a.txt");
    let target = killed.temp.dest.join("a.txt");
    fs::write(&target, b"edited a").unwrap();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
    fs::OpenOptions::new().write(true).open(&target).unwrap().set_modified(later).unwrap();

    recover(&killed.temp.records);

    assert_eq!(snapshot(&killed.temp.dest), tree(&[("a.txt", Some(b"edited a")), ("a (2).txt", Some(b"old a")), ("b.txt", Some(b"old b"))]));
    assert_eq!(snapshot(&killed.temp.records), tree(&[]));
}

#[test]
fn an_entry_dated_after_the_crash_is_still_known_as_the_jobs_own() {
    let killed = Killed::new();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
    fs::OpenOptions::new().write(true).open(killed.staging.join("a.txt")).unwrap().set_modified(later).unwrap();
    killed.intend("a.txt", 0);
    killed.set_apart("a.txt", 0);
    killed.put_new("a.txt");

    killed.assert_recovers_to(b"old a", b"old b");
}

#[test]
fn a_journal_with_originals_set_aside_is_kept_when_another_drive_answers() {
    let killed = Killed::new();
    killed.intend("a.txt", 0);
    fs::remove_dir_all(&killed.staging).unwrap();
    fs::remove_dir_all(&killed.apart).unwrap();
    let journal = fs::read_to_string(&killed.record).unwrap();

    recover(&killed.temp.records);

    assert_eq!(fs::read_to_string(&killed.record).unwrap(), journal);
}

#[test]
fn a_selection_made_inside_a_folder_lands_without_that_folder() {
    let temp = Temp::new();
    let published = staged(&temp, &[("a/b/one.txt", b"1"), ("a/b/two.txt", b"2")]).publish(Layout::Into(Conflict::Skip), Path::new("a/b")).unwrap();
    assert_eq!(published.created.len(), 2);
    assert_eq!(snapshot(&temp.dest), tree(&[("one.txt", Some(b"1")), ("two.txt", Some(b"2"))]));

    let temp = Temp::new();
    staged(&temp, &[("a/b/one.txt", b"1"), ("a/b/two.txt", b"2")]).publish(Layout::Smart { name: "pack" }, Path::new("a/b")).unwrap();
    assert_eq!(snapshot(&temp.dest), tree(&[("pack", None), ("pack/one.txt", Some(b"1")), ("pack/two.txt", Some(b"2"))]));
}
