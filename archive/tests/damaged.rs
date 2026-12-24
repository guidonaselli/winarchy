mod common;

use common::*;
use rars::{ArchiveVersion::*, Builder};
use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Read, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    sync::{Mutex, Once, mpsc},
    time::{Duration, Instant, UNIX_EPOCH},
};
use winarchy_archive::{Archive, Conflict, Control, Layout, Request};
use zip::{AesMode, CompressionMethod, ZipWriter, unstable::write::FileOptionsExt, write::SimpleFileOptions};

const PASSWORD: &str = "pw";
const HANG: Duration = Duration::from_secs(30);
const MEMORY: usize = 1536 << 20;
const SEED: u64 = 0x5EED_0001;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// The first file is the one opened; the others are its volumes.
#[derive(Clone)]
struct Sample {
    what: String,
    files: Vec<(String, Vec<u8>)>,
}

fn sample(what: &str, name: &str, bytes: Vec<u8>) -> Sample {
    Sample { what: what.into(), files: vec![(name.into(), bytes)] }
}

fn noise(length: usize, seed: u64) -> Vec<u8> {
    let mut rng = Rng(seed);
    (0..length).map(|_| rng.next() as u8).collect()
}

fn contents() -> [(&'static str, Vec<u8>); 4] {
    [("a.txt", b"alpha beta gamma ".repeat(60)), ("dir/b.bin", noise(700, 1)), ("dir/c.txt", b"c".repeat(3000)), ("empty", Vec::new())]
}

// ---- base samples ----

/// Puts a zip64 end record and its locator in front of the end record, which then only says "look there".
fn zip64_end(mut zip: Vec<u8>) -> Vec<u8> {
    let at = zip.len() - 22;
    let end = zip.split_off(at);
    assert_eq!(&end[..4], b"PK\x05\x06");
    let count = u64::from(u16::from_le_bytes([end[10], end[11]]));
    let size = u64::from(u32::from_le_bytes(end[12..16].try_into().unwrap()));
    let start = u64::from(u32::from_le_bytes(end[16..20].try_into().unwrap()));
    zip.extend(b"PK\x06\x06");
    zip.extend(44u64.to_le_bytes());
    zip.extend([45, 0, 45, 0]);
    zip.extend([0; 8]);
    for value in [count, count, size, start] {
        zip.extend(value.to_le_bytes());
    }
    zip.extend(b"PK\x06\x07\0\0\0\0");
    zip.extend((at as u64).to_le_bytes());
    zip.extend(1u32.to_le_bytes());
    zip.extend(&end[..8]);
    zip.extend([0xFF; 12]);
    zip.extend([0, 0]);
    zip
}

fn zips() -> Vec<Sample> {
    let files = contents();
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    let with = |options: SimpleFileOptions| zip_of(&refs, options);
    let method = |m| SimpleFileOptions::default().compression_method(m);
    let mut aes = ZipWriter::new(Cursor::new(Vec::new()));
    let mut old = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in &refs {
        aes.start_file(*name, deflated().with_aes_encryption(AesMode::Aes256, PASSWORD)).unwrap();
        aes.write_all(bytes).unwrap();
        old.start_file(*name, deflated().with_deprecated_encryption(PASSWORD.as_bytes()).unwrap()).unwrap();
        old.write_all(bytes).unwrap();
    }
    [
        ("stored", with(stored())),
        ("deflate", with(deflated())),
        ("bzip2", with(method(CompressionMethod::Bzip2))),
        ("zstd", with(method(CompressionMethod::Zstd))),
        ("xz", with(method(CompressionMethod::Xz))),
        ("aes", aes.finish().unwrap().into_inner()),
        ("zipcrypto", old.finish().unwrap().into_inner()),
        ("zip64", zip64_end(with(deflated().large_file(true)))),
    ]
    .map(|(what, bytes)| sample(what, "a.zip", bytes))
    .into()
}

fn sevens() -> Vec<Sample> {
    let files = contents();
    let all: Vec<(&str, &[u8])> = files.iter().take(3).map(|(n, b)| (*n, b.as_slice())).collect();
    let each: Vec<&[(&str, &[u8])]> = all.chunks(1).collect();
    let mut samples: Vec<Sample> = [
        ("solid", seven(&[&all], None, false)),
        ("blocks", seven(&each, None, false)),
        ("one-file", seven(&[&[("q", b"xyz")]], None, false)),
        ("encrypted", seven(&[&all], Some(PASSWORD), false)),
        ("encrypted-blocks", seven(&each, Some(PASSWORD), false)),
        ("encrypted-names", seven(&[&all], Some(PASSWORD), true)),
    ]
    .map(|(what, bytes)| sample(what, "a.7z", bytes))
    .into();
    // only an unpacked header lets damage reach its counts and lengths
    let unpacked: Vec<Sample> = samples
        .iter()
        .filter(|s| s.what != "one-file" && s.what != "encrypted-names")
        .map(|s| sample(&format!("{} unpacked header", s.what), "a.7z", unpack_header_7z(&s.files[0].1)))
        .collect();
    samples.extend(unpacked);
    samples
}

fn number_7z(bytes: &[u8], at: &mut usize) -> u64 {
    let first = bytes[*at];
    *at += 1;
    let (mut value, mut mask) = (0, 0x80u8);
    for i in 0..8 {
        if first & mask == 0 {
            return value | u64::from(first & (mask - 1)) << (8 * i);
        }
        value |= u64::from(bytes[*at]) << (8 * i);
        *at += 1;
        mask >>= 1;
    }
    value
}

/// The same archive with its LZMA-packed header written out, so that damage reaches the header parser.
fn unpack_header_7z(bytes: &[u8]) -> Vec<u8> {
    let header = u64::from_le_bytes(bytes[12..20].try_into().unwrap()) as usize + 32;
    if bytes[header] == 1 {
        return bytes.to_vec();
    }
    assert_eq!(bytes[header..header + 2], [0x17, 0x06]);
    let mut at = header + 2;
    let start = number_7z(bytes, &mut at) as usize + 32;
    let mut at = header + places(&bytes[header..], &[3, 1, 1, 5])[0] + 4;
    let props = bytes[at];
    let dictionary = u32::from_le_bytes(bytes[at + 1..at + 5].try_into().unwrap());
    at += 5;
    assert_eq!(bytes[at], 0x0C);
    at += 1;
    let size = number_7z(bytes, &mut at);
    let mut raw = Vec::new();
    lzma_rust2::LzmaReader::new_with_props(&bytes[start..header], size, props, dictionary, None).unwrap().read_to_end(&mut raw).unwrap();
    let mut out = bytes[..header].to_vec();
    out.extend(&raw);
    out[20..28].copy_from_slice(&(raw.len() as u64).to_le_bytes());
    reseal(&mut out, &[]);
    let temp = Temp::new();
    assert!(Archive::open(&temp.file("a.7z", &out), &[], false, &Control::default()).is_ok(), "the unpacked header does not open");
    out
}

fn compress(kind: &str, data: &[u8]) -> Vec<u8> {
    match kind {
        "gz" => {
            let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            out.write_all(data).unwrap();
            out.finish().unwrap()
        }
        "xz" => {
            let mut out = lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
            out.write_all(data).unwrap();
            out.finish().unwrap()
        }
        "zst" => zstd::stream::encode_all(data, 3).unwrap(),
        "bz2" => {
            let mut out = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::new(1));
            out.write_all(data).unwrap();
            out.finish().unwrap()
        }
        _ => data.to_vec(),
    }
}

