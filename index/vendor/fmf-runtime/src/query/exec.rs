//! Query execution.
//! Each AND group's literal driver runs a single SIMD sweep over the contiguous distinct-name dictionary (pool-scan / prefix / suffix) into a `name_id` bitset (ADR-0032); the materialize walk then keeps an entry when its `name_id` is in some group's set and that group's residual matchers pass.
//! Groups without a usable literal evaluate their residuals over every entry, and the empty query walks the permutation directly.
//! Results materialize as O(1)-pageable, sort-ordered id arrays: the sort is finalized once, at query time, so every later page fetch is a slice and a column click is simply a re-issued query.

const FULL_SCAN_CANCELLATION_INTERVAL: usize = 512;

use rayon::prelude::*;

use super::compile::{CompiledGroup, CompiledQuery, Driver};
use super::matchers::{EvalCtx, terms_match, terms_match_iter};
use super::memo::{DirTopology, MtimePerm, PathMemos, SizePerm};
use super::sweep::{driver_candidates_cancellable, name_id_in_set};
use super::{QueryCancellation, QueryCancelled, QueryOptions};
use crate::index::{EntryId, SortKey, VolumeIndex};

/// Build (or incrementally extend) the compact directory topology only when this query reads a path.
/// Name bytes remain in the index pools; duplicating every full prefix here would become quadratic for a deep directory chain.
fn path_memos(
    idx: &VolumeIndex,
    q: &CompiledQuery,
    cancellation: &QueryCancellation,
) -> Result<PathMemos, QueryCancelled> {
    let topology = (q.needs_folded_paths || q.needs_orig_paths)
        .then(|| {
            idx.cached_derived_or_try_update(|prev| match prev {
                Some(p) => DirTopology::extend_from_cancellable(idx, p, cancellation),
                None => DirTopology::build_cancellable(idx, cancellation),
            })
        })
        .transpose()?;
    Ok(PathMemos { topology })
}

/// One volume's query result: the matching ids plus the index generations they were computed against (for staleness checks and incremental refine).
pub struct SearchResult {
    /// Matching entries in the requested sort order.
    pub ids: Vec<EntryId>,
    /// Content generation (name/data edits) of the index when these ids were produced.
    pub content_generation: u64,
    /// Structural generation (live-set / tree shape) of the index when these ids were produced.
    pub structural_generation: u64,
    /// False when [`QueryOptions::limit`] may have cut matches off, so the ids cannot seed a refinement.
    pub complete: bool,
    /// Live entries whose name passed the driver, in id order: a superset of the matches that [`search_within_cancellable`] can narrow without another sweep.
    pub candidates: Option<Vec<EntryId>>,
}

/// Per-volume stage timings for [`crate::metrics::QueryTrace`].
#[derive(Debug, Default, Clone)]
pub struct SearchMetrics {
    /// Human-readable label of the driver that executed this query (e.g. `perm-walk`).
    pub driver: String,
    /// Time spent building or extending the cached memo/offset structures (µs).
    pub memo_us: u64,
    /// Time spent sweeping pools and evaluating residual matchers (µs).
    pub scan_us: u64,
    /// Time spent walking the sort permutation to materialize the id array (µs).
    pub materialize_us: u64,
    /// Number of entries examined during the scan (count).
    pub entries_scanned: u64,
    /// Number of entries skipped because they are hidden/system and excluded (count).
    pub excluded_skipped: u64,
}

/// Execute a compiled query against one volume index.
///
/// # Panics
///
/// Panics if a pool-scanning driver runs without its offset table — an invariant guaranteed here, since the table is built whenever any group needs it.
pub fn search(
    idx: &VolumeIndex,
    q: &CompiledQuery,
    opt: &QueryOptions,
) -> (SearchResult, SearchMetrics) {
    search_cancellable(idx, q, opt, &QueryCancellation::new())
        .expect("fresh cancellation token cannot cancel")
}

/// Cooperative counterpart of [`search`].
pub fn search_cancellable(
    idx: &VolumeIndex,
    q: &CompiledQuery,
    opt: &QueryOptions,
    cancellation: &QueryCancellation,
) -> Result<(SearchResult, SearchMetrics), QueryCancelled> {
    cancellation.check()?;
    let mut metrics = SearchMetrics::default();
    let mut stage = crate::metrics::Stage::start();
    let skip_excluded = !opt.include_hidden_system;

    if q.groups.len() == 1
        && matches!(q.groups[0].driver, Driver::MatchAll)
        && q.groups[0].terms.is_empty()
    {
        metrics.driver = "perm-walk".to_string();
        metrics.memo_us = stage.lap();
        let ids = materialize_filtered(idx, opt, cancellation, |_ctx, id| {
            idx.is_live(id) && !(skip_excluded && idx.is_excluded(id))
        })?;
        metrics.entries_scanned = idx.len() as u64;
        metrics.materialize_us = stage.lap();
        return Ok((
            SearchResult {
                complete: is_complete(&ids, opt),
                ids,
                content_generation: idx.content_generation(),
                structural_generation: idx.structural_generation(),
                candidates: None,
            },
            metrics,
        ));
    }

    metrics.driver = q.driver_label();
    let memo = path_memos(idx, q, cancellation)?;
    metrics.memo_us = stage.lap();

    let sets: Vec<Option<Vec<u64>>> = q
        .groups
        .iter()
        .map(|g| -> Result<_, QueryCancelled> {
            Ok(match g.driver {
                Driver::MatchAll | Driver::FullScan => None,
                _ => Some(driver_candidates_cancellable(idx, &g.driver, cancellation)?),
            })
        })
        .collect::<Result<_, _>>()?;
    metrics.scan_us = stage.lap();

    let has_unset = sets.iter().any(Option::is_none);

    let candidates = match (&opt.limit, sets.as_slice()) {
        (Some(_), [Some(set)]) if opt.sort != SortKey::Name => live_in_set(idx, set, cancellation)?,
        _ => None,
    };
    let keep = |ctx: &mut EvalCtx, id: EntryId| {
        let nid = idx.name_id_of(id);
        if !has_unset
            && !sets
                .iter()
                .any(|set| set.as_deref().is_some_and(|s| name_id_in_set(s, nid)))
        {
            return false;
        }
        if !idx.is_live(id) || (skip_excluded && idx.is_excluded(id)) {
            return false;
        }
        q.groups
            .iter()
            .zip(&sets)
            .any(|(g, set)| group_matches(idx, &memo, ctx, g, set.as_deref(), nid, id))
    };
    let ids = match (&candidates, opt.limit) {
        (Some(rows), Some(limit)) => first_by_stat(idx, Some(rows), limit.get() as usize, opt, cancellation, keep)?,
        _ => materialize_filtered(idx, opt, cancellation, keep)?,
    };
    metrics.entries_scanned = idx.len() as u64;
    metrics.materialize_us = stage.lap();

    cancellation.check()?;
    Ok((
        SearchResult {
            complete: is_complete(&ids, opt),
            ids,
            content_generation: idx.content_generation(),
            structural_generation: idx.structural_generation(),
            candidates,
        },
        metrics,
    ))
}

/// Above this many rows a candidate list costs more than the walk it saves.
const MAX_CANDIDATES: usize = 1 << 19;

