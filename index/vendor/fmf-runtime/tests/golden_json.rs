//! JSON-shape golden pins in `contract/golden/` (repo root) — the engine's serde output is contract surface the C# side deserializes, so its key names and value forms are captured and pinned just like wire bytes (ADR-0018).
//! Re-capture only via `FMF_BLESS=1` (intentional change).
//!
//! Also pins `invalid_queries.json`: the shared fixture of query strings the real parser/compiler rejects.
//! The C# `FakeEngineClient` will use the same file for its syntax verdicts (S5a) — pinning here keeps the fake's idea of "invalid" from drifting away from the real engine's.

use std::path::PathBuf;

use fmf_runtime::diag::{ErrorEvent, Severity};
use fmf_runtime::metrics::{
    CountersSnapshot, Histogram, IndexStats, MetricsSnapshot, QueryTrace, ScanTrace, UsnTrace,
};
use fmf_runtime::query::{CaseMode, UtcResolver, compile, parse};

const MUTATION_SOURCE_ROOT_ENV: &str = "FMF_MUTATION_SOURCE_ROOT";

fn golden_dir() -> PathBuf {
    if let Some(source_root) = std::env::var_os(MUTATION_SOURCE_ROOT_ENV) {
        let source_root = PathBuf::from(source_root);
        assert!(
            source_root.is_absolute(),
            "{MUTATION_SOURCE_ROOT_ENV} must be an absolute trusted source root"
        );
        return source_root.join("contract/golden");
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn bless_mode() -> bool {
    let requested = std::env::var("FMF_BLESS").as_deref() == Ok("1");
    assert!(
        !(requested && std::env::var_os(MUTATION_SOURCE_ROOT_ENV).is_some()),
        "the mutation scratch tree may only read the canonical golden corpus"
    );
    requested
}

fn check_file(file: &str, bytes: &[u8]) {
    let path = golden_dir().join(file);
    if bless_mode() {
        std::fs::create_dir_all(golden_dir()).expect("create golden dir");
        std::fs::write(&path, bytes).expect("write golden fixture");
        return;
    }
    let on_disk = std::fs::read(&path).unwrap_or_else(|e| {
        panic!(
            "{file}: cannot read golden file ({e}). Run the bless ritual \
             (FMF_BLESS=1) only for an intentional contract change."
        )
    });
    assert_eq!(
        on_disk, bytes,
        "{file}: golden JSON drifted. If intentional: change fmf-contract \
         first, then re-capture with `just contract-bless` (FMF_BLESS=1) and \
         regenerate the C# bindings with `just contract-gen` (ADR-0018)."
    );
}

/// True when the real engine rejects the query text as malformed.
fn is_rejected(q: &str) -> bool {
    match parse(q) {
        Err(_) => true,
        Ok(ast) => compile(&ast, CaseMode::Smart, &UtcResolver).is_err(),
    }
}

#[test]
fn invalid_queries_are_rejected_by_the_real_parser() {
    let candidates: &[&str] = &[
        "\"unterminated",
        "regex:[",
        "regex:(",
        "regex:a{2,1}",
        "regex:(a{500}){500}",
        "size:abc",
        "size:>",
        "size:1..x",
        "dm:notadate",
        "dm:2026-13-45",
    ];
    if bless_mode() {
        let accepted: Vec<&str> = candidates
            .iter()
            .copied()
            .filter(|q| !is_rejected(q))
            .collect();
        assert!(
            accepted.is_empty(),
            "bless refused: these candidates are NOT rejected by the real \
             parser/compiler and must be removed from the fixture: {accepted:?}"
        );
        let doc = serde_json::json!({
            "comment": "Query strings the real engine rejects (parse or compile \
                        error → FMF_E_QUERY_SYNTAX). Shared fixture: fmf-core pins \
                        rejection here; the C# fake engine uses the same file for \
                        its syntax verdicts. Re-capture via FMF_BLESS=1.",
            "queries": candidates,
        });
        check_file(
            "invalid_queries.json",
            &serde_json::to_vec_pretty(&doc).unwrap(),
        );
        return;
    }
    let bytes = std::fs::read(golden_dir().join("invalid_queries.json"))
        .expect("invalid_queries.json missing — bless the corpus first");
    let doc: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let queries = doc["queries"].as_array().expect("queries array");
    assert_ne!(queries.as_slice(), [] as [serde_json::Value; 0]);
    for q in queries {
        let q = q.as_str().unwrap();
        assert!(
            is_rejected(q),
            "{q:?} is in invalid_queries.json but the engine now accepts it — \
             the shared fixture and the fake engine's verdicts have drifted"
        );
    }
}

/// One fully-populated `QueryTrace` — every field set to a distinct value so a dropped or renamed serde key cannot hide.
fn sample_trace() -> QueryTrace {
    QueryTrace {
        query_length: 11,
        driver: "pool-scan".into(),
        cache: "refine".into(),
        unchanged: false,
        parse_us: 11,
        compile_us: 12,
        memo_us: 13,
        scan_us: 14,
        materialize_us: 15,
        merge_us: 16,
        total_us: 81,
        entries_scanned: 1_268_560,
        excluded_skipped: 17,
        hits: 18,
        volumes: 2,
    }
}

#[test]
fn query_trace_json_shape_is_pinned() {
    let bytes = serde_json::to_vec_pretty(&sample_trace()).unwrap();
    check_file("query_trace.json", &bytes);
}

/// `CountersSnapshot`'s serde keys must equal the contract's counter-name registry — the registry is what gen-contract radiates into the C# `CountersData`, so a counter added here without a registry entry would silently vanish from the F12 panel (ADR-0018).
#[test]
fn counter_names_match_the_contract_registry() {
    let json = serde_json::to_value(CountersSnapshot::default()).unwrap();
    let mut keys: Vec<&str> = json
        .as_object()
        .unwrap()
        .keys()
        .map(std::string::String::as_str)
        .collect();
    keys.sort_unstable();
    let mut registry: Vec<&str> = fmf_contract::counters::COUNTER_NAMES.to_vec();
    registry.sort_unstable();
    assert_eq!(
        keys, registry,
        "CountersSnapshot fields and fmf-contract::counters::COUNTER_NAMES \
         drifted — update both together, then `just contract-gen` + FMF_BLESS"
    );
}

#[test]
fn metrics_snapshot_json_shape_is_pinned() {
    let mut histogram = Histogram::new();
    for us in [1u64, 2, 3, 100, 1000, 10_000] {
        histogram.record(us);
    }
    let snapshot = MetricsSnapshot {
        recent_queries: vec![sample_trace()],
        p50_us: histogram.percentile_us(0.50),
        p90_us: histogram.percentile_us(0.90),
        p99_us: histogram.percentile_us(0.99),
        p999_us: histogram.percentile_us(0.999),
        query_histogram: histogram,
        recent_usn: vec![UsnTrace {
            volume: "C:".into(),
            records: 21,
            upserted: 22,
            deleted: 23,
            stat_updated: 24,
            stat_failures: 25,
            apply_us: 26,
        }],
        scans: vec![ScanTrace {
            volume: "C:".into(),
            source: "snapshot".into(),
            read_bytes: 31,
            read_ms: 32,
            mb_per_s: 33.5,
            parse_ms: 34,
            deferred_ms: 35,
            build_ms: 36,
            sort_ms: 37,
            total_ms: 38,
            entries: 39,
            peak_ws_bytes: 40,
        }],
        indexes: vec![IndexStats {
            volume: "C:".into(),
            entries: 41,
            live_entries: 42,
            tombstones: 43,
            name_pool_bytes: 44,
            lower_pool_bytes: 45,
            offsets_bytes: 46,
            parent_bytes: 47,
            size_bytes: 48,
            mtime_bytes: 49,
            frn_bytes: 50,
            flag_bytes: 51,
            permutations_bytes: 52,
            frn_map_bytes: 53,
            dead_name_bytes: 54,
            pool_garbage_ratio: 0.5,
            derived_cache_bytes: 55,
            total_bytes: 56,
            bytes_per_entry: 57.5,
            content_generation: 58,
            structural_generation: 59,
        }],
        current_ws_bytes: 90,
        current_private_bytes: 91,
        counters: CountersSnapshot {
            scan_unresolved_parents: 60,
            stat_fetch_failures: 61,
            usn_batches_truncated: 62,
            snapshot_load_failures: 63,
            snapshot_save_failures: 64,
            corrupt_mft_records: 65,
            journal_rescans: 66,
            scan_pipeline_fallbacks: 67,
            lazy_perm_rebuild_fallbacks: 68,
            compaction_aborts: 69,
            pipe_malformed_frames: 70,
            pipe_events_dropped: 71,
            pipe_connections_rejected: 72,
            deferred_name_cache_overflow: 73,
            deferred_name_read_failures: 74,
            pipe_results_evicted: 75,
            trace_serialize_failures: 76,
            hard_link_refresh_failures: 77,
            usn_index_rejections: 78,
        },
        recent_errors: vec![ErrorEvent {
            seq: 81,
            uptime_ms: 82,
            severity: Severity::Warn,
            area: "fmf_core::scan".into(),
            volume: Some("C:".into()),
            message: "read-ahead spawn failed; fell back to sequential reads".into(),
        }],
    };
    let bytes = serde_json::to_vec_pretty(&snapshot).unwrap();
    check_file("stats_snapshot.json", &bytes);
}
