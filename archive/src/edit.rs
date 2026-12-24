//! Changing a zip or a 7z. A whole new archive is written beside the old one, read back, and takes its place
//! at once, so whatever goes wrong leaves the old one. What did not change is copied without unpacking it.

use crate::{
    Archive, Checked, Control, Error, Format, Nowhere, Result,
    archive::Reader,
    create::{Items, Kind, Level, Options, Output, discard, dos_time, external, seven_failure, seven_into, seven_methods, temporary_in, zip_failure, zip_into},
    detect, names,
    publish::{encrypted, replace},
    sevenz::{SevenZ, protected},
    zip::Zip,
};
use sevenz_rust2::{ArchiveEntry, ArchiveWriter, NtTime, SourceReader};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    fs,
    io::{self, BufWriter, PipeReader, Read, Seek, SeekFrom, Take, Write},
    path::Path,
    time::SystemTime,
};
use zip::ZipWriter;

pub struct Edit<'a> {
    /// Indexes into `entries`.
    pub remove: &'a [usize],
    /// An entry and its whole new name, with `/`.
    pub rename: &'a [(usize, String)],
    /// Named as they will be inside. A file that is already there is replaced.
    pub add: &'a Items,
    /// Folders that have to be there at the end.
    pub folders: &'a [String],
    pub level: Level,
}

/// What the new archive is made of, decided before writing anything.
struct Plan {
    /// By entry: whether it stays, and its new name.
    keep: Vec<bool>,
    names: HashMap<usize, String>,
    folders: Vec<String>,
    /// Indexes into the items to add.
    add: Vec<usize>,
}

fn key(name: &str) -> String {
    name.to_lowercase()
}

fn clash(name: &str) -> Error {
    Error::Io(io::Error::new(io::ErrorKind::AlreadyExists, name.to_owned()))
}

impl Plan {
    fn new(archive: &Archive, edit: &Edit) -> Result<Self> {
        let entries = archive.entries();
        let mut given = edit.rename.iter().map(|(_, name)| name).chain(edit.add.list.iter().map(|item| &item.name)).chain(edit.folders);
        if let Some(name) = given.find(|name| names::clean(name).is_none_or(|parts| parts.join("/") != **name)) {
            return Err(Error::Io(io::Error::new(io::ErrorKind::InvalidFilename, name.to_owned())));
        }
        let mut keep = vec![true; entries.len()];
        for &index in edit.remove {
            keep[index] = false;
        }
        let names: HashMap<usize, String> = edit.rename.iter().filter(|(index, _)| keep[*index]).cloned().collect();
        // each name with whether it is a folder; folders count even when no entry says so
        let mut there: HashMap<String, bool> = HashMap::new();
        let parents = |there: &mut HashMap<String, bool>, name: &str| -> Result<()> {
            for (at, _) in name.match_indices('/') {
                if !*there.entry(key(&name[..at])).or_insert(true) {
                    return Err(clash(&name[..at]));
                }
            }
            Ok(())
        };
        let mut files: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, entry) in entries.iter().enumerate().filter(|&(i, e)| keep[i] && !names.contains_key(&i) && !e.path.is_empty()) {
            let name = entry.path.join("/");
            // what an archive already repeats stays as it was
            let _ = parents(&mut there, &name);
            there.insert(key(&name), entry.dir);
            if !entry.dir {
                files.entry(key(&name)).or_default().push(index);
            }
        }
        let settled: HashSet<String> = there.keys().cloned().collect();
        for (&index, name) in &names {
            parents(&mut there, name)?;
            let dir = entries[index].dir;
            // two folders are never merged by a rename
            if dir && settled.contains(&key(name)) {
                return Err(clash(name));
            }
            if there.insert(key(name), dir).is_some_and(|was| !(was && dir)) {
                return Err(clash(name));
            }
        }
        let mut add = Vec::new();
        for (index, item) in edit.add.list.iter().enumerate() {
            parents(&mut there, &item.name)?;
            match there.insert(key(&item.name), item.dir) {
                Some(true) if item.dir => continue,
                Some(false) if !item.dir => {
                    let mut old = files.remove(&key(&item.name)).unwrap_or_default();
                    // names that only differ in case are different files: the one replaced has to be clear
                    if old.len() > 1 {
                        old.retain(|&index| entries[index].path.join("/") == item.name);
                    }
                    let [old] = old[..] else { return Err(clash(&item.name)) };
                    keep[old] = false;
                }
                Some(_) => return Err(clash(&item.name)),
                None => {}
            }
            add.push(index);
        }
        let mut folders = Vec::new();
        for name in edit.folders {
            parents(&mut there, name)?;
            match there.insert(key(name), true) {
                None => folders.push(name.clone()),
                Some(true) => {}
                Some(false) => return Err(clash(name)),
            }
        }
        Ok(Self { keep, names, folders, add })
    }

    /// Every name the new archive must have, with its size when it did not change.
    fn expected(&self, archive: &Archive, edit: &Edit) -> Vec<(Vec<String>, bool, Option<u64>)> {
        let clean = |name: &str| names::clean(name).unwrap_or_default();
        let kept = archive.entries().iter().enumerate().filter(|(i, _)| self.keep[*i]).map(|(index, entry)| {
            (self.names.get(&index).map_or_else(|| entry.path.clone(), |name| clean(name)), entry.dir, Some(entry.size))
        });
        let added = self.add.iter().map(|&i| &edit.add.list[i]).map(|item| (clean(&item.name), item.dir, item.dir.then_some(0)));
        let mut all: Vec<_> = kept.chain(added).chain(self.folders.iter().map(|name| (clean(name), true, Some(0)))).collect();
        all.sort();
        all
    }
}