/// Live entries whose name is in `set`, in id order, or `None` past [`MAX_CANDIDATES`].
fn live_in_set(
    idx: &VolumeIndex,
    set: &[u64],
    cancellation: &QueryCancellation,
) -> Result<Option<Vec<EntryId>>, QueryCancelled> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    const CHUNK: u32 = 1 << 14;

    if set.iter().all(|word| *word == 0) {
        return Ok(Some(Vec::new()));
    }
    let found = AtomicUsize::new(0);
    let len = idx.len() as u32;
    let chunks: Vec<Vec<EntryId>> = (0..len.div_ceil(CHUNK))
        .into_par_iter()
        .map(|chunk| -> Result<_, QueryCancelled> {
            cancellation.check()?;
            if found.load(Ordering::Relaxed) > MAX_CANDIDATES {
                return Ok(Vec::new());
            }
            let start = chunk * CHUNK;
            let out: Vec<EntryId> = (start..start.saturating_add(CHUNK).min(len))
                .filter(|&id| name_id_in_set(set, idx.name_id_of(id)) && idx.is_live(id))
                .collect();
            found.fetch_add(out.len(), Ordering::Relaxed);
            Ok(out)
        })
        .collect::<Result<_, _>>()?;
    Ok((found.into_inner() <= MAX_CANDIDATES).then(|| chunks.concat()))
}

/// The first rows of a size/mtime-ordered query, taken from the candidates of an earlier query that provably contains it (subsume.rs) at the same index generation.
/// Every term is evaluated again, so the candidates only have to be a superset.
///
/// # Panics
///
/// Panics without a row limit or in name order.
pub fn search_within_cancellable(
    idx: &VolumeIndex,
    q: &CompiledQuery,
    opt: &QueryOptions,
    candidates: &[EntryId],
    cancellation: &QueryCancellation,
) -> Result<(SearchResult, SearchMetrics), QueryCancelled> {
    let limit = opt.limit.expect("only limited queries keep candidates").get() as usize;
    assert!(opt.sort != SortKey::Name, "candidates are ranked by size or date");
    let mut metrics = SearchMetrics {
        driver: q.driver_label(),
        ..Default::default()
    };
    let mut stage = crate::metrics::Stage::start();
    let memo = path_memos(idx, q, cancellation)?;
    metrics.memo_us = stage.lap();
    let ids = first_by_stat(idx, Some(candidates), limit, opt, cancellation, |ctx, id| {
        idx.is_live(id)
            && (opt.include_hidden_system || !idx.is_excluded(id))
            && q.groups
                .iter()
                .any(|g| terms_match_iter(idx, &memo, ctx, g.all_terms(), id))
    })?;
    metrics.entries_scanned = candidates.len() as u64;
    metrics.materialize_us = stage.lap();
    cancellation.check()?;
    Ok((
        SearchResult {
            complete: is_complete(&ids, opt),
            ids,
            content_generation: idx.content_generation(),
            structural_generation: idx.structural_generation(),
            candidates: None,
        },
        metrics,
    ))
}

/// Incremental refinement: when the previous query's result provably contains the next one's (subsume.rs) and the index generation is unchanged, filter the cached ids with a *complete* per-entry evaluation instead of sweeping pools and walking the whole permutation.
/// `prev_ids` are already in the requested order, so the filtered subsequence is the answer — O(previous hits) instead of O(index).
#[cfg(test)]
pub fn refine(
    idx: &VolumeIndex,
    q: &CompiledQuery,
    opt: &QueryOptions,
    prev_ids: &[EntryId],
) -> (SearchResult, SearchMetrics) {
    refine_cancellable(idx, q, opt, prev_ids, &QueryCancellation::new())
        .expect("fresh cancellation token cannot cancel")
}

/// Cooperative counterpart of `refine`.
pub fn refine_cancellable(
    idx: &VolumeIndex,
    q: &CompiledQuery,
    opt: &QueryOptions,
    prev_ids: &[EntryId],
    cancellation: &QueryCancellation,
) -> Result<(SearchResult, SearchMetrics), QueryCancelled> {
    const REFINE_CHUNK: usize = 4096;
    cancellation.check()?;
    let mut metrics = SearchMetrics {
        driver: q.driver_label(),
        ..Default::default()
    };
    let mut stage = crate::metrics::Stage::start();
    let skip_excluded = !opt.include_hidden_system;

    let memo = path_memos(idx, q, cancellation)?;
    metrics.memo_us = stage.lap();

    let chunks: Vec<Vec<EntryId>> = prev_ids
        .par_chunks(REFINE_CHUNK)
        .map(|chunk| -> Result<_, QueryCancelled> {
            cancellation.check()?;
            let mut ctx = EvalCtx::default();
            let mut out = Vec::new();
            for (position, &id) in chunk.iter().enumerate() {
                if position.is_multiple_of(FULL_SCAN_CANCELLATION_INTERVAL) {
                    cancellation.check()?;
                }
                if idx.is_live(id)
                    && !(skip_excluded && idx.is_excluded(id))
                    && q.groups
                        .iter()
                        .any(|g| terms_match_iter(idx, &memo, &mut ctx, g.all_terms(), id))
                {
                    out.push(id);
                }
            }
            Ok(out)
        })
        .collect::<Result<_, _>>()?;
    metrics.entries_scanned = prev_ids.len() as u64;
    metrics.scan_us = stage.lap();

    let mut ids = Vec::with_capacity(chunks.iter().map(Vec::len).sum());
    for c in &chunks {
        cancellation.check()?;
        ids.extend_from_slice(c);
    }
    if let Some(limit) = opt.limit {
        ids.truncate(limit.get() as usize);
    }
    metrics.materialize_us = stage.lap();

    cancellation.check()?;
    Ok((
        SearchResult {
            complete: is_complete(&ids, opt),
            ids,
            content_generation: idx.content_generation(),
            structural_generation: idx.structural_generation(),
            candidates: None,
        },
        metrics,
    ))
}

/// Does `id` satisfy AND group `g`?
/// A literal-driver group: its name is in the sweep `set`, the suffix `files_only` constraint holds, and the residual matchers — including the driver term when candidate generation over-approximated (`residual_terms`) — pass.
/// MatchAll/FullScan: the group's terms pass.
fn group_matches(
    idx: &VolumeIndex,
    memo: &PathMemos,
    ctx: &mut EvalCtx,
    g: &CompiledGroup,
    set: Option<&[u64]>,
    nid: u32,
    id: EntryId,
) -> bool {
    match &g.driver {
        Driver::MatchAll | Driver::FullScan => terms_match(idx, memo, ctx, &g.terms, id),
        Driver::Suffixes { files_only, .. } => {
            set.is_some_and(|s| name_id_in_set(s, nid))
                && !(*files_only && idx.is_dir(id))
                && terms_match_iter(idx, memo, ctx, g.residual_terms(), id)
        }
        _ => {
            set.is_some_and(|s| name_id_in_set(s, nid))
                && terms_match_iter(idx, memo, ctx, g.residual_terms(), id)
        }
    }
}

fn is_complete(ids: &[EntryId], opt: &QueryOptions) -> bool {
    opt.limit
        .is_none_or(|limit| ids.len() < limit.get() as usize)
}

/// Rows of a permutation walked between checks of a row limit.
const LIMITED_WINDOW: usize = if cfg!(test) { 256 } else { 1 << 18 };

/// Name order with a row limit: walk the permutation window by window and stop at the limit.
fn first_by_name(
    idx: &VolumeIndex,
    limit: usize,
    desc: bool,
    cancellation: &QueryCancellation,
    keep: impl Fn(&mut EvalCtx, EntryId) -> bool + Sync,
) -> Result<Vec<EntryId>, QueryCancelled> {
    const CHUNK: usize = if cfg!(test) { 32 } else { 1 << 12 };
    let perm = idx.name_permutation();
    let mut ids = Vec::with_capacity(limit);
    let mut walked = 0;
    while walked < perm.len() && ids.len() < limit {
        let take = LIMITED_WINDOW.min(perm.len() - walked);
        let window = if desc {
            &perm[perm.len() - walked - take..perm.len() - walked]
        } else {
            &perm[walked..walked + take]
        };
        walked += take;
        let mut chunks: Vec<Vec<EntryId>> = window
            .par_chunks(CHUNK)
            .map(|chunk| -> Result<_, QueryCancelled> {
                cancellation.check()?;
                let mut ctx = EvalCtx::default();
                let mut out = Vec::new();
                let mut visit = |id: EntryId| {
                    if out.len() < limit && keep(&mut ctx, id) {
                        out.push(id);
                    }
                    out.len() < limit
                };
                if desc {
                    chunk.iter().rev().all(|&id| visit(id));
                } else {
                    chunk.iter().all(|&id| visit(id));
                }
                Ok(out)
            })
            .collect::<Result<_, _>>()?;
        if desc {
            chunks.reverse();
        }
        ids.extend(chunks.iter().flatten().take(limit - ids.len()));
    }
    Ok(ids)
}

