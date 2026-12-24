mod common;

use common::*;
use std::{
    fs,
    io::{Cursor, Write},
    os::windows::fs::MetadataExt,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};
use winarchy_archive::{Archive, Codec, Conflict, Control, Error, Layout, Output, Request, Skip, UNKNOWN, sink::Sink, Entry, Target, tar::Tar};
use zip::{AesMode, ZipArchive, ZipWriter, unstable::write::FileOptionsExt};

fn escaping_names(temp: &Temp) -> Vec<String> {
    vec![
        "../dotdot.txt".into(),
        "a/../../nested.txt".into(),
        "..\\backslash.txt".into(),
        "/absolute.txt".into(),
        "\\rooted.txt".into(),
        temp.root.join("drive.txt").to_string_lossy().into_owned(),
        "C:relative.txt".into(),
        "\\\\localhost\\share\\unc.txt".into(),
    ]
}

fn assert_nothing_escapes(temp: &Temp, archive: &std::path::Path, names: &[String]) {
    let before = snapshot(&temp.root);
    let archive = open(archive);
    let shown: Vec<&str> = archive.entries().iter().map(|e| e.shown.as_str()).collect();
    assert_eq!(shown[..names.len()], names.iter().map(String::as_str).collect::<Vec<_>>()[..], "the fixture lost a hostile name");

    let summary = extract(temp, &archive, &[]).unwrap();

    let omitted: Vec<(String, Skip)> = names.iter().map(|n| (n.clone(), Skip::Outside)).collect();
    assert_eq!(summary.omitted, omitted);
    let mut expected = before;
    expected.insert("dest/good.txt".into(), Some(b"good".to_vec()));
    assert_eq!(snapshot(&temp.root), expected);
}

#[test]
fn zip_entries_pointing_outside_are_omitted_and_write_nothing() {
    let temp = Temp::new();
    let names = escaping_names(&temp);
    let mut files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"evil"[..])).collect();
    files.push(("good.txt", b"good"));
    let archive = temp.file("a.zip", &zip_of(&files, stored()));
    assert_nothing_escapes(&temp, &archive, &names);
}

#[test]
fn tar_entries_pointing_outside_are_omitted_and_write_nothing() {
    let temp = Temp::new();
    let mut names = escaping_names(&temp);
    // the old tar header holds 100 bytes
    names.retain(|n| n.len() < 100);
    let mut files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"evil"[..])).collect();
    files.push(("good.txt", b"good"));
    let archive = temp.file("a.tar", &raw_tar(&files));
    assert_nothing_escapes(&temp, &archive, &names);
}

#[test]
fn hostile_names_become_safe_names() {
    let temp = Temp::new();
    let files: [(&str, &[u8]); 5] = [("CON", b"1"), ("com1.txt", b"2"), ("file:stream", b"3"), ("dot.", b"4"), ("space ", b"5")];
    let archive = temp.file("a.zip", &zip_of(&files, stored()));

    extract(&temp, &open(&archive), &[]).unwrap();

    assert_eq!(
        snapshot(&temp.dest),
        tree(&[("_CON", Some(b"1")), ("_com1.txt", Some(b"2")), ("file_stream", Some(b"3")), ("dot_", Some(b"4")), ("space_", Some(b"5"))]),
    );
}

#[test]
fn zip_symlinks_are_not_created() {
    let temp = Temp::new();
    let outside = temp.root.join("outside");
    fs::create_dir(&outside).unwrap();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.add_symlink("link", outside.to_string_lossy(), stored()).unwrap();
    zip.start_file("link/through.txt", stored()).unwrap();
    zip.write_all(b"x").unwrap();
    let archive = temp.file("a.zip", &zip.finish().unwrap().into_inner());

    let summary = extract(&temp, &open(&archive), &[]).unwrap();

    assert_eq!(summary.omitted, [("link".to_string(), Skip::Link)]);
    assert_eq!(snapshot(&temp.dest), tree(&[("link", None), ("link/through.txt", Some(b"x"))]));
    assert_eq!(snapshot(&outside), tree(&[]));
}

