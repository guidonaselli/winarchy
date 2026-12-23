const CANCELLATION_POLL_SHIFT: u32 = 12;

use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use super::frn::FrnIndex;
use super::{EncodedEntry, EntryId, Frn, NO_PARENT, RawEntry, RecordNo, VolumeIndex, flags};

const NTFS_ROOT_RECORD: RecordNo = RecordNo(5);

/// Trust policy used when finalizing an initial index.
///
/// Production scans must carry the exact record+sequence identity read from NTFS record 5. Synthetic fixtures deliberately use a bare record number so tests can construct small forests without manufacturing on-disk metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinalizeMode {
    /// Reject every ambiguous, incomplete, or cyclic topology before publish.
    StrictProduction,
    /// Preserve fixture conveniences such as attaching an intentionally unresolved parent to the synthetic root.
    SyntheticFixture,
}

/// A strict initial index could not prove one complete rooted NTFS forest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum IndexBuildError {
    /// NTFS root record 5 did not carry a non-zero sequence number.
    #[error(
        "invalid exact NTFS root reference {root:?}; expected record 5 with a non-zero sequence"
    )]
    InvalidRootReference {
        /// Invalid full root reference supplied by the scanner.
        root: Frn,
    },
    /// A live object used a sequence-zero reference in production metadata.
    #[error("entry {entry} has an invalid sequence-zero object reference {object:?}")]
    InvalidObjectReference {
        /// Entry carrying the invalid identity.
        entry: EntryId,
        /// Sequence-zero identity.
        object: Frn,
    },
    /// One record number described several generations/kinds, or a directory appeared as more than one live row.
    #[error("live object rows do not form unambiguous NTFS generations")]
    AmbiguousObjectIdentity,
    /// A child named itself as its directory parent.
    #[error("entry {entry} ({child:?}) names itself as parent {parent:?}")]
    SelfParent {
        /// Child entry.
        entry: EntryId,
        /// Child object reference.
        child: Frn,
        /// Invalid parent reference.
        parent: Frn,
    },
    /// No live object with the exact parent generation exists.
    #[error("entry {entry} ({child:?}) has unresolved exact parent {parent:?}")]
    UnresolvedParent {
        /// Child entry.
        entry: EntryId,
        /// Child object reference.
        child: Frn,
        /// Missing or stale parent reference.
        parent: Frn,
    },
    /// The exact referenced object exists but is not a directory.
    #[error("entry {entry} ({child:?}) references non-directory parent {parent:?}")]
    ParentNotDirectory {
        /// Child entry.
        entry: EntryId,
        /// Child object reference.
        child: Frn,
        /// Exact non-directory reference.
        parent: Frn,
    },
    /// More than one directory row matched one exact parent identity.
    #[error("entry {entry} ({child:?}) has ambiguous exact parent {parent:?}")]
    AmbiguousParent {
        /// Child entry.
        entry: EntryId,
        /// Child object reference.
        child: Frn,
        /// Ambiguous parent reference.
        parent: Frn,
    },
    /// The resolved parent graph contains a cycle.
    #[error("parent graph contains a cycle reachable from entry {entry} ({object:?})")]
    ParentCycle {
        /// Entry whose walk discovered the cycle.
        entry: EntryId,
        /// Object reference at that entry.
        object: Frn,
    },
    /// Two rows described the same exact hard-link identity.
    #[error("duplicate exact hard-link identity exists for object {object:?}")]
    DuplicateLink {
        /// Object whose duplicate link was found.
        object: Frn,
    },
}

impl IndexBuildError {
    /// A stable, non-sensitive discriminant for logs.
    ///
    /// The finalize error is stringified into `MftError::Ntfs` at the scan boundary, and the formatter redacts error bodies, so a rejected volume index used to be indistinguishable in a log from any other NTFS failure.
    /// The variant alone says which invariant refused, and carries nothing about the machine.
    #[must_use]
    pub const fn reason(&self) -> &'static str {
        match self {
            Self::InvalidRootReference { .. } => "invalid-root-reference",
            Self::InvalidObjectReference { .. } => "invalid-object-reference",
            Self::AmbiguousObjectIdentity => "ambiguous-object-identity",
            Self::SelfParent { .. } => "self-parent",
            Self::UnresolvedParent { .. } => "unresolved-parent",
            Self::ParentNotDirectory { .. } => "parent-not-directory",
            Self::AmbiguousParent { .. } => "ambiguous-parent",
            Self::ParentCycle { .. } => "parent-cycle",
            Self::DuplicateLink { .. } => "duplicate-link",
        }
    }
}

