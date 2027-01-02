mod common;

use common::*;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{RwLock, RwLockReadGuard, RwLockWriteGuard},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use winarchy_archive::{
    Archive, Codec, Control, Error, Result,
    create::{self, Kind, Level, Options},
};

const KINDS: [(Kind, &str); 5] =
    [(Kind::Zip, "a.zip"), (Kind::SevenZ, "a.7z"), (Kind::Tar(Codec::Gz), "a.tar.gz"), (Kind::Tar(Codec::Xz), "a.tar.xz"), (Kind::Tar(Codec::Zst), "a.tar.zst")];
const LEVELS: [Level; 4] = [Level::Store, Level::Fast, Level::Normal, Level::Max];
const PASSWORD: &str = "s3cret pass";

// The rayon pool is shared, so whatever times a cancel runs alone.
static LOAD: RwLock<()> = RwLock::new(());

fn busy() -> RwLockReadGuard<'static, ()> {
    LOAD.read().unwrap_or_else(|e| e.into_inner())
}

fn alone() -> RwLockWriteGuard<'static, ()> {
    LOAD.write().unwrap_or_else(|e| e.into_inner())
}

type Tree = BTreeMap<String, Option<Vec<u8>>>;

fn noise(length: usize, seed: u32) -> Vec<u8> {
    let mut state = seed | 1;
    let mut out = Vec::with_capacity(length + 4);
    while out.len() < length {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        out.extend_from_slice(&state.to_le_bytes());
    }
    out.truncate(length);
    out
}

fn text(length: usize) -> Vec<u8> {
    b"a line that repeats and therefore compresses well 0123456789\n".iter().copied().cycle().take(length).collect()
}

fn folder(temp: &Temp, name: &str) -> PathBuf {
    let path = temp.root.join(name);
    fs::create_dir_all(&path).unwrap();
    path
}

fn put(root: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, bytes).unwrap();
    path
}

fn names_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

fn make(sources: &[PathBuf], to: &Path, kind: Kind, level: Level, password: Option<&str>, hide_names: bool) -> Result<PathBuf> {
    let control = Control::default();
    let items = create::gather(sources, &control)?;
    create::create(&items, to, &Options { kind, level, password, hide_names, part: None }, &control)
}

/// A folder, a lone file, and a second file with the same name from another folder.
fn sample(temp: &Temp, unicode: bool) -> (Vec<PathBuf>, Tree) {
    let src = folder(temp, "src");
    let long = format!("{}.txt", "long-name-".repeat(11));
    let accented = if unicode { "ñandú € 日本.txt" } else { "plain.txt" };
    let deep = if unicode { "каталог/файл.bin" } else { "folder/file.bin" };
    let files: [(String, Vec<u8>); 5] = [
        ("noise.bin".into(), noise(150_000, 3)),
        ("sub/deeper/text.txt".into(), text(90_000)),
        ("sub/empty".into(), Vec::new()),
        (format!("sub/{long}"), b"long".to_vec()),
        (accented.into(), b"accents".to_vec()),
    ];
    for (name, bytes) in &files {
        put(&src.join("pack"), name, bytes);
    }
    put(&src.join("pack"), deep, &noise(3000, 5));
    fs::create_dir(src.join("pack/hollow")).unwrap();
    let single = put(&src.join("one"), "single.txt", b"first");
    let again = put(&src.join("two"), "single.txt", b"second");

    let mut expected: Tree = snapshot(&src.join("pack")).into_iter().map(|(n, b)| (format!("pack/{n}"), b)).collect();
    expected.insert("pack".into(), None);
    expected.insert("single.txt".into(), Some(b"first".to_vec()));
    expected.insert("single (2).txt".into(), Some(b"second".to_vec()));
    (vec![src.join("pack"), single, again], expected)
}

fn assert_tree(found: &Tree, expected: &Tree, what: &str) {
    let missing: Vec<_> = expected.iter().filter(|(n, b)| found.get(*n) != Some(b)).map(|(n, _)| n).collect();
    let extra: Vec<_> = found.keys().filter(|n| !expected.contains_key(*n)).collect();
    assert!(missing.is_empty() && extra.is_empty(), "{what}: missing or different {missing:?}, unexpected {extra:?}");
}

fn tool(candidates: &[(&str, &str)]) -> Option<PathBuf> {
    let found = candidates.iter().filter_map(|(base, rest)| Some(PathBuf::from(std::env::var_os(base)?).join(rest))).find(|p| p.is_file());
    if found.is_none() {
        eprintln!("external check skipped, not installed: {}", candidates[0].1);
    }
    found
}

/// 7-Zip, WinRAR and Windows' tar turn text into the code page of the PC: past ASCII they only agree with us under UTF-8.
fn readable_outside(text: &str) -> bool {
    text.is_ascii() || unsafe { windows_sys::Win32::Globalization::GetACP() } == 65001
}

fn seven_zip() -> Option<PathBuf> {
    tool(&[("USERPROFILE", r"scoop\apps\7zip\current\7z.exe"), ("ProgramFiles", r"7-Zip\7z.exe")])
}

fn winrar() -> Option<PathBuf> {
    tool(&[("ProgramFiles", r"WinRAR\WinRAR.exe")])
}

fn bsdtar() -> Option<PathBuf> {
    tool(&[("SystemRoot", r"System32\tar.exe")])
}

fn succeeds(command: &mut Command, what: &str) {
    let done = command.stdin(Stdio::null()).output().unwrap();
    assert!(
        done.status.success(),
        "{what} failed ({}): {}{}",
        done.status,
        String::from_utf8_lossy(&done.stdout),
        String::from_utf8_lossy(&done.stderr)
    );
}