#[test]
fn tar_symlinks_and_hard_links_are_not_created() {
    let temp = Temp::new();
    let outside = temp.root.join("outside");
    fs::create_dir(&outside).unwrap();
    let mut tar = tar::Builder::new(Vec::new());
    for (name, kind) in [("soft", tar::EntryType::Symlink), ("hard", tar::EntryType::Link)] {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(kind);
        header.set_size(0);
        tar.append_link(&mut header, name, &outside).unwrap();
    }
    let mut header = tar::Header::new_gnu();
    header.set_size(1);
    header.set_mode(0o644);
    tar.append_data(&mut header, "soft/through.txt", &b"x"[..]).unwrap();
    let archive = temp.file("a.tar", &tar.into_inner().unwrap());

    let summary = extract(&temp, &open(&archive), &[]).unwrap();

    assert_eq!(summary.omitted, [("soft".to_string(), Skip::Link), ("hard".to_string(), Skip::Link)]);
    assert_eq!(snapshot(&temp.dest), tree(&[("soft", None), ("soft/through.txt", Some(b"x"))]));
    assert_eq!(snapshot(&outside), tree(&[]));
}

#[test]
fn a_junction_in_the_destination_is_not_followed_when_merging() {
    let temp = Temp::new();
    let outside = temp.root.join("outside");
    fs::create_dir(&outside).unwrap();
    junction(&temp.dest.join("j"), &outside);
    let archive = temp.file("a.zip", &zip_of(&[("j/x.txt", b"x")], stored()));

    extract(&temp, &open(&archive), &[]).unwrap();

    assert_eq!(snapshot(&outside), tree(&[]));
    assert!(temp.dest.join("j").symlink_metadata().unwrap().file_attributes() & 0x400 != 0, "the junction was replaced");
    assert_eq!(fs::read(temp.dest.join("j (2)").join("x.txt")).unwrap(), b"x");
}

fn entry(path: &str) -> Entry {
    Entry::new(path, false, 0)
}

#[test]
fn a_junction_on_the_way_is_rejected_by_the_writer() {
    let temp = Temp::new();
    let outside = temp.root.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::create_dir(temp.dest.join("real")).unwrap();
    junction(&temp.dest.join("j"), &outside);
    let control = Control::default();
    let sink = Sink::new(&temp.dest, None, &control).unwrap();

    assert!(sink.file(&entry("real/ok.txt")).and_then(|f| f.finish()).is_ok());
    assert!(matches!(sink.file(&entry("j/x.txt")).map(drop), Err(Error::Io(_))));
    assert!(matches!(sink.file(&entry("j/deeper/x.txt")).map(drop), Err(Error::Io(_))));
    assert_eq!(snapshot(&outside), tree(&[]));
}

#[test]
fn a_junction_as_the_root_of_the_writer_is_rejected() {
    let temp = Temp::new();
    junction(&temp.root.join("j"), &temp.dest);
    let control = Control::default();

    assert!(matches!(Sink::new(&temp.root.join("j"), None, &control).map(drop), Err(Error::Io(_))));
    assert!(Sink::new(&temp.dest, None, &control).is_ok());
}

fn longer_than_declared(temp: &Temp) -> Archive {
    let mut zip = zip_of(&[("bomb.bin", &[7u8; 300_000])], deflated());
    declare_size(&mut zip, 0, 10);
    let archive = open(&temp.file("a.zip", &zip));
    assert_eq!(archive.entries()[0].size, 10);
    archive
}

#[test]
fn an_entry_longer_than_declared_fails_the_extraction_and_leaves_nothing() {
    let temp = Temp::new();
    let archive = longer_than_declared(&temp);

    assert!(matches!(extract(&temp, &archive, &[]), Err(Error::Damaged(_))));
    assert_eq!(snapshot(&temp.dest), tree(&[]));
}

#[test]
fn an_entry_longer_than_declared_is_reported_by_test() {
    let temp = Temp::new();
    let archive = longer_than_declared(&temp);

    let damaged = archive.test(&[], &Control::default()).unwrap();

    assert_eq!(damaged.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["bomb.bin"]);
}

