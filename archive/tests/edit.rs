//! Changing a zip or a 7z in place.

mod common;

use common::*;
use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
use winarchy_archive::{
    Archive, Control, Error, Result,
    create::{self, Items, Level},
    edit::Edit,
};
use zip::{AesMode, ZipWriter, unstable::write::FileOptionsExt};

type Files<'a> = &'a [(&'a str, &'a [u8])];

/// Bytes that do not compress.
fn noise(length: usize) -> Vec<u8> {
    let mut state = 0x9E37_79B9_u32;
    (0..length)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect()
}

const OLD: Files = &[("a.txt", b"first"), ("docs/b.txt", b"second"), ("docs/c.txt", b"third"), ("docs/deep/d.txt", b"fourth")];

/// Both formats, the 7z with everything in one solid block so that taking a file out packs the rest again.
fn both(temp: &Temp, files: Files) -> [PathBuf; 2] {
    [temp.file("x.zip", &zip_of(files, deflated())), temp.file("x.7z", &seven(&[files], None, false))]
}

fn index(archive: &Archive, name: &str) -> usize {
    archive.entries().iter().position(|entry| entry.path.join("/") == name).unwrap()
}

#[derive(Default)]
struct Wanted<'a> {
    remove: &'a [&'a str],
    rename: &'a [(&'a str, &'a str)],
    add: Files<'a>,
    folders: &'a [&'a str],
}

fn change_with(temp: &Temp, path: &Path, wanted: &Wanted, passwords: &[&str]) -> Result<()> {
    let passwords: Vec<String> = passwords.iter().map(|p| p.to_string()).collect();
    let archive = Archive::open(path, &passwords, false, &Control::default())?;
    let source = temp.root.join("sources");
    let _ = fs::remove_dir_all(&source);
    fs::create_dir(&source).unwrap();
    let mut add = Items::default();
    for (at, (name, bytes)) in wanted.add.iter().enumerate() {
        let file = source.join(format!("{at}.txt"));
        fs::write(&file, bytes).unwrap();
        let mut one = create::gather(&[file], &Control::default())?;
        one.list[0].name = name.to_string();
        add.list.append(&mut one.list);
    }
    let remove: Vec<usize> = wanted.remove.iter().map(|name| index(&archive, name)).collect();
    let rename: Vec<(usize, String)> = wanted.rename.iter().map(|(from, to)| (index(&archive, from), to.to_string())).collect();
    let folders: Vec<String> = wanted.folders.iter().map(|name| name.to_string()).collect();
    archive.edit(&Edit { remove: &remove, rename: &rename, add: &add, folders: &folders, level: Level::Normal }, &passwords, &Control::default())
}

fn change(temp: &Temp, path: &Path, wanted: &Wanted) -> Result<()> {
    change_with(temp, path, wanted, &[])
}

fn contents(path: &Path, passwords: &[&str]) -> BTreeMap<String, Option<Vec<u8>>> {
    let out = Temp::new();
    let all: Vec<String> = passwords.iter().map(|p| p.to_string()).collect();
    let archive = Archive::open(path, &all, false, &Control::default()).unwrap();
    let summary = extract(&out, &archive, passwords).unwrap();
    assert!(summary.damaged.is_empty(), "{:?}", summary.damaged);
    let found = snapshot(&out.dest);
    outside(path, passwords.first().copied());
    found
}

/// 7-Zip has to accept it too, where there is one.
fn outside(path: &Path, password: Option<&str>) {
    let exe = Path::new(&std::env::var_os("USERPROFILE").unwrap()).join(r"scoop\apps\7zip\current\7z.exe");
    if exe.is_file() {
        let out = Command::new(exe).arg("t").arg(format!("-p{}", password.unwrap_or("none"))).arg(path).output().unwrap();
        assert!(out.status.success(), "{}: {}", path.display(), String::from_utf8_lossy(&out.stdout));
    }
    if password.is_none() && path.extension().is_some_and(|e| e == "7z") {
        let out = Command::new(tar()).arg("-tf").arg(path).output().unwrap();
        assert!(out.status.success(), "tar, {}: {}", path.display(), String::from_utf8_lossy(&out.stderr));
    }
}