fn switch(prefix: &str, value: impl AsRef<std::ffi::OsStr>) -> std::ffi::OsString {
    let mut all = std::ffi::OsString::from(prefix);
    all.push(value);
    all
}

fn check_own(temp: &Temp, archive: &Path, password: Option<&str>, expected: &Tree, what: &str) {
    let passwords: Vec<String> = password.iter().map(|p| p.to_string()).collect();
    let opened = Archive::open(archive, &passwords, false, &Control::default()).unwrap();
    assert!(opened.test(&passwords, &Control::default()).unwrap().is_empty(), "{what}: own test found damage");
    let slices: Vec<&str> = password.into_iter().collect();
    extract(temp, &opened, &slices).unwrap();
    assert_tree(&snapshot(&temp.dest), expected, &format!("{what}, own reader"));
}

fn check_seven(temp: &Temp, archive: &Path, kind: Kind, password: Option<&str>, expected: &Tree, what: &str) {
    let Some(exe) = seven_zip() else { return };
    let password = switch("-p", password.unwrap_or(""));
    succeeds(Command::new(&exe).arg("t").arg(&password).arg(archive), &format!("{what}: 7z t"));
    let out = folder(temp, "by-7z");
    let first = if matches!(kind, Kind::Tar(_)) { folder(temp, "by-7z-stage") } else { out.clone() };
    succeeds(Command::new(&exe).args(["x", "-y"]).arg(&password).arg(switch("-o", &first)).arg(archive), &format!("{what}: 7z x"));
    if matches!(kind, Kind::Tar(_)) {
        let inner = first.join(&names_in(&first)[0]);
        succeeds(Command::new(&exe).args(["x", "-y"]).arg(switch("-o", &out)).arg(inner), &format!("{what}: 7z x of the tar"));
    }
    assert_tree(&snapshot(&out), expected, &format!("{what}, 7-Zip"));
}

fn check_winrar(temp: &Temp, archive: &Path, password: Option<&str>, expected: &Tree, what: &str) {
    let Some(exe) = winrar() else { return };
    let out = folder(temp, "by-winrar");
    let mut into = out.clone().into_os_string();
    into.push("\\");
    let password = password.map_or_else(|| "-p-".into(), |p| switch("-p", p));
    succeeds(Command::new(exe).args(["x", "-ibck", "-inul", "-y"]).arg(password).arg(archive).arg(into), &format!("{what}: WinRAR x"));
    assert_tree(&snapshot(&out), expected, &format!("{what}, WinRAR"));
}

fn check_bsdtar(temp: &Temp, archive: &Path, expected: &Tree, what: &str) {
    let Some(exe) = bsdtar() else { return };
    let out = folder(temp, "by-bsdtar");
    succeeds(Command::new(exe).arg("-xf").arg(archive).arg("-C").arg(&out), &format!("{what}: tar -xf"));
    assert_tree(&snapshot(&out), expected, &format!("{what}, bsdtar"));
}

// ---- roundtrips ----

fn roundtrip(kind: Kind, name: &str) {
    let _load = busy();
    for level in LEVELS {
        let temp = Temp::new();
        let (sources, expected) = sample(&temp, true);
        let what = format!("{kind:?} {level:?}");
        let to = folder(&temp, "out").join(name);

        let made = make(&sources, &to, kind, level, None, false).unwrap();

        assert_eq!(made, to);
        assert_eq!(names_in(&temp.root.join("out")), [name]);
        check_own(&temp, &made, None, &expected, &what);
        check_seven(&temp, &made, kind, None, &expected, &what);
        if matches!(kind, Kind::Zip | Kind::SevenZ) {
            check_winrar(&temp, &made, None, &expected, &what);
        }
    }
}

#[test]
fn zip_roundtrips_at_every_level() {
    roundtrip(KINDS[0].0, KINDS[0].1);
}

#[test]
fn seven_z_roundtrips_at_every_level() {
    roundtrip(KINDS[1].0, KINDS[1].1);
}

#[test]
fn tar_gz_roundtrips_at_every_level() {
    roundtrip(KINDS[2].0, KINDS[2].1);
}

#[test]
fn tar_xz_roundtrips_at_every_level() {
    roundtrip(KINDS[3].0, KINDS[3].1);
}

#[test]
fn tar_zst_roundtrips_at_every_level() {
    roundtrip(KINDS[4].0, KINDS[4].1);
}

fn bsdtar_reads(kind: Kind, name: &str, unicode: bool) {
    let _load = busy();
    let temp = Temp::new();
    let (sources, expected) = sample(&temp, unicode);
    let made = make(&sources, &folder(&temp, "out").join(name), kind, Level::Normal, None, false).unwrap();
    if !unicode || readable_outside("ñ") {
        check_bsdtar(&temp, &made, &expected, name);
    }
}

#[test]
fn windows_tar_reads_zip_and_tar_with_ascii_names() {
    for (kind, name) in KINDS {
        if kind != Kind::SevenZ {
            bsdtar_reads(kind, name, false);
        }
    }
}

#[test]
fn windows_tar_reads_a_zip_with_non_ascii_names() {
    bsdtar_reads(Kind::Zip, "a.zip", true);
}

#[test]
fn windows_tar_reads_a_tar_gz_with_non_ascii_names() {
    bsdtar_reads(Kind::Tar(Codec::Gz), "a.tar.gz", true);
}