/// Counts what is copied as it is; what is packed is already counted when it is read.
struct Metered<'a, W> {
    out: W,
    control: &'a Control,
    counting: &'a Cell<bool>,
}

impl<W: Write> Write for Metered<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let count = self.out.write(bytes)?;
        self.control.advance(if self.counting.get() { count as u64 } else { 0 })?;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

impl<W: Seek> Seek for Metered<'_, W> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.out.seek(to)
    }
}

impl Archive {
    /// Why it can only be read, or `None` when `edit` accepts it.
    pub fn read_only(&self) -> Option<&'static str> {
        let path = &self.parts()[0];
        if self.parts().len() > 1 || path.extension().is_some_and(|e| e == "001") {
            return Some("it is split in parts");
        }
        if encrypted(path) {
            return Some("Windows keeps it encrypted");
        }
        match &self.reader {
            Reader::Zip(zip) if zip.repeated => Some("it has several files with the same name"),
            Reader::Zip(_) | Reader::SevenZ(_) if !matches!(detect(path, false), Ok(Format::Zip | Format::SevenZ)) => Some("it is a program"),
            Reader::Zip(zip) if zip.archive.offset() != 0 => Some("something else comes before it in the file"),
            Reader::Zip(_) | Reader::SevenZ(_) => None,
            _ => Some("only zip and 7z can be changed"),
        }
    }

    /// Bytes that have to be packed again to take these entries out: a 7z packs many files together.
    pub fn repacked(&self, remove: &[usize]) -> u64 {
        let Reader::SevenZ(seven) = &self.reader else { return 0 };
        let removed: HashSet<usize> = remove.iter().copied().collect();
        (0..seven.archive.blocks.len())
            .map(|block| seven.members(block))
            .filter(|members| members.iter().any(|i| removed.contains(i)))
            .flatten()
            .filter(|i| !removed.contains(i))
            .map(|i| seven.entries[i].size)
            .sum()
    }

    /// Fails, leaving the archive as it was, when a name is taken, the file changed meanwhile or the result
    /// does not read back.
    pub fn edit(self, edit: &Edit, passwords: &[String], control: &Control) -> Result<()> {
        if let Some(why) = self.read_only() {
            return Err(Error::Unsupported(why.into()));
        }
        let given = &self.parts()[0];
        // a link stays a link, and the file it leads to is the one that changes
        let path = if given.symlink_metadata()?.file_type().is_symlink() { fs::canonicalize(given)? } else { given.clone() };
        let before = path.metadata()?;
        if before.permissions().readonly() {
            return Err(Error::Io(io::Error::new(io::ErrorKind::PermissionDenied, "the archive is read-only")));
        }
        let plan = Plan::new(&self, edit)?;
        let expected = plan.expected(&self, edit);
        let folder = path.parent().ok_or_else(|| Error::Unsupported("there is no folder to write to".into()))?;
        let temporary = temporary_in(folder);
        let made = Output::make(&temporary, None, control, |file| match &self.reader {
            Reader::Zip(zip) => edit_zip(zip, &plan, edit, file, &temporary, passwords, control),
            Reader::SevenZ(seven) => edit_seven(seven, &plan, edit, file, passwords, control).map(|repacked| repacked.into_iter().collect()),
            _ => unreachable!("read_only refused it"),
        });
        let (made, repacked) = made?;
        let finish = || -> Result<()> {
            let page = if let Reader::Zip(zip) = &self.reader { zip.page } else { None };
            let new = Archive::open_in(&temporary, passwords, false, page, control)?;
            let mut found: Vec<_> = new.entries().iter().map(|entry| (entry.path.clone(), entry.dir, entry.size)).collect();
            found.sort();
            let same = found.len() == expected.len()
                && found.iter().zip(&expected).all(|((path, dir, size), (name, folder, was))| path == name && dir == folder && was.is_none_or(|was| was == *size));
            if !same {
                return Err(Error::Damaged("the new archive does not list what it should".into()));
            }
            let added: HashSet<Vec<String>> = plan.add.iter().filter_map(|&i| names::clean(&edit.add.list[i].name)).chain(repacked).collect();
            let fresh: Vec<bool> = new.entries().iter().map(|entry| added.contains(&entry.path)).collect();
            // the job already counted these bytes
            let quiet = control.quiet();
            if let Some(damage) = new.pour(&fresh, passwords, u64::MAX, &Nowhere(&quiet))?.first() {
                return Err(Error::Damaged(format!("{}: {}", damage.name, damage.why)));
            }
            drop(new);
            control.advance(0)?;
            // until here nobody else could write it
            drop(self);
            Ok(replace(&temporary, &path, &before)?)
        };
        finish().inspect_err(|_| discard(&made))
    }
}

