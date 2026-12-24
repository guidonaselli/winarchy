mod common;

use common::*;
use std::io::{Cursor, Write};
use winarchy_archive::{Archive, Codec, Control, Error, Format};
use zip::{AesMode, ZipWriter};

fn noise(length: usize, seed: u32) -> Vec<u8> {
    let mut state = seed | 1;
    (0..length)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 24) as u8
        })
        .collect()
}

fn contents() -> Vec<(&'static str, Vec<u8>)> {
    vec![("noise.bin", noise(200_000, 7)), ("dir/text.txt", b"line of text\n".repeat(5000)), ("dir/deep/empty", Vec::new())]
}

fn refs<'a>(files: &'a [(&'static str, Vec<u8>)]) -> Vec<(&'static str, &'a [u8])> {
    files.iter().map(|(n, b)| (*n, b.as_slice())).collect()
}

fn assert_roundtrip(bytes: &[u8], name: &str, format: Format, passwords: &[&str]) {
    let temp = Temp::new();
    let owned: Vec<String> = passwords.iter().map(|p| p.to_string()).collect();
    let archive = Archive::open(&temp.file(name, bytes), &owned, false, &Control::default()).unwrap();
    assert_eq!(archive.format, format);
    assert!(archive.test(&owned, &Control::default()).unwrap().is_empty());

    extract(&temp, &archive, passwords).unwrap();

    let files = contents();
    let mut expected = tree(&[("dir", None), ("dir/deep", None)]);
    expected.extend(files.iter().map(|(n, b)| (n.to_string(), Some(b.clone()))));
    assert!(snapshot(&temp.dest) == expected, "the extracted tree differs");
}

#[test]
fn zip_stored_roundtrips() {
    assert_roundtrip(&zip_of(&refs(&contents()), stored()), "a.zip", Format::Zip, &[]);
}

#[test]
fn zip_deflate_roundtrips() {
    assert_roundtrip(&zip_of(&refs(&contents()), deflated()), "a.zip", Format::Zip, &[]);
}

#[test]
fn zip_aes_roundtrips() {
    let zip = zip_of(&refs(&contents()), deflated().with_aes_encryption(AesMode::Aes256, "pw"));
    assert_roundtrip(&zip, "a.zip", Format::Zip, &["pw"]);
}

/// Other programs encode a zip password in the code page of their PC, not in UTF-8.
#[test]
fn a_zip_password_typed_on_a_pc_with_an_old_code_page_opens() {
    let options = deflated().with_aes_encryption_bytes(AesMode::Aes256, b"contrase\xf1a");
    let zip = zip_of(&refs(&contents()), options);
    assert_roundtrip(&zip, "a.zip", Format::Zip, &["contraseña"]);
}

#[test]
fn solid_7z_roundtrips() {
    assert_roundtrip(&seven(&[&refs(&contents())], None, false), "a.7z", Format::SevenZ, &[]);
}

#[test]
fn several_block_7z_roundtrips() {
    let files = contents();
    let files = refs(&files);
    assert_roundtrip(&seven(&[&files[..1], &files[1..2], &files[2..]], None, false), "a.7z", Format::SevenZ, &[]);
}

#[test]
fn encrypted_7z_roundtrips() {
    assert_roundtrip(&seven(&[&refs(&contents())], Some("pw"), false), "a.7z", Format::SevenZ, &["pw"]);
}

#[test]
fn encrypted_7z_tries_every_password() {
    assert_roundtrip(&seven(&[&refs(&contents())], Some("pw"), false), "a.7z", Format::SevenZ, &["nope", "pw"]);
}

#[test]
fn encrypted_names_7z_roundtrips() {
    assert_roundtrip(&seven(&[&refs(&contents())], Some("pw"), true), "a.7z", Format::SevenZ, &["nope", "pw"]);
}

#[test]
fn encrypted_names_7z_asks_for_the_right_password() {
    let temp = Temp::new();
    let path = temp.file("a.7z", &seven(&[&[("a", b"a")]], Some("pw"), true));
    let control = Control::default();

    assert!(matches!(Archive::open(&path, &[], false, &control).map(drop), Err(Error::NeedPassword)));
    assert!(matches!(Archive::open(&path, &["no".into()], false, &control).map(drop), Err(Error::WrongPassword)));
}

#[test]
fn tar_gz_roundtrips() {
    let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    out.write_all(&raw_tar(&refs(&contents()))).unwrap();
    assert_roundtrip(&out.finish().unwrap(), "a.tar.gz", Format::Tar(Codec::Gz), &[]);
}

#[test]
fn tar_xz_roundtrips() {
    let mut out = lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::default()).unwrap();
    out.write_all(&raw_tar(&refs(&contents()))).unwrap();
    assert_roundtrip(&out.finish().unwrap(), "a.tar.xz", Format::Tar(Codec::Xz), &[]);
}