fn unpack(codec: &str, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut reader: Box<dyn Read + '_> = match codec {
        "gz" => Box::new(flate2::read::GzDecoder::new(bytes)),
        "xz" => Box::new(lzma_rust2::XzReader::new(bytes, true)),
        "zst" => Box::new(zstd::stream::read::Decoder::new(bytes).unwrap()),
        _ => Box::new(bzip2::read::BzDecoder::new(bytes)),
    };
    reader.read_to_end(&mut out).unwrap();
    out
}

fn tars() -> Vec<Sample> {
    let files = contents();
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    let long = "very-long-folder-name/".repeat(8) + "file.txt";
    let mut builder = tar::Builder::new(Vec::new());
    for (name, bytes) in refs.iter().copied().chain([(long.as_str(), &b"long"[..])]) {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        builder.append_data(&mut header, name, bytes).unwrap();
    }
    builder.append_pax_extensions([("path", &b"pax-name.txt"[..])]).unwrap();
    let mut header = tar::Header::new_ustar();
    header.set_size(3);
    builder.append_data(&mut header, "short", &b"pax"[..]).unwrap();
    let mut link = tar::Header::new_gnu();
    link.set_entry_type(tar::EntryType::Symlink);
    link.set_size(0);
    builder.append_link(&mut link, "link", "../../outside").unwrap();
    let rich = builder.into_inner().unwrap();
    let plain = raw_tar(&refs);
    let mut samples = Vec::new();
    for kind in ["tar", "gz", "xz", "zst", "bz2"] {
        for (what, inner) in [("plain", &plain), ("gnu-pax", &rich)] {
            let name = if kind == "tar" { "a.tar".into() } else { format!("a.tar.{kind}") };
            samples.push(sample(&format!("{kind} {what}"), &name, compress(kind, inner)));
        }
        if kind != "tar" {
            samples.push(sample(&format!("single {kind}"), &format!("a.txt.{kind}"), compress(kind, &files[0].1)));
        }
    }
    samples
}