fn tar() -> PathBuf {
    Path::new(&std::env::var_os("SystemRoot").unwrap()).join(r"System32\tar.exe")
}

#[test]
fn a_seven_z_made_by_windows_stays_readable_by_it() {
    let temp = Temp::new();
    let from = temp.root.join("from");
    fs::create_dir_all(from.join("sub")).unwrap();
    for (name, text) in [("nota.txt", "a note"), ("vieja.txt", "old"), ("sub/c.txt", "gamma")] {
        fs::write(from.join(name), text).unwrap();
    }
    let path = temp.root.join("x.7z");
    assert!(Command::new(tar()).arg("-C").arg(&from).arg("-a").arg("-cf").arg(&path).args(["nota.txt", "vieja.txt", "sub"]).status().unwrap().success());
    change(&temp, &path, &Wanted { add: &[("new.txt", b"new")], ..Default::default() }).unwrap();
    contents(&path, &[]);
    change(&temp, &path, &Wanted { remove: &["vieja.txt"], folders: &["empty"], ..Default::default() }).unwrap();
    contents(&path, &[]);

    let bare = temp.file("bare.7z", &seven(&[OLD], None, false));
    change(&temp, &bare, &Wanted { add: &[("new.txt", b"new")], ..Default::default() }).unwrap();
    contents(&bare, &[]);
}

#[test]
fn hidden_and_read_only_are_kept() {
    let temp = Temp::new();
    let from = temp.root.join("from");
    fs::create_dir(&from).unwrap();
    fs::write(from.join("h.txt"), "h").unwrap();
    let attrib = |flags: [&str; 2]| assert!(Command::new("attrib").args(flags).arg(from.join("h.txt")).status().unwrap().success());
    attrib(["+h", "+r"]);
    let items = create::gather(std::slice::from_ref(&from), &Control::default()).unwrap();
    for (kind, name) in [(create::Kind::Zip, "x.zip"), (create::Kind::SevenZ, "x.7z")] {
        let path = temp.root.join(name);
        create::create(&items, &path, &create::Options { kind, level: Level::Normal, password: None, hide_names: false, part: None }, &Control::default()).unwrap();
        let archive = open(&path);
        assert_eq!(archive.entries()[index(&archive, "from/h.txt")].attributes, 3, "{name}");
        outside(&path, None);
    }
    attrib(["-h", "-r"]);
}

fn only(temp: &Temp, names: &[&str]) {
    let mut left: Vec<String> = fs::read_dir(&temp.root).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).filter(|n| !["dest", "records", "sources"].contains(&n.as_str())).collect();
    left.sort();
    assert_eq!(left, names, "something was left behind");
}

#[test]
fn files_are_added_replaced_renamed_and_taken_out() {
    let temp = Temp::new();
    for path in both(&temp, OLD) {
        change(
            &temp,
            &path,
            &Wanted { remove: &["docs/c.txt"], rename: &[("a.txt", "docs/ñandú.txt")], add: &[("new/e.txt", b"fifth"), ("DOCS/B.txt", b"second, again")], folders: &["empty"] },
        )
        .unwrap();
        let found = contents(&path, &[]);
        let files: BTreeMap<String, Option<Vec<u8>>> = found.iter().map(|(name, bytes)| (name.to_lowercase(), bytes.clone())).collect();
        assert_eq!(
            files,
            tree(&[
                ("docs", None),
                ("docs/b.txt", Some(b"second, again")),
                ("docs/deep", None),
                ("docs/deep/d.txt", Some(b"fourth")),
                ("docs/ñandú.txt", Some(b"first")),
                ("empty", None),
                ("new", None),
                ("new/e.txt", Some(b"fifth")),
            ]),
            "{}",
            path.display()
        );
    }
    only(&temp, &["x.7z", "x.zip"]);
}

