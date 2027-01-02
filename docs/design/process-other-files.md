<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# No other files, programs or media library in a content process

- **Status:** proposed; it becomes the design when its pull request is merged
- **Date:** 12 December 2026
- **Issue:** [#94](https://github.com/Preckster/project-sisu/issues/94)
- **Builds on:** [the process split](process-split.md) (#54), gaps G5, G6 and G13 in section 4 and step 10 in section 6; [the test lockdown on Linux](process-lockdown-linux.md) (#92), whose [section 5](process-lockdown-linux.md#5-the-work-list-for-93-and-94) is the work list of this issue; [fonts through the first process](process-fonts.md) (#93), whose pattern this follows: the first process does what a locked-down content process may not, or the content process stops doing it
- **Feeds:** #96 (the Windows lockdown); the proposed issues of [section 7](#7-what-this-does-not-do-and-what-to-propose)

## In brief

| Question | Answer |
| --- | --- |
| What was wrong? | With `--sandbox` (the test lockdown of #92) a content process still reached for the media library (GStreamer), for temporary files and a program (the debugging aids), for a few files that describe the machine, and it was given every option and preference of the first process, paths and proxies included. After #93 the smoke test passed 8 of 8, but its log held 306 refusals. |
| What is it now? | The smoke test with `--sandbox` has **no refusal**: 10 checks pass, no refusal in 20 content processes, nothing killed, no panic, and every page's screenshot is byte for byte the one that the default run makes. The smoke test now fails if a content process is refused anything, so a new refusal cannot come back unseen ([section 2.5](#25-the-smoke-test-fails-on-a-refusal)). |
| Where does media decoding go? | **Off in a locked-down content process, for now.** Upstream Servo starts the media library in every content process and has no media process; moving the decoding to the first process or into a process of its own is a large change, and is listed as a proposed issue ([section 3](#3-media-decoding-g6)). |
| What about the debugging aids and the profilers? | The profilers already run in the first process; a content process only sends them messages, and with `--sandbox` they write their files as before. The unminify options and the local script override read and write files and start `js-beautify` in a content process, so with `--sandbox` they are **off**, and servoshell says so on standard error ([section 4.2](#42-the-debugging-aids-and-the-profilers)). |
| What about uploading a form with a file? | It works. Sending a form is done in memory in the page's process and over the first process's network; reading one back (a multipart body parsed in the page) wrote each file part to a temporary directory and read it again, and now keeps the part in memory ([section 4.1](#41-a-form-with-a-file)). A new page of the smoke test does both. |
| And the files that a library reads to learn about the machine? | A short list of read-only files (`/proc/stat`, `/sys/devices/system/cpu/online`, the time zone database and a few more) that the C library, the JavaScript engine, the allocator, `jiff` and Rust's standard library read. No change in Servo's code can stop that, so the lockdown leaves the child exactly those to read ([section 5](#5-the-files-that-describe-the-machine)). |
| Which options and preferences does a content process get? | The lists of [section 6](#6-the-options-and-preferences-that-a-content-process-receives-g13), which the code is tested against. |
| Servo files changed? | Nine, listed in [section 8](#8-servo-files-that-change). |

## 1. What was refused before

The work list of #92 ([process-lockdown-linux.md, section 5](process-lockdown-linux.md#5-the-work-list-for-93-and-94)), measured again on `dev` at `aba460fa` (the merge of #93) in the team's build container (Debian 13, glibc 2.41, GStreamer 1.26 from the system, kernel 7.0), a debug build, on 12 December 2026. `preck-headless smoke --sandbox` passed 8 of 8 and its standard error, sorted by [`refusals.py`](process-split/probe/refusals.py), said:

| Kind | Refusals | What it is |
| --- | --- | --- |
| Media library | 72 | `gst_init_check` looking for plug-ins and the registry: `/usr/lib/x86_64-linux-gnu/gstreamer-1.0`, `<profile>/data/gstreamer-1.0/plugins`, `<profile>/cache/gstreamer-1.0/registry.x86_64.bin` (twice). Four lines in each of the 18 content processes |
| glib's start-up, from the media library | 90 | `charset.alias`, `gconv/gconv-modules`, `gconv/gconv-modules.cache`, `gconv/gconv-modules.d` and `/proc/self/cmdline`. Five lines in each process |
| The machine's information | 144 | `/proc/self/cgroup`, `/proc/self/stat`, `/proc/self/task/<id>/stat`, `/proc/stat` (twice), `/sys/devices/system/cpu/online` and `/sys/devices/system/cpu/possible` (twice). Eight lines in each process |
| Other files, programs, sockets | 0 | Not in the smoke test's pages: the aids and the upload were not reached ([section 4](#4-other-files-and-programs-g5)) |
| **All** | **306** | In 18 content processes |

The run of the debugging aids and the profilers under `--sandbox` (servoshell with `-p`, `--profiler-trace-path`, `--unminify-js` and `--unminify-css`, on a page with a script and a style, [section 4.2](#42-the-debugging-aids-and-the-profilers)) added three of the same kind of line, which no page of the smoke test reached: `/tmp` (the output file for `js-beautify`), a file in it (its input), and the file that the unminified script was to be written to. No program was started, because the input file could not be made.

## 2. What changed

### 2.1 The media library is not started in a locked-down content process

`init_media_in_content_process` (`components/servo/servo.rs`) starts the library as before, unless `--sandbox` is on, and then gives the process the backend that decodes nothing ([section 3](#3-media-decoding-g6)). Gone: all of the media library's and of glib's start-up refusals (162 of the 306), and with them the question whether `gst-plugin-scanner` would be started once the plug-in directory opened. It cannot be: the library is not started.

### 2.2 The files that describe the machine are opened by the lockdown ([section 5](#5-the-files-that-describe-the-machine))

Gone: the other 144. Servo's own read of the list of cores and of each core's capacity (`components/shared/base/threadboost.rs`) is among them; the error line that its refusal made in the log (`Failed to determine non-little cpu cores: Operation not permitted`) is gone too.

### 2.3 Other files and programs ([section 4](#4-other-files-and-programs-g5))

A multipart body is kept in memory (`components/script/fetch/mime_multipart.rs`, `body.rs`). The debugging aids are off in a locked-down content process.

### 2.4 Options and preferences ([section 6](#6-the-options-and-preferences-that-a-content-process-receives-g13))

`Opts::for_content_process` and `Preferences::for_content_process`; the constellation passes only the preferences on the list when one changes while the browser runs.

### 2.5 The smoke test fails on a refusal, and on a content process that was not locked down

`preck-headless smoke --sandbox` ends with a check, "lockdown: no content process was refused a file, a program or a socket", which fails and prints the first refusals if the log of any run holds one (`take_refusals` in `preck/headless/src/shell.rs`, Linux only). It is part of the Linux job (`docs/checks.md`), so a page, a library or a change of Servo's that makes a content process reach for a file, a program or a socket turns the check red, with the path in its message. That is the use of the test lockdown that #92 wanted.

**A check of no refusals is also green when nothing is locked down**, and it was: with `Confinement::from(opts.sandbox)` in `components/constellation/sandboxing.rs` changed to `Confinement::from(false)`, `smoke --sandbox` gave 9 of 9 and exit code 0, with no lockdown line in the log at all (found in the review of this pull request). So the smoke test has a second check with `--sandbox`, "lockdown: every content process logged that it was locked down" (`check_lockdown_is_on` in `preck/headless/src/smoke.rs`), the counterpart of Windows' `check_windows_pieces`. It loads the first page in a new run, and while the engine runs it lists the content processes (the children of servoshell that were started with `--content-process`); it then reads the log for the start line that `LinuxLockdown::enter` writes before the process is told anything, `preck-lockdown: content process <number>: open, socket and exec are refused with EPERM and logged ...` (`lockdown_started_in` in `shell.rs`). It fails if the page ran in no content process, or if a content process has no line of its own. The line is one `write`, so that the line of another process cannot split it, and its words are held by a test in `preck/process/tests/linux_lockdown.rs` (`the_child_says_that_it_is_locked_down`) and one in `shell.rs`. With the mutation above the check names every content process, "it was not locked down", and `smoke --sandbox` ends red.

The check looks at the processes of the first page only. Every content process and worker is started by one function, `spawn_multiprocess` in `sandboxing.rs`, with one `Confinement::from(opts.sandbox)`, so what the first page shows is what a later page's process gets; a change that locked down some content processes and not others would not be seen by it. The check does not look at the workers' lines.

### 2.6 What it gives, measured

The same container and the same commands as in section 1, on this branch, a debug build, 12 December 2026.

| Run | Result |
| --- | --- |
| `preck-headless smoke` | 9 passed, 0 failed (the new page makes it nine) |
| `preck-headless smoke --sandbox` | **10 passed, 0 failed**; 0 refusals in 20 content processes (306 in 18 before); no panic; no process killed |
| `preck-headless smoke --single-process` | 7 passed, 0 failed |
| The five pages' screenshots | The same bytes in the three runs, and for the four pages that the earlier run had, the same bytes as on `dev` before this change |
| `probe.py` (`multi` and `sandbox`) | `sandbox`: 47 entries for content processes in 12 snapshots, **no refusal** (49 before the time zone files were put on the list), no font file or GStreamer file open, and in 12 of 12 snapshots **no program started by a content process**. `multi` (no `--sandbox`), for contrast: `gst-plugin-scanner`, started by a content process, in 2 of 12 snapshots |
| `docs/media-probe/media-probe.html` with `--sandbox` | The 21 lines of `media-probe.expected.txt`, as in a build without GStreamer |
| `servoshell --sandbox -p ... --profiler-trace-path ... --unminify-js --unminify-css` | 0 refusals (20 before); profile and trace written; the picture is the same bytes as without `--sandbox` |
| `cargo test -p preck-process`, `-p preck-headless`, `-p servo-config` | pass: 5 + 9 + 8 tests of `preck-process` (the new ones among them), 30 + 8 of `preck-headless`, 16 of `servo-config` |
| `./mach test-tidy --no-progress --all`, `etc/ci/check_*.py`, `./mach clippy --locked -- -- --deny warnings` | no error |

## 3. Media decoding (G6)

**The question.** The ticket asks where decoding should be when a content process is locked down: in the first process, in a process of its own, or off in content processes for now.

**What Servo does.** Upstream `main` (`2bb5ca7`, 12 December 2026) starts the media library in every content process, in `run_content_process` (`media_platform::init()` for a script event loop and for a shared worker), and in the first process only when there are no content processes. Its confinement is `gaol`, which does not work ([process-split.md, 2.3](process-split.md#servos-own-sandbox-does-not-start)); it has no media process and no plan for one in the code. The page's side is the `ServoMedia` singleton: script asks it for a player, an audio context, a WebRTC connection or the answer to `canPlayType` (`components/script/dom/html/embedded_content/htmlmediaelement.rs`, `dom/audio/baseaudiocontext.rs`, `dom/webrtc/rtcpeerconnection.rs`), and a build without GStreamer gives it the dummy backend (`components/media/backends/dummy`), which answers "no" to every type and makes players that do nothing. That backend is what the published Windows builds have since #269 (`docs/media-probe/`).

**The three ways.**

| Way | What it takes | Verdict |
| --- | --- | --- |
| In the first process | The player, the audio graph and the WebRTC code are in the page's process and call the library directly; they would have to talk to the first process through a protocol of their own (frames of video, audio buffers, events) and the first process would run a decoder on whatever a page sends. That is the roadmap's broker taking in a new parser of hostile data, against its own [risk R1](process-split.md#7-risks). | A large change, and a poor one for the broker |
| In a process of its own (the roadmap's media process) | A new kind of child (`preck-process` has the places for kinds), the player's protocol across a process boundary with shared memory for frames and for audio, a lockdown of its own that allows what a decoder needs, and the graphics context for video (`player_context` in `InitialScriptState`) | The right end state, and weeks of work; it needs a design of its own |
| Off in a locked-down content process | The dummy backend, chosen in `run_content_process` when `--sandbox` is on: seven lines | Chosen |

**What is chosen, and its cost.** With `--sandbox` a content process answers "no" to `canPlayType` and has no working player: a media element fires `error` at once (since #454; before, its player said nothing and the page waited until the test runner ended it), and a page with a `<video>` or `<audio>` element shows its fallback, as it does in a build without GStreamer. `--sandbox` is a test tool of this project's own and is off by default, so nothing a person uses changes: without it a content process starts the media library as it always did. Servoshell says on standard error, once, that media is off with `--sandbox`.

**How it was checked.** `docs/media-probe/media-probe.html`, the page of #269, prints the answers of a build without GStreamer, and `docs/media-probe/media-probe.expected.txt` holds them. Loaded with `preck-headless load docs/media-probe/media-probe.html` and no `--sandbox`, the engine has the library and answers "probably" for the MP4 types. With `--sandbox` the 21 lines are those of the expected file, line for line: the four interfaces undefined, `AudioContext` a function, and `""` for every type. The load had no refusal, and the content process did not hang waiting for a library that is not there.

**Proposed issue (not filed).** *A media process.* The design is [454-media-process.md](process-broker/454-media-process.md) (#454), and with `--sandbox` a media element now gets `error` at once. The first piece: a `Media` kind of child in `preck-process`, with its own lockdown (read-only access to the codecs it needs, no network, no display), the player's messages over a channel with shared memory for frames and audio, and the graphics context for video by shared texture or by a copy. It starts when #96 has a Windows lockdown to design the second system against, and it ends with the dummy backend being the fallback, not the default, in a locked-down content process.

## 4. Other files and programs (G5)

### 4.1 A form with a file

Sending a form with a file does not touch a disk in a content process: the body is made in memory (`encode_multipart_form_data`), the network request is the first process's, and a file chosen with `<input type=file>` is read by the first process (the file manager thread). Reading a multipart body back, as `new Response(form).formData()` or `fetch(...).then(r => r.formData())` do, did write each part that has a file name into a new temporary directory (`FilePart::create`, from the crate that the file comes from), and read it back with `fs::read`, though the body was in memory already. Now the part is kept in memory like any other: `components/script/fetch/mime_multipart.rs` loses `FilePart`, `Node::File`, the `always_use_files` argument and the error for a file that ended early, and `body.rs` loses the read. The memory is the same as it was: the part was read back whole.

The smoke test has a new page, `preck/headless/tests/pages/upload.html`, that makes a form with a text field and a file in script (no file can be picked in a page that nobody drives), reads its own multipart body back, and posts it to the test server, which now answers a `POST` to `/upload` with the body it got. The page must show the file's name, size and type after the read-back, the same text, and the name and the whole content in what the server received. It passes with and without `--sandbox` and with `--single-process`, and the screenshot is the same in the three.

### 4.2 The debugging aids and the profilers

| What | Where it runs | With `--sandbox` |
| --- | --- | --- |
| The time profiler (`-p`) and its trace file (`--profiler-trace-path`) | The first process: `Profiler::create` is called in `Servo::new` (`components/servo/servo.rs`), and a content process sends it messages through `time_profiler_sender` | **Works through the first process.** Run under `--sandbox`: a profile file and a trace file are written, no refusal |
| The memory profiler's log file (`UNTRACKED_LOG_FILE`, `components/profile/mem.rs:121`) | The first process (the profiler's thread) | Works through the first process, the same way |
| `--unminify-js`, `--unminify-css`, the output directory for them | The content process: `script/unminify.rs` makes a temporary file, starts `js-beautify`, and writes the result under the output directory | **Off.** The options are not given to a locked-down content process (`Opts::for_content_process`) and the first process says so |
| `--local-script-source` (`local_script_source_override`) | The content process reads the replacement script from the disk (`htmlscriptelement.rs`) | **Off**, as the line above |

The way of the first process for the unminify aids would be a message from the page's process (the script, its address) and a reply (the unminified text), with the first process writing the file and starting `js-beautify`. That is a new message in `ScriptToConstellationMessage` for a developer's switch of a browser that has `--sandbox` off by default; it is not proposed. Run with the four switches `-p`, `--profiler-trace-path`, `--unminify-js` and `--unminify-css` and `--sandbox` on a page with a script and a style: no file is made by a content process, no program is started, no refusal is logged, the exit code is 0, the profile (1,030 bytes) and the trace (22,245 bytes) are written, and the picture is byte for byte the one that the run without `--sandbox` makes.

## 5. The files that describe the machine

Libraries read a few files of `/proc`, `/sys` and `/etc` in every content process, in code that Servo does not own: SpiderMonkey's `js::GetCPUCount` (`/proc/stat`, `/sys/devices/system/cpu/...`), its `mozglue` (`/proc/self/stat` and the `stat` of each thread, for the time the process started), glibc's `malloc` when it makes an arena for a new thread (`/proc/stat`, `/sys/devices/system/cpu/online`), and Rust's `available_parallelism` (`/proc/self/cgroup`, `/proc/self/mountinfo`, a `cpu.max`; since #938 the first process reads these for it). Servo's own thread booster reads the capacity of each core. The allocator reads the kernel's setting for overcommitting memory (`/proc/sys/vm/overcommit_memory`). And `jiff`, which turns a page's `Last-Modified` into the local time for `document.lastModified`, reads the machine's time zone (`/etc/localtime`, and the files of the time zone database, which it looks for in five directories, four of which a Debian machine does not have). Each read is by a library or by a standard function that has no other source, and a refusal of one is an error line in the log and nothing visible: that is what [process-lockdown-linux.md, section 5](process-lockdown-linux.md#5-the-work-list-for-93-and-94) found and left to #94.

**What is done.** `LinuxLockdown` keeps a short list of paths, `MACHINE_INFORMATION` in `preck/process/src/linux.rs`: `/proc/stat`, `/proc/self/stat`, `/sys/devices/system/cpu/online`, `/sys/devices/system/cpu/possible`, `/proc/sys/vm/overcommit_memory`, `/etc/localtime`; any path in the five directories of `TIME_ZONE_DATABASES` (`/usr/share/zoneinfo` and four more); and one pattern: `/sys/devices/system/cpu/cpu<number>/cpu_capacity`. (`/proc/self/task/<number>/stat` was on it until #938; `mozglue` does without it, [process-lockdown-linux.md, 2.6](process-lockdown-linux.md#26-the-files-that-describe-the-machine).) A kernel rule over paths ([process-lockdown-linux.md, 2.5](process-lockdown-linux.md#25-the-rule-over-paths)) leaves the child these, read-only; any open that writes, creates or truncates is refused and logged.

**How it changed ([#938](https://github.com/preck-dev/project-sisu/issues/938)).** At first the handler of `SIGSYS` opened the listed files for the child, through a descriptor of `/` that the lockdown held and that was a way round the filter. That descriptor is gone: the filter lets every open to read through and the rule over paths is the guard. `/proc/self/cgroup`, `/proc/self/mountinfo` and the files of the control group, which Rust's `available_parallelism` read for the processor limit, left the list: the first process counts and sends the number with the options ([section 6](#6-the-options-and-preferences-that-a-content-process-receives-g13)). How a refused file is seen: [process-lockdown-linux.md, 2.6](process-lockdown-linux.md#26-the-files-that-describe-the-machine).

**Since [#1976](https://github.com/preck-dev/project-sisu/issues/1976)** `jiff` reads no file: `document.lastModified` takes the zone's name from the options and its rules from the data built into the program. `/etc/localtime` and the directories of `TIME_ZONE_DATABASES` are on the list only in a build with SpiderMonkey, which reads them for `Date` (the feature `engine-reads-the-time-zone`); on Boa a content process is refused them, and `tests/boa/time-zone/run.py` fails on a line about such a refusal. The media process keeps them. A zone that the first process cannot name (a copy as `/etc/localtime` with no `/etc/timezone`, or a POSIX rule in `TZ`) leaves `document.lastModified` in UTC. The two paragraphs below are as the list came about.

**What the probe's pages added.** The pages of the smoke test showed none of the time zone reads and one of the allocator's, because the smoke test's server sent no `Last-Modified` header and no page of it asked for `document.lastModified`. `probe.py`, whose pages come from Python's web server, which does send one, showed 49 refusals in its `sandbox` run, all of them these: `/etc/localtime` (13) and the five time zone directories (7 each) in every content process that loaded a page, and `/proc/sys/vm/overcommit_memory` once. Without the time zone files `document.lastModified` cannot give the local time; what it gives instead was not measured. The files are on the list now, and the smoke test's server sends a `Last-Modified` for every file, so that the check for refusals sees a change that takes the time zone away again.

**Tests.** Unit tests of the list (what is on it, and paths that look like it and are not); and a test with a real child (`the_files_that_describe_the_machine_can_be_read_and_nothing_next_to_them`), under each rule over paths: each listed file reads, non-empty; `/proc/self/status`, `/proc/self/environ`, `/proc/1/stat`, `/proc/self/cgroup`, `/proc/self/mountinfo`, two files of the control groups and `/sys/devices/system/cpu/cpu0/online` cannot be opened; an open of `/proc/stat` to write is refused and logged; the capacity file reads where the machine has it and is "not found" where it has not; the child holds no descriptor of a directory and is not killed.

## 6. The options and preferences that a content process receives (G13)

### Options

| Option | Given | Why |
| --- | --- | --- |
| `hard_fail`, `debug`, `multiprocess`, `force_ipc`, `background_hang_monitor`, `sandbox` | Yes | Script, layout, the channels and the hang monitor of a content process read them |
| `unminify_js`, `unminify_css`, `unminification_output_directory`, `local_script_source_override` | Yes, except under `--sandbox`, where they are switched off | They write files, read scripts from the disk and start `js-beautify` |
| `time_profiling`, `time_profiler_trace_path` | No | The profilers run in the first process |
| `content_process_program`, `random_pipeline_closure_probability`, `random_pipeline_closure_seed` | No | Only the constellation reads them |
| `parallelism` | Yes, set by the first process | How many threads to use; a locked-down content process cannot read the limit of its control group (#938) |
| `time_zone` | Yes, set by the first process | The system's zone, for `document.lastModified`, and for `Date` and `Intl` on Boa, checked by the first process; a locked-down content process is to read no file or registry key for it (#1932, #1976) |
| `system_locale` | Yes, set by the first process | The system's language, for `navigator.language` and `Accept-Language`, so that a content process reads no registry key for it (#1976) |
| `shaders_path`, `storage_directory`, `cache_directory`, `certificate_path`, `host_file`, `ignore_certificate_errors` | No | Paths and switches of painting, storage and the network, which are in the first process |

`Opts::for_content_process` (`components/config/opts.rs`) names every field of `Opts`, so a field that is added does not compile until somebody has said whether a content process gets it. It is called where the first process starts a content process, a shared worker's process or a service worker's process (`components/constellation/event_loop.rs`, `sharedworker.rs`, `serviceworker.rs`). Each of the options that are not given was searched for in the source of the crates that run in a content process, and is read only by the first process (`servo.rs` when it makes the threads of the first process, the constellation, `net`'s resource thread, the painter). A test (`the_options_of_a_content_process_hold_no_path`) serialises the options of a content process and finds no path in them.

### Preferences

Given: every preference whose name starts with one of `accessibility_*`, `container_*`, `css_*`, `dom_*`, `editing_*`, `expensive_accessibility_*`, `expose_*`, `fonts_*`, `inspector_*`, `intl_*`, `js_*`, `largest_*`, `layout_*`, `mathml_*`, `media_*`, `perf_*`, `viewport_*`, `webgl_*`, and these nine: `devtools_server_enabled`, `image_hidden_release_delay_ms`, `network_cookies_third_party_blocked`, `shell_background_color_rgba`, `storage_enabled`, `thread_pool_canvas_workers`, `thread_pool_fallback_workers`, `thread_pool_workers_max` and `user_agent`.

Withheld (a content process has the built-in value, which does not read the environment): `devtools_network_response_body_limit`, `devtools_server_listen_address`, `embedder_name`, `gfx_precache_shaders`, `gfx_scroll_bars_enabled`, `gfx_subpixel_text_antialiasing_enabled`, `gfx_text_antialiasing_enabled`, `gfx_texture_swizzling_enabled`, `image_key_batch_size`, `input_event_script_wait_ms`, `input_wheel_layout_wait_ms`, `log_filter`, `network_apart_enabled`, `network_connection_timeout`, `network_cookies_third_party_allowed_sites`, `network_enforce_tls_enabled`, `network_enforce_tls_localhost`, `network_enforce_tls_onion`, `network_http_cache_enabled`, `network_http_cache_size`, `network_http_disk_cache_enabled`, `network_http_disk_cache_size`, `network_keepalive_time_after_page_ms`, `network_local_directory_listing_enabled`, `network_max_content_length`, `network_proxy_bypass`, `network_proxy_mode`, `network_proxy_url`, `network_request_body_timeout`, `network_use_webpki_roots`, `network_websocket_closing_timeout`, `session_history_max_entries`, `session_history_max_kept_pages`, `session_history_max_length`, `thread_pool_async_runtime_workers_max`, `thread_pool_webrender_workers_max`.

How the list was made: for each of the 195 preferences, the source of the crates that run in a content process and the WebIDL files (where a `Pref=` attribute names a preference) were searched for its name. Every preference that a content process reads is given. 36 are withheld: 35 that nothing there reads (the network, the painter, the constellation, the developer tools' server, the log and the embedder), and `network_cookies_third_party_allowed_sites`, which script does depend on but which names every site for which the person made an exception. A page's process is told the answer for its own page with the page instead ([embedded sites](third-party.md)). The proxy matters most: `network_proxy_url` can carry a user name. A proxy named in the environment is in no preference; the first process reads it itself ([the design of proxy settings](proxy.md), rule XP11).

A name that is not on the list is withheld until somebody adds its group or its name, which is the safe way for the list to go wrong: a preference that a content process needs and does not get shows as a feature that does not work in a test, and one that it does not need and does get would show as a leak. The tests: `a_content_process_is_not_given_the_proxy_or_the_caches`; `every_preference_is_either_given_whole_or_has_its_built_in_value` (changes every preference and compares all 193); `the_preferences_that_a_content_process_reads_are_given`; and `the_preferences_that_are_withheld_are_the_ones_the_document_lists`, which reads this section and fails if a withheld name, a group or a given name is missing from it.

**When a preference changes while the browser runs** (the embedder's `set_preference`, WebDriver), the constellation sent the change to every content process whatever its name. It now sends only the names that are given (`components/constellation/constellation.rs`).

## 7. What this does not do, and what to propose

| Not done | Why |
| --- | --- |
| A media process | Section 3. Proposed issue below |
| The unminify aids through the first process | Section 4.2: off, with a message |
| The first process's own use of files, programs and the media library | The first process is the broker and is allowed. `Servo::new` still starts the media library there when the browser is not multi-process |
| The window's graphics context handed to content processes for video (`player_context` in `InitialScriptState`, `event_loop.rs`) | Done by #840 (check 35 of [process-broker.md](process-broker.md)): it arrives inactive in a content process |
| Other platforms | macOS and Windows: the media backend and the options are the same code, and `--sandbox` on Windows now also switches the aids off and runs the dummy backend; the Windows lockdown itself is #96. The list of section 5 is Linux's |
| `/proc/self/maps`, `/proc/meminfo` and the like | Not read in any run of the smoke test, the aids run or the media probe. A new read is a refusal, the smoke test fails, and the list is the place to decide |
| An allow list | Still a list of refusals with a short list of exceptions ([process-lockdown-linux.md, 6](process-lockdown-linux.md#6-what-this-does-not-do)) |
| Page features that need the removed or withheld things in a real browser | `--sandbox` is off by default; a person's browser is unchanged |

**Proposed issue: a media process (not filed).** A design note and a first piece: a `Media` kind of child in `preck-process`, with its own lockdown, the player's and the audio graph's messages over a channel with shared memory for frames and for audio, and the graphics context for video. It follows #96, and until it is done a locked-down content process has no media. Acceptance: under the test lockdown a page plays a short clip of a format that the library decodes, the content processes have no GStreamer library loaded (`probe.py`: no `libgst*` in their memory maps), and the media process alone is refused what its lockdown does not list.

## 8. Servo files that change

| File | Why |
| --- | --- |
| `components/servo/servo.rs` | `init_media_in_content_process`: the dummy backend under `--sandbox`; the message that says what is off |
| `components/config/opts.rs` | `Opts::for_content_process` and `off_in_locked_down_content_processes`, with tests |
| `components/config/prefs.rs` | `Preferences::for_content_process`, the two lists, `is_given_to_content_processes`, with tests |
| `components/constellation/event_loop.rs`, `sharedworker.rs`, `serviceworker.rs` | One line each: the options and preferences of a content process come from the two functions above |
| `components/constellation/constellation.rs` | A preference that changes while the browser runs is sent to a content process only if it is given to one |
| `components/script/fetch/mime_multipart.rs`, `components/script/fetch/body.rs` | A multipart body is kept in memory |

The rest is ours: `preck/process/` (the list of machine information and its tests), `preck/headless/` (the upload page, the server's `/upload`, the check for refusals), `docs/`.