fn rars_samples() -> Vec<Sample> {
    let files = contents();
    let build = |builder: Builder| {
        let mut builder = builder;
        for (name, bytes) in &files {
            builder.add_bytes(name.replace('/', "\\").into_bytes(), bytes.clone(), None, None).unwrap();
        }
        builder.to_bytes().unwrap()
    };
    let mut samples = Vec::new();
    for format in [Rar13, Rar14, Rar15, Rar20, Rar29, Rar30, Rar40, Rar50, Rar70] {
        samples.push(sample(&format!("{format:?} stored"), "a.rar", build(Builder::new(format).store(true))));
        samples.push(sample(&format!("{format:?} compressed"), "a.rar", build(Builder::new(format))));
        samples.push(sample(&format!("{format:?} solid"), "a.rar", build(Builder::new(format).solid(true))));
    }
    for format in [Rar29, Rar50] {
        let secret = Builder::new(format).password(Some(PASSWORD.as_bytes().to_vec()));
        samples.push(sample(&format!("{format:?} encrypted"), "a.rar", build(secret)));
    }
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rar");
    let read = |name: &str| (name.to_string(), fs::read(fixtures.join(name)).unwrap());
    for name in ["solid.rar", "encrypted-data.rar", "encrypted-headers.rar"] {
        samples.push(Sample { what: name.into(), files: vec![read(name)] });
    }
    samples.push(Sample { what: "volumes".into(), files: (1..=4).map(|n| read(&format!("set.part{n}.rar"))).collect() });
    samples
}

// ---- damage ----

fn places(bytes: &[u8], what: &[u8]) -> Vec<usize> {
    bytes.windows(what.len()).enumerate().filter(|(_, w)| *w == what).map(|(at, _)| at).collect()
}

/// Where a length, count or offset is likely to be.
fn field(bytes: &[u8], rng: &mut Rng) -> usize {
    let fields: &[(&[u8], &[usize])] = &[
        (b"PK\x03\x04", &[18, 22, 26, 28]),
        (b"PK\x01\x02", &[20, 24, 28, 30, 32, 42]),
        (b"PK\x05\x06", &[8, 10, 12, 16, 20]),
        (b"PK\x06\x06", &[4, 24, 32, 40, 48]),
        (b"PK\x06\x07", &[8, 16]),
        (b"ustar", &[usize::MAX]),
    ];
    let mut found = Vec::new();
    for (signature, offsets) in fields {
        for at in places(bytes, signature) {
            // the size field of a tar header starts 133 bytes before its magic
            found.extend(offsets.iter().filter_map(|&o| if o == usize::MAX { at.checked_sub(133) } else { Some(at + o) }));
        }
    }
    if bytes.starts_with(b"7z") && bytes.len() > 40 {
        let header = u64::from_le_bytes(bytes[12..20].try_into().unwrap()).saturating_add(32);
        if header < bytes.len() as u64 {
            found.extend(header as usize..bytes.len());
        }
        found.extend([12, 20]);
    }
    if found.is_empty() || rng.below(5) == 0 { rng.below(bytes.len()) } else { found[rng.below(found.len())] }
}