#[test]
fn a_single_file_is_the_only_entry() {
    let _load = busy();
    for (kind, name) in KINDS {
        let temp = Temp::new();
        let source = temp.file("only.txt", b"only");
        let made = make(&[source], &folder(&temp, "out").join(name), kind, Level::Normal, None, false).unwrap();
        check_own(&temp, &made, None, &tree(&[("only.txt", Some(b"only"))]), name);
    }
}

#[test]
fn only_empty_files_and_folders_roundtrip() {
    let _load = busy();
    for (kind, name) in KINDS {
        let temp = Temp::new();
        let src = folder(&temp, "src");
        put(&src.join("bare"), "nothing", b"");
        fs::create_dir(src.join("bare/hollow")).unwrap();
        let expected = tree(&[("bare", None), ("bare/nothing", Some(b"")), ("bare/hollow", None)]);
        let made = make(&[src.join("bare")], &folder(&temp, "out").join(name), kind, Level::Normal, None, false).unwrap();
        check_own(&temp, &made, None, &expected, name);
        check_seven(&temp, &made, kind, None, &expected, name);
    }
}

// ---- files over the parallel threshold ----

#[test]
fn a_file_that_only_starts_like_noise_still_shrinks() {
    let temp = Temp::new();
    let src = folder(&temp, "src");
    // under and over the parallel threshold
    for length in [4 << 20, 40 << 20] {
        let mut data = noise(length / 4, 9);
        data.extend(text(length - length / 4));
        let source = put(&src, "mixed.bin", &data);
        let made = make(&[source], &folder(&temp, "out").join(format!("{length}.zip")), Kind::Zip, Level::Normal, None, false).unwrap();
        let size = fs::metadata(made).unwrap().len() as usize;
        assert!(size < length / 3, "{size} of {length}");
    }
}

fn big_files(kind: Kind, name: &str, level: Level, password: Option<&str>) {
    let _load = busy();
    let temp = Temp::new();
    let src = folder(&temp, "src");
    // a whole number of blocks, and one that is not
    let shrinking = text(33 << 20);
    let fixed = noise((33 << 20) + 12345, 9);
    let sources = [put(&src, "big.txt", &shrinking), put(&src, "big.bin", &fixed), put(&src, "after.txt", b"after")];
    let expected = tree(&[("big.txt", Some(&shrinking)), ("big.bin", Some(&fixed)), ("after.txt", Some(b"after"))]);

    let made = make(&sources, &folder(&temp, "out").join(name), kind, level, password, false).unwrap();

    assert_eq!(names_in(&temp.root.join("out")), [name], "a spool or temporary file was left");
    let size = fs::metadata(&made).unwrap().len();
    if level != Level::Store {
        assert!(size < 36 << 20, "the compressible file did not shrink: {size}");
    }
    check_own(&temp, &made, password, &expected, name);
    check_seven(&temp, &made, kind, password, &expected, name);
    if kind == Kind::Zip {
        check_winrar(&temp, &made, password, &expected, name);
        if password.is_none() {
            check_bsdtar(&temp, &made, &expected, name);
        }
    }
}

#[test]
fn zip_files_over_32_mib_roundtrip() {
    big_files(Kind::Zip, "a.zip", Level::Normal, None);
}

#[test]
fn zip_files_over_32_mib_roundtrip_when_stored() {
    big_files(Kind::Zip, "a.zip", Level::Store, None);
}

#[test]
fn zip_files_over_32_mib_roundtrip_with_a_password() {
    big_files(Kind::Zip, "a.zip", Level::Fast, Some(PASSWORD));
}

#[test]
fn tar_gz_files_over_32_mib_roundtrip() {
    big_files(Kind::Tar(Codec::Gz), "a.tar.gz", Level::Fast, None);
}

#[test]
fn seven_z_files_over_32_mib_roundtrip() {
    big_files(Kind::SevenZ, "a.7z", Level::Fast, None);
}

// ---- passwords ----

fn encrypted(kind: Kind, name: &str, password: &str, hide_names: bool) {
    let _load = busy();
    for level in [Level::Store, Level::Normal] {
        let temp = Temp::new();
        let (sources, expected) = sample(&temp, true);
        let what = format!("{kind:?} {level:?} hide_names={hide_names}");
        let made = make(&sources, &folder(&temp, "out").join(name), kind, level, Some(password), hide_names).unwrap();
        check_own(&temp, &made, Some(password), &expected, &what);
        if kind == Kind::SevenZ || readable_outside(password) {
            check_seven(&temp, &made, kind, Some(password), &expected, &what);
            check_winrar(&temp, &made, Some(password), &expected, &what);
        }
    }
}

#[test]
fn zip_with_a_password_roundtrips() {
    encrypted(Kind::Zip, "a.zip", PASSWORD, false);
}

#[test]
fn zip_with_a_non_ascii_password_roundtrips() {
    encrypted(Kind::Zip, "a.zip", "contraseña €日", false);
}

#[test]
fn seven_z_with_a_non_ascii_password_roundtrips() {
    encrypted(Kind::SevenZ, "a.7z", "contraseña €日", false);
}

#[test]
fn seven_z_with_hidden_names_roundtrips() {
    encrypted(Kind::SevenZ, "a.7z", PASSWORD, true);
}

