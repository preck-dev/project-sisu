<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Limitations

What the browser cannot do yet, in full. The short list is in the [README](../README.md#limitations). This is about the `dev` branch; a release may have less.

## The window

- **It is not a browser yet.** The window of ours, `preck-shell`, has tabs, bookmarks, history, downloads, find, zoom and settings, and a page can be typed into. Words typed in the address field are searched for with Qwant when Enter is pressed, and nothing is sent while you type; there is no other search engine to choose and there are no suggestions from Qwant. The list of a `<select>` opens with a press of the pointer. It shows a page's `alert`, `confirm` and `prompt`, opens the system's file window for a file field, and has a menu on the right mouse button; it has no colour picker. On Linux, the system's file window of a private window is opened as an ordinary one: it may remember the file or the folder chosen there (this was not looked at). In that menu a picture itself cannot be copied yet (only its address), a `blob:` picture cannot be saved, a saved picture whose address has no ending (`/photo?id=3`) gets none, because the server's name and type are not used, and "Save page" saves the page's HTML alone. A page may open a new tab for a click or a key press, and always as a tab, never a small window; Ctrl held during a click opens the tab behind, but not always while the keyboard is outside the page. There is no way past a certificate warning. Tab does not go through a page's own links. Most kinds of failed load cannot be told apart yet, and some settings are left out or change nothing yet. [docs/shell.md](shell.md#using-it) says what the window does, and the "not there" lists of its sections say more.
- **What the window keeps is not encrypted, and part of it is written only when the window closes.** Bookmarks, history, settings and site storage are written as they change; cookies and the list of sites that asked for encrypted connections when the window is closed, so a window that is killed keeps those of the last orderly close. "Clear browsing data" removes entries and does not overwrite the disk ([docs/design/ux/data-folder.md](design/ux/data-folder.md)).
- **Nothing is blocked by default.** The content blocker is built, but no lists are shipped. The window blocks nothing unless it is started with a lists file of your own ([docs/shell.md, The content blocker](shell.md#the-content-blocker-issue-248)).
- **No updates and no crash reports.** They are specified and not built. The first-run screen is built and switched off until its texts are approved ([docs/design/first-run.md](design/first-run.md)). The browser does not tell you about a new release.
- **Hardly anybody has used the window on a real screen.** One person has tried a test build from the days before 0.5.0 on a real Windows computer. Scrolling is smoother than before there, and not yet as smooth as in the large browsers; the rest was not gone through step by step. Otherwise the window was tried in a virtual display on Linux, and its self-check runs in the automated checks on Linux and on Windows. Different graphics cards, Wayland, a high-resolution display and the rest of the window on Windows are not tested by hand ([docs/shell.md, Where it was tested](shell.md#where-it-was-tested)).
- **The location from the system's service has not been seen working.** It is a choice in the settings, off until the person turns it on. The automated checks use a stand-in for the service; on Windows the check asks the real one, but the machine it runs on has no location service that is on ([docs/checks.md](checks.md#windows-build-and-test)).

## Downloads and systems

- **The only downloads are unsigned test builds:** for Windows the zip of a release and the builds of the automated checks, and for Linux (x86-64) the `.tar.gz` of a release from 0.8.3 on. They have no audio or video, Windows may warn about them, and as far as we know only one person has tried one on a real Windows computer. There is no installer, and nothing to download for macOS or ARM.
- **The Linux download has been tried only by programs, in containers** of Ubuntu 22.04, 24.04 and 26.04, Debian 12 and 13 and Fedora, in a virtual X server and in a Wayland compositor without a screen. It has not been tried with a graphics card or its driver, on a real screen or in a desktop session. It takes its libraries from the system ([docs/shell.md](shell.md#download-a-linux-build)).
- **The build from source on Linux is tested by hand on Debian 13 only. Windows is built and tested by the automated checks only:** nobody has followed the build steps by hand on a freshly installed Windows. Other systems are not tested by us ([docs/building.md](building.md)).

## The engine

- **It is not all Rust yet.** JavaScript in every download still runs on SpiderMonkey (C++), and the list of fonts on Linux, graphics and media still use C and C++ libraries ([the move to Rust](../README.md#the-move-to-rust)).
- **JavaScript will be slower after the swap.** Boa has no JIT compiler; one is planned for phase 3. The measurements are in [docs/design/boa-speed.md](design/boa-speed.md).
- **Not every site will work.** Servo cannot carry a daily-driver browser yet, so early versions handle a narrower set of sites and widen as the engine matures ([roadmap](../ROADMAP.md)).
- **Sites can still follow a person in part.** A site embedded in another one gets and sets no cookies and has no lasting storage, on by default, so a sign-in or a payment inside another page may not work until the person allows it for that site. The HTTP cache and connections are not yet kept apart by the site in the address field. A private window refuses always. The panel says that cookies and data were refused whenever the page sent for something of another site, also if that site would have set none ([docs/design/third-party.md](design/third-party.md)).

## Security

- **There is no sandbox that holds, and there has been no security audit.** `preck-headless` runs pages in content processes by default. `preck-shell` does on Windows, unless Settings or `--one-process` turn that off ([what changes](shell.md#pages-in-content-processes-issue-2584)); **that alone is no protection against a harmful page**. On Linux it runs the engine in one process, so none of the rest of this point applies to it there unless it is started with `--multiprocess` or `--sandbox` ([what `--sandbox` holds in the window](shell.md#the-lockdown-of-content-processes---sandbox-issue-1171)). A broker in the first process checks most of what a content process asks of the network, storage, fonts, the clipboard, painting, canvas and WebGL. The lockdowns are off unless asked for with `--sandbox`. On Linux it stops a content process from opening files, making sockets and starting programs. On Windows a content process can open nothing by name, start no program and not call into the window system ([what that shape holds and does not](design/process-lockdown-windows.md#515-the-switch-945)). These are test tools, not a security boundary. WebGPU and some channels of workers are not checked, the other gaps are listed in [section 6 of the broker's design](design/process-broker.md#6-what-is-left), and the lockdown that the Windows design proposes cannot run the engine yet ([docs/design/process-lockdown-windows.md](design/process-lockdown-windows.md)). Under the Linux lockdown a page cannot play audio or video. The roadmap requires an independent security audit before the browser is described publicly as security-first ([roadmap, Sandboxing](../ROADMAP.md#sandboxing)).

## The headless program

- **It is a first slice:** one page per run, a screenshot of the window area and not of the whole page, and more ([docs/headless.md, What is not there yet](headless.md#what-is-not-there-yet)).

## Screen readers

- **Screen readers get little of a page yet, and nobody has tested it with one.** What a page gives, and what may be said of it, is in [the study](design/accessibility-page-content.md#8-how-honest-a-claim-can-be). The route for the window on Windows was tried by a program that asks what a screen reader would be told, not by a person ([docs/design/accessibility-route.md](design/accessibility-route.md)). Until that changes, this project does not say that pages are ready for screen readers.