/// Two-pass builder for the initial scan: collect everything, then resolve parents and sort the permutations (scan order ≠ parent-before-child).
pub struct VolumeIndexBuilder {
    idx: VolumeIndex,
    parent_frns: Vec<Frn>,
    mode: FinalizeMode,
}

/// Stage timings of [`VolumeIndexBuilder::finish_timed`], in milliseconds.
#[derive(Debug, Default, Clone, Copy)]
pub struct FinishTimings {
    /// Parent resolution + EXCLUDED propagation.
    pub build_ms: u64,
    /// The name-permutation sort.
    pub sort_ms: u64,
    /// Rows dropped because the scan never saw their parent directory.
    /// Zero on a quiet volume; non-zero means the volume changed under the scan.
    /// A *systematic* count is a defect, so this is surfaced, not swallowed.
    pub unresolved_parents: u64,
}

impl VolumeIndexBuilder {
    /// Drop duplicate `(full FRN, parent EntryId, original name)` rows in an explicitly synthetic fixture.
    ///
    /// Production never calls this recovery helper: duplicate on-disk link identities fail [`FinalizeMode::StrictProduction`] instead.
    fn tombstone_synthetic_duplicate_links(&mut self) -> bool {
        let mut duplicates = Vec::new();
        let ids = self.idx.frn_index.sorted_ids();
        let mut start = 0usize;
        while start < ids.len() {
            let record = self.idx.frn(ids[start]).record();
            let mut end = start + 1;
            while end < ids.len() && self.idx.frn(ids[end]).record() == record {
                end += 1;
            }
            if end - start > 1 {
                let mut seen = rustc_hash::FxHashSet::default();
                for &id in &ids[start..end] {
                    let identity = (self.idx.frn(id), self.idx.parent(id), self.idx.name(id));
                    if !seen.insert(identity) {
                        duplicates.push(id);
                    }
                }
            }
            start = end;
        }
        let found = !duplicates.is_empty();
        for id in duplicates {
            self.idx.tombstone_id(id);
        }
        found
    }

    /// Settle the rows whose parent the scan never saw, and report how many: files are dropped, folders hang from the root.
    ///
    /// Marked by parent resolution as [`NO_PARENT`] — a value only the root may legitimately carry.
    /// Publishing them is impossible (no parent, no path) and rejecting the volume for them is worse: the journal cursor predates the scan, so the replay that follows re-adds whichever of them still exist, with the parent it has by then.
    /// A folder is kept because only its own move is in the journal: what is inside did not change, and dropping it would lose that until the next full scan.
    fn tombstone_unresolved_parents(&mut self) -> u64 {
        let mut dropped = 0u64;
        for id in 1..self.idx.len() as EntryId {
            if self.idx.is_dir(id) && self.idx.parent(id) == NO_PARENT {
                self.idx.parent[id as usize] = VolumeIndex::ROOT;
                dropped += 1;
            }
        }
        for _ in 0..self.idx.len() {
            let doomed: Vec<EntryId> = (1..self.idx.len() as EntryId)
                .filter(|&id| self.idx.is_live(id))
                .filter(|&id| {
                    let parent = self.idx.parent(id);
                    parent == NO_PARENT || !self.idx.is_live(parent)
                })
                .collect();
            if doomed.is_empty() {
                return dropped;
            }
            dropped += doomed.len() as u64;
            for id in doomed {
                self.idx.tombstone_id(id);
            }
        }
        dropped
    }

    fn validate_strict_parent_graph(&self) -> Result<(), IndexBuildError> {
        const VISITING: u8 = 1;
        const DONE: u8 = 2;

        let count = self.idx.len();
        let mut state = vec![0u8; count];
        state[VolumeIndex::ROOT as usize] = DONE;
        let mut stack = Vec::new();
        for start in 1..count as EntryId {
            if state[start as usize] == DONE {
                continue;
            }
            if !self.idx.is_live(start) {
                state[start as usize] = DONE;
                continue;
            }
            stack.clear();
            let mut current = start;
            while current != VolumeIndex::ROOT && state[current as usize] != DONE {
                if state[current as usize] == VISITING {
                    return Err(IndexBuildError::ParentCycle {
                        entry: start,
                        object: self.idx.frn(start),
                    });
                }
                state[current as usize] = VISITING;
                stack.push(current);
                current = self.idx.parent(current);
            }
            while let Some(entry) = stack.pop() {
                state[entry as usize] = DONE;
            }
        }
        Ok(())
    }

