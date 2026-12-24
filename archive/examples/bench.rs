//! `bench pack <folder> <archive>` and `bench unpack <archive> <folder>`: prints the milliseconds. Driven by scripts/Measure-Files.ps1.
use std::{path::PathBuf, time::Instant};
use winarchy_archive::{Archive, Conflict, Control, Layout, Request, create};

fn main() {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [what, from, to] = args.as_slice() else { panic!("bench pack|unpack <from> <to>") };
    let control = Control::default();
    let start = Instant::now();
    if what.as_os_str() == "pack" {
        let kind = if to.extension().is_some_and(|e| e == "7z") { create::Kind::SevenZ } else { create::Kind::Zip };
        let items = create::gather(std::slice::from_ref(from), &control).unwrap();
        let options = create::Options { kind, level: create::Level::Normal, password: None, hide_names: false, part: None };
        create::create(&items, to, &options, &control).unwrap();
    } else {
        let archive = Archive::open(from, &[], false, &control).unwrap();
        let records = std::env::temp_dir();
        let request = Request { destination: to, layout: Layout::Into(Conflict::Skip), selection: None, inside: "".as_ref(), passwords: &[], salvage: None, trusted: true, records: &records };
        let summary = archive.extract(request, &control).unwrap();
        assert!(summary.damaged.is_empty() && summary.omitted.is_empty(), "{summary:?}");
    }
    println!("{}", start.elapsed().as_millis());
}
