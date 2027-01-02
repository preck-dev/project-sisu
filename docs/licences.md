<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Licences: which files are under which licence

The repository holds three kinds of file: our own, Servo's, and a few that come from other projects. This page says which licence each kind is under and where its notice is. The header that a new file gets is in [CONTRIBUTING.md](../CONTRIBUTING.md#licence-and-file-header).

## Our own files

The files that this project wrote are under the [Mozilla Public License 2.0](../LICENSE). A file of ours that can hold a comment gets a header at its top: a Preck.Dev copyright line, then the licence notice. The notice is the one in Exhibit A of the licence, which reads in full:

> This Source Code Form is subject to the terms of the Mozilla Public
> License, v. 2.0. If a copy of the MPL was not distributed with this
> file, You can obtain one at https://mozilla.org/MPL/2.0/.

**This notice applies to every file of ours that cannot carry it.** Those are:

- result files: the output of a measurement or of a test run, kept beside the document that reports it;
- expected-output files, which a test compares its own output with;
- `.gitignore` files;
- JSON and CSV data;
- the `.headers` files of web platform tests, which hold the HTTP headers that the test server sends;
- golden files;
- pictures;
- the two test fonts that this project made itself, `preck-bitmap-cbdt.ttf` and `preck-bitmap-sbix.ttf` in `components/fonts/tests/support/bitmap-strikes`;
- the diffs (`.patch`) that a measurement ran with, kept beside the document that reports it, and the lock file that Cargo writes for a throwaway measuring crate;
- test input that a parser reads and whose every line is part of the test, such as the made-up filter lists under `preck/blocker/tests/fixtures`.

