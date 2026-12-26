<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Building

This page says how to build the engine and its test shell, servoshell, from this repository, and what a build costs in time, disk space and memory.

The engine here is still Servo's, unchanged (see the [README](../README.md)). It is built the way Servo is built: with `mach`, the Python program at the root of the tree. The steps are Servo's own,[1][2] written out in full, with what we found when we followed them.

| Platform | State |
| --- | --- |
| Linux, x86-64 | **Tested.** The steps under [Linux](#linux) were followed from nothing on a fresh installation of Debian 13 on 9 December 2026. servoshell built and rendered a test page. The automated checks also build and test it on Ubuntu 24.04 in every pull request ([checks.md](checks.md)). |
| Windows, x86-64 | **Built and tested in the automated checks**, on GitHub's hosted `windows-2022` runner, in every pull request ([checks.md](checks.md#windows-build-and-test)). **Not tested by hand**: the steps under [Windows](#windows) have not been followed on a freshly installed Windows. [Windows](#windows) says what the automated build does and does not show. |
| Anything else | Not tested by us. Servo's instructions for macOS, Android and other systems are in the Servo Book.[1] |

## Linux

### What you need

- **An x86-64 machine running Linux.** We tested Debian 13 and nothing else. At the commits we built, `./mach bootstrap` installs the system packages itself on Debian, Ubuntu and Raspbian (with `apt-get`), on Fedora and CentOS (with `dnf`) and on Void Linux (with `xbps-install`).[3] On any other distribution, install the packages by hand from the lists in the Servo Book.[2]
- **An account that may use `sudo`.** One step installs system packages.
- **A network connection.** The steps download from GitHub, crates.io, the servers of Rust and of uv, and your distribution's package mirror.
- **About 35 GB of free disk space.** The steps below added 31 GB to a fresh system.
- **Memory to match the number of compiler jobs.** With 8 jobs at once, the build's processes needed 7 GiB at the peak. We measured that under a limit of 12 GiB. The figures are under [What a build costs](#what-a-build-costs).

No display and no graphics card are needed to build, or to render a page to an image file.

### Steps

The commands are for Debian and Ubuntu. On another distribution, only step 1 differs: install `curl` and `git` with its package manager.

1. Install `curl` and `git`.

   ```sh
   sudo apt-get update
   sudo apt-get install -y curl git
   ```

2. Install `uv`, which `mach` uses to fetch the right Python and its packages.

   ```sh
   curl -LsSf https://astral.sh/uv/install.sh | sh
   ```

3. Install `rustup`, which fetches the Rust toolchain. The `-y` at the end accepts the installer's defaults without asking.

   ```sh
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
   ```

4. Make both available in the shell you are using. Opening a new terminal does the same.

   ```sh
   . "$HOME/.local/bin/env"
   . "$HOME/.cargo/env"
   ```

5. Clone the repository. `--filter=blob:none` downloads the full history but leaves the contents of old files on the server until they are needed.

   ```sh
   git clone --filter=blob:none https://github.com/preck-dev/project-sisu.git
   cd project-sisu
   ```

6. Install everything else the build needs. `--yes` answers the package manager's questions; leave it out to be asked. You may be asked for your `sudo` password.

   ```sh
   ./mach bootstrap --yes
   ```

7. Build servoshell.

   ```sh
   ./mach build
   ```

   The build ends with `Succeeded` and the time it took. The program is `target/debug/servoshell`.

8. Check the result: render a small page to an image, without opening a window.

   ```sh
   printf '%s\n' '<!DOCTYPE html><title>Build check</title><h1 style="color: green">It works</h1><p id="p">The script did not run.</p><script>document.getElementById("p").textContent = "The script ran: 6 x 7 = " + 6 * 7;</script>' > /tmp/build-check.html
   ./mach run -d -- --headless --exit --output /tmp/build-check.png file:///tmp/build-check.html
   ```

   `/tmp/build-check.png` must show a green heading, "It works", and below it the line "The script ran: 6 x 7 = 42".

### What the steps do

- **Step 3** installs the newest stable Rust as well. The build does not use it: `rust-toolchain.toml` pins the version the tree needs (1.99.1 at the commits we built), and step 6 fetches that one.
- **Step 5** gives you the repository's default branch.
- **Step 6** does three things: it installs the system packages listed in [`python/servo/platform/linux_packages/`](../python/servo/platform/linux_packages) with the distribution's package manager, it installs the pinned Rust toolchain, and it installs the tools `cargo-binstall`, `cargo-nextest`, `taplo`, `cargo-deny`, `cargo-about` (at the exact version that [`python/servo/platform/base.py`](../python/servo/platform/base.py) names) and Servo's linter `crown` into `~/.cargo/bin`. `cargo-about` writes the licence pages; you need it only to change them, not to build ([How the licence pages are made](#how-the-licence-pages-are-made)).
- On Debian 13, step 6 says that it is skipping `libgstreamer-plugins-good1.0-dev`, "as it doesn't exist in this OS version". The build succeeds all the same. The build does not use FreeType (it was taken out of the tree in issue #108): the list names no FreeType package, and a machine without the FreeType headers builds as well as one with them. Debian's `libfontconfig-dev` pulls the headers in anyway, because its pkg-config file lists FreeType as a requirement, but nothing in the build reads them: it was built here, and its tests were run, with the headers' directory hidden (a mount namespace with nothing in `/usr/include/freetype2`).
- **Step 7** makes a debug build, which is `mach`'s choice when no other is named: not optimised, with debug information. It runs as many compiler jobs at once as the machine has processor threads. It does not compile SpiderMonkey, the JavaScript engine; the build downloads it ready-made.
- **Step 8** uses `./mach run -d`, which starts the debug build. Everything after the lone `--` goes to servoshell. `--headless` draws without a window, `--output` writes the page to an image file, and `--exit` ends the program once the page has loaded. In the check of this page, which was not run from a desktop session, it also printed `error: XDG_RUNTIME_DIR is invalid or not set in the environment.` The image was written correctly all the same.

### If the build runs out of memory

Give `mach` a smaller number of jobs, for example `./mach build -j 4`. The figures below were measured with 8. We have not measured other numbers.

### Not covered here

- **The licence pages.** A program shows the licences of the packages it is built from. How those pages are made, and what to do when `Cargo.lock` changes, is under [How the licence pages are made](#how-the-licence-pages-are-made) below.
- **The style checks** that every pull request must pass, and the builds and tests that the automated checks run, with their times, are in [checks.md](checks.md).
- **Optimised builds** (`./mach build --release`) and **the Web Platform Tests** (`./mach test-wpt`) are described in the Servo Book.[1] The automated checks have built a release build once on each system (14 min 49 s on Linux and 23 min 44 s on Windows, on 4-core runners), and have not run the Web Platform Tests; see [checks.md](checks/what-runs.md#what-runs-on-every-pull-request-and-what-does-not). The unit tests (`./mach test-unit`) run in every pull request, with times in the same page.

## What a build costs

All figures are for a debug build with 8 jobs, measured on 9 December 2026.

**The machine.** A fresh, minimal installation of Debian 13 with no display and no graphics card, limited to 8 processor threads, 12 GiB of memory and 4 GiB of swap. The processor is an AMD Ryzen 7 5800X (8 cores, 16 threads), which was doing other work at the same time. Its storage compresses files, so the disk figures below are the sizes of the files themselves (`du --apparent-size`), not the space they took on that disk.

**The commits.** Two builds were made, each from a fresh clone and each in its own fresh installation:

| | Commit | What it was |
| --- | --- | --- |
| Baseline build | `c3d7023`, the tip of `main` at the time | The first build, made by following Servo's instructions.[2] |
| Check of this page | `87fd0ea`, the tip of `main` and of the default branch at the time | A second build, made by a script that took the command blocks of steps 1 to 8 out of this file and ran them unchanged, as an ordinary user with `sudo`, on a system that had none of the tools. |

Neither commit changes the engine. `c3d7023` is Servo at `5118b4a`, the commit this repository was forked at, plus three commits of ours that add or replace documents and add one data file. `87fd0ea` is three commits later: they remove Servo's `.github/` directory and pull request template, add our own three check workflows and their documentation, and empty one list in `servo-tidy.toml`, the settings of the style check.

**Time.**

| Step | Baseline build (`c3d7023`) | Check of this page (`87fd0ea`) |
| --- | --- | --- |
| 1 to 4: `curl`, `git`, `uv`, `rustup` | not timed | 12 s |
| 5: clone | 1 min 22 s | 1 min 20 s |
| 6: `./mach bootstrap --yes` | 5 min 23 s | 3 min 51 s |
| 7: `./mach build` | 5 min 58 s | 4 min 56 s |
| 8: render the test page | 1 s | 1 s |
| **All eight steps** | | **10 min 20 s** |

Steps 1 to 6 download a great deal, so their times depend on the connection. Step 7 compiled 838 crates in both builds. In the baseline build it used 28 minutes of processor time.

**Memory**, during step 7:

| | Baseline build | Check of this page |
| --- | --- | --- |
| Peak memory of all the build's processes together, without the file cache | 6.9 GiB | 6.8 GiB |
| Processes stopped for lack of memory | none | none |

The first row is what has to fit in memory and swap. It was read every two seconds, so a shorter peak may have been missed. With the file cache counted as well, use reached the 12 GiB limit in both builds; the system gives the cache back when programs need the memory.

**Disk**, after step 8 of the check of this page:

| | Size |
| --- | --- |
| The clone: the working tree | 0.7 GiB |
| The clone: `.git` | 0.4 GiB |
| `target/`, the build output | 18.8 GiB |
| of which `target/debug/servoshell` alone | 2.1 GiB |
| `.venv/`, the Python environment that `mach` makes | 0.2 GiB |
| `~/.rustup`, the two Rust toolchains | 3.5 GiB |
| `~/.cargo`, the downloaded crates and the tools | 1.4 GiB |
| `~/.cache` and `~/.local`, `uv` and the Python it fetched | 0.4 GiB |
| The 836 system packages that steps 1 and 6 installed | 3.0 GiB |
| **Everything the eight steps added to the disk** | **28.9 GiB (31.0 GB)** |

The last row was measured on the whole disk, before step 1 and after step 8. It is a little more than the sum of the rows above it, because it also counts the package manager's own files.

**Phase 0.** The roadmap's figures for Servo's source code were measured at `0ed16f7`, which is 22 commits before `5118b4a`. Phase 0 counted the source and did not build it, so it left no build figures to compare these with. These are the first.

## Windows

**If you only want to try the programs, you do not need to build them.** Every merge into `dev` leaves a Windows test build for download, unsigned, for 7 days: see [Download a Windows build](shell.md#download-a-windows-build). The rest of this section is for building them yourself.

**This repository is built on Windows in the automated checks, and has not been built by hand.** Every pull request builds and tests it on GitHub's hosted `windows-2022` runner (Windows Server 2022), and the job passes ([checks.md](checks.md#windows-build-and-test)). The steps below are Servo's, read from the Servo Book[4] and from the tree; nobody has followed them on a freshly installed Windows 10 or 11. What the automated job did differently is under [What the automated build shows](#what-the-automated-build-shows).

### What Servo's instructions require

1. Install `uv` and `rustup`. In `rustup`'s installer, choose "Quick install via the Visual Studio Community installer".
2. Make sure `winget` is present. The Servo Book says that it should already be there on Windows 10 from version 1809 and on Windows 11.
3. In the Visual Studio Installer, have these components installed:
   - Windows 10 or 11 SDK, version 10.0.19041.0 or newer
   - MSVC v143, the Visual Studio 2022 C++ x64/x86 build tools, latest version
   - C++ ATL for the latest v143 build tools (x86 and x64)
4. Open a new shell, so that `cargo` is found.
5. In the clone, run `.\mach bootstrap`, then `.\mach build`.

At the commits we built, `.\mach bootstrap` on Windows does the following, according to [`python/servo/platform/windows.py`](../python/servo/platform/windows.py):

- It installs CMake, LLVM, Ninja and the WiX command line tools (version 7.0.0.0) with `winget`, and adds LLVM to the user's `PATH`.
- It downloads `moztools` 4.0 and GStreamer 1.22.8 from Servo's `servo-build-deps` releases into `target\dependencies`. The GStreamer installers ask for administrator rights.

[`.cargo/config.toml`](../.cargo/config.toml) makes Windows builds link with `lld-link.exe` and compile C and C++ with `clang-cl.exe`. Both come with LLVM.

The Servo Book lists problems people have met on Windows, with their fixes: a clone on a case-sensitive file system, a 32-bit `rustup` host, short (8.3) file names switched off, and Visual Studio build tools that are not the latest.[4]

### What is known to work

Servo's own checks built Servo for Windows at `5118b4a`, the commit this repository was forked at, on 9 December 2026. Three jobs named "Windows Build" succeeded, with the profiles `checked-release` (twice) and `production`. Each ran `.\mach build --use-crown --locked --profile <profile>` and then `.\mach smoketest`, and one also ran the unit tests.[5] Going by the labels of the jobs and by Servo's workflow file, they ran on Servo's own build machines, from an image named `servo-windows10` that is prepared in advance. They do not show that the steps above work on a freshly installed Windows.

Our tree differs from `5118b4a` only in documents, one data file, the workflow files under `.github/`, one list in the settings of the style check, and the removal of Servo's pull request template, so we expect the same result. We have not checked it.

### What the automated build shows

The workflow `Windows build and test` ([`.github/workflows/build-windows.yml`](../.github/workflows/build-windows.yml)) first passed on 9 December 2026, on pull request #30, and it runs on every pull request. On the runner (4 processor cores, 16 GB of memory):

- **The debug profile builds on Windows.** The job runs `.\mach build --media-stack dummy --use-crown --locked` (without GStreamer since issue #269; [Building with GStreamer](#building-with-gstreamer)) with `RUSTFLAGS=-D warnings`, in the debug profile, which is what this page uses on Linux. It ends without a warning in our crates. (The jobs ask for line tables only instead of full debugging information, with `CARGO_PROFILE_DEV_DEBUG=line-tables-only`: see checks.md.) A release build (`--release`) also built, once, in 23 min 44 s.
- **What it ran.** `.\mach smoketest` (Servo's, passes), `preck-headless smoke` (the headless smoke test of [headless.md](headless.md), six checks, all pass, so the headless program works on Windows as well as on Linux), and `.\mach test-unit`: 1,109 tests run and pass, one skipped by the settings in `.config/nextest.toml`.
- **Build time.** 8 min 20 s to 18 min 9 s for the debug build on the runner (six measurements, over several configurations and several runners), and 31 min 40 s for the whole job at its last measurement, which includes fetching the crates and GStreamer (3 min) and building and running the unit tests (11 min). Details are in [the figures of earlier runs](checks/history/times.md).
- **Memory.** This is the tight figure: the job has come close to the 16 GiB the runner has. Four runs measured the lowest memory available, sampled every five seconds ([run ids](checks/history/times.md#runner-usage)): 4,077, 3,031, 4,557 and, on the final head of pull request #30, **748 MiB** of 16,379 MiB, which is about 15.3 GiB in use (15,631 MiB, about 95%). All four passed, but the margin is about 0.7 GiB at worst, and between runs it varied by a factor of six. (Windows counts the file cache it can give back as available, so the real squeeze is a little worse than the figure suggests.) If a run fails for lack of memory, [checks.md](checks.md#how-long-they-take) proposes `.\mach build -j 3`, `CARGO_BUILD_JOBS=3` for the tests, and then `CARGO_PROFILE_DEV_DEBUG=0`; none of those has been tried.
- **Disk.** 43 GB were in use on `D:` at the end of the job, where the code and the build output are.

**What it does differently from the steps above, and so what it does not show:**

- It does not run `.\mach bootstrap`. That command installs CMake, LLVM, Ninja and the WiX tools with `winget`, and the runner has no `winget`. The runner has CMake 3.31.6, Ninja 1.13.2 and LLVM 20.1.8 already (read on 9 December 2026), and the job installs only the two things that `.\mach bootstrap` would have added: the Rust toolchain (`rustup toolchain install`) and GStreamer (`.\mach bootstrap-gstreamer`, which downloads it from Servo's `servo-build-deps` releases). WiX is for the installer, which no job builds.
- The Visual Studio 2022 build tools, the Windows SDK and the ATL components of the steps above were not checked one by one. The build found what it needed on the runner and succeeded; the runner's image documents what it carries.[6]
- It does not run `.\mach package`, so the installer is not built.

### What is not known

- Whether the steps above, followed from nothing on a clean Windows 10 or 11 with `winget`, give a working build of this repository. They are Servo's, and Servo's own checks built the same code on their own machines.[5]
- Windows on ARM, and a 32-bit Windows.
- Whether the build is possible on a machine with less memory than the runner's 16 GB: the peak above is between 11.5 and 15.3 GiB for the whole job (four runs; 15.3 GiB, 748 MiB available, on the latest). A developer's machine with 8 GB would need fewer compiler jobs, probably `.\mach build -j 2` or 3, which has not been tried.

## How the licence pages are made

Each program that is published (`servoshell`, `preck-shell` and `preck-headless`) carries a page that lists the packages it is built from, with their licences. The pages are written by [`cargo-about`](https://github.com/EmbarkStudios/cargo-about), from the template `etc/about.hbs` and the settings in `about.toml`, **for each program separately**: from the packages and the features that that program's manifest asks for. A program that does not build Boa does not list it, and one that does, does. The pages are checked in, so that a build needs no `cargo-about`:

| Program | Manifest it is made from | Page |
| --- | --- | --- |
| `servoshell` | `ports/servoshell/Cargo.toml` | `resources/resource_protocol/license.html` |
| `preck-shell` | `preck/shell/Cargo.toml` | `preck/shell/LICENCES.html` |
| `preck-headless` | `preck/headless/Cargo.toml` | `preck/headless/LICENCES.html` |

**When you change `Cargo.lock`, a manifest's dependencies or features, `about.toml` or `etc/about.hbs`,** write the pages again and commit them with the change. You need `cargo-about` (`./mach bootstrap` installs the version this tree is written for) and Cargo's cache must hold the crates (`cargo fetch --locked`, or any build):

```sh
python3 etc/ci/licence_pages.py write   # writes the three pages
python3 etc/ci/licence_pages.py check   # what the Dependencies check runs: fails when a page is stale
```

The `Dependencies` check runs the second command on every pull request ([checks/dependencies.md](checks/dependencies.md#dependencies)). **Why the pages are checked in, with a check, and not made in the build:** the programs contain their page (servoshell's resource protocol serves its page; `preck-shell` and `preck-headless` will compile theirs in, which #190 adds), so it has to exist before the program is compiled, on a machine that has no `cargo-about`; and a page that is in the repository can be read in a review. The cost is a check that fails when a dependency changes, which is the point of it.

**The tag in the page.** The template's opening paragraph has a place for the tag or commit that the source is at. In the pages that are checked in it says "named in the release that holds this build". A release build puts its tag there before it compiles, with `python3 etc/ci/licence_pages.py fill <tag>`, which needs no `cargo-about`; `docs/releasing.md` has the step.

**A package with no licence text of its own.** A package whose published files hold no licence file (the `iced_*` packages that preck-shell is built from are examples) would get the licence's standard wording with a blank for the copyright notice. `about.toml` has an entry for each, which takes the text from the package's repository, at the commit named in the package, and checks it against a SHA-256 sum. Add an entry in the same way when a page shows `<year> <copyright holders>` for a package whose licence needs the notice.

## Running pages in content processes

The window, `preck-shell`, runs its pages in its own process unless it is started with `--multiprocess`:

```sh
./mach build -p preck-shell
target/debug/preck-shell --multiprocess
```

With the option the engine starts `preck-shell` again with `--content-process` for the pages, and a tab whose process ends shows the page for a crashed tab while the other tabs go on. It is off by default. The processes are locked down only with `--sandbox`, which implies `--multiprocess` ([what it holds](shell.md#the-lockdown-of-content-processes---sandbox-issue-1171)); nothing here is a security boundary (`docs/design/process-broker.md`). The page tests in `preck/shell/tests` run this way when `PRECK_SHELL_TEST_MULTIPROCESS` is set ([checks.md](checks/window-processes.md#the-window-with-pages-in-content-processes)).

## Building with GStreamer

**A published build has no GStreamer.** The download and the release zip are built with `--media-stack dummy`, as decided on issue #191 ([licences-native.md](licences-native.md#4-gstreamer-the-decision) says why). The engine then has its dummy media back end: `<audio>` and `<video>` elements play nothing, and `canPlayType` answers `""` for every type. Build with GStreamer only to test media on your own machine, and do not hand such a build to anyone: GStreamer is under the LGPL, and a copy that carries it asks for what that page lists.

`./mach package` refuses to make a package for Windows or macOS with a GStreamer older than 1.24.9, in which a race in `playbin3` now and then ends the process ([issue #1487](https://github.com/preck-dev/project-sisu/issues/1487)). It asks the GStreamer library itself for its version. The versions that `mach` downloads today (1.22.8 for Windows, 1.22.3 for macOS) are older, so for now it makes no such package with GStreamer in it, and none for macOS at all, whose package always takes the installed GStreamer along. A release that is to have media needs newer downloads first.

| Program | Without GStreamer | With GStreamer, for local media testing |
| --- | --- | --- |
| `servoshell` | `./mach build --media-stack dummy` | `./mach build` (GStreamer is Servo's default) |
| `preck-shell` | `./mach build -p preck-shell` (GStreamer is off by default) | `./mach build -p preck-shell --features media-gstreamer` |

On Windows the same commands begin with `.\mach`, and each of them needs `--media-stack dummy` for a build without GStreamer, because `.\mach build` otherwise looks for an installed GStreamer and copies its 86 DLLs beside the program (`.\mach build --media-stack dummy -p preck-shell`, as the automated checks do). A build with it needs `.\mach bootstrap-gstreamer` first, which downloads GStreamer 1.22.8 from Servo's `servo-build-deps` releases and asks for administrator rights. On Linux `./mach bootstrap` installs the system's GStreamer packages (step 6 above), and nothing is copied beside the program. For a build of one package (`-p`), `mach` hands the features named with `--features` to Cargo as they are (it does not add the engine's own features there, because the package may not have them).

A build with GStreamer does not play HLS or DASH addresses, and has no WebRTC: GStreamer is not let near the network ([media/gstreamer-plugins.md](media/gstreamer-plugins.md)).

To see which one you have, load the probe page, which prints what the engine says about media:

```sh
target/debug/preck-headless load docs/media-probe/media-probe.html --text -
```

Without GStreamer every `canPlayType` line ends in `""`, and the output is the file `docs/media-probe/media-probe.expected.txt`; the checks compare it with that file. With it, most types answer `"probably"` or `"maybe"`: in the team's build container (Debian 13, GStreamer 1.26 from the system, 11 December 2026) eleven answered `"probably"`, four (`audio/mpeg`, `audio/wav`, `audio/flac` and the HLS list) `"maybe"`, and H.265 `""`. `MediaSource`, `MediaKeySystemAccess`, `VideoDecoder` and `RTCPeerConnection` are not defined either way.

## Building with Boa, the experimental engine

**What it is.** The plan in [design/boa-swap.md](design/boa-swap.md) moves the browser's JavaScript engine from SpiderMonkey to Boa, a JavaScript engine written in Rust. SpiderMonkey stays the default until milestone 10 of that plan. Since issue 14 of milestone 4 ([design/boa-swap/milestone-4.md](design/boa-swap/milestone-4.md)) the whole of `servoshell` builds on Boa.

**How to make it.** Do steps 1 to 6 above, then:

```sh
./mach build --features boa
```

The program is `target/debug/servoshell`, as in step 7. `./mach build --release --features boa` makes an optimised one in `target/release`. Nothing else is needed: the build downloads no SpiderMonkey, and compiles Boa and Wasmtime (the engine's WebAssembly, run by an interpreter) from source. A Boa build and a SpiderMonkey build share the same `target` folder, and Cargo keeps what each compiled: switching between them rebuilds the crates that differ (the engine's, `script`, `layout`, `servo` and `servoshell`), not the rest. Check it without building with `cargo check -p servoshell --no-default-features --features boa,default_engine,media-gstreamer`, which is what the automated checks run.

**What `mach` does with `--features boa`.** The Boa build is the default build with the engine swapped, so `mach` passes `--no-default-features` and the default features without `js_jit` and `spidermonkey` (which `servoshell`'s `default_base` holds), as it does for `--media-stack dummy`. `--features js_jit`, `--features spidermonkey` and `--use-crown` are refused with a message: `js_jit` lifts the ban on new machine code that content processes keep on Boa, with both engines on the build is SpiderMonkey's only, and `crown` lints SpiderMonkey's garbage collection and is not run on Boa. A debug build also asserts that a handle to a DOM object is cloned and dropped only on the thread that owns its heap (risk R10 of the plan: the count of a handle is not atomic, and layout reads the DOM through `LayoutDom`, which holds no count); a release build checks nothing and pays nothing for it.

**The browser window** (`preck-shell`, [#1829](https://github.com/preck-dev/project-sisu/issues/1829)) has the two features of `servoshell`, `spidermonkey` (the default) and `boa`. Name the package and leave its default features out; with both engines on, the build is SpiderMonkey's:

```sh
./mach build -p preck-shell --no-default-features --features window,boa
```

The automated checks build it so on Linux and Windows, find no `mozjs` crate in it (`cargo tree`), and run its self-check (`--check`), the two checks of tabs and the check of downloads, in one process and with content processes, and the self-check once under `--multiprocess --sandbox`. **Left out:**

- **The page tests of `preck-shell` run on Boa only on Windows,** in content processes under the ban on new machine code (issue #1870). Three are ignored on Boa: `blocker_no_tab` (Boa starts no shared worker yet, milestone 7), `less_motion_page` and `permission_page` (a frame of another site cannot reach its parent's window yet, milestone 6e). `zlib_names` has no test on Windows; when the tests were run once on Linux, with pages in one process, it failed, as its control looks for the zlib that SpiderMonkey brings.
- **The window's other checks are not run on Boa,** among them the title bar and UI Automation checks on Windows.
- **No release package.** The release zip and the download are SpiderMonkey's. For a try on Windows, a push to `dev` keeps a debug build of the window on Boa for 14 days (the artifact `windows-try-build-boa-<sha>` of `Windows build and test`), with the licence page of its own build.

**What it does not do yet.** It builds (issue 14 of milestone 4), shows pages without script (issue 15) and runs classic scripts ([#614](https://github.com/Preckster/project-sisu/issues/614), the first issue of milestone 5); do not expect more.

- **Classic scripts only.** The build-check page of step 8 and a page of inline and external scripts (`docs/design/boa-swap/pictures/build-check-scripts.html`) load on the Boa build, in one process and in a content process under `--multiprocess --sandbox`, and render the same PNG, byte for byte, as a page that shows the expected text without a script (`docs/design/boa-swap/pictures/check-page.sh` renders and checks them; the Linux job runs it, and the Windows job since issue #633; both check the ban on new machine code, Windows since issue #1870). A timer that is set by a callback after its script has finished gets the default fetch options, not that script's. The page is told nothing of rejections in code that a script with muted errors made from a string (`build-check-muted.html`, [#767](https://github.com/preck-dev/project-sisu/issues/767)); it also hears none from a function that is `eval` itself with a text bound to it and that the browser calls, except as a timer. An error in a string that such a script gives to `setTimeout` is muted too, where SpiderMonkey and the specification tell the page of it: Boa goes by the file, and the string shares it with the script that set the timer. A content security policy and Trusted Types decide what `eval` and the function constructors compile, as on SpiderMonkey (`build-check-eval.html`, `build-check-trusted-eval.html`; [#630](https://github.com/Preckster/project-sisu/issues/630)).
- **Much of script is still a stub,** marked with the milestone of the plan that ports it. A stub that script can reach throws a `NotSupportedError` that names the milestone, and the page goes on ([#631](https://github.com/Preckster/project-sisu/issues/631)): `import()`, JSON, CSS and text modules, and with them the parts of import maps that need them (6c), and `new SharedWorker()`, `serviceWorker.register()` and `CSS.paintWorklet`, which start no thread (7). `docs/design/boa-swap/pictures/build-check-stubs.html` tries each. A page has no `SharedArrayBuffer` and no `Atomics`, as in the SpiderMonkey build, until workers are ported. The callbacks of a `FinalizationRegistry` run, each registry's in a task of its page after a collection ([#705](https://github.com/preck-dev/project-sisu/issues/705)); in the SpiderMonkey build they never do, which the language allows. Any other stub panics with its file and line (`js::boa_stub!`). `python3 docs/design/boa-swap/measure/stub_count.py --scripting` counts both kinds: 6 when this was written, none of them for milestone 5: 4 for modules (6c), 1 for workers (7), and 1 for an array buffer over memory that the engine does not own, which WebGPU uses (6a).
- **No debugger.** The developer tools lose the debugger panel, evaluating in the console, the parameter names of a function in a console preview and the stack of `console.trace()`; they keep the inspector, the style sheets, the console's messages and the timeline (decision D7 of the milestone's document).
- **No memory figure for the engine.** `about:memory` reports the Rust side of the DOM and not Boa's heap.
- **No packages.** The release zip and the download are built with SpiderMonkey (the try build of the window, above, is no release).

**What it costs.** Compared with the SpiderMonkey build, in the team's build container with 4 compiler jobs: see the pull request of issue #443 (time, peak memory and the size of the two programs, debug and release).

## Sources

- [1] https://book.servo.org/building/building.html — The Servo Book: Building
- [2] https://book.servo.org/building/linux.html — The Servo Book: Building for Linux
- [3] [`python/servo/platform/linux.py`](../python/servo/platform/linux.py) — what `./mach bootstrap` does on each distribution
- [4] https://book.servo.org/building/windows.html — The Servo Book: Building for Windows
- [5] https://github.com/servo/servo/actions/runs/48297877970/job/148283962713, https://github.com/servo/servo/actions/runs/48306137123/job/148311267648 and https://github.com/servo/servo/actions/runs/48306137123/job/148311289687 — Servo's three "Windows Build" jobs for `5118b4a`
- [6] https://github.com/actions/runner-images/blob/win22/20261129.381/images/windows/Windows2022-Readme.md — the software on the `windows-2022` image the checks ran on (image version 20261129.381.1)