#[test]
fn an_archive_can_be_emptied_and_filled_again() {
    let temp = Temp::new();
    for path in both(&temp, OLD) {
        change(&temp, &path, &Wanted { remove: &["a.txt", "docs/b.txt", "docs/c.txt", "docs/deep/d.txt"], ..Default::default() }).unwrap();
        assert_eq!(open(&path).entries().len(), 0, "{}", path.display());
        change(&temp, &path, &Wanted { add: &[("again.txt", b"again"), ("nothing.txt", b"")], ..Default::default() }).unwrap();
        assert_eq!(contents(&path, &[]), tree(&[("again.txt", Some(b"again")), ("nothing.txt", Some(b""))]), "{}", path.display());
    }
}

#[test]
fn a_taken_name_is_refused_and_nothing_changes() {
    let temp = Temp::new();
    for path in both(&temp, OLD) {
        let before = fs::read(&path).unwrap();
        let refused: [Wanted; 6] = [
            Wanted { rename: &[("a.txt", "docs/B.TXT")], ..Default::default() },
            Wanted { rename: &[("a.txt", "docs")], ..Default::default() },
            Wanted { rename: &[("a.txt", "docs/b.txt/inside.txt")], ..Default::default() },
            Wanted { add: &[("docs", b"a file where there is a folder")], ..Default::default() },
            Wanted { add: &[("a.txt/inside.txt", b"a folder where there is a file")], ..Default::default() },
            Wanted { folders: &["a.txt"], ..Default::default() },
        ];
        for wanted in refused {
            let error = change(&temp, &path, &wanted).unwrap_err();
            assert!(matches!(&error, Error::Io(why) if why.kind() == std::io::ErrorKind::AlreadyExists), "{error:?}");
            assert!(fs::read(&path).unwrap() == before);
        }
        // the name of what goes away in the same change is free, and so is its own in other letters
        change(&temp, &path, &Wanted { remove: &["docs/b.txt"], rename: &[("a.txt", "docs/b.txt"), ("docs/c.txt", "docs/C.txt")], ..Default::default() }).unwrap();
        assert_eq!(contents(&path, &[])["docs/b.txt"].as_deref(), Some(&b"first"[..]));
    }
    only(&temp, &["x.7z", "x.zip"]);
}

#[test]
fn a_name_windows_would_not_take_is_refused() {
    let temp = Temp::new();
    for path in both(&temp, OLD) {
        let before = fs::read(&path).unwrap();
        for name in ["../evil.txt", "C:/x.txt", "CON", "docs\\B.TXT", "/a", "a//b", "a/", "", "ends.", "a:b"] {
            for wanted in [Wanted { rename: &[("a.txt", name)], ..Default::default() }, Wanted { add: &[(name, b"x")], ..Default::default() }, Wanted { folders: &[name], ..Default::default() }] {
                let error = change(&temp, &path, &wanted).unwrap_err();
                assert!(matches!(&error, Error::Io(why) if why.kind() == std::io::ErrorKind::InvalidFilename), "{name}: {error:?}");
                assert!(fs::read(&path).unwrap() == before);
            }
        }
    }
    only(&temp, &["x.7z", "x.zip"]);
}

#[test]
fn names_that_only_differ_in_case_are_different_files() {
    let temp = Temp::new();
    for path in both(&temp, &[("README", b"upper"), ("readme", b"lower")]) {
        let error = change(&temp, &path, &Wanted { add: &[("ReadMe", b"new")], ..Default::default() }).unwrap_err();
        assert!(matches!(&error, Error::Io(why) if why.kind() == std::io::ErrorKind::AlreadyExists), "{error:?}");
        change(&temp, &path, &Wanted { add: &[("readme", b"longer")], ..Default::default() }).unwrap();
        let mut left: Vec<(String, u64)> = open(&path).entries().iter().map(|e| (e.shown.clone(), e.size)).collect();
        left.sort();
        assert_eq!(left, [("README".to_string(), 5), ("readme".to_string(), 6)], "{}", path.display());
    }
}