#[test]
fn a_wrong_or_missing_password_extracts_nothing() {
    let _load = busy();
    for (kind, name) in [(Kind::Zip, "a.zip"), (Kind::SevenZ, "a.7z")] {
        let temp = Temp::new();
        let source = temp.file("secret.txt", &text(5000));
        let made = make(&[source], &folder(&temp, "out").join(name), kind, Level::Normal, Some(PASSWORD), false).unwrap();
        let opened = open(&made);

        assert!(matches!(extract(&temp, &opened, &["wrong"]), Err(Error::WrongPassword)), "{name}: wrong password");
        assert!(matches!(extract(&temp, &opened, &[]), Err(Error::NeedPassword)), "{name}: no password");
        assert_tree(&snapshot(&temp.dest), &tree(&[]), name);
        if let Some(exe) = seven_zip() {
            let status = Command::new(exe).args(["t", "-pwrong"]).arg(&made).stdin(Stdio::null()).output().unwrap().status;
            assert!(!status.success(), "{name}: 7-Zip accepted a wrong password");
        }
    }
}

#[test]
fn seven_z_shows_names_without_the_password_only_when_not_hidden() {
    let _load = busy();
    for hide_names in [false, true] {
        let temp = Temp::new();
        let source = temp.file("visible-name.txt", b"content");
        let made = make(&[source], &folder(&temp, "out").join("a.7z"), Kind::SevenZ, Level::Normal, Some(PASSWORD), hide_names).unwrap();

        let opened = Archive::open(&made, &[], false, &Control::default());
        if hide_names {
            assert!(matches!(opened, Err(Error::NeedPassword)));
        } else {
            assert_eq!(opened.unwrap().entries()[0].shown, "visible-name.txt");
        }
        if let Some(exe) = seven_zip() {
            let listed = Command::new(exe).args(["l", "-p"]).arg(&made).stdin(Stdio::null()).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&listed.stdout).contains("visible-name"), !hide_names);
        }
    }
}

// ---- never overwrite ----

#[test]
fn a_taken_destination_gets_a_number_and_stays_untouched() {
    let _load = busy();
    for (kind, name) in KINDS {
        let temp = Temp::new();
        let source = temp.file("s.txt", b"new");
        let out = folder(&temp, "out");
        let original = put(&out, name, b"original");
        let second = create::create(
            &create::gather(std::slice::from_ref(&source), &Control::default()).unwrap(),
            &original,
            &Options { kind, level: Level::Fast, password: None, hide_names: false, part: None },
            &Control::default(),
        )
        .unwrap();
        let third = make(&[source], &original, kind, Level::Fast, None, false).unwrap();

        let (stem, extension) = name.rsplit_once('.').unwrap();
        assert_eq!(second, out.join(format!("{stem} (2).{extension}")));
        assert_eq!(third, out.join(format!("{stem} (3).{extension}")));
        assert_eq!(fs::read(&original).unwrap(), b"original");
        check_own(&temp, &third, None, &tree(&[("s.txt", Some(b"new"))]), name);
    }
}

#[test]
fn a_folder_with_the_destination_name_is_not_replaced() {
    let _load = busy();
    let temp = Temp::new();
    let out = folder(&temp, "out");
    fs::create_dir(out.join("a.zip")).unwrap();
    let made = make(&[temp.file("s.txt", b"new")], &out.join("a.zip"), Kind::Zip, Level::Fast, None, false).unwrap();
    assert_eq!(made, out.join("a (2).zip"));
    assert!(out.join("a.zip").is_dir());
}

#[test]
fn an_archive_inside_its_own_source_does_not_contain_itself() {
    let _load = busy();
    for (kind, name) in KINDS {
        let temp = Temp::new();
        let src = folder(&temp, "src");
        put(&src, "keep.txt", b"keep");
        let made = make(std::slice::from_ref(&src), &src.join(name), kind, Level::Fast, None, false).unwrap();
        check_own(&temp, &made, None, &tree(&[("src", None), ("src/keep.txt", Some(b"keep"))]), name);
    }
}

#[test]
fn kinds_that_are_only_read_leave_nothing() {
    let _load = busy();
    for codec in [Codec::Plain, Codec::Bz2] {
        let temp = Temp::new();
        let out = folder(&temp, "out");
        let result = make(&[temp.file("s.txt", b"x")], &out.join("a.tar"), Kind::Tar(codec), Level::Normal, None, false);
        assert!(matches!(result, Err(Error::Unsupported(_))), "{codec:?}: {result:?}");
        assert!(names_in(&out).is_empty());
    }
}

// ---- failures ----

fn locked_source(kind: Kind, name: &str, size: usize) {
    let _load = busy();
    let temp = Temp::new();
    let src = folder(&temp, "src");
    put(&src, "fine.txt", b"fine");
    let locked = put(&src, "locked-one.txt", &text(size));
    let out = folder(&temp, "out");
    let control = Control::default();
    let items = create::gather(std::slice::from_ref(&src), &control).unwrap();
    // locked after gathering: one locked before is only listed, see the next test
    let held = fs::OpenOptions::new().read(true).share_mode(0).open(&locked).unwrap();

    let result = create::create(&items, &out.join(name), &Options { kind, level: Level::Fast, password: None, hide_names: false, part: None }, &control);
    drop(held);

    let Err(Error::Io(error)) = result else { panic!("{name}: {result:?}") };
    assert!(error.to_string().contains("locked-one.txt"), "{name}: the error does not name the file: {error}");
    assert!(names_in(&out).is_empty(), "{name}: left {:?}", names_in(&out));
}

#[test]
fn an_unreadable_small_file_fails_the_zip_and_leaves_nothing() {
    locked_source(Kind::Zip, "a.zip", 5000);
}

#[test]
fn an_unreadable_big_file_fails_the_zip_and_leaves_nothing() {
    locked_source(Kind::Zip, "a.zip", 33 << 20);
}

