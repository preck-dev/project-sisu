<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Headless mode

`preck-headless` runs the engine with no window, driven by scripts. It loads a page, writes a screenshot and the page's text, and can be controlled over WebDriver. It is the test harness for phase 1: every change to the engine can be tried through it from a script, on a machine with no display.

It is the first slice of the headless version for AI agents. What the later slices add is listed under [What is not there yet](#what-is-not-there-yet).

## What it is

`preck-headless` is a small program in `preck/headless/` (the package `preck-headless`). The name is neutral on purpose: the product has no name yet, and package names follow [the layout decision](decisions/0001-servo-fork-layout.md#5-layout).

It does not contain the engine. It starts Servo's own test shell, servoshell, which Servo already builds with a headless mode (`--headless`) and a WebDriver server (`--webdriver`), and it talks to that over WebDriver. Almost nothing in Servo was changed: the WebDriver server now listens on the loopback address by default, servoshell has an option to choose another address (see [the security note](#control-it-over-webdriver)), and, asked by the variable `PRECK_WEBDRIVER_ANNOUNCE`, the server says on standard error where it listens. For each run it:

1. starts a new servoshell process with `--headless`, a WebDriver port (0: the system picks a free one as the engine binds it), `--multiprocess` (unless `--single-process` is given, see [In several processes](#in-several-processes)), `--temporary-storage` and a throw-away profile directory (see [Isolation](#isolation));
2. waits until this engine has said where its server listens, so that it never talks to the server of another engine (issue #1371: two runs side by side could get one port, and one then took the other's session), opens a WebDriver session, loads the page, and reads the page's title, address and text and takes a screenshot;
3. closes the session, asks servoshell to exit (`DELETE /session/<id>/servo/shutdown`, a Servo extension to WebDriver) and deletes the profile.

The WebDriver client is written in the crate (a few hundred lines on top of the standard library's TCP sockets), so the crate needs no HTTP library. It adds no dependency that Servo does not already have: `base64`, `image`, `serde_json` and `tempfile` are in the workspace already.

## Building

Build servoshell and the program, both in the debug profile, as in [building.md](building.md):

```sh
./mach build                       # servoshell
./mach build -p preck-headless     # this program
```

Both end up in `target/debug/`. The program looks for `servoshell` in the directory it is in. Use `--servoshell PATH` or the environment variable `PRECK_SERVOSHELL` to name another one (for example a release build).

## Using it

### Load a page: screenshot and text

```sh
target/debug/preck-headless load https://example.org/ --screenshot page.png --text page.txt
```

```console
$ target/debug/preck-headless load preck/headless/tests/pages/hello.html --window-size 800x600
url:        file:///.../preck/headless/tests/pages/hello.html
title:      Hello
screenshot: screenshot.png (18383 bytes)
text:       text.txt (36 bytes)
$ cat text.txt
It works

The script ran: 6 x 7 = 42
```

- The argument may be an address or the name of a local file.
- `--screenshot` and `--text` default to `screenshot.png` and `text.txt`. `--text -` writes the text to standard output instead.
- `--window-size WxH` sets the size of the page area (default 1024x740), which is the size of the screenshot. `--timeout SECONDS` limits the loading of the page (default 60).
- The text is the page's visible text, as the engine's `innerText` gives it for the `<body>`. Hidden elements are not in it.
- The exit code is 0 when the files were written, 1 when the page could not be loaded or the engine did not start, 2 for a mistake in the command. Nothing is written when the page could not be loaded.
- **What "could not be loaded" means.** Servo does not report a failed load to WebDriver: it shows its own error page ("Error loading page") and says the navigation worked. So the program looks at the page after loading, and treats it as a failed load when the title is "Error loading page" and the body is the one paragraph "Could not load the requested page: …". Connection refused, DNS failure and the like are caught this way:

  ```console
  $ target/debug/preck-headless load http://127.0.0.1:59999/
  preck-headless: the page could not be loaded: http://127.0.0.1:59999/: client error (Connect)
  $ echo $?
  1
  ```

  An HTTP error status is **not** a failed load: a server's own 404 or 500 page is a page, and WebDriver does not report the status. A page made to look exactly like Servo's error page cannot be told from it. `element` and `smoke` use the same check.
- A file name that does not exist (and is not an address with a scheme such as `https://`) is an error that says so, exit code 1.

### Control it over WebDriver

There are two ways.

**With the program's own client.** `element` opens a session, navigates, reads one element and closes the session, and shows the traffic on standard error:

```console
$ target/debug/preck-headless element preck/headless/tests/pages/text.html h1
> POST /session {"capabilities":{"alwaysMatch":{}}}
< 200 {"value":{"sessionId":"4a52…","capabilities":{…}}}
> POST /session/4a52…/timeouts {"pageLoad":60000}
< 200 {"value":null}
> POST /session/4a52…/url {"url":"file:///…/text.html"}
< 200 {"value":null}
> POST /session/4a52…/element {"using":"css selector","value":"h1"}
< 200 {"value":{"element-6066-11e4-a52e-4f735466cecf":"…"}}
> GET /session/4a52…/element/…/text
< 200 {"value":"Headings and lists"}
> DELETE /session/4a52…
< 200 {"value":null}
> DELETE /session/4a52…/servo/shutdown
< 200 {"value":null}
Headings and lists
```

**With any WebDriver client.** `webdriver` starts an isolated engine and leaves its WebDriver server running, for a client of your own (Selenium, a script, `curl`).

> **Security: the WebDriver server has no password.** It can navigate to `file:` addresses, so anyone who can reach its port can drive the engine and read the files that the user running it can read. For that reason it listens on the loopback address, `127.0.0.1`, by default: only programs on the same machine can connect. `load`, `element` and `smoke` start the same server for the few seconds a run takes, on a free port, and also only on the loopback address.
>
> **`--address IP` makes it listen elsewhere, and that is dangerous.** `webdriver --address 192.0.2.10` (a real address of this machine) or `--address 0.0.0.0` (every address of this machine) lets other machines that can reach the port drive the engine and read local files, for as long as the server runs. Use it only on a network you trust or behind a firewall, and stop the server when you are done. The program prints a warning when you do this. `::1` (the IPv6 loopback address) is safe. The server listens on one address: for both `127.0.0.1` and `::1` you need two servers.
>
> This is done with a small change to Servo's own files, a new servoshell option `--webdriver-address` (default `127.0.0.1`); the program passes it for you. Servo itself, started by hand as `servoshell --webdriver=PORT`, now also listens on the loopback address only. `webdriver` prints the address the server really listens on, as servoshell reports it.

```console
$ target/debug/preck-headless webdriver --port 4444 &
WebDriver server ready: listening on 127.0.0.1:4444
Connect to http://127.0.0.1:4444 from this machine.
Isolated profile; it is deleted when the server stops (shutdown request, Ctrl-C or SIGTERM).
$ curl -s -X POST http://127.0.0.1:4444/session -H 'Content-Type: application/json' \
    -d '{"capabilities":{"alwaysMatch":{}}}'
$ curl -s -X POST http://127.0.0.1:4444/session/$SID/url -H 'Content-Type: application/json' \
    -d '{"url":"file:///…/hello.html"}'
$ curl -s -X POST http://127.0.0.1:4444/session/$SID/element -H 'Content-Type: application/json' \
    -d '{"using":"css selector","value":"#p"}'
$ curl -s http://127.0.0.1:4444/session/$SID/element/$EID/text
{"value":"The script ran: 6 x 7 = 42"}
$ curl -s -X DELETE http://127.0.0.1:4444/session/$SID
$ curl -s -X DELETE http://127.0.0.1:4444/session/$SID/servo/shutdown     # stops the engine
```

Servo's server refuses a POST without `Content-Type: application/json` ("Invalid Content-Type"); a WebDriver library sets it by itself, `curl` does not.

One server serves one session at a time and is one engine process: everything done in it shares one profile. Start a new `webdriver` for a new, clean one.

**Stopping it.** Any of these stops the engine and deletes the profile: the shutdown request above, Ctrl-C, or `kill` (SIGTERM) of the `preck-headless webdriver` process. On Linux the engine is also ended when `preck-headless` itself dies in any way, including SIGKILL (the engine ignores SIGTERM, so it is sent SIGKILL by the kernel when its parent goes). On other systems a `preck-headless` that is killed with SIGKILL leaves the engine running. Stop that one with the shutdown request. After SIGKILL of `preck-headless` on any system, the profile stays in the temporary directory.

### The licences and the address of the source

```sh
target/debug/preck-headless licences                  # writes LICENCES.html in the current directory
target/debug/preck-headless licences --output FILE    # writes FILE (a name that ends in .html opens in any browser)
target/debug/preck-headless licences --output -       # prints the page on standard output
```

A published build has to carry the licences of its parts and say where its source is (issue #190, from the licence review, #173). `licences` writes the page of third-party licences: the packages that `preck-headless` itself is built from, with their licences and their copyright notices, and the tag or commit that the source of the build is at. **The page is inside the program.** The command starts no engine, looks for no servoshell, opens no connection and needs no other file, so it works with no network and on a machine where nothing else has been installed. `--help` ends with the address of the source and names the command.

- **A plain file beside the program.** A package holds the same page as a file, `LICENCES.html` (with several programs in one package, `LICENCES-<program>.html`), next to the program, for a person who has not started it (rule FN7 of [the first-run screen](design/first-run.md#52-the-rules)). The Windows download and the zip of a release get it from `etc/ci/collect-windows-build.ps1`. No package of `preck-headless` is made yet, so only the page that is inside the program exists today.
- **The engine has a page of its own.** `preck-headless` starts a servoshell, which is another program, with its own page (`resources/resource_protocol/license.html`, shown by servoshell). A package that holds both holds both pages.
- **How the page is made and kept true** is in [building.md](building.md#how-the-licence-pages-are-made): `preck/headless/LICENCES.html` is written by `cargo-about` from this program's own packages, and the `Dependencies` check fails when it is out of date.
- **Tests.** `preck/headless/tests/licences.rs` runs the program as a person does and checks that the page that comes out lists the package `preck-headless` (as a package entry with a version, not as a word) and says that the program starts `servo` as a separate program, which is what "names Servo" means for this program, since it does not contain the engine and its page has no `servo` package, that `--output -` prints it, that the help names `licences` and the address of the source, and that a mistake is a usage error. They are part of `cargo test -p preck-headless`.

## Isolation

**The guarantee.** Every run starts its own engine process with its own, empty, throw-away profile. Two runs share no cookies, no local or session storage and no HTTP cache, and nothing a run does is read from or written to the user's own profile. Runs are checked one after another; running several at once has not been tested.

**How it is done**, in `preck/headless/src/shell.rs`:

- one new servoshell process per run, with `--temporary-storage`, which tells it to keep no storage or cache on disk;
- `--config-dir` points inside the run's profile, so servoshell reads no preferences of the user's. Four engine preferences are switched on, as in the browser window. The first is `dom_intersection_observer_enabled`, without which some sites stay empty (issue #656). A page learns from it what it could already work out from where its elements are and how large its view is. A frame of another origin does learn one thing that it could not measure itself, as in other browsers: how much of its own elements is in the view. It gets no `rootBounds`, and its `rootMargin` and `scrollMargin` do not count, so it cannot find out the size of the window or where it is in the page. A frame that runs apart from its page (one of another site, or sandboxed) is told by the page that embeds it which part of the frame's own viewport can be seen, and nothing else (check 41 of [the broker](design/process-broker.md)); until it has been told, nothing in it is in view. `dom_web_animations_enabled` is on too, for `Element.animate` and `getAnimations`, without which some sites show no dialogue or menu (issue #663). The third is `dom_fontface_enabled`, for `FontFace` and `document.fonts.load`: an application that calls the latter while it builds its page stops there and leaves the page empty (issue #2078). A font that a script makes is loaded like a font of a style sheet, and `load` and `check` look only at the page's own faces, not at the system's fonts. The fourth is `layout_css_backdrop_filter_enabled`, so that a bar or a dialogue with `backdrop-filter` blurs what is behind it (issue #2758; the browser window has this one on only where the graphics card draws the pages);
- `HOME` and the XDG (and Windows) directory variables point inside the profile too, so that nothing falls back to a default location outside it. The files that other libraries keep there (font and graphics-driver caches) land in the profile as well and are deleted with it;
- the profile is deleted when the run ends.

**How it was checked.** The smoke test (below) has an isolation check. It uses a probe page, served by the test's own local web server, that reports what it finds from an earlier visit and then leaves a cookie, local storage, session storage and a script that the server lets the browser cache for a day.

1. Run 1, a new engine: first visit, the probe finds nothing. Second visit, in the same run, it finds its own cookie and storage. This is the control: it shows that the probe can see what it leaves, so that "nothing found" later means something.
2. Run 2, another new engine process, same server, same address: the probe must find no cookie, no local or session storage, and the server must see the script requested again, without a validator (`If-None-Match` or `If-Modified-Since`), which a client that kept a copy would send.

A check that can only pass proves little, so it was also run the other way. `--profile-dir DIR` keeps the profile in `DIR` and so switches the isolation off. With it, the same check fails, as it should:

```console
$ target/debug/preck-headless smoke --profile-dir /some/empty/directory
…
FAIL  isolation: a second run shares no cookies, storage or cache
        run 2 found cookie = "seen" left by run 1, expected "none"
        run 2 found localStorage = "seen" left by run 1, expected "none"
smoke: 5 passed, 1 failed
```

What this does **not** show:

- IndexedDB, service workers, the Cache API and other kinds of storage are not probed.
- With the isolation off, only the cookie and local storage were seen to persist. The HTTP cache did not: servoshell keeps it in memory, so the cache part of the check has no positive control. It will notice a cache that persists, but it has not been seen to.
- Things outside the engine are shared by every program on the machine: the operating system's DNS cache, the network, the clock, the file system that `file:` pages read.

## The smoke test

One command, with the exit code a workflow needs:

```sh
target/debug/preck-headless smoke
```

```console
ok    fetch.html (1.4 s)
ok    hello.html (1.1 s)
ok    layout.html (1.1 s)
ok    text.html (1.1 s)
ok    a page that cannot be loaded is reported as an error (0.6 s)
ok    isolation: a second run shares no cookies, storage or cache (2.0 s)
smoke: 6 passed, 0 failed
```

The time at the end of a line is what that check took, so a check that has become slower shows in the log. Exit code **0**: every check passed. **1**: a check failed (the lines above say which and why). **2**: the test could not run (no servoshell, no pages, a mistake in the command). The run takes a few seconds.

`smoke` starts a local web server for the pages in `preck/headless/tests/pages/` and loads each `name.html` in a new engine. Each page has a `name.expect` file next to it with the rules for its text and screenshot:

```text
contains: It works          the page text has these words (whitespace is not compared)
not-contains: did not run   the page text does not have these words
pixel: 50 50 #336699        the screenshot has this colour at x=50, y=50 (each channel +-2)
blank-ok                    the screenshot may have only one colour
skip-on: windows            the page is not run on that operating system (a name of `std::env::consts::OS`); the line of the test says "skipped"
```

A page also fails, with no rule written, if its screenshot is not a PNG or has only one colour, which is what a page that did not render looks like. A page without a `.expect` file, or without a rule that expects something, fails too. To add a page, add the two files.

**A page may finish after its load event.** A page that waits for a `fetch` or a timer is not complete when WebDriver says it has loaded. So the test reads a page again every 100 ms, for up to 10 seconds, until its rules hold, and judges the last reading. A page that is right at once costs no time; a page that is wrong takes the 10 seconds to fail. When a rule about the text fails, the report ends with the text that was read. `fetch.html` makes certain that this is used: it asks the test server to hold `data.json` back for 300 ms (`?delay=300` in the address), so the data arrives after the load event in every run. With the waiting taken out (`PAGE_PATIENCE` set to zero in `preck/headless/src/smoke.rs`), the page fails, as it should:

```console
FAIL  fetch.html
        the page text does not contain "Fetched: Grüße from the test server (3 items)"
        the page text was "Waiting for data.json"
```

The test did read each page only once at first. That went well as long as the answer was faster than the test, and then failed once on Windows in several processes ([design/process-split.md](design/process-split.md), 2.6). `load` and `element` still read once.

Besides the pages, one check loads an address that nothing listens on and requires an error, not a page (see [Load a page](#load-a-page-screenshot-and-text)).

The pages test text and scripts (`hello`), layout with flexbox and grid and exact colours (`layout`), the network and `fetch` with non-ASCII text, answered after the load event (`fetch`), and text extraction (`text`).

**It fails on a broken page.** `preck/headless/tests/broken/` has a page that is wrong on purpose. The test must fail on it:

```console
$ target/debug/preck-headless smoke --pages preck/headless/tests/broken --skip-isolation
FAIL  broken.html
        the page text does not contain "Everything is fine"
        pixel 50,50 is #000000, expected #336699
        the page text was "This is not what the test expects"
ok    a page that cannot be loaded is reported as an error
smoke: 1 passed, 1 failed
$ echo $?
1
```

Other options: `--out DIR` saves each page's screenshot and text, which is useful as a workflow artefact; `--pages DIR` tests another directory; `--page NAME` (may be repeated) runs only that page and no other check; `--skip-isolation` leaves the isolation check out.

Calling it from a workflow takes the two builds above and this command. The automated checks do so: the workflows `Linux build and test` and `Windows build and test` build both programs and run `smoke` (with content processes, the default), and then `smoke --single-process` (below), on every pull request ([checks.md](checks.md)). The program's own unit tests, which need no engine, are run with `cargo test -p preck-headless`, and the Linux job runs them too.

### In several processes

By default page content runs in content processes, apart from the servoshell process: the program passes servoshell its own `--multiprocess`, and each page then runs in a content process, a second copy of servoshell that the first one starts. This is the default of every command (`load`, `element`, `webdriver` and `smoke`), so that what is tested is what the browser will do. What that mode does today, and what it lacks, is in [design/process-split.md](design/process-split.md).

`--single-process`, which every command takes, gives the old behaviour: the engine is one process, servoshell, with every page in a thread of it. `--multiprocess` is still accepted and means the default; it cannot be combined with `--single-process`.

```console
$ target/debug/preck-headless smoke
ok    fetch.html
ok    hello.html
ok    layout.html
ok    text.html
ok    upload.html
ok    a page that cannot be loaded is reported as an error
ok    multi-process: the page runs in a content process, and none is left behind
ok    multi-process: killing the engine leaves no content process behind
ok    isolation: a second run shares no cookies, storage or cache
smoke: 9 passed, 0 failed
$ target/debug/preck-headless smoke --single-process
ok    fetch.html
ok    hello.html
ok    layout.html
ok    text.html
ok    upload.html
ok    a page that cannot be loaded is reported as an error
ok    isolation: a second run shares no cookies, storage or cache
smoke: 7 passed, 0 failed
```

The extra check is there because the pages alone would not notice a servoshell that ignored the option: they look the same from one process. It loads a page, lists the content processes of the engine (the children of servoshell started with `--content-process`), requires at least one, stops the engine, and requires that they are gone within 5 seconds. The list comes from `/proc` on Linux and from PowerShell (`Get-CimInstance Win32_Process`) on Windows. On other systems the check fails, saying that it cannot look. With `--single-process` the check does not run.

A second check does the same for an engine that is **killed** instead of asked to stop (`kill -9` on Linux, `TerminateProcess` on Windows, which is also what a crash or the task manager does). It loads a page, lists the content processes, kills servoshell without ending anything else, and requires that none of the listed processes is running within 5 seconds. It passes because the engine ties each content process to itself: on Linux with the parent-death signal, on Windows with a job object that kills its processes when servoshell's handle to it closes (`components/constellation/process_lifetime.rs`, issue #87, `docs/design/process-split.md` gap G10). Without that, the content processes stay running with no parent, and the check fails and ends them itself. On Windows this run is the only test of it.

**It fails without content processes.** With the line that passes `--multiprocess` to servoshell taken out of `preck/headless/src/shell.rs`, the default run gave:

```console
FAIL  multi-process: the page runs in a content process, and none is left behind
        servoshell was started with --multiprocess, but it has no content process: the page ran in the servoshell process itself
smoke: 6 passed, 1 failed
```

Two things to know about this mode:

- **A servoshell that is killed takes its content processes with it** (issue #87; before it, they stayed running, as measured in the design document). The program stops the engine through WebDriver, which ends them all. When it has to kill servoshell instead, it still ends the content processes it finds, on Linux only, as a second safeguard. A `preck-headless` that is itself killed with SIGKILL ends servoshell on Linux (the parent-death signal), and servoshell then ends its content processes; on Windows it leaves servoshell running.
- **Isolation is unchanged.** Cookies, storage and the HTTP cache stay in the servoshell process, not in the content processes, and the isolation check passes in both modes.

### With the test lockdown

`--sandbox`, which every command takes, passes servoshell its own `--sandbox` (issue #92, [design/process-lockdown-linux.md](design/process-lockdown-linux.md)). On Linux each content process then can read only the few files that describe the machine, and cannot write a file, make a socket or start a program: the call fails with an error. The log of servoshell says what was asked for; for a file that was to be read it does so in a developer build with `PRECK_LOCKDOWN_LOG=files`, which the smoke test sets itself. It is a test tool and not a security boundary, and it is for finding what a content process still does that it should not: **a page that needs what it refuses fails, and that is the result.** It needs content processes, so it cannot be combined with `--single-process`, and on a system with no lockdown servoshell refuses to start the content process and says so.

When the run ends, the program prints the lines of servoshell's log that begin with `preck-lockdown:` or `preck-lockdown-log:` (and any panic that followed) to standard error, each after `servoshell log: `, because the log is deleted with the run's profile. With `PRECK_LOCKDOWN_STACKS=1` in the environment the content process also writes the stack of each refusal, and those lines are printed too.

```console
$ target/debug/preck-headless smoke --sandbox
FAIL  fetch.html
        the screenshot has one colour only: the page did not render
```

The failures of that run, when it was first made, were the work list of [design/process-lockdown-linux.md](design/process-lockdown-linux.md#5-the-work-list-for-93-and-94); issues #93 and #94 did it, and the run now passes with no refusal ([design/process-other-files.md](design/process-other-files.md)). It is a step of the Linux job. With `--sandbox` on Linux the smoke test ends with one more check, "lockdown: no content process was refused a file, a program or a socket", which fails and prints the first refusals if the log of any of its runs holds one, so a content process that starts to reach for a file, a program or a socket again turns the job red. `docs/design/process-split/probe/refusals.py` sorts the refusals of a run by kind (`target/debug/preck-headless smoke --sandbox 2> smoke.err; python3 docs/design/process-split/probe/refusals.py smoke.err`). With the lockdown on, a content process has no media library, so without the preference `media_process_enabled` (which the smoke test's check of a clip sets) a media element gets an `error` event at once and cannot play (the media process that would decode for it is designed in [design/process-broker/454-media-process.md](design/process-broker/454-media-process.md)), and it does not run the debugging aids that write files (`--unminify-js`, `--unminify-css`, `--local-script-source`): servoshell says so on standard error.

**On Windows `--sandbox` is the lockdown of the design** (issue #945, [design/process-lockdown-windows.md, 5.15](design/process-lockdown-windows.md#515-the-switch-945), which also says what it does not hold): each content process runs under a token that can open nothing, at untrusted integrity with no privileges, in a job of its own, on a desktop that is not the user's, with no calls into the window system. It cannot load another library from a file (shown with `version.dll`; the libraries that Windows keeps mapped for every process, in `\KnownDlls`, have not been tried). It has not been audited. No environment variable changes it: until issue #945 `PRECK_WINDOWS_LOCKDOWN` could name other pieces. `smoke --sandbox` reads from Windows the integrity level, the policies and the loaded libraries of each content process.

## The terms of use and the privacy notice

**None of this is built yet.** It is what a build of `preck-headless` owes before it is published for anyone to download. (Changed after the legal review of the first-run screen, #172: this section is new, and issue #175 asked for it.) A build that a developer makes from this repository, which is the only kind there is today, has none of it.

The browser shows its privacy notice and its terms of use on a screen before first use ([design/first-run.md](design/first-run.md)). `preck-headless` has no window and is started by scripts, so it cannot show that screen, and it does not stop to ask anything: a program that waited for an answer would break every script that runs it, the project's own tests among them. The two texts reach the people who run a published build by notice instead, in three ways.

| What | How | Today |
| --- | --- | --- |
| Two commands that print the texts | `preck-headless terms` prints the terms of use, and `preck-headless privacy` prints the privacy notice, on standard output, with exit code 0 | Not built |
| A line in the help and in the version output | `--help`, the usage text that is printed when no command is given, and `--version` each end with one line. It points to the terms of use and the privacy notice, and names the two commands. What else it says is for a lawyer and the owner | Not built. There is no `--version` yet |
| The files in every package | `TERMS.txt` and `PRIVACY.txt` beside the program, in every package that is published, of whatever kind. They are the same two files, under the same names, as beside the browser ([rule FN7 of the first-run screen](design/first-run.md#52-the-rules)) | Not built. No package is made yet |

What each of them owes:

- **The two commands need nothing but the program.** The texts are inside it. The commands start no engine, look for no servoshell, make no profile, open no connection and write no file, so they work on a machine with no network and before anything else has been run. `terms` prints what `TERMS.txt` holds and `privacy` what `PRIVACY.txt` holds, with the identifier of the text (of the form `terms-0001` or `privacy-0001`) as the first line, and nothing else.
- **`terms` and `privacy` are commands, like `load` and `smoke`,** and not options, so that the usage text lists them with the others. The two names are a proposal.
- **The line is the same in the help, in the usage text and in the version output, and it is the last line,** so that it is still on the screen when the output has scrolled past. It is legal wording. Until a lawyer and the owner have approved it, it is a placeholder that says so in capitals, like the texts themselves.
- **The texts are placeholders today.** Their drafts are not approved and are not in this repository. A build with the word PLACEHOLDER in either text, in either file or in the line must not be published: the release check of the first-run screen ([its rule FN9](design/first-run.md#52-the-rules) and [its test FT5](design/first-run.md#135-ft5-the-words)) covers this program too.
- **The files and the commands give the same text.** A test compares what `terms` prints with `TERMS.txt`, and what `privacy` prints with `PRIVACY.txt`.
- **The licences and the notices** of the parts of a build, and the address of the source code, come with every package as well: the command `licences` and the file `LICENCES.html` ([below](#the-licences-and-the-address-of-the-source)). That is #190; the terms and the privacy notice are not part of it.
- **The program keeps no record** that anyone read or accepted anything. Each run has a throw-away profile ([Isolation](#isolation)), and nothing is sent.

Whether notice of this kind is enough for this program is one of the two questions of the legal review that are left to a qualified lawyer (#172). If the answer asks for more, this section changes.

## What is not there yet

Each of these is a later issue.

- **The terms of use and the privacy notice:** the two commands that print them, the line in the help and version output, `--version` itself, and the two files in every package ([above](#the-terms-of-use-and-the-privacy-notice)). They are owed before a build is published.
- The Chrome DevTools Protocol server and the Model Context Protocol server.
- Markdown and accessibility-tree output of a page.
- PDF output.
- Switching off media and WebGL at build time.
- **Text is `innerText` as Servo implements it.** At the commit this was written on, list items run together: `<li>One</li><li>Two</li>` comes out as `OneTwo`. That is the engine's behaviour, not this program's, and it is the reason for a proper text and Markdown output.
- **The screenshot is the page area at the window size**, not the whole page.
- **One page per run.** There is no way yet to keep an engine open and send it many pages in a script other than the WebDriver server.
- **Not yet set from the command line:** cookies, request headers, the user agent, a proxy, the pixel ratio.
- **Servo's WebDriver server has one address and no password.** It listens on `127.0.0.1` only, unless `--address` (or servoshell's `--webdriver-address`) says otherwise; see the warning under [Control it over WebDriver](#control-it-over-webdriver). There is no authentication and no second, IPv6, listener.
- **Windows is tested only by the automated checks, and macOS not at all.** The program uses only the standard library and avoids platform-specific code. It has been run by hand on Linux only; on Windows, `smoke` runs in the workflow `Windows build and test` of every pull request, where it passed on 9 December 2026. The other commands (`load`, `element`, `webdriver`) have not been run on Windows.
- **No release builds are tested.** Everything above was run on a debug build.