fn mutate(bytes: &mut Vec<u8>, donor: &[u8], rng: &mut Rng) {
    if bytes.is_empty() {
        return;
    }
    let at = rng.below(bytes.len());
    let longest = if rng.below(4) == 0 { 2048 } else { 64 };
    let span = 1 + rng.below(longest);
    let end = (at + span).min(bytes.len());
    match rng.below(8) {
        0 => {
            for _ in 0..1 + rng.below(8) {
                let at = rng.below(bytes.len());
                bytes[at] ^= 1 << rng.below(8);
            }
        }
        1 => bytes[at..end].iter_mut().for_each(|b| *b = rng.next() as u8),
        2 => bytes.truncate(at),
        3 => {
            let chunk = bytes[at..end].to_vec();
            let to = rng.below(bytes.len());
            bytes.splice(to..to, chunk);
        }
        4 => drop(bytes.drain(at..end)),
        5 => {
            let from = rng.below(donor.len());
            let chunk = &donor[from..(from + span).min(donor.len())];
            let to = if rng.below(2) == 0 { at } else { end };
            bytes.splice(at..to, chunk.iter().copied());
        }
        _ => {
            const HUGE: [&[u8]; 10] = [
                &[0xFF, 0xFF],
                &[0xFF, 0xFF, 0xFF, 0xFF],
                &[0xFF; 9],
                &[0xFF, 0xFF, 0xFF, 0x7F],
                &[0, 0, 0, 0x80],
                &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F],
                &[0xFF, 0xFF, 0xFF, 0xFF, 0x0F],
                &[0, 0, 0, 0],
                b"77777777777\0",
                &[0x80, 0, 0, 0, 0x7F, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF],
            ];
            let at = field(bytes, rng);
            for (slot, &value) in bytes.iter_mut().skip(at).zip(HUGE[rng.below(HUGE.len())]) {
                *slot = value;
            }
        }
    }
}