#[test]
fn an_unreadable_file_fails_the_7z_and_leaves_nothing() {
    locked_source(Kind::SevenZ, "a.7z", 5000);
}

#[test]
fn an_unreadable_file_fails_every_tar_and_leaves_nothing() {
    for (kind, name) in &KINDS[2..] {
        locked_source(*kind, name, 5000);
    }
}

#[test]
fn a_file_locked_when_gathering_is_listed_and_the_rest_is_packed() {
    let _load = busy();
    let temp = Temp::new();
    let src = folder(&temp, "src");
    put(&src, "fine.txt", b"fine");
    let locked = put(&src, "locked-one.txt", b"secret");
    let held = fs::OpenOptions::new().read(true).share_mode(0).open(&locked).unwrap();
    let control = Control::default();
    let items = create::gather(std::slice::from_ref(&src), &control).unwrap();
    drop(held);

    assert_eq!(items.unreadable, vec![locked]);
    assert_eq!((items.files, items.bytes), (1, 4));
}

// ---- cancel ----

#[derive(Clone, Copy, Debug)]
enum When {
    Reading,
    Paused,
    AllRead,
}

// An unoptimized encoder is several times slower between two checks.
const PROMPT: Duration = Duration::from_millis(if cfg!(debug_assertions) { 2000 } else { 300 });

/// Returns how long `create` took to come back after the cancel.
fn cancel_latency(sources: &[PathBuf], out: &Path, name: &str, kind: Kind, level: Level, when: When) -> std::result::Result<Duration, String> {
    let control = Control::default();
    let items = create::gather(sources, &control).unwrap();
    let threshold = if matches!(when, When::AllRead) { items.bytes } else { 8 << 20 };
    let finished = std::sync::atomic::AtomicBool::new(false);
    let (result, latency) = std::thread::scope(|scope| {
        let canceller = scope.spawn(|| {
            while control.done() < threshold && !finished.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::yield_now();
            }
            if matches!(when, When::Paused) {
                control.set_paused(true);
                std::thread::sleep(Duration::from_millis(500));
                assert!(!finished.load(std::sync::atomic::Ordering::Relaxed), "it did not stay paused");
            }
            assert!(!names_in(out).is_empty() || finished.load(std::sync::atomic::Ordering::Relaxed), "nothing was being written");
            let at = Instant::now();
            control.cancel();
            at
        });
        let result = create::create(&items, &out.join(name), &Options { kind, level, password: None, hide_names: false, part: None }, &control);
        let back = Instant::now();
        finished.store(true, std::sync::atomic::Ordering::Relaxed);
        let at = canceller.join().unwrap();
        (result, back.saturating_duration_since(at))
    });
    if !matches!(result, Err(Error::Canceled)) {
        return Err(format!("returned {result:?}"));
    }
    if !names_in(out).is_empty() {
        return Err(format!("left {:?}", names_in(out)));
    }
    Ok(latency)
}

fn cancels(kind: Kind, name: &str, when: When) {
    let _load = alone();
    let temp = Temp::new();
    let src = folder(&temp, "src");
    put(&src, "1.txt", &text(40 << 20));
    put(&src, "2.bin", &noise(40 << 20, 11));
    put(&src, "3.txt", &text(20 << 20));
    let out = folder(&temp, "out");
    let mut failures = Vec::new();
    for level in [Level::Normal, Level::Max] {
        let run = || cancel_latency(std::slice::from_ref(&src), &out, name, kind, level, when);
        let mut result = run();
        // on a busy machine the archive can be published before the canceller gets to run
        for _ in 0..5 {
            if matches!(when, When::AllRead) && matches!(&result, Err(why) if why.starts_with("returned Ok")) {
                eprintln!("cancel {kind:?} {level:?} came after publishing, retrying");
                fs::remove_file(out.join(name)).unwrap();
                result = run();
            }
        }
        match result {
            Ok(latency) => {
                eprintln!("cancel {kind:?} {level:?} {when:?}: {latency:?}");
                if latency >= PROMPT {
                    failures.push(format!("{level:?}: took {latency:?}"));
                }
            }
            Err(why) => failures.push(format!("{level:?}: {why}")),
        }
    }
    assert!(failures.is_empty(), "{kind:?} {when:?}: {failures:?}");
}

macro_rules! cancel_tests {
    ($($test:ident: $index:expr, $when:ident;)*) => {$(
        #[test]
        fn $test() {
            cancels(KINDS[$index].0, KINDS[$index].1, When::$when);
        }
    )*};
}

cancel_tests! {
    cancel_zip_while_reading: 0, Reading;
    cancel_zip_while_paused: 0, Paused;
    cancel_zip_after_the_last_read: 0, AllRead;
    cancel_7z_while_reading: 1, Reading;
    cancel_7z_while_paused: 1, Paused;
    cancel_7z_after_the_last_read: 1, AllRead;
    cancel_tar_gz_while_reading: 2, Reading;
    cancel_tar_gz_while_paused: 2, Paused;
    cancel_tar_gz_after_the_last_read: 2, AllRead;
    cancel_tar_xz_while_reading: 3, Reading;
    cancel_tar_xz_while_paused: 3, Paused;
    cancel_tar_xz_after_the_last_read: 3, AllRead;
    cancel_tar_zst_while_reading: 4, Reading;
    cancel_tar_zst_while_paused: 4, Paused;
    cancel_tar_zst_after_the_last_read: 4, AllRead;
}

