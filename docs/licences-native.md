<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Native libraries: what travels with a build, and under which licence

Issue #191, from the licence review (#173). The licence page of a build is made from Rust crates ([licences.md](licences.md), `etc/about.hbs`). This page lists the rest: every library that is **not** a Rust crate and that is either copied beside the programs or compiled into them. For each one it says the version, the licence, where the licence text is, and how a published build gives its notice. It ends with the decision about GStreamer ([section 4](#4-gstreamer-the-decision)): published builds are made without it, so the Windows download holds five DLLs.

The releasing steps ([releasing.md](releasing.md), step 4) hold this page to a rule: each library of a package has its place here. Each file name is written out in full in the tables, so that `unzip -Z1 <zip> | grep -i '\.dll$'` can be read against them.

**What this page covers and does not cover**

- **Covered:** the Windows download (x86-64) and the Linux build (x86-64, glibc), for the programs `preck-shell` and `servoshell`, as a published build is made: `--media-stack dummy`, without GStreamer (`.\mach build --media-stack dummy`, and `./mach build -p preck-shell`, whose `media-gstreamer` feature is off unless it is asked for). A build for local media testing, with GStreamer ([building.md](building.md#building-with-gstreamer)), is not published and is not covered; [section 4](#4-gstreamer-the-decision) says what it would carry. A published build is made with SpiderMonkey, which is named for it (`RELEASE_ENGINE`, issue #2209); the default features build with Boa. What is built with Boa, and features that are off by default, are not covered and have not been looked at for this page.
- **Not covered:** the crates (the licence page and the `Dependencies` check, [checks/dependencies.md](checks/dependencies.md#dependencies)); Servo's own files and ours ([licences.md](licences.md)); what the build needs only while it is being made (the C and C++ compilers, `libclang` for `bindgen`, CMake, NASM, Python, the Windows SDK): none of it is in a package. macOS is not built; [section 3](#3-macos).
- **Checked against:** the Windows files of two real downloads, the test build of commit `4d5f3b8` (a debug build, artefact `windows-test-build-4d5f3b8…`) and the published test release `v0.2.0-rc.1` (a release build): 91 DLLs, and the same 91 in both. After issue #269, two trial builds of the change, made as a push to a branch of the pull request (the run for a push to `dev` cannot be tried before the merge): the Windows check's download (run 48890847534, artefact `windows-test-build-5ac7e6c0…`, a debug build) and the release zip (run 48890847492, a release build). Both hold **five DLLs**, the ones of section 1.1 (`api-ms-win-crt-runtime-l1-1-0.dll`, `libEGL.dll`, `libGLESv2.dll`, `msvcp140.dll`, `vcruntime140.dll`), the files `LICENSE`, `README.txt`, `SOURCE.txt` and `resources`, and three files in `licences\` (`ANGLE-LICENSE.txt`, `index.txt`, `Microsoft-VC-Redist.txt`); no name in either starts with `gst`, `avcodec` or `glib`. The linked code against `Cargo.lock` of `dev` at `b5ce8a5` (`cargo tree` ran in the build container on a tree whose `Cargo.lock` is that of `dev` a few commits earlier, with one line of difference) (for both targets: which crates have a `links` key or a C or C++ build step), against the sources of those crates, and against the object files that a Linux debug build made from them. The Linux libraries against `readelf` and `ldd` of a debug build in the team's container (Debian 13). 11 December 2026.

- **Checked again for 0.9.0** (1 January 2027), from the two published files: the Windows zip holds the same five DLLs, and the Linux archive no shared library. What that reading found is in [licences-review-0.9.0.md](licences-review-0.9.0.md).

## How a published build gives its notice

| Where | What it holds | Which libraries |
| --- | --- | --- |
| `licences\` in the Windows zip | A licence text for each library whose DLL is in the zip, and `index.txt`, which says which text covers which DLL, what the library is and where its source is. The texts are in [`docs/third-party-licences/windows-build/`](third-party-licences/windows-build/). The download fails to be made if a DLL has no line in `index.txt` ([checks/windows-download.md](checks/windows-download.md#the-windows-download)). | Every DLL of [section 1.1](#11-files-beside-the-programs) |
| The licence page of the program (`etc/about.hbs`, section "Libraries that are not Rust crates") | The notice and licence text of each library of [section 1.2](#12-code-compiled-into-the-programs), put in as they stand in the sources. It is the page that shows the licences of the crates, and is shown by the program ([releasing.md](releasing.md), step 3). | Every library of section 1.2 |
| `licences/COPYRIGHT-library.html` in the Windows zip and the Linux archive | The copyright notices of Rust's standard library and the packages inside it, as Rust publishes them for the version of `rust-toolchain.toml` (`etc/ci/rust_notices.py`, which fails without the file or with another version's). The licence page names it. | Rust's standard library, in every program |
| `LICENSE`, `SOURCE.txt`, `README.txt` in the zip | The licence of the programs, the commit that was built with the address of its source, and a pointer to `licences\index.txt`. | The programs; source of the whole build |
| This repository, at the commit named in `SOURCE.txt` | The source of the programs and of `Cargo.lock`, which names the exact version of each crate, so also of the C and C++ code that is inside the crates. | All code linked into the programs |

Where a licence asks for more than a notice (the LGPL): the Windows download carries nothing under it any more ([section 4](#4-gstreamer-the-decision)). The Linux download carries no LGPL library either, but its program holds code that is made from one file under the LGPL 2.1 or later: `blur.xml` of KDE's Plasma Wayland Protocols, through the crate `wayland-protocols-plasma`, which `winit` uses. The licence page names the file, its two authors and the licence, with its text; the Linux download holds the file as `licences/wayland/blur.xml` and the text as `licences/LGPL-2.1.txt`, and the release build fails without them (`etc/ci/licence_sources.py`). Why the code stays: [decision record 0007](decisions/0007-blur-xml-under-the-lgpl.md).

## 1. Windows (x86-64)

### 1.1 Files beside the programs

The files in this section are the ones in the Windows download of a published build: the program's own DLLs, and nothing of GStreamer (section 4). `.\mach build --media-stack dummy` copies these beside the programs: ANGLE's two DLLs (`copy_windows_dlls_to_build_directory` in `python/servo/build_commands.py`) and Microsoft's runtime DLLs. With that flag it does not run `package_gstreamer_dlls`, which copied 86 more. The download is therefore **five DLLs**, in a debug and in a release build, and `etc/ci/collect-windows-build.ps1` fails the download if any other DLL is in it. `docs/third-party-licences/windows-build/index.txt` has one line for each row of this table, and the same names, and one more for the notices of Rust's standard library ([section 1.2](#12-code-compiled-into-the-programs)). Every DLL is a separate file that a person can replace.

"Text" is a file in `licences\`. The versions are read from the sources (ANGLE) or are those of the build machine (Microsoft).

| Library | Version | Files | Licence | Text | Source |
| --- | --- | --- | --- | --- | --- |
| ANGLE | the ANGLE sources of Firefox 153.3.0 ESR (commit `861fdeb0d32f`), built by the `mozangle` crate 0.7.1 | `libEGL.dll`, `libGLESv2.dll` | BSD 3-clause | `ANGLE-LICENSE.txt` | github.com/Preckster/mozangle (our fork of github.com/servo/mozangle) and chromium.googlesource.com/angle/angle |
| Microsoft Visual C++ runtime | the one of the Visual Studio 2022 on the build machine; not read from the DLLs | `msvcp140.dll`, `vcruntime140.dll` | Microsoft's terms for redistributable code | `Microsoft-VC-Redist.txt` (a pointer only: see [section 5](#5-what-is-not-settled)) | Microsoft |
| Universal C runtime, forwarder | the one of the Windows SDK on the build machine | `api-ms-win-crt-runtime-l1-1-0.dll` | Microsoft's terms for redistributable code | `Microsoft-VC-Redist.txt` | Microsoft |

### 1.2 Code compiled into the programs

`servoshell.exe` and `preck-shell.exe` contain C and C++ code from other projects, inside crates. They are listed by the crate that brings them (found by `links` keys and C or C++ build steps in `cargo metadata`, for the target `x86_64-pc-windows-msvc`), with the version found in the crate's source and the licence file that the crate carries. The notice of each is in the licence page, section "Libraries that are not Rust crates".

| Library | Version | Brought by | Licence | Notes |
| --- | --- | --- | --- | --- |
| Rust's standard library, and the packages inside it | the one of `rust-toolchain.toml` | the toolchain, in every program (Linux too) | MIT or Apache 2.0; the packages inside it have their own | `COPYRIGHT-library.html` of the toolchain, copied into `licences` of both downloads by `etc/ci/rust_notices.py`, which checks its SHA-256 sum; it is not written into the licence page, which names it |
| SpiderMonkey | Firefox 153.9.0 | `mozjs_sys` 153.9.0-1 | MPL 2.0 | The source of the crate is the source that the licence asks for: `Cargo.lock` names it, and it is at github.com/servo/mozjs and crates.io. The licence text is on the page with the other MPL 2.0 code. |
| ICU (C++) | 78.3 | `mozjs_sys` | Unicode licence 3.0, with the other notices of ICU's `LICENSE` | Built into SpiderMonkey (about 370 object files). The whole `LICENSE` of ICU 78.3 is on the page. |
| Irregexp (V8) | the copy in SpiderMonkey | `mozjs_sys` | BSD 3-clause (V8 project authors) | `js/src/irregexp/LICENSE.v8` |
| double-conversion | the copy in SpiderMonkey | `mozjs_sys` | BSD 3-clause (V8 project authors) | `mfbt/double-conversion/LICENSE`; the same text as Irregexp's |
| fdlibm | the copy in SpiderMonkey | `mozjs_sys` | BSD 2-clause (FreeBSD Project) | `modules/fdlibm/src/LICENSE` |
| LZ4 | 1.10.0 | `mozjs_sys`; also `fontsan` | BSD 2-clause (Yann Collet) | `mozglue/static/lz4/LICENSE` |
| xxHash | the copy in SpiderMonkey | `mozjs_sys` | BSD 2-clause (Yann Collet) | In `mozglue/static/lz4`; the notice is the header of `xxhash.c` |
| xsum | the copy in SpiderMonkey | `mozjs_sys` | MIT (Radford M. Neal) | `js/src/xsum/LICENSE` |
| {fmt} | the copy in SpiderMonkey | `mozjs_sys` | MIT | `third_party/fmt/LICENSE` |
| gemmology, xsimd | the copies in SpiderMonkey | `mozjs_sys` | MIT; BSD 3-clause | Headers that the engine's integer matrix functions (`js/src/intgemm`) are compiled with |
| function2 | the copy in SpiderMonkey | `mozjs_sys` | Boost Software Licence 1.0 | Headers only; the licence asks for no notice with a binary, so none is on the page |
| AWS-LC | 5.16.0 (as its header says) | `aws-lc-sys` 0.48.0, for `aws-lc-rs` and rustls | Apache 2.0 or ISC; ISC (BoringSSL); MIT (fiat-crypto); Apache 2.0 or ISC or MIT-0 (s2n-bignum); BSD 3-clause (jitterentropy, used under the BSD licence) | `aws-lc/LICENSE`, put in the page as it is. AWS-LC's own code is Apache 2.0 or ISC, so the OpenSSL and SSLeay advertising clauses do not apply to it. |
| ANGLE (the shader translator) | as the DLLs above | `mozangle` 0.7.1 | BSD 3-clause | The DLLs of section 1.1 are built from the same sources |
| zlib | the sources in `libz-sys` 1.1.33 (their header says 1.4) | `libz-sys`, for `mozangle` | zlib licence | In ANGLE's `libGLESv2.dll` only; the programs' own zlib is zlib-rs ([below](#zlib)) |
| SQLite | 3.55.0 | `libsqlite3-sys` 0.41.0 (feature `bundled`) | Public domain | The source files say so; the page repeats the sentence |
| OpenType Sanitiser (OTS) | 9.2.0 | `fontsan` 0.8.0 | BSD 3-clause (OTS authors; Servo Project Developers) | Takes WOFF2 decoding from the Rust crate `wuff`, and unpacks WOFF with zlib-rs |

What is **not** in the table, and why:

- **GLSL Optimizer** (`glslopt` 0.1.14, C and C++, MIT licence) runs on the build machine only: it is a build dependency of WebRender, which optimises its own shaders with it (`webrender/build.rs`), and `cargo tree --edges normal` does not have it. This table listed it until issue #1244. Its notice is still on the licence page, where it does no harm.
- **Windows' own libraries** (`kernel32.dll` and the rest that `windows-sys` and the programs import) belong to Windows and are not copied.
- **The OpenXR loader** (`openxr-sys`) is not in the download, and `servoshell.exe` starts without it (the release build starts it once from the unzipped copy), so it is loaded only if a program asks for WebXR.
- **jemalloc and fontconfig**: not on Windows. On Windows text is shaped in Rust, and Windows' own DirectWrite reads and draws the fonts. FreeType and libpng, which a Linux build compiled in until issue #108, are in no build now (section 2.2).
- **Zydis, NSPR and the other notice files in SpiderMonkey's source tree** (the Zydis disassembler, NSPR, the fuzzing and test tools, Python): their code has no object file in the build of a Linux debug build, or is a build tool or a test.

<a id="zlib"></a>

**zlib (issue #1251).** SpiderMonkey and the font check call zlib's C functions, and get them from [zlib-rs](https://github.com/trifectatechfoundation/zlib-rs), a zlib in Rust (the crates `libz-rs-sys` and `zlib-rs`, licence Zlib, listed with the crates on the licence page). `mozjs` has a feature for it (`libz-rs`). `fontsan` is built without a zlib feature: its own `libz-rs` asks for an older version than `mozjs` does, and two versions would define every zlib symbol twice; `servo-fonts-traits` links the one that is there. Compression and `Content-Encoding` go through `flate2` with `miniz_oxide`, Rust as before. On Linux, `servoshell` and `preck-shell` export none of zlib's names (`etc/zlib-names-local.ver`): the system's libraries, which use the system's C zlib, would otherwise reach zlib-rs with some of their calls and not with others.

The C zlib (`libz-sys`) is still in `Cargo.lock`, for one user: `mozangle`, when it builds ANGLE's two DLLs for Windows. Its build script compiles `libGLESv2.dll` with the C compiler and links zlib's C library into it, and a DLL built that way cannot take a Rust crate. Changing that means changing `mozangle`. No Linux build holds `libz-sys`. The DLL exports ANGLE's functions and not zlib's, so no program sees a second zlib. `deny.toml` refuses any other user of `libz-sys`.

**Which zlib a Windows program takes depends on how it is linked.** The feature `egl` of `mozangle`, which both programs use, also puts the C library of `libz-sys` on the link line of the program itself, so zlib's names are offered twice there. Linker maps of December 2026 show which were taken. In a release build with LTO, as a published build is made, `preck-shell.exe` and `servoshell.exe` take `deflate`, `inflate` and `uncompress` from the program's own optimised object (zlib-rs); they hold no object of `libz-sys` and none of the C zlib's copyright texts, and `crc32` and `adler32` have no symbol of their own. In the ordinary debug build, which has no LTO, both programs take zlib's names from the C zlib, and `libz-rs-sys` is not in them: such a build runs the C zlib. Neither kind of build takes some names from one and some from the other. Debug builds are not published. If the published build is ever made without LTO, this has to be read from the maps again.

## 2. Linux (x86-64, glibc)

**A release publishes one Linux build** (issue #2498): the `.tar.gz` of the browser window. It holds **no shared library**: every library of 2.1 that `preck-shell` uses, and Mesa, is taken from the system, so none is distributed by us. The archive lists them in `licences/SYSTEM-LIBRARIES.txt` with the licence file of each as Ubuntu 22.04 ships it (`etc/ci/linux-release/build.sh`, which also fails if the program names a library that its list does not). The same script fails if a package of the Linux build is not on `LICENCES.html`. A package that brings a library with it needs this section read again. `./mach build` copies no library beside the program on Linux either. It is made without GStreamer too (`./mach build --media-stack dummy`, [section 4](#4-gstreamer-the-decision)): the table below is for such a build, and the last two rows are what a build with GStreamer, the default of `./mach build` for `servoshell`, loads as well.

### 2.1 Libraries that the programs load from the system

From `readelf -d` of a debug build of `servoshell` (`./mach build --media-stack dummy`) and of `preck-shell` (`./mach build -p preck-shell`), both built as a published build is, in the team's container on 11 December 2026. These are the ones the programs name; their own dependencies (about 50 more in `ldd`: Mesa, X11, Wayland, brotli, and the system's FreeType and libpng, which Fontconfig itself needs; the programs do not use them) come with them. Before issue #269 both programs also named GStreamer's seven libraries and GLib's three, which only a build made with GStreamer still does (the last two rows).

| Library (file) | Licence | Taken from | Named by |
| --- | --- | --- | --- |
| `libudev.so.1` | LGPL 2.1 or later | The system | `servoshell` only |
| `libasound.so.2` (through `alsa-sys`) | LGPL 2.1 or later | The system | A build with `media-rust` only, which no release is. Such a program does not start without it. |
| `libfontconfig.so.1` | The fontconfig licence (MIT-style) | The system | Both |
| `libstdc++.so.6`, `libgcc_s.so.1` | GPL 3 with the GCC runtime library exception | The system | Both |
| `libc.so.6`, `libm.so.6` | LGPL 2.1 or later | The system | Both |
| GStreamer: `libgstreamer-1.0.so.0`, `libgstbase-1.0.so.0`, `libgstapp-1.0.so.0`, `libgstaudio-1.0.so.0`, `libgstvideo-1.0.so.0`, `libgstgl-1.0.so.0`, `libgstplay-1.0.so.0` | LGPL 2.1 or later | The system (1.26 in the build container) | A build with GStreamer only (`./mach build`; `./mach build -p preck-shell --features media-gstreamer`) |
| GLib: `libglib-2.0.so.0`, `libgobject-2.0.so.0`, `libgio-2.0.so.0` | LGPL 2.1 or later | The system | The same builds |

The X11, Wayland, xkbcommon, EGL and OpenGL libraries are opened at run time (`x11-dl`, `wayland-sys`, `xkbcommon-dl`, `libloading`), and come from the system or the graphics driver.

`preck-shell` also opens `libdbus-1.so.3` (AFL 2.1 or GPL 2 or later), through `rfd`, for the desktop's file window (the file portal). It is optional: without it the program starts, and the file window is `zenity`'s where that is installed. Opening a download runs `xdg-open`. Neither `zenity` nor `xdg-open` is in the archive.

### 2.2 Code compiled into the programs

The same as [section 1.2](#12-code-compiled-into-the-programs), with these differences:

| Library | Version | Brought by | Licence | Difference from Windows |
| --- | --- | --- | --- | --- |
| zlib (C) | none | | | Only ANGLE's DLLs hold it, and Linux has none. zlib-rs is compiled in, as on Windows; the system's Fontconfig still loads the system's `libz.so.1` for itself |
| jemalloc | 5.4.0 | `tikv-jemalloc-sys` 0.8.0 | BSD 2-clause | `servoshell` only; `preck-shell` uses the system allocator. The notice is on the page. |
| ANGLE (shader translator only) | as on Windows | `mozangle` | BSD 3-clause | No DLLs on Linux |
| Stack switching (assembly) | 0.1.32 | `psm` | MIT or Apache 2.0 | the crash handlers of the window and of `servoshell`, on Linux, which write the stack trace on a stack of its own (issues #2797 and #1882) |

## 3. macOS

macOS is not built, and no build is planned for the first release. `./mach build` there packages GStreamer's libraries into a `lib` folder (`package_gstreamer_dylibs` in `python/servo/gstreamer.py`), with the plug-ins of `components/servo/gstreamer_plugin_lists/macos.rs.in`. The same decision as for Windows ([section 4](#4-gstreamer-the-decision)) holds for the first macOS build: it is made with `--media-stack dummy`, which also skips that packaging step, and this page gets a macOS section before it.

## 4. GStreamer: the decision

**Decision (the orchestrator, on issue #191, following the recommendation of this page's first version): published builds are made without GStreamer** (`--media-stack dummy`, which builds without the `media-gstreamer` feature and without the copying step). The Windows download holds five DLLs, not 91. Issue #269 made the build change; what it touched is at the end of this section. The rest of the section is the evidence for the decision, and what keeping GStreamer would still ask: it is kept so that the decision can be taken again when media comes back.

### 4.1 What the browser has with GStreamer, and what it loses without it

GStreamer is the engine's only media backend (`media-gstreamer` of `components/servo`; both programs turn it on). Without it the engine builds with the dummy backend (`components/media/backends/dummy/lib.rs`): `canPlayType` answers "no" for every type, the player's `play`, `seek` and `pause` do nothing, and decoding of audio data does nothing. A page with `<video>` or `<audio>` has an element that cannot play anything.

**Measured.** A page that asks the engine what it can play was loaded in two debug builds of `servoshell` made from the same commit (`dev` at `b5ce8a5`), in the team's build container: one built as it is (`./mach build -d`), one with `--media-stack dummy`. The page prints `typeof` of the streaming, protection and WebCodecs interfaces and the answer of `canPlayType` for sixteen types. (The page is not in the repository; it is twenty lines.)

| Asked | With GStreamer | Without |
| --- | --- | --- |
| `MediaSource`, `MediaKeySystemAccess`, `VideoDecoder`, `RTCPeerConnection` | not defined | not defined |
| `AudioContext` | defined | defined |
| `video/mp4` with H.264 (`avc1.42E01E`, `avc1.64001F` and AAC) | "probably" | "" |
| `video/mp4` with AV1 | "probably" | "" |
| `video/mp4` with H.265 | "" | "" |
| `video/webm` with VP8 or VP9 | "probably" | "" |
| `video/webm` with AV1 | "" | "" |
| `video/ogg` with Theora | "probably" | "" |
| `audio/mp4` (AAC), `audio/ogg` (Vorbis, Opus), `audio/webm` (Opus) | "probably" | "" |
| `audio/mpeg`, `audio/wav`, `audio/flac`, an HLS list (`application/vnd.apple.mpegurl`) | "maybe" | "" |

Without GStreamer every answer is empty. The first row is the same in both builds: no streaming, no protected playback and no WebRTC object, with GStreamer or without. The container's GStreamer is the system's (1.26), not the 86 DLLs of the download, so the middle column is what the engine asks of a full GStreamer; for the download, the types that need FFmpeg (H.264, AAC, MP3) follow `gstlibav.dll`, and are the ones that option B in 4.3 gives up.

What the loss is worth is smaller than it looks, because the engine lacks what the big video sites use:

- **No streaming API.** `MediaSource` is not in the engine: its type is commented out in `components/script_bindings/webidls/HTMLMediaElement.webidl` (line 8, `MediaStream /*or MediaSource */`) and `htmlmediaelement.rs` has a `TODO` for it (line 1864). The ROADMAP lists "Media Source Extensions for streaming sites" as work of the Rust media pipeline. A site that plays its video by feeding segments to `MediaSource` cannot play in this browser, with GStreamer or without it.
- **No protected content.** There is no Encrypted Media Extensions (`MediaKeySystemAccess`), and the ROADMAP lists it as work to do. Sites with protected video cannot play either way.
- **WebRTC is off** (`dom_webrtc_enabled: false` in `components/config/prefs.rs`). `gstdtls`, `gstnice`, `gstrtp`, `gstrtpmanager`, `gstwebrtc` and the OpenSSL DLLs were in the zip for a feature that is switched off.

What GStreamer would still give, today, is a plain file in an `<audio>` or `<video>` element (a `src` that names an MP4, WebM or Ogg file, which is how a site serves a short clip or an animated picture), and Web Audio's decoding of a sound. Of the target sites ([docs/measurements/compatibility-target-sites.csv](measurements/compatibility-target-sites.csv)), the sites whose main product is video (YouTube, Netflix, Twitch, Spotify and the like) are known to play through `MediaSource` or protected playback, so they do not play now and do not start to play with GStreamer. What would play is the plain file: a clip in a GitHub issue or README, a video on a Wikipedia page, an animated clip on X or Reddit. **This split is from how those sites are known to serve video, and has not been measured here.** It can be measured when the first build runs those pages well enough to ask, and the decision can be taken again then; leaving GStreamer out of the first build does not close the door.

### 4.2 What keeping it would ask for under the LGPL

This is what the downloads up to the test release `v0.2.0-rc.1` carried, and what a build with GStreamer would still ask of whoever published it. A published build made as [section 1.1](#11-files-beside-the-programs) says carries none of it.

GStreamer (all the `gst*.dll` files), GLib, libintl, libnice and FFmpeg are under the LGPL 2.1 or later. A program that uses such a library, and is not itself under the LGPL, may be distributed on the terms of section 6 of the licence. As that build was made, they came to this:

1. **Carry the licence text, and a notice that the libraries are used and are covered by it.** Done: `licences\` holds `GStreamer-COPYING.txt`, `FFmpeg-COPYING.LGPLv2.1.txt` and `LGPL-2.1.txt`, and `README.txt` and `SOURCE.txt` say so. If the program shows copyright notices while it runs, as the licence page does, the notice of each library and a pointer to the licence goes among them: the page does not carry them now, so that would be added to `etc/about.hbs`.
2. **Use a shared-library mechanism, and allow the user to replace the library with a changed version.** Done: the DLLs are separate files and `SOURCE.txt` says that they may be replaced. The terms of the work must then allow changing the work for one's own use and reverse engineering to debug such changes. The MPL 2.0 does; the terms of use that the project has not yet approved (#172) must not take that away.
3. **Give the source of exactly those libraries**, or a written offer valid for at least three years, for no more than the cost of copying; or offer the source for copying from the same place as the binary. **Not met today, and hard to meet.** `licences\index.txt` points to the upstream projects' pages for 1.22.8, which is a pointer to other people's sites and not an offer by us. And the pointers do not match the binaries: the DLLs are the Servo project's build from the *branch* 1.22 of Cerbero (the paths inside them say `cerbero.git\1.22`, not a tag), and they hold FFmpeg 5.0.3 and Opus 1.3.1 where the recipes of the tag 1.22.8 name FFmpeg 6.0 and Opus 1.4. To give the source of exactly those libraries we would have to find or mirror the sources of nine projects at the versions the DLLs report (the five GStreamer modules, FFmpeg, GLib, gettext and libnice, with the scripts that built them), and mirror them again for each new set of DLLs; or build GStreamer ourselves, which is a project of its own.

Two more costs that are not the LGPL's, and that come with this particular set of DLLs:

- **Security.** The zip carries OpenSSL 1.1.1s (1 November 2022); the 1.1.1 series has been out of support since 11 September 2023. It is there only for WebRTC, which is off. A published browser should not carry it.
- **Patents.** FFmpeg here is built with all its decoders (H.264, H.265, AAC, MP3 and the rest: the configuration has no `--disable-decoder`). The LGPL gives no patent licence; whether decoders of those formats can be published without one depends on where, and is a question for legal advice, not one this page answers. Leaving `gstlibav.dll` and FFmpeg out would remove the question. `gstvpx.dll` carries the patent grant of libvpx, which is a grant and not a risk.

And what it weighs: the GStreamer DLLs are 86 of the 91 DLLs, and in the 118 MB release zip they take 58.6 MB (half of it); FFmpeg and `gstlibav.dll` alone take 45.7 MB (39%).

### 4.3 The three ways

| | Ships | What it asks | What the browser has |
| --- | --- | --- | --- |
| **A. As it is now** | The 86 DLLs | Everything in 4.2: a source offer for nine projects at exact versions, a newer OpenSSL or no WebRTC plug-ins, the DTLS notice, the notices on the page, a view on patents, and terms of use that keep the replacement right | Plain-file audio and video, Web Audio decoding |
| **B. GStreamer without FFmpeg** (drop `gstlibav.dll` and the five FFmpeg DLLs from the lists in `python/servo/gstreamer.py` and `components/servo/gstreamer_plugin_lists/common.rs.in`) | About 80 DLLs; 45.7 MB less | The same, less the patent question and FFmpeg's source offer | WebM (VP8, VP9), Ogg (Theora, Vorbis, Opus) and WAV; no H.264 or AAC, which most MP4 files need |
| **C. No GStreamer** (`--media-stack dummy`) — **chosen** | 5 DLLs (ANGLE and the Microsoft runtime) | The LGPL duties are gone with the libraries; of section 1.1 only the ANGLE and Microsoft rows remain | No media. Nothing that plays today on the sites that stream is lost (4.1) |

**Why C for the first build.** It removes every cost of 4.2 in one step; what it loses is little on the sites that matter (4.1); GStreamer is to be replaced by a Rust pipeline in any case (ROADMAP, "Media"), which is when the media comes back, with MSE; and a test release with GStreamer is already public (below), so the first *release* is the right time to stop. If the owner wants plain-file media in a later build, B is the next best, and still needs the source offer (3 above), which the team has to be able to make before then.

**What has to be said about the test release that is out.** The pre-release `v0.2.0-rc.1` ("a test build", published 11 December 2026) carries all 86 GStreamer DLLs, with the licence texts and the index in `licences\`, but without a source offer by us. The LGPL asks for that source with anything that is published with these libraries, so point 3 of 4.2 is still open for that test release. The zip of the next release carries no GStreamer; the test release can be left, or its assets replaced. That is a decision for the owner and is not made here.

**What issue #269 changed, to build C.**

- `copy_windows_dlls_to_build_directory` in `python/servo/build_commands.py` takes `self.enable_media`, as the macOS branch of `run_post_build_tasks` already did, and copies no GStreamer DLL for a build made with `--media-stack dummy`.
- `servoshell` is built with `.\mach build --media-stack dummy`, which `mach` turns into `--no-default-features --features default_base`. `preck-shell` and `preck-blocker` named `media-gstreamer` among the engine features in their `Cargo.toml`; they no longer do. `preck-shell` has a feature `media-gstreamer` of its own, **off by default**, so a plain `./mach build -p preck-shell` has no GStreamer either, and `--features media-gstreamer` turns it on for local media testing ([building.md](building.md#building-with-gstreamer)).
- The `Windows build and test` workflow builds all three programs with `--media-stack dummy`, so that the download is what was tested; it still installs GStreamer, for the unit tests, which build and run the engine's GStreamer back end. The release workflow no longer runs `bootstrap-gstreamer`, builds with `--media-stack dummy`, and refuses a tag from before the change.
- `etc/ci/collect-windows-build.ps1` lists the DLLs and fails the download if one is GStreamer's or comes only with it, if a file of the download is named for GStreamer, or if a program imports one of those DLLs. `docs/third-party-licences/windows-build/` keeps the ANGLE text and the index, which has two lines (and no GStreamer version any more); the other 18 texts were of libraries that no longer travel.
- The probe of 4.1 is a page in the repository, `docs/media-probe/media-probe.html`, with the answers expected of a build without GStreamer. `etc/ci/check-media-probe.ps1` runs it in `Windows build and test`, and again on the collected copy of the download.

## 5. What is not settled

- **The Microsoft runtime terms.** `licences\Microsoft-VC-Redist.txt` is a 187-byte pointer to `https://aka.ms/vs/17/redist.txt`, not the terms. Microsoft lets these DLLs travel with a program as "distributable code" under the terms of Visual Studio. Someone has to read those terms (the `redist.txt` of the Visual Studio on the runner) and the file in the download has to be the real text.
- **Which parts of SpiderMonkey are compiled** was read from the object files of a Linux debug build and the `moz.build` lists; the Windows build uses the same lists with platform files added. The Windows executable itself has not been taken apart.
- **ANGLE's own `third_party`** (`vulkan-deps`, `zlib`): not checked for what goes into the two DLLs. The text that ships is ANGLE's own `LICENSE`.
- **Builds with the `boa` feature**, and every feature that is off by default (WebXR through the OpenXR loader, the Android and OpenHarmony parts), have not been looked at.
- **The licence page's static section** puts in the texts of this page's 1.2 as they stand in the crate sources. When a crate is updated, the section is read again: `releasing.md` step 4 asks for it. The `Dependencies` check fails when a crate that compiles C, C++ or assembly into a program is not named on this page ([checks.md](checks.md#dependencies), "No new C or C++ unseen"); it does not compare versions.

## How to check this page again

From a Windows download (`$zip`):

```sh
unzip -Z1 "$zip" | grep -i '\.dll$' | sort    # five names, every one in section 1.1
unzip -Z1 "$zip" | grep -i -E '(^|/)(gst|avcodec|avformat|swresample)' # must print nothing: no GStreamer, no FFmpeg
unzip -Z1 "$zip" | grep '^licences/' | sort   # every text must be in docs/third-party-licences/windows-build
```

And for the code that is linked in, in a checkout (needs a Rust toolchain), `python3 etc/ci/check_native_code.py`, which the `Dependencies` check runs. By hand, with the crates of the build machine among them:

```sh
cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc \
  | jq -r '.packages[] | select(.links != null or any(.dependencies[]; .kind == "build" and (.name == "cc" or .name == "cmake"))) | "\(.name) \(.version)"' | sort
# every name in this list is either in section 1.2 or is a crate with no C or C++ code of another project
```