    /// Construct an explicitly synthetic fixture builder.
    ///
    /// This constructor deliberately stores a sequence-zero root and permits fixture-only recovery during [`Self::finish`].
    /// Production code must use [`Self::new_strict`] with the exact reference decoded from NTFS record 5.
    #[must_use]
    pub fn new_synthetic(volume_label: &str, root_record: u64) -> Self {
        Self::with_root(
            volume_label,
            Frn(root_record),
            FinalizeMode::SyntheticFixture,
        )
    }

    /// Construct a production builder bound to the exact NTFS root identity.
    ///
    /// # Errors
    ///
    /// Returns [`IndexBuildError::InvalidRootReference`] unless `root` is record 5 with a non-zero NTFS sequence number.
    pub fn new_strict(volume_label: &str, root: Frn) -> Result<Self, IndexBuildError> {
        if root.record() != NTFS_ROOT_RECORD || root.0 >> (u64::BITS - u16::BITS) == 0 {
            return Err(IndexBuildError::InvalidRootReference { root });
        }
        Ok(Self::with_root(
            volume_label,
            root,
            FinalizeMode::StrictProduction,
        ))
    }

    #[cfg(any(test, kani))]
    pub(crate) fn root_index(
        volume_label: &str,
        root: Frn,
    ) -> Result<VolumeIndex, IndexBuildError> {
        Self::new_strict(volume_label, root).map(|builder| builder.idx)
    }

    fn with_root(volume_label: &str, root: Frn, mode: FinalizeMode) -> Self {
        let mut idx = VolumeIndex {
            dict_pool: Vec::new(),
            dict_off: Vec::new(),
            name_id: Vec::new(),
            orig_pool: Vec::new(),
            orig_off: Vec::new(),
            parent: Vec::new(),
            size_lo: Vec::new(),
            size_ovf: super::OverflowSizes::default(),
            mtime: Vec::new(),
            frn: Vec::new(),
            flag: Vec::new(),
            frn_index: FrnIndex::default(),
            perm_name: Vec::new(),
            content_generation: 0,
            structural_generation: 0,
            stat_generation: 0,
            dir_topology_generation: 0,
            exclusion_tree_dirty: false,
            audit: super::mutate::BatchAudit::default(),
            tombstones: 0,
            dead_name_bytes: 0,
            dict_appends_since_dedup: 0,
            derived_cache: Mutex::new(None),
        };
        let units: Vec<u16> = volume_label.encode_utf16().collect();
        let root = idx.push_raw(
            &RawEntry {
                parent_frn: Frn(u64::MAX),
                frn: root,
                name_utf16: &units,
                is_dir: true,
                is_reparse: false,
                is_hidden: false,
                is_system: false,
                size: 0,
                mtime: 0,
            },
            VolumeIndex::ROOT,
        );
        debug_assert_eq!(root, VolumeIndex::ROOT);
        idx.parent[root as usize] = NO_PARENT;
        Self {
            idx,
            parent_frns: vec![Frn(u64::MAX)],
            mode,
        }
    }

    /// Append a scanned entry with a provisional ROOT parent; the real parent is resolved later in [`Self::finish`] once the FRN index exists.
    pub fn push(&mut self, e: RawEntry) {
        let id = self.idx.push_raw(&e, VolumeIndex::ROOT);
        self.parent_frns.push(e.parent_frn);
        debug_assert_eq!(self.parent_frns.len(), id as usize + 1);
    }

    /// Append an entry whose name was WTF-8 encoded off-thread (parallel scan workers).
    /// Identical semantics to [`Self::push`].
    pub fn push_encoded(&mut self, e: EncodedEntry) {
        let id = self.idx.push_encoded(&e, VolumeIndex::ROOT);
        self.parent_frns.push(e.parent_frn);
        debug_assert_eq!(self.parent_frns.len(), id as usize + 1);
    }

    /// The number of entries pushed so far (including the root).
    pub const fn len(&self) -> usize {
        self.idx.len()
    }

    /// True when no entries have been pushed (never true after either constructor, both of which seed the root).
    pub const fn is_empty(&self) -> bool {
        self.idx.is_empty()
    }