fn vint(bytes: &[u8], at: &mut usize) -> Option<u64> {
    let mut value = 0;
    for shift in 0..9 {
        let byte = *bytes.get(*at)?;
        *at += 1;
        value |= u64::from(byte & 0x7F) << (7 * shift);
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// Where the block headers of an undamaged RAR start.
fn rar_headers(bytes: &[u8]) -> Vec<usize> {
    let mut found = Vec::new();
    let five = bytes.starts_with(b"Rar!\x1a\x07\x01");
    let mut at = if five { 8 } else if bytes.starts_with(b"Rar!\x1a\x07\0") { 7 } else { return found };
    while at + 7 <= bytes.len() {
        let next = (|| {
            if five {
                let mut p = at + 4;
                let size = vint(bytes, &mut p)? as usize;
                let end = p.checked_add(size)?;
                vint(bytes, &mut p)?;
                let flags = vint(bytes, &mut p)?;
                if flags & 1 != 0 {
                    vint(bytes, &mut p)?;
                }
                let data = if flags & 2 != 0 { vint(bytes, &mut p)? as usize } else { 0 };
                end.checked_add(data)
            } else {
                let size = usize::from(u16::from_le_bytes([bytes[at + 5], bytes[at + 6]]));
                let long = bytes[at + 4] & 0x80 != 0;
                let data = if long { u32::from_le_bytes(bytes.get(at + 7..at + 11)?.try_into().ok()?) as usize } else { 0 };
                (size >= 7).then_some(at + size + data)
            }
        })();
        let Some(next) = next.filter(|&n| n > at && n <= bytes.len()) else { break };
        found.push(at);
        at = next;
    }
    found
}

/// Makes the header checksums right again, so the damage gets past them to the parser.
fn reseal(bytes: &mut [u8], rar: &[usize]) {
    if bytes.starts_with(b"7z") && bytes.len() >= 32 {
        let start = u64::from_le_bytes(bytes[12..20].try_into().unwrap()).saturating_add(32) as usize;
        let size = u64::from_le_bytes(bytes[20..28].try_into().unwrap()) as usize;
        if let Some(header) = start.checked_add(size).and_then(|end| bytes.get(start..end)) {
            let crc = crc32fast::hash(header).to_le_bytes();
            bytes[28..32].copy_from_slice(&crc);
        }
        let crc = crc32fast::hash(&bytes[12..32]).to_le_bytes();
        bytes[8..12].copy_from_slice(&crc);
    }
    for &at in rar {
        if bytes.len() < at + 7 {
            continue;
        }
        if bytes.get(6) == Some(&1) {
            let mut p = at + 4;
            let Some(end) = vint(bytes, &mut p).and_then(|size| p.checked_add(size as usize)).filter(|&end| end <= bytes.len()) else { continue };
            let crc = crc32fast::hash(&bytes[at + 4..end]).to_le_bytes();
            bytes[at..at + 4].copy_from_slice(&crc);
        } else {
            let end = at + usize::from(u16::from_le_bytes([bytes[at + 5], bytes[at + 6]]));
            if end >= at + 7 && end <= bytes.len() {
                let crc = crc32fast::hash(&bytes[at + 2..end]).to_le_bytes();
                bytes[at..at + 2].copy_from_slice(&crc[..2]);
            }
        }
    }
    for magic in places(bytes, b"ustar") {
        let Some(at) = magic.checked_sub(257).filter(|at| at + 512 <= bytes.len()) else { continue };
        bytes[at + 148..at + 156].fill(b' ');
        let sum: u32 = bytes[at..at + 512].iter().map(|&b| u32::from(b)).sum();
        bytes[at + 148..at + 156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    }
}

fn damaged(samples: &[Sample], rng: &mut Rng) -> Sample {
    let mut case = samples[rng.below(samples.len())].clone();
    let donor = samples[rng.below(samples.len())].files[0].1.clone();
    let which = rng.below(case.files.len());
    let name = case.files[which].0.clone();
    let bytes = &mut case.files[which].1;
    // a compressed tar is damaged inside as often as outside
    let codec = ["gz", "xz", "zst", "bz2"].into_iter().find(|c| name.ends_with(c)).filter(|_| rng.below(2) == 0);
    let mut work = codec.map_or_else(|| bytes.clone(), |codec| unpack(codec, bytes));
    let headers = rar_headers(&work);
    for _ in 0..1 + rng.below(3) {
        mutate(&mut work, &donor, rng);
    }
    if rng.below(4) != 0 {
        reseal(&mut work, &headers);
    }
    *bytes = codec.map_or_else(|| work.clone(), |codec| compress(codec, &work));
    case
}

// ---- running a case ----

static PANICS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

fn panics() -> std::sync::MutexGuard<'static, Vec<(String, String)>> {
    PANICS.lock().unwrap_or_else(|e| e.into_inner())
}

fn watch_panics() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let default = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let text = info.to_string();
            if !text.contains("a scoped thread panicked") {
                panics().push((std::thread::current().name().unwrap_or_default().to_string(), text));
            }
            default(info);
        }));
    });
}

fn peak_memory() -> usize {
    use windows_sys::Win32::System::{
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetCurrentProcess,
    };
    let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    assert_ne!(unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) }, 0);
    counters.PeakPagefileUsage
}

/// Names of everything below `folder`, links listed and not followed.
fn names(folder: &Path, out: &mut Vec<String>) {
    for item in fs::read_dir(folder).unwrap().map(Result::unwrap) {
        out.push(item.path().to_string_lossy().into_owned());
        if item.file_type().unwrap().is_dir() {
            names(&item.path(), out);
        }
    }
}

#[derive(Default)]
struct Tally {
    opened: usize,
    extracted: usize,
    reader_stopped: usize,
}

