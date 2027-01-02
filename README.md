<!-- A logo goes here once the browser has a name and a logo. Both are still to be chosen: see "The name is undecided" below. -->

<h1 align="center">A privacy-first web browser on a fork of Servo</h1>

<p align="center">
  A general-use web browser on an independent engine, with every part of the stack moving to Rust.<br>
  <strong>In early development: it is not a browser for daily use yet. The newest release is <a href="https://github.com/preck-dev/project-sisu/releases/tag/v0.9.1">0.9.1</a>. If you have an older one, replace it: 0.6.0 brought corrections for security and against crashes, 0.6.1 shows more pictures a second while a page scrolls, on Windows computers with a graphics card, 0.6.2 lays out pages that fit their parts to the width of a column, such as the results of a large search engine, 0.7.0 shows more pages as their makers meant them, 0.8.0 shows moving parts of a page more smoothly and moves tabs between windows, 0.8.1 shows the menus again, which 0.6.0 to 0.8.0 do not on computers with a graphics card, with 0.8.2 the mouse wheel always scrolls the page, 0.8.3 corrects that the browser could close while a screen reader reads a page, with 0.9.0 links that open a new tab, drop-down lists, message boxes, file fields and the right mouse button work on pages, and with 0.9.1 addresses under endings such as <code>.dev</code> are opened over HTTPS from the start, and a long page no longer costs more work after a key press.</strong>
</p>

<p align="center">
  <strong>To try it:</strong> on Windows (64-bit), download the zip from the <a href="https://github.com/preck-dev/project-sisu/releases/latest">newest release</a>, unpack it and run <code>preck-shell.exe</code>. It is an unsigned test build, so Windows may warn about it. On Linux (x86-64), releases from 0.8.3 on also have a <code>.tar.gz</code> (<a href="docs/shell.md#download-a-linux-build">what it needs</a>), or <a href="#quick-start">build it from source</a>.
</p>

<p align="center">
  <a href="https://github.com/preck-dev/project-sisu/actions/workflows/build-linux.yml?query=branch%3Adev"><img alt="Linux build and test on dev" src="https://img.shields.io/github/actions/workflow/status/preck-dev/project-sisu/build-linux.yml?branch=dev&label=Linux%20build%20and%20test&style=flat-square"></a>
  <a href="https://github.com/preck-dev/project-sisu/actions/workflows/build-windows.yml?query=branch%3Adev"><img alt="Windows build and test on dev" src="https://img.shields.io/github/actions/workflow/status/preck-dev/project-sisu/build-windows.yml?branch=dev&label=Windows%20build%20and%20test&style=flat-square"></a>
  <a href="https://github.com/preck-dev/project-sisu/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/preck-dev/project-sisu?label=release&style=flat-square"></a>
  <a href="LICENSE"><img alt="Licence: MPL 2.0" src="https://img.shields.io/badge/licence-MPL%202.0-blue?style=flat-square"></a>
  <a href="rust-toolchain.toml"><img alt="Rust version the build is pinned to" src="https://img.shields.io/badge/dynamic/toml?url=https%3A%2F%2Fraw.githubusercontent.com%2Fpreck-dev%2Fproject-sisu%2Fdev%2Frust-toolchain.toml&query=%24.toolchain.channel&label=Rust&style=flat-square"></a>
</p>

<p align="center">
  <a href="#status">Status</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#what-works-today">What works today</a> ·
  <a href="#what-is-planned">What is planned</a> ·
  <a href="#principles">Principles</a> ·
  <a href="#limitations">Limitations</a> ·
  <a href="#how-it-is-built">How it is built</a> ·
  <a href="#contributing">Contributing</a>
</p>

---

## What it is, and why