/// The one that opens everything protected, to protect what is added in the same way.
fn password_of<'p>(protected: bool, passwords: &'p [String], opens: impl Fn(&'p String) -> Result<()>) -> Result<Option<&'p str>> {
    if !protected {
        return Ok(None);
    }
    for password in passwords {
        match opens(password) {
            Ok(()) => return Ok(Some(password)),
            Err(Error::WrongPassword) => {}
            Err(error) => return Err(error),
        }
    }
    Err(if passwords.is_empty() { Error::NeedPassword } else { Error::WrongPassword })
}

fn edit_zip(zip: &Zip, plan: &Plan, edit: &Edit, file: &mut Output, temporary: &Path, passwords: &[String], control: &Control) -> Result<Vec<Vec<String>>> {
    let check = || Ok(control.advance(0)?);
    let sealed = !plan.add.is_empty() && zip.entries.iter().any(|entry| entry.encrypted);
    let password = password_of(sealed, passwords, |one| zip.check_password(&|_| true, std::slice::from_ref(one), &check))?;
    let counting = Cell::new(true);
    let mut main = ZipWriter::new(Metered { out: BufWriter::with_capacity(1 << 20, file), control, counting: &counting });
    let mut old = zip.archive.clone();
    main.set_raw_comment(old.comment().into()).map_err(zip_failure)?;
    for index in (0..zip.entries.len()).filter(|&i| plan.keep[i]) {
        let raw = old.by_index_raw(index).map_err(zip_failure)?;
        match plan.names.get(&index) {
            Some(name) if zip.entries[index].dir => main.raw_copy_file_rename(raw, format!("{name}/")),
            Some(name) => main.raw_copy_file_rename(raw, name),
            None => main.raw_copy_file(raw),
        }
        .map_err(zip_failure)?;
    }
    counting.set(false);
    for name in &plan.folders {
        main.add_directory(name, zip::write::SimpleFileOptions::default().last_modified_time(dos_time(Some(SystemTime::now()))).external_attributes(external(0x10))).map_err(zip_failure)?;
    }
    let list: Vec<_> = plan.add.iter().map(|&i| &edit.add.list[i]).collect();
    let options = Options { kind: Kind::Zip, level: edit.level, password, hide_names: false, part: None };
    zip_into(&mut main, &list, temporary, &options, control)?;
    main.finish().map_err(zip_failure)?.flush()?;
    Ok(Vec::new())
}

/// A file of a block on its way from the decoder to the encoder.
struct Passing<'a>(Take<&'a PipeReader>);

impl Read for Passing<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let count = self.0.read(out)?;
        if count == 0 && self.0.limit() > 0 && !out.is_empty() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(count)
    }
}

