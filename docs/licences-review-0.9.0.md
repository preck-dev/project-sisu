<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Licences: what the two downloads of 0.9.0 hold

Issue #173, read again on 1 January 2027 for the two published files of [0.9.0](https://github.com/preck-dev/project-sisu/releases/tag/v0.9.0): `shell-0.9.0-windows-x64.zip` and `shell-0.9.0-linux-x86_64.tar.gz`. Each part is either "fine" or has a fix (A to H, [below](#the-fixes)). The fixes are proposed as issues; none is made here.

**How it was read.** Both files were downloaded, their checksums compared and unpacked. The licence page in them (`LICENCES.html`, the same in both) was compared with `Cargo.lock` of the tag, with the published source of the 896 packages from crates.io that it lists, and with our six forks at the commits that the tag pins. Both programs were searched for fonts and for the names of packages. The sources of the 896 packages and of the forks were searched for files that name a licence of the GPL family, and the Wayland protocol files among them were compared with the Linux program. Nothing was built.

## The parts

| Part | Result |
| --- | --- |
| `LICENSE`, `SOURCE.txt`, the tag on the licence page | Fine: both files have them, and they name v0.9.0 and its commit |
| Crates since the review of December: 54 new names in `Cargo.lock`, 36 of them on the page | Fine: the 36 are under licences of the list in `deny.toml`. The other 18 are not on the page; the release build for Linux and the `Dependencies` check fail if a package of this program is missing there |
| `mzstd`, which has a `NOTICE` | Fine: the `NOTICE` is about its encoder, and only the decoder is built |
| Copyright notices of the crates | **Fix C:** about 30 packages stand under a standard text with `<year>` in place of their notice. Eight are left after the exceptions (built on macOS only, not built into the programs, no copyright line of their own, notice elsewhere on the page, or fix H); four of the eight were seen in both programs. A second notice of a ninth is missing |
| `blur.xml` of KDE's Plasma Wayland Protocols (LGPL 2.1 or later), in the Linux program | **Fix H:** the crate `wayland-protocols-plasma`, which calls itself MIT, makes code from this file when it is built, and `winit` uses that code. The page names neither the file, its two authors nor its licence. The Windows program does not hold it |
| 14 other Wayland protocol files that code is made from in the same way, in the Linux program | **Fix H:** they are under MIT or a similar short licence. Copyright lines that stand inside the files are not on the page |
| Other files that name a licence of the GPL family | Fine: each offers another licence as well, has the exception for Bison's output (GLSL Optimizer, ANGLE), or is not built into the programs (tools, tests, other systems). `tree_magic_mini` is built without its GPL data |
| Our forks of Stylo, WebRender and cssparser (MPL 2.0) | Their licence files and notices are in order, and the pinned commits are public. **Fix A:** the licence page links to the original projects and does not say that the build holds changed versions |
| Our forks of ipc-channel (MIT or Apache 2.0) and mozangle (BSD) | Fine; ipc-channel's changed files say that they were changed. Fix A names them too |
| Our fork of Boa | Not in these files: 0.9.0 is built with SpiderMonkey |
| Inter, both programs | Fine: on the page with its licence |
| Cantarell, in the Linux program | **Fix B:** it comes inside the crate `sctk-adwaita` and is not on the page |
| `Iced-Icons`, both programs | Comes inside `iced_graphics`, whose MIT notice is on the page. Where its drawings are from is not written down: fix B |
| Libraries compiled in (SpiderMonkey and its parts, ICU, AWS-LC, ANGLE, zlib, OTS, LZ4, SQLite) | Fine: on the page. The versions of AWS-LC, LZ4 and SQLite were compared with the sources |
| Rust's standard library, both programs | **Fix E:** not on the page |
| The five DLLs of the Windows file | ANGLE: fine. Microsoft's: **fix F** |
| Shared libraries of the Linux file | Fine: it holds none, and lists those of the system with their licences |
| `resources`: 31 files, two of them ours | **Fix D** for three lists of other projects, **fix G** for Servo's logos and the files for tests |
| The list of towns, the Lucide icons | Fine: on the page |

## The fixes

- **A. Name our changed versions of other projects' code.** `etc/about.hbs`, `etc/ci/licence_pages.py`, `docs/releasing.md` (step 1 looks at Boa's fork only), `docs/third-party-licences/windows-build/index.txt`.
- **B. The fonts that come inside crates.** `etc/about.hbs`, `docs/licences.md`, and a check that reads the fonts out of the built program.
- **C. The notices that are missing.** `about.toml`, `etc/licences/`, `etc/ci/licence_pages.py`. The packages: `sha1_smol`, `dpi` (the notice in its `LICENSE-LIBM-MIT`), `taffy`, `wuff`, `wuff-capi`, `void`, `alloc-stdlib`, `nom-language` and `seahash`.
- **D. The lists of other projects.** `etc/about.hbs`: the Public Suffix List (MPL 2.0; in `public_domains.txt` and in the crate `psl`), the HSTS list (from Chromium, BSD) and the list of Bluetooth identifiers (Apache 2.0).
- **E. The notices of Rust's standard library.** The release builds and `docs/licences-native.md`. Rust publishes them for each version as `COPYRIGHT-library.html`.
- **F. Microsoft's terms for its three DLLs.** `docs/licences-native.md`, section 5: the download holds a pointer to the terms and not the terms.
- **G. Only the resources that the browser window uses.** `etc/ci/collect-windows-build.ps1`, `etc/ci/linux-release/build.sh`.
- **H. The Wayland protocol files that code is made from.** `etc/about.hbs`, `etc/ci/licence_pages.py`, `etc/ci/linux-release/build.sh`, `docs/licences-native.md` and a decision record in `docs/decisions/`: for `blur.xml` a notice, the text of the LGPL 2.1 and the file itself in the Linux download; for the other files their copyright lines and licence texts on the page.

## Ideas from another engine

Issues #2653 and #2654 compare Boa with [j8](https://github.com/0x00-Community/j8) (BSD 3-clause). Its compiler uses the library jellygas, which is under the AGPL 3.0. No code of either is in 0.9.0. The rules in those issues hold:

- Ideas, methods and measured figures may be used. Code of j8 may be taken if its notice comes with it: in the changed file, in the fork's `PRECK.md`, and on the licence page of each program that holds it. The check of the pages does not see such a notice, because the package's own licence file does not have it.
- A translation of j8's code into ours, line by line, counts as taking code.
- Nothing is taken from jellygas, and whoever writes our compiler or interpreter does not read its source.
- No build of j8 with its compiler is published, and that includes the files that a job on GitHub keeps.

## What was not checked

- Whether each of the 896 packages is really its authors' own work. Their licence files were read by a program, not their code. The search for the GPL family finds only files that name such a licence.
- The Windows program was not taken apart. That a package is in it was read from the names of source files in it, and from `Cargo.lock`.
- macOS, `servoshell` and the builds with Boa. None is published.