/// Size/mtime order with a row limit: bounded selection over the columns, so no permutation is built or kept.
/// A row that cannot beat the current worst kept key is skipped before its name is looked at.
/// `rows` narrows the walk to those entries; `None` is every entry.
fn first_by_stat(
    idx: &VolumeIndex,
    rows: Option<&[EntryId]>,
    limit: usize,
    opt: &QueryOptions,
    cancellation: &QueryCancellation,
    keep: impl Fn(&mut EvalCtx, EntryId) -> bool + Sync,
) -> Result<Vec<EntryId>, QueryCancelled> {
    use std::sync::atomic::{AtomicU64, Ordering};
    const CHUNK: u32 = if cfg!(test) { 64 } else { 1 << 14 };

    let flip = if opt.desc { u64::MAX } else { 0 };
    let flip_id = if opt.desc { EntryId::MAX } else { 0 };
    let key = |id: EntryId| {
        flip ^ match opt.sort {
            SortKey::Size => idx.size(id),
            _ => u64::from(idx.mtime_secs(id)),
        }
    };
    let worst_kept = AtomicU64::new(u64::MAX);
    let len = rows.map_or(idx.len(), <[_]>::len) as u32;
    let mut best: Vec<(u64, EntryId)> = (0..len.div_ceil(CHUNK))
        .into_par_iter()
        .map(|chunk| -> Result<_, QueryCancelled> {
            cancellation.check()?;
            let mut ctx = EvalCtx::default();
            let mut out: Vec<(u64, EntryId)> = Vec::new();
            let start = chunk * CHUNK;
            for at in start..start.saturating_add(CHUNK).min(len) {
                let id = rows.map_or(at, |rows| rows[at as usize]);
                let key = key(id);
                if key > worst_kept.load(Ordering::Relaxed) || !keep(&mut ctx, id) {
                    continue;
                }
                out.push((key, id ^ flip_id));
                if out.len() >= limit.saturating_mul(2) {
                    out.select_nth_unstable(limit - 1);
                    out.truncate(limit);
                    worst_kept.fetch_min(out[limit - 1].0, Ordering::Relaxed);
                }
            }
            if out.len() > limit {
                out.select_nth_unstable(limit - 1);
                out.truncate(limit);
                worst_kept.fetch_min(out[limit - 1].0, Ordering::Relaxed);
            }
            Ok(out)
        })
        .try_reduce(Vec::new, |mut a, b| {
            a.extend(b);
            if a.len() > limit {
                a.select_nth_unstable(limit - 1);
                a.truncate(limit);
            }
            Ok(a)
        })?;
    best.sort_unstable();
    Ok(best.into_iter().map(|(_, id)| id ^ flip_id).collect())
}