/// Returns what had to be packed again.
fn edit_seven(seven: &SevenZ, plan: &Plan, edit: &Edit, file: &mut Output, passwords: &[String], control: &Control) -> Result<Vec<Vec<String>>> {
    let failed = |error| seven_failure(error, control);
    let check = || Ok(control.advance(0)?);
    let mut old = seven.archive.clone();
    // tar.exe misreads a 7z where only some have attributes
    for file in old.files.iter_mut().filter(|file| !file.has_windows_attributes) {
        file.has_windows_attributes = true;
        file.windows_attributes = if file.is_directory { 0x10 } else { 0x20 };
    }
    let old = &old;
    let opens = |block: usize| -> Result<Option<&str>> {
        if !seven.password.is_empty() {
            return Ok(Some(&seven.password));
        }
        password_of(protected(old, block), passwords, |one| seven.password_of(block, std::slice::from_ref(one), &check).map(drop))
    };
    let guarded = (0..old.blocks.len()).find(|&block| protected(old, block));
    let password = match guarded {
        Some(block) if !plan.add.is_empty() || seven.encrypted_names => opens(block)?,
        _ => seven.encrypted_names.then_some(seven.password.as_str()),
    };
    let counting = Cell::new(true);
    let mut writer = ArchiveWriter::new(Metered { out: BufWriter::with_capacity(1 << 20, file), control, counting: &counting }).map_err(failed)?;
    let mut repacked = Vec::new();
    let entry_of = |index: usize| {
        let mut entry: ArchiveEntry = old.files[index].clone();
        if let Some(name) = plan.names.get(&index) {
            entry.name = name.clone();
        }
        entry
    };
    for index in (0..old.files.len()).filter(|&i| plan.keep[i] && !old.files[i].has_stream) {
        writer.push_archive_entry::<&[u8]>(entry_of(index), None).map_err(failed)?;
    }
    let mut source = seven.source.clone();
    for block in 0..old.blocks.len() {
        let members = seven.members(block);
        let kept: Vec<usize> = members.iter().copied().filter(|&i| plan.keep[i]).collect();
        if kept.is_empty() {
            continue;
        }
        if kept.len() == members.len() {
            counting.set(true);
            let mut next = members.iter();
            writer.push_raw_block(old, block, &mut source, |_| next.next().map(|&i| entry_of(i).name).unwrap_or_default()).map_err(failed)?;
            continue;
        }
        counting.set(false);
        let own = opens(block)?;
        writer.set_content_methods(seven_methods(edit.level, kept.iter().map(|&i| seven.entries[i].size).sum(), own, control));
        let (reader, pipe) = io::pipe()?;
        let (packed, unpacked) = std::thread::scope(|scope| {
            let decoder = scope.spawn(|| seven.pass(block, own.unwrap_or_default(), &|i| plan.keep[i], pipe, control));
            let entries: Vec<ArchiveEntry> = kept.iter().map(|&i| entry_of(i)).collect();
            let readers = kept.iter().map(|&i| SourceReader::new(Passing((&reader).take(old.files[i].size)))).collect();
            let packed = writer.push_archive_entries(entries, readers).map(drop);
            // an encoder that gave up lets go of the decoder, which may be waiting to write
            drop(reader);
            (packed, decoder.join().unwrap_or_else(|_| Err(Error::Damaged("the decoder stopped".into()))))
        });
        // a decoder that fails cuts the encoder short, so its reason is the good one
        match (packed, unpacked) {
            (_, Err(error)) if !matches!(&error, Error::Io(why) if why.kind() == io::ErrorKind::BrokenPipe) => return Err(error),
            (Err(error), _) => return Err(failed(error)),
            (Ok(()), Err(error)) => return Err(error),
            (Ok(()), Ok(())) => {}
        }
        repacked.extend(kept.iter().map(|&i| plan.names.get(&i).and_then(|name| names::clean(name)).unwrap_or_else(|| seven.entries[i].path.clone())));
    }
    counting.set(false);
    for name in &plan.folders {
        writer.push_archive_entry::<&[u8]>(ArchiveEntry { name: name.clone(), is_directory: true, has_windows_attributes: true, windows_attributes: 0x10, has_last_modified_date: true, last_modified_date: NtTime::now(), ..Default::default() }, None).map_err(failed)?;
    }
    let list: Vec<_> = plan.add.iter().map(|&i| &edit.add.list[i]).collect();
    // also what encrypts the list of names
    writer.set_content_methods(seven_methods(edit.level, list.iter().map(|i| i.size).sum(), password, control));
    writer.set_encrypt_header(seven.encrypted_names);
    seven_into(&mut writer, &list, control)?;
    writer.finish()?.flush()?;
    Ok(repacked)
}

impl SevenZ {
    /// The files whose bytes are in a block, in the order they are there.
    pub(crate) fn members(&self, block: usize) -> Vec<usize> {
        (0..self.archive.files.len()).filter(|&i| self.archive.files[i].has_stream && self.archive.stream_map.file_block_index[i] == Some(block)).collect()
    }

    /// Sends the bytes of the files wanted, one after another, checking every sum.
    fn pass(&self, block: usize, password: &str, wanted: &dyn Fn(usize) -> bool, mut to: io::PipeWriter, control: &Control) -> Result<()> {
        let check = || Ok(control.advance(0)?);
        let mut source = self.source.clone();
        let password = password.into();
        let decoder = self.decoder(block, &password, &mut source);
        let mut index = self.archive.stream_map.block_first_file_index[block];
        let mut failure = None;
        let decoded = decoder.for_each_entries(&mut |_, reader| {
            let take = wanted(index) && self.archive.files[index].has_stream;
            index += 1;
            let mut reader = Checked(reader, &check);
            let copied = if take { io::copy(&mut reader, &mut to) } else { io::copy(&mut reader, &mut io::sink()) };
            Ok(match copied {
                Ok(_) => true,
                Err(error) => {
                    failure = Some(error);
                    false
                }
            })
        });
        match failure {
            Some(error) => Err(error.into()),
            None => decoded.map(drop).map_err(crate::sevenz::failure),
        }
    }
}
