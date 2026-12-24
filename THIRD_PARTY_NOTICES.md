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

## find-my-files

`index/vendor/` holds three crates of https://github.com/P4suta/find-my-files (commit af68904a4a2a280f27865d8a45265f1036ea57de), modified, and `winarchy-index.exe` is built with them. Copyright 2026 find-my-files contributors. Licensed under the Apache License 2.0: the full text is in `index/vendor/LICENSE` and the changes are listed in `index/vendor/CHANGES.md`.

## Archive formats

The archive engine in `archive/` is built with [rars](https://github.com/bitplane/rars) 0.13.6 (Apache License 2.0; it reads RAR archives and uses none of the unRAR source) and [sevenz-rust2](https://github.com/hasenbanck/sevenz-rust2) 0.30.0 (Apache License 2.0). The full license text is in `index/vendor/LICENSE`.