/// Returns what went wrong, one `(kind, detail)` each.
fn run_case(folder: &Path, case: &Sample, rng: &mut Rng, tally: &mut Tally) -> Vec<(String, String)> {
    // deep, so that a name climbing out of the destination still lands where it is looked for
    let dest = folder.join("o/o/o/dest");
    let records = folder.join("records");
    fs::create_dir_all(&dest).unwrap();
    fs::create_dir_all(&records).unwrap();
    for (name, bytes) in &case.files {
        fs::write(folder.join(name), bytes).unwrap();
    }
    let outside = || {
        let mut all = Vec::new();
        names(folder, &mut all);
        all.retain(|n| !Path::new(n).starts_with(&dest) || Path::new(n) == dest);
        all.retain(|n| !Path::new(n).starts_with(&records) || Path::new(n) == records);
        all.sort();
        all
    };
    let before = outside();
    let path = folder.join(&case.files[0].0);
    let passwords: Vec<String> = match rng.below(8) {
        0 => vec![],
        1 => vec!["nope".into()],
        2 => vec!["nope".into(), PASSWORD.into()],
        _ => vec![PASSWORD.into()],
    };
    let embedded = rng.below(2) == 0;
    let salvage = (rng.below(3) == 0).then_some("rescued");

    let earlier = panics().len();
    let mut wrong = Vec::new();
    let mut failed = false;
    let ran = catch_unwind(AssertUnwindSafe(|| {
        let mut errors = Vec::new();
        let archive = match Archive::open(&path, &passwords, embedded, &Control::default()) {
            Ok(archive) => archive,
            Err(error) => return vec![error.to_string()],
        };
        tally.opened += 1;
        let _ = (format!("{:?}", archive.entries()), archive.cost(None));
        if let Err(error) = archive.test(&passwords, &Control::default()) {
            errors.push(error.to_string());
        }
        let request = Request { destination: &dest, layout: Layout::Into(Conflict::Replace), selection: None, inside: Path::new(""), passwords: &passwords, salvage, trusted: false, records: &records };
        match archive.extract(request, &Control::default()) {
            Ok(_) => tally.extracted += 1,
            Err(error) => {
                failed = true;
                errors.push(error.to_string());
            }
        }
        errors
    }));
    match ran {
        Ok(errors) => tally.reader_stopped += usize::from(errors.iter().any(|e| e.contains("reader of this archive stopped"))),
        Err(_) => {
            // other families share the list: a panic of this thread names the culprit better than a neighbour's
            let all = panics()[earlier..].to_vec();
            let mine = std::thread::current().name().unwrap_or_default().to_string();
            let seen = all.iter().find(|(thread, _)| *thread == mine).or(all.first()).map(|(_, text)| text.clone()).unwrap_or_default();
            wrong.push((format!("panic {}", seen.lines().next().unwrap_or_default()), seen.clone()));
        }
    }

    let mut inside = Vec::new();
    names(&dest, &mut inside);
    if failed && !inside.is_empty() {
        wrong.push(("a failed extraction left files".into(), format!("{inside:?}")));
    }
    if inside.iter().any(|n| n.contains(".winarchy-extract-")) {
        wrong.push(("staging folder left".into(), format!("{inside:?}")));
    }
    let mut kept = Vec::new();
    names(&records, &mut kept);
    if !kept.is_empty() {
        wrong.push(("journal left".into(), format!("{kept:?}")));
    }
    let after = outside();
    if after != before {
        wrong.push(("wrote outside the destination".into(), format!("{after:?}")));
    }
    if case.files.iter().any(|(name, bytes)| fs::read(folder.join(name)).ok().as_ref() != Some(bytes)) {
        wrong.push(("the input changed".into(), String::new()));
    }
    wrong
}

