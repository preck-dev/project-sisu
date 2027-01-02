<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Starting processes behind one crate: `preck-process`

- **Status:** proposed; it becomes the design when its pull request is merged
- **Date:** 10 December 2026
- **Issue:** [#90](https://github.com/Preckster/project-sisu/issues/90)
- **Builds on:** [the process split](process-split.md) (#54), sections 3.3, 4 (gaps G3, G8 and G14) and 6 (step 6); [`preck-js`](boa-swap.md), the seam of the same shape for the JavaScript engine

The roadmap's sandbox puts page content in processes with almost no permissions. Before anything can confine a process there has to be one place in the code that starts it, because a lockdown that lives in several places is a lockdown that one of them forgets. Servo had two places and a library for each system: the constellation started the process (`components/constellation/sandboxing.rs`), and the process confined itself afterwards (`components/servo/servo.rs`), with `gaol`, whose last release is from 2019 and whose Linux filter killed the content process before it loaded anything ([process-split.md, 2.3](process-split.md#servos-own-sandbox-does-not-start)). This note says what replaces both, and what the pull request that closes #90 changes.

## In brief

| Question | Answer |
| --- | --- |
| What is the crate called? | **`preck-process`**, in `preck/process/`; the library is `preck_process`. The name says what it does and carries neither the codename nor an engine's name. |
| What does it own? | Starting a child of a given kind (`ChildKind::Content` or `ChildKind::Worker`; media later), the child's first channel and the order in which the child and the launcher speak, how a start fails, the child's life (it ends with the first process, #87), the child process as a value (`ChildProcess`), and the hook where a lockdown is applied (`Lockdown`). |
| What does Servo's code do now? | `spawn_multiprocess` in the constellation is four lines that ask `Launcher::spawn`. `run_content_process` in `servo.rs` begins with `preck_process::enter`. Nothing in Servo starts a process or enters a sandbox itself. |
| Where does the lockdown hook run? | In both processes, in a fixed order that the protocol enforces and a test shows: the launcher's `prepare` and `adopt` (and between them, since #96, `start`, where a lockdown can make the child itself), then the child's `enter`, and only then is the child sent anything. [Section 3](#3-where-the-lockdown-hook-runs). |
| What happens to `gaol`? | It is removed from `Cargo.lock` and from every manifest. Its profile, the rules that it enforced and the macOS code that used it go with it. [Section 4](#4-how-gaol-goes). |
| What does `--sandbox` do? | It is routed to the crate and asks for a lockdown. On Linux (x86-64 and aarch64) the build has one since #92, a test lockdown ([process-lockdown-linux.md](process-lockdown-linux.md)). On Windows it has a test token since #91, which puts the child at low integrity ([decision record 0004](../decisions/0004-windows-transport.md)), and since #270 the pieces of the Windows lockdown that today's engine runs under in its place ([process-lockdown-windows.md](process-lockdown-windows.md#510-what---sandbox-is-since-270)); they are a test tool, and the lockdown that #96 proposes is not built. On any other system it has none yet, so the child is not started, and servoshell ends with a message that says so. Without `--multiprocess`, or in a build without the feature, there is no child to lock down, and servoshell refuses `--sandbox` with a message that names it. It is no longer possible for `--sandbox` to run with no sandbox and say nothing. [Section 5](#5-what---sandbox-does). |
| Can the embedder name the program that is a child (G14)? | Yes: `Opts::content_process_program`. servoshell passes itself. `None` is the running program, as before. |
| How does it fit #87 and #89? | #89 is built on: its waits, its limits and its four tests moved into the crate unchanged in behaviour. #87 (content processes end with the first process) has merged, and its two functions now live in the crate, called by the launcher for every child. [Section 7](#7-how-it-fits-87-and-89). |

## 1. What issue #90 asks for, and where it is

| Issue #90 asks for | Where |
| --- | --- |
| A crate under `preck/` that owns starting a child of a given kind, its first channel, its lifetime, and the lockdown hook | `preck/process/`; [section 2](#2-the-interface) |
| Servo's `spawn_multiprocess` and `run_content_process` call it | [section 6](#6-servo-files-that-change) |
| `gaol` is no longer in `Cargo.lock`; `--sandbox` goes or is routed to the crate and says clearly when it does nothing | [sections 4](#4-how-gaol-goes) and [5](#5-what---sandbox-does) |
| The embedder can name the program that serves as content process (G14); servoshell passes itself | [section 2](#2-the-interface), `Launcher::program` |
| The lockdown hook runs before the child receives its channels, and a test shows the order | [section 3](#3-where-the-lockdown-hook-runs) |
| The smoke test passes in both modes on Linux and Windows; the list of Servo's files that changed is in the pull request | [section 6](#6-servo-files-that-change) and the checks of the pull request |

**What was looked at.** `components/constellation/sandboxing.rs` and `components/servo/servo.rs` on `dev` at `f310ebc070`, which has #89. Upstream first: the file `sandboxing.rs` on `servo/servo` `main` on 10 December 2026 is, byte for byte, the file at the baseline `5118b4a` that this repository's engine code comes from; its last commit is of 2 December ("constellation: Add a shared worker manager"), and no open pull request that was found changes how a content process starts (a search of the open pull requests of `servo/servo` for "sandboxing", "gaol" and "content process" on the same day found none). So there is nothing from upstream to carry over, and a later merge of Servo that touches `sandboxing.rs` will conflict with a file that is now short, which is the intended kind of conflict: take Servo's change, and move what it means into the crate.

## 2. The interface

Everything is in `preck/process/src/`. The crate depends on `ipc-channel`, `serde` and `log`, and on nothing of Servo's: it can be tested on its own, and its tests start a real child.

**The launcher's side.**

```rust
let child: ChildProcess = Launcher::new()
    .program(opts.content_process_program.clone())   // None: the running program
    .spawn(ChildKind::Content, Confinement::from(opts.sandbox), payload)?;
```

| Name | What it is |
| --- | --- |
| `Launcher` | Holds the program to run, the lockdown and the time limit. `Launcher::new()` takes the lockdown that the build has for this system (`lockdown_for_this_system()`: the test lockdown on Linux, on Windows the test token until #270 and since then the pieces of the Windows lockdown that are turned on, none elsewhere). `program`, `lockdown` and `start_timeout` change those. |
| `Launcher::spawn(kind, confinement, payload)` | Starts the child, runs the hooks, sends the payload, and returns when the child has said that it has started. Every way it can fail is a `StartError` with the child ended. |
| `ChildKind` | `Content` (a script event loop) or `Worker` (a service worker manager or a shared worker manager). `#[non_exhaustive]`: media is added when there is a media process. The child is told its kind before it receives anything, so each kind can have its own lockdown. |
| `Confinement` | `Open` or `LockedDown`. `Confinement::from(bool)` is how `--sandbox` arrives. |
| `Payload` | What the child is sent: any value that is `Serialize + Deserialize + Send + 'static`. Servo's is `UnprivilegedContent`, which carries the channels, the options and the preferences. The crate does not know what is in it. |
| `ChildProcess` | The child as a value: `pid`, `kind`, `exit_status` (does not wait), `kill` and `wait`. Every kind of child is looked at, ended and collected the same way; the constellation's `Process` is this type. |
| `StartError` | A message that begins "Could not start a content process" (or "a worker process") and says why, an `io::ErrorKind`, and a conversion into `io::Error` and into Servo's `IpcError`. It is also logged when it is made. |
| `LARGE_SEND_LIMIT` | On Windows only: how long a large message from a process that has started a child may wait for a receiver that is there and takes nothing, 30 seconds. The launcher sets it for the whole process at its first start, so that a child that hangs cannot hold a thread of the first process in `send` for ever (#243; [decision record 0004, section 8](../decisions/0004-windows-transport.md#8-a-large-message-whose-receiver-is-gone)). |

**The child's side.**

```rust
let bootstrap = preck_process::enter::<UnprivilegedContent>(token)?;   // lockdown, then payload
opts::initialize_options(bootstrap.payload().opts());                   // set up
let content = bootstrap.started()?;                                     // tell the launcher
```

`enter` connects, enters the lockdown if told to, and returns the payload; `started` tells the launcher that the child is set up. A child that ends in between is seen at once by the launcher. `enter_with` takes the lockdown as an argument, which is what the tests use.

**The hook.**

```rust
pub trait Lockdown: Send + Sync {
    fn prepare(&self, kind: ChildKind, command: &mut Command) -> io::Result<()>;   // launcher, before the start
    fn start(&self, kind: ChildKind, command: &mut Command, inherited: &Inherited)
        -> io::Result<ChildProcess>;                                               // launcher: make the child
    fn adopt(&self, kind: ChildKind, child: &ChildProcess) -> io::Result<()>;      // launcher, child exists
    fn enter(&self, kind: ChildKind) -> io::Result<()>;                            // child, before any data
}
```

Four methods, because no system confines a process from one side only. There were three until #96: `start` was added, and `adopt` now takes the crate's `ChildProcess`, because on Windows the token that a process runs under, the list of handles that it inherits and its mitigation policies are arguments of the call that makes the process, which Rust's `Command` cannot pass ([process-lockdown-windows.md, 3.1](process-lockdown-windows.md#31-the-lockdown-makes-the-process)). The default of `start` is `Command::spawn`, except on Windows: there, since #1066, the default makes the process with a written list of the handles that it inherits ([process-lockdown-windows.md, 3.6](process-lockdown-windows.md#36-what-a-child-inherits-since-1066)). On Windows the token and the policies are given in `start` and the job object is set by the launcher from outside in `adopt`. On Linux the namespaces and the control group are the launcher's, and the system call filter can only be the child's own. Each method has a default that does nothing, so a lockdown implements what its system needs. A method that fails stops the start, with its reason in the error. What only the child can do belongs in `enter`, but a child that skips `enter` is not confined; so what must hold whatever the child does belongs in `prepare`, `start` or `adopt`. The Linux lockdown (#92) and the Windows one (#96) are written against this trait, and `lockdown_for_this_system()` is where each is chosen, by `cfg`.

**The program that is a child.** The launcher runs `<program> --content-process <connection>` (`CONTENT_PROCESS_ARGUMENT`, the same text as before, so that servoshell, the probe and the test of `servo` do not change). Since #91, `<connection>` on Windows is `inherited:` and the numbers of the handles that the child inherited: its control pipe and its first channel, and since #271 a third, the channel on which it is told things ([decision record 0004](../decisions/0004-windows-transport.md)); elsewhere it is the name of a connection, as before. The program must pass both to `enter` before it does anything else. This is G14: the embedder chooses the program, and a small program with no interface in it can be named instead of servoshell. servoshell names itself; `Opts::content_process_program` is where.

## 3. Where the lockdown hook runs

The issue asks that the hook runs before the child receives its channels. Before this change the child got everything first, and then (with `--sandbox`) entered its sandbox: "a child that skips the call is not confined" ([process-split.md, 3.6](process-split.md#36-the-sandbox-servo-has)), and every channel, every option and a path to the user's storage were already in the process. The order now is part of the protocol, so that it does not depend on timing:

| Step | The launcher | The child |
| --- | --- | --- |
| 1 | `prepare`; `start`, which makes the child; `adopt` | |
| 2 | | connects, and says that it is there. On Windows it makes nothing to do so: the channel on which it is told things is one of the handles that it inherited (#271). Elsewhere it makes that channel and sends its sending end. **Nothing has been sent to it yet.** |
| 3 | sends `Begin` (its kind, and whether it is to be locked down) | receives `Begin` |
| 4 | waits | `enter`, then sends `LockedDown` |
| 5 | **only now serialises and sends the payload**: the channels, the options, the preferences | receives it |
| 6 | waits | sets itself up, and sends `Started` |

The protocol has two messages that the old one did not: `Begin`, which is always sent, and `LockedDown`, which only a locked-down child sends. Each is a round trip on a local socket, on a start that takes a fraction of a second (not benchmarked; see [the risks](#9-risks)). In exchange, the order is not a matter of luck: the launcher does not serialise the payload before the child has said that it is locked down, so a lockdown that fails (in the child or the launcher) leaves the child with nothing. A child that is not to be locked down skips the hooks of step 1 and step 4. Each wait has a limit of 60 seconds (15 until issue #1910: a child on a busy machine needed more; a media process keeps 15, `MEDIA_START_TIMEOUT`, so that a pending start never outlives the window that counts its starts) and sees at once that the child has ended (this is #89, unchanged).

**The test** is `the_lockdown_runs_before_the_child_receives_its_channels` in `preck/process/tests/launch.rs`. The launcher and the child, two processes, write one line each to the same file at the moments of the table; the payload writes a line when it is serialised and when it is deserialised. The file must read, line for line:

```text
launcher: prepare
launcher: adopt
child: enter
launcher: payload sent
child: payload received
```

and the child must answer on one of the channels that it was sent. A second test, `a_lockdown_that_fails_in_the_child_stops_the_payload`, makes `enter` fail, and requires the log to end at `child: enter`: the payload was never serialised, and the error says "could not lock itself down" with the reason.

### 3.1 What a child writes

A child is given no standard stream of the first process (issue #936): with them, a child that has been taken over could write to the terminal or the log as if it were the first process, read them, and cut the log. Standard input is nothing (`/dev/null`; on Windows none), but for a content process whose sound the first process plays: it has the writing end of a pipe of its own there ([media-rust.md](media-rust.md#where-each-part-runs)). Standard output and standard error are each a pipe of the child's own. On Linux every other descriptor that the first process was started with is closed when the child's program starts (Linux 5.11 or later does this in one call; on an older kernel the first process marks each number up to its limit of descriptors, at most 1048576, by itself). On Windows a child has no console, and the first process's standard handles are made not inheritable.

The first process reads each pipe on a thread of its own and passes what comes to its own stream of the same kind, a line at a time, marked with the process: `[content 4242] ...`, `[worker 4300] ...`, `[media 4301] ...`. A line that does not begin with such a mark is the first process's own. What a child writes is read with limits (`preck/process/src/output.rs`):

- a line that would be more than 4096 bytes with its mark and newline is passed on in marked pieces, each in one write;
- control characters other than a tab, the line and paragraph separators and the controls of the direction of text are written out (`\x1b`, `\u{2028}`);
- after 8 MiB, and then more than 1 MiB a second, what a child writes is left out, and a line says how many lines that were. The bytes counted are those passed on, with the marks, the written-out characters and these lines (only the last one, when a pipe ends, is not counted). The pipe is read all the same.

A line is passed on when it is whole, so a child that stops in the middle of one holds up nobody; what it had written of it follows when it has ended. When the first process collects a child, and when the engine shuts down, it waits up to a second for what is still in the pipes. Output that is still on its way when the first process is killed is lost.

The tests are in `preck/process/tests/output.rs` and `output.rs`.

## 4. How `gaol` goes

`gaol` is removed from `Cargo.toml` (the workspace), `components/constellation/Cargo.toml` and `components/servo/Cargo.toml`, and so from `Cargo.lock`. What it did, and what replaces each part:

| Part of Servo's | What happens |
| --- | --- |
| `gaol::sandbox::Command` and `Sandbox::start` in `spawn_multiprocess` (Linux, macOS) | Gone. Every child is started by `std::process::Command`, on every system. This also ends the child of a sandbox that was never waited for, which stayed a zombie (G12, the second part). |
| `ChildSandbox::activate` in `run_content_process` | Gone. Replaced by `Lockdown::enter`, before the payload. |
| `content_process_sandbox_profile` for Linux and for macOS: the rules of what a content process may read (`/dev/urandom`, the embedder's resource files, and on macOS the system's fonts and one Mach service) | Gone, with the exports in `servo-constellation`'s `lib.rs`. What a locked-down content process may read is a part of each lockdown (#92, #96), and fonts are #93: it should be read from the broker, not allowed. |
| `embedder_traits::resources::sandbox_access_files` and `sandbox_access_files_dirs` | **Kept**, as they are: they are in the resource reader that embedders implement (`ports/servoshell/egl/ohos/resources.rs` is one). The lockdowns of #92 and #96 will read them. They have no caller in this pull request. |
| The Windows, ARM, RISC-V, Android, OpenHarmony and iOS stubs that panicked or exited | Gone. One code path, with no `cfg` for the system, which is what removes the long condition that was repeated in four files. iOS was a `process::exit`; `Command` there fails to run, and that is an error like any other. |

**What is lost, and it is not much.** The macOS sandbox, which `gaol` could start. This fork builds and ships for Linux and Windows (the roadmap's phases 1 and 2), nobody here has run it on macOS, and a sandbox that was never tested is not worth keeping on the grounds that it exists. `--multiprocess` itself is unchanged on macOS.

## 5. What `--sandbox` does

It is **routed to the crate**, not removed. The option exists in servoshell's command line (`-S`), in the C API (`servo_options_set_sandbox`) and in `Opts::sandbox`, and the roadmap's lockdown will want it. With this change:

- `--sandbox` gives `Confinement::LockedDown`.
- The launcher looks for a lockdown for this system first, **before it makes a connection or starts anything**. Linux has one since #92 ([process-lockdown-linux.md](process-lockdown-linux.md)), and Windows a test token since #91 ([decision record 0004](../decisions/0004-windows-transport.md)), replaced in #270 by pieces of the Windows lockdown; when this note was written no system had, and every other system still has none, so `spawn` returns an error there: "Could not start a content process: a lockdown was asked for (the `--sandbox` option), and this build has none for this system yet; nothing was started". The error is logged, and servoshell ends with it (since #89, a page whose content process cannot start is an error that ends a run that is to end by itself, with exit code 1).
- **Where there is no child at all, servoshell refuses it before it starts anything.** A run without `--multiprocess` (single-process, or `--force-ipc`) never reaches the launcher, so the check cannot live there; in a build without the `multiprocess` feature there is no launcher either. `parse_command_line_arguments` in `ports/servoshell/prefs.rs` refuses `--sandbox` in both cases, with a message that names the option and says what to add or that this build cannot ("--sandbox asks for a lockdown of content processes, and there are none without --multiprocess, so it would change nothing; nothing was started. Add --multiprocess"), and servoshell ends with exit code 1. The logger is not set up yet when arguments are read, so on a desktop the message goes to standard error. It is a refusal and not a warning for the same reason as below. The test is `sandbox_without_content_processes_is_refused_and_says_so` in `prefs.rs`, run by `./mach test-unit`, so it needs no row of its own in `docs/checks.md`.
- The option's help text and the doc comments of `Opts::sandbox` say the same.

This is a change from the first version of this note, which routed only the multi-process case and so left `--sandbox` alone in single-process runs (found in review, round 1).

The other way to do it would be to warn and start the child unconfined. It was not chosen, because a person who types `--sandbox` wants a sandbox, and a run that goes on without one looks like a run that has one. Failing is also what `--sandbox` did before, on every system it was tried on ([process-split.md, 2.3](process-split.md#servos-own-sandbox-does-not-start)); the difference is that it now fails at once and says why, where before it failed after the child had been killed by its own filter. The test `a_lockdown_that_is_asked_for_and_not_there_is_an_error_and_starts_nothing` holds this; since #92 it takes the lockdown away with `Launcher::lockdown(None)`, because Linux has one.

## 6. Servo files that change

| File | Why |
| --- | --- |
| `Cargo.toml` | Remove `gaol`; add `preck-process` to the workspace dependencies |
| `Cargo.lock` | `gaol` out, `preck-process` in; by Cargo |
| `components/constellation/sandboxing.rs` | Rewritten: `UnprivilegedContent` stays here, and `spawn_multiprocess` is four lines that ask the crate. The file goes from 583 lines to 71: the start-up, the waits and the `gaol` profiles go to the crate or away |
| `components/constellation/process_manager.rs` | `Process` is now the crate's `ChildProcess`: one type for every child, collected the same way |
| `components/constellation/lib.rs` | `ContentProcessMessage` and `content_process_sandbox_profile` are no longer exported; `mod process_lifetime;` (#87) goes with the file |
| `components/constellation/Cargo.toml` | `gaol` out; `preck-process` in, behind the feature `multiprocess`; `libc` and `windows-sys`, which #87 added, move to the crate |
| `components/servo/servo.rs` | `run_content_process` begins with `preck_process::enter` and ends its set-up with `started`; `create_sandbox` and the `gaol` imports go |
| `components/servo/Cargo.toml` | The same as the constellation's |
| `components/config/opts.rs` | `content_process_program`; the doc comment of `sandbox` |
| `ports/servoshell/prefs.rs` | servoshell passes itself; the help text of `--sandbox`; `--sandbox` without a child to lock down is refused, with a test |

`components/constellation/event_loop.rs`, `serviceworker.rs` and `sharedworker.rs` are **not** changed: they call `spawn_multiprocess` as before, and their `Process` is the new type. Our files: `preck/process/` (new), `docs/design/process-launch.md`, `docs/checks.md`, and one step each in `.github/workflows/build-linux.yml` and `build-windows.yml`.

## 7. How it fits #87 and #89

**#89 (an error instead of a hang) has landed, and this builds on it.** Its waits, its 15-second limit, its 100 ms poll, its messages ("Could not start a content process: …") and its four tests moved into the crate: the first two are `a_program_that_does_not_exist_is_an_error` and `a_child_that_ends_without_connecting_is_an_error` here, the third is `a_child_that_ends_before_it_has_started_is_an_error`, and the fourth, a process that says that it has started, is every test that starts a child. Two differences, both on purpose. A child that fails after it has been started is now **always** ended, not only an unsandboxed one past its time, because there are no sandboxed children that cannot be ended any more. And the child can say why it failed (`Failed(reason)`), so that a lockdown that fails in the child is reported with its reason and not as "ended before it could start".

**#87 (content processes end with the first process) is [pull request #196](https://github.com/Preckster/project-sisu/pull/196), merged while this was being written, and this change moved its code.** It had added `components/constellation/process_lifetime.rs`: `before_spawn(&mut Command)` (the parent-death signal on Linux) and `after_spawn(&Child)` (a job object on Windows), and two calls to them in `spawn_unsandboxed_program` in `sandboxing.rs`. That function is gone, so:

- `process_lifetime.rs` is now `preck/process/src/lifetime.rs`, with its code unchanged (only its header and the paragraph about `gaol` are new), and `Launcher::spawn` calls `before_spawn(&mut command)` before `command.spawn()` and `after_spawn(&child)` after it. `libc` (Linux) and `windows-sys` (Windows) are dependencies of `preck-process` and no longer of the constellation. This is the crate's "lifetime" of issue #90.
- #87's two functions are not lockdowns: they run for every child, with or without `--sandbox`, so they are not `Lockdown` methods. They are the launcher's own.
- #87's smoke check, which kills servoshell and requires that no content process is left 5 seconds later, passes with this change, and it is now also the test of the move: it exercises `lifetime` through the launcher on Linux and on Windows.
- #87's note that `gaol` "starts them through two `fork`s, so the parent that the signal would watch is a process that ends at once" no longer holds: there is no `gaol`. A lockdown that starts a child some other way has `prepare` and `adopt` to keep it under the first process.
- The Windows job object is also where #96 will put limits on the children (memory, handles); it is a good first resident of the launcher.

## 8. What this does not do

| Not done | Why, and where |
| --- | --- |
| Any lockdown | Issues #92 (Linux, done: [process-lockdown-linux.md](process-lockdown-linux.md)) and #96 (Windows). This is the place they plug into. |
| A transport on Windows that needs no handle to the other process (G8) | Done in #91: [decision record 0004](../decisions/0004-windows-transport.md). On Windows the child now inherits its first channel and a control pipe, and since #271 the channel on which it is told things, and what follows `--content-process` is `inherited:` and the numbers of the three handles (`preck/process/src/first_channel.rs`); on the other systems it is still the name of a connection. Since #272 a child on Windows also asks the first process, over the control pipe, for every channel that it makes afterwards, and makes no pipe of its own for one ([decision record 0004, section 9](../decisions/0004-windows-transport.md#9-a-child-asks-the-first-process-for-its-channels)). |
| A small program with no interface for the child | G14 is the ability to name one, and that is done. Making one is not in this issue. |
| Dead children and their tabs (G11, G12's first part) | Issue #4 of the plan. |
| Fewer options and preferences for a child (G13) | #94. |

## 9. Risks

1. **The two extra messages.** Measured by the tests, not benchmarked: a locked-down start has one round trip more. If the lockdown is ever too slow to matter, this is not why.
2. **`Opts` carries a path to every child.** The program's own path, one more field. It is in the children's `Opts` and read by none of them.
3. **A merge of Servo that changes `sandboxing.rs`.** See [section 1](#1-what-issue-90-asks-for-and-where-it-is): it conflicts with a short file, and the right resolution is to take the change into the crate.
4. **A child that does not call `enter` first.** It is not locked down, and the launcher cannot tell until it times out (the child never connects, so the wait ends in an error after 60 seconds). That is the right failure. A child that does connect but skips `enter` cannot be told apart from one that uses it, which is why what must hold whatever the child does goes into `prepare` and `adopt`.
