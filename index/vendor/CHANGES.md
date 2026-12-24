# Vendored: find-my-files

Source: https://github.com/P4suta/find-my-files at `af68904a4a2a280f27865d8a45265f1036ea57de`, Apache-2.0 (`LICENSE`).
Only `fmf-contract`, `fmf-core` and `fmf-runtime` are here. Benches, binaries, the FFI layer, the service, the UI and the Kani/Verus proofs were left out.

## Changes
1. `fmf-runtime/src/usn/session.rs`: files are opened by ID without following reparse points; hard links are read again if they change meanwhile, with a fallback that reads them from an open handle; the journal reader rests 400 ms once it has caught up.
2. `fmf-core/src/usn/{records,reasons}.rs`: a change to a named stream refreshes size and date.
3. `fmf-runtime/src/index/mutate.rs`: every batch is validated before it is applied, with a randomized test.
4. `QueryOptions.limit`: a query can stop at the first N rows in order, and `SearchResult.complete` says whether there were more.
5. `fmf-runtime/src/engine/results.rs`: `live_page` skips rows deleted after the search.
6. `fmf-runtime/src/index/core.rs`: `mtime_secs` accessor.
7. `fmf-runtime/src/engine/search.rs`: `query_ast` takes the terms already parsed, so typed text is never read as query syntax.
8. `fmf-runtime/src/engine/worker.rs`: a batch planned while the service stops is dropped, not applied with the metadata it could not read.
9. The golden test data was moved to `tests/golden`.
10. `fmf-core/src/ondisk/ntfs.rs`: two redundant `get()` calls removed, which clippy 1.100 rejects.
11. `fmf-runtime/src/usn/apply.rs`: a batch places folders first, where the journal says or else where the disk has them, and tries again while any of them advances; one with a move still ahead waits under the root, folder deletes come last, and a file seen ahead of its folder waits for it. Before, a busy volume refused the batch and was read whole again, over and over. The log now says why a batch is refused. A randomized test compares the index with the volume at the end of 4,000 histories.
12. `fmf-runtime/src/index/builder.rs`: a folder whose parent the first read never saw is kept under the root with its contents; it used to be dropped with everything inside.
13. `fmf-runtime/tests/live_volume.rs`: the real engine follows a busy throwaway volume and must end up equal to the disk.
14. `fmf-runtime/src/query/exec.rs`, `engine/{search,volume}.rs`: a limited query by size or date leaves behind the live rows whose name passed, and the next query it contains reads only those instead of sweeping every name again. A randomized test compares both ways.
15. `fmf-runtime/src/query/matchers.rs`: neighbours in the same folder share its path instead of building it again.
16. `fmf-runtime/src/index/core.rs`: the folder topology survives any number of changes between two searches and grows in place; it used to be copied (22 MB with 5 million files) or rebuilt.