fn declaring(temp: &Temp, sizes: [u32; 3], padding: usize) -> Archive {
    let filler = vec![0u8; padding];
    let mut zip = zip_of(&[("a", b"a"), ("b", b"b"), ("c", &filler)], stored());
    for (index, size) in sizes.into_iter().enumerate() {
        declare_size(&mut zip, index, size);
    }
    open(&temp.file("a.zip", &zip))
}

const TEN_GIB: [u32; 3] = [0xF000_0000, 0xF000_0000, 0xA000_0000];

#[test]
fn ten_gib_exactly_is_not_suspicious_and_one_byte_more_is() {
    let temp = Temp::new();
    let at = declaring(&temp, TEN_GIB, 0).cost(None);
    assert_eq!((at.files, at.bytes, at.suspicious), (3, 10 << 30, false));

    let over = declaring(&temp, [TEN_GIB[0], TEN_GIB[1], TEN_GIB[2] + 1], 0).cost(None);
    assert_eq!((over.bytes, over.suspicious), ((10 << 30) + 1, true));
}

#[test]
fn more_than_ten_gib_at_a_low_ratio_is_not_suspicious() {
    let temp = Temp::new();
    let cost = declaring(&temp, [TEN_GIB[0], TEN_GIB[1], TEN_GIB[2] + 1], 60 << 20).cost(None);
    assert_eq!((cost.bytes, cost.suspicious), ((10 << 30) + 1, false));
}

#[test]
fn a_suspicious_archive_needs_trust() {
    let temp = Temp::new();
    let archive = declaring(&temp, [TEN_GIB[0], TEN_GIB[1], TEN_GIB[2] + 1], 0);

    assert!(matches!(extract(&temp, &archive, &[]), Err(Error::Unsupported(_))));

    let trusted = archive.extract(
        Request { destination: &temp.dest, layout: Layout::Into(Conflict::Replace), selection: None, inside: "".as_ref(), passwords: &[], salvage: None, trusted: true, records: &temp.records },
        &Control::default(),
    );
    // past the gate it fails for what it is: not enough disk, or sizes that are lies
    assert!(matches!(trusted, Err(Error::DiskFull | Error::Damaged(_))), "{trusted:?}");
    assert_eq!(snapshot(&temp.dest), tree(&[]));
}

#[test]
fn a_single_compressed_file_has_no_declared_size() {
    let temp = Temp::new();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(b"abc").unwrap();
    let archive = open(&temp.file("a.txt.gz", &gz.finish().unwrap()));
    assert_eq!(archive.entries()[0].size, UNKNOWN);
    assert_eq!(archive.cost(None).bytes, 0);
}

fn occupied() -> Temp {
    let temp = Temp::new();
    fs::write(temp.dest.join("keep.txt"), b"mine").unwrap();
    fs::write(temp.dest.join("0.bin"), b"mine too").unwrap();
    temp
}

fn assert_untouched(temp: &Temp) {
    assert_eq!(snapshot(&temp.dest), tree(&[("0.bin", Some(b"mine too")), ("keep.txt", Some(b"mine"))]));
    assert_eq!(snapshot(&temp.records), tree(&[]));
}

#[test]
fn canceling_before_the_job_leaves_the_destination_as_it_was() {
    let temp = occupied();
    let archive = temp.file("a.zip", &zip_of(&[("0.bin", b"new"), ("1.bin", b"new")], stored()));
    let control = Control::default();
    control.cancel();

    let result = run(&temp, &open(&archive), Layout::Into(Conflict::Replace), &[], &control);

    assert!(matches!(result, Err(Error::Canceled)), "{result:?}");
    assert_untouched(&temp);
}

#[test]
fn canceling_while_files_are_being_written_leaves_the_destination_as_it_was() {
    let temp = occupied();
    let block = vec![5u8; 1 << 20];
    let names: Vec<String> = (0..96).map(|i| format!("{i}.bin")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), block.as_slice())).collect();
    let archive = open(&temp.file("a.zip", &zip_of(&files, deflated())));
    let control = Control::default();
    let finished = AtomicBool::new(false);

    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            while control.done() == 0 && !finished.load(Ordering::Relaxed) {
                std::thread::yield_now();
            }
            control.cancel();
        });
        let result = run(&temp, &archive, Layout::Into(Conflict::Replace), &[], &control);
        finished.store(true, Ordering::Relaxed);
        result
    });

    assert!(matches!(result, Err(Error::Canceled)), "{result:?}");
    assert!(control.done() > 0 && control.done() < 96 << 20);
    assert_untouched(&temp);
}