#[test]
fn cancel_zip_of_many_small_files() {
    let _load = alone();
    let temp = Temp::new();
    let src = folder(&temp, "src");
    let bytes = text(1 << 20);
    for number in 0..100 {
        put(&src, &format!("{number}.txt"), &bytes);
    }
    let out = folder(&temp, "out");
    let latency = cancel_latency(std::slice::from_ref(&src), &out, "a.zip", Kind::Zip, Level::Max, When::Reading).unwrap();
    assert!(latency < PROMPT, "took {latency:?}");
}

// ---- killed process ----

const CHILD: &str = "WINARCHY_TEST_CREATE_CHILD";

/// Not a test of its own: the process that `killing_the_process_leaves_nothing` kills.
#[test]
#[ignore]
fn child_that_creates_until_killed() {
    let Ok(wanted) = std::env::var(CHILD) else { return };
    let root = PathBuf::from(std::env::var("WINARCHY_TEST_CREATE_ROOT").unwrap());
    let (kind, name) = KINDS[wanted.parse::<usize>().unwrap()];
    let control = Control::default();
    let items = create::gather(&[root.join("src")], &control).unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while control.done() < 8 << 20 {
                std::thread::yield_now();
            }
            control.set_paused(true);
            fs::write(root.join("ready"), b"").unwrap();
            std::thread::sleep(Duration::from_secs(60));
            control.cancel();
            control.set_paused(false);
        });
        let _ = create::create(&items, &root.join("out").join(name), &Options { kind, level: Level::Fast, password: None, hide_names: false, part: None }, &control);
    });
}

#[test]
fn killing_the_process_leaves_nothing() {
    let _load = busy();
    for (index, (kind, name)) in KINDS.iter().enumerate() {
        let temp = Temp::new();
        put(&folder(&temp, "src"), "big.txt", &text(40 << 20));
        let out = folder(&temp, "out");
        // on a busy machine the child can finish before its pause lands: that run proves nothing
        let during = (0..10).find_map(|_| {
            let _ = fs::remove_file(temp.root.join("ready"));
            let _ = fs::remove_file(out.join(name));
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "child_that_creates_until_killed", "--ignored"])
                .env(CHILD, index.to_string())
                .env("WINARCHY_TEST_CREATE_ROOT", &temp.root)
                .stdout(Stdio::null())
                .spawn()
                .unwrap();
            let started = Instant::now();
            while !temp.root.join("ready").exists() && started.elapsed() < Duration::from_secs(30) {
                std::thread::sleep(Duration::from_millis(20));
            }
            let during = names_in(&out);
            child.kill().unwrap();
            child.wait().unwrap();
            (!out.join(name).exists()).then_some(during)
        });

        assert!(during.is_some_and(|names| !names.is_empty()), "{kind:?}: the child was not writing when killed");
        assert!(names_in(&out).is_empty(), "{kind:?}: left {:?}", names_in(&out));
    }
}

// ---- links and times ----

#[test]
fn links_are_skipped_and_listed() {
    let _load = busy();
    let temp = Temp::new();
    let src = folder(&temp, "src");
    put(&src, "kept.txt", b"kept");
    let outside = folder(&temp, "outside");
    put(&outside, "private.txt", b"private");
    let inner = src.join("junction");
    junction(&inner, &outside);
    let top = temp.root.join("top-junction");
    junction(&top, &outside);
    let mut links = vec![inner];
    // needs developer mode or elevation
    if std::os::windows::fs::symlink_file(outside.join("private.txt"), src.join("symlink.txt")).is_ok() {
        links.push(src.join("symlink.txt"));
    } else {
        eprintln!("file symlink not checked: no privilege to make one");
    }
    links.push(top.clone());

    let control = Control::default();
    let items = create::gather(&[src, top], &control).unwrap();
    let made = create::create(&items, &folder(&temp, "out").join("a.zip"), &Options { kind: Kind::Zip, level: Level::Fast, password: None, hide_names: false, part: None }, &control).unwrap();

    assert_eq!(items.skipped, links);
    assert_eq!((items.files, items.bytes), (1, 4));
    check_own(&temp, &made, None, &tree(&[("src", None), ("src/kept.txt", Some(b"kept"))]), "links");
}

#[test]
fn file_times_survive() {
    let _load = busy();
    let when = UNIX_EPOCH + Duration::from_millis(981_173_107_500);
    for (kind, name) in KINDS {
        let temp = Temp::new();
        let src = folder(&temp, "src");
        let sources = [put(&src, "small.txt", b"small"), put(&src, "big.txt", &text(33 << 20))];
        for source in &sources {
            File::options().write(true).open(source).unwrap().set_modified(when).unwrap();
        }
        let made = make(&sources, &folder(&temp, "out").join(name), kind, Level::Fast, None, false).unwrap();
        extract(&temp, &open(&made), &[]).unwrap();
        let mut readers = vec![temp.dest.clone()];
        if let (Some(exe), false) = (seven_zip(), matches!(kind, Kind::Tar(_))) {
            let by_seven = folder(&temp, "by-7z");
            succeeds(Command::new(exe).args(["x", "-y"]).arg(switch("-o", &by_seven)).arg(&made), name);
            readers.push(by_seven);
        }
        for reader in readers {
            for file in ["small.txt", "big.txt"] {
                let found: SystemTime = fs::metadata(reader.join(file)).unwrap().modified().unwrap();
                let off = found.duration_since(when).unwrap_or_else(|e| e.duration());
                assert!(off <= Duration::from_secs(2), "{name} {file}: off by {off:?} in {}", reader.display());
            }
        }
    }
}

// ---- zip64 ----