/// `WINARCHY_FUZZ_SECONDS` soaks with a changing seed; `WINARCHY_FUZZ_SEED` runs a printed seed again.
fn family(name: &str, samples: Vec<Sample>, cases: usize) {
    watch_panics();
    let soak = std::env::var("WINARCHY_FUZZ_SECONDS").ok().map(|s| Duration::from_secs(s.parse().expect("WINARCHY_FUZZ_SECONDS")));
    let replay = std::env::var("WINARCHY_FUZZ_SEED").ok().map(|s| u64::from_str_radix(s.trim_start_matches("0x"), 16).expect("WINARCHY_FUZZ_SEED"));
    let nanos = UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let seed = replay.unwrap_or(if soak.is_some() { nanos as u64 } else { SEED });
    let root = std::env::temp_dir().join(format!("winarchy-damaged-{}-{nanos:x}-{name}", std::process::id()));
    fs::create_dir(&root).unwrap();
    eprintln!("{name}: seed {seed:#x}, cases in {}", root.display());

    let started = Instant::now();
    let mut tally = Tally::default();
    let mut failures: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let mut memory_reported = false;
    let mut done = 0;
    while soak.map_or(done < cases, |time| started.elapsed() < time) {
        let case_seed = Rng(seed ^ (done as u64).wrapping_mul(0xA24B_AED4_963E_E407)).next();
        let mut rng = Rng(case_seed);
        let case = damaged(&samples, &mut rng);
        let folder = root.join(format!("case-{done}"));
        let what = format!("{name} seed {seed:#x} case {done} ({}) input in {}", case.what, folder.display());
        let earlier = panics().len();
        // on a thread of its own, so that a stuck case is reported and the run goes on
        let (send, answer) = mpsc::channel();
        let (inside, input) = (folder.clone(), case.clone());
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let mut counts = Tally::default();
                let wrong = run_case(&inside, &input, &mut rng, &mut counts);
                let _ = send.send((wrong, counts));
            })
            .unwrap();
        let mut stopped = false;
        let mut wrong = match answer.recv_timeout(HANG) {
            Ok((wrong, counts)) => {
                tally.opened += counts.opened;
                tally.extracted += counts.extracted;
                tally.reader_stopped += counts.reader_stopped;
                stopped = counts.reader_stopped > 0;
                wrong
            }
            Err(_) => {
                let panic = panics()[earlier..].iter().find(|(thread, _)| thread == name).map(|(_, text)| text.lines().next().unwrap_or_default().to_string()).unwrap_or_default();
                vec![(format!("hang {panic}"), format!("no answer in {HANG:?}"))]
            }
        };
        if !memory_reported && peak_memory() > MEMORY {
            memory_reported = true;
            wrong.push(("memory above the ceiling".into(), format!("{} MB", peak_memory() >> 20)));
        }
        // a reader that died is a fair error, but the input that killed it is worth having
        let mut keep = stopped && tally.reader_stopped <= 20;
        if keep {
            eprintln!("READER STOPPED: {what}");
        }
        for (kind, detail) in wrong {
            keep |= kind.starts_with("hang");
            let entry = failures.entry(kind.clone()).or_insert_with(|| {
                keep = true;
                eprintln!("FAIL: {kind}\n  {what}\n  {detail}");
                (0, what.clone())
            });
            entry.0 += 1;
        }
        if !keep && let Err(error) = fs::remove_dir_all(&folder) {
            eprintln!("could not remove {}: {error}", folder.display());
        }
        done += 1;
    }
    let _ = fs::remove_dir(&root);
    eprintln!(
        "{name}: {done} cases in {:.1?}, {} opened, {} extracted, {} reader stops, peak {} MB, seed {seed:#x}",
        started.elapsed(),
        tally.opened,
        tally.extracted,
        tally.reader_stopped,
        peak_memory() >> 20
    );
    assert!(failures.is_empty(), "seed {seed:#x}, (times, first case) per failure: {failures:#?}");
}

#[test]
fn a_tar_date_past_what_windows_holds_is_not_a_panic() {
    let temp = Temp::new();
    let mut header = tar::Header::new_gnu();
    header.set_size(1);
    header.set_mtime(u64::MAX);
    let mut builder = tar::Builder::new(Vec::new());
    builder.append_data(&mut header, "a.txt", &b"a"[..]).unwrap();
    let path = temp.file("a.tar", &builder.into_inner().unwrap());

    let archive = open(&path);
    extract(&temp, &archive, &[]).unwrap();

    assert_eq!(snapshot(&temp.dest), tree(&[("a.txt", Some(b"a"))]));
}

/// The fixture is a damaged `solid.rar` with a member dated past what a FILETIME holds.
#[test]
fn a_rar_date_past_what_windows_holds_neither_panics_nor_hangs() {
    winarchy_archive::rar::set_worker(env!("CARGO_BIN_EXE_rar-worker").into());
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/damaged/mtime-past-filetime.rar");
    let (send, answer) = mpsc::channel();
    // a panic drops the sender; a hang leaves it waiting
    std::thread::spawn(move || {
        let _ = Archive::open(&path, &[], false, &Control::default());
        let _ = send.send(());
    });

    assert_eq!(answer.recv_timeout(Duration::from_secs(20)), Ok(()));
}

#[test]
fn zip() {
    family("zip", zips(), 3000);
}

#[test]
fn sevenz() {
    family("sevenz", sevens(), 3000);
}

#[test]
fn tar() {
    family("tar", tars(), 2500);
}

#[test]
fn rar() {
    winarchy_archive::rar::set_worker(env!("CARGO_BIN_EXE_rar-worker").into());
    family("rar", rars_samples(), 400);
}