    /// Run fixture finalization and return the queryable [`VolumeIndex`].
    ///
    /// # Panics
    ///
    /// Panics if called for a strict production builder or if the permanently clear cancellation flag is unexpectedly observed.
    pub fn finish(self) -> VolumeIndex {
        assert_eq!(
            self.mode,
            FinalizeMode::SyntheticFixture,
            "strict builders must use finish_strict"
        );
        self.finish_timed().0
    }

    /// Run the two-pass finalization (resolve parents, propagate EXCLUDED,
    /// build the name sort) and return the [`VolumeIndex`] with stage timings.
    ///
    /// # Panics
    ///
    /// Panics only if the internal permanently-clear cancellation flag is observed as cancelled, which would indicate an implementation bug.
    pub fn finish_timed(self) -> (VolumeIndex, FinishTimings) {
        assert_eq!(
            self.mode,
            FinalizeMode::SyntheticFixture,
            "strict builders must use finish_strict"
        );
        let stop = AtomicBool::new(false);
        self.finish_timed_cancellable(&stop)
            .expect("synthetic fixture finalization cannot fail strict validation")
            .expect("a permanently clear cancellation flag cannot cancel")
    }

    /// Strictly finalize a production index and discard stage timings.
    ///
    /// # Errors
    ///
    /// Returns an [`IndexBuildError`] instead of publishing incomplete or ambiguous metadata.
    ///
    /// # Panics
    ///
    /// Panics if this builder was created for synthetic fixtures — those must finalize through `finish`/`finish_timed` — or if the internal permanently-clear cancellation flag is observed as cancelled, which would indicate an implementation bug.
    /// Neither depends on scanned bytes.
    pub fn finish_strict(self) -> Result<VolumeIndex, IndexBuildError> {
        assert_eq!(
            self.mode,
            FinalizeMode::StrictProduction,
            "synthetic builders must use finish"
        );
        let stop = AtomicBool::new(false);
        self.finish_timed_cancellable(&stop).map(|finished| {
            finished
                .expect("a permanently clear cancellation flag cannot cancel")
                .0
        })
    }

    /// Cancellation-aware finalization used by the volume worker.
    /// Expensive parallel primitives are individually bounded; checks between stages ensure a stopped worker never publishes the partially finalized index.
    pub(crate) fn finish_timed_cancellable(
        mut self,
        stop: &AtomicBool,
    ) -> Result<Option<(VolumeIndex, FinishTimings)>, IndexBuildError> {
        use rayon::prelude::*;

        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let mut timings = FinishTimings::default();
        let t = std::time::Instant::now();

        self.idx.frn_index = FrnIndex::build(&self.idx.frn, &self.idx.flag);
        tracing::debug!(area = "index", "finish: frn-index built");
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        if self.mode == FinalizeMode::StrictProduction {
            for entry in 0..self.idx.len() as EntryId {
                let object = self.idx.frn(entry);
                if object.0 >> (u64::BITS - u16::BITS) == 0 {
                    return Err(IndexBuildError::InvalidObjectReference { entry, object });
                }
            }
            if !self
                .idx
                .frn_index
                .has_valid_live_object_groups(&self.idx.frn, &self.idx.flag)
            {
                return Err(IndexBuildError::AmbiguousObjectIdentity);
            }
        }
        tracing::debug!(area = "index", "finish: strict validation done");

        {
            let VolumeIndex {
                frn_index,
                parent,
                frn,
                flag,
                ..
            } = &mut self.idx;
            let parent_frns = &self.parent_frns;
            let root_record = Frn(frn[VolumeIndex::ROOT as usize]).record();
            match self.mode {
                FinalizeMode::StrictProduction => parent
                    .par_iter_mut()
                    .enumerate()
                    .skip(1)
                    .try_for_each(|(i, resolved)| {
                        if stop.load(Ordering::Relaxed) {
                            return Ok(());
                        }
                        let wanted = parent_frns[i];
                        let child = Frn(frn[i]);
                        if child == wanted {
                            return Err(IndexBuildError::SelfParent {
                                entry: i as EntryId,
                                child,
                                parent: wanted,
                            });
                        }
                        let mut directory = None;
                        let mut exact_non_directory = false;
                        for id in frn_index.lookup_all(wanted.record(), frn, flag) {
                            if Frn(frn[id as usize]) != wanted {
                                continue;
                            }
                            if flag[id as usize] & flags::IS_DIR == 0 {
                                exact_non_directory = true;
                            } else if directory.replace(id).is_some() {
                                return Err(IndexBuildError::AmbiguousParent {
                                    entry: i as EntryId,
                                    child,
                                    parent: wanted,
                                });
                            }
                        }
                        match directory {
                            Some(id) => *resolved = id,
                            None if exact_non_directory => {
                                return Err(IndexBuildError::ParentNotDirectory {
                                    entry: i as EntryId,
                                    child,
                                    parent: wanted,
                                });
                            }
                            None => *resolved = NO_PARENT,
                        }
                        Ok(())
                    })?,
                FinalizeMode::SyntheticFixture => parent
                    .par_iter_mut()
                    .enumerate()
                    .skip(1)
                    .for_each(|(i, resolved)| {
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        let wanted = parent_frns[i];
                        *resolved = frn_index
                            .lookup_all(wanted.record(), frn, flag)
                            .find(|&id| {
                                Frn(frn[id as usize]) == wanted
                                    && flag[id as usize] & flags::IS_DIR != 0
                            })
                            .or_else(|| {
                                (wanted.0 >> (u64::BITS - u16::BITS) == 0).then(|| {
                                    frn_index
                                        .lookup_all(wanted.record(), frn, flag)
                                        .find(|&id| flag[id as usize] & flags::IS_DIR != 0)
                                })?
                            })
                            .or_else(|| {
                                (wanted.record() == root_record
                                    && flag[VolumeIndex::ROOT as usize] & flags::IS_DIR != 0)
                                    .then_some(VolumeIndex::ROOT)
                            })
                            .unwrap_or(VolumeIndex::ROOT);
                    }),
            }
        }
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let needs_compaction = if self.mode == FinalizeMode::SyntheticFixture {
            tracing::debug!(area = "index", "finish: parents resolved");
            self.tombstone_synthetic_duplicate_links()
        } else {
            timings.unresolved_parents = self.tombstone_unresolved_parents();
            tracing::debug!(area = "index", "finish: parents resolved");
            if let Some(object) = self.idx.duplicate_live_link_object() {
                return Err(IndexBuildError::DuplicateLink { object });
            }
            self.validate_strict_parent_graph()?;
            self.idx.tombstones > 0
        };
        tracing::debug!(area = "index", "finish: parent graph validated");

        self.idx.recompute_all_excluded();
        tracing::debug!(area = "index", "finish: excluded propagated");
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }

