const UTF16_POOL_RESERVE_BYTES: usize = 4;

use crate::wtf8;

use super::core::SortColumns;
use super::{
    EncodedEntry, EntryId, Frn, NO_PARENT, RawEntry, RecordNo, SortKey, VolumeIndex, flags,
    merge_sorted_tail,
};

/// Changes made while converging one NTFS object's searchable file-link set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinkReconcileStats {
    pub added: u32,
    pub removed: u32,
    pub retained: u32,
    /// At least one retained row's object-owned metadata differed.
    pub metadata_changed: bool,
}

/// A live NTFS mutation could not preserve an exact rooted topology.
///
/// Callers must reject the complete USN batch, avoid checkpointing it, and request a clean volume rescan.
/// None of these conditions is recoverable by guessing the root directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum IndexMutationError {
    /// A production event carried a sequence-zero object or parent reference.
    #[error("USN mutation carries sequence-zero reference {reference:?}")]
    InvalidReference {
        /// Invalid full reference.
        reference: Frn,
    },
    /// No live row matched the exact parent generation.
    #[error("object {object:?} references missing/stale parent {parent:?}")]
    UnresolvedParent {
        /// Object being inserted or moved.
        object: Frn,
        /// Missing or stale parent generation.
        parent: Frn,
    },
    /// The exact referenced object exists but is not a directory.
    #[error("object {object:?} references non-directory parent {parent:?}")]
    ParentNotDirectory {
        /// Object being inserted or moved.
        object: Frn,
        /// Exact non-directory parent reference.
        parent: Frn,
    },
    /// More than one live directory row matched one exact parent generation.
    #[error("object {object:?} has ambiguous exact parent {parent:?}")]
    AmbiguousParent {
        /// Object being inserted or moved.
        object: Frn,
        /// Ambiguous parent reference.
        parent: Frn,
    },
    /// An object named itself as parent.
    #[error("object {object:?} names itself as parent")]
    SelfParent {
        /// Self-parented object.
        object: Frn,
    },
    /// Applying a directory move would create a parent cycle.
    #[error("moving object {object:?} below {parent:?} would create a parent cycle")]
    ParentCycle {
        /// Directory being moved.
        object: Frn,
        /// Proposed parent directory.
        parent: Frn,
    },
    /// Existing live topology is already corrupt or incomplete.
    #[error("live index topology is invalid: {reason}")]
    InvalidTopology {
        /// Stable diagnostic reason.
        reason: &'static str,
    },
    /// An authoritative link snapshot was empty.
    #[error("authoritative link snapshot for {object:?} is empty")]
    EmptyLinkSnapshot {
        /// File object whose snapshot was empty.
        object: Frn,
    },
    /// An authoritative link snapshot repeated one exact path identity.
    #[error("authoritative link snapshot for {object:?} contains a duplicate path")]
    DuplicateLink {
        /// File object whose snapshot was not a set.
        object: Frn,
    },
    /// Rows in one authoritative link snapshot disagreed on object metadata.
    #[error("authoritative link snapshot for {object:?} has inconsistent object metadata")]
    InconsistentLinkMetadata {
        /// File object whose rows disagreed.
        object: Frn,
    },
    /// A live mutation supplied an empty filename.
    #[error("USN mutation for {object:?} supplied an empty filename")]
    EmptyName {
        /// Object carrying the empty name.
        object: Frn,
    },
    /// A directory-only operation targeted a file, or vice versa.
    #[error("USN mutation for {object:?} has an incompatible object kind")]
    ObjectKind {
        /// Object carrying the incompatible kind.
        object: Frn,
    },
}

/// In-place changes of the current batch that can break the topology of rows it did not append.
#[derive(Default)]
pub(super) struct BatchAudit {
    moved_dirs: Vec<EntryId>,
    /// Lowest and highest id among the directories that died.
    dead_dirs: Option<(EntryId, EntryId)>,
}

struct EntryColumns {
    frn: Frn,
    size: u64,
    mtime: i64,
    is_dir: bool,
    is_reparse: bool,
    is_hidden: bool,
    is_system: bool,
}

const fn with_flag(value: u8, mask: u8, enabled: bool) -> u8 {
    if enabled { value | mask } else { value & !mask }
}

const fn excluded_by_attributes(value: u8) -> bool {
    value & flags::HIDDEN != 0 || value & flags::SYSTEM != 0
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ObjectMetadata {
    size: u64,
    mtime: i64,
    is_reparse: bool,
    is_hidden: bool,
    is_system: bool,
}

impl From<&RawEntry<'_>> for ObjectMetadata {
    fn from(entry: &RawEntry<'_>) -> Self {
        Self {
            size: entry.size,
            mtime: entry.mtime,
            is_reparse: entry.is_reparse,
            is_hidden: entry.is_hidden,
            is_system: entry.is_system,
        }
    }
}

struct FileLink<'entry, 'name>(&'entry RawEntry<'name>);