/// Walk the pre-sorted permutation keeping entries that pass `keep` —
/// parallel chunks, order preserved by concatenation.
/// Name order is the always-maintained index column; size/mtime orders are lazily derived caches that build on the first query sorting by them (one parallel sort) and extend per generation after that.
fn materialize_filtered(
    idx: &VolumeIndex,
    opt: &QueryOptions,
    cancellation: &QueryCancellation,
    keep: impl Fn(&mut EvalCtx, EntryId) -> bool + Sync,
) -> Result<Vec<EntryId>, QueryCancelled> {
    const MAT_CHUNK: usize = 1 << 14;

    if let Some(limit) = opt.limit {
        let limit = limit.get() as usize;
        return match opt.sort {
            SortKey::Name => first_by_name(idx, limit, opt.desc, cancellation, keep),
            SortKey::Size | SortKey::Mtime => first_by_stat(idx, None, limit, opt, cancellation, keep),
        };
    }

    let size_perm;
    let mtime_perm;
    let perm: &[EntryId] = match opt.sort {
        SortKey::Name => idx.name_permutation(),
        SortKey::Size => {
            size_perm = SizePerm::get_cancellable(idx, cancellation)?;
            &size_perm.0.ids
        }
        SortKey::Mtime => {
            mtime_perm = MtimePerm::get_cancellable(idx, cancellation)?;
            &mtime_perm.0.ids
        }
    };
    let chunks: Vec<Vec<EntryId>> = perm
        .par_chunks(MAT_CHUNK)
        .map(|chunk| -> Result<_, QueryCancelled> {
            cancellation.check()?;
            let mut ctx = EvalCtx::default();
            let mut out = Vec::new();
            for (position, &id) in chunk.iter().enumerate() {
                if position.is_multiple_of(super::CANCELLATION_POLL_ENTRIES) {
                    cancellation.check()?;
                }
                if keep(&mut ctx, id) {
                    out.push(id);
                }
            }
            Ok(out)
        })
        .collect::<Result<_, _>>()?;
    let total = chunks.iter().map(Vec::len).sum();
    let mut ids = Vec::with_capacity(total);
    if opt.desc {
        for c in chunks.iter().rev() {
            cancellation.check()?;
            ids.extend(c.iter().rev());
        }
    } else {
        for c in &chunks {
            cancellation.check()?;
            ids.extend_from_slice(c);
        }
    }
    cancellation.check()?;
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::super::dates::UtcResolver;
    use super::super::{CaseMode, QueryOptions, compile, parse};
    use super::*;
    use crate::index::{Frn, RawEntry, SortKey, VolumeIndexBuilder};

    fn run(idx: &VolumeIndex, query: &str, opt: QueryOptions) -> Vec<String> {
        let ast = parse(query).unwrap();
        let q = compile(&ast, opt.case, &UtcResolver).unwrap();
        search(idx, &q, &opt)
            .0
            .ids
            .iter()
            .map(|&id| String::from_utf8_lossy(idx.name(id)).into_owned())
            .collect()
    }

    fn run_ids(idx: &VolumeIndex, query: &str, opt: QueryOptions) -> Vec<EntryId> {
        let ast = parse(query).unwrap();
        let q = compile(&ast, opt.case, &UtcResolver).unwrap();
        search(idx, &q, &opt).0.ids
    }

    fn names(idx: &VolumeIndex, query: &str) -> Vec<String> {
        run(idx, query, QueryOptions::default())
    }

    /// C:\ ├─ Docs\(dir) │ ├─ Report.PDF │ └─ notes.txt ├─ src\(dir) │ └─ main.rs └─ big.BIN
    fn sample() -> VolumeIndex {
        let day = 864_000_000_000i64;
        let entries: &[(&str, u64, u64, bool, u64, i64)] = &[
            ("Docs", 10, 5, true, 0, 100 * day),
            ("Report.PDF", 11, 10, false, 2 << 20, 19_000 * day),
            ("notes.txt", 12, 10, false, 512, 19_100 * day),
            ("src", 20, 5, true, 0, 100 * day),
            ("main.rs", 21, 20, false, 4096, 19_200 * day),
            ("big.BIN", 30, 5, false, 3 << 30, 19_300 * day),
        ];
        let mut b = VolumeIndexBuilder::new_synthetic("C:", 5);
        for (name, rec, parent, is_dir, size, mtime) in entries {
            let units: Vec<u16> = name.encode_utf16().collect();
            b.push(RawEntry {
                parent_frn: Frn(*parent),
                frn: Frn((1 << 48) | rec),
                name_utf16: &units,
                is_dir: *is_dir,
                is_reparse: false,
                is_hidden: false,
                is_system: false,
                size: *size,
                mtime: crate::query::dates::FILETIME_UNIX_EPOCH + *mtime,
            });
        }
        b.finish()
    }

    /// A limited search is exactly the head of the unlimited one, in every order, ties included.
    #[test]
    fn a_row_limit_returns_the_head_of_the_full_result() {
        let mut builder = VolumeIndexBuilder::new_synthetic("C:", 5);
        for i in 0..1500u64 {
            let name: Vec<u16> = format!("{}-{}.txt", ["ab", "ba", "cc"][i as usize % 3], i * 7919 % 211)
                .encode_utf16()
                .collect();
            builder.push(RawEntry {
                parent_frn: Frn(5),
                frn: Frn((1 << 48) | (100 + i)),
                name_utf16: &name,
                is_dir: false,
                is_reparse: false,
                is_hidden: i % 13 == 0,
                is_system: false,
                size: i * 31 % 17,
                mtime: crate::query::dates::FILETIME_UNIX_EPOCH + (i as i64 * 37 % 23) * 10_000_000,
            });
        }
        let mut idx = builder.finish();
        idx.delete(120u64);
        idx.merge_new_into_permutations(idx.len() as u32)
            .expect("fixture topology remains valid");
        for sort in [SortKey::Name, SortKey::Size, SortKey::Mtime] {
            for desc in [false, true] {
                for query in ["", "a", "ab-", "cc-1", "ab-20.txt", "nothing"] {
                    let opt = QueryOptions {
                        sort,
                        desc,
                        ..QueryOptions::default()
                    };
                    let compiled = compile(&parse(query).unwrap(), opt.case, &UtcResolver).unwrap();
                    let full = search(&idx, &compiled, &opt).0;
                    assert!(full.complete);
                    for limit in [1u32, 2, 7, 60, 499, 5000] {
                        let limited = QueryOptions {
                            limit: std::num::NonZeroU32::new(limit),
                            ..opt
                        };
                        let head = &full.ids[..full.ids.len().min(limit as usize)];
                        let fresh = search(&idx, &compiled, &limited).0;
                        assert_eq!(fresh.ids, head, "{query:?} {limited:?}");
                        assert!(!fresh.complete || fresh.ids == full.ids);
                        let refined = refine(&idx, &compiled, &limited, &full.ids).0;
                        assert_eq!(refined.ids, head, "refined {query:?} {limited:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn substring_smart_case() {
        let idx = sample();
        assert_eq!(names(&idx, "report"), vec!["Report.PDF"]);
        assert_eq!(names(&idx, "Report"), vec!["Report.PDF"]);
        assert_eq!(names(&idx, "REPORT.pdf"), Vec::<String>::new());
        let opt = QueryOptions {
            case: CaseMode::Insensitive,
            ..Default::default()
        };
        assert_eq!(run(&idx, "REPORT", opt), vec!["Report.PDF"]);
    }

    #[test]
    fn and_or_not() {
        let idx = sample();
        assert_eq!(names(&idx, "main rs"), vec!["main.rs"]);
        let mut both = names(&idx, "pdf | txt");
        both.sort();
        assert_eq!(both, vec!["Report.PDF", "notes.txt"]);
        assert_eq!(names(&idx, ".txt !notes"), Vec::<String>::new());
    }

    #[test]
    fn ext_filter_case_insensitive_and_files_only() {
        let idx = sample();
        assert_eq!(names(&idx, "ext:pdf"), vec!["Report.PDF"]);
        let mut multi = names(&idx, "ext:pdf;rs");
        multi.sort();
        assert_eq!(multi, vec!["Report.PDF", "main.rs"]);
        assert!(
            names(&idx, "ext:Report.PDF").is_empty(),
            "a suffix spanning two dotted segments is not the final extension"
        );
    }

    #[test]
    fn size_filter_excludes_dirs() {
        let idx = sample();
        assert_eq!(names(&idx, "size:>1gb"), vec!["big.BIN"]);
        assert_eq!(names(&idx, "size:512"), vec!["notes.txt"]);
        assert_eq!(names(&idx, "size:0 folder:"), Vec::<String>::new());
    }

    #[test]
    fn folder_and_file_filters() {
        let idx = sample();
        let mut dirs = names(&idx, "folder:");
        dirs.sort();
        assert_eq!(dirs, vec!["C:", "Docs", "src"]);
        assert_eq!(names(&idx, "folder:doc"), vec!["Docs"]);
    }

    #[test]
    fn path_terms() {
        let idx = sample();
        let mut in_docs = names(&idx, r"docs\");
        in_docs.sort();
        assert_eq!(in_docs, vec!["Report.PDF", "notes.txt"]);
        assert_eq!(names(&idx, r"path:src main"), vec!["main.rs"]);
    }

    #[test]
    fn wildcards_anchor_to_whole_name() {
        let idx = sample();
        assert_eq!(names(&idx, "*.rs"), vec!["main.rs"]);
        assert_eq!(names(&idx, "main.?s"), vec!["main.rs"]);
        assert_eq!(names(&idx, "*.r"), Vec::<String>::new());
        assert_eq!(names(&idx, "main*"), vec!["main.rs"]);
        assert_eq!(names(&idx, "*ain*"), vec!["main.rs"]);
        assert_eq!(names(&idx, "ain*"), Vec::<String>::new());
    }

    #[test]
    fn wildcards_keep_internal_stars_in_every_anchored_shape() {
        let idx = sample();
        for (text, expected) in [
            ("m*in*", "main.rs"),
            ("*notes*txt", "notes.txt"),
            ("*p*o*", "Report.PDF"),
        ] {
            for case in [CaseMode::Smart, CaseMode::Insensitive, CaseMode::Sensitive] {
                let options = QueryOptions {
                    case,
                    ..QueryOptions::default()
                };
                assert_eq!(
                    run(&idx, text, options),
                    [expected],
                    "query {text:?}, case {case:?}"
                );
            }
        }
    }

    #[test]
    fn regex_term() {
        let idx = sample();
        assert_eq!(names(&idx, "regex:^ma.n\\.rs$"), vec!["main.rs"]);
    }

    #[test]
    fn regex_and_wildcard_match_a_lone_surrogate_name() {
        let mut builder = VolumeIndexBuilder::new_synthetic("C:", 5);
        let name = [b'A' as u16, 0xD800, b'B' as u16];
        builder.push(RawEntry {
            parent_frn: Frn(5),
            frn: Frn((1u64 << 48) | 0x000A),
            name_utf16: &name,
            is_dir: false,
            is_reparse: false,
            is_hidden: false,
            is_system: false,
            size: 1,
            mtime: 1,
        });
        let idx = builder.finish();

        for query in [r#"regex:"^A.*B$""#, "A?B"] {
            let ast = parse(query).unwrap();
            let compiled = compile(&ast, CaseMode::Sensitive, &UtcResolver).unwrap();
            let result = search(&idx, &compiled, &QueryOptions::default()).0;
            assert_eq!(result.ids.len(), 1, "query `{query}` lost the WTF-8 name");
            assert_eq!(idx.name(result.ids[0]), [b'A', 0xED, 0xA0, 0x80, b'B']);
        }
    }

    #[test]
    fn canonical_equivalence_covers_literals_globs_paths_case_negation_and_refine() {
        let mut builder = VolumeIndexBuilder::new_synthetic("C:", 5);
        let entries: &[(u64, u64, &str, bool)] = &[
            (40, 5, "Cafe\u{301}", true),
            (41, 40, "re\u{301}sume\u{301}.txt", false),
            (42, 5, "Café-report.txt", false),
            (43, 5, "E\u{301}cole.TXT", false),
            (44, 5, "archive.re\u{301}sume\u{301}", false),
            (46, 5, "\u{212a}elvin.txt", false),
            (47, 5, "kelvin.txt", false),
            (48, 5, "I\u{307}stanbul.txt", false),
        ];
        for &(record, parent, name, is_dir) in entries {
            let units: Vec<u16> = name.encode_utf16().collect();
            builder.push(RawEntry {
                parent_frn: Frn(parent),
                frn: Frn((1 << 48) | record),
                name_utf16: &units,
                is_dir,
                is_reparse: false,
                is_hidden: false,
                is_system: false,
                size: 1,
                mtime: 1,
            });
        }
        let barrier_name = [
            b'e' as u16,
            0xD800,
            0x0301,
            b'.' as u16,
            b't' as u16,
            b'x' as u16,
            b't' as u16,
        ];
        builder.push(RawEntry {
            parent_frn: Frn(5),
            frn: Frn((1 << 48) | 0x002D),
            name_utf16: &barrier_name,
            is_dir: false,
            is_reparse: false,
            is_hidden: false,
            is_system: false,
            size: 1,
            mtime: 1,
        });
        let idx = builder.finish();
        let id = |record| idx.entry_by_record(record).unwrap();
        let sorted = |mut ids: Vec<EntryId>| {
            ids.sort_unstable();
            ids
        };

        assert_eq!(
            sorted(run_ids(&idx, "café", QueryOptions::default())),
            sorted(vec![id(40), id(42)])
        );
        assert_eq!(
            sorted(run_ids(&idx, "café*", QueryOptions::default())),
            sorted(vec![id(40), id(42)])
        );
        assert_eq!(
            run_ids(&idx, "*résumé.txt", QueryOptions::default()),
            vec![id(41)]
        );
        assert_eq!(
            run_ids(&idx, "*fé-rep*", QueryOptions::default()),
            vec![id(42)]
        );

        assert_eq!(
            run_ids(&idx, "résumé.?xt", QueryOptions::default()),
            vec![id(41)]
        );

        let path_hits = run_ids(&idx, "path:café", QueryOptions::default());
        assert!(path_hits.contains(&id(40)));
        assert!(path_hits.contains(&id(41)));

        let sensitive = QueryOptions {
            case: CaseMode::Sensitive,
            ..Default::default()
        };
        assert_eq!(run_ids(&idx, "école", sensitive), Vec::<u32>::new());
        assert_eq!(run_ids(&idx, "École", sensitive), vec![id(43)]);
        assert_eq!(
            run_ids(&idx, "Kelvin", sensitive),
            vec![id(46)],
            "NFC's non-ASCII Kelvin singleton must be visible to ASCII K"
        );
        assert_eq!(
            run_ids(&idx, "kelvin", sensitive),
            vec![id(47)],
            "canonical equivalence must not erase sensitive case"
        );
        let insensitive = QueryOptions {
            case: CaseMode::Insensitive,
            ..Default::default()
        };
        assert_eq!(run_ids(&idx, "éCOLE", insensitive), vec![id(43)]);
        assert_eq!(
            sorted(run_ids(&idx, "kelvin", insensitive)),
            sorted(vec![id(46), id(47)])
        );
        assert_eq!(
            run_ids(&idx, "İstanbul", insensitive),
            vec![id(48)],
            "NFC must precede the length-preserving fold on both sides"
        );
        assert_eq!(
            run_ids(&idx, "\u{212a}elvin", QueryOptions::default()),
            vec![id(46)],
            "canonical-equivalent smart-case spellings chose different domains"
        );
        assert_eq!(
            run_ids(&idx, "İstanbul", QueryOptions::default()),
            vec![id(48)],
            "smart case must retain canonical equivalence when NFC and fold do not commute"
        );
        assert_eq!(
            run_ids(&idx, "path:İstanbul", QueryOptions::default()),
            vec![id(48)],
            "canonical folded paths must derive from original spelling"
        );

        assert!(!run_ids(&idx, "file: !café", QueryOptions::default()).contains(&id(42)));
        assert_eq!(
            run_ids(&idx, "ext:résumé", QueryOptions::default()),
            vec![id(44)]
        );

        assert!(
            !run_ids(&idx, "é", QueryOptions::default()).contains(&id(45)),
            "NFC composition crossed a lone-surrogate barrier"
        );
        assert_eq!(
            run_ids(&idx, "\u{301}", QueryOptions::default()),
            vec![id(45)],
            "the combining mark after the barrier remains searchable"
        );

        assert_eq!(
            run_ids(&idx, r#"regex:"^résumé\.txt$""#, QueryOptions::default()),
            Vec::<u32>::new()
        );
        let whole = super::super::compile_whole_regex(
            r"^résumé\.txt$",
            CaseMode::Smart,
            super::super::RegexScope::Name,
        )
        .unwrap();
        assert_eq!(
            search(&idx, &whole, &QueryOptions::default()).0.ids,
            Vec::<u32>::new()
        );

        let sequence = ["ré", "re\u{301}s", "résu", "re\u{301}sume\u{301}"];
        let opt = QueryOptions::default();
        let mut previous: Option<(super::super::CompiledQuery, Vec<EntryId>)> = None;
        for text in sequence {
            let compiled = compile(&parse(text).unwrap(), opt.case, &UtcResolver).unwrap();
            let fresh = search(&idx, &compiled, &opt).0.ids;
            if let Some((prior, ids)) = &previous {
                assert!(
                    super::super::subsumes(prior, &opt, &compiled, &opt),
                    "canonical incremental typing unexpectedly went cold at {text:?}"
                );
                assert_eq!(refine(&idx, &compiled, &opt, ids).0.ids, fresh);
            }
            previous = Some((compiled, fresh));
        }
    }

    /// The literal prefilter must never lose a match: a regex query through the engine (prefiltered pool sweep + residual, or a full scan when no literal exists) must equal a naive `Regex::is_match` over every name,
    /// for every case mode and a spread of pattern shapes.
    /// This is the one unacceptable failure mode — a superset prefilter that drops a real hit.
    #[test]
    fn regex_matches_naive_oracle() {
        use regex::bytes::RegexBuilder;

        struct Rng(u64);
        impl Rng {
            fn next(&mut self) -> u64 {
                let mut x = self.0;
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                self.0 = x;
                x
            }
        }
        let frags = [
            "report",
            "Report",
            "main",
            "src",
            "日本",
            "語",
            "data",
            "DLL",
            "exe",
            "img",
            "2024",
            "v2",
            "ファイル",
            "tmp",
        ];
        let exts = [".rs", ".txt", ".PDF", ".dll", ".log", ".日", ""];
        let mut rng = Rng(0x9E37_79B9);
        let mut b = VolumeIndexBuilder::new_synthetic("C:", 5);
        let mut made: Vec<String> = vec!["C:".to_string()];
        for i in 0..300u64 {
            let mut name = String::new();
            for _ in 0..=(rng.next() % 3) {
                name.push_str(frags[rng.next() as usize % frags.len()]);
            }
            name.push_str(exts[rng.next() as usize % exts.len()]);
            if name.is_empty() {
                name.push('x');
            }
            let units: Vec<u16> = name.encode_utf16().collect();
            b.push(RawEntry {
                parent_frn: Frn(5),
                frn: Frn((1 << 48) | (100 + i)),
                name_utf16: &units,
                is_dir: false,
                is_reparse: false,
                is_hidden: false,
                is_system: false,
                size: i,
                mtime: i as i64,
            });
            made.push(name);
        }
        let idx = b.finish();

        let patterns = [
            "^report",
            "report",
            "ort",
            "main.*rs$",
            "日.*語",
            "[0-9]+",
            "v[0-9]",
            r".*\.rs$",
            r"\.dll$",
            "dll|exe",
            "^$",
            "Report",
            "REPORT",
            "src.*main",
            r"^\d",
            ".*",
            "ファイル",
            "(report|main)",
            r"tmp.*\.log$",
            "日本",
        ];
        let cases = [CaseMode::Smart, CaseMode::Insensitive, CaseMode::Sensitive];
        for pat in patterns {
            for case in cases {
                let opt = QueryOptions {
                    case,
                    ..Default::default()
                };
                let ci = match case {
                    CaseMode::Insensitive => true,
                    CaseMode::Sensitive => false,
                    CaseMode::Smart => !crate::wtf8::has_uppercase(pat),
                };
                let re = RegexBuilder::new(pat)
                    .case_insensitive(ci)
                    .dot_matches_new_line(true)
                    .build()
                    .unwrap();
                let mut expect: Vec<String> = made
                    .iter()
                    .filter(|n| re.is_match(n.as_bytes()))
                    .cloned()
                    .collect();
                expect.sort();
                let mut got = run(&idx, &format!(r#"regex:"{pat}""#), opt);
                got.sort();
                assert_eq!(
                    got, expect,
                    "regex `{pat}` (case {case:?}) diverged from the naive oracle"
                );
            }
        }
    }

    #[test]
    fn date_filter_utc() {
        let idx = sample();
        let r = names(&idx, "dm:>=1650 ext:pdf");
        assert_eq!(r, vec!["Report.PDF"]);
    }

    /// Whole-query regex mode (ADR-0023): the entire text is one regex, no parsing/operators, matched against the name or the full path per scope.
    #[test]
    fn whole_regex_mode_name_and_path_scope() {
        use super::super::{RegexScope, compile_whole_regex};

        let idx = sample();
        let run_re = |pat: &str, scope: RegexScope| {
            let q = compile_whole_regex(pat, CaseMode::Smart, scope).unwrap();
            let mut got: Vec<String> = search(&idx, &q, &QueryOptions::default())
                .0
                .ids
                .iter()
                .map(|&id| String::from_utf8_lossy(idx.name(id)).into_owned())
                .collect();
            got.sort();
            got
        };

        assert_eq!(run_re(r"\.rs$", RegexScope::Name), vec!["main.rs"]);
        assert_eq!(run_re("^report", RegexScope::Name), vec!["Report.PDF"]);
        assert_eq!(
            run_re("pdf|txt", RegexScope::Name),
            vec!["Report.PDF", "notes.txt"]
        );
        assert_eq!(run_re(r"[0-9]", RegexScope::Name), Vec::<String>::new());

        assert_eq!(
            run_re(r"docs.*\.pdf$", RegexScope::Path),
            vec!["Report.PDF"]
        );

        assert!(compile_whole_regex("(", CaseMode::Smart, RegexScope::Name).is_err());
        assert!(compile_whole_regex("(a{500}){500}", CaseMode::Smart, RegexScope::Name).is_err());
    }

    #[test]
    fn empty_query_matches_all_live_entries() {
        let idx = sample();
        assert_eq!(names(&idx, "").len(), idx.live_len());
    }

    #[test]
    fn fresh_and_refined_results_keep_driver_labels_and_scan_counts() {
        let idx = sample();
        let options = QueryOptions::default();
        let all = compile(&parse("").unwrap(), options.case, &UtcResolver).unwrap();
        let (previous, metrics) = search(&idx, &all, &options);
        assert_eq!(metrics.driver, "perm-walk");
        assert_eq!(metrics.entries_scanned, idx.len() as u64);
        for (text, driver) in [
            ("report", "pool-scan"),
            ("*.rs", "suffix"),
            ("a", "full-scan"),
            ("é", "canonical-scan"),
        ] {
            let query = compile(&parse(text).unwrap(), options.case, &UtcResolver).unwrap();
            assert!(super::super::subsumes(&all, &options, &query, &options));
            let (fresh, fresh_metrics) = search(&idx, &query, &options);
            let (refined, refined_metrics) = refine(&idx, &query, &options, &previous.ids);
            assert_eq!(refined.ids, fresh.ids, "{text:?}");
            assert_eq!(fresh_metrics.driver, driver, "{text:?}");
            assert_eq!(refined_metrics.driver, driver, "{text:?}");
            assert_eq!(fresh_metrics.entries_scanned, idx.len() as u64);
            assert_eq!(refined_metrics.entries_scanned, previous.ids.len() as u64);
        }
    }

    #[test]
    fn sort_orders() {
        let idx = sample();
        let by_size = run(
            &idx,
            "file:",
            QueryOptions {
                sort: SortKey::Size,
                ..Default::default()
            },
        );
        assert_eq!(
            by_size,
            vec!["notes.txt", "main.rs", "Report.PDF", "big.BIN"]
        );
        let by_size_desc = run(
            &idx,
            "file:",
            QueryOptions {
                sort: SortKey::Size,
                desc: true,
                ..Default::default()
            },
        );
        assert_eq!(
            by_size_desc,
            vec!["big.BIN", "Report.PDF", "main.rs", "notes.txt"]
        );
    }

    #[test]
    fn tombstones_are_excluded() {
        let mut idx = sample();
        idx.delete(11);
        assert_eq!(names(&idx, "report"), Vec::<String>::new());
    }

    #[test]
    fn hidden_system_excluded_by_default_and_toggleable() {
        let mut b = VolumeIndexBuilder::new_synthetic("C:", 5);
        let mk = |name: &str| name.encode_utf16().collect::<Vec<u16>>();
        let (bin, ghost, vis) = (mk("$Recycle.Bin"), mk("ghost.txt"), mk("visible.txt"));
        let mut push = |rec: u64, parent: u64, name: &[u16], is_dir, is_system| {
            b.push(RawEntry {
                parent_frn: Frn(parent),
                frn: Frn((1 << 48) | rec),
                name_utf16: name,
                is_dir,
                is_reparse: false,
                is_hidden: false,
                is_system,
                size: 1,
                mtime: 1,
            });
        };
        push(10, 5, &bin, true, true);
        push(11, 10, &ghost, false, false);
        push(20, 5, &vis, false, false);
        let idx = b.finish();

        assert_eq!(names(&idx, "txt"), vec!["visible.txt"]);
        assert_eq!(names(&idx, "").len(), 2);

        let all = run(
            &idx,
            "txt",
            QueryOptions {
                include_hidden_system: true,
                ..Default::default()
            },
        );
        let mut all = all;
        all.sort();
        assert_eq!(all, vec!["ghost.txt", "visible.txt"]);
    }

    /// Pool-scan vs naive oracle over deterministic pseudo-random names,
    /// including multibyte, surrogate pairs, boundary-adjacent repeats and post-rename stale pool gaps.
    #[test]
    fn pool_scan_matches_naive_oracle() {
        use std::fmt::Write as _;

        struct Rng(u64);
        impl Rng {
            fn next(&mut self) -> u64 {
                let mut x = self.0;
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                self.0 = x;
                x
            }
        }
        let fragments = [
            "ab",
            "abc",
            "日本",
            "語",
            "x",
            "𠮷",
            "report",
            "Report",
            "ort",
            "tab",
            "TAB",
            "ba",
            "ファイル",
        ];
        let mut rng = Rng(42);
        let mut b = VolumeIndexBuilder::new_synthetic("C:", 5);
        let mut names_made: Vec<String> = Vec::new();
        for i in 0..500u64 {
            let mut name = String::new();
            for _ in 0..=(rng.next() % 4) {
                name.push_str(fragments[(rng.next() % fragments.len() as u64) as usize]);
            }
            write!(name, "_{i}").unwrap();
            let units: Vec<u16> = name.encode_utf16().collect();
            b.push(RawEntry {
                parent_frn: Frn(5),
                frn: Frn((1 << 48) | (100 + i)),
                name_utf16: &units,
                is_dir: false,
                is_reparse: false,
                is_hidden: false,
                is_system: false,
                size: i,
                mtime: i as i64,
            });
            names_made.push(name);
        }
        let mut idx = b.finish();
        for i in (0..500u64).step_by(7) {
            let new_name = format!("renamed_{i}_abba");
            let units: Vec<u16> = new_name.encode_utf16().collect();
            let first_new = idx.len() as u32;
            idx.upsert_synthetic(&RawEntry {
                parent_frn: Frn(5),
                frn: Frn((1 << 48) | (100 + i)),
                name_utf16: &units,
                is_dir: false,
                is_reparse: false,
                is_hidden: false,
                is_system: false,
                size: i,
                mtime: i as i64,
            });
            idx.merge_new_into_permutations(first_new)
                .expect("fixture topology remains valid");
            names_made[i as usize] = new_name;
        }

        let needles = [
            "ab",
            "abc",
            "ba",
            "abba",
            "日本",
            "語x",
            "𠮷",
            "report",
            "ort",
            "tab",
            "_3",
            "renamed",
            "zzz_nothing",
        ];
        for needle in needles {
            let mut expect: Vec<String> = names_made
                .iter()
                .filter(|n| n.to_lowercase().contains(needle))
                .cloned()
                .collect();
            expect.sort();
            let mut got = names(&idx, needle);
            got.sort();
            assert_eq!(got, expect, "needle `{needle}` diverged from oracle");
        }

        let upper_needles = ["Report", "Rep", "TAB", "Ort"];
        assert!(
            names_made.iter().any(|n| n.contains("Report")),
            "oracle coverage: mixed-case names must exist"
        );
        for needle in upper_needles {
            let mut expect: Vec<String> = names_made
                .iter()
                .filter(|n| n.contains(needle))
                .cloned()
                .collect();
            expect.sort();
            let mut got = names(&idx, needle);
            got.sort();
            assert_eq!(got, expect, "smart-case needle `{needle}` diverged");
        }
        let sensitive = QueryOptions {
            case: CaseMode::Sensitive,
            ..Default::default()
        };
        for needle in needles.iter().chain(upper_needles.iter()) {
            let mut expect: Vec<String> = names_made
                .iter()
                .filter(|n| n.contains(needle))
                .cloned()
                .collect();
            expect.sort();
            let mut got = run(&idx, needle, sensitive);
            got.sort();
            assert_eq!(got, expect, "sensitive needle `{needle}` diverged");
        }

        let sequences: &[&[&str]] = &[
            &["", "a", "ab", "abb", "abba"],
            &["r", "re", "rep", "repo", "report"],
            &["ab", "ab ba", "ab ba _3"],
            &["日", "日本", "日本 語"],
            &["t", "ta", "tab", "tab *ab*"],
            &["re", "renamed", "renamed !zzz"],
            &["a", "a size:>100", "a size:>100 size:<400"],
            &["", "x", "x𠮷"],
            &["or", "Ort"],
        ];
        let opts = [
            QueryOptions::default(),
            QueryOptions {
                sort: SortKey::Size,
                desc: true,
                ..Default::default()
            },
        ];
        let mut refined_pairs = 0;
        for opt in opts {
            for seq in sequences {
                let mut prev: Option<(super::super::CompiledQuery, Vec<EntryId>)> = None;
                for text in *seq {
                    let q = compile(&parse(text).unwrap(), opt.case, &UtcResolver).unwrap();
                    let fresh = search(&idx, &q, &opt).0.ids;
                    if let Some((pq, pids)) = &prev
                        && super::super::subsumes(pq, &opt, &q, &opt)
                    {
                        let refined = refine(&idx, &q, &opt, pids).0.ids;
                        assert_eq!(
                            refined, fresh,
                            "refine diverged from fresh search at `{text}` (sort {:?})",
                            opt.sort
                        );
                        refined_pairs += 1;
                    }
                    prev = Some((q, fresh));
                }
            }
        }
        assert!(
            refined_pairs >= 20,
            "subsumption barely fired ({refined_pairs} pairs) — the oracle is vacuous"
        );
    }
}

#[cfg(test)]
mod proptests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use proptest::prelude::*;

    use super::super::dates::UtcResolver;
    use super::super::{
        CaseMode, CompiledQuery, QueryOptions, RegexScope, compile, compile_whole_regex, parse,
        subsumes,
    };
    use super::{EntryId, QueryCancellation, refine, search, search_within_cancellable};
    use crate::index::{Frn, RawEntry, SortKey, VolumeIndex, VolumeIndexBuilder};

    static REFINED_PAIRS: AtomicU64 = AtomicU64::new(0);

    /// First rows of `q` out of the candidates `previous` leaves behind, when it leaves any.
    fn within(idx: &VolumeIndex, previous: &CompiledQuery, q: &CompiledQuery, opt: &QueryOptions, limit: u32) -> Option<Vec<EntryId>> {
        let limited = QueryOptions {
            limit: std::num::NonZeroU32::new(limit),
            ..*opt
        };
        let candidates = search(idx, previous, &limited).0.candidates?;
        let found = search_within_cancellable(idx, q, &limited, &candidates, &QueryCancellation::new());
        Some(found.expect("fresh cancellation token cannot cancel").0.ids)
    }

    /// Name fragments spanning the matcher domains the subsumption algebra bridges: ASCII case pairs (smart-case fold ↔ orig), multibyte UTF-8 (fold is length-preserving per code point), a surrogate pair, and extension-shaped tails.
    /// Short and overlapping so random concatenations collide and the typed prefixes/suffixes actually subsume.
    const FRAGMENTS: &[&str] = &[
        "ab", "abc", "Re", "report", "Report", "ort", "tab", "TAB", "日本", "語", "𠮷", "x",
        "main", "é", "e\u{301}", ".rs", ".txt", ".PDF",
    ];

    /// One generated index entry: a name plus the attributes the option cross-product reads (dir/hidden/system for visibility, size/mtime for the sort columns).
    #[derive(Debug, Clone)]
    struct GenEntry {
        name: String,
        is_dir: bool,
        is_hidden: bool,
        is_system: bool,
        size: u64,
        mtime: i64,
    }

    fn entry_strategy() -> impl Strategy<Value = GenEntry> {
        const EPOCH: i64 = crate::query::dates::FILETIME_UNIX_EPOCH;
        (
            proptest::collection::vec(0usize..FRAGMENTS.len(), 1..=4),
            any::<bool>(),
            any::<bool>(),
            any::<bool>(),
            0u64..(8u64 << 30),
            EPOCH..(EPOCH + 20_000i64 * 864_000_000_000),
        )
            .prop_map(|(parts, is_dir, is_hidden, is_system, size, mtime)| {
                let name: String = parts.iter().map(|&i| FRAGMENTS[i]).collect();
                GenEntry {
                    name,
                    is_dir,
                    is_hidden,
                    is_system,
                    size,
                    mtime,
                }
            })
    }

    fn build_index(entries: &[GenEntry]) -> VolumeIndex {
        let mut b = VolumeIndexBuilder::new_synthetic("C:", 5);
        for (i, e) in entries.iter().enumerate() {
            let units: Vec<u16> = e.name.encode_utf16().collect();
            b.push(RawEntry {
                parent_frn: Frn(5),
                frn: Frn((1 << 48) | (100 + i as u64)),
                name_utf16: &units,
                is_dir: e.is_dir,
                is_reparse: false,
                is_hidden: e.is_hidden,
                is_system: e.is_system,
                size: e.size,
                mtime: e.mtime,
            });
        }
        b.finish()
    }

    /// A typed-query growth step: each variant appends to the previous text so the result *usually* narrows — the case subsumption is designed for.
    /// Suffix/filter steps mix in the non-name matcher domains.
    #[derive(Debug, Clone)]
    enum Step {
        /// Append the next character of a fragment (incremental typing).
        Frag(usize),
        /// Append a whole extra name term (AND narrows further).
        Term(usize),
        /// Append a `*lit*` wildcard term.
        Wildcard(usize),
        /// Append a negated name term.
        Not(usize),
        /// Append a `size:` lower-bound filter.
        Size(u64),
        /// Append a `file:` / `folder:` filter.
        IsDir(bool),
        /// Append an `ext:` filter.
        Ext(usize),
        /// A backspace-like reset to a shorter prefix (deliberately *widens*,
        /// so subsumption must decline — keeps the oracle honest).
        Truncate,
    }

    fn step_strategy() -> impl Strategy<Value = Step> {
        prop_oneof![
            (0usize..FRAGMENTS.len()).prop_map(Step::Frag),
            (0usize..FRAGMENTS.len()).prop_map(Step::Term),
            (0usize..FRAGMENTS.len()).prop_map(Step::Wildcard),
            (0usize..FRAGMENTS.len()).prop_map(Step::Not),
            (1u64..(4u64 << 30)).prop_map(Step::Size),
            any::<bool>().prop_map(Step::IsDir),
            (0usize..3usize).prop_map(Step::Ext),
            Just(Step::Truncate),
        ]
    }

    /// Turn a step sequence into a growing list of query texts.
    /// `Truncate` chops the trailing whitespace-delimited atom; every other step appends.
    fn texts_from_steps(steps: &[Step]) -> Vec<String> {
        use std::fmt::Write as _;
        const EXTS: &[&str] = &["rs", "txt", "pdf"];
        let mut cur = String::new();
        let mut out = vec![cur.clone()];
        for step in steps {
            match step {
                Step::Frag(i) => cur.push_str(FRAGMENTS[*i]),
                Step::Term(i) => {
                    cur.push(' ');
                    cur.push_str(FRAGMENTS[*i]);
                }
                Step::Wildcard(i) => {
                    cur.push_str(" *");
                    cur.push_str(FRAGMENTS[*i].trim_start_matches('.'));
                    cur.push('*');
                }
                Step::Not(i) => {
                    cur.push_str(" !");
                    cur.push_str(FRAGMENTS[*i].trim_start_matches('.'));
                }
                Step::Size(min) => {
                    write!(cur, " size:>{min}").expect("writing to a String is infallible");
                }
                Step::IsDir(d) => {
                    cur.push_str(if *d { " folder:" } else { " file:" });
                }
                Step::Ext(i) => {
                    cur.push_str(" ext:");
                    cur.push_str(EXTS[*i]);
                }
                Step::Truncate => {
                    let trimmed = cur.trim_end();
                    let keep = trimmed.rfind(char::is_whitespace).unwrap_or(0);
                    cur.truncate(keep);
                }
            }
            out.push(cur.clone());
        }
        out
    }

    /// Compile one query text honoring whole-query regex mode (then the text *is* the pattern).
    /// Returns `None` when the text fails to compile (an invalid regex fragment); the caller skips that step.
    fn compile_text(text: &str, opt: &QueryOptions) -> Option<CompiledQuery> {
        if opt.regex_mode {
            compile_whole_regex(text, opt.case, opt.regex_scope).ok()
        } else {
            compile(&parse(text).ok()?, opt.case, &UtcResolver).ok()
        }
    }

    fn options_strategy() -> impl Strategy<Value = QueryOptions> {
        (
            prop_oneof![
                Just(SortKey::Name),
                Just(SortKey::Size),
                Just(SortKey::Mtime)
            ],
            any::<bool>(),
            prop_oneof![
                Just(CaseMode::Smart),
                Just(CaseMode::Insensitive),
                Just(CaseMode::Sensitive)
            ],
            any::<bool>(),
            any::<bool>(),
            prop_oneof![Just(RegexScope::Name), Just(RegexScope::Path)],
        )
            .prop_map(
                |(sort, desc, case, include_hidden_system, regex_mode, regex_scope)| QueryOptions {
                    sort,
                    desc,
                    case,
                    include_hidden_system,
                    regex_mode,
                    regex_scope,
                    limit: None,
                },
            )
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]
        #[test]
        fn refine_equals_fresh_whenever_subsumed(
            entries in proptest::collection::vec(entry_strategy(), 1..40),
            steps in proptest::collection::vec(step_strategy(), 1..8),
            opt in options_strategy(),
        ) {
            let idx = build_index(&entries);
            let texts = texts_from_steps(&steps);

            let mut prev: Option<(CompiledQuery, Vec<EntryId>)> = None;
            for text in &texts {
                let Some(q) = compile_text(text, &opt) else {
                    prev = None;
                    continue;
                };
                let fresh = search(&idx, &q, &opt).0.ids;

                if let Some((pq, pids)) = &prev
                    && subsumes(pq, &opt, &q, &opt)
                {
                    let refined = refine(&idx, &q, &opt, pids).0.ids;
                    if let Some(first) = within(&idx, pq, &q, &opt, 3) {
                        prop_assert_eq!(&first, &fresh[..fresh.len().min(3)], "candidates diverged at `{}` (opt {:?})", text, opt);
                    }
                    prop_assert_eq!(
                        &refined,
                        &fresh,
                        "refine diverged from fresh search at `{}` (opt {:?})",
                        text,
                        opt
                    );
                    REFINED_PAIRS.fetch_add(1, Ordering::Relaxed);
                }
                prev = Some((q, fresh));
            }
        }
    }

    #[test]
    fn subsumption_fires_at_least_sometimes() {
        let entries: Vec<GenEntry> = (0..30u64)
            .map(|i| {
                let name = format!(
                    "{}{}{}",
                    FRAGMENTS[i as usize % FRAGMENTS.len()],
                    FRAGMENTS[(i as usize + 3) % FRAGMENTS.len()],
                    if i % 2 == 0 { ".rs" } else { ".txt" },
                );
                GenEntry {
                    name,
                    is_dir: i % 5 == 0,
                    is_hidden: i % 7 == 0,
                    is_system: i % 11 == 0,
                    size: i * 1024,
                    mtime: crate::query::dates::FILETIME_UNIX_EPOCH + i as i64 * 864_000_000_000,
                }
            })
            .collect();
        let idx = build_index(&entries);

        let mut local_fired = 0u64;
        let mut within_fired = 0u64;
        for sort in [SortKey::Name, SortKey::Size, SortKey::Mtime] {
            for case in [CaseMode::Smart, CaseMode::Insensitive, CaseMode::Sensitive] {
                let opt = QueryOptions {
                    sort,
                    case,
                    ..Default::default()
                };
                let seq = ["", "r", "re", "rep", "repo", "report", "report .rs"];
                let mut prev: Option<(CompiledQuery, Vec<EntryId>)> = None;
                for text in seq {
                    let q = compile_text(text, &opt).expect("static texts compile");
                    let fresh = search(&idx, &q, &opt).0.ids;
                    if let Some((pq, pids)) = &prev
                        && subsumes(pq, &opt, &q, &opt)
                    {
                        let refined = refine(&idx, &q, &opt, pids).0.ids;
                        assert_eq!(
                            refined, fresh,
                            "refine diverged from fresh search at `{text}` (opt {opt:?})"
                        );
                        local_fired += 1;
                        if let Some(first) = within(&idx, pq, &q, &opt, 3) {
                            assert_eq!(first, fresh[..fresh.len().min(3)], "candidates diverged at `{text}` (opt {opt:?})");
                            within_fired += 1;
                        }
                    }
                    prev = Some((q, fresh));
                }
            }
        }
        assert!(
            local_fired >= 9,
            "subsumption barely fired ({local_fired}) — the oracle is vacuous"
        );
        assert!(within_fired >= 6, "candidates were barely used ({within_fired})");
        REFINED_PAIRS.fetch_add(local_fired, Ordering::Relaxed);
    }
}