        timings.build_ms = t.elapsed().as_millis() as u64;
        let t = std::time::Instant::now();

        self.idx.dedup_dict();
        self.idx.dedup_orig();
        tracing::debug!(area = "index", "finish: dictionaries deduped");
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }

        let n = self.idx.len();
        let d = self.idx.dict_off.len();
        let dict_pool = &self.idx.dict_pool;
        let dict_off = &self.idx.dict_off;
        let name_bytes = |nid: usize| {
            let off = dict_off[nid] as usize;
            let end = dict_off
                .get(nid + 1)
                .map_or(dict_pool.len(), |&e| e as usize);
            &dict_pool[off..end]
        };
        let mut order: Vec<u32> = (0..d as u32).collect();
        order.par_sort_unstable_by(|&a, &b| name_bytes(a as usize).cmp(name_bytes(b as usize)));
        tracing::debug!(area = "index", "finish: dictionary ranked");
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let mut rank = vec![0u32; d];
        for (r, &nid) in order.iter().enumerate() {
            if r.trailing_zeros() >= CANCELLATION_POLL_SHIFT && stop.load(Ordering::Relaxed) {
                return Ok(None);
            }
            rank[nid as usize] = r as u32;
        }
        let name_id = &self.idx.name_id;
        let mut keyed: Vec<u64> = (0..n as u32)
            .map(|id| (u64::from(rank[name_id[id as usize] as usize]) << u32::BITS) | u64::from(id))
            .collect();
        keyed.par_sort_unstable();
        tracing::debug!(area = "index", "finish: entries sorted");
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        self.idx.perm_name = keyed.iter().map(|&k| k as u32).collect();
        timings.sort_ms = t.elapsed().as_millis() as u64;
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let idx = if needs_compaction {
            self.idx.compacted()
        } else {
            self.idx
        };
        Ok(Some((idx, timings)))
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::index::testutil::{build_sample, raw, raw_attr, u16s};
    use crate::index::{EntryId, SortKey};

    const fn full(record: u64) -> Frn {
        Frn((1u64 << 48) | record)
    }

    /// The same MFT record as [`full`] under a different NTFS sequence number:
    /// a reference to a since-recycled generation of that record.
    const fn stale_generation(record: u64) -> Frn {
        Frn((2u64 << 48) | record)
    }

    const fn strict_entry(record: u64, parent: Frn, name: &[u16], is_dir: bool) -> RawEntry<'_> {
        RawEntry {
            parent_frn: parent,
            frn: full(record),
            name_utf16: name,
            is_dir,
            is_reparse: false,
            is_hidden: false,
            is_system: false,
            size: 0,
            mtime: 0,
        }
    }

    /// 1A build-rank (ADR-0033) must produce a permutation byte-identical to a full `cmp_by(SortKey::Name)` sort: the packed `(rank, id)` key has to reproduce the (folded-name, id) order exactly.
    /// Repeated folded names (so `D < n`), case variants that fold together, and a multibyte name exercise the dictionary-rank path and the id tie-break inside an equal-name run.
    #[test]
    fn name_permutation_matches_cmp_by_oracle() {
        let mut b = VolumeIndexBuilder::new_synthetic("C:", 5);
        let names = [
            "report.log",
            "report.log",
            "report.log",
            ".gitignore",
            ".gitignore",
            "README",
            "readme",
            "ReadMe",
            "日本語.txt",
            "日本語.txt",
            "alpha",
            "zulu",
            "mike",
            "a.bin",
        ];
        for (i, name) in names.iter().enumerate() {
            let units = u16s(name);
            b.push(raw(100 + i as u64, 5, &units, false, i as u64, i as i64));
        }
        let idx = b.finish();

        let mut oracle: Vec<EntryId> = (0..idx.len() as u32).collect();
        oracle.sort_by(|&a, &b| idx.cmp_by(SortKey::Name, a, b));
        assert_eq!(
            idx.name_permutation(),
            oracle.as_slice(),
            "build-rank permutation diverged from the cmp_by(Name) oracle"
        );
    }

    #[test]
    fn cancelled_finalization_never_returns_a_partial_index() {
        let b = VolumeIndexBuilder::new_synthetic("C:", 5);
        let stop = AtomicBool::new(true);
        assert!(
            b.finish_timed_cancellable(&stop)
                .expect("synthetic finalization")
                .is_none()
        );
    }

    #[test]
    fn strict_builder_requires_the_exact_root_generation() {
        assert!(matches!(
            VolumeIndexBuilder::new_strict("C:", Frn(5)),
            Err(IndexBuildError::InvalidRootReference { root: Frn(5) })
        ));
        assert!(matches!(
            VolumeIndexBuilder::new_strict("C:", full(6)),
            Err(IndexBuildError::InvalidRootReference { root }) if root == full(6)
        ));
    }

    #[test]
    fn strict_builder_resolves_out_of_order_exact_parents() {
        let mut builder = VolumeIndexBuilder::new_strict("C:", full(5)).expect("exact NTFS root");
        let child = u16s("child.txt");
        let directory = u16s("dir");
        builder.push(strict_entry(20, full(10), &child, false));
        builder.push(strict_entry(10, full(5), &directory, true));

        let index = builder.finish_strict().expect("complete rooted forest");
        let child = index.entry_by_frn(full(20)).expect("child");
        let directory = index.entry_by_frn(full(10)).expect("directory");
        assert_eq!(index.frn(VolumeIndex::ROOT), full(5));
        assert_eq!(index.parent(child), directory);
        assert_eq!(index.parent(directory), VolumeIndex::ROOT);
    }

    /// A parent the scan never saw is a race with the live volume, not corruption: the $MFT is read slot by slot while files come and go, and the journal cursor taken before the scan replays whatever moved.
    /// Those rows are dropped and counted.
    /// A parent that exists but is *not a directory* is a different claim — nothing about a live volume produces it — so that still refuses the whole index.
    #[test]
    fn strict_builder_drops_rows_whose_parent_the_scan_never_saw() {
        let name = u16s("child");

        let mut missing = VolumeIndexBuilder::new_strict("C:", full(5)).expect("exact NTFS root");
        missing.push(strict_entry(20, full(999), &name, false));
        let (index, finish) = missing
            .finish_timed_cancellable(&AtomicBool::new(false))
            .expect("a missing parent must not reject the volume")
            .expect("not cancelled");
        assert_eq!(finish.unresolved_parents, 1);
        assert_eq!(index.live_len(), 1, "only the root survives");

        let mut stale = VolumeIndexBuilder::new_strict("C:", full(5)).expect("exact NTFS root");
        let directory = u16s("dir");
        stale.push(strict_entry(10, full(5), &directory, true));
        stale.push(strict_entry(20, stale_generation(10), &name, false));
        let (index, finish) = stale
            .finish_timed_cancellable(&AtomicBool::new(false))
            .expect("a stale parent generation must not reject the volume")
            .expect("not cancelled");
        assert_eq!(finish.unresolved_parents, 1);
        assert_eq!(index.live_len(), 2, "root and the surviving directory");

        let mut file_parent =
            VolumeIndexBuilder::new_strict("C:", full(5)).expect("exact NTFS root");
        let file = u16s("file");
        file_parent.push(strict_entry(10, full(5), &file, false));
        file_parent.push(strict_entry(20, full(10), &name, false));
        assert!(matches!(
            file_parent.finish_strict(),
            Err(IndexBuildError::ParentNotDirectory { .. })
        ));
    }

    /// A folder moved into one created during the scan: the journal brings its move, but never what was already inside.
    #[test]
    fn an_orphan_directory_keeps_its_whole_subtree() {
        let mut b = VolumeIndexBuilder::new_strict("C:", full(5)).expect("exact NTFS root");
        b.push(strict_entry(10, full(999), &u16s("gone"), true));
        b.push(strict_entry(20, full(10), &u16s("mid"), true));
        b.push(strict_entry(30, full(20), &u16s("leaf"), false));
        b.push(strict_entry(40, full(5), &u16s("kept"), false));

        let (index, finish) = b
            .finish_timed_cancellable(&AtomicBool::new(false))
            .expect("an orphaned subtree must not reject the volume")
            .expect("not cancelled");
        assert_eq!(finish.unresolved_parents, 1, "only the directory");
        assert_eq!(index.live_len(), 5);
        let folder = index.entry_by_frn(full(10)).unwrap();
        assert_eq!(index.parent(folder), VolumeIndex::ROOT);
        let leaf = index.entry_by_frn(full(30)).unwrap();
        assert_eq!(index.parent(index.parent(leaf)), folder);
    }

    #[test]
    fn strict_builder_ignores_pruned_links_when_checking_uniqueness() {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        enum ParentRecord {
            Unseen,
            Current,
            StaleGeneration,
        }

        let states = [
            ParentRecord::Unseen,
            ParentRecord::Current,
            ParentRecord::StaleGeneration,
        ];
        let left_name = u16s("left");
        let right_name = u16s("right");
        let shared_name = u16s("object.o");
        let retained_name = u16s("retained.o");

        for left in states {
            for right in states {
                let mut builder =
                    VolumeIndexBuilder::new_strict("C:", full(5)).expect("exact NTFS root");
                for (record, state, name) in [
                    (10, left, left_name.as_slice()),
                    (11, right, right_name.as_slice()),
                ] {
                    if state != ParentRecord::Unseen {
                        builder.push(strict_entry(record, full(5), name, true));
                    }
                    let parent = if state == ParentRecord::StaleGeneration {
                        stale_generation(record)
                    } else {
                        full(record)
                    };
                    builder.push(strict_entry(20, parent, &shared_name, false));
                }
                builder.push(strict_entry(20, full(5), &retained_name, false));

                let (index, finish) = builder
                    .finish_timed_cancellable(&AtomicBool::new(false))
                    .expect("pruned hard links must not reject the volume")
                    .expect("not cancelled");
                let current = [left, right]
                    .into_iter()
                    .filter(|state| *state == ParentRecord::Current)
                    .count();
                let directories = [left, right]
                    .into_iter()
                    .filter(|state| *state != ParentRecord::Unseen)
                    .count();
                assert_eq!(finish.unresolved_parents, (2 - current) as u64);
                assert_eq!(index.live_len(), 2 + directories + current);
                assert_eq!(index.entries_by_frn(full(20)).count(), 1 + current);
                assert!(index.has_unique_live_link_identities());
            }
        }
    }

    #[test]
    fn strict_builder_rejects_self_cycles_and_duplicate_links() {
        let a = u16s("a");
        let b = u16s("b");

        let mut self_parent =
            VolumeIndexBuilder::new_strict("C:", full(5)).expect("exact NTFS root");
        self_parent.push(strict_entry(10, full(10), &a, true));
        assert!(matches!(
            self_parent.finish_strict(),
            Err(IndexBuildError::SelfParent { .. })
        ));

        let mut cycle = VolumeIndexBuilder::new_strict("C:", full(5)).expect("exact NTFS root");
        cycle.push(strict_entry(10, full(20), &a, true));
        cycle.push(strict_entry(20, full(10), &b, true));
        assert!(matches!(
            cycle.finish_strict(),
            Err(IndexBuildError::ParentCycle { .. })
        ));

        let mut duplicate = VolumeIndexBuilder::new_strict("C:", full(5)).expect("exact NTFS root");
        duplicate.push(strict_entry(10, full(5), &a, false));
        duplicate.push(strict_entry(10, full(5), &a, false));
        assert!(matches!(
            duplicate.finish_strict(),
            Err(IndexBuildError::DuplicateLink { .. })
        ));
    }

    #[test]
    fn parents_resolve_across_scan_order() {
        let idx = build_sample();
        let note = idx.entry_by_record(100).unwrap();
        let docs = idx.entry_by_record(50).unwrap();
        assert_eq!(idx.parent(note), docs);
        assert_eq!(idx.parent(docs), VolumeIndex::ROOT);
    }

    #[test]
    fn orphan_attaches_to_root() {
        let mut b = VolumeIndexBuilder::new_synthetic("C:", 5);
        let name = u16s("lost.txt");
        b.push(raw(7, 999_999, &name, false, 1, 1));
        let idx = b.finish();
        let id = idx.entry_by_record(7).unwrap();
        assert_eq!(idx.parent(id), VolumeIndex::ROOT);
    }

    #[test]
    fn file_record_can_never_be_selected_as_a_parent() {
        let mut b = VolumeIndexBuilder::new_synthetic("C:", 5);
        let file = u16s("not-a-directory");
        let exact_child = u16s("exact.txt");
        let bare_child = u16s("bare.txt");
        b.push(raw(10, 5, &file, false, 1, 1));
        b.push(raw(20, 10, &exact_child, false, 1, 1));
        b.push(RawEntry {
            parent_frn: Frn(10),
            frn: Frn((1u64 << 48) | 0x15),
            name_utf16: &bare_child,
            is_dir: false,
            is_reparse: false,
            is_hidden: false,
            is_system: false,
            size: 1,
            mtime: 1,
        });

        let idx = b.finish();
        for record in [20, 21] {
            let child = idx.entry_by_record(record).unwrap();
            assert_eq!(
                idx.parent(child),
                VolumeIndex::ROOT,
                "both exact and sequence-zero parent lookup must reject files"
            );
        }
    }

    #[test]
    fn exact_duplicate_link_identity_is_published_once() {
        let mut b = VolumeIndexBuilder::new_synthetic("C:", 5);
        let name = u16s("once.txt");
        b.push(raw(10, 5, &name, false, 1, 1));
        b.push(RawEntry {
            parent_frn: Frn((1u64 << 48) | 5),
            frn: Frn((1u64 << 48) | 0x0A),
            name_utf16: &name,
            is_dir: false,
            is_reparse: false,
            is_hidden: false,
            is_system: false,
            size: 1,
            mtime: 1,
        });

        let idx = b.finish();

        assert_eq!(idx.len(), 2, "root plus one unique link row");
        assert_eq!(idx.live_len(), 2);
        assert_eq!(idx.entries_by_frn(Frn((1u64 << 48) | 0x0A)).count(), 1);
    }

    #[test]
    fn excluded_propagates_down_branches() {
        let bin = u16s("$Recycle.Bin");
        let sub = u16s("sub");
        let ghost = u16s("ghost.txt");
        let git = u16s(".git");
        let normal = u16s("normal.txt");
        let mut b = VolumeIndexBuilder::new_synthetic("C:", 5);
        b.push(raw_attr(30, 20, &ghost, false, false, false));
        b.push(raw_attr(20, 10, &sub, true, false, false));
        b.push(raw_attr(10, 5, &bin, true, false, true));
        b.push(raw_attr(40, 5, &git, false, true, false));
        b.push(raw_attr(50, 5, &normal, false, false, false));
        let idx = b.finish();

        for (rec, want) in [(10, true), (20, true), (30, true), (40, true), (50, false)] {
            let id = idx.entry_by_record(rec).unwrap();
            assert_eq!(idx.is_excluded(id), want, "record {rec}");
        }
    }
}
