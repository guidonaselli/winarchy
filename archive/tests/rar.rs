mod common;

use common::*;
use rars::{ArchiveVersion, ArchiveVersion::*, Builder, Timestamp};
use std::{
    fs,
    os::windows::io::{FromRawHandle, OwnedHandle, AsRawHandle},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant, UNIX_EPOCH},
};
use winarchy_archive::{Archive, Conflict, Control, Error, Format, Layout, Request, Result, Skip, Summary};

const STAMP: u64 = 1_600_000_000;
const PASSWORD: &str = "clave-ñ";
const RAR_EXE: &str = r"C:\Program Files\WinRAR\Rar.exe";
const FORMATS: [ArchiveVersion; 9] = [Rar13, Rar14, Rar15, Rar20, Rar29, Rar30, Rar40, Rar50, Rar70];

fn fresh() -> Temp {
    winarchy_archive::rar::set_worker(env!("CARGO_BIN_EXE_rar-worker").into());
    Temp::new()
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rar").join(name)
}

fn open_with(path: &Path, passwords: &[&str]) -> Result<Archive> {
    let passwords: Vec<String> = passwords.iter().map(|p| p.to_string()).collect();
    Archive::open(path, &passwords, false, &Control::default())
}

fn request<'a>(temp: &'a Temp, selection: Option<&'a [usize]>, passwords: &'a [String], salvage: Option<&'a str>) -> Request<'a> {
    Request { destination: &temp.dest, layout: Layout::Into(Conflict::Replace), selection, inside: Path::new(""), passwords, salvage, trusted: false, records: &temp.records }
}

fn select(temp: &Temp, archive: &Archive, names: &[&str]) -> Result<Summary> {
    let selection: Vec<usize> = names.iter().map(|n| archive.entries().iter().position(|e| e.shown.replace('\\', "/") == *n).unwrap()).collect();
    archive.extract(request(temp, Some(&selection), &[], None), &Control::default())
}

fn add(builder: &mut Builder, name: &str, data: &[u8]) {
    builder.add_bytes(name.as_bytes().to_vec(), data.to_vec(), Some(Timestamp::from_unix_seconds(STAMP as i64)), None).unwrap();
}

fn rar_of(builder: Builder, files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut builder = builder;
    for (name, data) in files {
        add(&mut builder, name, data);
    }
    builder.to_bytes().unwrap()
}

fn stored_rar5() -> Builder {
    Builder::new(Rar50).store(true)
}

/// Bytes that do not compress and are the same on every run.
fn noise(length: usize, seed: u64) -> Vec<u8> {
    let mut state = seed;
    (0..length)
        .map(|_| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 56) as u8
        })
        .collect()
}

/// `(path, size, is folder)` of every entry, sorted.
fn listing(archive: &Archive) -> Vec<(String, u64, bool)> {
    let mut all: Vec<_> = archive.entries().iter().map(|e| (e.path.join("/"), e.size, e.dir)).collect();
    all.sort();
    all
}

fn counting() -> Vec<u8> {
    (0..3000).map(|i| (i % 256) as u8).collect()
}

fn fixture_tree() -> std::collections::BTreeMap<String, Option<Vec<u8>>> {
    tree(&[
        ("a.txt", Some(b"alpha\n")),
        ("carpeta", None),
        ("carpeta/b.txt", Some(b"beta beta beta beta\n")),
        ("carpeta/ñandú.txt", Some(b"non ascii\n")),
    ])
}

fn modified(path: &Path) -> u64 {
    path.metadata().unwrap().modified().unwrap().duration_since(UNIX_EPOCH).unwrap().as_secs()
}

// ---- listing and extraction ----

#[test]
fn solid_winrar_archive_lists_names_sizes_folders_and_dates() {
    let _temp = fresh();
    let archive = open_with(&fixture("solid.rar"), &[]).unwrap();

    assert_eq!(archive.format, Format::Rar);
    let expected: Vec<(String, u64, bool)> = [("a.txt", 6, false), ("carpeta", 0, true), ("carpeta/b.txt", 20, false), ("carpeta/ñandú.txt", 10, false), ("empty.txt", 0, false)]
        .map(|(n, s, d)| (n.to_string(), s, d))
        .to_vec();
    assert_eq!(listing(&archive), expected);
    for entry in archive.entries() {
        assert_eq!(entry.modified, Some(UNIX_EPOCH + Duration::from_secs(STAMP)), "{}", entry.shown);
    }
}