#[test]
fn a_folder_is_not_renamed_onto_another() {
    let temp = Temp::new();
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for folder in ["one", "two"] {
        writer.add_directory(folder, stored()).unwrap();
        writer.start_file(format!("{folder}/{folder}.txt"), stored()).unwrap();
    }
    let path = temp.file("x.zip", &writer.finish().unwrap().into_inner());
    let error = change(&temp, &path, &Wanted { rename: &[("one", "TWO"), ("one/one.txt", "TWO/one.txt")], ..Default::default() }).unwrap_err();
    assert!(matches!(&error, Error::Io(why) if why.kind() == std::io::ErrorKind::AlreadyExists), "{error:?}");
    // only in other letters, or to a name that is free, it is one folder
    change(&temp, &path, &Wanted { rename: &[("one", "ONE"), ("one/one.txt", "ONE/one.txt")], ..Default::default() }).unwrap();
    change(&temp, &path, &Wanted { rename: &[("ONE", "three"), ("ONE/one.txt", "three/one.txt")], ..Default::default() }).unwrap();
    assert_eq!(contents(&path, &[]), tree(&[("three", None), ("three/one.txt", Some(b"")), ("two", None), ("two/two.txt", Some(b""))]));
}

#[test]
fn a_zip_read_in_another_code_page_can_be_changed() {
    let temp = Temp::new();
    let mut zip = zip_of(&[("xx.txt", b"old"), ("b.txt", b"b")], stored());
    // 日 in code page 932
    while let Some(at) = zip.windows(6).position(|w| w == b"xx.txt") {
        zip[at..at + 2].copy_from_slice(&[0x93, 0xFA]);
    }
    let path = temp.file("x.zip", &zip);
    let read = || Archive::open_in(&path, &[], false, Some(932), &Control::default()).unwrap();
    let archive = read();
    let rename = [(index(&archive, "b.txt"), "本.txt".to_string())];
    archive.edit(&Edit { remove: &[], rename: &rename, add: &Items::default(), folders: &[], level: Level::Normal }, &[], &Control::default()).unwrap();
    let mut names: Vec<String> = read().entries().iter().map(|e| e.shown.clone()).collect();
    names.sort();
    assert_eq!(names, ["日.txt", "本.txt"]);
}

#[test]
fn what_someone_else_saved_meanwhile_is_not_lost() {
    use std::os::windows::fs::OpenOptionsExt;
    let temp = Temp::new();
    for path in both(&temp, OLD) {
        // this holds the place back, so the move has to be tried again and again
        let holder = fs::File::options().read(true).share_mode(3).open(&path).unwrap();
        let archive = open(&path);
        let work = std::thread::spawn(move || archive.edit(&Edit { remove: &[0], rename: &[], add: &Items::default(), folders: &[], level: Level::Normal }, &[], &Control::default()));
        let end = Instant::now() + Duration::from_secs(20);
        // the archive cannot be written until the edit is about to take its place
        let mut writer = loop {
            match fs::File::options().append(true).share_mode(3).open(&path) {
                Ok(file) => break file,
                Err(error) => assert!(Instant::now() < end, "{error}"),
            }
        };
        writer.write_all(b"saved").unwrap();
        drop((writer, holder));
        let error = work.join().unwrap().unwrap_err();
        assert!(matches!(&error, Error::Io(why) if why.kind() == std::io::ErrorKind::ResourceBusy), "{error:?}");
        assert!(fs::read(&path).unwrap().ends_with(b"saved"));
    }
    only(&temp, &["x.7z", "x.zip"]);
}

#[test]
fn of_two_edits_at_once_none_is_lost() {
    let temp = Temp::new();
    for path in both(&temp, OLD) {
        let mut done = 0;
        for round in 0..25 {
            let add = |name: String| {
                let own = Temp::new();
                move |path: &Path| change(&own, path, &Wanted { add: &[(&name, b"x")], ..Default::default() }).is_ok()
            };
            let (one, two) = (add(format!("{round}-one")), add(format!("{round}-two")));
            done += std::thread::scope(|scope| [scope.spawn(|| one(&path)), scope.spawn(|| two(&path))].map(|t| usize::from(t.join().unwrap()))).iter().sum::<usize>();
        }
        assert!(done >= 25);
        assert_eq!(open(&path).entries().iter().filter(|e| e.shown.contains('-')).count(), done, "{}", path.display());
    }
    only(&temp, &["x.7z", "x.zip"]);
}

