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