#[test]
#[ignore = "reads more than 4 GiB; run with --release"]
fn a_file_over_4_gib_makes_a_valid_zip64() {
    let _load = busy();
    let temp = Temp::new();
    let big = temp.file("huge.bin", b"");
    succeeds(Command::new("fsutil").args(["sparse", "setflag"]).arg(&big), "fsutil sparse");
    let size = (4u64 << 30) + (64 << 20) + 7;
    File::options().write(true).open(&big).unwrap().set_len(size).unwrap();
    let after = temp.file("after.txt", b"after");

    let made = make(&[big, after], &folder(&temp, "out").join("a.zip"), Kind::Zip, Level::Fast, None, false).unwrap();

    let opened = open(&made);
    assert_eq!(opened.entries()[0].size, size);
    assert!(opened.test(&[], &Control::default()).unwrap().is_empty());
    if let Some(exe) = seven_zip() {
        succeeds(Command::new(exe).arg("t").arg(&made), "7z t");
    }
}

#[test]
fn a_destination_past_260_characters_works() {
    let _load = busy();
    let temp = Temp::new();
    let source = put(&temp.root, "a.txt", b"deep");
    let deep = folder(&temp, &["d".repeat(100), "e".repeat(100), "f".repeat(100)].join("\\"));
    for (kind, name) in [KINDS[0], KINDS[1]] {
        let made = make(std::slice::from_ref(&source), &deep.join(name), kind, Level::Normal, None, false).unwrap();
        assert!(made.as_os_str().len() > 260 && made.is_file());
    }
    assert_eq!(names_in(&deep), ["a.7z", "a.zip"]);
}

#[test]
fn zip_fast_a_big_file_that_starts_compressible_and_turns_to_noise_roundtrips() {
    let _load = busy();
    let temp = Temp::new();
    let mut bytes = text(1 << 16);
    bytes.extend(noise((32 << 20) + 1 - (1 << 16), 21));
    let source = put(&folder(&temp, "src"), "mixed.bin", &bytes);

    let made = make(&[source], &folder(&temp, "out").join("a.zip"), Kind::Zip, Level::Fast, None, false).unwrap();

    check_own(&temp, &made, None, &tree(&[("mixed.bin", Some(&bytes))]), "mixed");
}

#[test]
fn gather_leaves_out_thumbnail_caches_and_folder_settings() {
    let temp = Temp::new();
    let src = folder(&temp, "src");
    for name in ["Thumbs.db", "desktop.ini", "sub/THUMBS.DB", "sub/Desktop.ini"] {
        put(&src, name, b"leftover");
    }
    put(&src, "sub/kept.db", b"kept");

    let items = create::gather(std::slice::from_ref(&src), &Control::default()).unwrap();

    assert_eq!(items.list.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["src", "src/sub", "src/sub/kept.db"]);
    assert_eq!((items.files, items.bytes), (1, 4));

    // chosen by hand it goes in: a cut and paste recycles the original
    let chosen = create::gather(&[src.join("Thumbs.db")], &Control::default()).unwrap();
    assert_eq!(chosen.list.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["Thumbs.db"]);
}

#[test]
fn a_small_file_that_grows_past_the_big_limit_after_gathering_fails_the_zip() {
    let _load = busy();
    let temp = Temp::new();
    let src = folder(&temp, "src");
    let grown = put(&src, "log.txt", b"short");
    let out = folder(&temp, "out");
    let control = Control::default();
    let items = create::gather(std::slice::from_ref(&src), &control).unwrap();
    fs::write(&grown, vec![0; 33 << 20]).unwrap();

    let result = create::create(&items, &out.join("a.zip"), &Options { kind: Kind::Zip, level: Level::Fast, password: None, hide_names: false, part: None }, &control);

    let Err(Error::Io(error)) = result else { panic!("{result:?}") };
    assert!(error.to_string().contains("changed while"), "{error}");
    assert!(names_in(&out).is_empty());
}

// ---- parts ----

fn in_parts(source: &Path, to: &Path, kind: Kind, password: Option<&str>, part: u64) -> Result<PathBuf> {
    let control = Control::default();
    let items = create::gather(&[source.to_path_buf()], &control)?;
    create::create(&items, to, &Options { kind, level: Level::Fast, password, hide_names: password.is_some(), part: Some(part) }, &control)
}

#[test]
fn a_set_of_parts_is_read_from_any_of_them_and_by_seven_zip() {
    let _busy = busy();
    for (kind, name) in KINDS {
        for password in [None, Some(PASSWORD)] {
            if password.is_some() && !matches!(kind, Kind::Zip | Kind::SevenZ) {
                continue;
            }
            let temp = Temp::new();
            let data = noise(250_000, 9);
            let source = put(&temp.root, "data.bin", &data);
            let out = folder(&temp, "out");

            let made = in_parts(&source, &out.join(name), kind, password, 100_000).unwrap();

            assert_eq!(names_in(&out), [format!("{name}.001"), format!("{name}.002"), format!("{name}.003")]);
            assert_eq!(made, out.join(format!("{name}.001")));
            assert_eq!([1, 2].map(|n| fs::metadata(out.join(format!("{name}.00{n}"))).unwrap().len()), [100_000; 2]);
            let passwords: Vec<String> = password.into_iter().map(str::to_owned).collect();
            for start in 1..=3 {
                let archive = Archive::open(&out.join(format!("{name}.00{start}")), &passwords, false, &Control::default()).unwrap();
                extract(&temp, &archive, &passwords.iter().map(String::as_str).collect::<Vec<_>>()).unwrap();
                assert_eq!(snapshot(&temp.dest), tree(&[("data.bin", Some(&data))]), "{name} from {start}");
            }
            if let Some(seven) = seven_zip() {
                succeeds(Command::new(seven).arg("t").arg(switch("-p", password.unwrap_or("none"))).arg(&made), name);
            }
        }
    }
}