#[test]
fn tar_zst_roundtrips() {
    let out = zstd::stream::encode_all(&raw_tar(&refs(&contents()))[..], 3).unwrap();
    assert_roundtrip(&out, "a.tar.zst", Format::Tar(Codec::Zst), &[]);
}

#[test]
fn tar_bz2_roundtrips() {
    let mut out = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::default());
    out.write_all(&raw_tar(&refs(&contents()))).unwrap();
    assert_roundtrip(&out.finish().unwrap(), "a.tar.bz2", Format::Tar(Codec::Bz2), &[]);
}

#[test]
fn single_gz_roundtrips_and_takes_the_name_of_the_archive() {
    let temp = Temp::new();
    let data = noise(300_000, 3);
    let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    out.write_all(&data).unwrap();
    let archive = open(&temp.file("data.bin.gz", &out.finish().unwrap()));
    assert_eq!(archive.format, Format::Single(Codec::Gz));

    extract(&temp, &archive, &[]).unwrap();

    assert!(snapshot(&temp.dest) == tree(&[("data.bin", Some(&data))]));
}

#[test]
fn oem_names_without_the_utf8_flag_decode() {
    let temp = Temp::new();
    let mut zip = zip_of(&[("caf_.txt", b"x")], stored());
    while let Some(at) = zip.windows(8).position(|w| w == b"caf_.txt") {
        zip[at + 3] = 0x82; // é in the western OEM code pages
    }
    let archive = open(&temp.file("a.zip", &zip));
    assert_eq!(archive.entries()[0].shown, "café.txt");

    extract(&temp, &archive, &[]).unwrap();

    assert_eq!(snapshot(&temp.dest), tree(&[("café.txt", Some(b"x"))]));
}

#[test]
fn the_names_of_an_old_zip_can_be_read_in_another_code_page() {
    let temp = Temp::new();
    let mut zip = zip_of(&[("__.txt", b"x")], stored());
    while let Some(at) = zip.windows(6).position(|w| w == b"__.txt") {
        zip[at] = 0x93; // 日 in Shift JIS
        zip[at + 1] = 0xFA;
    }
    let path = temp.file("a.zip", &zip);
    let read = |page| Archive::open_in(&path, &[], false, page, &Control::default()).unwrap();
    assert!(read(None).guessed_names());
    let chosen = read(Some(932));
    assert_eq!(chosen.entries()[0].shown, "日.txt");
    extract(&temp, &chosen, &[]).unwrap();
    assert_eq!(snapshot(&temp.dest), tree(&[("日.txt", Some(b"x"))]));

    let plain = open(&temp.file("b.zip", &zip_of(&[("日.txt", b"x")], stored())));
    assert!(!plain.guessed_names());
}

#[test]
fn only_a_zip_gets_to_an_entry_without_reading_the_ones_before() {
    let temp = Temp::new();
    let files: &[(&str, &[u8])] = &[("a", &[1; 1000]), ("b", &[2; 10])];
    assert_eq!(open(&temp.file("a.zip", &zip_of(files, stored()))).cost_to_reach(1), 10);
    assert_eq!(open(&temp.file("a.tar", &raw_tar(files))).cost_to_reach(1), 1010);
}

#[test]
fn a_zip64_with_more_than_65535_entries_lists_all_of_them() {
    let temp = Temp::new();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for number in 0..65_600 {
        zip.start_file(format!("{number}"), stored()).unwrap();
    }
    let archive = open(&temp.file("a.zip", &zip.finish().unwrap().into_inner()));

    assert_eq!(archive.entries().len(), 65_600);
    assert_eq!(archive.entries()[65_599].path, ["65599"]);
    assert_eq!(archive.cost(None).files, 65_600);
}