#[test]
fn solid_winrar_archive_extracts_the_original_bytes_and_dates() {
    let temp = fresh();
    let archive = open_with(&fixture("solid.rar"), &[]).unwrap();

    let summary = extract(&temp, &archive, &[]).unwrap();

    assert!(summary.damaged.is_empty() && summary.omitted.is_empty());
    let mut expected = fixture_tree();
    expected.insert("empty.txt".into(), Some(Vec::new()));
    assert_eq!(snapshot(&temp.dest), expected);
    for name in ["a.txt", "empty.txt", "carpeta", "carpeta/ñandú.txt"] {
        assert_eq!(modified(&temp.dest.join(name)), STAMP, "{name}");
    }
}

#[test]
fn every_format_the_writer_makes_roundtrips() {
    let repetitive = b"the same line again and again\n".repeat(2000);
    let random = noise(70_000, 1);
    let mut failures = Vec::new();
    for format in FORMATS {
        for (mode, builder) in [("stored", Builder::new(format).store(true)), ("compressed", Builder::new(format)), ("solid", Builder::new(format).solid(true))] {
            let temp = fresh();
            let what = format!("{format:?} {mode}");
            let mut builder = builder;
            let added = (|| -> rars::Result<Vec<u8>> {
                let time = Some(Timestamp::from_unix_seconds(STAMP as i64));
                builder.add_bytes(b"one.txt".to_vec(), repetitive.clone(), time, None)?;
                builder.add_bytes(b"empty.txt".to_vec(), Vec::new(), time, None)?;
                builder.add_bytes(b"sub\\two.bin".to_vec(), random.clone(), time, None)?;
                builder.add_bytes(b"three.txt".to_vec(), repetitive.clone(), time, None)?;
                builder.to_bytes()
            })();
            let bytes = match added {
                Ok(bytes) => bytes,
                Err(error) => {
                    failures.push(format!("{what}: the writer refused: {error}"));
                    continue;
                }
            };
            let result = open_with(&temp.file("a.rar", &bytes), &[]).and_then(|a| extract(&temp, &a, &[]));
            if let Err(error) = result {
                failures.push(format!("{what}: {error}"));
                continue;
            }
            let expected = tree(&[("one.txt", Some(&repetitive)), ("empty.txt", Some(b"")), ("sub", None), ("sub/two.bin", Some(&random)), ("three.txt", Some(&repetitive))]);
            let found = snapshot(&temp.dest);
            if found != expected {
                failures.push(format!("{what}: wrong tree {:?}", found.iter().map(|(n, b)| (n, b.as_ref().map(Vec::len))).collect::<Vec<_>>()));
            } else if modified(&temp.dest.join("one.txt")) != STAMP {
                failures.push(format!("{what}: date {} instead of {STAMP}", modified(&temp.dest.join("one.txt"))));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn empty_folders_are_created() {
    let temp = fresh();
    let mut builder = stored_rar5();
    builder.add_directory(b"hollow".to_vec(), None, None).unwrap();
    let archive = open_with(&temp.file("a.rar", &builder.to_bytes().unwrap()), &[]).unwrap();

    assert_eq!(listing(&archive), [("hollow".to_string(), 0, true)]);
    extract(&temp, &archive, &[]).unwrap();

    assert_eq!(snapshot(&temp.dest), tree(&[("hollow", None)]));
}

#[test]
fn legacy_names_in_the_oem_code_page_are_decoded() {
    let temp = fresh();
    let mut builder = Builder::new(Rar29).store(true);
    // 0xA4 is ñ in code pages 437 and 850
    builder.add_bytes(b"a\xa4o.txt".to_vec(), b"x".to_vec(), None, None).unwrap();
    let archive = open_with(&temp.file("a.rar", &builder.to_bytes().unwrap()), &[]).unwrap();

    extract(&temp, &archive, &[]).unwrap();

    assert_eq!(snapshot(&temp.dest), tree(&[("año.txt", Some(b"x"))]));
}

#[test]
fn many_small_files_and_files_over_a_mebibyte_extract_intact() {
    let temp = fresh();
    let mut files: Vec<(String, Vec<u8>)> = (0..400).map(|i| (format!("small/{i:03}.bin"), noise(i * 7 % 900, i as u64))).collect();
    files.push(("big-noise.bin".into(), noise(3 << 20, 9000)));
    files.push(("big-text.txt".into(), b"0123456789abcdef".repeat(100_000)));
    files.push(("exactly-1MiB.bin".into(), noise(1 << 20, 9001)));
    files.push(("over-1MiB-by-one.bin".into(), noise((1 << 20) + 1, 9002)));
    let mut builder = Builder::new(Rar50);
    for (name, data) in &files {
        add(&mut builder, name, data);
    }
    let archive = open_with(&temp.file("a.rar", &builder.to_bytes().unwrap()), &[]).unwrap();

    let summary = extract(&temp, &archive, &[]).unwrap();

    assert!(summary.damaged.is_empty());
    let found = snapshot(&temp.dest);
    assert_eq!(found.len(), files.len() + 1);
    for (name, data) in &files {
        assert!(found[name].as_deref() == Some(&data[..]), "{name} differs");
    }
}

#[test]
fn partial_selection_writes_only_what_was_selected() {
    let temp = fresh();
    let archive = open_with(&fixture("solid.rar"), &[]).unwrap();

    select(&temp, &archive, &["carpeta/ñandú.txt"]).unwrap();

    assert_eq!(snapshot(&temp.dest), tree(&[("carpeta", None), ("carpeta/ñandú.txt", Some(b"non ascii\n"))]));
}

#[test]
fn test_of_a_sound_archive_reports_nothing_and_writes_nothing() {
    let temp = fresh();
    let archive = open_with(&fixture("solid.rar"), &[]).unwrap();
    let before = snapshot(&temp.root);

    let damaged = archive.test(&[], &Control::default()).unwrap();

    assert!(damaged.is_empty(), "{damaged:?}");
    assert_eq!(snapshot(&temp.root), before);
}

// ---- self-extracting ----

#[test]
fn a_program_with_a_rar_inside_opens_only_when_embedded_archives_count() {
    let temp = fresh();
    let mut bytes = b"MZ".to_vec();
    bytes.resize(4096, 0);
    bytes.extend(rar_of(stored_rar5(), &[("a.txt", b"inside")]));
    let program = temp.file("setup.exe", &bytes);

    assert!(matches!(open_with(&program, &[]), Err(Error::Unsupported(_))));
    let archive = Archive::open(&program, &[], true, &Control::default()).unwrap();
    extract(&temp, &archive, &[]).unwrap();

    assert_eq!(snapshot(&temp.dest), tree(&[("a.txt", Some(b"inside"))]));
}

/// Made here because the WinRAR module is too big to commit; does nothing without WinRAR.
#[test]
fn winrar_self_extracting_program_extracts() {
    if !Path::new(RAR_EXE).is_file() {
        eprintln!("skipped: WinRAR is not installed");
        return;
    }
    let temp = fresh();
    temp.file("a.txt", b"inside");
    let made = Command::new(RAR_EXE).current_dir(&temp.root).args(["a", "-cfg-", "-idq", "-ep1", "-sfx", "setup.exe", "a.txt"]).status().unwrap();
    assert!(made.success());

    let archive = Archive::open(&temp.root.join("setup.exe"), &[], true, &Control::default()).unwrap();
    assert_eq!(archive.format, Format::Rar);
    extract(&temp, &archive, &[]).unwrap();

    assert_eq!(snapshot(&temp.dest), tree(&[("a.txt", Some(b"inside"))]));
}

// ---- passwords ----

#[test]
fn encrypted_data_lists_without_a_password_and_needs_the_right_one_to_extract() {
    let temp = fresh();
    let archive = open_with(&fixture("encrypted-data.rar"), &[]).unwrap();
    assert!(archive.entries().iter().filter(|e| !e.dir).all(|e| e.encrypted));

    assert!(matches!(extract(&temp, &archive, &[]), Err(Error::NeedPassword)));
    assert!(matches!(extract(&temp, &archive, &["nope"]), Err(Error::WrongPassword)));
    assert_eq!(snapshot(&temp.dest), tree(&[]));

    extract(&temp, &archive, &["nope", PASSWORD]).unwrap();
    assert_eq!(snapshot(&temp.dest), fixture_tree());
}

#[test]
fn encrypted_headers_need_the_right_password_to_list() {
    let temp = fresh();
    let path = fixture("encrypted-headers.rar");

    assert!(matches!(open_with(&path, &[]), Err(Error::NeedPassword)));
    assert!(matches!(open_with(&path, &["nope"]), Err(Error::WrongPassword)));
    let archive = open_with(&path, &["nope", PASSWORD]).unwrap();
    extract(&temp, &archive, &["nope", PASSWORD]).unwrap();

    assert_eq!(snapshot(&temp.dest), fixture_tree());
}

#[test]
fn passwords_work_and_wrong_ones_are_told_apart_in_every_encrypting_format() {
    let data = b"secret text, secret text, secret text\n".repeat(100);
    let mut failures = Vec::new();
    for format in [Rar15, Rar20, Rar29, Rar30, Rar40, Rar50, Rar70] {
        for (mode, store) in [("stored", true), ("compressed", false)] {
            for hidden in [false, true] {
                if hidden && matches!(format, Rar15 | Rar20 | Rar29) {
                    continue;
                }
                let temp = fresh();
                let what = format!("{format:?} {mode} hidden={hidden}");
                let mut builder = Builder::new(format).store(store).password(Some(PASSWORD.as_bytes().to_vec())).header_encryption(hidden);
                add(&mut builder, "s.txt", &data);
                let bytes = match builder.to_bytes() {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        failures.push(format!("{what}: the writer refused: {error}"));
                        continue;
                    }
                };
                let path = temp.file("a.rar", &bytes);
                for (passwords, wanted) in [(&[][..], "NeedPassword"), (&["nope"][..], "WrongPassword")] {
                    let result = open_with(&path, passwords).and_then(|a| extract(&temp, &a, passwords));
                    let got = match &result {
                        Err(error) => format!("{error:?}"),
                        Ok(_) => "Ok".into(),
                    };
                    if got != wanted || !snapshot(&temp.dest).is_empty() {
                        failures.push(format!("{what}: {passwords:?} gave {got}, not {wanted}"));
                    }
                }
                let both = ["nope", PASSWORD];
                match open_with(&path, &both).and_then(|a| extract(&temp, &a, &both)) {
                    Ok(_) if snapshot(&temp.dest) == tree(&[("s.txt", Some(&data))]) => {}
                    Ok(_) => failures.push(format!("{what}: right password, wrong output")),
                    Err(error) => failures.push(format!("{what}: right password gave {error}")),
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

fn two_passwords(temp: &Temp) -> PathBuf {
    let mut builder = stored_rar5();
    add(&mut builder, "first.txt", b"first");
    add(&mut builder, "second.txt", b"second");
    builder.set_entry_encryption(b"first.txt", Some(b"one".to_vec()), None).unwrap();
    builder.set_entry_encryption(b"second.txt", Some(b"two".to_vec()), None).unwrap();
    temp.file("a.rar", &builder.to_bytes().unwrap())
}

#[test]
fn files_with_different_passwords_extract_when_all_are_given() {
    let temp = fresh();
    let archive = open_with(&two_passwords(&temp), &[]).unwrap();

    extract(&temp, &archive, &["one", "two"]).unwrap();

    assert_eq!(snapshot(&temp.dest), tree(&[("first.txt", Some(b"first")), ("second.txt", Some(b"second"))]));
}

#[test]
fn a_selected_file_needs_only_its_own_password() {
    let temp = fresh();
    let archive = open_with(&two_passwords(&temp), &[]).unwrap();
    let passwords = ["two".to_string()];

    archive.extract(request(&temp, Some(&[1]), &passwords, None), &Control::default()).unwrap();

    assert_eq!(snapshot(&temp.dest), tree(&[("second.txt", Some(b"second"))]));
}

#[test]
fn a_plain_file_extracts_without_a_password_next_to_an_encrypted_one() {
    let temp = fresh();
    let mut builder = stored_rar5();
    add(&mut builder, "secret.txt", b"secret");
    add(&mut builder, "plain.txt", b"plain");
    builder.set_entry_encryption(b"secret.txt", Some(b"one".to_vec()), None).unwrap();
    let archive = open_with(&temp.file("a.rar", &builder.to_bytes().unwrap()), &[]).unwrap();

    select(&temp, &archive, &["plain.txt"]).unwrap();

    assert_eq!(snapshot(&temp.dest), tree(&[("plain.txt", Some(b"plain"))]));
}

// ---- volumes ----

fn copy_parts(temp: &Temp, parts: &[u32]) {
    for part in parts {
        let name = format!("set.part{part}.rar");
        fs::copy(fixture(&name), temp.root.join(name)).unwrap();
    }
}

#[test]
fn a_volume_set_extracts_from_the_first_and_from_a_middle_part() {
    for start in ["set.part1.rar", "set.part3.rar"] {
        let temp = fresh();
        let archive = open_with(&fixture(start), &[]).unwrap();
        assert_eq!(listing(&archive), [("a.txt".to_string(), 6, false), ("counting.bin".to_string(), 3000, false)], "{start}");

        extract(&temp, &archive, &[]).unwrap();

        assert_eq!(snapshot(&temp.dest), tree(&[("counting.bin", Some(&counting())), ("a.txt", Some(b"alpha\n"))]), "{start}");
    }
}

#[test]
fn a_missing_volume_fails_and_leaves_nothing() {
    let mut failures = Vec::new();
    for (present, start) in [(&[1, 2, 4][..], 1), (&[1, 2, 3][..], 1), (&[1][..], 1), (&[2, 3, 4][..], 2), (&[3, 4][..], 3), (&[4][..], 4)] {
        let temp = fresh();
        copy_parts(&temp, present);
        let result = open_with(&temp.root.join(format!("set.part{start}.rar")), &[]).and_then(|a| extract(&temp, &a, &[]));
        let left = snapshot(&temp.dest);
        let gone = (1..=4).find(|n| !present.contains(n)).map(|n| format!("set.part{n}.rar")).unwrap();
        if !matches!(&result, Err(error) if error.to_string().ends_with(&format!("a part is missing: {gone}"))) {
            failures.push(format!("parts {present:?} from {start}: {:?}", result.as_ref().err()));
        }
        if result.is_ok() || !left.is_empty() {
            let left: Vec<_> = left.iter().map(|(n, b)| (n.clone(), b.as_ref().map(Vec::len))).collect();
            failures.push(format!("parts {present:?} from {start}: ok={} left {left:?}", result.is_ok()));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn volumes_named_by_the_writer_and_the_old_way_both_work() {
    let data = noise(5000, 3);
    for (format, names) in [(Rar50, ["x.part01.rar", "x.part02.rar", "x.part03.rar"]), (Rar29, ["x.rar", "x.r00", "x.r01"])] {
        let temp = fresh();
        let mut builder = Builder::new(format).store(true).volume_size(Some(2000));
        add(&mut builder, "data.bin", &data);
        let parts = builder.build_volumes(None).unwrap();
        assert_eq!(parts.len(), 3, "{format:?}");
        for (name, bytes) in names.iter().zip(&parts) {
            temp.file(name, bytes);
        }

        let archive = open_with(&temp.root.join(names[0]), &[]).unwrap();
        extract(&temp, &archive, &[]).unwrap();
        assert_eq!(snapshot(&temp.dest), tree(&[("data.bin", Some(&data))]), "{format:?}");

        fs::remove_file(temp.root.join(names[2])).unwrap();
        fs::remove_file(temp.dest.join("data.bin")).unwrap();
        let cut = open_with(&temp.root.join(names[0]), &[]).and_then(|a| extract(&temp, &a, &[]));
        assert!(cut.is_err(), "{format:?} without its last volume");
        assert_eq!(snapshot(&temp.dest), tree(&[]), "{format:?}");
    }
}

#[test]
fn what_an_older_set_left_beside_a_whole_archive_is_not_part_of_it() {
    let temp = fresh();
    let mut whole = Builder::new(Rar29).store(true);
    add(&mut whole, "new.txt", b"new");
    let path = temp.file("x.rar", &whole.to_bytes().unwrap());
    let mut old = Builder::new(Rar29).store(true).volume_size(Some(2000));
    add(&mut old, "old.bin", &noise(5000, 3));
    for (name, bytes) in ["x.r00", "x.r01"].iter().zip(&old.build_volumes(None).unwrap()[1..]) {
        temp.file(name, bytes);
    }
    let archive = open_with(&path, &[]).unwrap();
    assert_eq!(archive.parts(), [path]);
    extract(&temp, &archive, &[]).unwrap();
    assert_eq!(snapshot(&temp.dest), tree(&[("new.txt", Some(b"new"))]));
}

#[test]
fn a_missing_volume_is_told_wherever_the_cut_falls() {
    for size in [1000, 1500, 1800, 1850, 1900, 1950] {
        let temp = fresh();
        let mut builder = Builder::new(Rar50).store(true).volume_size(Some(2000));
        add(&mut builder, "one.bin", &noise(size, 3));
        add(&mut builder, "two.bin", &noise(3000, 4));
        let parts = builder.build_volumes(None).unwrap();
        let path = temp.file("x.part1.rar", &parts[0]);
        let error = open_with(&path, &[]).and_then(|a| extract(&temp, &a, &[])).err();
        assert!(error.as_ref().is_some_and(|e| e.to_string().contains("x.part2.rar")), "{size}: {error:?}");
        assert_eq!(snapshot(&temp.dest), tree(&[]), "{size}");
    }
}

// ---- damage ----

fn three_files() -> (Vec<u8>, [Vec<u8>; 3]) {
    let data = [noise(4000, 11), noise(4000, 12), noise(4000, 13)];
    let bytes = rar_of(stored_rar5(), &[("first.bin", &data[0]), ("middle.bin", &data[1]), ("last.bin", &data[2])]);
    (bytes, data)
}

fn corrupt_middle() -> (Vec<u8>, [Vec<u8>; 3]) {
    let (mut bytes, data) = three_files();
    let at = find(&bytes, &data[1]);
    bytes[at + 100] ^= 0xFF;
    (bytes, data)
}

#[test]
fn a_corrupted_member_publishes_nothing() {
    let temp = fresh();
    let archive = open_with(&temp.file("a.rar", &corrupt_middle().0), &[]).unwrap();

    let result = extract(&temp, &archive, &[]);

    assert!(matches!(result, Err(Error::Damaged(_))), "{result:?}");
    assert_eq!(snapshot(&temp.dest), tree(&[]));
}

#[test]
fn test_names_the_corrupted_member_and_writes_nothing() {
    let temp = fresh();
    let archive = open_with(&temp.file("a.rar", &corrupt_middle().0), &[]).unwrap();
    let before = snapshot(&temp.root);

    let damaged = archive.test(&[], &Control::default()).unwrap();

    assert_eq!(damaged.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["middle.bin"]);
    assert_eq!(snapshot(&temp.root), before);
}

fn salvage(temp: &Temp, bytes: &[u8]) -> Summary {
    let archive = open_with(&temp.file("a.rar", bytes), &[]).unwrap();
    archive.extract(request(temp, None, &[], Some("rescued")), &Control::default()).unwrap()
}

#[test]
fn salvage_keeps_what_came_before_the_damage_and_reports_it() {
    let temp = fresh();
    let (bytes, data) = corrupt_middle();

    let summary = salvage(&temp, &bytes);

    assert_eq!(summary.damaged.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["middle.bin"]);
    assert!(fs::read(temp.dest.join("rescued/first.bin")).unwrap() == data[0]);
    assert!(!temp.dest.join("rescued/middle.bin").exists());
}

#[test]
fn salvage_keeps_what_comes_after_the_damage() {
    let temp = fresh();
    let (bytes, data) = corrupt_middle();

    salvage(&temp, &bytes);

    assert!(fs::read(temp.dest.join("rescued/last.bin")).is_ok_and(|found| found == data[2]), "the intact last.bin was lost");
}

fn truncated() -> (Vec<u8>, [Vec<u8>; 3]) {
    let (mut bytes, data) = three_files();
    let cut = find(&bytes, &data[2]) + 2000;
    bytes.truncate(cut);
    (bytes, data)
}

#[test]
fn a_truncated_archive_publishes_nothing() {
    let temp = fresh();
    let path = temp.file("a.rar", &truncated().0);

    let result = open_with(&path, &[]).and_then(|a| extract(&temp, &a, &[]));

    assert!(matches!(result, Err(Error::Damaged(_))), "{result:?}");
    assert_eq!(snapshot(&temp.dest), tree(&[]));
}

#[test]
fn salvage_of_a_truncated_archive_keeps_the_whole_files() {
    let temp = fresh();
    let (bytes, data) = truncated();

    salvage(&temp, &bytes);

    assert!(fs::read(temp.dest.join("rescued/first.bin")).unwrap() == data[0]);
    assert!(fs::read(temp.dest.join("rescued/middle.bin")).unwrap() == data[1]);
    assert!(!temp.dest.join("rescued/last.bin").exists());
}

#[test]
fn garbage_after_the_signature_is_an_error() {
    let temp = fresh();
    let mut bytes = b"Rar!\x1a\x07\x01\x00".to_vec();
    bytes.extend(noise(500, 5));

    let result = open_with(&temp.file("a.rar", &bytes), &[]);

    assert!(matches!(result, Err(Error::Damaged(_))), "{:?}", result.map(|a| listing(&a)));
}

// ---- cancel ----

/// Starts an extraction of far more than the pipes hold, paused so that it cannot end by itself,
/// and hands `meanwhile` the control.
fn paused_extraction(temp: &Temp, meanwhile: impl FnOnce(&Control)) -> Result<Summary> {
    let data = noise(16 << 20, 21);
    let archive = open_with(&temp.file("a.rar", &rar_of(stored_rar5(), &[("one.bin", &data), ("two.bin", &data)])), &[]).unwrap();
    let control = Control::default();
    control.set_paused(true);
    std::thread::scope(|scope| {
        let job = scope.spawn(|| archive.extract(request(temp, None, &[], None), &control));
        meanwhile(&control);
        // never leaves the job paused for good
        control.cancel();
        job.join().unwrap()
    })
}

#[test]
fn cancel_while_running_returns_quickly_and_leaves_nothing() {
    let temp = fresh();
    let mut canceled = Instant::now();

    let result = paused_extraction(&temp, |control| {
        std::thread::sleep(Duration::from_millis(500));
        canceled = Instant::now();
        control.cancel();
    });

    assert!(matches!(result, Err(Error::Canceled)), "{result:?}");
    assert!(canceled.elapsed() < Duration::from_secs(5), "{:?}", canceled.elapsed());
    assert_eq!(snapshot(&temp.dest), tree(&[]));
    assert_eq!(snapshot(&temp.records), tree(&[]));
}

#[test]
fn opening_with_a_canceled_control_is_canceled() {
    let _temp = fresh();
    let control = Control::default();
    control.cancel();

    let result = Archive::open(&fixture("solid.rar"), &[], false, &control);

    assert!(matches!(result, Err(Error::Canceled)));
}

// ---- hostile names and links ----

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, &byte| (0..8).fold(crc ^ u32::from(byte), |c, _| (c >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(c & 1))))
}

/// The writer refuses hostile names, so this renames a member of a RAR5 and seals its header again.
fn rename_in_header(rar: &mut [u8], from: &str, to: &str) {
    assert_eq!(from.len(), to.len());
    let name = find(rar, from.as_bytes());
    let (start, end) = (8..name)
        .rev()
        .find_map(|start| {
            let (mut size, mut at) = (0usize, start + 4);
            for shift in [0, 7, 14] {
                let byte = *rar.get(at)?;
                size |= usize::from(byte & 0x7F) << shift;
                at += 1;
                if byte & 0x80 == 0 {
                    break;
                }
            }
            let end = at + size;
            let sealed = end >= name + from.len() && end <= rar.len() && crc32(&rar[start + 4..end]).to_le_bytes() == rar[start..start + 4];
            sealed.then_some((start, end))
        })
        .expect("no header holds the name");
    rar[name..name + to.len()].copy_from_slice(to.as_bytes());
    let seal = crc32(&rar[start + 4..end]).to_le_bytes();
    rar[start..start + 4].copy_from_slice(&seal);
}

#[test]
fn entries_pointing_outside_are_omitted_and_write_nothing() {
    let temp = fresh();
    let drive = temp.root.join("drive.txt").to_string_lossy().into_owned();
    let names = ["../dotdot.txt", "..\\backslash.txt", "a/../../nested.txt", "/absolute.txt", "\\rooted.txt", "C:\\", "C:relative.txt", &drive, "\\\\localhost\\share\\unc.txt"];
    let stand_ins: Vec<String> = names.iter().enumerate().map(|(i, n)| format!("{i}{}", "q".repeat(n.len() - 1))).collect();
    let mut files: Vec<(&str, &[u8])> = stand_ins.iter().map(|n| (n.as_str(), &b"evil"[..])).collect();
    files.push(("good.txt", b"good"));
    let mut bytes = rar_of(stored_rar5(), &files);
    for (stand_in, name) in stand_ins.iter().zip(names) {
        rename_in_header(&mut bytes, stand_in, name);
    }
    let path = temp.file("a.rar", &bytes);
    let before = snapshot(&temp.root);
    let archive = open_with(&path, &[]).unwrap();
    let shown: Vec<&str> = archive.entries().iter().map(|e| e.shown.as_str()).collect();
    assert_eq!(shown[..names.len()], names, "the fixture lost a hostile name");

    let summary = extract(&temp, &archive, &[]).unwrap();

    assert_eq!(summary.omitted, names.map(|n| (n.to_string(), Skip::Outside)));
    let mut expected = before;
    expected.insert("dest/good.txt".into(), Some(b"good".to_vec()));
    assert_eq!(snapshot(&temp.root), expected);
}

#[test]
fn symbolic_links_are_skipped_and_the_rest_extracts() {
    let mut failures = Vec::new();
    for format in [Rar29, Rar50] {
        let temp = fresh();
        let mut builder = Builder::new(format).store(true);
        builder.add_unix_symlink(b"link".to_vec(), b"../outside".to_vec(), false, None, None).unwrap();
        add(&mut builder, "good.txt", b"good");
        let archive = open_with(&temp.file("a.rar", &builder.to_bytes().unwrap()), &[]).unwrap();
        let skips: Vec<_> = archive.entries().iter().map(|e| (e.shown.clone(), e.skip)).collect();
        assert_eq!(skips, [("link".to_string(), Some(Skip::Link)), ("good.txt".to_string(), None)], "{format:?}");

        match extract(&temp, &archive, &[]) {
            Ok(summary) => {
                assert_eq!(summary.omitted, [("link".to_string(), Skip::Link)], "{format:?}");
                assert_eq!(snapshot(&temp.dest), tree(&[("good.txt", Some(b"good"))]), "{format:?}");
            }
            Err(error) => failures.push(format!("{format:?}: {error}")),
        }
        let tested = archive.test(&[], &Control::default());
        if !matches!(&tested, Ok(damaged) if damaged.is_empty()) {
            failures.push(format!("{format:?} test(): {tested:?}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

// ---- containment ----

/// Whether each `rar-worker.exe` started by this process runs in an AppContainer.
fn contained_workers() -> Vec<bool> {
    use windows_sys::Win32::{
        Security::{GetTokenInformation, TOKEN_QUERY, TokenIsAppContainer},
        System::{
            Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS},
            Threading::{OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION},
        },
    };
    let mut found = Vec::new();
    unsafe {
        let list = OwnedHandle::from_raw_handle(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0));
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(list.as_raw_handle(), &mut entry);
        while more != 0 {
            let name = String::from_utf16_lossy(&entry.szExeFile);
            if entry.th32ParentProcessID == std::process::id() && name.starts_with("rar-worker.exe\0") {
                let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, entry.th32ProcessID);
                if !process.is_null() {
                    let process = OwnedHandle::from_raw_handle(process);
                    let mut token = std::ptr::null_mut();
                    if OpenProcessToken(process.as_raw_handle(), TOKEN_QUERY, &mut token) != 0 {
                        let token = OwnedHandle::from_raw_handle(token);
                        let (mut inside, mut length) = (0u32, 0u32);
                        if GetTokenInformation(token.as_raw_handle(), TokenIsAppContainer, (&raw mut inside).cast(), 4, &mut length) != 0 {
                            found.push(inside != 0);
                        }
                    }
                }
            }
            more = Process32NextW(list.as_raw_handle(), &mut entry);
        }
    }
    found
}

#[test]
fn the_reader_runs_in_an_app_container() {
    let temp = fresh();
    let mut found = Vec::new();

    let _ = paused_extraction(&temp, |_| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while found.is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            found = contained_workers();
        }
    });

    assert!(!found.is_empty(), "no reader was seen");
    assert!(found.iter().all(|&inside| inside), "{found:?}");
}

#[test]
fn salvage_reports_every_file_that_did_not_arrive() {
    let temp = fresh();
    // a cut archive makes the reader drop what it noted about the damaged member before the cut
    let (mut bytes, data) = corrupt_middle();
    bytes.truncate(find(&bytes, &data[2]) + 2000);

    let summary = salvage(&temp, &bytes);

    let mut reported: Vec<&str> = summary.damaged.iter().map(|d| d.name.as_str()).collect();
    reported.sort();
    assert_eq!(reported, ["last.bin", "middle.bin"]);
    assert!(fs::read(temp.dest.join("rescued/first.bin")).unwrap() == data[0]);
}