#[test]
fn canceling_stops_listing_a_tar() {
    let temp = Temp::new();
    let archive = temp.file("a.tar", &raw_tar(&[("a", b"a")]));
    let control = Control::default();
    control.cancel();

    assert!(matches!(Archive::open(&archive, &[], false, &control).map(drop), Err(Error::Canceled)));
}

fn damaged_zip(temp: &Temp) -> Archive {
    let mut zip = zip_of(&[("0.bin", b"first-content"), ("1.bin", b"second-content"), ("2.bin", b"third-content")], stored());
    let at = find(&zip, b"second-content");
    zip[at] ^= 0xFF;
    open(&temp.file("a.zip", &zip))
}

#[test]
fn a_damaged_zip_leaves_the_destination_as_it_was() {
    let temp = occupied();
    let archive = damaged_zip(&temp);

    assert!(matches!(extract(&temp, &archive, &[]), Err(Error::Damaged(_))));
    assert_untouched(&temp);
}

#[test]
fn a_truncated_tar_gz_leaves_the_destination_as_it_was() {
    let temp = occupied();
    let noise: Vec<u8> = (0..200_000u32).flat_map(|i| i.wrapping_mul(2_654_435_761).to_le_bytes()).collect();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&raw_tar(&[("0.bin", b"new"), ("big.bin", &noise)])).unwrap();
    let mut bytes = gz.finish().unwrap();
    bytes.truncate(bytes.len() / 2);
    let archive = open(&temp.file("a.tar.gz", &bytes));

    let result = extract(&temp, &archive, &[]);

    assert!(matches!(result, Err(Error::Damaged(_))), "{result:?}");
    assert_untouched(&temp);
}

#[test]
fn salvage_keeps_the_good_files_in_the_salvage_folder() {
    let temp = occupied();
    let archive = damaged_zip(&temp);

    let summary = archive
        .extract(
            Request { destination: &temp.dest, layout: Layout::Into(Conflict::Replace), selection: None, inside: "".as_ref(), passwords: &[], salvage: Some("Recovered"), trusted: false, records: &temp.records },
            &Control::default(),
        )
        .unwrap();

    assert_eq!(summary.damaged.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["1.bin"]);
    assert_eq!(
        snapshot(&temp.dest),
        tree(&[
            ("0.bin", Some(b"mine too")),
            ("Recovered", None),
            ("Recovered/0.bin", Some(b"first-content")),
            ("Recovered/2.bin", Some(b"third-content")),
            ("keep.txt", Some(b"mine")),
        ]),
    );
}

#[test]
fn a_wrong_aes_password_leaves_the_destination_as_it_was() {
    let temp = occupied();
    let archive = temp.file("a.zip", &zip_of(&[("0.bin", b"secret")], deflated().with_aes_encryption(AesMode::Aes256, "right")));
    let archive = open(&archive);

    assert!(matches!(extract(&temp, &archive, &[]), Err(Error::NeedPassword)));
    assert!(matches!(extract(&temp, &archive, &["wrong"]), Err(Error::WrongPassword)));
    assert_untouched(&temp);
}

#[test]
fn a_wrong_7z_password_leaves_the_destination_as_it_was() {
    let temp = occupied();
    let archive = open(&temp.file("a.7z", &seven(&[&[("0.bin", b"secret")]], Some("right"), false)));

    assert!(matches!(extract(&temp, &archive, &[]), Err(Error::NeedPassword)));
    assert!(matches!(extract(&temp, &archive, &["wrong"]), Err(Error::WrongPassword)));
    assert_untouched(&temp);
}

