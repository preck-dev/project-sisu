<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Rust swaps: what is left that is not Rust

Issue #1244, 24 December 2026, on `dev` at `f98ef73d20`. The JavaScript engine has [a plan of its own](boa-swap.md). This page is about the other C, C++ and assembly in a published build: who uses it, what a page can reach in it, what could replace it, and in which order. Nothing is swapped here.

A new crate of this kind cannot come in unseen: the `Dependencies` check compares the programs with the list [`etc/ci/native_code.txt`](../../etc/ci/native_code.txt) ([checks.md](../checks.md#dependencies)).

## In short

| Part | Input from the web | Goes with SpiderMonkey? | Recommendation | Work |
| --- | --- | --- | --- | --- |
| [zlib](#zlib) | Yes: fonts | In part | **Done** (#1251), except in ANGLE's Windows DLL | Done |
| [Zstandard](#zstandard) | Yes: every answer from the network | No | **Done** (#1514) | Done |
| [Font check](#the-font-check) (OTS) | Yes: fonts of pages | No | After Windows draws the fonts of pages with Skrifa | 1 to 2 days, and that step first |
| [ANGLE](#angle) | Yes: WebGL shaders and drawing | No | Keep for now; the largest part after the engine | Not estimated |
| [SQLite](#sqlite) | Yes: what pages store | No | Keep; look again when Turso can change tables `WITHOUT ROWID` | 2 to 3 days then |
| [AWS-LC](#aws-lc-https) | Yes: every HTTPS connection | No | Keep, until a replacement has been audited | 1 day then |
| [jemalloc](#jemalloc) | No code reads input | No | Keep; it is in no program that is published today | Under half a day |
| [`psm`, `stacker`, Wasmtime](#what-comes-with-boa) | No code reads input | No: they come with Boa (`psm` is also in the window and `servoshell` on Linux) | Keep | None |
| [GLSL Optimizer](#glsl-optimizer-not-in-a-build) | No | No | Nothing to do: it is not in the programs | None |

**The work** is in days as this team has worked so far, from the first pull request to the merge of the last. HarfBuzz took 1 day (#53, #70), FreeType under 3 (#52 to #108), and zlib had its pull request and measurements within a day (#1251). ANGLE has no figure because nothing of its kind has been done here.

**Where the code runs** decides how much a fault in it is worth. The network, storage, HTTPS and the drawing side of WebGL are in the first process, which has the user's rights. The font check and the translation of shaders are in the process of the page, when pages have processes of their own; the browser window still runs everything in one ([limitations](../limitations.md#security)). So Zstandard comes before the font check.

**With SpiderMonkey go** `mozjs_sys` (ICU, Irregexp, LZ4 and the rest of its source tree) and seven crates of Rust that give it a C interface. Nothing else on this page does. The build on Boa has three small crates of its own instead.

## zlib

- **Used by:** the font check (tables of WOFF fonts), SpiderMonkey (the script sources that it keeps in memory) and ANGLE (its cache of programs). The compression of the network and of `CompressionStream` is Rust already (`flate2` with `miniz_oxide`).
- **A page reaches** the unpacking, with a WOFF font.
- **Replacement:** zlib-rs. Since #1251 it is under the font check and SpiderMonkey. ANGLE's Windows DLL keeps the C zlib, because ANGLE's build links it with the C compiler; it goes with ANGLE.

## Zstandard

**Swapped with #1514:** `mzstd` 0.2.19 unpacks, through the adapter `components/net/zstd_reader.rs`, and the C library is in no published build. What came of it is [below](#after-the-swap); the rest of this section is the comparison that led to it.

- **Used by:** the network only (`components/net/decoder.rs`), to unpack an answer with `Content-Encoding: zstd`. The C library was C with one file of assembly, about 59,000 lines, and we used it only to unpack.
- **A page reaches** all of the unpacking, from any server, in the first process.
- **More than HTTP allows:** with the C library the browser took windows of up to 128 MiB, the default of `async-compression`. [RFC 9659](https://www.rfc-editor.org/rfc/rfc9659) limits them to 8 MiB for HTTP, and the adapter does too.

Four decoders in Rust, as of 24 December 2026:

| Candidate | State | `unsafe` in the crate | Security notices (RustSec) |
| --- | --- | --- | --- |
| [`mzstd`](https://github.com/M-Compressors/mzstd) 0.2.19 | Since October 2026, mostly by one author. MIT or Apache 2.0. Tests against the C library, daily fuzzing, some proofs in Lean | None (`forbid`); crates under it (`fearless_simd`, `borrowed-buf`) have some | None |
| [`zrip`](https://github.com/paddor/zrip) 0.8.38 | Since June 2026, nearly all by one author. MIT. Tests against the C library, 21 fuzz targets | None (`forbid`); `fearless_simd` under it has some, and can be left out for less speed | None |
| [`ruzstd`](https://github.com/KillingSpark/zstd-rs) 0.9.1 | Since 2019, several authors, by far the most downloaded; Rust's standard library uses it for debug symbols. MIT. Leaves the comparison of the checksum to its caller | About 40 places | Two, both mended: a read out of bounds (RUSTSEC-2024-0400) and memory without limit (RUSTSEC-2026-0344) |
| [`structured-zstd`](https://github.com/structured-world/structured-zstd) 0.5.0 | Since March 2026, with the history of `ruzstd` in it. Apache 2.0. Has a C interface, which we do not need | About 1,600 places, the packing included | None |

No independent audit was found for any of them. The tests and proofs are what the projects say of themselves; the count of `unsafe` is a search through the sources for blocks, functions and `impl`s.

`async-compression`, which the browser uses, can call `mzstd` or `zrip`, but only when the whole build has `--cfg async_compression_unstable`, and it says that this may change in any release. A small adapter of our own in `components/net` is safer than such a switch.

**The trial** ([program](rust-swaps/zstd-trial/src/main.rs)) gives all four and the C library the same input, in pieces as the network does.

Two runs of 24 December 2026, on Linux machines of GitHub's. The damaged frames in the table are those of the first; the speeds are of both:

| | `mzstd` | `zrip` | `ruzstd` | `structured-zstd` |
| --- | --- | --- | --- | --- |
| Undamaged frames (seven files, six levels, pieces from 1 byte up) | All right | All right | All right | All right |
| 21.2 million damaged frames: panics | None | None | None | None |
| … takes what the C library refuses | 0 | 0 | **9,200** | 0 |
| … gives other output than the C library | 0 | 0 | **1,805** | 0 |
| … refuses what the C library takes | 30 | 144,829 | 143,024 | 144,829 |
| Slowest damaged frame, the C library and the candidate one after the other | 1.1 ms | 1.0 ms | 1.8 ms | 1.0 ms |
| Window over 8 MiB | Refused | Refused | Refused | Refused |
| Memory for a frame of ten bytes that names a window of 8 MiB | 320 KiB | 332 KiB | 328 KiB | 8.3 MiB |
| Speed, the C library being 100 (six text files, levels 3 and 19) | 73 to 100, **one file 15 and 21** | 69 to 98 | 17 to 32 | 31 to 96 |

- **Refusing more than the C library is not a fault by itself.** The library's fast path does not check that each Huffman stream ends where it should; `mzstd` says so in its tests and copies it on purpose. [RFC 8878](https://www.rfc-editor.org/rfc/rfc8878#section-4.2.2) calls such a stream faulty. The first run did not record the reasons. The second counted them on 12.2 million other damaged frames (`zstd-trial why`): `zrip` refused 84,246 that the C library takes, every one as a "corrupt Huffman stream", and `structured-zstd` refused as many, all for the end of such a stream. `mzstd` refused none of them.
- **The 30 of `mzstd`** were not looked at one by one. The shortest is a frame in a format from before Zstandard 1.0. The C library of the first run could read those; the browser's cannot, and the trial now leaves them out too. In the second run, without them, `mzstd` refused one frame of 4.8 million that the C library takes. It is in today's format, and why it was refused is not known.
- **The slow result of `mzstd`** is one file, the licence page at level 3: 776 MB a second, against 5,203 for C. The same file at level 19 gave 4,200. The second run shows the same (787 against 3,703). It is the allocator, not the decoding: see [after the swap](#after-the-swap).
- **The fuzzer** searches for new paths, which the random damage above does not. It ran once for each decoder on 25 December, for 25 minutes at most, and stops at its first find. `zrip`: 2.4 million inputs, no find. `mzstd`: no crash and no panic of its own; it stopped after 480,000 inputs at a frame that it takes and the C library refuses. `structured-zstd` stopped at the same kind of frame after 760,000. `ruzstd` gave other output than the C library after 300.
- **That find is harmless.** The frame is empty (content size 0) and ends in a block that repeats one byte zero times; shortened, it is `28 b5 2f fd a1 00 00 00 00 00 00 00 00 03 00 00 00`. The C library (1.5.7) contradicts itself on it: it refuses the frame in pieces of 1 or 5 bytes, and takes it whole, with no output.

**Recommendation:** `mzstd`. Of the four it is the closest to the C library in what it takes and in speed, so a page that works today keeps working, and it has no `unsafe` of its own. Against it: it is the youngest, and mostly one person's work. So its version is pinned, the fuzzer runs before the swap lands, and the adapter keeps the crate in one place. If `mzstd` fails there or is given up, `zrip` takes its place: it is nearly as fast, has no `unsafe` of its own either, and made no wrong answer. `ruzstd` is out for taking damaged frames and for its speed, `structured-zstd` for its `unsafe` and its memory.

### After the swap

Measured on 25 December 2026 on Linux.

**Time**, through the browser's own decoder, on `dev` without and with the swap. MB of output a second, the best run; the lowest and highest of the levels 1, 3, 9 and 19 (`zstd -q -LEVEL --check`):

| Page | Size | C library | `mzstd` | Slower by |
| --- | --- | --- | --- | --- |
| The licence page | 1.3 MB | 3,249 to 3,591 | 2,794 to 3,183 | 11 to 14% |
| `f32.wast.js` of the web platform tests | 2.1 MB | 3,684 to 4,586 | 3,146 to 3,665 | 15 to 20% |
| `pdf.worker.js` | 1.7 MB | 1,159 to 1,257 | 1,126 to 1,234 | 2 to 4% |
| These and `Cargo.lock`, one after the other | 8 MB | 2,175 to 2,689 | 2,000 to 2,508 | 7 to 8% |
| `Cargo.lock` | 358 KB | 1,512 to 1,614 | 763 to 788 | **about half** |

**The two slow cases are the allocator's doing.** A profile of each shows much of the time in the kernel, giving out fresh pages (58% for the trial's page, 35% for `Cargo.lock`). The same programs, with glibc told to keep freed memory (`GLIBC_TUNABLES=glibc.malloc.mmap_threshold=33554432:glibc.malloc.trim_threshold=134217728`), on another machine:

| Case | Memory given back as usual | Memory kept |
| --- | --- | --- |
| The trial, licence page at level 3, measured first: `mzstd` (C) | 629 (2,746) | 2,051 (2,234) |
| The browser's decoder, `Cargo.lock` at level 3 | 872 | 1,494 |

The trial's page is also not slow when it is not the first that the process measures: 1,931, against 1,973 for C. So there is nothing to mend in the decoding. `Cargo.lock` costs about 0.2 ms more for each answer on glibc. It was left so: the ways round it are to keep decoders between answers or to change the allocator's settings. The published builds are for Windows, whose allocator was not measured.

**Memory:** an answer of 9 KB that unpacks to 256 MiB raised the peak of the process by 18.8 MiB on one machine and by about 40 MiB on GitHub's runners, most likely from what the allocator keeps (`components/net/tests/zstd_memory.rs`).

**The fuzzer:** 13.5 hours and 18.66 million inputs on `mzstd` with no find, when this was written. The rest of the 24 hours is noted on the pull request of #1514.

## The font check

- **Used by:** `FontData::sanitized` (`components/shared/fonts/lib.rs`), for every font that a page loads. `fontsan` holds the OpenType Sanitiser (OTS), 16,400 lines of C++, and LZ4. WOFF2 is unpacked in Rust already (`wuff`).
- **A page reaches** all of it. OTS reads every table that it knows, but for `BASE`: `FontData::sanitized` has that one passed on unread, because only Skrifa was thought to read it.
- **What it protects:** on Linux only Rust reads the font afterwards (Skrifa, HarfRust). **On Windows the font goes to DirectWrite**, Windows' own library, for its measures and its glyphs (`components/fonts/platform/windows/font.rs`, and WebRender's rasteriser for Windows). There the check is the only thing between a page's font and that library, so it cannot simply be left out. `BASE` gets there unchecked today.

| Candidate | State | Fits? |
| --- | --- | --- |
| [`verilith-font`](https://crates.io/crates/verilith-font) 0.1.0 | One release, of 27 November 2026. Checked with a prover (Verus). By its own account it takes 245 of the 277 fonts of OTS's tests that OTS takes | No: it drops the tables of variable and colour fonts, and refuses CFF2 |
| No check, with `wuff` for WOFF and WOFF2 | `wuff` is in the build already and unpacks both | Only where Rust reads the font. Then a small check of our own is enough, for what the web platform tests want refused |

**Recommendation:** two steps. First, Windows draws the fonts **of pages** with Skrifa, as Linux does; the fonts of the system can stay with DirectWrite. That takes Windows' library out of reach of a page, which is worth more than the swap itself. Then `fontsan` goes. Chrome draws the fonts of pages with Skrifa and [still runs OTS first](https://developer.chrome.com/blog/memory-safety-fonts), so the second step needs a fuzzer on Skrifa and HarfRust with fonts that nothing has checked.

## ANGLE

- **Used by:** two things that are separate. The **translator** checks a page's WebGL shaders and rewrites them for the driver, on every system (`components/script/dom/webgl/webglshader.rs`). On Windows the **DLLs** `libEGL.dll` and `libGLESv2.dll` turn OpenGL ES into Direct3D 11, for WebGL and for the drawing of every page by WebRender.
- **A page reaches** the translator with any text it likes, and the DLLs with WebGL commands, after the [checks of the WebGL thread](process-broker.md).
- **Size:** 355,000 lines of C++ in `mozangle`, the most after SpiderMonkey and AWS-LC.

| Candidate | State | Fits? |
| --- | --- | --- |
| [Naga](https://github.com/gfx-rs/wgpu/tree/trunk/naga) as the translator | Maintained with wgpu, MIT or Apache 2.0, and in our build for WebGPU | No: it reads GLSL "440+ and Vulkan semantics only", and WebGL's shaders are GLSL ES 1.00 and 3.00. A front end for those, with WebGL's rules and the limits on array indices, would be ours to write |
| wgpu under WebGL and WebRender | wgpu is in the build for WebGPU | WebRender draws with OpenGL only. Servo has an open tracking issue for other renderers (Servo issue 37149) |
| OpenGL of the graphics driver on Windows | `surfman` can do it (without the feature `no-wgl`) | It removes our C++ and puts the makers' drivers in its place, which is worse |

**Recommendation:** keep it, and take Mozilla's and Google's security fixes at each merge. The first step, when it comes, is the translator: it is the part that reads text from pages, it is the same on every system, and WebGL's conformance tests measure it. #1216 decides on which side of the process split the translation is done, so it comes before that. The DLLs follow WebRender.

## SQLite

- **Used by:** IndexedDB, `localStorage` and `sessionStorage` (`components/storage`), the register of storage (`components/vedro`) and the disk cache (`components/net/disk_cache.rs`), which is off (`network_http_disk_cache_enabled`). SQLite 3.51.1 is built in, 266,000 lines in one file, comments included.
- **A page reaches** it through values, never through SQL: the statements are fixed and a page's keys and values are bound to them. It cannot hand in a database file.
- **A known fault:** RUSTSEC-2026-0459 (CVE-2026-119375) is on the ignore list of `deny.toml`. It needs a database and a log file that somebody else has written on the computer. Its repair is in `rusqlite` 0.41, and `sea-query-rusqlite` 0.8.0, the newest, still asks for 0.38.

[Turso](https://github.com/tursodatabase/turso) 0.9.0-pre.10 is the one candidate: Rust, MIT, very active, reads and writes SQLite's files, not at 1.0. Against what we use, by [its own list](https://github.com/tursodatabase/turso/blob/main/COMPAT.md):

| We need | Turso |
| --- | --- |
| Tables `WITHOUT ROWID` with `UPDATE` and `DELETE` (four of the six tables of IndexedDB) | **No.** Experimental, and only for inserting and reading |
| `PRAGMA encoding = 'UTF-16'` | Listed as supported |
| Log mode (WAL), `synchronous`, `cache_size` | Yes |
| `journal_size_limit`, `mmap_size` | No. Both can be left out |
| Text that is not valid Unicode | It is replaced by U+FFFD. That does not matter here: our text values are strings of Rust, and IndexedDB's are blobs |
| Memory databases for private windows, a full or a broken disk | Not tried. Our own tests in `components/vedro/sql/conformance.rs` are ready for another library |

**Recommendation:** keep SQLite. Look again when the first row has changed or at Turso's 1.0. The disk cache is a poor place for a trial: it is off, so a trial there would tell us nothing about real use. `vedro` is better, because its interface was made for more than one library (`components/vedro/backends`).

## AWS-LC: HTTPS

- **Used by:** rustls, for HTTPS and for checking certificates. **WebCrypto does not use it:** `crypto.subtle` is built on the crates of RustCrypto (`components/script_webcrypto`), so it is Rust already.
- **A page reaches** it through any server that it connects to: certificates, signatures and encrypted records, in the first process.
- **What counts here** is that the time a calculation takes says nothing about the key, and that somebody has checked it. AWS-LC has parts with machine-checked proofs, a FIPS validation and Amazon's use behind it. A language that prevents memory errors does not replace that.

| Candidate | State | Fits? |
| --- | --- | --- |
| [Graviola](https://github.com/ctz/graviola) 0.4.6 | By an author of rustls. Rust around the same proven assembly (s2n-bignum). Has all that we need for TLS, X25519 with ML-KEM-768 included. "Very new, so exercise due caution"; no audit named | The best candidate. It needs a processor with AVX2, ADX and others (about 2014 and later) and panics without, so a second library would have to stay for older ones |
| [`rustls-rustcrypto`](https://github.com/RustCrypto/rustls-rustcrypto) 0.1.0-pre.0 | "Do not use this in production" | No |
| `ring` | C and assembly too | No gain |

**Recommendation:** keep AWS-LC until Graviola has had an independent audit. The swap itself is a few lines, because rustls takes the library as a parameter (`CRYPTO_PROVIDER_CACHE` in `components/net/connector.rs`). It would remove the only use of CMake in the build.

## jemalloc

- **Used by:** `servoshell` on Linux only. `preck-shell` and everything on Windows use the system's allocator, and the Linux archive of a release holds `preck-shell` only. So **no published program has it.**
- **A page reaches** no code that reads input; the allocator matters for how hard a memory error elsewhere is to use.
- **Candidates:** the system's allocator, which needs no crate. No allocator in Rust is as well tried.

**Recommendation:** keep it while `servoshell` is a test program. Before the first Linux download, measure `servoshell` without the feature `jemalloc`, and leave it out if the difference is small.

## What comes with Boa

| Crate | What is not Rust | Why |
| --- | --- | --- |
| `psm` | One file of assembly for each processor | Reads and switches the stack. `servoshell` and the window on Linux have it without Boa too: their crash handlers write the stack trace on a stack of its own, as the stack that a signal is handled on can be too small for that (issues #1882 and #2797) |
| `stacker` | Three lines of C, on Windows only | Reads the current fibre. Boa's syntax tree uses the crate so that deeply nested scripts do not overflow the stack |
| `wasmtime` | One function of C, on Linux only | Asks which unwinder is linked. On Windows its build script compiles nothing |

None of them reads input. **Recommendation:** keep them; the check has them on its list. Assembly inside Rust (`asm!`), of which Wasmtime has more, is not counted anywhere on this page.

## GLSL Optimizer: not in a build

`glslopt` is a build dependency of WebRender. It runs on the machine that builds the browser, over WebRender's own shaders, and no page and no user's computer ever meets it. [licences-native.md](../licences-native.md) had it among the libraries inside the programs; that is corrected with this page.

## What was not looked at

- The Windows programs themselves were not taken apart: what is compiled in is read from `cargo tree` and the build scripts.
- The statements about Turso, Graviola and `verilith-font` are their authors' own. None of the three was run.
- macOS, Android and OpenHarmony, which we do not build, and GStreamer, which no published build has.