#[test]
fn what_did_not_change_is_copied_byte_by_byte() {
    let temp = Temp::new();
    let noise = noise(200_000);
    let zip = temp.file("x.zip", &zip_of(&[("noise", &noise), ("gone", b"gone")], deflated()));
    let packed = {
        let mut archive = zip::ZipArchive::new(fs::File::open(&zip).unwrap()).unwrap();
        let mut raw = Vec::new();
        std::io::copy(&mut archive.by_index_raw(0).unwrap(), &mut raw).unwrap();
        raw
    };
    change(&temp, &zip, &Wanted { remove: &["gone"], ..Default::default() }).unwrap();
    find(&fs::read(&zip).unwrap(), &packed);
    // two blocks: only the one that loses a file is packed again
    let path = temp.file("x.7z", &seven(&[&[("noise", &noise)], &[("gone", b"gone"), ("stays", b"stays")]], None, false));
    let block = fs::read(&path).unwrap()[32..32 + 100_000].to_vec();
    assert_eq!(open(&path).repacked(&[1]), 5);
    assert_eq!(open(&path).repacked(&[0]), 0);
    change(&temp, &path, &Wanted { remove: &["gone"], ..Default::default() }).unwrap();
    find(&fs::read(&path).unwrap(), &block);
    assert_eq!(contents(&path, &[]), tree(&[("noise", Some(&noise)), ("stays", Some(b"stays"))]));
}

#[test]
fn a_protected_archive_stays_protected() {
    let temp = Temp::new();
    let aes = temp.file("aes.zip", &zip_of(OLD, deflated().with_aes_encryption(AesMode::Aes256, "clave ñ")));
    let old = temp.file("old.zip", &zip_of(OLD, deflated().with_deprecated_encryption("clave".as_bytes()).unwrap()));
    let shown = temp.file("shown.7z", &seven(&[OLD], Some("clave ñ"), false));
    let hidden = temp.file("hidden.7z", &seven(&[OLD], Some("clave ñ"), true));
    for (path, password) in [(&aes, "clave ñ"), (&old, "clave"), (&shown, "clave ñ"), (&hidden, "clave ñ")] {
        let add = Wanted { add: &[("e.txt", b"fifth")], ..Default::default() };
        let before = fs::read(path).unwrap();
        assert!(matches!(change(&temp, path, &add), Err(Error::NeedPassword)), "{}", path.display());
        assert!(matches!(change_with(&temp, path, &add, &["another"]), Err(Error::WrongPassword)), "{}", path.display());
        assert!(fs::read(path).unwrap() == before);
        let both = Wanted { remove: &["docs/b.txt"], rename: &[("a.txt", "z.txt")], ..add };
        change_with(&temp, path, &both, &["another", password]).unwrap();
        let archive = Archive::open(path, &[password.into()], false, &Control::default()).unwrap();
        assert!(archive.entries().iter().filter(|e| !e.dir).all(|e| e.encrypted), "{}", path.display());
        drop(archive);
        let found = contents(path, &[password]);
        assert_eq!(found["e.txt"].as_deref(), Some(&b"fifth"[..]));
        assert_eq!(found["z.txt"].as_deref(), Some(&b"first"[..]));
        assert_eq!(found["docs/deep/d.txt"].as_deref(), Some(&b"fourth"[..]));
        assert!(!found.contains_key("docs/b.txt"));
    }
    assert!(matches!(Archive::open(&hidden, &[], false, &Control::default()), Err(Error::NeedPassword)), "the names were left in the clear");
    // renaming only copies, but the list still has to be hidden
    change_with(&temp, &hidden, &Wanted { rename: &[("z.txt", "secret.txt")], ..Default::default() }, &["clave ñ"]).unwrap();
    assert!(matches!(Archive::open(&hidden, &[], false, &Control::default()), Err(Error::NeedPassword)));
    // a file can be taken out of a zip without its password
    change(&temp, &aes, &Wanted { remove: &["e.txt"], ..Default::default() }).unwrap();
}