#[test]
fn a_wrong_zipcrypto_password_is_always_wrong_password() {
    let temp = Temp::new();
    let options = stored().with_deprecated_encryption(b"right").unwrap();
    let archive = open(&temp.file("a.zip", &zip_of(&[("s.txt", b"some secret text")], options)));

    // about two of these pass the one-byte check of the format
    for number in 0..600 {
        let result = extract(&temp, &archive, &[&format!("wrong{number}")]);
        assert!(matches!(result, Err(Error::WrongPassword)), "wrong{number}: {result:?}");
    }
    assert_eq!(snapshot(&temp.dest), tree(&[]));
}

#[test]
fn a_zipcrypto_password_of_another_file_that_passes_the_check_byte_is_wrong_password() {
    let temp = Temp::new();
    let big = zip_of(&[("big.txt", &[b'b'; 4096])], stored().with_deprecated_encryption(b"other").unwrap());
    let mut source = ZipArchive::new(Cursor::new(big)).unwrap();
    let password = (0..100_000)
        .map(|n| format!("p{n}"))
        .find(|p| source.by_index_decrypt(0, p.as_bytes()).is_ok())
        .expect("no password passes the check byte");

    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("small.txt", stored().with_deprecated_encryption(password.as_bytes()).unwrap()).unwrap();
    zip.write_all(b"s").unwrap();
    zip.raw_copy_file(source.by_index_raw(0).unwrap()).unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    assert!(ZipArchive::new(Cursor::new(&bytes)).unwrap().by_index_decrypt(1, password.as_bytes()).is_ok(), "the fixture does not pass the check byte");
    let archive = open(&temp.file("a.zip", &bytes));

    let result = extract(&temp, &archive, &[&password]);

    assert!(matches!(result, Err(Error::WrongPassword)), "{result:?}");
    assert_eq!(snapshot(&temp.dest), tree(&[]));
}

#[test]
fn several_passwords_in_one_zip_all_open() {
    let temp = Temp::new();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, options) in [
        ("a.txt", deflated().with_aes_encryption(AesMode::Aes256, "one")),
        ("b.txt", deflated().with_deprecated_encryption(b"two").unwrap()),
        ("c.txt", stored().with_aes_encryption(AesMode::Aes128, "three")),
        ("d.txt", deflated()),
    ] {
        zip.start_file(name, options).unwrap();
        zip.write_all(name.as_bytes()).unwrap();
    }
    let archive = open(&temp.file("a.zip", &zip.finish().unwrap().into_inner()));

    extract(&temp, &archive, &["nope", "three", "two", "one"]).unwrap();

    assert_eq!(snapshot(&temp.dest), tree(&[("a.txt", Some(b"a.txt")), ("b.txt", Some(b"b.txt")), ("c.txt", Some(b"c.txt")), ("d.txt", Some(b"d.txt"))]));
}

#[test]
fn names_differing_only_in_case_both_survive() {
    let temp = Temp::new();
    let archive = temp.file("a.zip", &zip_of(&[("Read.txt", b"upper"), ("read.txt", b"lower")], stored()));

    let summary = extract(&temp, &open(&archive), &[]).unwrap();

    let files = snapshot(&temp.dest);
    let mut contents: Vec<Vec<u8>> = files.values().map(|v| v.clone().unwrap()).collect();
    contents.sort();
    assert_eq!(contents, [b"lower".to_vec(), b"upper".to_vec()]);
    assert_eq!(files.keys().filter(|name| name.ends_with(" (2).txt")).count(), 1);
    assert_eq!(summary.renamed.len(), 1);
}

#[test]
fn every_extracted_file_carries_the_zone_of_the_archive() {
    let temp = Temp::new();
    let zone = b"[ZoneTransfer]\r\nZoneId=3\r\n";
    let archive = temp.file("a.zip", &zip_of(&[("a.txt", b"a"), ("sub/b.txt", b"b"), ("sub/empty", b"")], stored()));
    let mut stream = archive.clone().into_os_string();
    stream.push(":Zone.Identifier");
    fs::write(&stream, zone).unwrap();

    extract(&temp, &open(&archive), &[]).unwrap();

    for name in ["a.txt", "sub/b.txt", "sub/empty"] {
        let mut stream = temp.dest.join(name).into_os_string();
        stream.push(":Zone.Identifier");
        assert_eq!(fs::read(stream).ok().as_deref(), Some(&zone[..]), "{name}");
    }
}