[The `Style` check](checks.md#style) holds every file of ours to this: a file of ours has the header, or is covered by a line of `etc/ci/licence_header_exceptions.txt` that says which of these kinds it is.

## Servo's files

The files that came from Servo are under the Mozilla Public License 2.0, with Servo's own notices, unless a file's own header says otherwise. They keep the headers and notices they came with. We do not change, replace or add to those, and a file of Servo's that we change gets no notice of ours.

## Files from other projects that this fork added

Each of these keeps the licence it came with, and none carries our header.

| Path | Origin | Licence | Licence text |
| --- | --- | --- | --- |
| `components/fonts/tests/support/bitmap-strikes/NotoColorEmoji-subset.ttf` | Four glyphs cut from [Noto Color Emoji](https://github.com/googlefonts/noto-emoji). The `README.md` beside the font says how. | SIL Open Font License 1.1 | `OFL.txt`, beside the font |
| `components/fonts/tests/support/open-sans-variable/OpenSans-VF-subset.ttf` | A subset of the variable font [Open Sans](https://github.com/googlefonts/opensans). The `README.md` beside the font says how it was made. | SIL Open Font License 1.1 | `OFL.txt`, beside the font |
| `preck/headless/tests/pages/variable-font.ttf` | The same file as the line above, for the page of the smoke test. | SIL Open Font License 1.1 | `variable-font-OFL.txt`, beside the font |
| `docs/third-party-licences/windows-build/`, every file but `index.txt` | The licence text of the library that travels with the Windows download besides Microsoft's runtime (ANGLE), taken from that project. (The texts of GStreamer, FFmpeg, GLib, OpenSSL and the others were here until issue #269: published builds are made without GStreamer.) `index.txt`, which is ours, says which libraries each text covers and where their source is; [checks/windows-download.md](checks/windows-download.md#the-windows-download) says how the download uses them. | `ANGLE-LICENSE.txt` is the licence document of its project | The file is the text |
| `preck/shell/icons/`, every file | The icons of the window's own buttons: SVG files of [Lucide](https://lucide.dev), version 1.94.0, unchanged, and its licence file. [design/ux/icons.md](design/ux/icons.md) says which is used where. | ISC, and MIT for the icons that come from Feather | `LICENSE`, beside the icons; the same words are on the window's licence page (`etc/about.hbs`) |
| `preck/shell/data/towns/towns.tsv` and `preck/shell/data/towns/GeoNames-readme.txt` | Names, countries, regions and positions of towns from [GeoNames](https://www.geonames.org/) (`cities15000.zip`, with `admin1CodesASCII.txt` and `countryInfo.txt` for the names of regions and countries), changed as the `README.md` beside the list says; and GeoNames' own readme, unchanged. The terms were checked by the team's legal counsel for issue #374. | Creative Commons Attribution 4.0 International | Not in the repository: the licence is content with its address, https://creativecommons.org/licenses/by/4.0/ |
| `preck/shell/data/fonts/Inter-Regular.ttf`, `Inter-SemiBold.ttf` and `LICENSE.txt` | [Inter](https://github.com/rsms/inter) 4.1, the typeface of the window of `preck-shell`, unchanged. The `README.md` beside the files says where they are from. | SIL Open Font License 1.1 | `LICENSE.txt`, beside the files; on the licence page of `preck-shell` as "The Inter typeface" |
| `components/layout/relative_selectors.rs` | The invalidation of `:has()`, from Servo's pull request 50554 by Ashwin Naren, taken before Servo merged it (issue #2202); one field name is changed. | Mozilla Public License 2.0 | The notice at the top of the file |
| `etc/licences/iced-LICENSE` | The `LICENSE` file of [Iced](https://github.com/iced-rs/iced) at commit `3997291f318`, unchanged. The licence pages are made with this copy ([checks.md](checks.md), "Licence pages"). | MIT | The file is the text |
| `etc/licences/krilla-LICENSE_MIT` | The `LICENSE_MIT` file of [krilla](https://github.com/LaurenzV/krilla) at commit `3ffdf0588cf9`, unchanged; its published package leaves it out. The licence pages are made with this copy. | MIT | The file is the text |
| `etc/licences/taffy-LICENSE` | The `LICENSE` file of [taffy](https://github.com/DioxusLabs/taffy) at commit `c74da34971bf`, unchanged. Its package holds none. | MIT | The file is the text |
| `etc/licences/wuff-LICENSE` | The `LICENSE` file of [wuff](https://github.com/nicoburns/wuff) at commit `0bb77cb34481`, unchanged, for `wuff` and `wuff-capi`. | MIT | The file is the text |
| `etc/licences/void-LICENSE-MIT` | The `LICENSE-MIT` file of [rust-void](https://github.com/reem/rust-void) at commit `a6e061227f47`, unchanged. | MIT | The file is the text |
| `etc/licences/alloc-stdlib-LICENSE` | The `LICENSE` file of [rust-alloc-no-stdlib](https://github.com/dropbox/rust-alloc-no-stdlib) at commit `0a81fd6928ea`, unchanged. | BSD-3-Clause | The file is the text |
| `etc/licences/nom-LICENSE` | The `LICENSE` file of [nom](https://github.com/rust-bakery/nom) at commit `2cec1b3e4c9c`, unchanged, for `nom-language`. | MIT | The file is the text |
| `etc/licences/seahash-LICENSE` | The `LICENSE` file of [seahash](https://gitlab.redox-os.org/redox-os/seahash) at commit `3088c5c912b7`, unchanged. It has no copyright line. | MIT | The file is the text |
| `etc/licences/LGPL-2.1.txt` | The text of the GNU Lesser General Public License 2.1, as gnu.org publishes it, unchanged. It is on the licence page and in the Linux download, for `blur.xml` ([decision record 0007](decisions/0007-blur-xml-under-the-lgpl.md)). | Its own: copies only | The file is the text |
| `etc/licences/accesskit-LICENSE-APACHE`, `accesskit-LICENSE-MIT` and `accesskit-LICENSE.chromium` | The licence files of [AccessKit](https://github.com/AccessKit/accesskit) at commit `6d0a5fef47a2`, unchanged; its published packages leave them out. The licence pages are made with these copies. | Apache-2.0, MIT and BSD-3-Clause | The files are the texts |

The `OFL.txt` files and `variable-font-OFL.txt` are the licence texts of the two font projects, unchanged. A licence text is its authors' own and never gets our header.

A file from another project is added only by the rules in [CONTRIBUTING.md](../CONTRIBUTING.md#code-and-files-from-other-projects), and gets a row in this table in the same pull request.

## Files from other projects that came with Servo

Servo's tree holds files from other projects too: the Web Platform Tests under `tests/wpt/tests`, for example, and the DejaVu and CSSTest fonts under `components/fonts/tests/support`. They keep the licences they came with. Each one's notice is where Servo left it, in the file or in a licence file near it. They are not listed here.

## What a published build has to carry (issue #179)

A binary that we publish carries the licence texts and notices that its parts ask for, and shows them in one place. This is what each licence asks for, and what meets it. Each row was built by an earlier issue (#187 to #190) except the NOTICE row, which issue #179 added, and the row for the list of towns, which issue #374 added.

| What the licences ask | What meets it | What fails when it is missing |
| --- | --- | --- |
| **MPL 2.0:** the source of the files under it, and where to get it | Each page says that the source is in the project's repository on GitHub, at the tag or commit of the build (`etc/about.hbs`; a release build puts its tag in with `etc/ci/licence_pages.py fill`) | The release build fails if a page does not name the tag, or still holds the word PLACEHOLDER ([releasing.md](releasing.md)) |
| **MIT, BSD, ISC, Zlib, Unicode, the font licences (OFL, Ubuntu) and the rest of the accepted list:** the copyright notice and the licence text | Written for every package of the build by `cargo about` from the package's own licence files, one page for each program (`PAGES` in `etc/ci/licence_pages.py`), kept checked in | `cargo about generate --fail` stops at a package whose licence is not in `accepted` in `about.toml`; `cargo deny` stops at it first (`allow` in `deny.toml`, the same list); a page that is not what `cargo about` writes now fails the `Dependencies` check |
| **Apache 2.0:** the licence text, and the NOTICE file of a package that has one (section 4(d)) | The text as in the row above. The NOTICE: `etc/ci/licence_pages.py` reads the packages of each program (for Linux and for Windows), and for one with an Apache licence and a `NOTICE` file at the top of its directory requires that the page holds every line of it | The `Dependencies` check fails, and says which package and what to do: put the file on the page through `about.toml`, or read it and add the package to `NOTICES_REVIEWED` with the reason. One package has such a file today (1 January 2027): `mzstd`, whose NOTICE is about its encoder. Only its decoder is built, so it is in `NOTICES_REVIEWED` |
| **The libraries that are not crates** (SpiderMonkey's own, AWS-LC, ANGLE, zlib, OTS, GLSL Optimizer, SQLite, jemalloc) | Parts of the template that stay only on the page of a program that lists the crate that holds each library; [licences-native.md](licences-native.md) lists them with versions | The check holds the pages of servoshell and preck-shell to the parts they need, and the page of preck-headless to none of them |
| **Creative Commons Attribution 4.0, for the list of towns:** credit to GeoNames, the licence's name and address, that the list was changed, and GeoNames' notice that its data comes without warranty | A part of the template, "The list of towns", that stays on the page of each program whose build holds the list | The check holds the page of a program that holds the list to that part, and the pages of the other programs to none of it |
| **Unicode License v3, for the CLDR data that our Boa holds** (the data that `Intl` reads, and the tables made from CLDR): the copyright notice and the licence text. The data is inside `boa_engine`, whose own licence file is Boa's and does not name it | A part of the template, "Unicode CLDR data in the JavaScript engine", with the licence file of `cldr-json` 48.2.1, that stays on the page of each program that lists `boa_engine` (none that is published does today) | The check holds the page of a build with the `boa` feature to that part, and the checked-in pages of SpiderMonkey's build to none of it. A move of the fork to another CLDR release looks at the copyright line |
| **MPL 2.0, section 3.2(a), for our changed versions** of Stylo, WebRender, cssparser, ipc-channel and mozangle, as of Boa: where the source of the changed files is | A paragraph of the template for each, with the address of our fork, on each page that lists a package of it | The `Dependencies` check reads the forks from `Cargo.lock` and fails if a page lists a package of one without its address |
| **The copyright notice where `cargo about` finds none** | An entry in `about.toml`, with a copy in `etc/licences/` where the package holds no file | The `Dependencies` check fails if a page lists a package under a text with `<year>`, `<owner>` or `<copyright holders>` that is not on `UNFILLED_REVIEWED` with a reason |
| **The fonts that come inside crates** (Cantarell and Iced-Icons; Inter is ours to name) | A part of the template for each font, which names the family, its notice and its licence | The release builds and the Windows check read the fonts out of the built program (`etc/ci/check_fonts.py`) and fail on a family that the page does not name |
| **Three lists from other projects:** the Public Suffix List (MPL 2.0), Chromium's HSTS preload list (BSD 3-clause), the Bluetooth blocklist (Apache 2.0) | The part "Lists from other projects" on each page of a program with the engine: origin, licence, source, that it was changed | The `Dependencies` check holds the pages of servoshell and preck-shell to it |
| **The notices of Rust's standard library** and the packages inside it | `COPYRIGHT-library.html` of the toolchain, in the folder `licences` of both downloads | `etc/ci/rust_notices.py` fails the build of a download without the file, or with the file of another version than `rust-toolchain.toml` names |
| **Shown in one place** | `preck-shell --licences` (opens the page; `--write-licences FILE` writes it), Settings → About → "Licences and notices" in a running window (opens the same page), `preck-headless licences` (writes it), and servoshell's own page `servo:license`; the same page is the file `LICENCES.html` beside the program in a package | The tests of both programs (`preck/headless/tests/licences.rs`; `cargo test -p preck-shell`, which includes that pressing the button of About asks the window to open the page) and the checks of the Windows download and of the release build |

The pages are generated from the build, not kept by hand: `python3 etc/ci/licence_pages.py write` writes them again after `Cargo.lock` changes, and [How the licence pages are made](building.md#how-the-licence-pages-are-made) says how.

The licence page travels with the program as `LICENCES.html`, and that is the notice for the list of towns too. No package format that has a field for the licence (a `.deb`, an `.rpm`, an installer's property) is built today; when one is, the field gets `CC-BY-4.0` added to whatever the program's expression is (`MPL-2.0 AND ... AND CC-BY-4.0`), for the packages whose program holds the list (issue #374). `CC-BY-4.0` is not added to `allow` in `deny.toml` or to `accepted` in `about.toml`: those are the lists for packages, and the list of towns is a data file.

## The icon font of Iced

`iced_graphics` puts the font `Iced-Icons.ttf` into the programs. It was looked for where its drawings come from (the history of [Iced's repository](https://github.com/iced-rs/iced) up to its commit `3997291f318a`, issue #2733): **it could not be found.** The font's own name table says "Copyright (C) 2020 by original authors @ fontello.com", so it was put together with Fontello from icon sets that Fontello offers, and neither a Fontello configuration file for it nor a commit message names them. The licence page says so and gives Iced's MIT licence, under which the crate is published.

## What this page does not cover

- **The crates that a build takes from crates.io and from Git.** They are not files of this repository. Which licences a crate may have is the `allow` list in `deny.toml`, and the `Dependencies` check holds every pull request to it ([checks/dependencies.md](checks/dependencies.md#dependencies)).
- **The name and the logo.** The licence covers the code and gives no right to them: see "Name and logo" in the [README](../README.md#name-and-logo).
- **The libraries that are not crates.** The C and C++ libraries that travel beside a build or are compiled into it (ANGLE, SpiderMonkey's own libraries, AWS-LC and the others; GStreamer only in a build for local testing, which is not published) are listed with their versions and licences in [licences-native.md](licences-native.md).
