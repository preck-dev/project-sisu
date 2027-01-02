<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# A test lockdown on Linux

- **Status:** proposed; it becomes the design when its pull request is merged
- **Date:** 11 December 2026
- **Issue:** [#92](https://github.com/Preckster/project-sisu/issues/92)
- **Builds on:** [starting processes behind one crate](process-launch.md) (#90), [the process split](process-split.md) (#54), sections 4 (gaps G4 to G7 and G13) and 6 (step 8); [the plan for the Boa swap](boa-swap.md) and the test of #40 for the ban on new machine code
- **Feeds:** #93 (fonts through the broker) and #94 (no other files, programs or media library in a content process): [section 5](#5-the-work-list-for-93-and-94) is their work list

**Nothing may call it a sandbox yet.** It began as a test tool (#92) that named what it refused. Since [#937](https://github.com/preck-dev/project-sisu/issues/937) its system call filter is an allow list ([2.9](#29-the-allow-list)), but what [2.5](#25-the-rule-over-paths) and [2.6](#26-the-files-that-describe-the-machine) name as open is not all closed, and `--sandbox` is off by default.

## In brief

| Question | Answer |
| --- | --- |
| What is it? | `preck_process::LinuxLockdown`, in `preck/process/src/linux.rs`: a rule over paths and a system call filter that a content process or worker process applies to itself, in `Lockdown::enter`, before it receives any channel, option or preference. It is what `servoshell --multiprocess --sandbox` starts the child with on Linux (x86-64 and aarch64). |
| What does it refuse? | Opening a file (`open`, `openat`, `openat2`, `creat`, `open_by_handle_at`, `open_tree`, `open_tree_attr`; on x86-64 every call of the x32 interface), making a socket (`socket`, any family) and starting a program (`execve`, `execveat`); also `io_uring_setup`, which opens files another way; and, since [#621](https://github.com/Preckster/project-sisu/issues/621), changing a file's mode, owner, size by its path, times or attributes (the `chmod`, `chown`, `utime` and `xattr` families, `truncate` and `file_setattr`; [2.5](#25-the-rule-over-paths)). Since [#937](https://github.com/preck-dev/project-sisu/issues/937) these are examples: **every call that is not on the allow list of [2.9](#29-the-allow-list) is refused**. `socketpair` and `memfd_create` are on it, with conditions, because the channels between processes are made with them. Two more things are answered so that a program is refused with an error and not killed: `clone3` returns `ENOSYS`, and setting the action for `SIGSYS` does nothing ([2.3](#23-starting-programs-and-the-library-that-does-it)). |
| How does it refuse? | The call returns `EPERM`; the program sees `PermissionDenied`. **Nothing is killed.** |
| How does the log say what was asked for? | The filter answers the refused calls with `SECCOMP_RET_TRAP`. The kernel then sends `SIGSYS` to the thread that made the call, and a handler writes one line to the child's standard error, which is servoshell's log, and sets the call's result to `-EPERM`. The line names the path, the socket family or the program: `preck-lockdown: content process 4242: openat("/etc/fonts/fonts.conf") was refused (EPERM)`. It is written the first time a process asks for that thing, and not again ([2.7](#27-what-a-panic-reads-and-why-a-refusal-is-written-once)). |
| And new machine code? | `prctl(PR_SET_MDWE, PR_MDWE_REFUSE_EXEC_GAIN)`: from Linux 6.3 the kernel refuses to map memory that is writable and executable, and to make writable memory executable. It is the ban of the test of #40 (`preck/js/tests/no_new_machine_code.rs`). It is on **only where the engine allows it**: a build whose engine makes machine code at run time (SpiderMonkey with `js_jit`, which is servoshell's default) cannot run under it, so there it is off, and the log says so. |
| Which crate? | `seccompiler` 0.5.0, from the rust-vmm project (it is what Firecracker uses). [Section 3](#3-the-crate). |
| How is it tested? | `cargo test -p preck-process` starts a real child that enters the lockdown and tries what it refuses ([section 4](#4-how-it-is-tested)); and the smoke test is run with it, with `preck-headless smoke --sandbox` ([section 5](#5-the-work-list-for-93-and-94)). |

## 1. What issue #92 asks for, and where it is

| Issue #92 asks for | Where |
| --- | --- |
| A system call filter, applied through the hook of #90, switched on by an option, that makes opening files, making sockets and starting programs fail with an error | `LinuxLockdown::enter`; the option is `--sandbox` (`-S`) of servoshell, which already reached the hook; [section 2](#2-how-it-works) |
| The run's log names what was asked for (the path, the socket family, the program) | The handler of `SIGSYS`; [section 2](#2-how-it-works) |
| The ban on new machine code where the engine allows it | `LinuxLockdown::forbid_new_machine_code` and the feature `engine-makes-machine-code`; [section 2.4](#24-the-ban-on-new-machine-code) |
| With the option, a content process that opens a file gets an error and the log names the path; nothing is killed | The test `opening_a_file_is_an_error_the_log_names_the_path_and_nothing_is_killed`, and the run of [section 5](#5-the-work-list-for-93-and-94) |
| The smoke test is run with it and the failures are recorded as the work list for #93 and #94 | [Section 5](#5-the-work-list-for-93-and-94); `preck-headless smoke --sandbox` |

## 2. How it works

### 2.1 The order

`Lockdown::enter` runs in the child, after it has connected to the launcher and before the launcher has sent the payload (the order of [process-launch.md, section 3](process-launch.md#3-where-the-lockdown-hook-runs), unchanged). So the channels, the options and the preferences arrive in a child that is already locked down. In `enter` the lockdown, in this order:

1. remembers the kind of the child, for the log;
2. installs the handler of `SIGSYS`;
3. bans new machine code, if it was asked to;
4. holds the process to a short list of paths, read-only, with a mount namespace or with Landlock (issue #621, [2.5](#25-the-rule-over-paths));
5. builds the filter and applies it to **every thread** of the process (`SECCOMP_FILTER_FLAG_TSYNC`). `PR_SET_NO_NEW_PRIVS` is set by then, so no privilege is needed;
6. writes one line saying that it is on, and whether new machine code is banned.

Nothing is done in the launcher (`prepare` and `adopt` keep their defaults): a system call filter can only be the process's own, and what the launcher could add (a control group) is not part of a test tool. The namespaces of the rule over paths are made by the child itself.

### 2.2 Refusing, and saying so

A filter that answered `SECCOMP_RET_ERRNO` would refuse silently: the kernel gives the error back and nothing in the process knows which path was asked for. `SECCOMP_RET_USER_NOTIF` could say it, but it needs a second thread or process to read the notifications, and that thread would be under the same filter. So the filter uses `SECCOMP_RET_TRAP`: the kernel does not run the call, and sends `SIGSYS` to the calling thread, with the thread's registers in the signal's context. The handler (`on_refused`):

- reads the number of the call and its first three arguments from the registers;
- for a call that names a path, reads the path from the process's own memory with `process_vm_readv` (a bad address gives `EFAULT` and not a fault inside the handler), up to 512 bytes;
- builds one line in a buffer on the stack and, if this process has not been refused the same thing before ([2.7](#27-what-a-panic-reads-and-why-a-refusal-is-written-once)), writes it to standard error with one `write` (it allocates nothing and takes no lock, as a signal handler must; the filter lets `write`, `getpid` and `process_vm_readv` through);
- sets the register that holds the call's result to `-EPERM`, so that the program continues after the call with an error.

**What the line says.** `openat("/path")` (also `open`, `openat2`, `creat`, `open_tree`, `open_tree_attr`, `execve` and `execveat`, each with its path), `socket(family AF_INET)` (the family by name for `AF_UNIX`, `AF_INET`, `AF_INET6`, `AF_NETLINK`, `AF_PACKET` and `AF_VSOCK`, and by number for any other), `open_by_handle_at()` and `io_uring_setup()`; and each call that changes a file by its name, with its path (`chmod("/path")`) or, when it works on a descriptor, without (`fchmod()`). The line begins with `preck-lockdown:`, then the kind and the process number, and ends `was refused (EPERM)`.

**What a page can do to the log.** The path is a string that a page can influence, and it is written to a log that people read. Every byte that is not printable ASCII is written as `\xNN`, and `"` and `\` get a backslash, so a path cannot add a line or a terminal escape sequence (a test holds this). A path longer than 512 bytes is cut and ends in `...`. A call that is refused a second time in one process is not written again, and after 5,000 lines (5,000 different things asked for) the handler says so once and writes no more, so that a loop cannot fill the disk; the refusals go on.

**Where it goes.** To standard error, which in a child is a pipe to servoshell. servoshell passes each line on to its own standard error with the process before it, `[content 4242] preck-lockdown: ...` ([process-launch.md, section 3.1](process-launch.md#31-what-a-child-writes)), and `preck-headless` keeps that in the run's log file. It does not go through the `log` crate, which cannot be used inside a signal handler.

**Where it was asked from.** With `PRECK_LOCKDOWN_STACKS=1` in the child's environment (servoshell inherits it, and its content processes do in a developer build, [process-split.md, 3.7](process-split.md#37-the-environment-of-a-child)), every refusal is written, also one that the process was refused before, and each is followed by the stack of the call, one frame to a line as `module(symbol+offset)[address]` (glibc puts a space before the bracket in newer versions), written by glibc's `backtrace_symbols_fd`. For the executable the offset is for `addr2line -e` (on a build with debug information it gives the function, the file and the line). It is how the work list of [section 5](#5-the-work-list-for-93-and-94) was traced to its source lines. It is off by default, because `backtrace` is not safe in a signal handler if the thread was in the allocator or the loader.

**What it does not catch.**

- A program that blocks `SIGSYS` gets the kernel's default for the signal, which kills the process. Servo and SpiderMonkey do not. A call that *sets* the action of `SIGSYS` is answered with success and does nothing ([2.3](#23-starting-programs-and-the-library-that-does-it)), so a program cannot lose the handler that way.
- A call made by `int 0x80` is the wrong architecture for the filter, and `seccompiler` ends the process for it. A call of the x32 interface has the architecture of x86-64 and bit 30 set in its number, which a list of exact numbers does not match; so on x86-64 one more filter traps every number from `0x40000000` up, and the call is refused with `EPERM` and logged as `system call` and the number, whether or not the kernel has x32. Nothing in the engine makes either kind.
- Since [#938](https://github.com/preck-dev/project-sisu/issues/938) an `open` to read is not the filter's to refuse: the rule over paths of [2.5](#25-the-rule-over-paths) answers it, the handler never sees it and nothing is written by the child ([2.6](#26-the-files-that-describe-the-machine)). An open that writes is refused and logged.
- `socketpair` is allowed and `socket(AF_UNIX)` is not. The channels between processes are `socketpair`s, so a content process that makes a new channel works; it cannot connect to a name, which is how it first connected, before it was locked down.

### 2.3 Starting programs, and the library that does it

A program is started by a child that the C library makes and that then calls `execve`, and **how the library makes that child decides whether the handler is there to answer**. Three ways were tried in a child that has entered the lockdown (`making_sockets_and_starting_programs_are_errors_and_the_log_names_them`), and they were not the same:

| How the program is started | Without the two rules below | With them |
| --- | --- | --- |
| `fork` and `exec`, which Rust uses when it must run code in the child (`CommandExt::pre_exec`) | `PermissionDenied`, and a line in the log | the same |
| `posix_spawn`, which Rust's `Command` uses when it can, and `posix_spawn` called directly | **The program that was being started was ended by `SIGSYS`**, and the log had nothing: the handler never ran. `Command::status` then returned `Ok`, with the status "signal 31" | `PermissionDenied`, and a line in the log, in both |

That is the opposite of what #92 asks ("an error, not a kill"). The cause is in how glibc 2.41's `posix_spawn` makes its child, with `clone3`; it was found by taking the cases apart (the same `execve` in a child made with `clone`, with all signals blocked and put back, and with the handler reset, all worked), not by reading glibc, so the explanation is a consequence of what was seen and not a proof. Two rules, in two more filters, make it work, and each has a test:

1. **`clone3` returns `ENOSYS`.** glibc then makes the child with `clone`, as it does on a kernel that has no `clone3`. Threads are made the same way and also fall back. This is the rule that matters for `posix_spawn`.
2. **A call that sets the action for `SIGSYS` (a new action and no place for the old one, which is what glibc's own reset of the handlers does) returns success and does nothing.** Without this the `clone` path would reset the handler in the child, because glibc resets every handler there. A call that also asks for the old action works as before. The test `reset SIGSYS` calls `sigaction(SIGSYS, SIG_DFL)` and then opens a file: it still fails with an error and is not a kill.

The cost is that a program under the lockdown cannot change what happens at `SIGSYS`, and that `clone3` is unavailable, in a process that is a test of the engine and not an engine. [Section 6](#6-what-this-does-not-do) lists it.

### 2.4 The ban on new machine code

`prctl(PR_SET_MDWE, PR_MDWE_REFUSE_EXEC_GAIN)` is the same call as in the test of #40, applied here by the lockdown. The ban cannot be lifted, and it is inherited by every process the child starts (it can start none). An engine that makes machine code at run time cannot run under it, so whether it is on is decided where the build knows its engine:

- `LinuxLockdown::forbid_new_machine_code(bool)` is the switch, on by default.
- `preck-process` has a feature, `engine-makes-machine-code`. Servo's `js_jit` turns it on (`components/servo/Cargo.toml`: `js_jit = ["script/js_jit", "preck-process?/engine-makes-machine-code"]`), so a servoshell with SpiderMonkey's JIT, which is the default, does not ban. A build without `js_jit`, and the build of `cargo test -p preck-process` on its own, does.
- The line that the child writes when it locks down says which it is: `new machine code is banned`, `new machine code is not banned (this engine makes machine code)`, or `new machine code is NOT banned, because the kernel refused PR_SET_MDWE (...)` on a kernel older than 6.3, which does not fail the start: the rest of the lockdown is in place.

When the Boa swap has landed, the feature is the one thing to take out of `js_jit`'s list, and every locked-down content process bans new machine code. [Section 5](#5-the-work-list-for-93-and-94) says what a SpiderMonkey build without its JIT does under the ban.

### 2.5 The rule over paths

Added by [#621](https://github.com/Preckster/project-sisu/issues/621): a content process could read the first process's environment, proxy password included, through `/proc`, by way of a descriptor of `/` that the lockdown then kept in the child. Since [#938](https://github.com/preck-dev/project-sisu/issues/938) there is no such descriptor, every `open` to read is let through and this rule is what guards it, as in the media process. The mechanism is that of the media process's lockdown ([454-media-process.md, 8.3](process-broker/454-media-process.md#83-what-the-media-process-may-open-and-call)), with a shorter list; [process-split.md, 3.7](process-split.md#37-the-environment-of-a-child) says what was taken over.

- **A new user, mount and network namespace**, with an empty root that holds the listed paths, read-only. Nothing else exists: not `/proc` of any other process, not the user's files.
- **Landlock** where the system refuses that (Ubuntu's AppArmor does, to an ordinary program). The paths exist and are refused. It also refuses the parts of another process's `/proc` that the kernel guards as it guards a debugger.
- **Signals and abstract sockets** ([#939](https://github.com/preck-dev/project-sisu/issues/939)). From version 6 of Landlock (Linux 6.12) the process can send no signal to, and connect to no abstract `AF_UNIX` socket of, a process outside its own lockdown, under either rule: under a namespace a rule set with these two scopes and no rule over files is added after the namespace is made. This is a second guard: the filter of [2.9](#29-the-allow-list) refuses both already. An older kernel, or one without Landlock, starts the process as before, without this guard. The start line of the lockdown says which it is: `signals and abstract sockets are held by Landlock`, or `... are NOT held by Landlock` and why (its version is older than 6, or there is none). The media process gets the same, in the same code.
- **Where neither works the child is not started**, as for the media process: a `--sandbox` under which the first process can still be read would mislead.
- **The list** is the files of 2.6. No directory of `/proc` is on it: `/proc/self/task` would give each thread's table of mounts, control group and environment. The files with a core's number in their name (`cpu<N>/cpu_capacity`) are worked out before the rule is set and listed one by one. No directory of `/sys` is on it, so what the cores are doing (`cpuidle`, `cpufreq`), `vulnerabilities` and the control groups cannot be opened. A core that appears later is read as one with no capacity.
- **What changes for a program** that asks about a path without opening it (`stat`, `readlink`), which the filter lets through: in a namespace a path that is not listed, `/proc/self/exe` among them, is not there.
- **The calls that change a file's mode, owner, size, times or attributes are refused by the filter**, under either rule, because Landlock does not hold them (`truncate` only from its third version): `chmod`, `fchmod`, `fchmodat`, `fchmodat2`, `chown`, `lchown`, `fchown`, `fchownat`, `truncate`, `setxattr`, `lsetxattr`, `fsetxattr`, `setxattrat`, `removexattr`, `lremovexattr`, `fremovexattr`, `removexattrat`, `file_setattr`, `utime`, `utimes`, `utimensat` and `futimesat`. `ftruncate` stays, for the shared memory of the channels; it needs a descriptor that is open to write.

**What stays open.** Under either rule a process that has been taken over can still:

- use the standard output and error, which are kept. Since issue #936 they are pipes of the process's own ([process-launch.md, section 3.1](process-launch.md#31-what-a-child-writes)), not the terminal, a log file or another child's, so what the process can do with them is to write lines that the first process passes on with its mark.

Under Landlock it can also `stat` and `readlink` every path, so that the numbers and owners of the processes under `/proc` can be read, and it can make a descriptor of any path with `O_PATH`, which Landlock does not hold and which gives no more than `stat`. `/proc/self/mountinfo`, the system's whole table of mounts, is not on the list, so neither rule lets it be opened.

### 2.6 The files that describe the machine

Added by #94 ([process-other-files.md, section 5](process-other-files.md#5-the-files-that-describe-the-machine)). The C library, the JavaScript engine and Rust's standard library read a few files of `/proc` and `/sys` in every content process, in code that Servo does not own: `MACHINE_INFORMATION` in `preck/process/src/linux.rs` is a list of exact paths, with the time zone's files where the engine reads them ([#1976](https://github.com/preck-dev/project-sisu/issues/1976): SpiderMonkey does, Boa's build does not) and one pattern (a core's `cpu_capacity`). The rule over paths of [2.5](#25-the-rule-over-paths) leaves exactly these.

**The `stat` file of a thread is refused.** `mozglue` reads `/proc/self/task/<id>/stat` and `/proc/self/stat` to work out when the process was started. The first cannot be listed without the directory, so the read fails and `mozglue` takes the time at which the program's start-up code ran, which is a little later. The log of the files says nothing about this one refusal.

**Opening to read** ([#938](https://github.com/preck-dev/project-sisu/issues/938)). The filter lets every `open` and `openat` through whose flags do not write, create or truncate, as the media process's list does; `openat2` keeps its flags in memory, where a filter cannot read them, and is answered with `ENOSYS`. A file that is not listed is not there under a mount namespace (`ENOENT`) and is refused under Landlock (`EACCES`). Until then the lockdown held a descriptor of `/` in the child, the filter let an `openat` in it through, and the handler of `SIGSYS` opened the listed files for the child. **No descriptor of a directory is in the child now.**

**What the child says, and what it does not.** An open to read that fails leaves no line: nothing in the child sees it. The mode of [2.8](#28-logging-what-an-allow-list-would-refuse) does: in each of its settings the first process writes the path of an open whose file is not on the list, and the setting `files` writes only that, with the list enforced. `preck-headless smoke --sandbox` runs with it and fails on such a line. So a file that is refused is seen by a developer's build only, and `PRECK_LOCKDOWN_STACKS` no longer gives the code that asked for a file to read.

**The number of threads.** The limit of the control group and the table of mounts are not on the list. The first process counts (`std::thread::available_parallelism`, which reads them) and sends the number with the options of a content process (`Opts::parallelism`). Servo's thread pool is sized from it, so it is the same size as before under a `cpu.max`. `navigator.hardwareConcurrency` reports the same count (`Opts::parallelism()`), with content processes and without. One difference: it came from the crate `num_cpus`, which rounds a limit of a part of a processor up where the standard library rounds down.

### 2.7 What a panic reads, and why a refusal is written once

Added by [#456](https://github.com/Preckster/project-sisu/issues/456), after the web platform tests were run with the lockdown ([the write-up](process-split/wpt-multiprocess/suite-sandbox/README.md), [what was found](process-split/wpt-multiprocess/suite-sandbox/refused-reads.md)): 5,691 refusals in one run of the suite, every one an open of `/proc/self/maps`, of the servoshell file or of `libc.so.6`, up to 282 for one test.

**Who asks.** A content or worker process that panics. servoshell's panic hook (`ports/servoshell/panic_hook.rs`) prints a backtrace when `RUST_BACKTRACE` is set, which the test runner sets, and its last line, `error!`, makes the constellation's logger take a second one (`Backtrace::new()` in `components/constellation/logging.rs`). To name a frame, the `backtrace` crate reads the list of the process's libraries once (`/proc/self/maps`) and maps the file that the frame's code came from, the program itself or a library. When the file cannot be opened it keeps nothing, and tries again for the next frame: one refusal for each frame, twice for each panic. The stacks of 479 refusals in five tests (`PRECK_LOCKDOWN_STACKS=1`, named with `llvm-addr2line`) are those two callers and nothing else: 257 under `servoshell::panic_hook::panic_hook` alone and 221 under it and `servo_constellation::logging::log_entry`; one stack was too short to name.

**They stay refused.** The files that the lockdown opens for a child ([2.6](#26-the-files-that-describe-the-machine)) are read by code that Servo does not own, which has no other source for them. That does not hold here: the caller is servoshell's own panic hook, the panic is reported with or without the names (the message, the thread, the file and the line are written before the backtrace and need no file), and the reads are not of files that describe the machine: they are the process's own map of memory and the whole program file, which the sandbox of the roadmap (an allow list) would have to grant on purpose. Opening them here would settle that in a test tool, and hide the question until then. What is lost is the names of the frames: a locked-down process prints its backtrace as `<unknown>` lines, as it did before this change. A panic that also happens without `--sandbox` is named there; one that happens only with it has its message and its place, and no more (the stack that `PRECK_LOCKDOWN_STACKS=1` writes at the refusal is 40 frames, which the backtrace's own code nearly fills). A backtrace that is named without a file (by the first process, which has the same program, from the offsets) is work for the process split, not for the lockdown.

**Since [#2005](https://github.com/preck-dev/project-sisu/issues/2005)** a frame of servoshell's trace that has no name says where it is instead, as `servoshell+0x1a2b3c`: the file that holds it, without its directory, and the distance from where that was loaded. It comes from the loader's tables in memory, so nothing is opened. `etc/crash_names.py LOG target/debug/servoshell` names the frames afterwards, with the same build. This covers the crash handler and the panic hook, and on Windows too, where the crash handler now also writes a trace for an exception that nothing handles. Frames of compiled script belong to no file and stay `<unknown>`.

**A crashed process ends** ([#2863](https://github.com/preck-dev/project-sisu/issues/2863)). Writing the trace allocates, so after a crash inside the allocator, which leaves its lock held, it would wait for ever. The handler of the crash therefore first starts a thread that ends the process with the crash's signal once the crashed thread has used no processor time for two seconds, and after 60 seconds in any case. A thread that waits for a lock uses none; one that looks up names in a large debug build may well take more than two seconds, and is left to it. The other thread reads that time with `clock_gettime`, on the clock of the crashed thread. It starts it with `clone`, which the allow list permits for a thread (`alarm` is not on it), on a stack that `install` mapped, and not in `install`, because a process enters the lockdown with one thread. Where no thread may be made, as in the compiler process, the trace has the place of each frame and no names, which takes no memory.

**Since [#938](https://github.com/preck-dev/project-sisu/issues/938)** a panic's reads leave no line from the child: an open to read is answered by the rule over paths, and the handler never sees it. The first process writes such a file only in the mode of [2.8](#28-logging-what-an-allow-list-would-refuse), once for each process. What follows about the handler's lines holds for the calls that it still refuses.

**Once for each process.** The handler keeps a number (FNV-1a, 64 bits) of each line that it has written, the kind and number of the process and the call with what it asked for, in 256 places that are taken with a compare-and-swap (no lock and no allocation, as in the rest of the handler). A call whose number is there is refused as before and not written. So a panic leaves two or three lines, one each for `/proc/self/maps`, the program and (when the backtrace reaches it) `libc.so.6`, where it left up to 282. What this costs:

- The log no longer says how often a thing was asked for, only that it was. The stacks (`PRECK_LOCKDOWN_STACKS=1`) switch it off, because two places in the code may ask for one file and the stack is what tells them apart.
- Two different lines with the same number count as one, and the second is not written. A process that wants a refusal kept out of the log can look for such a pair; the first of the two is then in the log. The log is a tool for finding what the engine asks for, as the whole lockdown is, and not a record for an audit.
- When the 256 places are taken, a call that has none is written each time, up to the 5,000 lines.
- A child made with `fork` starts with a copy of the places; its lines have its own process number, so its first refusal of each thing is written.

### 2.8 Logging what an allow list would refuse

Issue [#935](https://github.com/preck-dev/project-sisu/issues/935). The list of system calls that a content process needs is measured, not guessed. A developer's build has a mode for it, switched on by a variable in the environment of the first process, with `--sandbox`:

| `PRECK_LOCKDOWN_LOG` | What is written |
| --- | --- |
| `files` | nothing about calls, only the files of the next paragraph; the list is **enforced** |
| `unlisted` | each call that is **not** on the list; the call then goes on |
| `all` | every call, listed or not, to find entries of the list that nothing uses |
| not set | nothing; the lockdown is as before |

Any other value starts no child. A line names the kind of the process, its number, the call and the arguments that matter (flags, commands, families; no address, and no path but that of the files below; for `prlimit64` also `new=none` or `new=set`, whether a limit is read or set), and goes to the standard error of the first process:

```
preck-lockdown-log: content process 4242: prctl(option=0x3) is not on the list
```

Each call is written **once for each process and each set of those arguments**, not each time it is made, and at most 10,000 lines for a process: a log of every single call would fill a disk within one page load, and which calls are made is what the list needs. `preck-headless smoke --sandbox` shows the lines with the other lines of the lockdown, and runs with `files` where the variable is not set.

**Files** ([#938](https://github.com/preck-dev/project-sisu/issues/938)). Every `open` to read is on the list, and the rule over paths answers it. So that a refused file is still seen, in each setting the first process reads the path of an `open` or `openat` from the thread's memory while the call waits, and writes it if the file is not on the list of [2.6](#26-the-files-that-describe-the-machine), once for each process, with every byte that is not printable escaped:

```
preck-lockdown-log: content process 4242: opened a file that is not listed: "/proc/self/maps"
```

The path is the child's to choose, and it is read for a log and for nothing else.

**The list** that calls are measured against is that of [2.9](#29-the-allow-list). With `unlisted` and `all` the list is **not enforced**: a call that is not on it is written and goes on, and only the calls of the table above that name sockets and programs, and the opens that write, are refused. So these two are for a developer and for measuring, and never for a run that is to hold anything.

`etc/ci/lockdown_calls.sh` measures with this mode. With `LOCKDOWN_CALLS_ENFORCED=1` it runs the same pages and directories with the list **enforced**, and `refused.tsv` names what was refused.

**What the log cannot see.**

- A call that the lockdown's own filters answer first with an error code is never written, not even with `all`: `clone3` (`ENOSYS`, after which the C library calls `clone`) and `rt_sigaction` that sets the action for `SIGSYS`. So an entry of the list that `all` never shows is not necessarily unused. `clone3` in particular stays on the list of [#937](https://github.com/preck-dev/project-sisu/issues/937): a trap goes before an error code, so a list without it would trap the call, and no thread could be made.
- Calls made before the mode's filter is installed, among them the lockdown's own steps.
- A process made with `fork` has no lines of its own: its calls are written under the number of the first process, each once for the whole tree, and `pid=own` means that first process.

**One thread.** The mode's filter is put on one thread, the only one: a process that has a second thread does not start, because the lockdown counts the threads before any filter (`media_lockdown::hold_paths`).

**How it works.** After the filters of the lockdown the child installs one more, which answers a call that is to be written with `SECCOMP_RET_USER_NOTIF`, and sends the filter's listener to the process that started it over a socket pair that the launcher made. A thread of the first process, one for each child, reads each notification, writes the line and answers "continue". The kernel takes the strictest answer of all filters, so **what the lockdown refuses stays refused** (and is logged by the handler of 2.2 as before); such a call is not in this log.

**The probe.** `SECCOMP_RET_USER_NOTIF` with "continue" does what is needed: it needs no rights beyond `no_new_privs`, which the child has; the process that started the child can read it; and it sees calls that are made while signals are blocked, where a `SECCOMP_RET_TRAP` would end the process. The tests of `preck/process/tests/lockdown_log.rs` hold these on Linux 7.0 and on the runner of the checks. No other way was needed.

**What it needs and what it does not do.**

- Linux 5.5 for "continue". From 5.19 a signal does not interrupt a call that waits for its answer (`SECCOMP_FILTER_FLAG_WAIT_KILLABLE_RECV`); on an older kernel a call can be started again or end with `EINTR` because of it.
- The first process's thread for a child ends with that child only from Linux 5.8. On 5.5 to 5.7 one thread and one listener stay behind for every child.
- A process can have one listener. Where something around the browser already has one, the child does not start and says why.
- It is slow with `all`: each system call waits for the first process. Time limits of a test run may need to be longer.
- It is no boundary. "Continue" must not be used to decide whether a call is allowed: a second thread can change what an argument points to.
- **A release build does not contain it:** the code is compiled only with debug assertions. `cargo test -p preck-process --release --test lockdown_log`, a check, looks for it in a program that has the whole lockdown. To measure with optimised code, use the profile `checked-release`, which has debug assertions.
- Only with glibc. Not the media process, which has its allow list and logs its refusals.

### 2.9 The allow list

Issue [#937](https://github.com/preck-dev/project-sisu/issues/937). `preck/process/src/allow_list.rs` holds one common base, which the media process's list ([454-media-process.md, section 8.3](process-broker/454-media-process.md#83-what-the-media-process-may-open-and-call)) has too, and a short list for each kind. Each entry says there who needs it. Content processes and worker processes have the same list. Where the kernel does not know `MFD_NOEXEC_SEAL` (before Linux 6.3), the common base also lets `memfd_create` through without it, for `ipc-channel`'s shared memory.

| Beyond the common base | Who needs it |
| --- | --- |
| `open` and `openat`, to read, of what the rule over paths leaves (the media process too) | The files of 2.6 |
| `mmap` of no file, executable and not writable (only where the engine makes machine code). `mmap` maps no file as code; a file that is mapped to read and then made executable with `mprotect` is stopped by the ban of 2.4 only, which such an engine runs without | SpiderMonkey's JIT |
| `prlimit64` that sets the process's own limit on descriptors | `raise_file_handle_limit` in `components/script/engine/init.rs` |
| `sched_setaffinity` of the calling thread | Servo's thread booster, on machines with small and large cores |

- **Sockets that there are** (in the common base, so the media process too): the six calls that send and receive are refused with `MSG_OOB` (out-of-band data, which nothing here uses). `getsockopt` reads only `SO_SNDBUF` of `SOL_SOCKET`, which `ipc-channel` asks for. `setsockopt` is not listed: `ipc-channel` sets `SO_LINGER` only after `accept`, which is not listed either.
- **`arch_prctl`** (x86-64) is not listed: the C library uses it while a program starts, before the lockdown, and none was seen afterwards.
- **A call that is not listed** is answered with a trap, so it gets `EPERM` and a line in the log, and nothing is killed. **One exception:** a trapped call that a thread makes while it blocks `SIGSYS` ends the process.
- **A call with a number above 469** (`file_setattr`, Linux 6.17) gets `ENOSYS`, so that a newer C library falls back. The number is raised when the list is read against a newer table of the kernel.
- **No new process.** `clone` is for a thread of the same process, with no new namespace; any other gets `EPERM` and no line, because the C library blocks every signal while it starts a program. So an attempt to start a program that begins with a new process is refused without a line; `execve` itself is still trapped and named.
- **Limits:** 1 TiB of addresses (`RLIMIT_AS`), and 512 threads (`RLIMIT_NPROC`, which the kernel does not apply to `root`) where the process has a user namespace of its own, from Linux 5.14. The most that a content process held in the measurements below (debug builds) was 136 threads and 72 GiB of addresses with SpiderMonkey, and 52 threads and 29 GiB with Boa.

- **The first process counts the threads** (issue #1236). Where the kernel sets no limit, and for `root`, this is what holds a process to the number: each 5 seconds (the tick of the lifeline's watch, and for a media process the same) the first process reads `Threads:` in `/proc/<pid>/status` and ends a locked-down process that has more than the limit of its kind. It is not exact: between two looks a process can start more. The process's own threads count too: a page with more than about 460 workers ends its process, as it cannot have them under the kernel's limit either.

**What the list does not hold.** An `open` to read is not held by the list but by the rule over paths (2.6). **Under Landlock, and before Linux 5.14, there is no limit on threads:** the kernel would count all of the user's, so that other tabs and programs could keep a content process from starting one. (A control group for each content process could hold one there; it would need the first process to ask the service manager for it, and is not done.) The media process has the same rule, in the same code (issue #1154); what is left to hold it there is in [the media process's page, section 8.3](process-broker/454-media-process.md#83-what-the-media-process-may-open-and-call). A file in memory that is mapped to read can be made executable with `mprotect` where there is no ban on new machine code.

**What was run with the list** (December 2026, debug builds):

| Run | SpiderMonkey | Boa |
| --- | --- | --- |
| x86-64, list enforced: smoke test and directories of web platform tests | No call that is not listed was refused. Every directory in the script's list has run to its end, in several runs ([#937](https://github.com/preck-dev/project-sisu/issues/937), [#1562](https://github.com/preck-dev/project-sisu/issues/1562)) | No call that is not listed was refused; its smoke test ran into its time limit with and without `--sandbox`. Every directory in the script's list has run to its end, in several runs |
| x86-64, list enforced: the recorded scripts of the target sites, 190 local pages (no markup, style sheets or images of the sites) | No refusal | Only `openat`, on 12 pages, each after a panic of a kind that also happens without `--sandbox`. 19 pages ran into the time limit in both modes; two more did only once with `--sandbox`, and not in 5 runs alone |
| aarch64, logging mode | No call that is not listed. `encoding` and `cookies` were cut off and three directories did not run | No call that is not listed, but no smoke page loads, with or without `--sandbox`, so this says little about the list |

- **`openat` in these runs** is the rule over files, not the list, as it was before #938. Where its caller was looked at, a panic was reading its backtrace (2.7); in the directories of #1562 the recorded paths were `/proc/self/maps`, `libc.so.6` and the program's own file, which go with that. The last is `target/debug/servoshell` under Landlock, and an empty path in a mount namespace. For Boa's `encoding`, and the last quarter of `css/css-grid`, only the name `openat` was recorded, not the paths. One other: in one Boa run, in `svg`, one content process was refused `DejaVuSansMono.ttf`. A content process opens a font file by its path only where the system font service gave it no bytes ([process-fonts.md](process-fonts.md)): `new_from_template` then opens the file itself, and, refused, the font is passed over. The same browser started its next content process 166 ms later, with no panic, so most likely no answer came from the service because the page was being left. That last part is inferred from the times.
- **Tests that ended with CRASH** with the list enforced: those run again without `--sandbox` crashed there too, or did not come back when run alone. The exception is one Boa `idlharness` test, which ran out of time once without `--sandbox` and crashed in both modes when run again. In the directories of #1562, four did not come back. Three crashed in one run of their directory and passed 10 times of 10 in each mode when run alone: `2d.path.arc.shape.1` (SpiderMonkey), `Range-surroundContents` and `many-empty-chunks-crash` (Boa). The fourth, Boa's `/svg/idlharness.window.html`, crashed with `--sandbox` and ran out of time without it; run again with four times the time limit, it passed 5 times of 5 in each mode.
- **Around the Servo merge of 24 December 2026** (logging mode, x86-64, before and after): the same calls in the smoke test with both engines, no call that is not listed, and only `openat` refused. Boa's smoke test ran into its time limit both times, so this holds for the pages it reached. Cut off: `encoding` with SpiderMonkey before the merge and with Boa both times, and `css/css-grid` with Boa after it. Boa did not reach `svg` before or after, nor `css/css-flexbox` after. Some tests ended with CRASH on one side only; the logging mode does not enforce the list.

## 3. The crate

**`seccompiler` 0.5.0** (`rust-vmm/seccompiler`, Apache-2.0 OR BSD-3-Clause), at the workspace's `Cargo.toml` with `default-features = false`.

- **Why this one.** It is written in Rust and compiles the filter itself, so it needs no C library. The other widely used crate, `libseccomp`, binds the system's `libseccomp`, which is one more package to install and keep in step on every build machine and in every CI image. `seccompiler` comes from the rust-vmm project, where it is the filter of Firecracker's virtual machine monitor, and it has 37 million downloads. Its one dependency is `libc`, which the crate has already. It has the actions that this needs (`Trap`, `Errno`, `Allow`), supports x86-64, aarch64 and riscv64, and applies a filter to all threads of a process.
- **What to know about it.** Its last release is 0.5.0 of 7 March 2025, nine months before this note: the project is active, and a release is rare because the crate is small, but it is not frequently released, and a newer kernel feature may need a newer release. `SECCOMP_RET_USER_NOTIF`, which this lockdown does not use, is not in it.
- **Checks.** `cargo deny check` passes: the licence is on the allow list, and `libc` is the only crate that is added to `Cargo.lock` besides it.
- **Other ways, and why not.** `libseccomp` (a C library, see above); a filter written by hand in BPF (the code that `gaol` had, which was wrong once already: [process-split.md, 2.3](process-split.md#servos-own-sandbox-does-not-start)); `landlock` (it limits what a process may reach by path and needs Linux 5.13 or later, but it does not cover every kind of socket, and it keeps no record of what was asked for, which is the other half of what #92 wants).

## 4. How it is tested

`preck/process/tests/linux_lockdown.rs`, run by `cargo test -p preck-process` (one row of `docs/checks.md`, Linux only). A real child, `preck-process-lockdown-child`, is started by the launcher with `Confinement::LockedDown`. It enters `LinuxLockdown`, and then tries each thing and reports what came back on one of the channels it was sent: so a child that was killed would report nothing, and the test would fail.

| Test | What it requires |
| --- | --- |
| `opening_a_file_is_an_error_the_log_names_the_path_and_nothing_is_killed` | A file that opens in the test's own process: to read, the child is told it is not there (a namespace) or `EACCES` (Landlock); to write, `PermissionDenied` (`EPERM`) in the main thread and in another, and the child's standard error holds `openat("/etc/passwd") was refused (EPERM)`; no descriptor of a directory is in the child; it ends with exit code 0. **This is the acceptance criterion of #92.** |
| `making_sockets_and_starting_programs_are_errors_and_the_log_names_them` | `socket(AF_INET)` and `socket(AF_UNIX)` fail with `PermissionDenied`, and the log names `family AF_INET` and `family AF_UNIX`. Starting `/bin/true` fails with `PermissionDenied` in each of three ways (Rust's `Command`, `fork` and `exec`, `posix_spawn`), the log names `execve("/bin/true")` three times, and no program was ended by a signal. A call that sets the action for `SIGSYS` succeeds, and the next refusal is still an error. `socketpair(AF_UNIX)` works. |
| `a_call_that_is_refused_again_is_in_the_log_once_for_the_process` | The child opens one path four times, once in another thread: each is `PermissionDenied`, and the log has one line for it. With `PRECK_LOCKDOWN_STACKS` it has four ([2.7](#27-what-a-panic-reads-and-why-a-refusal-is-written-once)). Unit tests of the list of written calls: a line is new once; another path, call or process is new; with every place taken a new line is written each time; of eight threads that ask at once, one is told that it is new. |
| `a_path_with_a_line_break_in_it_stays_on_one_line_of_the_log` | A path with a line break, quotes and an escape character is written escaped, on one line. |
| `the_child_says_that_it_is_locked_down` | The line that says which calls are refused. |
| `with_stacks_asked_for_each_refusal_is_followed_by_the_calling_code` | With `PRECK_LOCKDOWN_STACKS` the log has the frames of the child after a refusal; without it, none. |
| `a_content_process_cannot_read_the_first_process_through_proc` | Issue #621. A copy of the test program, with a made-up secret in its environment, command line, working directory, an open file and a mapping, starts the children. With no lockdown a child finds the secret in its `environ`, `maps`, `cmdline`, `fd` and `cwd`; with the lockdown it holds no descriptor of a directory and finds it in none, under a mount namespace and under Landlock. `cgroup.procs`, `cpuidle` and `vulnerabilities` cannot be opened either, and each call that changes a file fails with `EPERM`, is named in the log and leaves the file's mode, size, times and attribute as they were. |
| `without_the_filter_landlock_holds_signals_and_abstract_sockets` | Issue #939. A child enters the kernel rules without the system call filter. With Landlock version 6 or later, `kill` and `tgkill` of the first process fail with `EPERM` under either rule over paths, a signal to itself arrives, and a connection to an abstract socket of the first process fails. With no lockdown all of it works. |
| `the_start_line_of_a_content_process_says_whether_signals_are_held` | Issue #939. The start line says whether Landlock holds signals and abstract sockets, also for a child that is refused Landlock. |
| `the_pipe_of_its_sound_stays_with_a_locked_down_content_process` | Issue #2697. Standard input is replaced like any other descriptor, but for the pipe that the child's sound is written into ([media-rust.md](media-rust.md#where-each-part-runs)); a pipe that is read is replaced. |
| `new_machine_code_is_banned_when_the_build_asks_for_it` | Memory that is writable and executable at once, and writable memory made executable, fail with `EPERM`. Skipped, with a message, on a kernel older than 6.3. |
| `new_machine_code_is_not_banned_when_the_engine_makes_it` | With the ban off, both work, and the log says why the ban is off. |

`a_lockdown_that_is_asked_for_and_not_there_is_an_error_and_starts_nothing` (from #90) now takes the lockdown away explicitly, because Linux has one.

## 5. The work list for #93 and #94

**How it was made.** A debug build of this pull request's branch, in the team's build container (Debian 13, glibc 2.41, GStreamer 1.26 from the system, kernel 7.0). Four runs:

1. `target/debug/servoshell --headless --multiprocess --sandbox --exit about:blank`: exit code 0 after 0.3 s, one content process, 16 refusals, no panic.
2. `target/debug/preck-headless smoke --sandbox --timeout 30`, three times, with the same result each time: **6 checks pass and 2 fail** (below); 18 content processes, 379 lines of log from them (361 refusals and the 18 lines that say that a content process is locked down); **no process was killed**, no content process ended early, no panic is in any log.
3. The same with `PRECK_LOCKDOWN_STACKS=1`, which makes the child write the stack of each refusal. The stacks were turned into source lines with `addr2line` on the debug build. They are what the "Where" column says; a refusal is given the first frame in `components/`, `ports/` or `preck/`, or the first C frame if there is none.
4. Without `--sandbox` the same smoke test passes 8 of 8, so the failures are the lockdown's.

**What fails in the smoke test.** `fetch.html` and `text.html`: "the screenshot has one colour only: the page did not render". Both are pages of text and nothing else, and the content process could not open a font file, so it drew no glyph. `hello.html` and `layout.html` pass, because their checks are coloured boxes, and so do the three checks of content processes and the isolation check. The text of every page was still read correctly, through the DOM. So **the whole of the smoke test's failure is one cause, fonts (#93).**

Every refusal, once, with the number of content processes (of 18) that asked for it, grouped by the issue that fixes it:

### #93: fonts through the broker (G4)

**Done in #93 ([process-fonts.md](process-fonts.md)): none of the lines below is refused any more, and the smoke test with `--sandbox` passes 8 of 8. What follows is the list as it was, before.**

| Refused | Where | Of 18 | What it did |
| --- | --- | --- | --- |
| `/usr/share/fonts/truetype/dejavu/`: `DejaVuSans.ttf`, `DejaVuSans-Bold.ttf`, `DejaVuSans-Oblique.ttf`, `DejaVuSansMono.ttf`, `DejaVuSansMono-Bold.ttf`, `DejaVuSansMono-Oblique.ttf`, `DejaVuSerif.ttf`, `DejaVuSerif-Bold.ttf`, `DejaVuSerif-Italic.ttf` | `components/fonts/platform/freetype/font.rs:99`: `PlatformFont::new_from_local_font_identifier` opens the file that the font's identifier names. Called from `FontContext::create_font` (`components/fonts/font_context.rs:471`), through `find_fallback_using_system_font_list` (`components/fonts/font.rs`) | 6 for each of the six regular and bold files, 1 for each of the three italic and oblique ones | No glyphs. The two failures above |
| `/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf` | the same place | 13 | The fallback for the Japanese line of `text.html` |
| `/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc` | the same place | 3 | The same |

What #93 must do is what [process-split.md, G4](process-split.md#4-what-the-sandbox-design-needs-that-is-missing) says: the broker's font service lists the fonts and hands over their data, so that this `File::open` is not made in a content process. The test of #93 is already there: these 11 lines are the whole list for fonts, and the smoke test passes when they are gone.

### #94: no media library, and no other files or programs in a content process (G5, G6, G13)

**Done in #94 ([process-other-files.md](process-other-files.md)): the smoke test with `--sandbox` has no refusal left. The media library is not started in a locked-down content process (the dummy backend), the files that libraries read to describe the machine are opened by the lockdown itself ([section 2.6](#26-the-files-that-describe-the-machine)), and the other items of G5 and G13 are done there. What follows is the list as it was, before.**

**The media library (G6).** `ServoMedia::init` (`components/media/servo-media/lib.rs:100`) calls `GStreamerBackend::init_with_plugins` (`components/media/backends/gstreamer/lib.rs`), which calls `gstreamer::init` (the `gstreamer` crate 0.25.4), and that is where every line of the next table comes from. It runs in every content process, on a thread of its own, whether or not the page has any media.

| Refused | Where it comes from | Of 18 |
| --- | --- | --- |
| `/usr/lib/x86_64-linux-gnu/gstreamer-1.0` (the plugin directory) | `gst_init_check`, the plugin scan | 18 |
| `<profile>/data/gstreamer-1.0/plugins` (the user's plugin directory) | the same | 18 |
| `<profile>/cache/gstreamer-1.0/registry.x86_64.bin` (the plugin registry), twice in each | the same | 18 |
| `/usr/lib/x86_64-linux-gnu/charset.alias`, `gconv/gconv-modules`, `gconv/gconv-modules.cache`, `gconv/gconv-modules.d` | glib's character set set-up, started by `gst_init_check` | 18 each |
| `/proc/self/cmdline` | `g_option_context_parse`, in `gst_init_check` | 18 |
| `/proc/self/cgroup` | Rust's `available_parallelism`, from the media thread in 4 content processes and from the thread pool (below) in 14: whichever came first | 4 |

No `execve` was refused in any run. That is **not** a sign that the media library starts no program: with the plugin directory refused, the scan found nothing to scan, so `gst-plugin-scanner` ([process-split.md, 3.1](process-split.md#31-the-processes)) was never started. It will be, once the directories open, and then the lockdown will refuse and name it. #94's test (no child of a content process) has to be run with plugins in place for the same reason.

**Files that Servo's own code reads to find out about the machine.** Not in the list of gaps, and not caught by the acceptance criteria of #94 as they are written; the lockdown found them. Each is one read per content process, and none has stopped anything, but one is logged as an error.

| Refused | Where | What happened |
| --- | --- | --- |
| `/sys/devices/system/cpu/possible` | `components/shared/base/threadboost.rs:43`: the list of cores that are not little cores, for the thread booster | An `ERROR servo_base::threadboost::linux_sysfs: Failed to determine non-little cpu cores` line in the log, and no thread boost |
| `/proc/self/cgroup` | `components/shared/base/threadpool.rs:67`, `ThreadPool::global`, called by `ImageCacheFactoryImpl::new` (`components/net/image_cache.rs:823`) from `run_content_process` (`components/servo/servo.rs:1477`): Rust's `available_parallelism` | The pool is sized from the cores that `sched_getaffinity` gives. Nothing visible |

**Files that a library reads, in code that Servo does not own.** These cannot be removed by changing Servo's code; each is either allowed in the end (a short, read-only list of paths, when the lockdown becomes an allow list) or avoided by giving the library the answer.

| Refused | Where | Of 18 |
| --- | --- | --- |
| `/sys/devices/system/cpu/possible`, `/proc/stat` | SpiderMonkey's `js::GetCPUCount` (`sysconf` in glibc), from `JS_Init`, from `script::engine::init::init` (`components/script/engine/init.rs:185`, called at `components/servo/servo.rs:1445`) | 18 each |
| `/proc/self/stat`, `/proc/self/task/<id>/stat` | mozglue's `mozilla::ComputeProcessUptimeThread` (`JiffiesSinceBoot`): the process's start time. The thread's file is refused since #938 ([2.6](#26-the-files-that-describe-the-machine)) | 18 each |
| `/proc/stat`, `/sys/devices/system/cpu/online` | glibc's `malloc` setting up an arena for a new thread (`get_nprocs`), reached from Rust's thread start (`stack_overflow::current_guard`, `pthread_getattr_np`) | 18 each |

**What the smoke test does not reach.** Gap G5's other items did not happen in these runs, because no page in the smoke test and no option of the run does them, so the lockdown has nothing to say about them yet, and it does not show that they are fixed:

- uploaded forms, which write and read temporary files (`components/script/fetch/mime_multipart.rs:355`, `components/script/fetch/body.rs:979`);
- the debugging aids that read a script from disk and start `js-beautify` (`components/script/dom/html/scripting/htmlscriptelement.rs:1471`, `components/script/unminify.rs:45`);
- the profilers, which write files (`components/profile/mem.rs:121`, `components/profile/time.rs:228`, `components/profile/trace_dump.rs:39`);
- G13, the options and preferences with paths in them (`components/constellation/event_loop.rs:169-170`): a read of such a path needs a content process that uses it.

#94's own tests have to show them: a page with a form upload, and a run with the profilers and the unminify option switched on, under `--sandbox`.

### What does not need an issue

Nothing was refused that is not on one of the three lists above. In particular **no socket was refused in any run**: a content process makes no connection of its own after it has started, which agrees with [process-split.md, 3.1](process-split.md#31-the-processes) ("a content process asks the first process for network, storage and painting, and holds no TCP socket"). It is a result worth keeping: the lockdown makes it a test that fails if a content process ever does.

## 6. What this does not do

| Not done | Why |
| --- | --- |
| The launcher's side (namespaces, a control group, no new privileges for the launcher) | The hook has `prepare` and `adopt` for it, and `LinuxLockdown` leaves them as they are. |
| Windows | #96. |
| macOS and other Unix systems | The crate has no lockdown there, and `--sandbox` is refused with a message ([process-launch.md, 5](process-launch.md#5-what---sandbox-does)). |
| A check in the automated checks that runs the smoke test with `--sandbox` | Done: #93 added it to the Linux job, and #94 made it end with a check that fails on any refusal. |
| The ban on machine code in a servoshell that has the JIT | It cannot run under it. [Section 2.4](#24-the-ban-on-new-machine-code). |
| Names for the frames of a panic's backtrace in a locked-down process | The files that name them are refused, and stay so. [Section 2.7](#27-what-a-panic-reads-and-why-a-refusal-is-written-once). |
| `clone3` and a new action for `SIGSYS` | Both are unavailable in a locked-down process. [Section 2.3](#23-starting-programs-and-the-library-that-does-it). A program that needs `clone3` (a newer glibc than 2.41 that does not fall back, a runtime that makes its own threads) fails to start a thread or a program there, with `ENOSYS`; none of the runs of section 5 did. |

## 7. Risks

1. **A refusal that a library handles badly.** The handler returns `EPERM` to code that may expect the call to work. None of the runs showed a crash, but a page that uses what is refused can. That is the use of the tool, and the smoke test is where it shows.
2. **The handler is not a safe place for much.** It uses `write`, `getpid` and `process_vm_readv` only, and no lock; but `PRECK_LOCKDOWN_STACKS` calls `backtrace`, which is not async-signal-safe. It is for a developer who is looking for a refusal, not for a run that must not hang.
3. **The filter is for the architecture it was built for.** A call made through the 32-bit interface of an x86-64 kernel ends the process; nothing in the engine makes one.
4. **A kernel older than 6.3** has no ban on new machine code. The child says so, and goes on. Its shared memory is made without `MFD_NOEXEC_SEAL`, which the list lets through there only.
5. **`clone3` is not available** in a locked-down process, and a runtime that does not fall back to `clone` would fail to make a thread. glibc, which Rust uses, does fall back.
6. **`Cargo.lock` gets one new crate**, `seccompiler`, and no other: `libc` was there already. `cargo deny check` passes.

## 8. Servo files that change

| File | Why |
| --- | --- |
| `Cargo.toml` | The workspace dependency `seccompiler` |
| `Cargo.lock` | `seccompiler` in, and in `preck-process`'s list, by Cargo |
| `components/servo/Cargo.toml` | One line: `js_jit` also turns on `preck-process`'s feature `engine-makes-machine-code`, so that a build with SpiderMonkey's JIT does not ban new machine code |
| `components/config/opts.rs` | The doc comment of `Opts::sandbox` |
| `ports/servoshell/prefs.rs` | The help text of `--sandbox` (its doc comment) |

Nothing in `components/constellation/`, where #88 works (`constellation.rs`, `event_loop.rs`, `process_manager.rs`), and nothing in `components/servo/servo.rs`. The rest is ours: `preck/process/` (the lockdown, its tests and test programs), `preck/headless/` (`--sandbox`, and the printing of the refusals), `docs/`.
