//! The real engine on a real, disposable NTFS volume that is being churned: the index must follow it without reading it all again.
//! Needs an elevated shell and an empty volume: `FMF_TEST_VOLUME=V: cargo test -p fmf-runtime --test live_volume -- --ignored --nocapture`.
#![cfg(windows)]
#![expect(
    clippy::unwrap_used,
    reason = "a test on a throwaway volume stops at the first failure"
)]

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use std::{fs, thread};

use fmf_runtime::engine::{Engine, EngineConfig, VolumeState};
use fmf_runtime::query::QueryOptions;

/// What an installer does: unpack in a temporary tree, move files and folders to new places, delete the rest.
fn churn(root: &Path, worker: usize, stop: &AtomicBool, rounds: &AtomicU64) {
    let mut round = 0u64;
    while !stop.load(Ordering::Relaxed) {
        round += 1;
        let temp = root.join(format!("t{worker}-{round}"));
        let done = root.join(format!("d{worker}-{}", round % 7));
        let _ = fs::remove_dir_all(&done);
        for dir in 0..4 {
            let deep = temp.join(format!("p{dir}")).join("a").join("b");
            fs::create_dir_all(&deep).unwrap();
            for file in 0..12 {
                fs::write(deep.join(format!("f{file}")), [0u8; 64]).unwrap();
            }
        }
        fs::create_dir_all(done.join("lib").join("inner")).unwrap();
        for dir in 0..4 {
            let deep = temp.join(format!("p{dir}")).join("a").join("b");
            for file in 0..6 {
                let to = done
                    .join("lib")
                    .join("inner")
                    .join(format!("m{dir}-{file}"));
                fs::rename(deep.join(format!("f{file}")), &to).unwrap();
            }
            fs::hard_link(deep.join("f7"), done.join(format!("link{dir}"))).unwrap();
            fs::rename(
                temp.join(format!("p{dir}")).join("a"),
                done.join(format!("moved{dir}")),
            )
            .unwrap();
        }
        let (up, down) = (temp.join("up"), temp.join("up").join("mid").join("down"));
        fs::create_dir_all(&down).unwrap();
        fs::write(down.join("kept"), [0u8; 64]).unwrap();
        fs::rename(up.join("mid"), done.join("mid")).unwrap();
        fs::rename(&up, done.join("mid").join("down").join("up")).unwrap();
        fs::remove_dir_all(&temp).unwrap();
        rounds.fetch_add(1, Ordering::Relaxed);
    }
}

fn walk(dir: &Path, out: &mut BTreeSet<String>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        out.insert(entry.path().to_string_lossy().into_owned());
        if entry.file_type().unwrap().is_dir() {
            walk(&entry.path(), out);
        }
    }
}

fn indexed(engine: &Engine, root: &str) -> BTreeSet<String> {
    let all = QueryOptions {
        include_hidden_system: true,
        ..QueryOptions::default()
    };
    let Ok((found, _)) = engine.query("", &all) else {
        return BTreeSet::new();
    };
    let inside = format!("{root}\\");
    let Ok(rows) = found.live_page(0, found.len()) else {
        return BTreeSet::new();
    };
    rows.iter()
        .map(|row| {
            let parent = String::from_utf8_lossy(&row.parent_path).into_owned();
            format!(
                "{}\\{}",
                parent.trim_end_matches('\\'),
                String::from_utf8_lossy(&row.name)
            )
        })
        .filter(|path| path.starts_with(&inside))
        .collect()
}

#[test]
#[ignore = "needs FMF_TEST_VOLUME, an empty disposable NTFS volume, and elevation"]
fn a_busy_volume_is_followed_without_reading_it_again() {
    let label = std::env::var("FMF_TEST_VOLUME").expect("FMF_TEST_VOLUME");
    assert_ne!(label.to_uppercase(), "C:");
    let secs = std::env::var("FMF_TEST_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(20);
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let root = format!("{label}\\zq");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir(&root).unwrap();
    let data = std::env::temp_dir().join(format!("fmf-live-{}", std::process::id()));
    fs::create_dir_all(&data).unwrap();

    let stop = AtomicBool::new(false);
    let rounds = AtomicU64::new(0);
    let engine = Engine::new(EngineConfig {
        index_dir: data.clone(),
    })
    .unwrap();
    thread::scope(|scope| {
        for worker in 0..4 {
            let (root, stop, rounds) = (&root, &stop, &rounds);
            scope.spawn(move || churn(Path::new(root), worker, stop, rounds));
        }
        // the scan starts on a volume that is already moving
        thread::sleep(Duration::from_millis(500));
        engine.index_start(std::slice::from_ref(&label)).unwrap();
        thread::sleep(Duration::from_secs(secs));
        stop.store(true, Ordering::Relaxed);
    });

    let mut disk = BTreeSet::new();
    walk(Path::new(&root), &mut disk);
    let until = Instant::now() + Duration::from_secs(60);
    let mut seen = indexed(&engine, &root);
    while seen != disk && Instant::now() < until {
        thread::sleep(Duration::from_millis(200));
        seen = indexed(&engine, &root);
    }
    let counters = engine.metrics_snapshot().counters;
    let missing: Vec<_> = disk.difference(&seen).take(5).collect();
    let extra: Vec<_> = seen.difference(&disk).take(5).collect();
    println!(
        "rounds {} rescans {} rejections {} on disk {} indexed {}",
        rounds.load(Ordering::Relaxed),
        counters.journal_rescans,
        counters.usn_index_rejections,
        disk.len(),
        seen.len()
    );
    assert_eq!(engine.status()[0].1, VolumeState::Ready);
    engine.shutdown();
    let _ = fs::remove_dir_all(&data);
    assert!(
        missing.is_empty() && extra.is_empty(),
        "missing {missing:?} extra {extra:?}"
    );
    assert_eq!(counters.journal_rescans, 0);
}