This project is a general-use web browser built on a fork of the [Servo](https://servo.org/) engine. It is made by Preck.Dev for people who put privacy and security first. The engine is the work of the Servo project ([credit to Servo](#credit-to-servo)).

The aim is a browser in which every part of the stack is written in Rust. That is not true yet: the parts of Servo that are still C or C++ are being replaced one at a time ([how it is built](#how-it-is-built)).

What sets it apart from Chromium-based browsers:

- **Independence:** an engine controlled by neither Google nor Mozilla.
- **Memory safety:** a Rust core, which removes a whole class of security bugs from the engine's own code.
- **A new-engine story:** something no Chromium reskin can claim.

The [roadmap](ROADMAP.md) commits it to no advertising, no paid features and no telemetry by default ([principles](#principles)). Windows is the first platform; Linux, macOS and Android follow ([roadmap, Platforms](ROADMAP.md#platforms)).

## Status

> [!WARNING]
> This is not a browser for daily use yet. The only downloads are unsigned test builds of the window, for Windows and Linux (x86-64). Everything else is built from source. Both are for developers and testers.

**The project is in phase 1 of its [roadmap](ROADMAP.md#phases), the all-Rust prototype, and some of phase 2's work has begun.**

**Releases.** The newest is [0.9.1](https://github.com/preck-dev/project-sisu/releases/tag/v0.9.1), which is 0.9.0 with a few corrections: after a key press or a smooth scroll a long page no longer makes the browser work more than before it, addresses under endings such as `.dev` and `.app` are opened over HTTPS from the start, and a turn of the wheel right after a page has loaded is not lost. [0.9.0](https://github.com/preck-dev/project-sisu/releases/tag/v0.9.0) was made from `dev` of 1 January 2027: links that open a new tab, drop-down lists, message boxes, file fields and the right mouse button work on pages, and a site embedded in another one gets no cookies. [0.8.3](https://github.com/preck-dev/project-sisu/releases/tag/v0.8.3) was 0.8.2 with one correction: before it, the browser could close while a screen reader reads a page. [0.8.2](https://github.com/preck-dev/project-sisu/releases/tag/v0.8.2) was 0.8.1 with one correction, the mouse wheel always scrolls the page. [0.8.1](https://github.com/preck-dev/project-sisu/releases/tag/v0.8.1) was 0.8.0 with a few corrections, most of all that the menus and the suggestions under the address field are seen again on computers with a graphics card. [0.8.0](https://github.com/preck-dev/project-sisu/releases/tag/v0.8.0) was made from `dev` of 29 December 2026: moving and fading parts of a page are smoother, a tab can be moved to another window, and no console window opens beside the browser. With [0.7.0](https://github.com/preck-dev/project-sisu/releases/tag/v0.7.0) the selector `:has()` works, and text that is cut off can end with "…". [0.6.2](https://github.com/preck-dev/project-sisu/releases/tag/v0.6.2) was [0.6.1](https://github.com/preck-dev/project-sisu/releases/tag/v0.6.1) with a few corrections: pages that use size container queries are laid out by them, a color or gradient in a `foreignObject` of a drawing is shown, and each window keeps to the rate of its own screen. 0.6.1 was [0.6.0](https://github.com/preck-dev/project-sisu/releases/tag/v0.6.0) with one change: on Windows computers with a graphics card the window no longer waits for the screen after each picture, so that more pictures are shown while a page scrolls. The newest has private windows, more than one window at a time, and a user name and password for a proxy. It keeps bookmarks, history, settings and the sign-ins of websites from one start to the next, has groups of tabs, and brings corrections for security and against crashes. **If you have an older release, download 0.9.1 and use it instead:** older ones do not get security fixes. The browser does not update itself and does not tell you about new versions. A release has a Windows zip of the window with its licence texts and a checksum file ([docs/shell.md](docs/shell.md#download-a-windows-build)); from 0.8.3 on it also has a `.tar.gz` for Linux ([docs/shell.md](docs/shell.md#download-a-linux-build)). Neither has audio or video. One person has tried a test build from the days before 0.5.0 on a real Windows computer: scrolling is smoother than before, and not yet as smooth as in the large browsers.

**On the `dev` branch** (the window is also in the release; the headless program is built from source):

- **A browser window, `preck-shell`,** with tabs, bookmarks, history, downloads, find in the page, zoom and settings ([what works today](#what-works-today)).
- **A headless program, `preck-headless`,** which loads pages with no window and can be driven over WebDriver ([docs/headless.md](docs/headless.md)).
- **A content blocker with no lists,** so nothing is blocked unless you give it a lists file of your own.
- **The first steps of the process split,** not on by default in the window and not a security boundary ([limitations](#limitations)).
- **The move to Rust:** text shaping and fonts are done; replacing the JavaScript engine is under way ([how it is built](#how-it-is-built)).

<p align="center">
  <a href="docs/shell.md"><img src="docs/images/window.png" width="720" alt="The browser window: one tab in the title bar, a toolbar with Back, Forward, Reload, an address field that says Not secure and a menu button, a test page with the heading Notification page, and a card with a notification in the lower right corner."></a><br>
  <em>The window on <code>dev</code> (Windows, 23 December 2026), as the automated check saw it: a test page served from the same computer, showing a notification it was allowed to show.</em>
</p>

| Phase | What is built | State |
| --- | --- | --- |
| 0. Engine choice | A measurement of Servo's source and a trial port to Boa | Done |
| 1. All-Rust prototype | The fork, every non-Rust part swapped, the split into processes, a headless mode and a minimal interface | **In progress** |
| 2. Usable browser | Tabs, bookmarks, settings, downloads, built-in ad blocking, the Windows sandbox lockdown | **Begun:** tabs, bookmarks, settings and downloads are in the window; the blocker has no lists; the Windows lockdown is a test lockdown, not audited |
| 3. Faster JavaScript | A baseline JIT for Boa | Not started |
| 4. Extensions and protected video | Extension support with our own store; DRM through PlayReady | Not started |
| 5. Calls and screen sharing (proposed) | WebRTC | Not started |

No dates are set. The full browser is not released publicly until it is stable; the headless version can be released earlier. The phases, their gates and the reasons are in the [roadmap](ROADMAP.md#phases).

## Quick start

The quick start is a build from source. Its steps are those of [docs/building.md](docs/building.md), [docs/headless.md](docs/headless.md) and [docs/shell.md](docs/shell.md), which have been followed by hand on Linux only (Debian 13, x86-64); the state of Windows is under [Limitations](#limitations). To look at the window on Windows without building, take the zip of the [newest release](https://github.com/preck-dev/project-sisu/releases/latest), or a test build of `dev` ([docs/shell.md](docs/shell.md#download-a-windows-build)).

**You need** `curl`, `git`, [`uv`](https://docs.astral.sh/uv/) and [`rustup`](https://rustup.rs/) (steps 1 to 4 of [docs/building.md](docs/building.md#steps)), an account that may use `sudo`, about 35 GB of free disk space, and about 7 GiB of memory for a build with 8 compiler jobs. [docs/building.md](docs/building.md#what-a-build-costs) has the measurements.

**1. Get the source and build.** This builds servoshell, which is Servo's test shell and holds the engine, and then the headless program.

```sh
git clone --filter=blob:none https://github.com/preck-dev/project-sisu.git
cd project-sisu
./mach bootstrap --yes
./mach build
./mach build -p preck-headless
```

`./mach bootstrap --yes` installs system packages and may ask for your `sudo` password. When it was measured on a machine with 8 processor threads, everything from installing the tools to the end of `./mach build` took a little over ten minutes ([docs/building.md](docs/building.md#what-a-build-costs)).

**2. Load a page with no window.** This writes a screenshot and the page's visible text.

```sh
target/debug/preck-headless load https://example.org/ --screenshot page.png --text page.txt
```

**3. Check that it all works.** The smoke test loads a handful of test pages and checks their text and pixels, runs the checks of content processes and of the first process's broker, and checks that a second run shares nothing with the first. It is the same test the automated checks run.

```sh
target/debug/preck-headless smoke
```

It prints one line for each check, 38 of them in the automated Linux check of `dev` on 24 December 2026. The start and the end are shown here:

```console
ok    canvas.html
ok    fetch.html
ok    fonts.html
ok    hello.html
...
ok    isolation: a second run shares no cookies, storage or cache
ok    broker: no content process asked for what it does not hold
smoke: 38 passed, 0 failed
```

The exit code is 0 when every check passed. Lines on the standard error say that the broker refused a request for a file; the test makes those requests on purpose.

**4. Open the browser window.** This builds the window and opens a page in it. It needs a display (X11 or Wayland) and no graphics card. Cargo builds the engine a second time for the window, which takes about as long as the first build, and a few minutes more for the window's own code; the disk space this adds has not been measured.

```sh
./mach build -p preck-shell
target/debug/preck-shell https://example.org/
```

Type an address and press Enter, click links, and go back, forward and reload with the buttons or with Alt+Left, Alt+Right and F5. Ctrl+T opens a tab, and Ctrl+, opens the settings. Text that is not an address is searched for with Brave Search, or another engine chosen in Settings, when you press Enter; nothing is sent while you type. The window is built without GStreamer, so `<audio>` and `<video>` play nothing in it. [docs/shell.md](docs/shell.md#using-it) says what the window does, and its sections say what is not there.

**Next:** [docs/headless.md](docs/headless.md) has every command and option, and says how to drive the engine from a WebDriver client of your own. Read its [security note](docs/headless.md#control-it-over-webdriver) first: the WebDriver server has no password, which is why it listens on `127.0.0.1` only by default. [docs/shell.md](docs/shell.md#building-and-running) has the commands for Windows and the window's self-check.

## What works today

Everything in this table is on `dev`, and each row links to where it is documented.

| What you can do | Documented in |
| --- | --- |
| Build the engine and its test shell from source on Linux | [docs/building.md](docs/building.md#linux) |
| Open a page in a window of our own, with an address bar, Back, Forward and Reload, and follow links with the mouse | [docs/shell.md](docs/shell.md#using-it) |
| Search the web with Brave Search or another engine chosen in Settings: type words in the address field and press Enter. While you type, a panel under the field says what Enter will do and offers open tabs, bookmarks and history from your computer; nothing is sent while you type | [docs/shell.md](docs/shell.md#using-it), [docs/design/ux/address-field.md](docs/design/ux/address-field.md#46-as-built) |
| Reach new tabs, bookmarks, history, downloads, zoom, find and settings from one menu. On Windows and Linux the tabs are in the title bar | [docs/design/ux/menu.md](docs/design/ux/menu.md), [title-bar.md](docs/design/ux/title-bar.md) |
| Open several pages in tabs, with the keys that Firefox and Chrome share, and have the tabs come back at the next start if you choose that | [docs/design/ux/tabs.md](docs/design/ux/tabs.md) |
| Keep bookmarks, history, settings and the sign-ins that sites remember from one start to the next, in a folder of your own account that Settings shows and opens | [docs/shell.md, Where the window keeps things](docs/shell.md#where-the-window-keeps-things-issue-1126) |
| Put tabs in groups with a name and a colour, by dragging or from the menu of a tab | [docs/design/ux/tab-groups.md](docs/design/ux/tab-groups.md) |
| Open several windows, and have them come back with their tabs at the next start if you choose that | [docs/design/ux/windows.md](docs/design/ux/windows.md) |
| Open a private window, which forgets the pages you visit, cookies and site data when the last one is closed. Its first page says what is kept and what it does not hide | [docs/design/ux/windows.md](docs/design/ux/windows.md#3-a-private-window) |
| Use no proxy, the system's (from environment variables) or one that you set, with a user name and password | [docs/design/proxy.md](docs/design/proxy.md) |
| Type into the fields of a page | [docs/shell.md, Typing into a page](docs/shell.md#typing-into-a-page-issue-331) |
| Keep bookmarks with the star in the address field, put them in folders, search them, and bring them in from or write them to the HTML file that Firefox and Chrome use | [docs/design/ux/bookmarks.md](docs/design/ux/bookmarks.md) |
| See the pages you visited in a page of history with a search, get them as suggestions in the address field, and clear what the browser has kept | [docs/design/ux/history.md](docs/design/ux/history.md) |
| Find text in a page, and zoom in and out | [docs/design/ux/find-and-zoom.md](docs/design/ux/find-and-zoom.md) |
| Download a file, with a button, a panel and a page of all downloads: pause, resume, cancel, retry, open and show in folder | [docs/shell.md, Downloads](docs/shell.md#downloads-issue-348) |
| Open a page of settings, search it, and change some of them (among them the colours, light or dark, the text size, the zoom, the keys and what opens at start). Others are left out, or change nothing yet | [docs/shell.md, Settings](docs/shell.md#settings-issue-285) |
| See on a button beside the address whether the page came over a connection that is not encrypted, and open a panel with what the site may do | [docs/shell.md, The site button and its panel](docs/shell.md#the-site-button-and-its-panel-issue-278) |
| Answer a site's question for notifications or the location, and see the notifications it was allowed to show. A site is told the place you chose in the settings. On Windows and Linux you can choose the system's location service instead | [docs/shell.md, Permission questions](docs/shell.md#permission-questions-issue-322) and [Notifications](docs/shell.md#notifications-issue-333) |
| Block requests with a lists file of your own, see how many were stopped, and turn blocking off for one site. No lists file is shipped | [docs/shell.md, The content blocker](docs/shell.md#the-content-blocker-issue-248) |
| See a page of the window's own when a page cannot be loaded or a certificate cannot be checked, and write a report about a site that does not work (nothing is sent) | [docs/shell.md, When a site does not work](docs/shell.md#when-a-site-does-not-work-issue-291) |
| Read the licences of the program, and where its source is, in the window | [docs/shell.md, The licences](docs/shell.md#the-licences-and-the-address-of-the-source) |
| Download a Windows build of the window, unsigned, from a release or from the automated checks | [docs/shell.md, Download a Windows build](docs/shell.md#download-a-windows-build) |
| Describe the window's controls to Windows' UI Automation, which screen readers read. A test program reads them in every pull request; nobody has tried a screen reader | [docs/shell.md, What a screen reader is given](docs/shell.md#what-a-screen-reader-is-given) |
| Load a page with no window and get a screenshot and its visible text | [docs/headless.md, Load a page](docs/headless.md#load-a-page-screenshot-and-text) |
| Drive the engine over WebDriver, with the program's own client or with any WebDriver client | [docs/headless.md, Control it over WebDriver](docs/headless.md#control-it-over-webdriver) |
| Get a fresh, isolated session for every run: no cookies, storage or cache shared between runs, and nothing read from or written to your own profile | [docs/headless.md, Isolation](docs/headless.md#isolation) |
| Run page content in content processes, apart from the first process. This is the default of `preck-headless` | [docs/headless.md, In several processes](docs/headless.md#in-several-processes) |
| Have the first process check what each content process asks of it: the network, storage, fonts, the clipboard, painting, canvas and WebGL. Some channels are not checked yet | [docs/design/process-broker.md](docs/design/process-broker.md) |
| Start content processes under a test lockdown (`--sandbox`): on Linux they cannot open a file, make a socket or start a program; on Windows they can also open no other process and no key of the registry, and cannot call into the window system. It is a test tool and not a security boundary, and nobody has audited either | [docs/headless.md, With the test lockdown](docs/headless.md#with-the-test-lockdown) |
| Test the headless program, its content processes and its isolation with one command that a script can rely on | [docs/headless.md, The smoke test](docs/headless.md#the-smoke-test) |
| Test the window with its own check, which uses it as a person would and can take a picture, in a virtual display if there is no screen | [docs/shell.md, The self-check](docs/shell.md#the-self-check-and-the-screenshot) |
| Have every pull request checked for style, dependencies and their licences, sign-off, lints, and a build with tests on Linux and on Windows | [docs/checks.md](docs/checks.md#the-checks) |

## What is planned

None of this exists yet, unless the row says otherwise. The phases are the [roadmap's](ROADMAP.md#phases).

| Planned | When |
| --- | --- |
| Our own interface, written from scratch in Iced. The window on `dev` has tabs, bookmarks, history, downloads, settings, find and zoom, and part of a [new design](docs/design/ux/main-window.md), and searches from the address field with Brave Search or another engine chosen in Settings; suggestions from a search engine, and a page's colour picker, are not there yet | Phases 1 and 2 ([roadmap, Architecture](ROADMAP.md#architecture)) |
| JavaScript on Boa and WebAssembly on Wasmtime, in place of SpiderMonkey. Under way ([how it is built](#how-it-is-built)) | Phase 1 ([roadmap, JavaScript](ROADMAP.md#javascript)) |
| Built-in blocking of ads and trackers, with Brave's [adblock-rust](https://github.com/brave/adblock-rust). The blocker is in the window; the lists, the job that makes the lists file and a release check are not built ([docs/design/blocker-lists.md](docs/design/blocker-lists.md)) | Phase 2 ([roadmap, Built-in ad blocking](ROADMAP.md#built-in-ad-blocking)) |
| A sandbox: content processes with almost no permissions, locked down on Windows first. A test lockdown on Linux and the token of the Windows design are on `dev`, behind `--sandbox`. The media process that audio and video need under a lockdown, and the security audit are not ([docs/design/process-lockdown-windows.md](docs/design/process-lockdown-windows.md), [docs/design/process-broker/454-media-process.md](docs/design/process-broker/454-media-process.md)) | Phase 2 ([roadmap, Sandboxing](ROADMAP.md#sandboxing)) |
| A baseline JIT for Boa, so that heavy web apps run at usable speed | Phase 3 ([roadmap, JavaScript](ROADMAP.md#javascript)) |
| Extensions, and protected video | Phase 4 ([roadmap, Features](ROADMAP.md#features)) |
| Calls and screen sharing | Phase 5, proposed ([roadmap, Features](ROADMAP.md#calls-and-screen-sharing-phase-5-proposed)) |
| The headless version for AI agents: the Chrome DevTools Protocol, a Model Context Protocol server, page text as Markdown | Later slices of the headless program ([docs/headless.md, What is not there yet](docs/headless.md#what-is-not-there-yet)) |
| The [first-run screen](docs/design/first-run.md) with the privacy notice and the terms, [crash reports](docs/design/ux/crash-reports.md) that are sent only if the person agrees, and checks for updates ([the updater](docs/design/updater.md)). Each is specified. The first-run screen is built; its steps with the notice and the terms are switched off until their texts are approved (the window's welcome page stands in for them), and a first start only asks for the search engine. The other two are not built | The first-run screen comes before the first public release ([roadmap, Privacy commitments](ROADMAP.md#privacy-commitments)). Automatic updates are not yet placed in a phase ([roadmap, Phases](ROADMAP.md#phases)) |
| Screen reader support on Windows. A route has been tried by a program, not yet by a person. It does not gate the first public release | Not yet placed in a phase ([docs/design/accessibility-route.md](docs/design/accessibility-route.md)) |

## Principles

**What the roadmap commits the project to** ([Privacy commitments](ROADMAP.md#privacy-commitments)). These describe the browser that is being built, so most of them cannot be tried yet:

- **Honest identification.** The browser names itself to websites and never poses as Chrome or Firefox.
- **No telemetry by default.** Crash reports are sent only if the person opts in.
- **No commercial pressure.** No advertising and no paid features. The default search engine is Brave Search, and a search arrangement with it is not ruled out.
- **Two protection modes,** User-friendly or Privacy first, chosen at installation.
- **Protected video is off until the person agrees,** and calls hide the person's IP addresses by default, once those features exist.
- **The first release** is in English only, and shows its terms and a privacy notice before first use. Screen-reader support does not gate it.

**How the interface should behave.** These are the principles of [docs/design/ux-direction.md](docs/design/ux-direction.md#51-principles), the direction the owner decided on 10 December 2026 ([the seven decisions](docs/design/ux-direction.md#7-decisions-for-the-owner)). The interface on `dev` is partly built, and it does not follow every principle yet; where it falls short, [docs/shell.md](docs/shell.md) says so.

- **Nothing to learn.** Where the large browsers agree, it does the same.
- **It serves the person in front of it and nobody else.** No part of the interface exists to earn, to keep, or to count.
- **Quiet.** It speaks first only when the person must decide something.
- **The interface itself sends nothing.** Only what the person asks for goes out.
- **Protection is shown in one place,** and can be switched off for one site.
- **It says what it cannot do,** in a plain sentence, not a blank page.
- **No choice is made for the person in the project's favour.** Every question has a "No" that is as easy as the "Yes".
- **Usable without a mouse and without sight.** WCAG 2.2 level AA is the measure.

## Limitations

The main ones. [docs/limitations.md](docs/limitations.md) has each in full.

- **It is not a browser yet.** No colour picker of a page (file fields, its message boxes, the list of a `<select>` and the menu of the right mouse button work), and Tab does not go through a page's links.
- **What you do is kept unencrypted on your computer,** in a folder of your account that Settings shows. Whoever can read your files can read it.
- **Nothing is blocked by default:** no blocker lists are shipped.
- **No updates and no crash reports,** and the first-run screen's privacy notice and terms are switched off. Watch the releases yourself.
- **There is no sandbox that holds, and there has been no security audit.** On Windows the window runs pages in content processes by default, which is no protection by itself; on Linux it runs the engine in one process. The test lockdowns are for testing.
- **Barely tried by people.** The downloads are unsigned test builds for Windows and Linux without audio or video. One person has tried the window on a real Windows computer, and nobody has followed the Windows build steps by hand. The Linux download has been tried by programs in containers, not by a person; the build from source is tested by hand on Debian 13 only.
- **JavaScript runs on SpiderMonkey (C++),** and will be slower on Boa, which has no JIT compiler.
- **Not every site will work.**
- **Screen readers get little of a page yet.** With a preference switched on, the headings, links and named regions of a page are offered to assistive tools on Windows. The text of pages, lists, images, tables and forms are not yet. This comes from Servo's accessibility support, which is in development. Nobody has tested it with a screen reader.

## How it is built

A browser is two parts: the engine that renders pages, and the interface around it ([roadmap, Architecture](ROADMAP.md#architecture)). The drawing shows the parts as they are today when `preck-headless` runs a page through servoshell, and the list under it says the same in words. Our own window, `preck-shell`, takes servoshell's place as the interface; on Windows it runs pages in content processes by default, which is no protection by itself, and on Linux it runs the engine in one process.

```mermaid
%%{init: {"flowchart": {"wrappingWidth": 400}}}%%
flowchart TB
    headless["preck-headless<br/>scripts and tests"]

    subgraph first["First process"]
        direction LR
        ui["Interface<br/>servoshell, or our<br/>own window, preck-shell"]
        api["Servo embedding API"]
        services["Engine services<br/>network, storage,<br/>fonts, painting"]
        broker["Broker<br/>checks what a content<br/>process asks for"]
        ui --> api --> services
        broker --> services
    end

    subgraph content["Content process: one for each tab and site"]
        direction LR
        page["Page code<br/>scripts, layout,<br/>style"]
        seam["preck-js, the seam<br/>the same names<br/>for two engines"]
        sm["SpiderMonkey, C++<br/>runs pages in every download"]
        boa["Boa and Wasmtime, Rust<br/>being built"]
        page --> seam
        seam --> sm
        seam -.-> boa
    end

    headless -->|WebDriver| first
    content <-->|messages| broker
```

- **Interface.** Ours is written from scratch in Iced, a native Rust toolkit that needs no browser engine. It is the window `preck-shell`, with its tabs, pages of its own and panels; the engine draws the page in software and the window copies the picture in, so that the interface can draw over the page ([docs/shell.md](docs/shell.md#how-the-page-gets-into-the-window)). `preck-headless` still reaches the engine through servoshell, Servo's test shell.
- **Engine.** Servo: layout and styling, page objects, networking, rendering. The interface drives it through Servo's embedding API.
- **Processes.** Page code runs in content processes, apart from the first process, which keeps the window, the network, storage, fonts and painting. `preck-headless` runs pages this way by default; servoshell started by hand does so only when asked, and `preck-shell` does so by default on Windows, not yet on Linux. The split by itself is no protection. In this mode the first process holds a broker (`preck/broker`): each content process gets channels of its own to the network, storage, fonts, painting and the rest, and the broker checks what comes through them against what the first process knows of that process. On Linux, `--sandbox` also stops a content process from opening files, making sockets or starting programs. The split and these checks are there; a confinement that holds is not ([docs/design/process-broker.md](docs/design/process-broker.md), [docs/design/process-split.md](docs/design/process-split.md), [limitations](#limitations)).
- **The JavaScript swap.** Servo's scripting code reaches the JavaScript engine through one crate of ours, `preck-js`. Built one way it passes SpiderMonkey through unchanged; built the other way it offers the same names on top of Boa. The plan has ten milestones ([docs/design/boa-swap.md](docs/design/boa-swap.md)). The first step of the tenth is done: since [#2209](https://github.com/preck-dev/project-sisu/issues/2209), `dev` is built with Boa. SpiderMonkey's build stays [one switch away](docs/building.md#building-with-spidermonkey) until one monthly merge of Servo has been taken on the new default, and only then is SpiderMonkey removed. [The gate for the switch](docs/design/boa-swap/gate.md) records what was measured, line by line, and what was still short.
  - **What loads on Boa today,** in the test shell servoshell, which a build of `dev` makes with Boa (Linux and Windows): classic and module scripts, workers, `postMessage` and WebAssembly are ported. A few things are not, the debugger of the developer tools among them ([docs/building.md](docs/building.md#building-with-spidermonkey)), and some sites are slower than on SpiderMonkey ([the gate](docs/design/boa-swap/gate.md)). **The downloads and releases still run on SpiderMonkey.**
  - **Speed,** measured on the scripts of 99 heavy sites in a test program, not as page loads: when the work on speed began, SpiderMonkey took 9.5 times less processor time than Boa on a first visit, and 53 times less on small hot loops. Since then Boa has become 3.4 times as fast on a first visit and 2.3 times on the loops, with one step switched on that is still off in the browser ([docs/design/boa-speed.md](docs/design/boa-speed.md), measured 23 December 2026).

### The move to Rust

| Part | Today | Replacement | State on `dev` |
| --- | --- | --- | --- |
| JavaScript and WebAssembly | SpiderMonkey (C++) | Boa and Wasmtime | Under way: `dev` is built with Boa, and SpiderMonkey is not yet removed. Pages in every download still run on SpiderMonkey ([plan](docs/design/boa-swap.md)) |
| Text shaping | HarfBuzz (C++) | HarfRust | The browser shapes with HarfRust, the only shaper since issue #70; HarfBuzz is out of the tree. The two were compared on the web platform tests and the target sites before it went ([plan](docs/design/shaping-harfrust.md), [comparison](docs/design/shaping-harfrust/comparison.md)) |
| Fonts | FreeType (C), on Linux | Skrifa | Done: fonts are read (`servo-fonts`) and glyphs are drawn (WebRender) with Skrifa, and FreeType has been out of the tree and the build since issue #108, with its notice off the licence pages. Fontconfig still gives the list of fonts on Linux. Windows and macOS keep their own system backends. The same change is made for Android, OpenHarmony and FreeBSD, which we do not build ([plan](docs/design/fonts-skrifa.md)) |
| Graphics | ANGLE (C++) | wgpu, already used by Servo | Not started |
| Media | GStreamer (C) | A Rust pipeline with Symphonia and rav1d, plus system decoders | Not started. Builds of the window carry no GStreamer, so they play no audio or video, and under the Linux lockdown a content process has no media library ([docs/design/process-broker/454-media-process.md](docs/design/process-broker/454-media-process.md)) |

The full table, with how realistic each swap is, is in the [roadmap](ROADMAP.md#rust-swaps).

### Design documents

The interface, the process split and its lockdowns, Boa, fonts, screen readers, the first-run screen, the blocker's lists, updates and the browser's own requests each have a design or a specification. [docs/design/](docs/design/README.md) lists the main ones and says what each is about. The decision records are in [docs/decisions/](docs/decisions).

## Roadmap

The plan, the phases, the engine choice and the project's commitments are in [ROADMAP.md](ROADMAP.md). The websites the browser aims to work on are listed in [docs/measurements/compatibility-target-sites.csv](docs/measurements/compatibility-target-sites.csv).

## Credit to Servo

This repository is a GitHub fork of [Servo](https://github.com/servo/servo). The engine is the work of the [Servo project](https://servo.org/) and its contributors, and we are grateful to them. This project is not part of Servo and is not endorsed by it.

## The name is undecided

The browser does not have a name yet. The name used in the repository's address is a working codename only, and it is not the name of the product. The name, and the domain that goes with it, are still open questions in the [roadmap](ROADMAP.md).

## Contributing

Contributions are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md) first. Everyone taking part is expected to follow the [Code of Conduct](CODE_OF_CONDUCT.md). To report a security problem, follow [SECURITY.md](SECURITY.md) and do not open a public issue.

## Who maintains this repository

The person who created this repository is somewhat technically challenged. Until someone capable can take over, the repository is managed mainly by AI agents. They write most of the code and documentation, and they review, test and merge pull requests, including pull requests from outside contributors. The owner sets the direction and makes the decisions that only the owner can make. If you are able and willing to help maintain the project, please say so in an issue.

## Licence

The project's own files are under the [Mozilla Public License 2.0](LICENSE), the same licence as Servo. Our new files carry a Preck.Dev copyright notice and the licence notice; [docs/licences.md](docs/licences.md) covers the files that cannot carry one. Servo's files keep their own headers and notices. A few files come from other projects and keep their own licences; the same document lists them.

## Name and logo

The licence covers the code. It gives no right to use the names or logos of the project or of Preck.Dev (section 2.3 of the licence). The browser has no name yet. When it has one, a trademark policy in this repository will say how the name and the logo may be used. The intention is that a changed version that is passed on to others uses a name and a logo of its own.
