<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Tests of `preck-process`

The `cargo test` steps of this crate in the two build workflows, one row for each command, in alphabetical order of the command. The rules of these tables: [Tests of each crate](../../checks.md#tests-of-each-crate).

| Command | Runs on | What it is |
| --- | --- | --- |
| `cargo test -p preck-process` | Linux and Windows | The crate through which every child process is started (issue #90, [`design/process-launch.md`](../../design/process-launch.md)). One item for each test file [below](#cargo-test--p-preck-process). |
| `cargo test -p preck-process --release --test lockdown_log` | Linux | A release build does not contain that mode (issue #935): neither its lines nor the names of its variables are in a program that has the whole lockdown in it, and a child that is told to log starts and writes nothing. It runs without `sccache`, so that nothing of a release build goes into the build cache; it compiles some 30 small crates, under a minute. |

## `cargo test -p preck-process`

- `src/`: A unit test of the launcher's own two channels (issue #271): a program of Windows that ends at once is started in a child's place with the three handles inherited, and once it has ended the launcher can no longer write to the channel on which a child is told things, and the channel on which a child reports has closed, each within 5 seconds; the list of a compiler refuses to make memory executable with `mprotect` (issue #2070);
  so the launcher holds neither of the child's ends.
  Another (issue #772): what the launcher sends a child on the first channel is on that child's account, so that shared memory which the child does not take is refused beyond the bound of the `ipc-channel` fork.
- `tests/child_signal.rs` (Linux, issue #1269): the test program is run again with `SIGCHLD` ignored, and a child of the launcher and a program of `start_program` are still there to be collected when they have ended. A handler that an embedder has set stays, unless it asks the kernel to collect the children (`SA_NOCLDWAIT`).
- `tests/descriptors.rs`: a content process cannot use up the descriptors in flight that the first process needs (F37, issue #511).
- `tests/first_process_limit.rs`: the first process raises its own limit on open descriptors to what its bounds assume (F37, issue #511).
- `tests/launch.rs`: It starts a real child, a small program of its own, and tests: that a lockdown's hooks run before the child receives its channels, in a fixed order (the log of the two processes is compared line by line);
  that a lockdown that fails in the child stops the start before any data is sent;
  that `--sandbox` on a system with no lockdown is an error and starts nothing;
  that the program the embedder names is the one that runs;
  and, from issue #89, that a child that cannot be run, ends without connecting, or ends before it has started is an error and not a wait for ever;
  and, from issue #1910, on Linux, that a start during which the launcher and its child were stopped for longer than the time for a step still succeeds (two unit tests in `src/launcher.rs` have the counting itself, on every system); and, on Linux, that the launcher as a program gets it does not give up a child that connects only after 17 seconds.
- `tests/linux_lockdown.rs`: On Linux it also runs the test lockdown of issue #92 ([`design/process-lockdown-linux.md`](../../design/process-lockdown-linux.md)) in a real child: a file that opens elsewhere fails with `PermissionDenied`, in any thread, and the log names the path (a path with a line break stays on one line);
  a socket of any family and a started program fail and the log names the family and the program (the program started four ways: Rust's `Command`, `fork` and `exec`, `posix_spawn` and `execv`, and none is ended by a signal);
  a call that sets the action for `SIGSYS` does not remove the handler;
  `socketpair` still works;
  the child is not killed and ends with exit code 0;
  the log can also carry the stack of each refusal (`PRECK_LOCKDOWN_STACKS`);
  a call that a process is refused again is in the log once, and every time with the stacks (issue #456);
  and memory that is writable and executable at once is refused, while writable memory can be made executable only when the engine makes machine code (skipped, with a message, on a kernel older than 6.3);
  since issue #94, that the few files which describe the machine (`/proc/stat`, `/sys/devices/system/cpu/online` and the others of `MACHINE_INFORMATION`) can be read and nothing next to them (`/proc/self/status`, the files of a thread under `/proc/self/task` and `/proc/thread-self` (issue #938), an open to write), and that no open to read leaves a line from the child;
  that the child's first line in the log is `preck-lockdown: content process <number>: open, socket and exec are refused ...`, which the smoke test with `--sandbox` requires of every content process;
  since issue #621, that the child finds nothing of the process that started it in `/proc` (a made-up secret in its `environ`, `maps`, `cmdline`, `fd` and `cwd`), and holds no descriptor of a directory (issue #938), under a mount namespace and under Landlock, while the same child with no lockdown finds all five, that what is next to the listed files (`cgroup.procs`, `cpuidle`, `vulnerabilities`) cannot be opened, that every call that changes a file's mode, owner, size, times or attributes is refused and logged and leaves the file as it was, and that the files which describe the machine are read under either rule;
  since issue #937, that what is not on the allow list is refused and named (among them `kill`, `tgkill` of another process, `clone` with each namespace flag, `setns`, `fallocate`, an `ioctl` off the short list, `bind`, `connect`, mapping a file as code with `mmap`, memory made writable and executable, `memfd_create` without `MFD_NOEXEC_SEAL` (a unit test has the rules of a kernel without the flag), setting another limit than that on descriptors, each call that sends or receives with `MSG_OOB`, a `getsockopt` for anything but `SO_SNDBUF`, attaching a socket filter with `setsockopt`, on x86-64 `arch_prctl`), each of which a child with no lockdown is not refused with `EPERM`, that what the list gives works, that a call newer than the list gets `ENOSYS`, that the limit on addresses is set, and the one on threads in a mount namespace and not under Landlock;
  since issue #939, that with the system call filter left out Landlock 6 or later still refuses a signal and an abstract socket outside the lockdown, and that the start line says whether Landlock holds them.
- `tests/lockdown_log.rs`: Since issue #935, on Linux, the mode that logs what an allow list would refuse ([`design/process-lockdown-linux.md`](../../design/process-lockdown-linux.md), 2.8) in a real child:
  a call that is not listed is written once and runs, also with every signal blocked (without the setting the same calls are refused);
  a new process is written and a new thread is not;
  what the lockdown refuses stays refused;
  with `all` listed calls are written too, and no `clone3`, which the lockdown answers before the mode sees it;
  a child that has a second thread is not started;
  without the variable nothing is.
- `tests/media_lockdown.rs`: Since issue #1236 the launcher keeps the limit on threads that the lockdown names, for the first process to count against. Since issue #460, on Linux, the lockdown of the media process ([`design/process-broker/454-media-process.md`](../../design/process-broker/454-media-process.md), section 8.3) in a real child, under a mount namespace and under Landlock: that the threads of another program of the user do not count against the limit on threads (set in a mount namespace, none under Landlock), that under Landlock threads with the default stack end with `EAGAIN` before there are as many as the limit on addresses holds stacks (issue #1236), and that on a kernel without `MFD_NOEXEC_SEAL` (stood for by a filter) shared memory is made and sent without it (issue #1154); the listed files can be read, also through a link, and no other;
  the writing end of the sound's pipe is kept, and the pipe ends with the child;
  nothing can be written, created, renamed or removed, with the system call filter and without it;
  no program and no new process can be started;
  no socket can be made or connected;
  no capability is left in the namespace;
  no device and no display's name;
  no writable and executable memory, and nothing written into a file in memory can be mapped as code;
  the handler of refused calls stays;
  the limits on address space and threads;
  system calls that are not listed;
  a descriptor held from before is useless;
  a refused namespace leaves Landlock, and without Landlock nothing starts;
  and a media child is not started without its lockdown.
  A machine that has only one of the two rules skips the other with a message;
  in CI the job first runs with the runner's refusal of a user namespace and then lifts it and requires both (`PRECK_MEDIA_TESTS_NEED_BOTH`), of this and of the test of issue #621.
- `tests/output.rs`: Since issue #936, what a child writes to, with real children:
  its standard streams are pipes of its own and never the first process's terminal or log, nor another child's pipe, and on Linux nothing else of the first process stays open in it;
  each line it writes is passed on with the mark of its process;
  a child that stops halfway or floods holds up nobody;
  and it is collected only when its output has been passed on.
- `tests/crash_trace.rs`: On Linux and Windows (issue #2797), with real children, with and without the system's lockdown:
  what a child writes to its error output is never read as its crash trace, also where it holds the lines of one;
  and the lines that it writes to the pipe for the trace reach the watch, also under the lockdowns of a media process and a compiler, which drop every descriptor that they do not know.
  Since issue #2946, once a child has taken the pipe, its name is gone from the environment and no program that the child starts would be given it.
- `tests/windows_handle_rules.rs`: On Windows (issue #1566), the rules of the written list of a content process's handles, each on handles that are made up in the test: a shared channel is a sending end, a section, shared or not, is memory only, and no handle has a right that its entry does not give, and a third file without a name passes only where the pipe for a crash trace is listed; where something looks wrongly shared the handles are listed once more, what is shared counts in the second listing, and everything else wrong in either counts. On a real pipe and two real sections, that the two ends and a file behind a section are told apart.
- `tests/windows_inherit.rs`: On Windows (issue #1066), a socket of the first process that may be inherited is in no content process, started with no lockdown, with a lockdown that leaves the start as it is, with the test token or with the lockdown of `--sandbox`;
  and a program that `start_program` starts while the ends of a content process's channels may be inherited holds none of them, where one that Rust starts at that moment holds all three.
  These tests run in the workflow `Windows lockdown` too.
- `tests/windows_lockdown.rs`: Since issue #2828, the lockdown of a media process with Windows' decoder (an AppContainer
  with `no-win32k`): a real child under it opens no file of the user's, connects neither to this computer nor to another,
  starts no program, cannot commit 1.5 GiB and cannot load the window system, while it starts threads, passes shared
  memory both ways and writes in its container's own folder and registry key; its job reports the 1 GiB. The container's
  profile is gone once the launcher lets go of the child, and one that an ended first process left behind is removed at
  the next start. Deleting a profile follows no junction in its folder: the file in the folder outside survives it.
  The child sets a junction inside its own folder and is refused one to the user's folder.
  No other kind of child is started under it.
  Since issue #96 also, on Windows: the probe of the pieces of the Windows lockdown ([`design/process-lockdown-windows.md`](../../design/process-lockdown-windows.md)), which are a test tool;
  since issue #270 the ones that are turned on are what `--sandbox` uses, since issue #945 those of the shape.
  For each of 23 descriptions of pieces it starts a real child under them, once through the hook alone and once by the launcher;
  the last of the 23 names no pieces, and is the lockdown that the crate chooses when nobody names one, which is what `--sandbox` gets.
  The child tries what a lockdown is to refuse (other processes, the user's files and registry, the network, a new program, new machine code, pipes, libraries, a library with a low label, a font from memory, the clipboard) and the step prints what Windows answered to each, on lines that begin `probe|`.
  Of the child that is started as `--sandbox` starts it, it requires what it requires of the shape of the design, each policy as Windows reports it, that the window system cannot be loaded, and that the same child under the plainest piece answers otherwise;
  a child of its own that asks about a handle that is not one, or waits for it, is ended by Windows;
  and handles pass both ways and the child hears on a channel that it made.
  A requirement that is not met is printed on a line that begins `probe-requirement|`, with the piece's name.
  Since issue #1426 the child tries for half a second to open the clipboard, because only one program at a time has it open:
  it is required that a child opens a clipboard that the test holds for a moment, and that one held until the child has ended, and the job's limits (`low,job,job-ui`), still refuse it.
  Since issue #271 also, of the start (section 5.11 of that note): the launcher makes the channel on which a child is told things and the child inherits it, so that a child makes no channel in order to start.
  Two children show it: the launcher starts the child under `restricted`, and it starts a child under `lockdown` that takes the starting token off its thread before step 2 of the start, says that the thread had none when the step was done (Windows' error 1008), and puts it back for the lockdown to give up.
  Each is required to say that it had made no channel and had asked the first process for none when step 2 was done (since issue #272 a child can ask for one, so that it is the count that says that the start needs none).
  What is not as required of these is printed on a line that begins `probe-requirement|the start|`.
  Since issue #272 also, of a child's channels (section 5.12 of that note): a child that the launcher started asks the first process for every channel that it makes.
  Under each of seven descriptions whose token refuses a pipe that is made and opened by name (`restricted`, `lockdown` and `low,untrusted` among them, and the two shapes of the design), the test requires that the same child, started alone, is refused a channel, and that the child that the launcher started makes one, sends the first process the sending end of one with shared memory and with bytes that need a channel of their own, hears on it, and by its own count made no channel itself and asked for some;
  the count is required under the plainest token and of the child that is started as `--sandbox` starts it as well, where the token allows the name and only the count shows the change.
  Each child that the launcher started asks for a hundred channels more, and the step prints what one cost on a line that begins `probe-time|`, beside what one costs the first process;
  nothing is required of the figures.
  What is not as required is printed on a line that begins `probe-requirement|channels|`.
  The older requirements of the plainest piece, of the job and of the two shapes, which follow, are printed in the same way since then (`the plainest piece`, `the job by itself`, `the shapes`), and the test fails at the end if there is one such line;
  that a name that is no piece starts nothing is a test of its own, with plain assertions.
  It also requires that the plainest piece does what the test token does, that a job of the child's own shows in what the child reads of the innermost job that it is in (one process at most, and with `job-ui` every limit on the window system) and in what it is refused (a new program, a desktop), because "in a job" is true of every child of the launcher;
  and of the two shapes of the design that Windows reports a restricted token at untrusted integrity, that the child reads those limits, that the child can open no other process, no file of the user and no part of the registry, that handles still reach it from the first process, and that new machine code is refused in the shape that bans it;
  and that a name that is no piece starts nothing.
  On a runner it puts a word into the clipboard;
  elsewhere it leaves the clipboard alone.
  Since issue #944 also (section 5.13 of that note): under the piece `desktop` the child is on a desktop that is not the first process's, and a message to a window of the first process is refused;
  a child that finds itself on another desktop than the one it was told does not enter;
  no token that the lockdown makes holds a privilege, the starting token included;
  a child inherits an event that is on the list of handles and not one that is left off it;
  and every handle that the probe's child holds after `enter` and `start`, under three descriptions (`--sandbox` and the two shapes of section 6 of that note), is on a list written in the test, with no more than two files that cannot be named (standard output and standard error).
  These tests run in the workflow `Windows lockdown` too, on Windows 11 and Windows Server 2025.
- `tests/windows_token.rs`: On Windows it also runs the tests of the test token of issue #91 ([decision record 0004](../../decisions/0004-windows-transport.md)) in a real child, which is started at low integrity: the child reports its integrity level and that `OpenProcess` on the process that started it is refused with "access denied" for `PROCESS_DUP_HANDLE` and for each of fifteen other rights, `PROCESS_TERMINATE` and `SYNCHRONIZE` among them, so that it cannot open that process at all (the same child without the token opens it with every one of them, so the refusals are the token's;
  the step prints both lists);
  its first channel is a handle that it inherited;
  a channel, shared memory and a message too large for one write pass from the child to the first process and back, and between two such children;
  and 500 messages with a handle each arrive in order (the step prints what one costs the child).
  Since issue #243 also: the first process sends a large message to a child under the token that keeps the receiving end, reads nothing and is then killed;
  `send` returns an error within 5 seconds of the kill (the step prints how long it took), a receiving end inside the message is closed, and the launcher has set the limit for a receiver that is there and takes nothing (`LARGE_SEND_LIMIT`, 30 seconds).
  Since issue #272 also, for a small message, which a pipe takes without a reader: the first process holds the sending ends of two channels whose receiving ends are in such a child, one that it made itself and one that the child asked it for, and after the child is killed a `send` on each returns an error within 5 seconds, which it does only if no other process holds the receiving end (the step prints how long each took).
