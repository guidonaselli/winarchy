# Third-party notices

## nickel-uwu

Parts of `uwphost/src/` are ported from nickel-uwu, crate of https://github.com/shortontech/nickel (commit 298f87a). Each ported file says so in its first line.

MIT License

Copyright (c) 2026 Steven Horton

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## PixelPerch

`shell/src/zone.rs` follows the approach of `src/calendar/zone.rs` in https://github.com/Rover1218/PixelPerch.

MIT License

Copyright (c) 2026 Rover1218

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## find-my-files

`index/vendor/` holds three crates of https://github.com/P4suta/find-my-files (commit af68904a4a2a280f27865d8a45265f1036ea57de), modified, and `winarchy-index.exe` is built with them. Copyright 2026 find-my-files contributors. Licensed under the Apache License 2.0: the full text is in `index/vendor/LICENSE` and the changes are listed in `index/vendor/CHANGES.md`.

## Archive formats

The archive engine in `archive/` is built with [rars](https://github.com/bitplane/rars) 0.13.6 (Apache License 2.0; it reads RAR archives and uses none of the unRAR source) and [sevenz-rust2](https://github.com/hasenbanck/sevenz-rust2) 0.30.0 (Apache License 2.0). The full license text is in `index/vendor/LICENSE`.

It also uses, unmodified, [lzma-rust2](https://github.com/hasenbanck/lzma-rust2) (Apache License 2.0), [zip](https://github.com/zip-rs/zip2) and [deflate64](https://github.com/anatawa12/deflate64-rs) (MIT), [tar](https://github.com/composefs/tar-rs), [flate2](https://github.com/rust-lang/flate2-rs), [bzip2](https://github.com/trifectatechfoundation/bzip2-rs), [crc32fast](https://github.com/srijs/rust-crc32fast) and [rayon](https://github.com/rayon-rs/rayon) (MIT or Apache License 2.0), [zlib-rs](https://github.com/trifectatechfoundation/zlib-rs) (Zlib), [libbz2-rs-sys](https://github.com/trifectatechfoundation/libbzip2-rs) (bzip2 1.0.6 license), [zstd](https://github.com/gyscos/zstd-rs) with Zstandard, Copyright (c) Meta Platforms, Inc. and affiliates (BSD 3-Clause), and [ppmd-rust](https://github.com/hasenbanck/ppmd-rust) (CC0 or MIT-0). Exact versions are in `archive/Cargo.lock`.