#[test]
fn invisible_and_direction_characters_are_shown_as_code_points() {
    assert_eq!(winarchy_archive::names::shown("foto\u{202E}gpj.exe\u{200B}"), "foto<U+202E>gpj.exe<U+200B>");
}

#[test]
fn a_lone_file_that_keeps_growing_is_stopped() {
    use std::io::Write;
    use winarchy_archive::{Codec, Control, Error, Nowhere, tar::Tar};
    let folder = std::env::temp_dir().join(format!("winarchy-archive-single-limit-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("zeros.gz");
    let mut encoder = flate2::write::GzEncoder::new(std::fs::File::create(&path).unwrap(), Default::default());
    encoder.write_all(&[0; 4096]).unwrap();
    encoder.finish().unwrap();
    let control = Control::default();
    let stopped = Tar::single(&path, Codec::Gz).extract(&|_| true, 1000, &Nowhere(&control));
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(matches!(stopped, Err(Error::Unsupported(_))), "{stopped:?}");
}

#[test]
fn an_entry_nested_deeper_than_256_levels_is_omitted() {
    let temp = Temp::new();
    let deepest = format!("{}f", "d/".repeat(255));
    let too_deep = format!("{}f", "e/".repeat(256));
    let archive = temp.file("a.zip", &zip_of(&[(&too_deep, b"x"), (&deepest, b"y")], stored()));

    let summary = extract(&temp, &open(&archive), &[]).unwrap();

    assert_eq!(summary.omitted, [(too_deep, Skip::Outside)]);
    assert_eq!(fs::read(temp.dest.join(deepest)).unwrap(), b"y");
    assert!(!temp.dest.join("e").exists());
}

// Listing or skipping one entry checks once per item: only reading through its content gets this far.
fn cancel_at_the_fifth_check(checks: &AtomicUsize) -> winarchy_archive::Result<()> {
    if checks.fetch_add(1, Ordering::Relaxed) < 4 { Ok(()) } else { Err(Error::Canceled) }
}

fn big_then_small(temp: &Temp) -> std::path::PathBuf {
    let big = vec![0u8; 4 << 20];
    temp.file("a.tar", &raw_tar(&[("big", &big), ("small", b"s")]))
}

#[test]
fn canceling_while_listing_reads_past_a_large_entry_stops_the_listing() {
    let temp = Temp::new();
    let archive = big_then_small(&temp);
    let checks = AtomicUsize::new(0);

    let listed = Tar::open(&archive, Codec::Plain, &|| cancel_at_the_fifth_check(&checks));

    assert!(matches!(listed.map(drop), Err(Error::Canceled)));
}

struct CancelSoon(AtomicUsize);

impl Target for CancelSoon {
    fn check(&self) -> winarchy_archive::Result<()> {
        cancel_at_the_fifth_check(&self.0)
    }

    fn directory(&self, _: &Entry) -> winarchy_archive::Result<()> {
        panic!("there is no folder to make")
    }

    fn file<'t>(&'t self, _: &Entry) -> winarchy_archive::Result<Box<dyn Output + 't>> {
        panic!("the wanted file was reached despite the cancel")
    }
}

#[test]
fn canceling_while_skipping_a_large_unwanted_entry_stops_the_extraction() {
    let temp = Temp::new();
    let tar = Tar::open(&big_then_small(&temp), Codec::Plain, &|| Ok(())).unwrap();
    let target = CancelSoon(AtomicUsize::new(0));

    let result = tar.extract(&|index| index == 1, u64::MAX, &target);

    assert!(matches!(result, Err(Error::Canceled)), "{result:?}");
}

#[test]
fn a_tar_header_naming_a_huge_long_name_is_refused_without_reading_it() {
    let temp = Temp::new();
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::GNULongName);
    header.set_size(1 << 30);
    header.set_cksum();
    let mut bytes = header.as_bytes().to_vec();
    bytes.resize(bytes.len() + (8 << 20), b'a');
    let archive = temp.file("a.tar", &bytes);

    let result = Tar::open(&archive, Codec::Plain, &|| Ok(()));

    assert!(matches!(&result, Err(Error::Damaged(why)) if why.contains("too large")), "{:?}", result.err());
}