#[test]
fn dates_attributes_comments_and_marks_stay() {
    let temp = Temp::new();
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let date = zip::DateTime::from_date_and_time(2011, 5, 6, 7, 8, 10).unwrap();
    writer.start_file("old.txt", deflated().last_modified_time(date).external_attributes(3)).unwrap();
    writer.write_all(b"old").unwrap();
    writer.set_comment("a comment").unwrap();
    let path = temp.file("x.zip", &writer.finish().unwrap().into_inner());
    let mark = PathBuf::from(format!("{}:Zone.Identifier", path.display()));
    fs::write(&mark, b"[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
    let created = path.metadata().unwrap().created().unwrap();
    // its own permissions, no longer those of the folder
    let own = ["/inheritance:d", "/grant", "*S-1-5-32-546:(R)"];
    assert!(Command::new("icacls").arg(&path).args(own).output().unwrap().status.success());
    assert!(Command::new("attrib").arg("+h").arg(&path).status().unwrap().success());
    let rights = |path: &Path| String::from_utf8_lossy(&Command::new("icacls").arg(path).output().unwrap().stdout).into_owned();
    let attributes = |path: &Path| std::os::windows::fs::MetadataExt::file_attributes(&path.metadata().unwrap());
    let attributes_before = attributes(&path);
    let (rights_before, was) = (rights(&path), open(&path).entries()[0].clone());
    std::thread::sleep(Duration::from_millis(50));
    change(&temp, &path, &Wanted { add: &[("new.txt", b"new")], ..Default::default() }).unwrap();
    let archive = open(&path);
    let now = &archive.entries()[index(&archive, "old.txt")];
    assert_eq!((now.modified, now.attributes, archive.comment()), (was.modified, was.attributes, "a comment"));
    assert_eq!(fs::read(&mark).unwrap(), b"[ZoneTransfer]\r\nZoneId=3\r\n");
    assert_eq!(path.metadata().unwrap().created().unwrap(), created);
    assert_eq!(rights(&path), rights_before);
    assert_eq!(attributes(&path), attributes_before);
}

#[test]
fn what_cannot_be_changed_says_so() {
    let temp = Temp::new();
    let zip = zip_of(OLD, deflated());
    let tar = temp.file("x.tar", &raw_tar(OLD));
    let part = temp.file("x.zip.001", &zip);
    let mut program = b"MZ".to_vec();
    program.resize(4096, 0);
    program.extend_from_slice(&seven(&[OLD], None, false));
    let program = temp.file("x.exe", &program);
    let mut twice = zip_of(&[("a.txt", b"1"), ("b.txt", b"2")], stored());
    while let Some(at) = twice.windows(5).position(|w| w == b"b.txt") {
        twice[at] = b'a';
    }
    let twice = temp.file("twice.zip", &twice);
    for path in [&tar, &part, &program, &twice] {
        let before = fs::read(path).unwrap();
        let archive = Archive::open(path, &[], true, &Control::default()).unwrap();
        assert!(archive.read_only().is_some(), "{}", path.display());
        let edit = Edit { remove: &[0], rename: &[], add: &Items::default(), folders: &[], level: Level::Normal };
        assert!(matches!(archive.edit(&edit, &[], &Control::default()), Err(Error::Unsupported(_))));
        assert!(fs::read(path).unwrap() == before);
    }
    let locked = temp.file("locked.zip", &zip);
    let mut rights = locked.metadata().unwrap().permissions();
    rights.set_readonly(true);
    fs::set_permissions(&locked, rights.clone()).unwrap();
    assert!(change(&temp, &locked, &Wanted { remove: &["a.txt"], ..Default::default() }).is_err());
    #[allow(clippy::permissions_set_readonly_false)]
    rights.set_readonly(false);
    fs::set_permissions(&locked, rights).unwrap();
    assert!(fs::read(&locked).unwrap() == zip);
    only(&temp, &["locked.zip", "twice.zip", "x.exe", "x.tar", "x.zip.001"]);
}

#[test]
fn a_damaged_block_is_not_packed_again() {
    let temp = Temp::new();
    let text: Vec<u8> = (0..50_000_u32).flat_map(|n| n.to_string().into_bytes()).collect();
    let mut bytes = seven(&[&[("gone", b"gone"), ("text", &text)]], None, false);
    bytes[5_000] ^= 0xFF;
    let path = temp.file("x.7z", &bytes);
    assert!(change(&temp, &path, &Wanted { remove: &["gone"], ..Default::default() }).is_err());
    assert!(fs::read(&path).unwrap() == bytes);
    only(&temp, &["x.7z"]);
}

#[test]
fn a_cancel_leaves_the_old_one() {
    let temp = Temp::new();
    for path in both(&temp, OLD) {
        let before = fs::read(&path).unwrap();
        let control = Control::default();
        control.cancel();
        let edit = Edit { remove: &[0], rename: &[], add: &Items::default(), folders: &[], level: Level::Normal };
        assert!(matches!(open(&path).edit(&edit, &[], &control), Err(Error::Canceled)));
        assert!(fs::read(&path).unwrap() == before);
    }
    only(&temp, &["x.7z", "x.zip"]);
}

#[test]
fn what_a_killed_process_left_is_taken_away_after_a_day() {
    let temp = Temp::new();
    let path = temp.file("x.zip", &zip_of(OLD, deflated()));
    let days = |name: &str, days: u64| {
        let left = temp.file(name, b"half");
        let at = std::time::SystemTime::now() - Duration::from_secs(days * 86_400);
        fs::File::options().write(true).open(&left).unwrap().set_modified(at).unwrap();
        left
    };
    days(".winarchy-new-1-0.tmp", 2);
    days(".winarchy-new-2-0.tmp", 0);
    days("mine.tmp", 9);
    let _open = fs::File::open(days(".winarchy-new-3-0.tmp", 2)).unwrap();
    change(&temp, &path, &Wanted { remove: &["a.txt"], ..Default::default() }).unwrap();
    only(&temp, &[".winarchy-new-2-0.tmp", ".winarchy-new-3-0.tmp", "mine.tmp", "x.zip"]);
}

/// The process that `killed_at_any_moment_it_is_whole` kills: it takes a file out and puts it back until it dies.
#[test]
#[ignore = "helper of killed_at_any_moment_it_is_whole"]
fn edits_forever() {
    let Some(path) = std::env::var_os("EDITED").map(PathBuf::from) else { return };
    let temp = Temp::new();
    let filler = [b'x'; 4_000];
    loop {
        // whoever was killed before may have left it either way
        if open(&path).entries().iter().any(|entry| entry.shown == "turn.txt") {
            change(&temp, &path, &Wanted { remove: &["turn.txt"], ..Default::default() }).unwrap();
        }
        change(&temp, &path, &Wanted { add: &[("turn.txt", &filler)], ..Default::default() }).unwrap();
    }
}

#[test]
fn killed_at_any_moment_it_is_whole() {
    let temp = Temp::new();
    let filler = [b'x'; 4_000];
    let noise = noise(300_000);
    for path in both(&temp, &[("stays.txt", b"stays"), ("noise", &noise), ("turn.txt", &filler)]) {
        let started = path.metadata().unwrap().modified().unwrap();
        for moment in 0..50_u64 {
            let mut child = Command::new(std::env::current_exe().unwrap()).args(["--ignored", "--exact", "--nocapture", "edits_forever"]).env("EDITED", &path).env("TMP", &temp.dest).stdout(std::process::Stdio::null()).spawn().unwrap();
            let end = Instant::now() + Duration::from_millis(120 + moment * 7);
            while Instant::now() < end {
                assert!(child.try_wait().unwrap().is_none(), "the editing process ended by itself");
                std::thread::sleep(Duration::from_millis(1));
            }
            child.kill().unwrap();
            child.wait().unwrap();
            let archive = open(&path);
            assert!(archive.test(&[], &Control::default()).unwrap().is_empty());
            let mut names: Vec<String> = archive.entries().iter().map(|e| e.shown.clone()).filter(|n| n != "turn.txt").collect();
            names.sort();
            assert_eq!(names, ["noise", "stays.txt"], "killed at moment {moment}");
        }
        assert!(path.metadata().unwrap().modified().unwrap() > started, "it never got to change anything");
    }
}