#[test]
fn a_missing_part_is_named() {
    let _busy = busy();
    for (kind, name) in &KINDS {
        for gone in 1..=4 {
            let temp = Temp::new();
            let source = put(&temp.root, "data.bin", &noise(350_000, 9));
            in_parts(&source, &temp.root.join(name), *kind, None, 100_000).unwrap();
            let gone = format!("{name}.00{gone}");
            fs::remove_file(temp.root.join(&gone)).unwrap();
            for start in 1..=4 {
                let start = temp.root.join(format!("{name}.00{start}"));
                if start.is_file() {
                    let error = Archive::open(&start, &[], false, &Control::default()).err();
                    assert!(matches!(&error, Some(Error::Missing(part)) if *part == gone), "{gone} from {start:?}: {error:?}");
                }
            }
        }
    }
}

#[test]
fn a_plain_tar_cut_between_two_files_is_not_whole() {
    let _busy = busy();
    let temp = Temp::new();
    // a header and one block of data each, so every kilobyte is a clean cut
    let mut builder = ::tar::Builder::new(Vec::new());
    for name in ["one", "two", "three", "four"] {
        let mut header = ::tar::Header::new_ustar();
        header.set_size(512);
        header.set_mode(0o644);
        builder.append_data(&mut header, name, &[7u8; 512][..]).unwrap();
    }
    let whole = builder.into_inner().unwrap();
    let first = temp.file("a.tar.001", &whole[..2048]);
    let error = Archive::open(&first, &[], false, &Control::default()).err();
    assert!(matches!(&error, Some(Error::Missing(part)) if part == "a.tar.002"), "{error:?}");
    temp.file("a.tar.002", &whole[2048..4096]);
    temp.file("a.tar.003", &whole[4096..]);
    assert_eq!(Archive::open(&first, &[], false, &Control::default()).unwrap().entries().len(), 4);
}

#[test]
fn a_damaged_whole_set_is_not_said_to_miss_a_part() {
    let _busy = busy();
    let temp = Temp::new();
    let source = put(&temp.root, "data.bin", &noise(250_000, 9));
    in_parts(&source, &temp.root.join("a.7z"), Kind::SevenZ, None, 100_000).unwrap();
    let last = temp.root.join("a.7z.003");
    let length = fs::metadata(&last).unwrap().len() as usize;
    fs::write(&last, vec![0; length]).unwrap();
    let error = Archive::open(&temp.root.join("a.7z.001"), &[], false, &Control::default()).err();
    assert!(error.is_some() && !matches!(error, Some(Error::Missing(_))), "{error:?}");
}

#[test]
fn what_fits_in_one_part_is_a_plain_archive() {
    let _busy = busy();
    let temp = Temp::new();
    let source = put(&temp.root, "data.bin", &noise(5000, 9));
    let made = in_parts(&source, &temp.root.join("a.7z"), Kind::SevenZ, None, 100_000).unwrap();
    assert_eq!(made, temp.root.join("a.7z"));
}

#[test]
fn new_parts_never_join_a_set_that_was_there() {
    let _busy = busy();
    let temp = Temp::new();
    let source = put(&temp.root, "data.bin", &noise(250_000, 9));
    let out = folder(&temp, "out");
    put(&out, "A.zip.007", b"mine");
    let made = in_parts(&source, &out.join("a.zip"), Kind::Zip, None, 100_000).unwrap();
    assert_eq!(made, out.join("a (2).zip.001"));
    assert_eq!(names_in(&out), ["A.zip.007", "a (2).zip.001", "a (2).zip.002", "a (2).zip.003"]);
    assert_eq!(fs::read(out.join("A.zip.007")).unwrap(), b"mine");
}

#[test]
fn sets_made_by_seven_zip_are_read() {
    let Some(seven) = seven_zip() else { return };
    let _busy = busy();
    for name in ["a.7z", "a.zip", "a.tar"] {
        let temp = Temp::new();
        let data = noise(1_050_000, 7);
        let source = put(&temp.root, "data.bin", &data);
        // more than nine parts, past one digit, and a big buffer over their edges
        succeeds(Command::new(&seven).args(["a", "-v100k"]).arg(temp.root.join(name)).arg(&source), name);
        let archive = open(&temp.root.join(format!("{name}.001")));
        assert_eq!(archive.cost(None).packed / 100_000, 10, "{name}");
        extract(&temp, &archive, &[]).unwrap();
        assert_eq!(snapshot(&temp.dest), tree(&[("data.bin", Some(&data))]), "{name}");
    }
}

#[test]
fn a_file_that_only_ends_in_a_number_is_itself() {
    let temp = Temp::new();
    let backup = temp.file("backup.2024", &zip_of(&[("a.txt", b"alpha")], stored()));
    assert_eq!(open(&backup).entries().len(), 1);
}

#[test]
fn a_zip_split_the_old_way_says_so() {
    let temp = Temp::new();
    let zip = temp.file("a.zip", b"the tail of some file, not a zip by its start");
    temp.file("a.z01", b"PK\x07\x08");
    let error = Archive::open(&zip, &[], false, &Control::default()).err();
    assert!(matches!(&error, Some(Error::Unsupported(why)) if why.contains(".z01")), "{error:?}");
}