// Skipped where the tool is not installed.
#[test]
fn reads_what_7zip_winrar_and_explorer_make() {
    let seven = format!(r"{}\scoop\apps\7zip\current\7z.exe", std::env::var("USERPROFILE").unwrap_or_default());
    let temp = Temp::new();
    let source = temp.root.join("src");
    let files = [("añejo.txt", b"first".repeat(300)), ("two.txt", b"second".repeat(300))];
    std::fs::create_dir(&source).unwrap();
    for (name, bytes) in &files {
        std::fs::write(source.join(name), bytes).unwrap();
    }
    let run = |program: &str, args: &[&str]| {
        let done = std::process::Command::new(program).current_dir(&source).args(args).output().unwrap();
        assert!(done.status.success(), "{program} {args:?}: {}", String::from_utf8_lossy(&done.stdout));
    };
    let check = |archive: &str, passwords: &[&str]| {
        let owned: Vec<String> = passwords.iter().map(|p| p.to_string()).collect();
        let into = Temp::new();
        let opened = Archive::open(&temp.root.join(archive), &owned, false, &Control::default()).unwrap();
        extract(&into, &opened, passwords).unwrap();
        let expected: Vec<_> = files.iter().map(|(n, b)| (*n, Some(b.as_slice()))).collect();
        assert!(snapshot(&into.dest) == tree(&expected), "{archive}");
    };
    if std::path::Path::new(&seven).exists() {
        run(&seven, &["a", "../one.zip", "añejo.txt", "-pone", "-mem=AES256"]);
        run(&seven, &["a", "../one.zip", "two.txt", "-ptwo", "-mem=ZipCrypto"]);
        check("one.zip", &["one", "two"]);
        run(&seven, &["a", "../seven.7z", ".", "-pone", "-mhe=on"]);
        check("seven.7z", &["one"]);
        run(&seven, &["a", "../oem.zip", ".", "-mcu=off"]);
        check("oem.zip", &[]);
    }
    let winrar = r"C:\Program Files\WinRAR\WinRAR.exe";
    if std::path::Path::new(winrar).exists() {
        run(winrar, &["a", "-ibck", "-r", "-cfg-", "-afzip", "../winrar.zip", "*"]);
        check("winrar.zip", &[]);
    }
    // the engine behind "Send to > Compressed folder"
    let script = "$z = $args[0]; Set-Content -LiteralPath $z -Value ('PK' + [char]5 + [char]6 + \"$([char]0)\" * 18) -Encoding ascii -NoNewline; \
                  $s = New-Object -ComObject Shell.Application; $t = $s.NameSpace($z); \
                  foreach ($f in Get-ChildItem -LiteralPath $args[1]) { $n = $t.Items().Count; $t.CopyHere($f.FullName, 4); \
                  while ($t.Items().Count -eq $n) { Start-Sleep -Milliseconds 100 } }; Start-Sleep 1";
    let zip = temp.root.join("explorer.zip");
    let file = temp.file("zip.ps1", format!("\u{feff}{script}").as_bytes());
    run("powershell", &["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", file.to_str().unwrap(), zip.to_str().unwrap(), source.to_str().unwrap()]);
    check("explorer.zip", &[]);
}

#[test]
fn a_self_extracting_7z_opens_only_when_embedded_archives_count() {
    let temp = Temp::new();
    let mut bytes = b"MZ".to_vec();
    bytes.resize(4096, 0);
    bytes.extend(seven(&[&[("a.txt", b"inside")]], None, false));
    let program = temp.file("setup.exe", &bytes);

    let plain = Archive::open(&program, &[], false, &Control::default());
    assert!(matches!(plain.map(drop), Err(Error::Unsupported(_))));
    let archive = Archive::open(&program, &[], true, &Control::default()).unwrap();
    assert_eq!(archive.format, Format::SevenZ);
    assert_eq!(archive.entries().iter().map(|e| e.shown.as_str()).collect::<Vec<_>>(), ["a.txt"]);
    extract(&temp, &archive, &[]).unwrap();

    assert_eq!(snapshot(&temp.dest), tree(&[("a.txt", Some(b"inside"))]));
}
