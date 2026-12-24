#![allow(dead_code)]

use sevenz_rust2::{ArchiveEntry, ArchiveWriter, Password, encoder_options::AesEncoderOptions};
use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};
use winarchy_archive::{Archive, Conflict, Control, Layout, Request, Result, Summary};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

pub struct Temp {
    pub root: PathBuf,
    pub dest: PathBuf,
    pub records: PathBuf,
}

impl Temp {
    pub fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("winarchy-archive-test-{}-{nanos:x}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let (dest, records) = (root.join("dest"), root.join("records"));
        fs::create_dir(&root).unwrap();
        fs::create_dir(&dest).unwrap();
        fs::create_dir(&records).unwrap();
        Self { root, dest, records }
    }

    pub fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.root.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Every file and folder below `root`, hidden ones included; links are listed and not followed.
pub fn snapshot(root: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    fn walk(root: &Path, folder: &Path, out: &mut BTreeMap<String, Option<Vec<u8>>>) {
        for item in fs::read_dir(folder).unwrap() {
            let item = item.unwrap();
            let path = item.path();
            let name = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            let kind = item.file_type().unwrap();
            if kind.is_dir() {
                out.insert(name, None);
                walk(root, &path, out);
            } else if kind.is_symlink() {
                out.insert(name, Some(b"<link>".to_vec()));
            } else {
                out.insert(name, Some(fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

pub fn tree(items: &[(&str, Option<&[u8]>)]) -> BTreeMap<String, Option<Vec<u8>>> {
    items.iter().map(|(name, bytes)| (name.to_string(), bytes.map(<[u8]>::to_vec))).collect()
}

pub fn stored() -> SimpleFileOptions {
    SimpleFileOptions::default().compression_method(CompressionMethod::Stored)
}

pub fn deflated() -> SimpleFileOptions {
    SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)
}

pub fn zip_of(files: &[(&str, &[u8])], options: SimpleFileOptions) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in files {
        zip.start_file(*name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// Rewrites the declared size of the `index`th entry in its local header and in the central directory.
pub fn declare_size(zip: &mut [u8], index: usize, size: u32) {
    for (signature, offset) in [(b"PK\x03\x04", 22), (b"PK\x01\x02", 24)] {
        let at = (0..zip.len() - 4).filter(|&at| &zip[at..at + 4] == signature).nth(index).unwrap();
        zip[at + offset..at + offset + 4].copy_from_slice(&size.to_le_bytes());
    }
}

pub fn find(bytes: &[u8], what: &[u8]) -> usize {
    bytes.windows(what.len()).position(|window| window == what).unwrap()
}

/// A tar whose names go into the header as they are, without the checks of `tar::Builder`.
pub fn raw_tar(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    for (name, bytes) in files {
        let mut header = tar::Header::new_gnu();
        header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        header.set_entry_type(tar::EntryType::Regular);
        header.set_mode(0o644);
        header.set_size(bytes.len() as u64);
        header.set_cksum();
        tar.append(&header, *bytes).unwrap();
    }
    tar.into_inner().unwrap()
}

/// Each slice of `blocks` is one solid block.
pub fn seven(blocks: &[&[(&str, &[u8])]], password: Option<&str>, hide_names: bool) -> Vec<u8> {
    let mut writer = ArchiveWriter::new(Cursor::new(Vec::new())).unwrap();
    if let Some(password) = password {
        let mut aes = AesEncoderOptions::new(Password::from(password));
        aes.num_cycles_power = 8;
        writer.set_content_methods(vec![aes.into(), sevenz_rust2::EncoderMethod::LZMA2.into()]);
    }
    writer.set_encrypt_header(hide_names);
    for block in blocks {
        let entries = block.iter().map(|(name, _)| ArchiveEntry::new_file(name)).collect();
        let readers = block.iter().map(|(_, bytes)| (*bytes).into()).collect();
        writer.push_archive_entries::<&[u8]>(entries, readers).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

pub fn open(path: &Path) -> Archive {
    Archive::open(path, &[], false, &Control::default()).unwrap()
}

pub fn run(temp: &Temp, archive: &Archive, layout: Layout, passwords: &[&str], control: &Control) -> Result<Summary> {
    let passwords: Vec<String> = passwords.iter().map(|p| p.to_string()).collect();
    archive.extract(
        Request { destination: &temp.dest, layout, selection: None, inside: Path::new(""), passwords: &passwords, salvage: None, trusted: false, records: &temp.records },
        control,
    )
}

pub fn extract(temp: &Temp, archive: &Archive, passwords: &[&str]) -> Result<Summary> {
    run(temp, archive, Layout::Into(Conflict::Replace), passwords, &Control::default())
}

pub fn junction(link: &Path, target: &Path) {
    let done = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(target).output().unwrap();
    assert!(done.status.success(), "mklink /J failed");
}