impl<'entry, 'name> FileLink<'entry, 'name> {
    fn checked(object: Frn, entry: &'entry RawEntry<'name>) -> Result<Self, IndexMutationError> {
        if entry.frn != object || entry.is_dir {
            Err(IndexMutationError::ObjectKind { object })
        } else {
            Ok(Self(entry))
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WalkState {
    Unseen,
    Visiting,
    Done,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WalkStep {
    Visit,
    Cycle,
    Stop,
}

impl WalkState {
    const fn enter(&mut self) -> WalkStep {
        match self {
            Self::Unseen => {
                *self = Self::Visiting;
                WalkStep::Visit
            }
            Self::Visiting => WalkStep::Cycle,
            Self::Done => WalkStep::Stop,
        }
    }
}

impl VolumeIndex {
    /// Pool bytes `id` *owns* that a rebuild reclaims: its original-spelling copy.
    /// The folded bytes are shared in the dictionary (ADR-0032), so a dead entry rarely frees them; their bloat is tracked by `dict_appends_since_dedup` and collapsed at the next dedup instead.
    fn owned_name_bytes(&self, id: EntryId) -> u64 {
        if self.is_fold_identical(id) {
            0
        } else {
            self.name_len_of(id) as u64
        }
    }

    pub(super) fn tombstone_id(&mut self, id: EntryId) {
        debug_assert!(self.is_live(id), "a link row is tombstoned once");
        self.flag[id as usize] = with_flag(self.flag[id as usize], flags::TOMBSTONE, true);
        self.tombstones += 1;
        if self.is_dir(id) {
            let (low, high) = self.audit.dead_dirs.unwrap_or((id, id));
            self.audit.dead_dirs = Some((low.min(id), high.max(id)));
        }
        self.dead_name_bytes += self.owned_name_bytes(id);
    }

    fn tombstone_record(&mut self, record: RecordNo) -> Option<EntryId> {
        let ids: Vec<_> = self.entries_by_record(record).collect();
        let first = ids.first().copied();
        for id in ids {
            self.tombstone_id(id);
        }
        first
    }

    fn tombstone_frn(&mut self, frn: Frn) -> Option<EntryId> {
        let ids: Vec<_> = self.entries_by_frn(frn).collect();
        let first = ids.first().copied();
        for id in ids {
            self.tombstone_id(id);
        }
        first
    }

    fn validate_mutation_reference(
        &self,
        reference: Frn,
        synthetic_root_ok: bool,
    ) -> Result<(), IndexMutationError> {
        if reference.0 >> (u64::BITS - u16::BITS) != 0
            || (synthetic_root_ok
                && self.is_synthetic_fixture()
                && reference.record() == self.frn(Self::ROOT).record())
        {
            Ok(())
        } else {
            Err(IndexMutationError::InvalidReference { reference })
        }
    }

    fn ensure_parent_does_not_cycle(
        &self,
        object: Frn,
        parent: EntryId,
    ) -> Result<(), IndexMutationError> {
        let parent_frn = self.frn(parent);
        if object.record() == parent_frn.record() {
            return Err(IndexMutationError::SelfParent { object });
        }
        let mut object_dirs = self.entries_by_frn(object).filter(|&id| self.is_dir(id));
        let object_dir = object_dirs.next();
        if object_dirs.next().is_some() {
            return Err(IndexMutationError::InvalidTopology {
                reason: "one directory object has multiple live rows",
            });
        }
        let Some(object_dir) = object_dir else {
            return Ok(());
        };

        let mut current = parent;
        for _ in 0..=self.len() {
            if current == object_dir {
                return Err(IndexMutationError::ParentCycle {
                    object,
                    parent: parent_frn,
                });
            }
            if current == Self::ROOT {
                return Ok(());
            }
            if current == NO_PARENT || current as usize >= self.len() || !self.is_live(current) {
                return Err(IndexMutationError::InvalidTopology {
                    reason: "a live parent chain escapes the live index",
                });
            }
            if !self.is_dir(current) {
                return Err(IndexMutationError::InvalidTopology {
                    reason: "a parent chain traverses a non-directory row",
                });
            }
            current = self.parent(current);
        }
        Err(IndexMutationError::InvalidTopology {
            reason: "the existing live parent graph contains a cycle",
        })
    }

    fn resolve_parent_for_mutation(
        &self,
        object: Frn,
        parent_reference: Frn,
    ) -> Result<EntryId, IndexMutationError> {
        self.validate_mutation_reference(object, false)?;
        self.validate_mutation_reference(parent_reference, true)?;
        if object.record() == parent_reference.record() {
            return Err(IndexMutationError::SelfParent { object });
        }

        let mut directory = None;
        let mut exact_non_directory = false;
        for id in self.entries_by_frn(parent_reference) {
            if self.is_dir(id) {
                if directory.replace(id).is_some() {
                    return Err(IndexMutationError::AmbiguousParent {
                        object,
                        parent: parent_reference,
                    });
                }
            } else {
                exact_non_directory = true;
            }
        }
        let parent = if let Some(parent) = directory {
            parent
        } else if self.is_synthetic_fixture()
            && self.frn(Self::ROOT).record() == parent_reference.record()
        {
            Self::ROOT
        } else if exact_non_directory {
            return Err(IndexMutationError::ParentNotDirectory {
                object,
                parent: parent_reference,
            });
        } else {
            return Err(IndexMutationError::UnresolvedParent {
                object,
                parent: parent_reference,
            });
        };
        self.ensure_parent_does_not_cycle(object, parent)?;
        Ok(parent)
    }

    fn validate_existing_object_kind(
        &self,
        object: Frn,
        is_dir: bool,
    ) -> Result<usize, IndexMutationError> {
        let ids: Vec<_> = self.entries_by_frn(object).collect();
        if ids.iter().any(|&id| self.is_dir(id) != is_dir) {
            return Err(IndexMutationError::ObjectKind { object });
        }
        if is_dir && ids.len() > 1 {
            return Err(IndexMutationError::InvalidTopology {
                reason: "one directory object has multiple live rows",
            });
        }
        Ok(ids.len())
    }

    #[cfg(test)]
    fn validate_live_topology(&self) -> Result<(), IndexMutationError> {
        if self.is_empty()
            || !self.is_live(Self::ROOT)
            || !self.is_dir(Self::ROOT)
            || self.parent(Self::ROOT) != NO_PARENT
        {
            return Err(IndexMutationError::InvalidTopology {
                reason: "the root is missing, dead, non-directory, or parented",
            });
        }
        if !self
            .frn_index
            .has_valid_live_object_groups(&self.frn, &self.flag)
        {
            return Err(IndexMutationError::InvalidTopology {
                reason: "record generations or object kinds are ambiguous",
            });
        }
        if !self.has_unique_live_link_identities() {
            return Err(IndexMutationError::InvalidTopology {
                reason: "an exact hard-link identity occurs more than once",
            });
        }

        for entry in 1..self.len() as EntryId {
            if !self.is_live(entry) {
                continue;
            }
            self.validate_mutation_reference(self.frn(entry), false)?;
            let parent = self.parent(entry);
            if parent == NO_PARENT
                || parent as usize >= self.len()
                || !self.is_live(parent)
                || !self.is_dir(parent)
            {
                return Err(IndexMutationError::InvalidTopology {
                    reason: "a live entry lacks one live directory parent",
                });
            }
            if self.frn(entry).record() == self.frn(parent).record() {
                return Err(IndexMutationError::SelfParent {
                    object: self.frn(entry),
                });
            }
        }

        let mut state = vec![WalkState::Unseen; self.len()];
        state[Self::ROOT as usize] = WalkState::Done;
        let mut stack = Vec::new();
        for start in 1..self.len() as EntryId {
            if !self.is_live(start) {
                continue;
            }
            stack.clear();
            let mut current = start;
            loop {
                match state[current as usize].enter() {
                    WalkStep::Visit => {
                        stack.push(current);
                        current = self.parent(current);
                    }
                    WalkStep::Cycle => {
                        return Err(IndexMutationError::InvalidTopology {
                            reason: "the live parent graph contains a cycle",
                        });
                    }
                    WalkStep::Stop => break,
                }
            }
            while let Some(entry) = stack.pop() {
                state[entry as usize] = WalkState::Done;
            }
        }
        Ok(())
    }

    /// Prove that a batch kept a valid index valid, reading only what the batch could have broken.
    /// `validate_live_topology` is the whole-index definition; tests hold both to the same verdict.
    fn validate_batch(
        &self,
        first_new: EntryId,
        audit: &BatchAudit,
    ) -> Result<(), IndexMutationError> {
        use rayon::prelude::*;

        if self.is_empty()
            || !self.is_live(Self::ROOT)
            || !self.is_dir(Self::ROOT)
            || self.parent(Self::ROOT) != NO_PARENT
        {
            return Err(IndexMutationError::InvalidTopology {
                reason: "the root is missing, dead, non-directory, or parented",
            });
        }
        let touched = (first_new..self.len() as EntryId).chain(audit.moved_dirs.iter().copied());
        for entry in touched.filter(|&id| id != Self::ROOT && self.is_live(id)) {
            let object = self.frn(entry);
            self.validate_mutation_reference(object, false)?;
            let parent = self.parent(entry);
            if parent == NO_PARENT
                || parent as usize >= self.len()
                || !self.is_live(parent)
                || !self.is_dir(parent)
            {
                return Err(IndexMutationError::InvalidTopology {
                    reason: "a live entry lacks one live directory parent",
                });
            }
            if object.record() == self.frn(parent).record() {
                return Err(IndexMutationError::SelfParent { object });
            }
            for other in self.entries_by_record(object.record()) {
                if other == entry {
                    continue;
                }
                if self.frn(other) != object || self.is_dir(other) || self.is_dir(entry) {
                    return Err(IndexMutationError::InvalidTopology {
                        reason: "record generations or object kinds are ambiguous",
                    });
                }
                if self.parent(other) == parent && self.name(other) == self.name(entry) {
                    return Err(IndexMutationError::InvalidTopology {
                        reason: "an exact hard-link identity occurs more than once",
                    });
                }
            }
        }
        for &moved in audit.moved_dirs.iter().filter(|&&id| self.is_live(id)) {
            let mut current = moved;
            let mut steps = 0;
            while current != Self::ROOT {
                current = self.parent(current);
                steps += 1;
                if current == NO_PARENT || steps > self.len() {
                    return Err(IndexMutationError::InvalidTopology {
                        reason: "the live parent graph contains a cycle",
                    });
                }
            }
        }
        if let Some((low, high)) = audit.dead_dirs {
            let orphaned = self
                .parent
                .par_iter()
                .zip(&self.flag)
                .with_min_len(1 << 16)
                .any(|(&parent, &flag)| {
                    (low..=high).contains(&parent)
                        && flag & flags::TOMBSTONE == 0
                        && !self.is_live(parent)
                });
            if orphaned {
                return Err(IndexMutationError::InvalidTopology {
                    reason: "a live entry lacks one live directory parent",
                });
            }
        }
        Ok(())
    }

    /// Insert or replace an NTFS object for `record`.
    /// Replacement tombstones every directory-link row for that record, then appends one new row.
    ///
    /// This object-level compatibility API is useful for tests and synthetic sources.
    /// Live USN creation uses exact link-level insertion internally so the object's other hard-linked paths remain visible.
    /// Returns the new id.
    /// Caller must finish the batch with `merge_new_into_permutations` (crate-internal, so it cannot be linked from this public item).
    pub fn upsert_synthetic(&mut self, e: &RawEntry) -> EntryId {
        self.tombstone_record(e.frn.record());
        let parent = self
            .entry_by_record(e.parent_frn.record())
            .unwrap_or(Self::ROOT);
        self.push_raw(e, parent)
    }

    /// USN object replacement retained for operations known to represent the one directory row (notably directory create/rename).
    /// File-link events use [`Self::upsert_link_usn`].
    pub(crate) fn upsert_usn(&mut self, e: &RawEntry) -> Result<EntryId, IndexMutationError> {
        if e.name_utf16.is_empty() {
            return Err(IndexMutationError::EmptyName { object: e.frn });
        }
        let parent = self.resolve_parent_for_mutation(e.frn, e.parent_frn)?;
        let existing = self.validate_existing_object_kind(e.frn, e.is_dir)?;
        if !e.is_dir && existing > 1 {
            return Err(IndexMutationError::InvalidTopology {
                reason: "object-level replacement would discard sibling hard links",
            });
        }
        self.tombstone_record(e.frn.record());
        Ok(self.push_raw(e, parent))
    }

    /// Insert or refresh one exact file-link row without deleting the object's other paths.
    /// A reused MFT record first tombstones every row belonging to the old sequence; an exact duplicate link is replaced rather than emitted twice.
    pub(crate) fn upsert_link_usn(&mut self, e: &RawEntry) -> Result<EntryId, IndexMutationError> {
        if e.is_dir {
            return Err(IndexMutationError::ObjectKind { object: e.frn });
        }
        if e.name_utf16.is_empty() {
            return Err(IndexMutationError::EmptyName { object: e.frn });
        }
        let parent = self.resolve_parent_for_mutation(e.frn, e.parent_frn)?;
        self.validate_existing_object_kind(e.frn, false)?;
        let stale: Vec<_> = self
            .entries_by_record(e.frn.record())
            .filter(|&id| self.frn(id) != e.frn)
            .collect();
        for id in stale {
            self.tombstone_id(id);
        }

        let candidate_count = self.entries_by_frn(e.frn).count();
        for _ in 0..candidate_count {
            let Some(old) = self.entry_by_link(e.frn, e.parent_frn, e.name_utf16) else {
                break;
            };
            self.tombstone_id(old);
        }
        self.update_stat_frn(e.frn, e.size, e.mtime);
        self.update_object_attrs_frn(e.frn, e.is_reparse, e.is_hidden, e.is_system);
        Ok(self.push_raw(e, parent))
    }

    /// Converge one file object's rows to a complete, authoritative link set.
    ///
    /// The metadata source promises a non-empty, duplicate-free set; this method independently verifies that promise before mutating anything,
    /// preserves matching `EntryId`s, tombstones disappeared links, appends new links, and retires every row from an older generation if the MFT record was reused.
    pub(crate) fn reconcile_file_links_usn(
        &mut self,
        frn: Frn,
        desired: &[RawEntry<'_>],
    ) -> Result<LinkReconcileStats, IndexMutationError> {
        let Some((first, rest)) = desired.split_first() else {
            return Err(IndexMutationError::EmptyLinkSnapshot { object: frn });
        };
        self.validate_mutation_reference(frn, false)?;
        let first = FileLink::checked(frn, first)?;
        let metadata = ObjectMetadata::from(first.0);
        self.validate_existing_object_kind(frn, false)?;

        let mut wanted: Vec<(EntryId, Vec<u8>, &RawEntry<'_>)> = Vec::with_capacity(desired.len());
        for link in core::iter::once(Ok(first))
            .chain(rest.iter().map(|entry| FileLink::checked(frn, entry)))
        {
            let entry = link?.0;
            if entry.name_utf16.is_empty() {
                return Err(IndexMutationError::EmptyName { object: frn });
            }
            if ObjectMetadata::from(entry) != metadata {
                return Err(IndexMutationError::InconsistentLinkMetadata { object: frn });
            }
            let parent = self.resolve_parent_for_mutation(entry.frn, entry.parent_frn)?;
            let mut name = Vec::with_capacity(
                entry.name_utf16.len() * fmf_core::wtf8::MAX_BYTES_PER_UTF16_UNIT,
            );
            let mut folded = Vec::with_capacity(
                entry.name_utf16.len() * fmf_core::wtf8::MAX_BYTES_PER_UTF16_UNIT,
            );
            wtf8::push_wtf8_pair(entry.name_utf16, &mut name, &mut folded);
            if wanted
                .iter()
                .any(|(p, n, _)| *p == parent && n.as_slice() == name.as_slice())
            {
                return Err(IndexMutationError::DuplicateLink { object: frn });
            }
            wanted.push((parent, name, entry));
        }

        let stale: Vec<_> = self
            .entries_by_record(frn.record())
            .filter(|&id| self.frn(id) != frn)
            .collect();
        let mut stats = LinkReconcileStats {
            removed: stale.len() as u32,
            ..LinkReconcileStats::default()
        };
        for id in stale {
            self.tombstone_id(id);
        }

        let existing: Vec<_> = self.entries_by_frn(frn).collect();
        let mut matched = vec![false; wanted.len()];
        for id in existing {
            let found = wanted
                .iter()
                .enumerate()
                .position(|(i, (parent, name, _))| {
                    !matched[i] && self.parent(id) == *parent && self.name(id) == name.as_slice()
                });
            if let Some(i) = found {
                matched[i] = true;
                stats.retained += 1;
            } else {
                self.tombstone_id(id);
                stats.removed += 1;
            }
        }

        for (i, (parent, _, entry)) in wanted.iter().enumerate() {
            if !matched[i] {
                self.push_raw(entry, *parent);
                stats.added += 1;
            }
        }

        let metadata = wanted[0].2;
        let expected_mtime = crate::query::dates::mtime_ticks_to_secs(metadata.mtime);
        stats.metadata_changed = self
            .entries_by_frn(frn)
            .any(|id| self.size(id) != metadata.size || self.mtime[id as usize] != expected_mtime);
        self.update_stat_frn(frn, metadata.size, metadata.mtime);
        stats.metadata_changed |= self
            .update_object_attrs_frn(
                frn,
                metadata.is_reparse,
                metadata.is_hidden,
                metadata.is_system,
            )
            .unwrap_or(false);
        Ok(stats)
    }

    /// Tombstone every link row for a record number.
    /// The FRN index never finds dead entries (liveness filter), so there is nothing to unmap.
    pub fn delete(&mut self, record: impl Into<RecordNo>) -> Option<EntryId> {
        self.tombstone_record(record.into())
    }

    /// Tombstone every link of the exact NTFS object generation.
    /// A final `FILE_DELETE` removes the object; removing just one hard link is handled by [`Self::delete_link_frn`].
    pub(crate) fn delete_frn(&mut self, frn: Frn) -> Option<EntryId> {
        self.tombstone_frn(frn)
    }

    /// Tombstone one exact hard-link identity.
    /// Delayed events for an older object sequence or an already-removed path are no-ops.
    pub(crate) fn delete_link_frn(
        &mut self,
        frn: Frn,
        parent_frn: Frn,
        name_utf16: &[u16],
    ) -> Option<EntryId> {
        let id = self.entry_by_link(frn, parent_frn, name_utf16)?;
        self.tombstone_id(id);
        Some(id)
    }

    /// Synthetic-only move by bare record number.
    /// Unknown and self parents retain fixture conveniences; production uses exact fallible mutations.
    pub fn reparent_synthetic(
        &mut self,
        record: impl Into<RecordNo>,
        new_parent_record: impl Into<RecordNo>,
    ) -> Option<EntryId> {
        let id = self.entry_by_record(record)?;
        let parent = self
            .entry_by_record(new_parent_record)
            .unwrap_or(Self::ROOT);
        let parent_changed = parent != id && self.parent[id as usize] != parent;
        if parent != id {
            self.parent[id as usize] = parent;
        }
        self.recompute_excluded(id);
        if self.is_dir(id) {
            self.dir_topology_generation += 1;
            self.audit.moved_dirs.push(id);
            self.exclusion_tree_dirty |= parent_changed;
        }
        Some(id)
    }

    /// Synthetic-only rename/move of a *directory* in place.
    /// Directories keep their `EntryId` stable — children's `parent` fields point at it — so instead of tombstone+new (the file path), the name is swapped and the entry is repositioned inside `perm_name`.
    /// O(len) per rename; directory renames are rare enough that this beats invalidating every child.
    pub fn rename_dir_synthetic_in_place(
        &mut self,
        record: impl Into<RecordNo>,
        name_utf16: &[u16],
        new_parent_record: impl Into<RecordNo>,
    ) -> Option<EntryId> {
        let id = self.entry_by_record(record)?;
        let parent = self
            .entry_by_record(new_parent_record)
            .unwrap_or(Self::ROOT);
        self.rename_dir_id_in_place(id, name_utf16, parent)
    }

    /// Rename/move a directory only when the complete object identity still matches.
    /// Both the object and its new parent are sequence-checked.
    pub(crate) fn rename_dir_frn_in_place(
        &mut self,
        frn: Frn,
        name_utf16: &[u16],
        new_parent_frn: Frn,
    ) -> Result<Option<EntryId>, IndexMutationError> {
        self.validate_mutation_reference(frn, false)?;
        if name_utf16.is_empty() {
            return Err(IndexMutationError::EmptyName { object: frn });
        }
        if self.validate_existing_object_kind(frn, true)? == 0 {
            return Ok(None);
        }
        let Some(id) = self.entry_by_frn(frn) else {
            return Err(IndexMutationError::InvalidTopology {
                reason: "validated directory identity disappeared during mutation",
            });
        };
        let parent = self.resolve_parent_for_mutation(frn, new_parent_frn)?;
        Ok(self.rename_dir_id_in_place(id, name_utf16, parent))
    }

    fn rename_dir_id_in_place(
        &mut self,
        id: EntryId,
        name_utf16: &[u16],
        parent: EntryId,
    ) -> Option<EntryId> {
        let pos = self.perm_name.iter().position(|&x| x == id)?;
        self.perm_name.remove(pos);

        self.dead_name_bytes += self.owned_name_bytes(id);
        let off = self.dict_pool.len();
        let mut orig =
            Vec::with_capacity(name_utf16.len() * fmf_core::wtf8::MAX_BYTES_PER_UTF16_UNIT);
        wtf8::push_wtf8_pair(name_utf16, &mut orig, &mut self.dict_pool);
        self.name_id[id as usize] = self.push_dict_entry(off);
        self.orig_off[id as usize] = self.push_orig_if_differs(off, &orig);
        let parent_changed = parent != id && self.parent[id as usize] != parent;
        if parent != id {
            self.parent[id as usize] = parent;
        }
        self.recompute_excluded(id);

        let ins = self
            .perm_name
            .binary_search_by(|&x| self.cmp_by(SortKey::Name, x, id))
            .unwrap_or_else(|e| e);
        self.perm_name.insert(ins, id);
        self.dir_topology_generation += 1;
        self.audit.moved_dirs.push(id);
        self.exclusion_tree_dirty |= parent_changed;
        Some(id)
    }

    /// Update size/mtime in place for every link of the object.
    pub fn update_stat(
        &mut self,
        record: impl Into<RecordNo>,
        size: u64,
        mtime: i64,
    ) -> Option<EntryId> {
        let ids: Vec<_> = self.entries_by_record(record).collect();
        let first = ids.first().copied();
        let mut changed = false;
        for id in ids {
            changed |= self.update_stat_id(id, size, mtime);
        }
        if changed {
            self.stat_generation += 1;
        }
        first
    }

    /// Update metadata on every link of the exact NTFS object generation.
    pub(crate) fn update_stat_frn(&mut self, frn: Frn, size: u64, mtime: i64) -> Option<EntryId> {
        let ids: Vec<_> = self.entries_by_frn(frn).collect();
        let first = ids.first().copied();
        let mut changed = false;
        for id in ids {
            changed |= self.update_stat_id(id, size, mtime);
        }
        if changed {
            self.stat_generation += 1;
        }
        first
    }

    fn update_stat_id(&mut self, id: EntryId, size: u64, mtime: i64) -> bool {
        let mtime = crate::query::dates::mtime_ticks_to_secs(mtime);
        if self.size(id) == size && self.mtime[id as usize] == mtime {
            return false;
        }
        self.set_size(id, size);
        self.mtime[id as usize] = mtime;
        true
    }

    /// Merge entries `first_new..len` (already appended, unsorted) into the name permutation (in place — see `merge_sorted_tail`), then bump the content generation.
    /// Call once per USN batch.
    /// Lazy size/mtime permutations extend for append-only batches; stat mutations carry a separate generation and force an exact lazy rebuild.
    ///
    /// # Errors
    ///
    /// Returns [`IndexMutationError`] when a production index no longer forms one exact rooted forest.
    /// The caller must discard the batch and rescan.
    /// The rejection is *reported*, never half-applied: see below.
    pub(crate) fn merge_new_into_permutations(
        &mut self,
        first_new: EntryId,
    ) -> Result<(), IndexMutationError> {
        {
            let Self {
                frn_index,
                frn,
                flag,
                ..
            } = self;
            frn_index.merge_appended(frn, flag);
        }
        let audit = std::mem::take(&mut self.audit);
        let verdict = if self.is_synthetic_fixture() {
            Ok(())
        } else {
            self.validate_batch(first_new, &audit)
        };
        #[cfg(test)]
        if !self.is_synthetic_fixture() {
            assert_eq!(
                verdict.is_ok(),
                self.validate_live_topology().is_ok(),
                "the batch check and the whole-index check disagree: {verdict:?}"
            );
        }
        if self.exclusion_tree_dirty {
            self.recompute_all_excluded();
            self.exclusion_tree_dirty = false;
        }
        let mut batch: Vec<EntryId> = (first_new..self.len() as u32).collect();
        if !batch.is_empty() {
            {
                let mut decorated: Vec<(&[u8], EntryId)> =
                    batch.iter().map(|&id| (self.lower_name(id), id)).collect();
                decorated.sort_unstable_by(|a, b| a.0.cmp(b.0).then_with(|| a.1.cmp(&b.1)));
                for (slot, deco) in batch.iter_mut().zip(&decorated) {
                    *slot = deco.1;
                }
            }
            let Self { perm_name, .. } = self;
            let cols = SortColumns::new(
                &self.dict_pool,
                &self.dict_off,
                &self.name_id,
                &self.size_lo,
                &self.size_ovf,
                &self.mtime,
            );
            merge_sorted_tail(perm_name, &batch, |a, b| cols.cmp_by(SortKey::Name, a, b));
        }
        self.content_generation += 1;
        verdict
    }

    /// Store the original spelling only when it differs from the folded bytes just appended at `lower_off` — the fold-identical majority costs nothing beyond the sentinel (ADR-0004).
    fn push_orig_if_differs(&mut self, folded_off: usize, orig: &[u8]) -> u32 {
        if orig == &self.dict_pool[folded_off..] {
            u32::MAX
        } else {
            assert!(
                self.orig_pool.len() + orig.len() < u32::MAX as usize,
                "orig pool overflow"
            );
            let off = self.orig_pool.len() as u32;
            self.orig_pool.extend_from_slice(orig);
            off
        }
    }

    /// Append a fresh dictionary entry for the folded bytes just written at `folded_off..` and return its `name_id`.
    /// Un-deduped on the hot path —
    /// `dedup_dict` collapses duplicates at `finish`/compaction (ADR-0032).
    fn push_dict_entry(&mut self, folded_off: usize) -> u32 {
        let name_id = self.dict_off.len() as u32;
        self.dict_off.push(folded_off as u32);
        self.dict_appends_since_dedup += 1;
        name_id
    }

    /// Append with a pre-resolved parent: the USN path resolves against the live index (see [`Self::upsert_synthetic`]); the initial-scan builder passes a provisional ROOT because `finish()` re-resolves every parent anyway —
    /// a per-push lookup against the unmerged FRN tail would be O(n²) there.
    pub(super) fn push_raw(&mut self, e: &RawEntry, parent: EntryId) -> EntryId {
        assert!(
            self.dict_pool.len() + e.name_utf16.len() * UTF16_POOL_RESERVE_BYTES
                < u32::MAX as usize,
            "name dictionary overflow"
        );
        let off = self.dict_pool.len();
        let mut orig =
            Vec::with_capacity(e.name_utf16.len() * fmf_core::wtf8::MAX_BYTES_PER_UTF16_UNIT);
        wtf8::push_wtf8_pair(e.name_utf16, &mut orig, &mut self.dict_pool);
        let name_id = self.push_dict_entry(off);
        let orig_off = self.push_orig_if_differs(off, &orig);
        self.push_columns(
            name_id,
            orig_off,
            parent,
            EntryColumns {
                frn: e.frn,
                size: e.size,
                mtime: e.mtime,
                is_dir: e.is_dir,
                is_reparse: e.is_reparse,
                is_hidden: e.is_hidden,
                is_system: e.is_system,
            },
        )
    }

    pub(super) fn push_encoded(&mut self, e: &EncodedEntry, parent: EntryId) -> EntryId {
        debug_assert_eq!(e.name_wtf8.len(), e.lower_wtf8.len());
        assert!(
            self.dict_pool.len() + e.lower_wtf8.len() < u32::MAX as usize,
            "name dictionary overflow"
        );
        let off = self.dict_pool.len();
        self.dict_pool.extend_from_slice(e.lower_wtf8);
        let name_id = self.push_dict_entry(off);
        let orig_off = self.push_orig_if_differs(off, e.name_wtf8);
        self.push_columns(
            name_id,
            orig_off,
            parent,
            EntryColumns {
                frn: e.frn,
                size: e.size,
                mtime: e.mtime,
                is_dir: e.is_dir,
                is_reparse: e.is_reparse,
                is_hidden: e.is_hidden,
                is_system: e.is_system,
            },
        )
    }

    /// Shared column append after the name bytes already landed in the dictionary as `name_id` and the original (if any) at `orig_off`.
    /// The flag/parent logic must stay identical between the utf16 (`push_raw`) and pre-encoded (`push_encoded`) entry points.
    fn push_columns(
        &mut self,
        name_id: u32,
        orig_off: u32,
        parent: EntryId,
        entry: EntryColumns,
    ) -> EntryId {
        let EntryColumns {
            frn,
            size,
            mtime,
            is_dir,
            is_reparse,
            is_hidden,
            is_system,
        } = entry;
        assert!(
            self.len() < u32::MAX as usize - 1,
            "volume entry count overflow"
        );
        let id = self.len() as EntryId;
        self.name_id.push(name_id);
        self.orig_off.push(orig_off);
        self.parent.push(parent);
        self.push_size(size);
        self.mtime
            .push(crate::query::dates::mtime_ticks_to_secs(mtime));
        self.frn.push(frn.0);
        let f = with_flag(0, flags::IS_DIR, is_dir);
        let f = with_flag(f, flags::REPARSE, is_reparse);
        let f = with_flag(f, flags::HIDDEN, is_hidden);
        let f = with_flag(f, flags::SYSTEM, is_system);
        let parent_excluded = self
            .flag
            .get(parent as usize)
            .is_some_and(|pf| pf & flags::EXCLUDED != 0);
        let f = with_flag(
            f,
            flags::EXCLUDED,
            is_hidden || is_system || parent_excluded,
        );
        self.flag.push(f);
        id
    }

    /// Re-derive EXCLUDED for `id` from its own H/S bits and current parent.
    pub(super) fn recompute_excluded(&mut self, id: EntryId) {
        let p = self.parent[id as usize];
        let inherited = p != NO_PARENT && p != id && self.flag[p as usize] & flags::EXCLUDED != 0;
        let own = excluded_by_attributes(self.flag[id as usize]);
        self.flag[id as usize] =
            with_flag(self.flag[id as usize], flags::EXCLUDED, own || inherited);
    }

    /// Recompute inherited HIDDEN/SYSTEM exclusion for the complete forest.
    ///
    /// USN applies call this at most once per batch after any directory topology/attribute change.
    /// Each row enters and leaves the walk once, so moving a large subtree is O(index entries), never O(records × entries).
    /// Corrupt parent cycles are handled deterministically: the cycle is excluded iff any member carries its own HIDDEN/SYSTEM bit, and that state then propagates to descendants.
    pub(crate) fn recompute_all_excluded(&mut self) {
        let n = self.len();
        let mut state = vec![WalkState::Unseen; n];
        let mut stack: Vec<EntryId> = Vec::new();

        for start in 0..n as EntryId {
            stack.clear();
            let mut cur = start;
            let mut inherited = false;

            for _ in 0..=n {
                if cur == NO_PARENT || cur as usize >= n {
                    break;
                }
                match state[cur as usize].enter() {
                    WalkStep::Stop => {
                        inherited = self.is_excluded(cur);
                        break;
                    }
                    WalkStep::Cycle => {
                        let cycle_start = stack
                            .iter()
                            .position(|&id| id == cur)
                            .expect("VISITING entries belong to the current parent walk");
                        let cycle_excluded = stack[cycle_start..]
                            .iter()
                            .any(|&id| excluded_by_attributes(self.flag[id as usize]));
                        for &id in &stack[cycle_start..] {
                            self.flag[id as usize] =
                                with_flag(self.flag[id as usize], flags::EXCLUDED, cycle_excluded);
                            state[id as usize] = WalkState::Done;
                        }
                        stack.truncate(cycle_start);
                        inherited = cycle_excluded;
                        break;
                    }
                    WalkStep::Visit => {
                        stack.push(cur);
                        cur = self.parent[cur as usize];
                    }
                }
            }

            while let Some(id) = stack.pop() {
                let own = excluded_by_attributes(self.flag[id as usize]);
                let excluded = own || inherited;
                self.flag[id as usize] =
                    with_flag(self.flag[id as usize], flags::EXCLUDED, excluded);
                state[id as usize] = WalkState::Done;
                inherited = excluded;
            }
        }
    }

    /// Update raw attribute bits (USN `BASIC_INFO_CHANGE`) and the derived EXCLUDED bit on every link of the object.
    pub fn update_attrs(
        &mut self,
        record: impl Into<RecordNo>,
        is_hidden: bool,
        is_system: bool,
    ) -> Option<EntryId> {
        let ids: Vec<_> = self.entries_by_record(record).collect();
        let first = ids.first().copied();
        for id in ids {
            self.update_attrs_id(id, is_hidden, is_system);
        }
        first
    }

    /// Refresh every object-owned attribute represented in the index.
    ///
    /// Returns whether at least one live link row changed, or `None` when the exact object generation is absent.
    /// The raw bits are shared by every hard link; the derived `EXCLUDED` bit is recomputed per path because each link can inherit from a different parent.
    pub(crate) fn update_object_attrs_frn(
        &mut self,
        frn: Frn,
        is_reparse: bool,
        is_hidden: bool,
        is_system: bool,
    ) -> Option<bool> {
        let ids: Vec<_> = self.entries_by_frn(frn).collect();
        if ids.is_empty() {
            return None;
        }
        let expected = (is_reparse, is_hidden, is_system);
        let changed = ids.iter().any(|&id| {
            (
                self.is_reparse(id),
                self.flag[id as usize] & flags::HIDDEN != 0,
                self.flag[id as usize] & flags::SYSTEM != 0,
            ) != expected
        });
        for id in ids {
            let flag = &mut self.flag[id as usize];
            *flag = with_flag(*flag, flags::REPARSE, is_reparse);
            self.update_attrs_id(id, is_hidden, is_system);
        }
        Some(changed)
    }

    fn update_attrs_id(&mut self, id: EntryId, is_hidden: bool, is_system: bool) {
        let old_raw = (
            self.flag[id as usize] & flags::HIDDEN != 0,
            self.flag[id as usize] & flags::SYSTEM != 0,
        );
        let f = &mut self.flag[id as usize];
        *f = with_flag(*f, flags::HIDDEN, is_hidden);
        *f = with_flag(*f, flags::SYSTEM, is_system);
        self.recompute_excluded(id);
        let new_raw = (
            self.flag[id as usize] & flags::HIDDEN != 0,
            self.flag[id as usize] & flags::SYSTEM != 0,
        );
        if self.is_dir(id) && old_raw != new_raw {
            self.exclusion_tree_dirty = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::VolumeIndexBuilder;
    use crate::index::testutil::{build_hardlink_sample, build_sample, raw, raw_attr, u16s};

    const fn full(record: u64) -> Frn {
        Frn((1u64 << 48) | record)
    }

    /// The same MFT record as [`full`] under a different NTFS sequence number:
    /// a reference to a since-recycled generation of that record.
    const fn stale_generation(record: u64) -> Frn {
        Frn((2u64 << 48) | record)
    }

    /// `merge_new_into_permutations` compares both checks on every test batch; this feeds it storms that orphan rows.
    #[test]
    fn random_batches_reach_the_same_verdict_as_the_whole_index_check() {
        let (mut accepted, mut rejected) = (0, 0);
        for seed in 1..=600u64 {
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut rng = |n: u64| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state % n
            };
            let mut index = strict_index();
            for _ in 0..25 {
                let first_new = index.len() as EntryId;
                for _ in 0..=rng(4) {
                    let object = full(10 + rng(14));
                    let parent = if rng(4) == 0 { full(5) } else { full(10 + rng(14)) };
                    let name = u16s(["a", "b", "c"][rng(3) as usize]);
                    match rng(6) {
                        0 => {
                            let _ = index.delete_frn(object);
                        }
                        1 => {
                            let _ = index.rename_dir_frn_in_place(object, &name, parent);
                        }
                        kind => {
                            let entry = RawEntry {
                                parent_frn: parent,
                                frn: object,
                                name_utf16: &name,
                                is_dir: kind < 4,
                                is_reparse: false,
                                is_hidden: false,
                                is_system: false,
                                size: 1,
                                mtime: 1,
                            };
                            let _ = if kind == 5 {
                                index.upsert_link_usn(&entry)
                            } else {
                                index.upsert_usn(&entry)
                            };
                        }
                    }
                }
                if index.merge_new_into_permutations(first_new).is_err() {
                    rejected += 1;
                    break;
                }
                accepted += 1;
            }
        }
        assert!(accepted > 500 && rejected > 100, "{accepted} accepted, {rejected} rejected");
    }

    fn strict_index() -> VolumeIndex {
        let mut builder = VolumeIndexBuilder::new_strict("C:", full(5)).expect("exact NTFS root");
        let a = u16s("a");
        let b = u16s("b");
        let file = u16s("file.txt");
        builder.push(RawEntry {
            parent_frn: full(5),
            frn: full(10),
            name_utf16: &a,
            is_dir: true,
            is_reparse: false,
            is_hidden: false,
            is_system: false,
            size: 0,
            mtime: 0,
        });
        builder.push(RawEntry {
            parent_frn: full(10),
            frn: full(20),
            name_utf16: &b,
            is_dir: true,
            is_reparse: false,
            is_hidden: false,
            is_system: false,
            size: 0,
            mtime: 0,
        });
        builder.push(RawEntry {
            parent_frn: full(10),
            frn: full(100),
            name_utf16: &file,
            is_dir: false,
            is_reparse: false,
            is_hidden: false,
            is_system: false,
            size: 1,
            mtime: 1,
        });
        builder.finish_strict().expect("strict fixture is rooted")
    }

    fn exact_file_link(object: Frn, parent: Frn, name: &[u16]) -> RawEntry<'_> {
        RawEntry {
            frn: object,
            parent_frn: parent,
            name_utf16: name,
            is_dir: false,
            is_reparse: false,
            is_hidden: false,
            is_system: false,
            size: 1,
            mtime: 0,
        }
    }

    fn snapshot_bytes(index: &VolumeIndex) -> Vec<u8> {
        let mut bytes = Vec::new();
        index.write_snapshot(&mut bytes, 1, 1).unwrap();
        bytes
    }

    #[test]
    fn sequence_zero_references_are_rejected_without_changing_the_index() {
        for (object, parent, invalid) in [
            (Frn(200), full(10), Frn(200)),
            (full(200), Frn(10), Frn(10)),
            (full(200), Frn(5), Frn(5)),
        ] {
            let mut index = strict_index();
            let before = snapshot_bytes(&index);
            let name = u16s("new.txt");
            assert_eq!(
                index.upsert_link_usn(&exact_file_link(object, parent, &name)),
                Err(IndexMutationError::InvalidReference { reference: invalid })
            );
            assert_eq!(snapshot_bytes(&index), before);
        }
    }

    #[test]
    fn only_a_synthetic_root_may_have_a_sequence_zero_parent_reference() {
        let synthetic = build_sample();
        assert_eq!(synthetic.validate_mutation_reference(Frn(5), true), Ok(()));
        for (reference, root_allowed) in [(Frn(5), false), (Frn(10), true)] {
            assert_eq!(
                synthetic.validate_mutation_reference(reference, root_allowed),
                Err(IndexMutationError::InvalidReference { reference })
            );
        }
        let strict = strict_index();
        assert!(strict.validate_mutation_reference(Frn(5), true).is_err());
        assert_eq!(strict.validate_mutation_reference(full(5), false), Ok(()));
    }

    #[test]
    fn object_replacement_rejects_sibling_links_without_changing_the_index() {
        let mut index = build_hardlink_sample();
        let before = snapshot_bytes(&index);
        let name = u16s("replacement.txt");
        assert_eq!(
            index.upsert_usn(&exact_file_link(full(100), full(10), &name)),
            Err(IndexMutationError::InvalidTopology {
                reason: "object-level replacement would discard sibling hard links",
            })
        );
        assert_eq!(snapshot_bytes(&index), before);
        assert_eq!(index.entries_by_frn(full(100)).count(), 2);
    }

    #[test]
    fn each_link_metadata_field_is_checked_before_any_mutation() {
        for field in 0..5 {
            let mut index = strict_index();
            let before = snapshot_bytes(&index);
            let first_name = u16s("first.txt");
            let second_name = u16s("second.txt");
            let first = exact_file_link(full(100), full(10), &first_name);
            let mut second = exact_file_link(full(100), full(20), &second_name);
            match field {
                0 => second.size += 1,
                1 => second.mtime += 1,
                2 => second.is_reparse = true,
                3 => second.is_hidden = true,
                _ => second.is_system = true,
            }
            assert_eq!(
                index.reconcile_file_links_usn(full(100), &[first, second]),
                Err(IndexMutationError::InconsistentLinkMetadata { object: full(100) })
            );
            assert_eq!(snapshot_bytes(&index), before);
        }
    }

    #[test]
    fn every_snapshot_row_requires_the_same_file_object_before_mutation() {
        for invalid_row in 0..2 {
            for wrong_kind in [false, true] {
                let mut index = strict_index();
                let before = snapshot_bytes(&index);
                let first_name = u16s("first.txt");
                let second_name = u16s("second.txt");
                let mut entries = [
                    exact_file_link(full(100), full(10), &first_name),
                    exact_file_link(full(100), full(20), &second_name),
                ];
                if wrong_kind {
                    entries[invalid_row].is_dir = true;
                } else {
                    entries[invalid_row].frn = full(200);
                }
                assert_eq!(
                    index.reconcile_file_links_usn(full(100), &entries),
                    Err(IndexMutationError::ObjectKind { object: full(100) })
                );
                assert_eq!(snapshot_bytes(&index), before);
            }
        }
    }

    #[test]
    fn an_authoritative_snapshot_counts_retired_generations_and_distinct_paths() {
        let mut index = build_hardlink_sample();
        let old = full(100);
        let current = stale_generation(100);
        let shared = u16s("Shared.TXT");
        let other = u16s("Other.TXT");
        let desired = [
            exact_file_link(current, full(10), &shared),
            exact_file_link(current, full(20), &shared),
            exact_file_link(current, full(10), &other),
        ];
        let first_new = index.len() as EntryId;
        assert_eq!(
            index.reconcile_file_links_usn(current, &desired),
            Ok(LinkReconcileStats {
                added: 3,
                removed: 2,
                retained: 0,
                metadata_changed: false
            })
        );
        index.merge_new_into_permutations(first_new).unwrap();
        assert_eq!(index.entries_by_frn(old).count(), 0);
        assert_eq!(index.entries_by_frn(current).count(), 3);
        for entry in &desired {
            assert!(
                index
                    .entry_by_link(current, entry.parent_frn, entry.name_utf16)
                    .is_some()
            );
        }
        assert_eq!(
            index.reconcile_file_links_usn(current, &desired),
            Ok(LinkReconcileStats {
                added: 0,
                removed: 0,
                retained: 3,
                metadata_changed: false,
            })
        );
    }

    #[test]
    fn flag_updates_preserve_unselected_bits_and_are_idempotent() {
        for original in 0..=u8::MAX {
            for mask in 0..=u8::MAX {
                for enabled in [false, true] {
                    let changed = with_flag(original, mask, enabled);
                    assert_eq!((original ^ changed) & !mask, 0);
                    assert_eq!(changed & mask, if enabled { mask } else { 0 });
                    assert_eq!(with_flag(changed, mask, enabled), changed);
                }
            }
        }
    }

    const ATTRIBUTE_CASES: [(bool, bool, bool); 8] = [
        (false, false, false),
        (false, false, true),
        (false, true, false),
        (false, true, true),
        (true, false, false),
        (true, false, true),
        (true, true, false),
        (true, true, true),
    ];

    #[test]
    fn object_attributes_are_shared_but_exclusion_remains_per_path() {
        for initial in ATTRIBUTE_CASES {
            for requested in ATTRIBUTE_CASES {
                let mut index = build_hardlink_sample();
                index.update_attrs(20, true, false).unwrap();
                index.recompute_all_excluded();
                index
                    .update_object_attrs_frn(full(100), initial.0, initial.1, initial.2)
                    .unwrap();
                index.exclusion_tree_dirty = false;
                assert_eq!(
                    index.update_object_attrs_frn(full(100), requested.0, requested.1, requested.2),
                    Some(initial != requested)
                );
                for id in index.entries_by_frn(full(100)) {
                    assert_eq!(index.is_reparse(id), requested.0);
                    assert_eq!(index.flag[id as usize] & flags::HIDDEN != 0, requested.1);
                    assert_eq!(index.flag[id as usize] & flags::SYSTEM != 0, requested.2);
                    assert_eq!(
                        index.is_excluded(id),
                        requested.1 || requested.2 || index.frn(index.parent(id)) == full(20)
                    );
                    assert!(index.is_live(id));
                    assert!(!index.is_dir(id));
                }
                assert!(!index.exclusion_tree_dirty);
                assert_eq!(
                    index.update_object_attrs_frn(full(100), requested.0, requested.1, requested.2),
                    Some(false)
                );
                assert_eq!(
                    index.update_object_attrs_frn(stale_generation(100), true, true, true),
                    None
                );
                assert_eq!(
                    index.update_object_attrs_frn(full(999), true, true, true),
                    None
                );
            }
        }
    }

    #[test]
    fn directory_attribute_changes_dirty_the_tree_only_when_raw_bits_change() {
        for initial in [(false, false), (false, true), (true, false), (true, true)] {
            for requested in [(false, false), (false, true), (true, false), (true, true)] {
                let mut index = build_hardlink_sample();
                index.update_attrs(10, initial.0, initial.1).unwrap();
                index.exclusion_tree_dirty = false;
                index.update_attrs(10, requested.0, requested.1).unwrap();
                assert_eq!(index.exclusion_tree_dirty, initial != requested);
            }
        }
    }

    fn assert_directory_exclusion_invalidation(rename: bool) {
        for requested_parent in [5u64, 10, 20, 999] {
            for already_dirty in [false, true] {
                let mut index = build_hardlink_sample();
                let directory = index.entry_by_record(10).unwrap();
                let old_parent = index.parent(directory);
                index.exclusion_tree_dirty = already_dirty;
                let changed = if rename {
                    index.rename_dir_synthetic_in_place(10, &u16s("renamed"), requested_parent)
                } else {
                    index.reparent_synthetic(10, requested_parent)
                };
                assert_eq!(changed, Some(directory));
                let expected_parent = if requested_parent == 20 {
                    index.entry_by_record(20).unwrap()
                } else {
                    old_parent
                };
                assert_eq!(index.parent(directory), expected_parent);
                assert_eq!(
                    index.exclusion_tree_dirty,
                    already_dirty || expected_parent != old_parent,
                    "parent {requested_parent}, rename {rename}, dirty {already_dirty}"
                );
                assert_perm_name_sorted(&index);
            }
        }
    }

    #[test]
    fn directory_reparenting_dirties_exclusion_only_when_the_parent_changes() {
        assert_directory_exclusion_invalidation(false);
    }

    #[test]
    fn directory_renaming_dirties_exclusion_only_when_the_parent_changes() {
        assert_directory_exclusion_invalidation(true);
    }

    #[test]
    fn exact_stat_updates_invalidate_once_per_changed_object_and_preserve_siblings() {
        let mut index = build_hardlink_sample();
        let object = full(100);
        let time = crate::query::dates::FILETIME_UNIX_EPOCH + crate::query::dates::TICKS_PER_SECOND;
        let initial = index.stat_generation;
        let first = index.update_stat_frn(object, 99, time).unwrap();
        assert_eq!(index.stat_generation, initial + 1);
        index.update_stat_frn(object, 100, time).unwrap();
        assert_eq!(index.stat_generation, initial + 2);
        let later = time + crate::query::dates::TICKS_PER_SECOND;
        index.update_stat_frn(object, 100, later).unwrap();
        assert_eq!(index.stat_generation, initial + 3);
        assert_eq!(index.update_stat_frn(object, 100, later), Some(first));
        assert_eq!(index.stat_generation, initial + 3);
        assert_eq!(index.update_stat_frn(stale_generation(100), 0, 0), None);
        assert_eq!(index.update_stat_frn(full(999), 0, 0), None);
        assert_eq!(index.stat_generation, initial + 3);
        for id in index.entries_by_frn(object) {
            assert_eq!((index.size(id), index.mtime(id)), (100, later));
        }
    }

    #[test]
    fn changed_snapshot_metadata_is_reported_when_only_size_or_time_differs() {
        for change_time in [false, true] {
            let mut index = build_hardlink_sample();
            let shared = u16s("shared.txt");
            let alias = u16s("alias.txt");
            let mut desired = [
                exact_file_link(full(100), full(10), &shared),
                exact_file_link(full(100), full(20), &alias),
            ];
            for entry in &mut desired {
                entry.size = if change_time { 42 } else { 43 };
                entry.mtime = if change_time {
                    crate::query::dates::FILETIME_UNIX_EPOCH + crate::query::dates::TICKS_PER_SECOND
                } else {
                    2
                };
            }
            assert_eq!(
                index.reconcile_file_links_usn(full(100), &desired),
                Ok(LinkReconcileStats {
                    added: 0,
                    removed: 0,
                    retained: 2,
                    metadata_changed: true,
                })
            );
        }
    }

    #[test]
    fn rooted_topology_requires_a_live_parentless_directory_root() {
        for invalid in 0..3 {
            let mut index = strict_index();
            let root = VolumeIndex::ROOT as usize;
            match invalid {
                0 => index.flag[root] |= flags::TOMBSTONE,
                1 => index.flag[root] &= !flags::IS_DIR,
                _ => index.parent[root] = index.entry_by_frn(full(10)).unwrap(),
            }
            assert_eq!(
                index.validate_live_topology(),
                Err(IndexMutationError::InvalidTopology {
                    reason: "the root is missing, dead, non-directory, or parented",
                })
            );
        }
    }

    #[test]
    fn rooted_topology_rejects_missing_dead_and_non_directory_parents() {
        for invalid in 0..4 {
            let mut index = strict_index();
            let child = index.entry_by_frn(full(100)).unwrap();
            let parent = match invalid {
                0 => NO_PARENT,
                1 => index.len() as EntryId,
                2 => child,
                _ => {
                    let dead = index.entry_by_frn(full(20)).unwrap();
                    index.tombstone_id(dead);
                    dead
                }
            };
            index.parent[child as usize] = parent;
            assert_eq!(
                index.validate_live_topology(),
                Err(IndexMutationError::InvalidTopology {
                    reason: "a live entry lacks one live directory parent",
                })
            );
        }
    }

    #[test]
    fn rooted_topology_rejects_self_parenting_and_longer_cycles() {
        let mut index = strict_index();
        let first = index.entry_by_frn(full(10)).unwrap();
        let second = index.entry_by_frn(full(20)).unwrap();
        index.parent[second as usize] = second;
        assert_eq!(
            index.validate_live_topology(),
            Err(IndexMutationError::SelfParent { object: full(20) })
        );
        index.parent[second as usize] = first;
        index.parent[first as usize] = second;
        assert_eq!(
            index.validate_live_topology(),
            Err(IndexMutationError::InvalidTopology {
                reason: "the live parent graph contains a cycle",
            })
        );
    }

    #[test]
    fn batch_validation_rejects_ambiguous_generations_kinds_and_link_identities() {
        for invalid in 0..3 {
            let mut index = strict_index();
            let first_new = index.len() as EntryId;
            let name = u16s("file.txt");
            let mut entry = exact_file_link(full(100), full(10), &name);
            match invalid {
                0 => entry.frn = stale_generation(100),
                1 => entry.is_dir = true,
                _ => {}
            }
            let parent = index.entry_by_frn(full(10)).unwrap();
            index.push_raw(&entry, parent);
            let reason = if invalid == 2 {
                "an exact hard-link identity occurs more than once"
            } else {
                "record generations or object kinds are ambiguous"
            };
            assert_eq!(
                index.merge_new_into_permutations(first_new),
                Err(IndexMutationError::InvalidTopology { reason })
            );
        }
    }

    #[test]
    fn parent_resolution_requires_one_exact_directory_generation() {
        let mut index = strict_index();
        assert_eq!(
            index.resolve_parent_for_mutation(full(200), full(100)),
            Err(IndexMutationError::ParentNotDirectory {
                object: full(200),
                parent: full(100),
            })
        );
        assert_eq!(
            index.resolve_parent_for_mutation(full(200), stale_generation(5)),
            Err(IndexMutationError::UnresolvedParent {
                object: full(200),
                parent: stale_generation(5),
            })
        );
        assert_eq!(
            index.resolve_parent_for_mutation(full(100), full(100)),
            Err(IndexMutationError::SelfParent { object: full(100) })
        );
        assert_eq!(
            index.resolve_parent_for_mutation(full(200), full(5)),
            Ok(VolumeIndex::ROOT)
        );
        let name = u16s("second-directory-row");
        let mut duplicate = exact_file_link(full(10), full(5), &name);
        duplicate.is_dir = true;
        index.push_raw(&duplicate, VolumeIndex::ROOT);
        assert_eq!(
            index.resolve_parent_for_mutation(full(200), full(10)),
            Err(IndexMutationError::AmbiguousParent {
                object: full(200),
                parent: full(10),
            })
        );
    }

    #[test]
    fn directory_moves_reject_each_corrupt_ancestor_chain() {
        for invalid in 0..5 {
            let mut index = strict_index();
            let parent = index.entry_by_frn(full(20)).unwrap();
            let ancestor = match invalid {
                0 => NO_PARENT,
                1 => index.len() as EntryId,
                2 => index.entry_by_frn(full(100)).unwrap(),
                _ => parent,
            };
            index.parent[parent as usize] = ancestor;
            if invalid == 4 {
                index.tombstone_id(parent);
            }
            assert!(matches!(
                index.ensure_parent_does_not_cycle(full(10), parent),
                Err(IndexMutationError::InvalidTopology { .. })
            ));
        }
    }

    #[test]
    fn exclusion_walk_resolves_cycles_from_any_members_raw_attributes() {
        for hidden in [false, true] {
            for system in [false, true] {
                let mut index = strict_index();
                let first = index.entry_by_frn(full(10)).unwrap();
                let second = index.entry_by_frn(full(20)).unwrap();
                index.update_attrs(10, hidden, false).unwrap();
                index.update_attrs(20, false, system).unwrap();
                index.parent[first as usize] = second;
                index.recompute_all_excluded();
                for object in [full(10), full(20), full(100)] {
                    assert_eq!(
                        index.is_excluded(index.entry_by_frn(object).unwrap()),
                        hidden || system
                    );
                }
                assert!(!index.is_excluded(VolumeIndex::ROOT));
            }
        }
    }

    #[test]
    fn exclusion_walk_treats_an_out_of_range_parent_as_a_boundary() {
        for hidden in [false, true] {
            let mut index = strict_index();
            let first = index.entry_by_frn(full(10)).unwrap();
            index.update_attrs(10, hidden, false).unwrap();
            index.parent[first as usize] = index.len() as EntryId;
            index.recompute_all_excluded();
            for object in [full(10), full(20), full(100)] {
                assert_eq!(
                    index.is_excluded(index.entry_by_frn(object).unwrap()),
                    hidden
                );
            }
        }
    }

    #[test]
    fn repeated_directory_changes_invalidate_paths_and_account_for_original_names() {
        let mut index = build_hardlink_sample();
        let directory = index.entry_by_frn(full(10)).unwrap();
        let child = index
            .entry_by_link(full(100), full(10), &u16s("shared.txt"))
            .unwrap();
        let first_name = u16s("First");
        let second_name = u16s("Second");
        let third_name = u16s("Third");
        let generation = index.dir_topology_generation;
        index.update_attrs(20, true, false).unwrap();
        index
            .merge_new_into_permutations(index.len() as EntryId)
            .unwrap();
        for (round, name, parent) in [
            (1, &first_name, 20),
            (2, &second_name, 5),
            (3, &third_name, 5),
        ] {
            assert_eq!(
                index.rename_dir_synthetic_in_place(10, name, parent),
                Some(directory)
            );
            assert_eq!(index.dir_topology_generation, generation + round);
            index
                .merge_new_into_permutations(index.len() as EntryId)
                .unwrap();
            assert_eq!(index.is_excluded(child), parent == 20);
            assert_eq!(
                index.name(directory),
                name.iter().map(|&unit| unit as u8).collect::<Vec<_>>()
            );
        }
        assert_eq!(
            index.dead_name_bytes,
            (first_name.len() + second_name.len()) as u64
        );
        index.reparent_synthetic(10, 20).unwrap();
        assert!(index.exclusion_tree_dirty);
        index
            .merge_new_into_permutations(index.len() as EntryId)
            .unwrap();
        assert!(index.is_excluded(child));
        index.reparent_synthetic(10, 5).unwrap();
        assert!(index.exclusion_tree_dirty);
        index
            .merge_new_into_permutations(index.len() as EntryId)
            .unwrap();
        assert!(!index.is_excluded(child));
    }

    #[test]
    fn production_upsert_rejects_unknown_or_stale_parent_without_mutating() {
        let mut index = strict_index();
        let before_len = index.len();
        let before_live = index.live_len();
        let name = u16s("new.txt");
        let unknown = RawEntry {
            parent_frn: full(999),
            frn: full(200),
            name_utf16: &name,
            is_dir: false,
            is_reparse: false,
            is_hidden: false,
            is_system: false,
            size: 1,
            mtime: 1,
        };
        assert!(matches!(
            index.upsert_link_usn(&unknown),
            Err(IndexMutationError::UnresolvedParent { .. })
        ));

        let stale = RawEntry {
            parent_frn: stale_generation(10),
            ..unknown
        };
        assert!(matches!(
            index.upsert_link_usn(&stale),
            Err(IndexMutationError::UnresolvedParent { .. })
        ));
        assert_eq!(index.len(), before_len);
        assert_eq!(index.live_len(), before_live);
        assert!(index.entry_by_frn(full(200)).is_none());
    }

    #[test]
    fn production_directory_move_rejects_cycles_before_changing_the_row() {
        let mut index = strict_index();
        let directory = index.entry_by_frn(full(10)).expect("directory a");
        let old_parent = index.parent(directory);
        let old_name = index.name(directory).to_vec();

        assert!(matches!(
            index.rename_dir_frn_in_place(full(10), &u16s("moved"), full(20)),
            Err(IndexMutationError::ParentCycle { .. })
        ));
        assert_eq!(index.parent(directory), old_parent);
        assert_eq!(index.name(directory), old_name);
    }

    #[test]
    fn production_link_snapshot_rejects_duplicates_atomically() {
        let mut index = strict_index();
        let before_len = index.len();
        let before_live = index.live_len();
        let name = u16s("duplicate.txt");
        let duplicate = || RawEntry {
            parent_frn: full(10),
            frn: full(200),
            name_utf16: &name,
            is_dir: false,
            is_reparse: false,
            is_hidden: false,
            is_system: false,
            size: 7,
            mtime: 9,
        };
        assert!(matches!(
            index.reconcile_file_links_usn(full(200), &[duplicate(), duplicate()]),
            Err(IndexMutationError::DuplicateLink { .. })
        ));
        assert_eq!(index.len(), before_len);
        assert_eq!(index.live_len(), before_live);
    }

    #[test]
    fn production_batch_boundary_rejects_a_live_child_of_a_dead_parent() {
        let mut index = strict_index();
        let parent = index.entry_by_frn(full(10)).expect("directory a");
        index.tombstone_id(parent);
        assert!(matches!(
            index.merge_new_into_permutations(index.len() as EntryId),
            Err(IndexMutationError::InvalidTopology { .. })
        ));
    }

    /// Rejecting a batch is a message to the caller, not a licence to leave the index half-merged.
    /// A short `perm_name` makes the name order omit live rows, and an unbumped generation makes every derived cache keep answering for an index that no longer exists — both of them for the tens of seconds a rescan takes.
    /// `snapshot.rs` refuses to *load* an incomplete permutation; the live index must never hold one either.
    #[test]
    fn a_rejected_batch_boundary_still_leaves_one_complete_permutation() {
        let mut index = strict_index();
        let generation = index.content_generation();
        let first_new = index.len() as EntryId;

        let name = u16s("appended.txt");
        index
            .upsert_link_usn(&RawEntry {
                parent_frn: full(20),
                frn: full(200),
                name_utf16: &name,
                is_dir: false,
                is_reparse: false,
                is_hidden: false,
                is_system: false,
                size: 4,
                mtime: 5,
            })
            .expect("the fixture parent is exact");
        let directory = index.entry_by_frn(full(20)).expect("directory b");
        index.tombstone_id(directory);

        assert!(matches!(
            index.merge_new_into_permutations(first_new),
            Err(IndexMutationError::InvalidTopology { .. })
        ));

        let permutation = index.name_permutation();
        assert_eq!(
            permutation.len(),
            index.len(),
            "every appended row reached the name permutation"
        );
        let mut seen: Vec<EntryId> = permutation.to_vec();
        seen.sort_unstable();
        assert_eq!(seen, (0..index.len() as EntryId).collect::<Vec<_>>());
        for pair in permutation.windows(2) {
            assert!(index.cmp_by(SortKey::Name, pair[0], pair[1]).is_lt());
        }
        assert_eq!(
            index.content_generation(),
            generation + 1,
            "derived caches must be told the rows changed"
        );
    }

    #[test]
    fn link_mutations_preserve_siblings_and_object_updates_reach_all_links() {
        let mut idx = build_hardlink_sample();
        let object = Frn((1u64 << 48) | 0x64);
        let parent_a = Frn((1u64 << 48) | 0x0A);
        let parent_b = Frn((1u64 << 48) | 0x14);
        let updated_mtime =
            crate::query::dates::FILETIME_UNIX_EPOCH + 77 * crate::query::dates::TICKS_PER_SECOND;

        let first_new = idx.len() as u32;
        let refreshed_name = u16s("shared.txt");
        let refreshed = RawEntry {
            parent_frn: parent_a,
            frn: object,
            name_utf16: &refreshed_name,
            is_dir: false,
            is_reparse: false,
            is_hidden: false,
            is_system: false,
            size: 99,
            mtime: 9,
        };
        idx.upsert_link_usn(&refreshed)
            .expect("fixture parent is exact");
        idx.merge_new_into_permutations(first_new)
            .expect("fixture topology remains valid");
        assert_eq!(idx.entries_by_frn(object).count(), 2);
        assert!(
            idx.entry_by_link(object, parent_b, &u16s("alias.txt"))
                .is_some(),
            "refreshing one link must retain its sibling"
        );

        idx.update_stat_frn(object, 1234, updated_mtime).unwrap();
        idx.update_object_attrs_frn(object, false, true, false)
            .unwrap();
        for id in idx.entries_by_frn(object) {
            assert_eq!(idx.size(id), 1234);
            assert_eq!(idx.mtime(id), updated_mtime);
            assert!(idx.is_excluded(id));
        }

        assert!(
            idx.delete_link_frn(object, parent_a, &refreshed_name)
                .is_some()
        );
        let remaining: Vec<_> = idx.entries_by_frn(object).collect();
        assert_eq!(remaining.len(), 1);
        assert_eq!(idx.name(remaining[0]), b"alias.txt");

        idx.delete_frn(object).unwrap();
        assert_eq!(idx.entries_by_frn(object).count(), 0);
    }

    #[test]
    fn record_reuse_retires_every_link_of_the_old_sequence() {
        let mut idx = build_hardlink_sample();
        let old = Frn((1u64 << 48) | 0x64);
        assert_eq!(idx.entries_by_frn(old).count(), 2);

        let name = u16s("reused.txt");
        let new = RawEntry {
            parent_frn: Frn((1u64 << 48) | 0x0A),
            frn: Frn((2u64 << 48) | 0x64),
            name_utf16: &name,
            is_dir: false,
            is_reparse: false,
            is_hidden: false,
            is_system: false,
            size: 1,
            mtime: 1,
        };
        idx.upsert_link_usn(&new).expect("fixture parent is exact");

        assert_eq!(idx.entries_by_frn(old).count(), 0);
        assert_eq!(idx.entries_by_frn(new.frn).count(), 1);
    }

    #[test]
    fn complete_link_snapshot_is_reconciled_by_exact_parent_and_name() {
        let mut idx = build_hardlink_sample();
        let object = Frn((1u64 << 48) | 0x64);
        let parent_a = Frn((1u64 << 48) | 0x0A);
        let parent_b = Frn((1u64 << 48) | 0x14);
        let shared = u16s("shared.txt");
        let third = u16s("third.txt");
        let retained_before = idx
            .entry_by_link(object, parent_a, &shared)
            .expect("existing link");
        let metadata_time =
            crate::query::dates::FILETIME_UNIX_EPOCH + 9 * crate::query::dates::TICKS_PER_SECOND;
        let desired = [
            RawEntry {
                parent_frn: parent_a,
                frn: object,
                name_utf16: &shared,
                is_dir: false,
                is_reparse: false,
                is_hidden: false,
                is_system: false,
                size: 500,
                mtime: metadata_time,
            },
            RawEntry {
                parent_frn: parent_b,
                frn: object,
                name_utf16: &third,
                is_dir: false,
                is_reparse: false,
                is_hidden: false,
                is_system: false,
                size: 500,
                mtime: metadata_time,
            },
        ];

        let first_new = idx.len() as u32;
        let changed = idx
            .reconcile_file_links_usn(object, &desired)
            .expect("fixture snapshot is complete");
        idx.merge_new_into_permutations(first_new)
            .expect("fixture topology remains valid");
        assert_eq!(
            changed,
            LinkReconcileStats {
                added: 1,
                removed: 1,
                retained: 1,
                metadata_changed: true,
            }
        );
        assert_eq!(
            idx.entry_by_link(object, parent_a, &shared),
            Some(retained_before),
            "an unchanged link keeps its EntryId"
        );
        assert!(
            idx.entry_by_link(object, parent_b, &u16s("alias.txt"))
                .is_none()
        );
        assert!(
            idx.entry_by_link(object, parent_b, &third).is_some(),
            "the authoritative new link is appended"
        );
        for id in idx.entries_by_frn(object) {
            assert_eq!((idx.size(id), idx.mtime(id)), (500, metadata_time));
        }
    }

    #[test]
    fn rename_is_tombstone_plus_new_entry() {
        let mut idx = build_sample();
        let old = idx.entry_by_record(100).unwrap();
        let first_new = idx.len() as u32;
        let renamed = u16s("renamed.txt");
        let mut e = raw(100, 50, &renamed, false, 10, 300);
        e.frn = idx.frn(old);
        let new_id = idx.upsert_synthetic(&e);
        idx.merge_new_into_permutations(first_new)
            .expect("fixture topology remains valid");
        assert!(!idx.is_live(old));
        assert!(idx.is_live(new_id));
        assert_eq!(idx.entry_by_record(100), Some(new_id));
        assert_eq!(idx.name(new_id), b"renamed.txt");
        let pos = idx
            .name_permutation()
            .iter()
            .position(|&i| i == new_id)
            .unwrap();
        let perm = idx.name_permutation();
        if pos > 0 {
            assert!(idx.lower_name(perm[pos - 1]) <= idx.lower_name(new_id));
        }
        if pos + 1 < perm.len() {
            assert!(idx.lower_name(new_id) <= idx.lower_name(perm[pos + 1]));
        }
    }

    #[test]
    fn delete_and_reparent() {
        let mut idx = build_sample();
        let big = idx.entry_by_record(60).unwrap();
        idx.reparent_synthetic(60, 50);
        let docs = idx.entry_by_record(50).unwrap();
        assert_eq!(idx.parent(big), docs);

        idx.delete(60);
        assert!(!idx.is_live(big));
        assert_eq!(idx.entry_by_record(60), None);
        assert!(idx.tombstone_ratio() > 0.0);
    }

    #[test]
    fn usn_insert_and_moves_track_exclusion() {
        let sysdir = u16s("sysdir");
        let normal = u16s("docs");
        let mut b = VolumeIndexBuilder::new_synthetic("C:", 5);
        b.push(raw_attr(10, 5, &sysdir, true, false, true));
        b.push(raw_attr(20, 5, &normal, true, false, false));
        let mut idx = b.finish();

        let name = u16s("payload.tmp");
        let first_new = idx.len() as u32;
        let id = idx.upsert_synthetic(&raw_attr(30, 10, &name, false, false, false));
        idx.merge_new_into_permutations(first_new)
            .expect("fixture topology remains valid");
        assert!(idx.is_excluded(id));

        idx.reparent_synthetic(30, 20);
        assert!(!idx.is_excluded(id));

        idx.update_attrs(30, true, false);
        assert!(idx.is_excluded(id));
    }

    /// `perm_name` must stay a sorted permutation of every entry id.
    fn assert_perm_name_sorted(idx: &VolumeIndex) {
        let perm = idx.name_permutation();
        assert_eq!(perm.len(), idx.len(), "perm_name must cover every entry");
        let mut seen: Vec<EntryId> = perm.to_vec();
        seen.sort_unstable();
        assert_eq!(seen, (0..idx.len() as u32).collect::<Vec<_>>());
        for w in perm.windows(2) {
            assert!(
                idx.cmp_by(SortKey::Name, w[0], w[1]).is_lt(),
                "perm_name out of order at {w:?}"
            );
        }
    }

    #[test]
    fn rename_dir_in_place_keeps_permutation_sorted() {
        let mut b = VolumeIndexBuilder::new_synthetic("C:", 5);
        let (alpha, mike, zulu, child) = (u16s("alpha"), u16s("mike"), u16s("zulu"), u16s("a.txt"));
        b.push(raw(10, 5, &alpha, true, 0, 1));
        b.push(raw(20, 5, &mike, true, 0, 2));
        b.push(raw(30, 5, &zulu, true, 0, 3));
        b.push(raw(11, 10, &child, false, 1, 4));
        let mut idx = b.finish();
        let dir = idx.entry_by_record(10).unwrap();

        let zz = u16s("zz_renamed");
        assert_eq!(idx.rename_dir_synthetic_in_place(10, &zz, 5), Some(dir));
        assert_eq!(idx.name(dir), b"zz_renamed");
        assert_perm_name_sorted(&idx);
        let first = u16s("0_first");
        assert_eq!(idx.rename_dir_synthetic_in_place(10, &first, 5), Some(dir));
        assert_perm_name_sorted(&idx);

        assert_eq!(idx.entry_by_record(10), Some(dir));
        assert_eq!(idx.len(), 5);
        assert_eq!(idx.live_len(), 5);
        let c = idx.entry_by_record(11).unwrap();
        let mut p = Vec::new();
        idx.append_path(c, &mut p).unwrap();
        assert_eq!(p, b"C:\\0_first\\a.txt");
    }

    #[test]
    fn mutations_on_unknown_records_are_safe_noops() {
        let mut idx = build_sample();
        let generation = idx.content_generation();
        let perm_before = idx.name_permutation().to_vec();
        let ghost = u16s("ghost");
        assert_eq!(idx.rename_dir_synthetic_in_place(9999, &ghost, 5), None);
        assert_eq!(idx.delete(9999), None);
        assert_eq!(idx.update_stat(9999, 1, 1), None);
        assert_eq!(idx.update_attrs(9999, true, true), None);
        assert_eq!(idx.reparent_synthetic(9999, 5), None);
        assert_eq!(idx.len(), 4);
        assert_eq!(idx.live_len(), 4);
        assert_eq!(idx.name_permutation(), perm_before.as_slice());
        assert_eq!(idx.content_generation(), generation);
    }

    #[test]
    fn rename_dir_with_itself_as_parent_keeps_current_parent() {
        let mut b = VolumeIndexBuilder::new_synthetic("C:", 5);
        let (top, sub) = (u16s("top"), u16s("sub"));
        b.push(raw(10, 5, &top, true, 0, 1));
        b.push(raw(20, 10, &sub, true, 0, 2));
        let mut idx = b.finish();
        let top_id = idx.entry_by_record(10).unwrap();
        let sub_id = idx.entry_by_record(20).unwrap();

        let renamed = u16s("renamed");
        assert_eq!(
            idx.rename_dir_synthetic_in_place(20, &renamed, 20),
            Some(sub_id)
        );
        assert_eq!(idx.parent(sub_id), top_id);
        let mut p = Vec::new();
        idx.append_path(sub_id, &mut p).unwrap();
        assert_eq!(p, b"C:\\top\\renamed");
        assert_perm_name_sorted(&idx);

        let renamed2 = u16s("renamed2");
        assert_eq!(
            idx.rename_dir_synthetic_in_place(20, &renamed2, 424_242),
            Some(sub_id)
        );
        assert_eq!(idx.parent(sub_id), VolumeIndex::ROOT);
    }

    #[test]
    fn reparent_to_self_keeps_current_parent() {
        let mut idx = build_sample();
        let docs = idx.entry_by_record(50).unwrap();
        let before = idx.parent(docs);
        assert_eq!(idx.reparent_synthetic(50, 50), Some(docs));
        assert_eq!(idx.parent(docs), before);
    }

    #[test]
    fn update_attrs_recomputes_excluded_from_own_and_inherited_bits() {
        let mut b = VolumeIndexBuilder::new_synthetic("C:", 5);
        let (sysdir, plain, f, g) = (u16s("sysdir"), u16s("plain"), u16s("f.txt"), u16s("g.txt"));
        b.push(raw_attr(10, 5, &sysdir, true, false, true));
        b.push(raw_attr(20, 5, &plain, true, false, false));
        b.push(raw_attr(30, 20, &f, false, false, false));
        b.push(raw_attr(40, 20, &g, false, false, false));
        let mut idx = b.finish();
        let f_id = idx.entry_by_record(30).unwrap();
        let g_id = idx.entry_by_record(40).unwrap();
        assert!(!idx.is_excluded(f_id));

        idx.update_attrs(30, true, false).unwrap();
        assert!(idx.is_excluded(f_id));
        idx.update_attrs(30, false, false).unwrap();
        assert!(!idx.is_excluded(f_id));

        idx.reparent_synthetic(30, 10).unwrap();
        assert!(idx.is_excluded(f_id));
        idx.update_attrs(30, false, false).unwrap();
        assert!(idx.is_excluded(f_id));

        let plain_id = idx.entry_by_record(20).unwrap();
        idx.update_attrs(20, true, false).unwrap();
        assert!(idx.is_excluded(plain_id));
        idx.merge_new_into_permutations(idx.len() as u32)
            .expect("fixture topology remains valid");
        assert!(idx.is_excluded(g_id));

        let h = u16s("h.txt");
        let first_new = idx.len() as u32;
        let h_id = idx.upsert_synthetic(&raw_attr(50, 20, &h, false, false, false));
        idx.merge_new_into_permutations(first_new)
            .expect("fixture topology remains valid");
        assert!(idx.is_excluded(h_id));

        idx.update_attrs(20, false, false).unwrap();
        idx.merge_new_into_permutations(idx.len() as u32)
            .expect("fixture topology remains valid");
        assert!(!idx.is_excluded(g_id));
        assert!(!idx.is_excluded(h_id));
    }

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

    /// Random create/rename/delete/stat batches through the in-place merge:
    /// every permutation stays a complete permutation, `perm_name` stays strictly sorted (names are never mutated in place), and every record resolves per a side model — both mid-batch (tail scan) and after the merge (sorted lookup).
    #[test]
    fn random_batches_keep_permutations_canonical_and_lookups_model_true() {
        use std::collections::HashMap;
        let mut rng = Rng(0x5EED_CAFE_D00D);
        let mut idx = build_sample();
        let mut model: HashMap<u64, Option<Vec<u8>>> = HashMap::new();
        for record in [50u64, 60, 100] {
            let id = idx.entry_by_record(record).unwrap();
            model.insert(record, Some(idx.name(id).to_vec()));
        }
        let check = |idx: &VolumeIndex, record: u64, expect: &Option<Vec<u8>>| match (
            idx.entry_by_record(record),
            expect,
        ) {
            (Some(id), Some(name)) => assert_eq!(idx.name(id), &name[..]),
            (None, None) => {}
            (got, want) => panic!("record {record}: got {got:?}, want live={}", want.is_some()),
        };

        for _ in 0..100 {
            let first_new = idx.len() as u32;
            for _ in 0..=(rng.next() % 8) {
                let record = 100 + rng.next() % 30;
                match rng.next() % 4 {
                    0 | 1 => {
                        let name = format!("n{}_{}.txt", record, rng.next() % 100);
                        let units = u16s(&name);
                        idx.upsert_synthetic(&raw(
                            record,
                            50,
                            &units,
                            false,
                            rng.next() % 1000,
                            (rng.next() % 1000) as i64,
                        ));
                        model.insert(record, Some(name.into_bytes()));
                    }
                    2 => {
                        idx.delete(record);
                        model.insert(record, None);
                    }
                    _ => {
                        let size = if rng.next().is_multiple_of(8) {
                            (4u64 << 30) + rng.next() % 1000
                        } else {
                            rng.next() % 5000
                        };
                        idx.update_stat(record, size, (rng.next() % 5000) as i64);
                    }
                }
                if let Some(expect) = model.get(&record) {
                    check(&idx, record, expect);
                }
            }
            idx.merge_new_into_permutations(first_new)
                .expect("fixture topology remains valid");
            let mut seen: Vec<EntryId> = idx.name_permutation().to_vec();
            seen.sort_unstable();
            assert_eq!(seen, (0..idx.len() as u32).collect::<Vec<_>>());
            assert_perm_name_sorted(&idx);
            for (record, expect) in &model {
                check(&idx, *record, expect);
            }
        }
    }

    /// `name()` must return the exact WTF-8 input bytes through every write path and a snapshot roundtrip — the fold-overflow layout (originals stored only where they differ) must be invisible to readers.
    #[test]
    fn names_roundtrip_byte_exact_through_fold_overflow_layout() {
        let cases: &[&str] = &[
            "lowercase.txt",
            "File.TXT",
            "ALLCAPS",
            "日本語ファイル.txt",
            "ΣΟΦΟΣ.doc",
            "İstanbul.log",
            "Mixed日本語Name.TXT",
            "𠮷野家🦀.txt",
        ];
        let mut b = VolumeIndexBuilder::new_synthetic("C:", 5);
        for (i, name) in cases.iter().enumerate() {
            let units = u16s(name);
            b.push(raw(100 + i as u64, 5, &units, false, 1, 1));
        }
        let mut idx = b.finish();
        let first_new = idx.len() as u32;
        idx.upsert_synthetic(&raw(900, 5, &[0x0041, 0xD800, 0x0042], false, 1, 1));
        idx.merge_new_into_permutations(first_new)
            .expect("fixture topology remains valid");
        let check = |idx: &VolumeIndex| {
            for (i, name) in cases.iter().enumerate() {
                let id = idx.entry_by_record(100 + i as u64).unwrap();
                assert_eq!(idx.name(id), name.as_bytes(), "{name}");
                assert_eq!(idx.name(id).len(), idx.lower_name(id).len(), "{name}");
            }
            let id = idx.entry_by_record(900).unwrap();
            let mut units = Vec::new();
            crate::wtf8::wtf8_to_utf16(idx.name(id), &mut units)
                .expect("encoded name is valid WTF-8");
            assert_eq!(units, vec![0x0041, 0xD800, 0x0042]);
        };
        check(&idx);

        let mut buf = Vec::new();
        idx.write_snapshot(&mut buf, 1, 1).unwrap();
        let (loaded, _, _) = VolumeIndex::read_snapshot(&mut buf.as_slice()).unwrap();
        check(&loaded);
    }

    /// `dedup_orig` (ADR-0033 Lever 1) stores each distinct original once: a volume full of repeated capitalized names keeps a single `orig_pool` copy of each, while every entry's `name()` still reads back its exact original bytes and fold-identical names own no copy at all.
    #[test]
    fn dedup_orig_stores_each_original_once() {
        let mut b = VolumeIndexBuilder::new_synthetic("C:", 5);
        let names = [
            "README",
            "README",
            "README",
            "Makefile",
            "Makefile",
            "notes.txt",
            "data.bin",
        ];
        for (i, name) in names.iter().enumerate() {
            let units = u16s(name);
            b.push(raw(100 + i as u64, 5, &units, false, 1, 1));
        }
        let idx = b.finish();

        for (i, name) in names.iter().enumerate() {
            let id = idx.entry_by_record(100 + i as u64).unwrap();
            assert_eq!(idx.name(id), name.as_bytes(), "{name}");
        }
        assert_eq!(idx.orig_pool.len(), 16);
    }

    /// In-place dir renames cross the fold-identity boundary in both directions: gaining an original copy and dropping back to the shared folded bytes.
    #[test]
    fn dir_rename_crosses_fold_identity_both_ways() {
        let mut b = VolumeIndexBuilder::new_synthetic("C:", 5);
        let plain = u16s("plain");
        b.push(raw(10, 5, &plain, true, 0, 1));
        let mut idx = b.finish();
        let id = idx.entry_by_record(10).unwrap();
        assert_eq!(idx.name(id), b"plain");
        assert_eq!(idx.lower_name(id), b"plain");

        let upper = u16s("Upper");
        idx.rename_dir_synthetic_in_place(10, &upper, 5).unwrap();
        idx.merge_new_into_permutations(idx.len() as u32)
            .expect("fixture topology remains valid");
        assert_eq!(idx.name(id), b"Upper");
        assert_eq!(idx.lower_name(id), b"upper");

        let back = u16s("back_to_lower");
        idx.rename_dir_synthetic_in_place(10, &back, 5).unwrap();
        idx.merge_new_into_permutations(idx.len() as u32)
            .expect("fixture topology remains valid");
        assert_eq!(idx.name(id), b"back_to_lower");
        assert_eq!(idx.lower_name(id), b"back_to_lower");
        assert_perm_name_sorted(&idx);
    }

    /// Sizes round-trip across the u32 column + overflow map in both directions (grow past the sentinel, shrink back under it).
    #[test]
    fn size_overflow_roundtrips_through_updates() {
        let mut idx = build_sample();
        let first_new = idx.len() as u32;
        let name = u16s("huge.vhdx");
        let id = idx.upsert_synthetic(&raw(900, 50, &name, false, (6u64 << 30) + 7, 1));
        idx.merge_new_into_permutations(first_new)
            .expect("fixture topology remains valid");
        assert_eq!(idx.size(id), (6u64 << 30) + 7);

        idx.update_stat(900, 1234, 2).unwrap();
        assert_eq!(idx.size(id), 1234);

        idx.update_stat(900, u32::MAX as u64, 3).unwrap();
        assert_eq!(idx.size(id), u32::MAX as u64);
        idx.update_stat(900, u64::MAX, 4).unwrap();
        assert_eq!(idx.size(id), u64::MAX);
    }

    /// `dead_name_bytes` follows the reclaimable original-spelling copies a rebuild drops (ADR-0032): folded bytes are shared in the dictionary, so only a non-fold-identical entry ("Note.TXT") owns reclaimable bytes —
    /// the all-lowercase names own none.
    /// Snapshot restore recomputes the tombstone share (rename gaps are a lost lower bound).
    #[test]
    fn dead_name_bytes_tracks_pool_garbage() {
        let owned = |idx: &VolumeIndex, record: u64| {
            let id = idx.entry_by_record(record).unwrap();
            if idx.name(id) == idx.lower_name(id) {
                0
            } else {
                idx.name(id).len() as u64
            }
        };
        let mut idx = build_sample();
        assert_eq!(idx.stats("C:").dead_name_bytes, 0);

        let note = owned(&idx, 100);
        assert_eq!(note, 8);
        let first_new = idx.len() as u32;
        let renamed = u16s("renamed.txt");
        idx.upsert_synthetic(&raw(100, 50, &renamed, false, 1, 1));
        idx.merge_new_into_permutations(first_new)
            .expect("fixture topology remains valid");
        assert_eq!(idx.stats("C:").dead_name_bytes, note);

        let big = owned(&idx, 60);
        assert_eq!(big, 0);
        idx.delete(60);
        assert_eq!(idx.stats("C:").dead_name_bytes, note + big);

        let docs = owned(&idx, 50);
        let dir2 = u16s("docs2");
        idx.rename_dir_synthetic_in_place(50, &dir2, 5);
        let s = idx.stats("C:");
        assert_eq!(s.dead_name_bytes, note + big + docs);
        assert!(s.pool_garbage_ratio > 0.0);

        let mut buf = Vec::new();
        idx.write_snapshot(&mut buf, 1, 1).unwrap();
        let (loaded, _, _) = VolumeIndex::read_snapshot(&mut buf.as_slice()).unwrap();
        assert_eq!(loaded.stats("C:").dead_name_bytes, note + big);
    }

    #[test]
    fn no_op_batches_keep_content_generation_monotonic() {
        let mut idx = build_sample();
        let g0 = idx.content_generation();
        let s0 = idx.structural_generation();
        let perm_before = idx.name_permutation().to_vec();

        idx.merge_new_into_permutations(idx.len() as u32)
            .expect("fixture topology remains valid");
        assert_eq!(idx.content_generation(), g0 + 1);
        assert_eq!(idx.name_permutation(), perm_before.as_slice());

        idx.delete(60);
        idx.merge_new_into_permutations(idx.len() as u32)
            .expect("fixture topology remains valid");
        assert_eq!(idx.content_generation(), g0 + 2);
        assert_eq!(idx.name_permutation(), perm_before.as_slice());

        idx.update_stat(100, 1, 1).unwrap();
        idx.update_attrs(100, true, false).unwrap();
        assert_eq!(idx.content_generation(), g0 + 2);
        assert_eq!(idx.structural_generation(), s0);
    }
}
