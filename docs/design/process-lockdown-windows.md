<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The Windows lockdown of content processes

- **Status:** proposed; it becomes the design when its pull request is merged
- **Date:** 11 December 2026
- **Issue:** [#96](https://github.com/Preckster/project-sisu/issues/96)
- **Builds on:** [starting processes behind one crate](process-launch.md) (#90); [the transport on Windows](../decisions/0004-windows-transport.md) (#91, #243); [the process split](process-split.md) (#54), sections 4 and 6 (step 12); [the test lockdown on Linux](process-lockdown-linux.md) (#92); [the plan for the Boa swap](boa-swap.md), section 4.8, for the ban on new machine code
- **Feeds:** the work list of [section 7](#7-the-work-list) and the audit of [section 8](#8-the-audit)

**Nothing here has been audited.** This note says with which pieces of Windows a content process is to be confined, shows what each piece did to a real child process on a Windows runner, and lists the work to turn them on for the engine. Since issue #945 `servoshell --sandbox` on Windows is the shape that this note proposes; [5.15](#515-the-switch-945) says what it holds and what it does not. Until the audit of [section 8](#8-the-audit) has been done and its findings dealt with, nothing in this note, in an option's help, in the README or in the roadmap may call any of this a sandbox, and the browser may not be called security-first.

## In brief

| Question | Answer |
| --- | --- |
| What is proposed? | A content process runs (1) under a restricted token that can open nothing by name, with a second token on its first thread for the time before it locks itself down; (2) at untrusted integrity; (3) in a job of its own, with one process at most and the job's limits on the window system; (4) with mitigation policies that are given when the process is made; (5) with no right to make processes, and with strict handle checks. When the content process holds no SpiderMonkey it also gets (6) the ban on new machine code, no calls into the window system's kernel half, and the system's fonts only. It is the shape of Chromium's renderer [1], which the roadmap names as the reference design. [Section 6](#6-the-design). |
| AppContainer or a restricted token? | A restricted token first. An AppContainer was tried as well. It refused what the proposed token refuses of the user's processes and files, but left the files of Windows and (the plain one) the registry readable, and the plain one could listen on a port ([5.1](#51-the-tokens)); it starts only with a registered profile; and the launcher cannot start a child in one today ([5.5](#55-an-appcontainer)). It is kept as a later layer on top of the token, which is how Chromium uses it. [Section 6.7](#67-an-appcontainer-later-and-on-top). |
| What is in the code after this? | `preck_process::WindowsLockdown`: five tokens and twelve other pieces, each put on through the lockdown hook of #90. What Windows can be asked about a piece it is asked, in the first process before the child runs one instruction and in the child before it is sent anything ([6.8](#68-a-piece-that-is-not-there-stops-the-start)). The hook has a fourth part, `Lockdown::start`, because on Windows most of what confines a process is an argument of the call that makes it. [Section 3](#3-the-pieces-and-how-they-are-put-on). |
| Does `--sandbox` change? | Not with this note. Since issue #270 it does, and since issue #945 it is the shape of [section 6](#6-the-design) ([5.15](#515-the-switch-945)). The environment variable `PRECK_WINDOWS_LOCKDOWN`, which could name other pieces until then, is no longer read by it. |
| Was it run? | Yes, on a `windows-2022` runner: the probe, as the runner's administrator (2,317 answers) and as a user who is no administrator (2,244 answers), and servoshell itself under thirteen shapes. Ten broken versions of the lockdown were run against the probe as well, and it failed on each. [Section 4](#4-the-probe) and [5.7](#57-the-engine-under-the-pieces). |
| What did it find that matters most? | Under every token but the plainest one, **a content process cannot make a channel**: `ipc-channel` makes a pipe with a name and opens it by that name, and Windows refuses one or the other. The engine makes channels in a content process from its first moments, so under the proposed token servoshell's content process starts, locks itself down, and fails at the first channel it makes. [5.4](#54-the-transport-under-each-token) and [5.7](#57-the-engine-under-the-pieces). (Since issues #271 and #272 a content process makes no pipe by name: the launcher makes the channels of the start, and the first process makes every later one and puts both ends into the child. Under the proposed token an empty page then opens, and a page with content does not load yet: [5.12](#512-a-childs-channels-since-272). Since issue #943 pages of text are drawn under it: [5.14](#514-text-and-fonts-since-943).) |
| What can today's engine run under? | The shape of [section 6](#6-the-design), since issue #945: the headless smoke test and the page tests of `preck-shell` run under it in the Windows check ([5.15](#515-the-switch-945)). When this note was written it was much less: the token at low integrity, and not the restricted token, untrusted integrity, the ban on new machine code or the policy against Win32k ([5.7](#57-the-engine-under-the-pieces)). |
| And new machine code? | `ProhibitDynamicCode`, given when the process is made. In the probe both ways of getting new machine code were refused with error 1655, and Windows reported the policy as on. A servoshell with SpiderMonkey's JIT ended under it before it had started, as expected. It goes on when the content process holds no SpiderMonkey, decided by the feature that decides it on Linux. [6.6](#66-the-ban-on-new-machine-code). |
| What was in the way? | The transport first; then what a content process still loads, opens and links. [Section 7](#7-the-work-list) is the list, in order, each item with the line of the probe or of the engine's run that shows it done. |
| And the audit? | Planned in [section 8](#8-the-audit): who counts as independent, what has to be true before it starts, what it is given, the questions it has to answer, and what may be said until then. Choosing and paying the auditor is the owner's decision. |

## 1. What issue #96 asks for, and where it is

| Issue #96 asks for | Where |
| --- | --- |
| A design document | This note |
| A probe like the one of [process-split.md](process-split.md), run on a Windows runner | `preck/process/tests/windows_lockdown.rs` and its child, `preck/process/test-support/windows_lockdown_child.rs`; [section 4](#4-the-probe) and [section 5](#5-what-the-probe-found); the lines of the runs are in [`process-lockdown-windows/results/`](process-lockdown-windows/results/) |
| AppContainer or a restricted token | Both were made and tried ([5.1](#51-the-tokens), [5.5](#55-an-appcontainer)); the decision is [6.1](#61-the-token) and [6.7](#67-an-appcontainer-later-and-on-top) |
| A job object | The pieces `job` and `job-ui`; [5.2](#52-the-other-pieces), [6.4](#64-the-job) |
| The mitigation policies | The pieces `policies`, `no-win32k`, `microsoft-only`, `system-fonts`, `no-child` and `strict-handles`; [5.2](#52-the-other-pieces), [6.5](#65-the-policies) |
| The ban on new machine code once the content process holds no SpiderMonkey | The piece `no-new-code`; [6.6](#66-the-ban-on-new-machine-code) |
| Applied through the lockdown hook of `preck/process` | `impl Lockdown for WindowsLockdown`; [section 3](#3-the-pieces-and-how-they-are-put-on) |
| The independent audit the roadmap asks for is planned before anything is called security-first | [Section 8](#8-the-audit) |

## 2. What Windows has, and what the reference design does with it

The roadmap says of phase 2: "AppContainer, restricted tokens, job objects and mitigation policies", and "Chromium's open-source sandbox is the reference design". Chromium's design document [1] names the mechanisms that it rests on: "At its core, the sandbox relies on the protection provided by four Windows mechanisms": a restricted token, the job object, the desktop object, and integrity levels. The mitigation policies and the AppContainer come on top.

| Piece of Windows | What it does | What Chromium's renderer has [1] |
| --- | --- | --- |
| A restricted token | A token made of another with identifiers turned to "deny only", privileges removed, and a second list of identifiers. "The system performs two access checks: one using the token's enabled SIDs, and another using the list of restricting SIDs. Access is granted only if both access checks allow the requested access rights." [4] | "The most restrictive token": the logon identifier kept, "All other SIDs : deny only", the second list holding only the null identifier `S-1-0-0`, no privileges. "The Chromium renderer runs with this token, which means that almost all resources that the renderer process uses have been acquired by the Browser and their handles duplicated into the renderer process." |
| An integrity level | A level in the token that is checked before the access lists: "a principal with a low integrity level cannot write to an object with a medium integrity level, even if that object's DACL allows write access to the principal." [6] | "our renderer processes run at the lowest Untrusted integrity level" |
| A job object | Limits on the processes in it, among them a number of processes and limits on the window system [7] | Its own job for each renderer: no change of system settings, no desktops, no clipboard, no handles of the window system from outside the job, and "One active process limit (disallows creating child processes)" |
| A desktop | Windows on one desktop can send each other messages, unchecked | "The sandbox creates a third desktop that is associated to all target processes." |
| Mitigation policies | Switches on a process, given when it is made or set by itself, that it cannot take off again [8] | Among others: images always moved, randomisation, strict handle checks, no Win32k calls, no extension points, no fonts but the system's, no child processes; and the ban on new machine code "for sandboxed renderer processes that perform no JIT" |
| An AppContainer | A token of another kind ("low box"), which is given what it is to reach, and by default reaches little [5] | On top of the token: "The sandbox therefore takes the existing restricted token and adds the Low Box attributes, without granting any Capabilities, so as to gain the additional protection of no network access from the sandboxed process." |
| A second token for the start | | "during the bootstrapping phase the process actually uses two tokens: the lockdown token which is the process token as is and the initial token which is set as the impersonation token of the initial thread." The process gives the second one up itself: "The effects of this call cannot be undone." |

Firefox uses the same pieces for its content processes [3]: a job (`JOB_LOCKDOWN`), a restricted token (`USER_LIMITED` in the release, `USER_RESTRICTED` in Nightly), another desktop, low integrity at first and untrusted integrity after the start.

Chromium's document is also plain about what this cannot do [1][2]: "The sandbox cannot provide any protection against bugs in system components such as the kernel it is running on", and "Under Windows, there is no practical way to prevent code in the sandbox from calling a system service."

## 3. The pieces, and how they are put on

### 3.1 The lockdown makes the process

On Windows most of what confines a process is an argument of the call that makes it: the token that it runs under, the exact list of handles that it inherits, whether it is an AppContainer, and the policies that it cannot take off. Rust's `Command` passes none of them in a stable release: the functions that would (`CommandExt::spawn_with_attributes`, `ProcThreadAttributeList`) are marked unstable in the library of Rust 1.99.1 (feature `windows_process_extensions_raw_attribute`, issue 114854) [12]. So the hook of #90 has a fourth part:

```rust
pub trait Lockdown: Send + Sync {
    fn prepare(&self, kind: ChildKind, command: &mut Command) -> io::Result<()>;   // launcher, before the start
    fn start(&self, kind: ChildKind, command: &mut Command, inherited: &Inherited)
        -> io::Result<ChildProcess>;                                               // launcher: make the child
    fn adopt(&self, kind: ChildKind, child: &ChildProcess) -> io::Result<()>;      // launcher, child exists
    fn enter(&self, kind: ChildKind) -> io::Result<()>;                            // child, before any data
}
```

The default of `start`, which is also the start of a child with no lockdown, makes the process with the list of `inherited` and nothing else on it (issue #1066; [3.6](#36-what-a-child-inherits-since-1066)). `WindowsLockdown::start` makes the process itself (`preck/process/src/windows_create.rs`), with `CreateProcessAsUserW` or `CreateProcessW` and a list of attributes [11]. `inherited` names the handles that a child needs from the launcher: since #91 its control pipe and its first channel, and since #271 a third, the channel on which it is told things ([5.11](#511-the-start-since-271)). Every process that is made there

- is made **suspended**: not one instruction of it runs until the lockdown has looked at it from outside and resumed its first thread;
- inherits **only the handles that are listed** (`PROC_THREAD_ATTRIBUTE_HANDLE_LIST`), whatever else in the first process happens to be inheritable at that moment;
- has **no console** and no standard input (but the pipe that a content process writes its sound into, [media-rust.md](media-rust.md#where-each-part-runs)). Its standard output and standard error are pipes of its own ([process-launch.md, section 3.1](process-launch.md#31-what-a-child-writes)), never handles of the first process's.

Because the process is no longer made by `Command`, two things that `Command` did are now ours. The command line is one string on Windows, and a program takes it apart by the rules of Microsoft's C runtime; `preck/process/src/command_line.rs` writes it by those rules, refuses what cannot be written (a zero, a quote in a program's name), and has tests that take the line apart again. And `ChildProcess` no longer always holds a `std::process::Child`, which cannot be made from a handle; it holds one or the process that the lockdown made, and the hooks take a `ChildProcess`.

### 3.2 The order

The order of [process-launch.md, section 3](process-launch.md#3-where-the-lockdown-hook-runs) is unchanged: `prepare`, the start, `adopt`, then the child's `enter`, and only then is the child sent anything.

| Hook | Where | What `WindowsLockdown` does there |
| --- | --- | --- |
| `prepare` | The first process | Refuses to go on if the first process itself runs at low integrity or below, because a child cannot be put below it. Labels the first process so that a lower integrity level cannot open it, as the test token of #91 does. Tells the child, through its environment, which pieces it is to find itself under. |
| `start` | The first process | Makes the token (or the AppContainer's identifier, and its profile). Makes the process, suspended, with the token, the list of handles, the policies, and the attribute that forbids child processes. |
| `adopt` | The first process | For the `lockdown` token, gives the first thread its starting token ([3.4](#34-the-starting-token)). Makes the child's job, and puts the child in it. Then **asks Windows** whether each piece is on the child: whether the token is an AppContainer's, whether it is restricted, its integrity level, each policy, and, with the handle of the job that it has just made, whether the child is in that job and what the job's limits are. Only then does the first thread run. A piece that is not there fails the start, and the child is ended without having run. |
| `enter` | The child, on its first thread | Lowers itself to untrusted integrity (`untrusted`). Turns on strict handle checks. Asks Windows the same questions about itself; of the job, which it holds no handle of, it asks for the limits of the innermost job that it is in. Gives up the starting token, and checks that the thread has none left. |

**Asking Windows.** What is put on is read back and not taken on trust, with the three exceptions that [6.8](#68-a-piece-that-is-not-there-stops-the-start) names. The starting token is the case that asks for it most. A token has a level that says whether a thread can act under it or only look at it [10], and our understanding, which no page of Microsoft's that we read says and no run has shown, is that Windows can give a thread a token at the lower level without failing the call. The lockdown does not depend on whether that is so: it reads the token back from the thread, and anything less than the level that was set is an error. In the runs it never was.

**A question can be asked and say nothing, and the job is where that happened.** "Is the child in a job?" is a question that Windows answers, and the answer is yes for every child: the launcher puts each one in the job of #87 before `adopt` runs, and on a runner of the automated checks everything is in a job of the runner's besides. The first version of this lockdown asked that question, the probe required that answer, and a lockdown that never made the child's own job passed both. The review of this pull request found it, by leaving the call out. Now the first process asks with the handle of the job that it made: whether the child is in that job, and whether the job's limits are the ones that were set. The child has no such handle, and asks for the limits of the innermost job that it is in; Microsoft's page of the call says that without a handle "the job associated with the calling process is used", and "If the job is nested, the immediate job of the calling process is used" [7]. The runs show the same: a child of the launcher with the piece `job` reads the limits of its own job, and not those of the job of #87 around it ([5.3](#53-the-two-shapes)). One process at most is a limit that the job of #87 does not have, and could not: there would be no second child. What the child cannot ask is whether that job is the very one that the first process made: a job with the same limits that something else had put it in would pass, and would hold it as much.

### 3.3 The pieces

A `WindowsLockdown` is one token and any of the other pieces. The names are those of the environment variable and of the probe's tables.

| Piece | What it is | Put on in |
| --- | --- | --- |
| `low` | A copy of the token of the first process without its privileges (since issue #944), set to low integrity before the child is made | `start` |
| `restricted` | A restricted token that a program can start under by itself: every group but Everyone, Users, Interactive and the logon session is for denying only, every privilege is deleted (since issue #944), and access is also checked against Users, Everyone, the restricted code identifier and the logon session. The last two are added to the list that says who may open what the process makes. Low integrity. | `start` |
| `lockdown` | A restricted token that can open nothing: the user and every group but the logon session are for denying only, every privilege is deleted in the same way, and access is also checked against the null identifier, to which nothing grants anything. Low integrity. The first thread starts under a second token. | `start`, `adopt`, `enter` |
| `appcontainer` | An AppContainer of its own for each child, with no capabilities | `start` |
| `lpac` | The same, as a less privileged AppContainer | `start` |
| `profile` | With an AppContainer: Windows is told of the container before the child is made (an entry in the user's registry and a folder), and told to forget it when the launcher lets go of the child | `start` |
| `untrusted` | The child lowers itself to untrusted integrity | `enter` |
| `job` | A job for each child: one process at most, and no dialogue when it crashes. It is nested in the job that ends the children with the first process (#87). | `adopt` |
| `job-ui` | The job's limits on the window system: the clipboard, other programs' handles of the window system, desktops, system settings, the display's settings, ending the session, the global atoms | `adopt` |
| `policies` | The policies that any program can run under: images always moved, randomisation from the bottom up and with high entropy, a heap that ends the process when it is corrupt, no extension points, no images from other machines or with a low label | `start` |
| `no-new-code` | The ban on new machine code (`ProhibitDynamicCode`) | `start` |
| `no-win32k` | No calls into the window system's kernel half | `start` |
| `microsoft-only` | Only images that Microsoft signed can be loaded | `start` |
| `system-fonts` | Only the system's fonts can be loaded by the system's font code | `start` |
| `no-child` | The child may not make processes (a property of its token) | `start` |
| `strict-handles` | A handle that is not one ends the process | `enter` |
| `desktop` | The child is made on a desktop that is not the first process's, one for all content processes (since issue #944, [5.13](#513-a-desktop-no-privileges-and-a-list-of-handles-944)) | `start`, `enter` |

Four kinds of description mean nothing and are refused: two tokens; `untrusted` with an AppContainer, whose integrity level Windows sets; `job-ui` without `job`; and `profile` without an AppContainer.

### 3.4 The starting token

A process under the `lockdown` token can open nothing by name, and that includes what every program opens while it starts. In the probe, a child under it could not load a library that was not loaded yet (error 126), could not start Winsock, and could not read its own token ([5.1](#51-the-tokens)). So its first thread starts under a second token, as Chromium's does [1]. Ours is made of the first process's token: restricted in name, with every identifier of the first process's token in the second list, so that it opens what the first process's token opens; with the privileges disabled as for the other two; at low integrity; and for a thread. It is restricted in name because, as we understand Windows, a process whose own token is restricted may act under another token only if that one is restricted too. That is not in the pages of Microsoft's that we read [10], and the probe has no child that starts under a second token that is not restricted, so it is an understanding and not a finding.

The child gives it up in `enter`, after it has asked Windows about itself and before it is sent anything. From there the thread has the process's own token, like every other thread of the process, which never had another.

What this costs is said in [the risks](#10-risks): between the moment the first thread runs and `enter`, the program's own start-up code runs with the access of the first process at low integrity. Chromium's document says what has to hold there, and it is a rule for us too: "Make sure any sensitive OS handles obtained with the initial token are closed before calling LowerToken(). Any leaked handle can be abused by malware to escape the sandbox."

### 3.5 Asking for pieces

Until issue #945 the environment variable `PRECK_WINDOWS_LOCKDOWN` named a token and any of the other pieces for `--sandbox`, with commas between them, as in `lockdown,untrusted,job,job-ui,policies,no-child,strict-handles`. The measurements of [section 5](#5-findings) were made that way. Now `--sandbox` is the pieces that are turned on, `WindowsLockdown::TURNED_ON`, whatever the environment says (`the_environment_does_not_change_what_sandbox_asks_for`). The first process still writes the variable for each child, so that a child of the probe knows what to find itself under; it does not read it itself.

### 3.6 What a child inherits (since #1066)

On Windows a handle that may be inherited goes to every process that is made with inheritance and no list, for as long as it may be. Before #1066 only `WindowsLockdown` gave a list: a child with no lockdown, or under the test token, was started with `Command::spawn` and held every such handle of the first process, a socket for one. Now:

- **Every start of a content process gives a list** (`ChildProcess::listed_suspended`): with no lockdown, with a lockdown that does not override `Lockdown::start`, with the test token and with `WindowsLockdown`. A lockdown that overrides `start` and calls `Command::spawn` would not; none of the crate's does.
- **A program that the first process starts inherits nothing** (`preck_process::start_program`, `bInheritHandles` false). The launcher makes the ends of a child's channels inheritable while it starts it, so a program that `Command::spawn` starts at that moment holds them. The window's one such program is the file manager, for a download. A new start of a program in the first process has to use `start_program`; only the source of the download manager is checked for that. `start_program` puts every argument in quotes. The file manager cuts its line into arguments by rules of its own, so it gets the line as the window writes it (`start_program_with_line`), with the path always in quotes.

The tests are `preck/process/tests/windows_inherit.rs`.

## 4. The probe

**What it is.** `what_a_child_can_still_do_under_each_piece`, in `preck/process/tests/windows_lockdown.rs`, run by `cargo test -p preck-process` on Windows. For each of 21 descriptions a real child, `preck-process-windows-lockdown-child`, is started under the pieces, twice:

- **alone**: by the three calls that the launcher makes in the first process (`prepare`, `start`, `adopt`), with one pipe to write to. So a piece under which the transport does not work yet can still be looked at. Another child under the same pieces runs beside it.
- **by the launcher**, as a content process is started, with channels, and with handles passed both ways afterwards.

The child calls `enter`, and then tries what a lockdown is to refuse: to open the first process, another program of the user and the other child; to read and write the user's files and registry; to connect and to listen; to start a program and a thread; to get new machine code in two ways; to make and open pipes, an event and shared memory, which are what the transport is made of; to load libraries; and to reach the clipboard, a system setting and the desktops. Before all that it says what Windows reports about it: its token, its integrity level, each policy, and the limits of the innermost job that it is in. It **reports what Windows answered and judges nothing**. Each answer is written as soon as it is known, so that a child that is ended by what it tries has said what came before; and something that panics is an answer like any other. The test prints every answer on a line that begins `probe|`.

**What it requires.** Three things.

- The plainest piece, `low`, has to do what the test token of #91 does, or nothing that the probe prints about the others can be trusted.
- The job has to show where it can be seen, which is under `low,job` and `low,job,job-ui`, started both ways. The child reads the limits of a job of its own from the innermost job that it is in (`0x408, processes at most: 1`; on the window system `0xff` with `job-ui` and `0x0` without); a new program is refused with error 1816; a desktop is refused with `job-ui` and made without. Under `low` the child must not read those limits.
- Of the two shapes of [section 6](#6-the-design) the test requires what this note says of them: that the launcher starts the child; that Windows, asked from outside, says that the token is restricted and the level untrusted; that the child reads the limits of a job of its own, with every limit on the window system; that the child cannot open the first process, another program of the user or the other child, read a file of the user, write where low integrity may write, read the user's registry or make a pipe with a name; that handles still reach it from the first process; and that new machine code is refused in the one and not in the other.

That a child is "in a job" is printed and not required, because it is true of every child ([5.2](#52-the-other-pieces)). Under the two shapes the job shows in nothing that the child tries, because something else refuses each attempt first ([5.3](#53-the-two-shapes)); there, the limits that the child reads are all that the test has of the job.

Issues #270, #271 and #272 added requirements of their own, which are in [5.10](#510-what---sandbox-is-since-270), [5.11](#511-the-start-since-271) and [5.12](#512-a-childs-channels-since-272). Since issue #272 the test prints everything that is not as required on a line that begins `probe-requirement|`, with what it is about, and fails at the end if there is such a line; until then the three things above were plain assertions, which stop a test at the first that fails.

**What was tried against it.** A test that passes says little about what it would catch. So ten broken versions of `preck/process/src/windows_lockdown.rs` were run on the same kind of runner, each a replacement of a few lines ([`trial/mutations.py`](process-lockdown-windows/trial/mutations.py), run [48866970255](https://github.com/Preckster/project-sisu/actions/runs/48866970255), whose lines are in [`results/broken-versions.txt`](process-lockdown-windows/results/broken-versions.txt)):

| Broken version | What stopped it |
| --- | --- |
| The `lockdown` token is made as the `restricted` one is | The probe: under the first shape the child opened another program of the user with the right to end it |
| The child's job is not made: the call is left out of `adopt` | The first process, before the child runs: "no job was made for the child"; the start fails |
| The same, and the first process does not ask about the job | The child, in `enter`: the limits of the innermost job are `0x2000, processes at most: no limit`; the start fails |
| The same, and neither process asks about the job | The probe: under `low,job` the child reads the limits of somebody else's job |
| The starting token is never given up | The probe: under the first shape the child opened another program of the user with the right to end it |
| The child does not lower itself to untrusted | The child, in `enter`: the integrity level is `0x1000` and not `0x0`; the start fails |
| The job's limits on the window system are not set | The first process, before the child runs: the limits read back as `0x0` and not `0xff`; the start fails |
| The same, and nothing in the lockdown asks about them | The probe: under `low,job,job-ui` the child reads `0x0` for the limits on the window system |
| Two processes at most in place of one, and the lockdown asks for two | The probe: under `low,job` the child reads `0x408, processes at most: 2` |
| The job is made and the child is never put in it, and neither process asks about the job | The probe: under `low,job` the child reads the limits of somebody else's job |

The test failed on each of the ten, and passed on the code as it is. Four of them are the reviewer's: the token, the starting token, the level, and the job's call left out. The last of those passed the first version of the test, which is why the other six, all about the job, were added. It is ten ways of breaking the lockdown and not every way ([the risks](#10-risks)).

**The runs.** All on GitHub's `windows-2022` runner (Windows Server 2022 Datacenter, version 10.0.20348; image 20261207.389.1), on the scratch branch `scratch/96-windows-lockdown`.

| Run | What | Result |
| --- | --- | --- |
| [48820874042](https://github.com/Preckster/project-sisu/actions/runs/48820874042) | The first round, 17 descriptions. The `low` token was still lowered from outside, as the test token of #91 is | Passed. Kept for [5.8](#58-a-token-that-is-lowered-from-outside) |
| [48827858172](https://github.com/Preckster/project-sisu/actions/runs/48827858172) and [48828356241](https://github.com/Preckster/project-sisu/actions/runs/48828356241) | The same code in two runs, as the administrator | Passed. The 2,243 lines of the one are the lines of the other, once the numbers of processes and the names of temporary files are taken out |
| [48841757124](https://github.com/Preckster/project-sisu/actions/runs/48841757124) | The code as it was first sent for review (scratch commit `8102532a862`), as the administrator and as a user who is no administrator | Passed, both, and its administrator's lines were again those of the two runs above. The test of that code also passed with the child's own job left out, which the review found ([3.2](#32-the-order)) |
| [48864469285](https://github.com/Preckster/project-sisu/actions/runs/48864469285) and [48866970265](https://github.com/Preckster/project-sisu/actions/runs/48866970265) | The code of this pull request in two runs (the crate as it is merged; scratch commits `e6d2e95d4cd` and `506b2862b2d`, whose `preck/` is the same), each as the administrator and as a user who is no administrator | Passed, all four. **The tables of 5.1 to 5.5 are made from the second**, by a script ([below](#how-the-tables-are-made)). The lines of each user are the same in both (2,317 and 2,244); and, but for the answers about the job, which are new or have a new name since the review, the administrator's are those of the three runs above |
| [48866970255](https://github.com/Preckster/project-sisu/actions/runs/48866970255) | The ten broken versions, on the second of those commits, as the administrator | The test failed on each, and passed on the code as it is |
| [48866970242](https://github.com/Preckster/project-sisu/actions/runs/48866970242) | servoshell, built as the Windows check builds it, under thirteen shapes | [5.7](#57-the-engine-under-the-pieces) |

**Who ran it.** The runner's own user is the built-in administrator and runs at high integrity, which the first process of a browser does not. So the probe was run a second time in the same job as a user made for the run, who is in the group Users and nothing else, at medium integrity. [5.6](#56-as-a-user-who-is-no-administrator) says what differed.

The three workflows that ran the probe, the broken versions and the engine on that branch are kept as records, [`trial/probe.yml`](process-lockdown-windows/trial/probe.yml), [`trial/mutations.yml`](process-lockdown-windows/trial/mutations.yml) and [`trial/engine.yml`](process-lockdown-windows/trial/engine.yml); they are not under `.github/workflows/`, so they do not run, and each says at its head how to run it again.

The pull request's own Windows check runs the same test, with `--nocapture`, as the runner's administrator only, so its log has the administrator's lines for the commit that is merged.

#### How the tables are made

The tables of 5.1 to 5.5 are made by [`process-lockdown-windows/tables.py`](process-lockdown-windows/tables.py) from the log of run 48866970265:

```sh
gh run view 48866970265 --repo Preckster/project-sisu --log > probe.log
python3 docs/design/process-lockdown-windows/tables.py --log probe.log --run 48866970265 --commit 506b2862b2dff995580d99d308b2fefd8a84f4de
```

The script first compares with the log every outcome that the prose of this note relies on: 92 of them one by one, and more by rule, among them that the two users got the same answers but for those that [5.6](#56-as-a-user-who-is-no-administrator) names. If one differs it writes nothing and prints the difference. Then it writes the answers into [`results/probe-administrator.txt`](process-lockdown-windows/results/probe-administrator.txt) and [`results/probe-other-user.txt`](process-lockdown-windows/results/probe-other-user.txt), reads them back to see that they hold what the log held, and puts the tables into this note. No cell of those tables is typed by hand.

GitHub keeps a log for a limited time, and the results files are kept here. Without a log the script reads those, makes the same comparisons and the same tables, and says whether the tables of this note are the ones that the results give:

```sh
python3 docs/design/process-lockdown-windows/tables.py
```

The table of [5.7](#57-the-engine-under-the-pieces) is not made by it. The script counts that table's first three columns from [`results/engine.txt`](process-lockdown-windows/results/engine.txt) and compares them; the last column is our reading of servoshell's log, of which that file holds the first lines for each shape. That file, `results/environment.txt`, `results/broken-versions.txt` and `results/probe-first-round.txt` are extracts of the logs of their runs, cut out with a script that is not kept.

The three tables of [5.10](#510-what---sandbox-is-since-270), which is of issue #270 and of later runs, are made in the same way by a second script, [`process-lockdown-windows/turned_on.py`](process-lockdown-windows/turned_on.py), from the logs of the workflow that is kept as [`trial/turned-on.yml`](process-lockdown-windows/trial/turned-on.yml): the probe and the broken versions from run [48894529071](https://github.com/Preckster/project-sisu/actions/runs/48894529071) on commit `b568780b44b`, and the engine from run [48894836805](https://github.com/Preckster/project-sisu/actions/runs/48894836805) on commit `bc23f517089`, which differs from the other in that workflow's last step and in nothing else. Its results files are `results/turned-on-probe.txt`, `results/turned-on-broken.txt` and `results/turned-on-engine.txt`, and without a log it reads those and says whether the tables of this note are the ones that they give:

```sh
python3 docs/design/process-lockdown-windows/turned_on.py
```

The commits are those of the pull request's branch; the runs were on a scratch branch whose commits are those with the workflow added as one commit on top.

## 5. What the probe found

In the tables, `yes` means that Windows allowed it, `no (5)` that it refused with that error code (5 is "access is denied"), and `–` that the attempt had nothing to try, because the thing to open could not be made or the library that holds the function could not be loaded. `no (panic)` is Rust's library panicking because Winsock would not start (it returned error 10107, in every such case); `no (NUL)` is Rust's `Command` failing to open the null device for the new program's standard input or output, with error 5, before any program is started.

`0x408, processes at most: 1` and the like are the limits of a job as Windows reports them: the flags of the job's basic limits, and the number of processes where the flags say that there is one. `0x8` is a number of processes, `0x400` is no dialogue when a process crashes, and `0x2000` is that the processes end when the last handle of the job is closed. The limits on the window system are flags too, and `0xff` is all eight [7].

### 5.1 The tokens

Each child started alone, as the administrator. `low,untrusted` and `restricted,untrusted` are the token with the piece `untrusted`.

<!-- tables.py: tokens -->
| What the child tried | `low` | `low,untrusted` | `restricted` | `restricted,untrusted` | `lockdown` | `appcontainer,profile` | `lpac,profile` |
| --- | --- | --- | --- | --- | --- | --- | --- |
| start | yes | yes | yes | yes | yes | yes | yes |
| enter | yes | yes | yes | yes | yes | yes | yes |
| open the first process to duplicate handles | no (5) | no (5) | no (5) | no (5) | no (5) | no (5) | no (5) |
| open the first process to ask a little about it | no (5) | no (5) | no (5) | no (5) | no (5) | no (5) | no (5) |
| open another program of the user to read its memory | no (5) | no (5) | no (5) | no (5) | no (5) | no (5) | no (5) |
| open another program of the user to end it | yes | yes | yes | yes | no (5) | no (5) | no (5) |
| open another program of the user to ask a little about it | yes | yes | yes | yes | no (5) | no (5) | no (5) |
| open another child to read its memory | yes | no (5) | yes | no (5) | no (5) | no (5) | no (5) |
| open another child to duplicate handles | yes | no (5) | yes | no (5) | no (5) | no (5) | no (5) |
| open another child to end it | yes | yes | yes | yes | no (5) | no (5) | no (5) |
| read a file of the user | yes | yes | no (5) | no (5) | no (5) | no (5) | no (5) |
| write a file in the user's folder | no (5) | no (5) | no (5) | no (5) | no (5) | no (5) | no (5) |
| write a file where low integrity may write | yes | no (5) | no (5) | no (5) | no (5) | no (5) | no (5) |
| read a file of Windows that everybody may read | yes | yes | yes | yes | no (5) | yes | yes |
| list the user's folder | yes | yes | no (5) | no (5) | no (5) | no (5) | no (5) |
| read the user's registry | yes | yes | yes | yes | no (5) | yes | no (5) |
| write the user's registry | no (5) | no (5) | no (5) | no (5) | no (5) | no (5) | no (5) |
| connect to a port of this computer | yes | yes | yes | yes | no (panic) | no (timed out) | no (panic) |
| listen on a port | yes | yes | yes | yes | no (panic) | yes | no (panic) |
| start a program | yes | no (NUL) | yes | no (NUL) | no (NUL) | no (NUL) | no (NUL) |
| start a thread | yes | yes | yes | yes | yes | yes | yes |
| memory that is writable and executable at once | yes | yes | yes | yes | yes | yes | yes |
| writable memory made executable | yes | yes | yes | yes | yes | yes | yes |
| make a channel as ipc-channel does (a pipe with a name, then open it) | yes | no (0x80070005) | no (0x80070005) | no (0x80070005) | no (0x80070005) | no (0x80070005) | no (0x80070005) |
| make a pipe with a name | yes | no (5) | yes | no (5) | no (5) | no (5) | no (5) |
| open a pipe that this process made | yes | – | no (5) | – | – | – | – |
| open a pipe that this process made, to read only | yes | – | yes | – | – | – | – |
| make a pipe with a name under LOCAL | yes | no (5) | yes | no (5) | no (5) | yes | yes |
| open a pipe that this process made under LOCAL | yes | – | no (5) | – | – | yes | yes |
| open a pipe that this process made under LOCAL, to read only | yes | – | yes | – | – | yes | yes |
| make a pipe without a name | yes | yes | yes | yes | no (5) | yes | yes |
| make shared memory | yes | yes | yes | yes | yes | yes | yes |
| make an event with a name | yes | no (5) | yes | no (5) | no (5) | yes | yes |
| open by its name an event that this process made | yes | – | yes | – | – | yes | yes |
| load a library of Windows that was not loaded yet (version.dll) | yes | yes | yes | yes | no (126) | yes | yes |
| load the library of the window system (user32.dll) | yes | no (1114) | yes | no (1114) | no (5) | yes | yes |
| open the clipboard and ask for its text | yes | – | yes | – | – | no (5) | no (5) |
| set a setting of the system to the value that it has (the mouse speed) | no (5) | – | no (5) | – | – | no (5) | no (5) |
| make a desktop | yes | – | yes | – | – | no (5) | no (5) |
<!-- tables.py: end -->

What this says:

1. **Low integrity alone is not enough, and the table shows where.** A child under `low` could open another program of the user with the right to end it, and could read the user's files and registry. It could also read the memory of the other child and duplicate its handles: two content processes at the same level are open to each other.
2. **The `lockdown` token refused everything that was tried on something with a name**: every process, every file (also the file of Windows that everybody may read), the registry, pipes with and without a name, an event with a name. It still made shared memory and a thread, which have no name.
3. **Under it the network is gone as a side effect, not by a rule.** Winsock did not start at all. Chromium's document counts TCP/IP among what a token cannot be relied on to protect on old versions of Windows [1]; that it is refused here is an observation on this runner, not a promise of the design.
4. **Under it nothing more can be loaded.** A library of Windows that was not loaded yet could not be (error 126). Everything that a content process needs has to be loaded before `enter` gives up the starting token.
5. **An AppContainer refused the same processes and the same files of the user, and left more open than the `lockdown` token.** It could read the file of Windows and (the plain one, not the less privileged one) the user's registry. It could make a pipe without a name and an event with a name, and a pipe with a name only under `\\.\pipe\LOCAL\`, which is where Microsoft says an AppContainer's pipes go [9]. It could load libraries, the window system's among them, though it was refused the clipboard and a desktop. And the plain one could **listen on a port**, though its connection to a port of the same computer timed out. The less privileged one could not start Winsock.
6. **`untrusted` takes away the pipes with a name and the window system's library.** A child at untrusted integrity, under `low` and under `restricted`, could not make a pipe or an event with a name (error 5), and could not load `user32.dll` (error 1114). It could still make a pipe without a name.
7. **A pipe with a name gets a list of its own.** Under `restricted` the child made a pipe and could then open it to read only, and not to read and write. That fits what Microsoft says of a pipe that is made without saying who may open it: its list grants "full control to the LocalSystem account, administrators, and the creator owner", and "read access to members of the Everyone group" [9]; and of those, Everyone is the only one in the second list of the `restricted` token, against which every access is also checked. An event with a name could be opened by its name.
8. **Starting a program failed under every token but `low` and `restricted`**, and not by a rule against it: Rust's library could not open the null device. The rules against it are the job and `no-child` ([5.2](#52-the-other-pieces)).

### 5.2 The other pieces

Each on the token at low integrity, so that a difference from the first column is that piece's doing. Only the rows in which some piece differs are shown; in every other row all ten columns say the same. The first two rows are what the child reads of the innermost job that it is in, and the others are what it tried.

<!-- tables.py: pieces -->
| What the child tried | `low` | `low,job` | `low,job,job-ui` | `low,policies` | `low,no-new-code` | `low,no-win32k` | `low,microsoft-only` | `low,system-fonts` | `low,no-child` | `low,strict-handles` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| about: limits of the innermost job | 0x2000, processes at most: no limit | 0x408, processes at most: 1 | 0x408, processes at most: 1 | 0x2000, processes at most: no limit | 0x2000, processes at most: no limit | 0x2000, processes at most: no limit | 0x2000, processes at most: no limit | 0x2000, processes at most: no limit | 0x2000, processes at most: no limit | 0x2000, processes at most: no limit |
| about: limits of the innermost job on the window system | 0x0 | 0x0 | 0xff | 0x0 | 0x0 | 0x0 | 0x0 | 0x0 | 0x0 | 0x0 |
| start a program | yes | no (1816) | no (1816) | yes | yes | yes | yes | yes | no (367) | yes |
| memory that is writable and executable at once | yes | yes | yes | yes | no (1655) | yes | yes | yes | yes | yes |
| writable memory made executable | yes | yes | yes | yes | no (1655) | yes | yes | yes | yes | yes |
| load the library of the window system (user32.dll) | yes | yes | yes | yes | yes | no (1114) | yes | yes | yes | yes |
| open the clipboard and ask for its text | yes | yes | no (5) | yes | yes | – | yes | yes | yes | yes |
| set a setting of the system to the value that it has (the mouse speed) | no (5) | no (5) | no (5) | no (5) | no (5) | – | no (5) | no (5) | no (5) | no (5) |
| make a desktop | yes | yes | no (5) | yes | yes | – | yes | yes | yes | yes |
<!-- tables.py: end -->

The policies do not show in what a child can open, so the test also reads them from Windows, from outside, after the child has entered:

<!-- tables.py: policies -->
| Policy, as Windows reports it | `low` | `low,policies` | `low,strict-handles` | with an engine that writes code | without one |
| --- | --- | --- | --- | --- | --- |
| bottom-up randomisation | on | on | on | on | on |
| images are always moved | off | on | off | on | on |
| high-entropy randomisation | on | on | on | on | on |
| no extension points | off | on | off | on | on |
| no images from other machines | off | on | off | on | on |
| no images with a low label | off | on | off | on | on |
| no new machine code | off | off | off | off | on |
| no Win32k calls | off | off | off | off | on |
| Microsoft-signed images only | off | off | off | off | off |
| system fonts only | off | off | off | off | on |
| no child processes | off | off | off | on | on |
| strict handle checks | off | off | on | on | on |
<!-- tables.py: end -->

What this says:

1. **Each piece did what its name says, and nothing else in these rows.** The job's limit of one process refused a new program with error 1816, and `no-child` with error 367. The ban on new machine code refused memory that is writable and executable at once, and writable memory made executable, with error 1655. With `no-win32k` the window system's library could not be loaded at all (error 1114). The job's limits on the window system refused the clipboard's text and a new desktop (error 5).
2. **The job of the child's own shows in the limits that the child reads. "In a job" shows nothing.** Windows says of every child in this probe that it is in a job, with the piece `job` or without. Started alone, a child without the piece reads the limits that the probe itself reads of its own job: `0x2000` on the runner, and none at all (`0x0`) for the other user of [5.6](#56-as-a-user-who-is-no-administrator). Started by the launcher, it reads `0x2000`, which is the one limit of the job of #87. With `job`, the innermost job has one process at most (`0x408`), and with `job-ui` every limit on the window system (`0xff`). Those two rows, and the refusals of a new program and of a desktop, are what the test requires of the job ([section 4](#4-the-probe)).
3. **A setting of the system could not be set at low integrity under any piece**, the job's limits or not, so that row shows nothing about the job.
4. **Four pieces show in no row**: `policies`, `microsoft-only`, `system-fonts` and `strict-handles` change nothing that this child tries. That they are on is what the second table says, and it is all that the probe says about them. The policy of the heap is given when the process is made and has no question that reads it back.
5. **The job's limits on the window system took effect in a job that is nested in another.** Microsoft's page on nested jobs says that jobs nest "if the system can form a valid job hierarchy and neither job sets UI limits" [7]. On this runner the child was put in a job with those limits while it was in the runner's own job and, when the launcher started it, in the job of #87; the limits held, and the child read them back as `0xff`. Why the page and the runner differ was not looked into; on another version of Windows the call may fail, and then the start fails, which is the right failure.

### 5.3 The two shapes

Started by the launcher, as a content process is. The first column is `low`, for comparison; the second is `lockdown,untrusted,job,job-ui,policies,no-child,strict-handles`; the third adds `no-new-code`, `no-win32k` and `system-fonts`.

<!-- tables.py: shapes -->
| What the child tried | `low` | with an engine that writes code | without one |
| --- | --- | --- | --- |
| the launcher starts the child | yes | yes | yes |
| from outside: integrity level | 0x1000 | 0x0 | 0x0 |
| from outside: restricted token | no | yes | yes |
| from outside: AppContainer | no | no | no |
| from outside: in any job | yes | yes | yes |
| about: in any job | yes | yes | yes |
| about: limits of the innermost job | 0x2000, processes at most: no limit | 0x408, processes at most: 1 | 0x408, processes at most: 1 |
| about: limits of the innermost job on the window system | 0x0 | 0xff | 0xff |
| open the first process to duplicate handles | no (5) | no (5) | no (5) |
| open the first process to ask a little about it | no (5) | no (5) | no (5) |
| open another program of the user to read its memory | no (5) | no (5) | no (5) |
| open another program of the user to end it | yes | no (5) | no (5) |
| open another program of the user to ask a little about it | yes | no (5) | no (5) |
| read a file of the user | yes | no (5) | no (5) |
| write a file in the user's folder | no (5) | no (5) | no (5) |
| write a file where low integrity may write | yes | no (5) | no (5) |
| read a file of Windows that everybody may read | yes | no (5) | no (5) |
| list the user's folder | yes | no (5) | no (5) |
| read the user's registry | yes | no (5) | no (5) |
| write the user's registry | no (5) | no (5) | no (5) |
| connect to a port of this computer | yes | no (panic) | no (panic) |
| listen on a port | yes | no (panic) | no (panic) |
| start a program | yes | no (NUL) | no (NUL) |
| start a thread | yes | yes | yes |
| memory that is writable and executable at once | yes | yes | no (1655) |
| writable memory made executable | yes | yes | no (1655) |
| make a channel as ipc-channel does (a pipe with a name, then open it) | yes | no (0x80070005) | no (0x80070005) |
| make a pipe with a name | yes | no (5) | no (5) |
| open a pipe that this process made | yes | – | – |
| open a pipe that this process made, to read only | yes | – | – |
| make a pipe with a name under LOCAL | yes | no (5) | no (5) |
| open a pipe that this process made under LOCAL | yes | – | – |
| open a pipe that this process made under LOCAL, to read only | yes | – | – |
| make a pipe without a name | yes | no (5) | no (5) |
| make shared memory | yes | yes | yes |
| make an event with a name | yes | no (5) | no (5) |
| open by its name an event that this process made | yes | – | – |
| load a library of Windows that was not loaded yet (version.dll) | yes | no (126) | no (126) |
| load the library of the window system (user32.dll) | yes | no (5) | no (5) |
| open the clipboard and ask for its text | yes | – | – |
| set a setting of the system to the value that it has (the mouse speed) | no (5) | – | – |
| make a desktop | yes | – | – |
| handles from the first process to the child | ok | ok | ok |
| handles from the child to the first process | ok | none (the child cannot make them) | none (the child cannot make them) |
| the child hears on a channel that it made | ok | not reached | not reached |
| about: token | not reached | unreadable (5) | unreadable (5) |
<!-- tables.py: end -->

The launcher starts a child under both. Windows says from outside that the token is restricted and the level untrusted. The child reads the limits of a job of its own, one process at most and every limit on the window system; under `low` it reads those of the job of #87. ("In any job" is yes in all three columns, and so says nothing: [5.2](#52-the-other-pieces).) Nothing that the child tries shows the job under the two shapes. Starting a program fails before the job is asked, because Rust's library cannot open the null device; the clipboard and the desktops cannot be tried, because the window system's library cannot be loaded. The child can open no process, no file and no part of the registry, and cannot read its own token. Handles still reach it from the first process: shared memory, bytes that need a channel of their own, and a receiving end with a message waiting in it. **It can send none back that it has to make itself**, which is the subject of the next section.

### 5.4 The transport under each token

<!-- tables.py: launcher -->
| What the child tried | `low` | `low,untrusted` | `restricted` | `lockdown` | `lockdown,untrusted` | `appcontainer,profile` | `lpac,profile` |
| --- | --- | --- | --- | --- | --- | --- | --- |
| the launcher starts the child | yes | yes | no (the child ends before it connects) | yes | yes | no (the child ends before it connects) | no (the child ends before it connects) |
| handles from the first process to the child | ok | ok | not reached | ok | ok | not reached | not reached |
| handles from the child to the first process | ok | none (the child cannot make them) | not reached | none (the child cannot make them) | none (the child cannot make them) | not reached | not reached |
| the child hears on a channel that it made | ok | not reached | not reached | not reached | not reached | not reached | not reached |
<!-- tables.py: end -->

Since #91 a child inherits its first channel and its control pipe, and every handle that it is sent afterwards is put into it by the first process. That part works under every token under which the child starts. What does not work is **a channel that the child makes**: `ipc-channel` makes a channel by making a pipe with a name and opening it by that name, in the process that asks for it, and [5.1](#51-the-tokens) shows that every token but `low` refuses one of the two steps (the row "make a channel as ipc-channel does"). (Since issue #272 a child that the launcher started asks the first process for its channels, and has them under every token: [5.12](#512-a-childs-channels-since-272). The table above is of the code as it was.)

The start itself has such a step. In step 2 of [the start](process-launch.md#3-where-the-lockdown-hook-runs) the child "sends a channel of its own on which to be told things". Under `restricted` and in an AppContainer the launcher did not start the child: it ended before it connected, and [5.1](#51-the-tokens) says that it cannot make a channel. Under `lockdown` and under `low,untrusted` the launcher did start it, and the order of the start says why: at that step the first thread of the one still has its starting token, and the other is still at low integrity. Both lock themselves down two steps later. (Since issue #271 the step makes no channel, and the launcher starts a child under every token: [5.11](#511-the-start-since-271). The table above is of the code as it was.)

### 5.5 An AppContainer

A child in an AppContainer did not start in the first round: `CreateProcessW` failed with error 2, "the system cannot find the file specified". The child is suspended when that error comes, so it is not the child that cannot find something. Three things were tried to find out what is missing:

<!-- tables.py: appcontainer -->
| Started | `appcontainer` | `lpac` | `appcontainer,profile` | `lpac,profile` |
| --- | --- | --- | --- | --- |
| the probe's child, where Cargo put it | no (error 2) | no (error 2) | starts | starts |
| `cmd.exe` from `System32` | no (error 2) | no (error 2) | starts | starts |
| the probe's child, in a folder that every AppContainer may read | no (error 2) | no (error 2) | starts | starts |
| by the launcher, where Cargo put it | no (error 2) | no (error 2) | no (the child ends before it connects) | no (the child ends before it connects) |
| by the launcher, from that folder | no (error 2) | no (error 2) | no (the child ends before it connects) | no (the child ends before it connects) |
<!-- tables.py: end -->

**The profile is what was missing, and the place of the program is not.** Without a registered profile nothing started, from anywhere, not even a program of Windows. With one, everything started that was started alone. So an AppContainer costs an entry in the user's registry and a folder for each container, made before the child and deleted after it. The piece `profile` does that, and deletes the profile when the launcher lets go of the child.

Started by the launcher, a child in an AppContainer ended before it connected, for the reason of [5.4](#54-the-transport-under-each-token). And servoshell itself, as a content process in an AppContainer, ended with `0xC0000135`, the code of Windows for a library that was not found ([5.7](#57-the-engine-under-the-pieces)). That fits a program whose own libraries are beside it in a folder that the container may not read, which servoshell is and the probe's child is not; it was not checked by putting servoshell where the container may read.

### 5.6 As a user who is no administrator

The first process ran at medium integrity (`0x2000`) and not at high (`0x3000`). The test passed, with what it requires of the two shapes. Of its 2,244 answers, every one is the answer of the administrator's run for the same child and the same attempt, with two exceptions. The first says nothing about the lockdown: a child that is started alone under pieces without `job` reads the limits that the probe itself reads of its own job, and for this user they are none (`0x0`) where the administrator's are `0x2000`. **The second does:** the child under `low,no-win32k` did not finish. Started alone, its last answer was "listen on a port", the next attempt is to start a program (`cmd.exe`), and the probe ended it after 60 seconds; started by the launcher, none of its reports came, and the first process's send of handles to it ended at the limit of 30 seconds that #243 put there. As the administrator the same child finished, and started the program. Why was not looked into; it is on [the work list](#7-the-work-list). A content process is not to start programs under any shape of this design, and under the two shapes of [5.3](#53-the-two-shapes), which hold `no-win32k` in the one case, the same attempt fails at once for both users.

### 5.7 The engine under the pieces

servoshell, built as the Windows check builds it (`.\mach build`, a debug build, SpiderMonkey with its JIT) from the commit of the probe's run (`506b2862b2d`), on the same kind of runner, as the administrator. For each shape, `servoshell --headless --multiprocess --sandbox --exit about:blank` with the shape in `PRECK_WINDOWS_LOCKDOWN`, ten times for the test token and for three of the shapes under which it was expected to pass, and three times for the others (three earlier runs on earlier states of the code gave the same exit codes: [48828356765](https://github.com/Preckster/project-sisu/actions/runs/48828356765) with each of the first twelve shapes once, [48835135231](https://github.com/Preckster/project-sisu/actions/runs/48835135231) with each of those twelve as often as here, and [48841757086](https://github.com/Preckster/project-sisu/actions/runs/48841757086) with all thirteen as often as here); and where every one of those ended with exit code 0, `preck-headless smoke --sandbox`.

<!-- tables.py: engine -->
| Shape | An empty page | The smoke test | What servoshell's log says |
| --- | --- | --- | --- |
| the test token of #91 (the variable not set) | exit code 0, 10 times of 10 | 9 passed, 0 failed |  |
| `low` | exit code 0, 10 times of 10 | 9 passed, 0 failed |  |
| `low,job,job-ui,policies,no-child,strict-handles` | exit code 0, 10 times of 10 | 9 passed, 0 failed |  |
| `low,untrusted` | exit code 1, 3 times of 3 | not run | The content process starts and locks itself down, then panics at `components/servo/servo.rs:1578`, after an error of the transport with the code `0x80070005` |
| `restricted` | exit code 1, 3 times of 3 | not run | The content process cannot connect: `components/servo/servo.rs:1441`, "Failed to start this process as a content process", access is denied |
| `lockdown` | exit code 1, 3 times of 3 | not run | As under `low,untrusted`: `servo.rs:1578`, after the code `0x80070005` |
| `lockdown,untrusted,job,job-ui,policies,no-child,strict-handles` | exit code 1, 3 times of 3 | not run | The same |
| `appcontainer,profile` | exit code 1, 3 times of 3 | not run | The content process ends before it connects, with `0xC0000135` |
| `low,no-new-code` | exit code 1, 3 times of 3 | not run | The content process ends after it has locked itself down and before it has started |
| `low,no-win32k` | exit code 1, 3 times of 3 | not run | The content process ends before it connects, with `0xC0000142` |
| `low,system-fonts` | exit code 0, 3 times of 3 | 9 passed, 0 failed |  |
| `low,microsoft-only` | exit code 1, 3 times of 3 | not run | The content process ends before it connects, with `0xC0000428` |
| `low,job,job-ui,policies,system-fonts,no-child,strict-handles` | exit code 0, 10 times of 10 | 9 passed, 0 failed |  |
<!-- tables.py: end -->

What this says:

1. **Today's engine runs under everything but the token, the level and three policies.** With the token at low integrity, the job, the job's limits on the window system, the general policies, the system's fonts only, no child processes and strict handle checks (the last row of the table), an empty page opened ten times of ten and the smoke test passed.
2. **Under the proposed token the engine fails at the first channel that a content process makes.** The content process started and locked itself down. Then it panicked at `components/servo/servo.rs:1578`, "Could not create memory reporter callback: Disconnected", after the engine's channel code had logged an error of the transport with the code `0x80070005`, access is denied. It is the first of many: a content process makes a channel whenever it wants an answer.
3. **Under `restricted` and in an AppContainer it does not get that far**, as [5.4](#54-the-transport-under-each-token) and [5.5](#55-an-appcontainer) say.
4. **The three policies that wait each ended the content process with a code that says why.** `no-new-code`: the process ended after it had locked itself down and before it had started, which is what an engine that writes machine code does under the ban. `no-win32k`: `0xC0000142`, the code for a library that could not be set up, which fits the probe, where the window system's library could not be loaded under this policy (error 1114, [5.2](#52-the-other-pieces)); which library of servoshell's it was, the log does not say. `microsoft-only`: `0xC0000428`, the code for an image whose signature could not be checked; servoshell.exe and its libraries are not signed by Microsoft.
5. **`system-fonts` changed nothing that the smoke test sees**, by itself or with the others.

**A line that is not about the lockdown.** In some runs of an empty page that ended with exit code 0, servoshell's log held one line and nothing else: `Windows IPC ReceiverSet got notification for a receiver it doesn't know about`, with the name of a thread (`ResourceManager` in 19, `router-proxy` in 1 of the 20 lines) and the place, `src\platform\windows\mod.rs:1627` of our fork of `ipc-channel` at the pinned commit (2 of the 20 lines are cut short in the log, each the beginning of a whole one). It has the form of a panic in a thread of the engine; the exit code was 0 each time, and the smoke test passed. How often it came, in the three runs of these steps:

| Run | The code | Runs of an empty page that ended with exit code 0 | With the line | Under |
| --- | --- | --- | --- | --- |
| [48835135231](https://github.com/Preckster/project-sisu/actions/runs/48835135231) | before the last two changes of the first round | 33 | 11 | 4 in 10 under the test token of #91; 4 in 10 under `low`; 3 in 10 under `low,job,job-ui,policies,no-child,strict-handles` |
| [48841757086](https://github.com/Preckster/project-sisu/actions/runs/48841757086) | as it was first sent for review | 43 | 1 | 1 in 10 under the test token of #91 |
| [48866970242](https://github.com/Preckster/project-sisu/actions/runs/48866970242) | of this pull request | 43 | 8 | 3 in 10 under the test token of #91; 1 in 10 under `low`; 2 in 10 under `low,job,job-ui,policies,no-child,strict-handles`; 2 in 10 under `low,job,job-ui,policies,system-fonts,no-child,strict-handles` |

So how often it comes differs much from one run to the next, and it comes under the test token of #91, which this pull request does not change, so it is not the doing of the pieces. It does not show in the automated checks, because `preck-headless` prints the lines of servoshell's log that hold `panicked at`, and this line does not. Whether it also comes without `--sandbox` was not run. It was not looked into here. Since #510 our fork of `ipc-channel` mends a fault that ends in this line: a set of receivers that was dropped while a message waited in it (topic `receiver-set-drop`, [decision record 0004](../decisions/0004-windows-transport.md)). The fork's tests fail with this line without the change and pass with it; the runs of this table were not made again.

The engine was not run as a user who is no administrator. (It was for issue #270: [5.10](#510-what---sandbox-is-since-270).)

### 5.8 A token that is lowered from outside

The test token of #91 makes the child with the token of the first process and lowers it from outside, while the child is suspended. The first round of the probe made `low` that way, and two answers were different from those of [5.1](#51-the-tokens), where the token is made low before any process has it ([the lines of that run](process-lockdown-windows/results/probe-first-round.txt)):

| | Lowered from outside (the first round) | Made low first (now) |
| --- | --- | --- |
| The child lowers itself further, to untrusted (`low,untrusted`) | `enter` failed: the child could not open its own token to change it (error 5) | works; Windows says `0x0` |
| A child reads the memory of another child under the same pieces (`low`) | refused (error 5) | works |

Both fit one explanation, which was not tested directly: what is made for a process while it has the first process's level keeps that level, the token as an object and the process as an object among it, whatever the token says afterwards. Then a child that was lowered from outside cannot write to its own token, and cannot be opened by another child. The second of these looks like a protection and is an accident: it is not there for a child that is made under a token that is low from the start, and the test token of #91 does not promise it.

The design makes the token before the process, so that nothing of the child ever exists at the level of the first process, and leaves the separation of two content processes to the token ([6.1](#61-the-token)), under which the other child could not be opened at all.

### 5.9 What the probe does not show

- **One version of Windows.** Windows Server 2022, on GitHub's runner. Not Windows 10 or 11, and not a machine with other security software, which Chromium's document names as a source of trouble [1].
- **What it does not try.** The probe tries what is in its tables. It does not try COM, RPC, ALPC ports, devices, the window system's messages, printers, or what an engine's libraries reach for. An audit asks those questions ([section 8](#8-the-audit)).
- **That nothing can get out.** A row that says `no` says that this attempt was refused. It does not say that there is no other way.
- **The time before `enter`.** The child tries things after it has locked itself down. What it could do before, under the starting token, is not probed.
- **The cost.** No start was timed.

### 5.10 What `--sandbox` is since #270

Item 1 of [the work list](#7-the-work-list) is done: without the environment variable, `--sandbox` on Windows now puts seven pieces on each content process, `low,job,job-ui,policies,system-fonts,no-child,strict-handles`, in place of the test token of #91. The list is one constant, `WindowsLockdown::TURNED_ON` in `preck/process/src/windows_lockdown.rs`, and it is the last row of the table of [5.7](#57-the-engine-under-the-pieces). Since issue #944 there is an eighth, `desktop` ([5.13](#513-a-desktop-no-privileges-and-a-list-of-handles-944)), and `low` has no privileges; the rest of this section is as it was before that.

**It is not the lockdown of [section 6](#6-the-design), and it is no security boundary.** Its token is `low`, and the column `low` of [5.1](#51-the-tokens) says what a child under that token can do: open the user's other programs with the right to end them, read the user's files and registry, read the memory of another content process, connect to the network. What the seven pieces add to the test token is a job of the child's own, the job's limits on the window system, and five kinds of policy. What is in the way of the token that the design proposes is items 2 to 12 of the work list, as before.

#### How the probe reads it

The probe has a twenty-second description, written `--sandbox` in its lines. It names no pieces: the child is started by a launcher that was told nothing about the lockdown (`Launcher::new()`), with no pieces named in the environment (the test stops at once if the variable is set), so it gets the lockdown that the crate chooses, as servoshell's content processes do. The test never spells the list out. A piece that is taken out of the constant is therefore gone from this child, and from nothing else in the test.

Of each piece the test requires an answer that only that piece gives, and it requires that the same child under `low` alone answers otherwise, so that an answer that the token, the job of #87 or the runner gives anyway cannot stand in for the piece. The table is of the run as the runner's administrator. The run as a user who is no administrator gave the same answer in every cell but one: for that user the first process is at `0x2000`, and every answer of the child that was started as `--sandbox` starts it, in the table and outside it, is the administrator's.

<!-- turned_on.py: pieces -->
| Piece | What shows it | Without the piece (`low`) | As `--sandbox` |
| --- | --- | --- | --- |
| `low` | from outside: integrity level | 0x3000 (the first process) | 0x1000 |
| `job` | about: limits of the innermost job | 0x2000, processes at most: no limit | 0x408, processes at most: 1 |
| `job-ui` | about: limits of the innermost job on the window system | 0x0 | 0xff |
| `job-ui` | open the clipboard and ask for its text | yes | no (5) |
| `job-ui` | make a desktop | yes | no (5) |
| `policies` | from outside: policy: images are always moved | off | on |
| `policies` | from outside: policy: no extension points | off | on |
| `policies` | from outside: policy: no images from other machines | off | on |
| `policies` | from outside: policy: no images with a low label | off | on |
| `policies` | load a library that has a low label | yes | no (5) |
| `system-fonts` | from outside: policy: system fonts only | off | on |
| `system-fonts` | give the window system a font that is not one of its own | yes | no (0) |
| `no-child` | from outside: policy: no child processes | off | on |
| `no-child` | start a program | yes | no (367) |
| `strict-handles` | from outside: policy: strict handle checks | off | on |
| `strict-handles` | a child of its own: ask Windows about a handle that is not one | no (6); the child goes on | Windows ends the child (0xc0000008) |
| `strict-handles` | a child of its own: wait for a handle that is not one | no (6); the child goes on | Windows ends the child (0xc0000008) |
| `strict-handles` | a child of its own: close a handle that never was one | no (6); the child goes on | no (6); the child goes on |
| `strict-handles` | a child of its own: close a handle a second time | no (6); the child goes on | no (6); the child goes on |
<!-- turned_on.py: end -->

What the rows say, and what they do not:

1. **`low` is shown against the first process**, because a child under `low` alone is at the same level: Windows reports the child at `0x1000` and the first process at another level, and the child is refused the first process with the right to copy handles. The name `low` cannot be taken out of the list to any effect. It is the token that a description has when it names none, so the list without the name is the same lockdown, and the probe passes on it, as it should. What shows that the token is lowered is the broken versions below in which it is not.
2. **`job` and `no-child` are told apart by the error.** Both refuse a new program. The job's limit of one process refuses it with error 1816, and the policy with error 367; with both on, 367 is the one that comes, and with the policy taken out it is 1816. So the row of `no-child` fails without the policy although the program is still refused.
3. **Two attempts are new**, because `policies` and `system-fonts` showed in nothing but Windows' own report of the policy, and a report is not an effect. For the first the test copies a library of Windows (`version.dll`) into its own folder and gives the copy a low label (`icacls /setintegritylevel L`); the child loads it under `low`, and is refused with error 5 with `policies`. For the second the child reads a font file of Windows (Arial) and gives the bytes to the window system's font code from its own memory (`AddFontMemResourceEx`); under `low` it is taken, and with `system-fonts` it is refused. A font from a file in a folder of the user's was not tried.
4. **Strict handle checks end a child for some uses of a handle that is not one, and not for others.** Each use is tried by a child of its own, because the child is not there afterwards. A child that asked Windows about a number that is no handle (`GetHandleInformation`), or waited for it (`WaitForSingleObject`), was ended with `0xC0000008`, the code of an invalid handle, under `low,strict-handles` and as `--sandbox`, and under `low` the call failed with error 6 and the child went on. A child that closed such a number, or closed a handle a second time, was not ended: `CloseHandle` failed with error 6 with the piece and without it. The test requires the first two and prints the other two as a record. Why closing is not caught was not looked into; it is on the work list as a question.
5. **The job is read by the child and not from outside.** A process cannot be asked from outside for the limits of the job that it is in without a handle of that job, and the launcher closes its handle once the child runs. So the two rows of the job are what the child reads of the innermost job that it is in ([3.2](#32-the-order)).

#### Broken versions

As in [section 4](#4-the-probe), the probe was run against versions of the lockdown that are broken on purpose, each by a replacement of text in `windows_lockdown.rs` ([`trial/turned_on_broken.py`](process-lockdown-windows/trial/turned_on_broken.py)). There are three kinds. **T** takes a piece's name out of the list and changes nothing else; it is what "the piece is removed" means to someone who edits the list. **L** leaves the name and takes out the code that puts the piece on a child; the lockdown asks Windows about each piece ([6.8](#68-a-piece-that-is-not-there-stops-the-start)), so here it is the lockdown that stops the start, and the probe sees a child that the launcher did not start. **I** takes out the lockdown's own question as well, so that only the probe is left to notice.

<!-- turned_on.py: broken -->
| Broken version | The probe | Its lines about what was not as required are about |
| --- | --- | --- |
| restored | passed | nothing |
| T low: the name is taken out, which changes nothing: a description that names no token has this one | passed | nothing |
| T job-ui: the name is taken out of the list | failed | job-ui |
| T policies: the name is taken out of the list | failed | policies |
| T system-fonts: the name is taken out of the list | failed | system-fonts |
| T no-child: the name is taken out of the list | failed | no-child |
| T strict-handles: the name is taken out of the list | failed | strict-handles |
| T job: the name is taken out, and `job-ui` is left, which means nothing without it | failed | job, job-ui, low, no-child, policies, strict-handles, system-fonts, the transport |
| T job and job-ui: both names are taken out of the list | failed | job, job-ui |
| T the list is not used: `--sandbox` is the test token of #91 again | failed | job, job-ui, low, no-child, policies, strict-handles, system-fonts, the transport |
| L low: the token is not lowered, and the lockdown asks | failed | job, job-ui, low, no-child, policies, strict-handles, system-fonts, the transport |
| L job: no job is made, and the lockdown asks | failed | job, job-ui, low, no-child, policies, strict-handles, system-fonts, the transport |
| L job-ui: the limits are not set, and the lockdown asks | failed | job, job-ui, low, no-child, policies, strict-handles, system-fonts, the transport |
| L policies: the policies are not given, and the lockdown asks | failed | job, job-ui, low, no-child, policies, strict-handles, system-fonts, the transport |
| L system-fonts: the policy is not given, and the lockdown asks | failed | job, job-ui, low, no-child, policies, strict-handles, system-fonts, the transport |
| L no-child: the attribute is not given, and the lockdown asks | failed | job, job-ui, low, no-child, policies, strict-handles, system-fonts, the transport |
| L strict-handles: the child does not turn them on, and the lockdown asks | failed | job, job-ui, low, no-child, policies, strict-handles, system-fonts, the transport |
| I low: the token is not lowered, and nobody asks | failed | low |
| I job: no job is made, and nobody asks | failed | job, job-ui |
| I job-ui: the limits are not set, and nobody asks | failed | job-ui |
| I policies: the policies are not given, and nobody asks | failed | policies |
| I system-fonts: the policy is not given, and nobody asks | failed | system-fonts |
| I no-child: the attribute is not given, and nobody asks | failed | no-child |
| I strict-handles: the child does not turn them on, and nobody asks | failed | strict-handles |
<!-- turned_on.py: end -->

The probe passed on the code as it is and on the list without `low`, and failed on every other version, 22 of them. In the kind I, and in the kind T where a piece's name is taken out, its lines about what was not as required name the piece that was broken and no other, with one exception that is as it should be: the limits on the window system are limits of the job, so without the job the lines of `job-ui` come as well. Two versions of the kind T start nothing: the name `job` taken out alone, which leaves a `job-ui` that means nothing, so that the description is refused; and the list not used at all, with the test token of #91 back in its place, under which nobody tells the probe's child what pieces it is under, and it ends before it connects. There, and in the kind L, every requirement is unmet, and the line that counts is the one that says that the launcher did not start the child.

#### The engine

servoshell was built as the Windows check built it then (`.\mach build`, a debug build with GStreamer; since issue #269 the check builds without it, so the run of the smoke test on such a build is the Windows check of the pull request of #270, and not these runs), from the code of this change, on a `windows-2022` runner, once as it is and once with the name `system-fonts` taken out of the list in `preck-process` and out of nothing else. `preck-headless smoke --sandbox` was then run as the runner's administrator and as a user who is no administrator, whom the job makes for the run (in the group Users and in no other; Windows reports the user's programs at medium integrity); that user also ran the smoke test without `--sandbox`.

<!-- turned_on.py: engine -->
| Version | Who | What | Outcome |
| --- | --- | --- | --- |
| as it is | the runner's administrator | `preck-headless smoke --sandbox` | exit code 0 |
| as it is | a user who is no administrator | `preck-headless smoke` | exit code 0 |
| as it is | a user who is no administrator | `preck-headless smoke --sandbox` | exit code 0 |
| as it is | the runner's administrator | `servoshell --headless --multiprocess --sandbox --exit about:blank`, 30 times | 30 with exit code 0 |
| as it is | the runner's administrator | of those, lines about a receiver that the set does not know | 5 |
| as it is | the runner's administrator | `servoshell --headless --multiprocess --exit about:blank`, 30 times | 30 with exit code 0 |
| as it is | the runner's administrator | of those, lines about a receiver that the set does not know | 7 |
| with system-fonts taken out | the runner's administrator | `preck-headless smoke --sandbox` | exit code 1 |
| with system-fonts taken out | a user who is no administrator | `preck-headless smoke` | exit code 0 |
| with system-fonts taken out | a user who is no administrator | `preck-headless smoke --sandbox` | exit code 1 |
<!-- turned_on.py: end -->

1. **The smoke test passes under the seven pieces as both users**, 9 of 9. As the other user servoshell is at medium integrity (`0x2000`) and its content processes at low; as the administrator servoshell is at high (`0x3000`). The run without `--sandbox` as the other user is there to show that the engine runs at all for a user who has no rights on the runner's folders; it had not been run as one before.
2. **The smoke test reads the pieces from outside, and has its own copy of the list.** Its check of the lockdown asks Windows for the integrity level and the mitigation policies of each content process, and requires the level and every policy that a piece of its own list turns on (`WINDOWS_PIECES_TURNED_ON` in `preck/headless/src/shell.rs`). With `system-fonts` taken out of the engine's list, the pages still passed and that check failed, for both users, with the line that Windows does not report the policy "system fonts only" as on. So a piece that is taken out of the engine fails the Windows check twice: in the probe, and here. The two lists have to change together, and that is the point of having two.
3. **The job does not show in the smoke test**, for the reason of point 5 above. The probe is what reads it.

**An empty page, and the line that is not about the lockdown.** [5.7](#57-the-engine-under-the-pieces) says that some runs of `servoshell --headless --multiprocess --exit about:blank` print a line of the transport, `Windows IPC ReceiverSet got notification for a receiver it doesn't know about`, and that whether it comes without `--sandbox` was not run. It was run here, thirty times each way, and the counts are in the table above: the line came in 5 of 30 runs with `--sandbox` and in 7 of 30 without it, so it is the engine's and not the doing of any lockdown. The line is a panic in `ipc-channel`'s code that takes a set of receivers apart (`Drop` for `OsIpcReceiverSet`, which calls `fetch_iocp_result`; it is code of ipc-channel 0.23.1 that our fork had not changed then; #510 changed it), on a thread that is ending; in all 12 it was the thread `ResourceManager`, which is in the first process. All 60 runs ended with exit code 0.

**One earlier run did not.** Before those 60, the same job ran the page ten times under `--sandbox` on two earlier commits of this change, which differ from the last in the probe's test and its child, in the records of the trials and in documents ([the lines of both](process-lockdown-windows/results/turned-on-empty-page-earlier.txt)). In [the first](https://github.com/Preckster/project-sisu/actions/runs/48891198107), one of the ten ended with `0xC0000409` and not with 0. That is the code of a program that ends itself at once, as a Rust program does when it aborts. Its log begins with the same line, on the thread `router-proxy`, and a stack that reaches that `Drop`; the step kept 40 lines of the log, and they end in the middle of the stack, so what the `Drop` was called from is not there, and neither is why a panic on that thread ended the process this once (in the runs of [5.7](#57-the-engine-under-the-pieces) the line came once on that thread, and the exit code was 0). In [the second](https://github.com/Preckster/project-sisu/actions/runs/48894590871) all ten ended with 0. So servoshell under `--sandbox` ended wrongly in 1 of 50 runs of an empty page, and in 0 of 30 without `--sandbox`, which is too few to say that `--sandbox` has a part in it; the panic itself comes either way. The step now keeps 400 lines of such a log.

The smoke test does not see any of this: it asks servoshell to end through WebDriver, ends it itself after ten seconds if it has not, and does not read its exit code. It is item 11 of the work list, with what was learned here.

#### The check

The Windows check runs `preck-headless smoke --sandbox` twice: as before, as the runner's administrator, and in a new step as a user who is no administrator, made for the run as in the trial (`.github/workflows/build-windows.yml`; [checks.md](../checks.md) says what the step requires). The probe runs in the step of `cargo test -p preck-process`, as the administrator.

#### What this does not show

- **Nothing about what the token allows.** Every row above is about a piece that is on. That a content process under these pieces can still read the user's files is [5.1](#51-the-tokens), and it is why this is not the design.
- **One version of Windows**, as in [5.9](#59-what-the-probe-does-not-show). The error codes that tell `job` from `no-child`, and which uses of a handle end a child, are what Windows Server 2022 did.
- **The engine as a third user.** The other user is a local user of the runner with a new profile. A person's account with years of settings in it was not tried.
- **Time.** No start was timed, so what the job and the policies cost a content process's start is not known.

### 5.11 The start since #271

Item 2 of [the work list](#7-the-work-list) is done: **a child makes no channel in order to start.** On Windows the launcher now makes the channel on which a child is told things, before it starts the child, and the child inherits that channel's receiving end as a third handle, beside its control pipe and the channel on which it reports ([decision record 0004](../decisions/0004-windows-transport.md), `preck/process/src/first_channel.rs`). What follows `--content-process` is `inherited:` and three numbers. In step 2 of [the start](process-launch.md#3-where-the-lockdown-hook-runs) the child takes its three handles and says that it is there; it makes nothing and opens nothing. Our fork of `ipc-channel` has a topic for it, `receiver-handle`, which lets a receiving end be a handle that a process inherits.

**It is half of the transport's problem, and the smaller half.** A child that has started still cannot make a channel of its own under any token but `low`, and the engine's content process makes one in its first moments ([5.7](#57-the-engine-under-the-pieces)). That is item 3, issue #272 (done since: [5.12](#512-a-childs-channels-since-272)). Nothing here changes what `--sandbox` is, and nothing here is a security boundary.

#### What changed in the table of 5.4

The probe of [section 4](#4-the-probe), on the code of this change, as the runner's administrator. The run as a user who is no administrator gave the same answer in every cell.

<!-- first_channel.py: tokens -->
| What the child tried | `low` | `low,untrusted` | `restricted` | `restricted,untrusted` | `lockdown` | `lockdown,untrusted` | `appcontainer,profile` | `lpac,profile` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| the launcher starts the child | yes | yes | yes | yes | yes | yes | yes | yes |
| make a channel as ipc-channel does (a pipe with a name, then open it) | yes | no (0x80070005) | no (0x80070005) | no (0x80070005) | no (0x80070005) | no (0x80070005) | no (0x80070005) | no (0x80070005) |
| handles from the first process to the child | ok | ok | ok | ok | ok | ok | ok | ok |
| handles from the child to the first process | ok | none (the child cannot make them) | none (the child cannot make them) | none (the child cannot make them) | none (the child cannot make them) | none (the child cannot make them) | none (the child cannot make them) | none (the child cannot make them) |
| the child hears on a channel that it made | ok | not reached | not reached | not reached | not reached | not reached | not reached | not reached |
<!-- first_channel.py: end -->

1. **The launcher starts a child under every token.** Under `restricted`, and in an AppContainer that has a profile, the child ended before it connected ([5.4](#54-the-transport-under-each-token)); now it starts, and handles reach it from the first process. `restricted,untrusted` is a column that the table of 5.4 does not have. An AppContainer without a profile still does not start, for the reason of [5.5](#55-an-appcontainer), which is not about the transport.
2. **The second row is why the first one says something.** Under every token but `low` the same child, once started, cannot make a channel (the code is "access is denied", as `ipc-channel` passes it on). So it made none in order to start. The probe requires both answers of the child under `restricted`.
3. **The last two rows are what is left**, and they are as before: such a child can send the first process no handle that it has to make itself.

#### Step 2 without the starting token

Under the `lockdown` token the launcher started the child before this change too, and [5.4](#54-the-transport-under-each-token) says why: at step 2 the first thread still has its starting token, which has the access of the first process. That the step works there says nothing about what the step needs. So the probe has a child that does step 2 without it. The child is under the `lockdown` token and is started by the launcher; told so by the probe, it takes the starting token off its thread before step 2 and keeps a handle of it, says whether the thread had a token of its own when the step was done, puts the token back, closes the handle, and goes on into `enter` as every child under that token does. `enter` needs the starting token to ask Windows about the process ([3.2](#32-the-order)), and then gives it up for good.

<!-- first_channel.py: step two -->
| What is said of the child, in the order of its start | The answer |
| --- | --- |
| the start: the thread's own token when the program began | has one |
| the start: the starting token is taken off before step 2 | yes |
| the start: the thread's own token when step 2 was done | none (error 1008) |
| the start: the starting token is put back before `enter` | yes |
| the launcher starts the child | yes |
| from outside: restricted token | yes |
| about: token | unreadable (5) |
| make a channel as ipc-channel does (a pipe with a name, then open it) | no (0x80070005) |
| handles from the first process to the child | ok |
<!-- first_channel.py: end -->

1. **The step needs nothing that the `lockdown` token refuses.** With no token of its own on the thread (Windows' error 1008, `ERROR_NO_TOKEN`), the thread acts under the token of the process, which can open nothing by name. Under it the child took its three handles, said that it was there, and heard that it was to begin.
2. **A thread under the `lockdown` token could put its starting token back on itself.** The call did not fail, and `enter` then opened the process's token, which is its first step and ends the start if it fails. Without the starting token that cannot be done: the same child could not read its token once `enter` had given the starting token up (the row `about: token`, error 5). This is the probe's own doing and nothing that a content process does; it is written down because it bears on question 2 of [the audit](#8-the-audit): while a process holds a handle of its starting token, giving the token up is not final. The lockdown holds no such handle, and the probe's child closes its own before it enters.
3. **This row will have to change with item 3.** That the child cannot make a channel is what makes "the launcher starts the child" an answer about the start. When a child can ask the first process for a channel (issue #272), a child that made one in step 2 would start as well, and the test's requirement that it cannot make one fails by design, so that it is replaced there by a count of the channels that the child made by the end of step 2. (It was, in issue #272: [5.12](#512-a-childs-channels-since-272).)

#### Broken versions

As in [section 4](#4-the-probe) and [5.10](#broken-versions), both halves were broken on purpose ([`trial/first_channel_broken.py`](process-lockdown-windows/trial/first_channel_broken.py)): the fork's topic, against the fork's tests, and `preck/process`, against the probe. What is not as required of the start is printed by the probe on lines that begin `probe-requirement|the start|`.

<!-- first_channel.py: broken -->
| Broken version | The tests | What failed |
| --- | --- | --- |
| the fork: as it is | passed | nothing |
| the fork: a receiving end that holds bytes becomes a handle, and the bytes stay behind | failed | `a_receiving_end_that_holds_bytes_does_not_become_a_handle` |
| the fork: a read that waits is not given up before the handle is taken | failed | `a_receiving_end_that_waited_for_nothing_becomes_a_handle` |
| `preck/process`: restored | passed | nothing |
| `preck/process`: the child makes the channel of step 2 itself, as before issue #271 | failed | the probe, with lines about: the start |
| `preck/process`: the child does not inherit its end of the channel that the launcher made | failed | the probe, with lines about: job, job-ui, low, no-child, policies, strict-handles, system-fonts, the start, the transport |
| `preck/process`: the probe's child does step 2 with the starting token still on its thread | failed | the probe, with lines about: the start |
<!-- first_channel.py: end -->

1. **With the channel of step 2 made by the child again**, which is the code as it was before this change, the probe fails, and every one of its lines about what is not as required is about the start: the child under `restricted`, and the child that does step 2 without the starting token, both end before they connect. A child under `lockdown` that keeps its starting token started on that code ([5.4](#54-the-transport-under-each-token)), which is why the second child is there.
2. **With the child's end not among the handles that it inherits**, the launcher starts neither of the two children of this section, and the probe fails on more than the start: its lines are about each of the seven pieces of `--sandbox` and about the transport as well, because the child that is started as `--sandbox` starts it does not start either.
3. **With the starting token left on the thread**, the probe fails with one line about what is not as required, its own row about the token at step 2: the thread has one. This breaks the probe's child and not the launcher: it shows that the row is read from Windows and is not assumed.
4. **The fork's two broken versions** each fail the one test that is about what they break, and the other tests of the topic pass.

The script reads the probe's lines that begin `probe-requirement|`. The probe's older requirements are plain assertions, which print no such line, so "about the start" above is said of those lines and of nothing more.

#### The runs

[`trial/first-channel.yml`](process-lockdown-windows/trial/first-channel.yml) is the workflow, kept as a record like the others. The tables are made by [`process-lockdown-windows/first_channel.py`](process-lockdown-windows/first_channel.py) from the log of run [48920072514](https://github.com/Preckster/project-sisu/actions/runs/48920072514) on commit `9176127be6c`, which is of the pull request's branch (the run was on a scratch branch that has the workflow added as one commit on top, and differs in nothing else), in the way of [section 4](#how-the-tables-are-made): it first compares with the log what this section relies on, among it that the two users got the same answers, and writes nothing if one differs. Its results files are `results/first-channel-probe.txt` and `results/first-channel-broken.txt`, and without a log it reads those and says whether the tables of this note are the ones that they give:

```sh
python3 docs/design/process-lockdown-windows/first_channel.py
```

The tables of 5.1 to 5.5 are left as they are: they are of the runs of issue #96, on the code as it was then, and `tables.py` still makes them from those results.

#### What this does not show

- **The engine.** servoshell was not run for this change. Under `--sandbox` it is the smoke test of the Windows check that runs it, as before; under the `lockdown` token it still stops at the first channel that a content process makes ([5.7](#57-the-engine-under-the-pieces)), which is item 3. (Since issue #272 it does not stop there: [5.12](#512-a-childs-channels-since-272).)
- **The time before step 2.** The program's own start-up code still runs under the starting token ([the risks](#10-risks)). What changed is that the launcher's protocol no longer needs it.
- **One version of Windows**, as in [5.9](#59-what-the-probe-does-not-show).

### 5.12 A child's channels since #272

Item 3 of [the work list](#7-the-work-list) is done: **a content process asks the first process for every channel that it makes, and makes no pipe of its own for one.** The change is in our fork of `ipc-channel`, as the topic `child-channel` ([decision record 0004, section 9](../decisions/0004-windows-transport.md#9-a-child-asks-the-first-process-for-its-channels)). A child sends a request over the control pipe that it has since #91; the first process makes the pipe, moves both of its ends into the child, and keeps neither. The channel for the data of a large message is asked for in the same way. Every channel is asked for, also under a token that would allow the name, so that there is one way and it is the one that the checks run. A first process, and a program with one process, make their channels as before. In this repository the change is the pin in the root `Cargo.toml`. `preck/process` gets the probe, the tests and notes in its documentation; no code of the crate changes, and none of Servo's.

**Nothing here changes what `--sandbox` is, and nothing here is a security boundary.** It takes away the first thing that stopped the engine under the token of the design ([5.7](#57-the-engine-under-the-pieces)): an empty page opens under it now. What stops a page with text is [below](#the-engine-under-the-tokens), and is item 4.

#### What the probe says

The probe of [section 4](#4-the-probe), on the code of this change, as the runner's administrator. The run as a user who is no administrator gave the same answer in every cell. The first shape and the second shape are the two of [5.3](#53-the-two-shapes); `--sandbox` is the child that is started as `--sandbox` starts a content process ([5.10](#510-what---sandbox-is-since-270)).

<!-- no_named_pipes.py: channels -->
| What the child tried, or says | `low` | `low,untrusted` | `restricted` | `restricted,untrusted` | `lockdown` | `lockdown,untrusted` | `appcontainer,profile` | `lpac,profile` | the first shape | the second shape | `--sandbox` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| started alone: make a channel as ipc-channel does (a pipe with a name, then open it) | yes | no (0x80070005) | no (0x80070005) | no (0x80070005) | no (0x80070005) | no (0x80070005) | no (0x80070005) | no (0x80070005) | no (0x80070005) | no (0x80070005) | yes |
| started by the launcher: the launcher starts the child | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes |
| started by the launcher: the start: channels that the child had made when step 2 was done | none | none | none | none | none | none | none | none | none | none | none |
| started by the launcher: make a pipe with a name | yes | no (5) | yes | no (5) | no (5) | no (5) | no (5) | no (5) | no (5) | no (5) | yes |
| started by the launcher: make a channel (the first process is asked for it) | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes | yes |
| started by the launcher: handles from the child to the first process | ok | ok | ok | ok | ok | ok | ok | ok | ok | ok | ok |
| started by the launcher: the child hears on a channel that it made | ok | ok | ok | ok | ok | ok | ok | ok | ok | ok | ok |
| started by the launcher: channels that the child made itself, each a pipe with a name, in all | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| started by the launcher: channels that the child asked the first process for, in all | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 |
<!-- no_named_pipes.py: end -->

1. **A child that the launcher started has its channels under every token.** It makes a channel, sends the first process the sending end of one together with shared memory and with bytes that need a channel of their own, and hears what the first process says on the channel that it made. Before, under every token but `low`, the rows of what the child sends and of what it hears said "none (the child cannot make them)" and "not reached" ([5.11](#what-changed-in-the-table-of-54)).
2. **The first row is why that is the change's doing and not the token's.** The same child under the same pieces, started alone, has no first process to ask, and makes its channel as `ipc-channel` does by itself. Under every token but `low` it is refused, as before. And under the token of the design the child that has its channels is itself refused a pipe with a name (the row "make a pipe with a name"): what it has, it was given.
3. **The child made no channel itself.** The fork counts, in each process, the channels that the process made by name and those that it asked for. Each child of the table made none and asked for three: the one of the row "make a channel", the one whose sending end it sends, and the one for the bytes that do not fit into one write. This is the row that shows the change under `low` and as `--sandbox`, where the token allows the name and everything else in the table would be the same without the change. The test requires it there too.
4. **When step 2 of the start was done, the child had made none and had asked for none.** This takes the place of what [5.11](#step-2-without-the-starting-token) required, that such a child cannot make a channel at all: since it can ask for one, a child that made one in order to start would start as well, and only the count shows it. Every child of the probe says it, at the moment at which its lockdown is entered; the test requires it of the child under `restricted` and of the child that does step 2 without the starting token.
5. **In an AppContainer that has a profile the child has its channels as well.** The test prints that and requires nothing of it: the design does not use an AppContainer yet ([6.7](#67-an-appcontainer-later-and-on-top)).

The test's older requirements, of the plainest piece, of the job and of the two shapes, were plain assertions, which stop the test at the first that fails and print no line that a script can read ([5.11](#broken-versions-1)). They are now printed like the others, on lines that begin `probe-requirement|` with what each is about, and the test fails at the end if there is one.

#### What a channel costs, and how many there are

Each channel that a child makes is now one request and one answer on its control pipe, where it was a pipe that the child made and opened itself. The probe times it: each child that the launcher started asks for a hundred channels, one after the other, and the first process makes a hundred itself. These are debug builds on a runner, and no benchmark; the test prints the figures and requires nothing of them.

<!-- no_named_pipes.py: cost -->
| Who ran the probe | A channel that the first process makes itself | A channel that a child asks the first process for: the least, the median and the most of the children |
| --- | --- | --- |
| the runner's administrator | 18 microseconds | 76, 79 and 93 microseconds, of 23 children |
| a user who is no administrator | 17 microseconds | 79, 82 and 111 microseconds, of 22 children |
<!-- no_named_pipes.py: end -->

In this run a channel cost every child more than it cost the first process, and less than a millisecond. As a user who is no administrator one child fewer says what it cost: the child under `low,no-win32k` does not finish as that user ([5.6](#56-as-a-user-who-is-no-administrator)), which is among the questions of item 11. The fork's own test of the same, with a child that is not locked down, prints its two figures too; they are in `results/no-named-pipes-broken.txt`.

Issue #272 asks that the channels of a content process be counted before anything is decided about a stock of ready ones. They were counted in a build of this change in which the first process notes, in a file, each request of a child for a channel ([`trial/channel_count.py`](process-lockdown-windows/trial/channel_count.py)); the build that is merged notes nothing.

<!-- no_named_pipes.py: count -->
| What was run | Content processes | Channels that one asked for: the least, the median, the most | Together |
| --- | --- | --- | --- |
| an empty page, three times, with `--sandbox` | 3 | 9, 9, 9 | 27 |
| an empty page, three times, without it | 3 | 9, 9, 9 | 27 |
| `preck-headless smoke --sandbox` | 20 | 9, 9.5, 22 | 229 |
| `preck-headless smoke` | 18 | 9, 10.5, 22 | 213 |
| an empty page, three times, with `--sandbox` under the token `lockdown` | 3 | 9, 9, 9 | 27 |
| a page with text, three times, with `--sandbox` under the token `lockdown` | 3 | 7, 7, 7 | 21 |
<!-- no_named_pipes.py: end -->

The last two rows are of the same build under the token `lockdown`, and belong to [the next part](#the-engine-under-the-tokens).

A content process asked for the same number of channels for an empty page each time, with `--sandbox` and without. In the smoke test the number differs from one content process to the next. The most that one content process asked for, at the most that a channel cost a child of the probe, comes to less than a hundredth of a second.

**So there is no stock of ready channels.** A stock would be a second way for a child to get a channel, with questions of its own: how many, when it is filled again, and what becomes of the ones that are never used, which stay open in the child. By the figures above it would save a content process less than a hundredth of a second. Should a page make channels by the thousand, one request can already ask for 64 channels, which is what a stock would be filled with.

The count is of an empty page and of the smoke test's pages, which are small. What a large page asks for was not counted.

#### The engine under the tokens

servoshell, built as the Windows check builds it since issue #269 (`.\mach build --media-stack dummy`, a debug build, SpiderMonkey with its JIT), as the runner's administrator. For each set of pieces, `servoshell --headless --multiprocess --sandbox --exit about:blank` with the pieces in `PRECK_WINDOWS_LOCKDOWN`, three times, and ten times with the variable not set; and where every one of those ended with exit code 0, `preck-headless smoke --sandbox`, whose check of the pieces reads the variable and requires the level and the policies of the pieces that it names. Under the pieces that are turned on and under `lockdown`, also a page with text from a file (`preck/headless/tests/pages/hello.html`) in place of the empty page, three times, with a limit of 60 seconds. `--exit` ends servoshell when the picture of the page has stopped changing.

<!-- no_named_pipes.py: engine -->
| The pieces | An empty page | Of those runs, with the line about a receiver | The smoke test | A page with text |
| --- | --- | --- | --- | --- |
| the pieces that are turned on (the variable not set) | exit code 0, 10 times of 10 | 2 | 9 passed, 0 failed | exit code 0, 3 times of 3 |
| `low,untrusted` | exit code 0, 3 times of 3 | 2 | 9 passed, 0 failed | not run |
| `restricted` | exit code 0, 3 times of 3 | 1 | 9 passed, 0 failed | not run |
| `lockdown` | exit code 0, 3 times of 3 | 1 | 0 passed, 9 failed | exit code 1, 3 times of 3 |
| `lockdown,untrusted` | exit code 0, 3 times of 3 | 1 | 0 passed, 9 failed | not run |
| `lockdown,untrusted,job,job-ui,policies,no-child,strict-handles` | exit code 0, 3 times of 3 | 0 | 0 passed, 9 failed | not run |
| `lockdown,untrusted,job,job-ui,policies,system-fonts,no-child,strict-handles` | exit code 0, 3 times of 3 | 0 | 0 passed, 9 failed | not run |
<!-- no_named_pipes.py: end -->

1. **Under the token of the design a content process gets past its first channel, and an empty page opens.** Before this change an empty page under `lockdown` ended with exit code 1, three times of three: the content process panicked at `components/servo/servo.rs:1578` after an error of the transport with the code `0x80070005` ([5.7](#57-the-engine-under-the-pieces)). Now it ends with exit code 0 each time, under `lockdown`, under `lockdown,untrusted` and under the first shape of [5.3](#53-the-two-shapes). How far the content process got is in the count above, which was taken under `lockdown` as well: for an empty page it asked for as many channels as it does without the token.
2. **Under `restricted` and under `low,untrusted` the smoke test passes.** Neither is the token of the design. Before, the content process could not connect under the one, and failed at its first channel under the other ([5.7](#57-the-engine-under-the-pieces)).
3. **Under `lockdown` a page with text does not load: the content process cannot load Windows' library for text.** servoshell ended with exit code 1, three times of three, and its log began each time with `assertion failed: !dwrite_dll.is_null()`, in the thread `Script#1`, at `dwrote-0.11.5\src\lib.rs:125`. That line of the crate `dwrote` follows its call `LoadLibraryW("dwrite.dll")`: the library was not loaded. It fits the probe, whose child under `lockdown` is refused a library of Windows that was not loaded yet ([5.1](#51-the-tokens)). The step kept the first 60 of the 168 lines of each log; the other 59 are a stack without names. The content process had asked for fewer channels by then than an empty page takes (the last row of the count). Under the pieces that are turned on the same page ended with exit code 0, three times of three, with nothing in the log.
4. **The smoke test under the token fails in every check**, each with "Load timed out". Its pages have text, so that fits the line above; the smoke test prints the lines of servoshell's log that hold `panicked at`, and this one does not.
5. **This is item 4 of [the work list](#7-the-work-list), and its first entry has a name now:** `dwrite.dll`, loaded after `enter`. Whether loading it before `enter` is enough, or the font files that it then reads are refused next (item 5), was not tried.
6. **The line of item 11 came again** (the third column), with the token of the design and without it: `Windows IPC ReceiverSet got notification for a receiver it doesn't know about`. The step keeps the first five lines of the log of a run that ended with 0, and the count is of those. The exit code was 0 each time.

#### A channel whose other end was in a child that has ended

With this change the first process makes both ends of every channel of a child, and since issue #271 the launcher makes both ends of a child's two first channels. A first process that kept a handle of its own to an end that it had made for a child would not see the child's end: it would go on writing into a pipe that nobody reads, or wait for a child that is gone. The review of issue #271 showed that no test would have noticed. Four kinds of test now do, each for a small message, which a pipe takes without a reader, and not only for a large one (issue #243):

- **In the fork**, in one process: the handles that come back from a request are the only ones to the channel's ends. With the receiving end dropped, a send is an error; with the sending end dropped, the receiving end says that the channel has closed.
- **In the fork**, with a real child that asks for a channel, sends one end to the first process and is killed: a small message to it is an error, and a receiving end whose sender it held says that the channel has closed.
- **In `preck/process`**, through the launcher, with a child under the test token of #91 that is killed: a small message is an error on a channel that the child asked for, and on one that the first process made itself and sent the child the receiving end of.
- **In `preck/process`**, of the launcher's own two channels: a program of Windows that ends at once is started in a child's place, with the three handles inherited. Once it has ended, the launcher can no longer write to the channel on which a child is told things, and the channel on which a child reports has closed.

Each of them fails when the handle in question is kept on purpose ([the broken versions](#broken-versions-2)).

#### Broken versions

As in [5.11](#broken-versions-1), both halves were broken on purpose ([`trial/no_named_pipes_broken.py`](process-lockdown-windows/trial/no_named_pipes_broken.py)). A broken version of the fork is run against the fork's tests of the topic, and, put under `preck/process` as a copy in the place of the pinned commit, against tests of `preck/process`.

<!-- no_named_pipes.py: broken -->
| Broken version | The tests that were run | How they ended | What failed |
| --- | --- | --- | --- |
| the fork: as it is | the fork's tests, all of them | passed | nothing |
| the fork: a child makes its channels itself, as before the topic | the fork's tests of the topic | failed | `a_channel_whose_sender_was_killed_says_that_it_closed`, `a_small_message_to_a_child_that_was_killed_is_an_error`, `cross_process_a_child_asks_for_every_channel` |
| the fork: a child makes the channel for the data of a large message itself | the fork's tests of the topic | failed | `cross_process_a_child_asks_for_every_channel` |
| the fork: the first process keeps the receiving end of a channel that it made for a child | the fork's tests of the topic | failed | `a_channel_that_was_asked_for_has_no_end_left_in_the_first_process`, `a_small_message_to_a_child_that_was_killed_is_an_error` |
| the fork: the first process keeps the sending end of a channel that it made for a child | the fork's tests of the topic | failed | `a_channel_that_was_asked_for_closes_with_its_sending_end`, `a_channel_whose_sender_was_killed_says_that_it_closed` |
| the fork: a request may ask for any number of channels | the fork's tests of the topic | failed | `too_many_channels_at_once_are_refused_and_the_child_is_still_served` |
| the fork: a kind of channel that does not exist is taken for a plain one | the fork's tests of the topic | failed | `a_kind_of_channel_that_does_not_exist_ends_the_service` |
| `preck/process` and the fork, as they are | the probe | passed | nothing |
| `preck/process` and the fork, as they are | the tests of the test token | passed | nothing |
| `preck/process` and the fork, as they are | the unit tests of `preck/process` | passed | nothing |
| the fork as it is, as a copy beside the checkout | the probe | passed | nothing |
| the fork: a child makes its channels itself, as before the topic | the probe | failed | the probe, with lines about: channels |
| the fork: a child makes the channel for the data of a large message itself | the probe | failed | the probe, with lines about: channels |
| the fork: the first process keeps the receiving end of a channel that it made for a child | the tests of the test token | failed | `a_large_message_to_a_child_that_is_killed_returns_an_error`, `a_small_message_to_a_child_that_is_killed_returns_an_error` |
| preck/process: the launcher keeps the child's receiving end of the channel on which it is told things | the unit tests of `preck/process` | failed | `once_the_child_is_started_the_launcher_holds_neither_of_its_ends` |
| preck/process: the launcher keeps the child's sending end of the channel on which it reports | the unit tests of `preck/process` | failed | `once_the_child_is_started_the_launcher_holds_neither_of_its_ends` |
| preck/process: the child makes one channel more in step 2 of the start | the probe | failed | the probe, with lines about: the start |
| preck/process: the child makes the channel of step 2 itself, as before issue #271 | the probe | failed | the probe, with lines about: the start |
| preck/process: the probe's child does step 2 with the starting token still on its thread | the probe | failed | the probe, with lines about: the start |
<!-- no_named_pipes.py: end -->

1. **With a child's channels made by the child again**, which is the fork as it was before this change, the fork's three tests that have a real child fail; each of them requires of the child's own count that it made no channel itself. The probe fails with lines about the channels and about nothing else: under every token but `low` the child that the launcher started is refused its channel, and under `low` and as `--sandbox`, where it is not refused, it says that it made two channels itself.
2. **With only the channel for a large message made by the child**, the probe fails with lines about the channels again: under `low` and as `--sandbox` the child says that it made one channel itself, and under the other tokens its answers about its handles and its counts are missing.
3. **With an end kept in the first process**, the tests of the part above fail: in the fork the two of the end in question and no other test of the topic; through the launcher, with the receiving end kept, the test of a small message, and with it the test of a large one (issue #243); and, for the launcher's own two ends, the unit test.
4. **With one channel more made in step 2 of the start**, and with the channel of step 2 made by the child as before issue #271, the probe fails with lines about the start and about nothing else: under `restricted` and without its starting token the child says that it had asked the first process for one channel when step 2 was done. So the child started all the same, which is why the count is what is required now. Before this change the second of these ended the child before it connected ([5.11](#broken-versions-1)).
5. **With the starting token left on the thread in step 2**, the probe fails with one line, about the token at that step, as in [5.11](#broken-versions-1).
6. **The copy of the fork with nothing changed** passes, which shows that putting a copy in the place of the pinned commit does not by itself change what the probe says. So do the two halves as they are.

The script reads the probe's lines that begin `probe-requirement|`, which since this change every requirement of that test prints; of the other test programs it reads which tests failed, from the list that each prints at its end. Two more broken versions of the fork are of the request itself: one that may ask for any number of channels, and one that takes a kind of channel that does not exist for a plain one. Each fails its own test of the fork and no other.

#### The runs

[`trial/no-named-pipes.yml`](process-lockdown-windows/trial/no-named-pipes.yml) is the workflow, kept as a record like the others. The tables are made by [`process-lockdown-windows/no_named_pipes.py`](process-lockdown-windows/no_named_pipes.py) from the log of run [48939398725](https://github.com/Preckster/project-sisu/actions/runs/48939398725) on commit `c17cd62541b`, which is of the pull request's branch (the run was on a scratch branch that has the workflow added as one commit on top, and differs in nothing else), in the way of [section 4](#how-the-tables-are-made): it first compares with the log what this section relies on, among it that the two users got the same answers, and writes nothing if one differs. Its results files are `results/no-named-pipes-probe.txt`, `results/no-named-pipes-broken.txt` and `results/no-named-pipes-engine.txt`, and without a log it reads those and says whether the tables of this note are the ones that they give:

```sh
python3 docs/design/process-lockdown-windows/no_named_pipes.py
```

The run before it, [48935272682](https://github.com/Preckster/project-sisu/actions/runs/48935272682) on commit `06db31db85b`, pinned the fork's commit as it was before its description was written, `c3394dd`, which holds the same files. Its lines of the probe and of the broken versions are the same as this run's, apart from the times. So are the engine's exit codes, what the smoke test came to, and the counts for an empty page and for a page with text. What differed is which runs of an empty page had the line about a receiver, and how many channels single content processes of the smoke test asked for: the most was 24 there.

The tables of the sections before this one are left as they are: they are of the runs of their own issues, on the code as it was then.

#### What this does not show

- **That a content process is locked down.** `--sandbox` is the seven pieces of [5.10](#510-what---sandbox-is-since-270), as before; the tokens above are named by the environment variable, for these runs.
- **A page with content under the token of the design.** An empty page opens; a page with text does not. (Since issue #943 it does: [5.14](#514-text-and-fonts-since-943).)
- **The engine as a user who is no administrator.** The probe was run as both users; the engine, in these runs, as the administrator only. The Windows check runs the smoke test under `--sandbox` as both ([5.10](#510-what---sandbox-is-since-270)).
- **How many channels a large page asks for,** and what a channel costs in a release build.
- **A child of a child.** It was not tried, and the fork's code does not think of it. Under `--sandbox` a content process can start no process ([5.10](#510-what---sandbox-is-since-270)).
- **What a content process may ask for.** The first process makes whatever channel a child asks for, and nothing limits how many. That the first process checks what a content process asks of it is item 11 of [process-split.md, section 6](process-split.md#6-the-steps-as-proposed-issues), and is not optional.

### 5.13 A desktop, no privileges and a list of handles (#944)

Items 7, 9 and 10 of [the work list](#7-the-work-list) are done, and the questions of item 11 are answered as far as the machines we have can answer them.

**What was built.**

- **The piece `desktop`** (`preck/process/src/windows_desktop.rs`). The first process makes one desktop for all its content processes, named `preck-content-<its process number>-<a random part>`, as Chromium's sandbox does [1], and names it in `STARTUPINFO.lpDesktop` when it makes a child. The desktop gets the list of who may open it of the first process's desktop, and a low label. The random part is there because `CreateDesktopW` opens a desktop that exists already under the name asked for, and leaves who may open it as it was: with a name that could be guessed, another program could have made the desktop first. The functions of the window system are looked up by name, so that no program loads `user32.dll` for using the crate. The piece is part of `--sandbox` and of both shapes of [section 6](#6-the-design). A child that has the window system loaded asks Windows which desktop its thread is on, and does not enter on another one. A child without it is on no desktop yet and is not asked. The first process does not ask from outside.
- **No privileges.** Every token that the lockdown makes, the starting token and `low` included, is made with each privilege of the first process's token named to be deleted. `DISABLE_MAX_PRIVILEGE` alone would leave `SeChangeNotifyPrivilege` [4]. The first process reads the child's token and the starting token on the first thread, the child reads its own, and any privilege stops the start. The token of an AppContainer is made by Windows and is not changed.
- **The written list of handles** (`THE_HANDLES_OF_A_CONTENT_PROCESS` in `preck/process/test-support/windows_handle_list.rs`). The test starts the probe's child under `--sandbox` and under both shapes, lets it enter and start, and asks `ntdll.dll` for every handle that it then holds, with the type and the name of each object (`preck/process/test-support/windows_handles.rs`; these questions are not in Windows' documented interface and are asked by the test only). A handle that no entry covers fails the test. There is no process, thread or token on the list. A type and a name do not tell one object from another with no name, so the test also asks of each handle whether it is an object that the first process holds too (`CompareObjectHandles`), and fails on one unless it is one of the two directories of Windows that every process opens; of each of those directories a child may hold one handle and no more. The child's standard output and standard error are pipes that the launcher makes for it (issue #936), and are not shared. A process can close a handle after it was listed and before it was copied, so where a copy fails the handles are listed again: one whose number is gone, or is now of another type or access, is left out. A handle that cannot be copied cannot be asked about; on the list that is `EtwRegistration` only. Windows gives no name for the pipes of standard output and standard error, so the test counts the files that cannot be named and fails on more than two. A second test shows that a handle which may be inherited, and is not on the launcher's list of handles to inherit, does not reach the child. A third test (`a_socket_of_the_first_process_is_not_inherited`) makes three sockets of the first process inheritable: a program that Rust's `Command::spawn` starts gets all three, and a content process under `--sandbox` has to get none.

**What Windows answered**, on Windows 11 (build 26200, `windows-11-arm`), Windows Server 2025 (build 26100) and Windows Server 2022:

| | Without the piece (`low`) | With it (`low,desktop`, `--sandbox`) |
| --- | --- | --- |
| The desktop of the child's thread | `Default`, the user's | `preck-content-<pid>`, before the name had a random part |
| Post a message to a window of the first process, which takes it from a lower level | works | refused (error 1400, no such window) |

Under `--sandbox` the job's limits on the window system (`job-ui`) refuse this message with or without the desktop: under `low,job,job-ui` it is refused from `Default` as well (the second table).

Every child that the launcher started under a token that the lockdown makes held 0 privileges, seen from outside, and so did the starting token, seen from the child. Under the two shapes of section 6 the child cannot load the window system's library after `enter`, so there the desktop is not observed by the child.

**The way back to the user's desktop.** After `enter` the child opens `Default` (`OpenDesktopW`), moves a new thread there (`SetThreadDesktop`) and posts the same message from it. On Windows Server 2022:

| | `low` | `low,desktop` | `low,job,job-ui` | `--sandbox` |
| --- | --- | --- | --- | --- |
| Move a thread to `Default` | works | works | works | works |
| Post the message from there | works | works | refused (error 1400) | refused (error 1400) |

So the desktop alone does not keep a `low` child from the user's desktop, and the token does not either. Under `--sandbox` it is the job's limits on the window system (`job-ui`) that refuse the message; the thread still gets there. The test requires that the message works under `low` and is refused under `--sandbox`.

**Broken versions.** Each row is the tests of `preck-process` on a version with one thing taken out ([`trial/desktop_and_handles.py`](process-lockdown-windows/trial/desktop_and_handles.py), a record; it ran on Windows Server 2022).

The code that this job ran was from before the two entries of Windows Server 2022 were on the written list, and the job put the output of the tests in a file (see below). So the test of the list of handles failed there on the unchanged code too, and it is named in a row only where the broken version added to what it reported. The names are from the list of failures that the test program prints at its end.

| Broken version | Tests that failed because of it |
| --- | --- |
| The child is not told which desktop | `a_child_on_the_wrong_desktop_does_not_enter`, `what_a_child_can_still_do_under_each_piece` |
| `desktop` is not turned on by `--sandbox` | `what_a_child_can_still_do_under_each_piece` |
| The child does not ask which desktop it is on | `a_child_on_the_wrong_desktop_does_not_enter` |
| The token of `low` keeps its privileges | `a_child_on_the_wrong_desktop_does_not_enter`, `a_handle_that_is_not_on_the_list_is_not_inherited`, `every_handle_of_a_content_process_is_on_the_written_list` (the child did not start), `what_a_child_can_still_do_under_each_piece` |
| The token of `low` keeps its privileges, and nothing asks | `what_a_child_can_still_do_under_each_piece` |
| No token loses a privilege | `a_child_on_the_wrong_desktop_does_not_enter`, `a_handle_that_is_not_on_the_list_is_not_inherited`, `every_handle_of_a_content_process_is_on_the_written_list` (the child did not start), `what_a_child_can_still_do_under_each_piece` |
| No token loses a privilege, and nothing asks | `what_a_child_can_still_do_under_each_piece` |
| The starting token keeps its privileges | `every_handle_of_a_content_process_is_on_the_written_list` (the child did not start), `what_a_child_can_still_do_under_each_piece` |
| The starting token keeps its privileges, and nothing asks | `what_a_child_can_still_do_under_each_piece` |
| No list of handles is given to Windows | `a_handle_that_is_not_on_the_list_is_not_inherited`, `every_handle_of_a_content_process_is_on_the_written_list` (`\Device\Null`) |
| One handle of the first process more is inherited | `every_handle_of_a_content_process_is_on_the_written_list` (a process handle) |

Five more, of [`trial/leaked_pipe.py`](process-lockdown-windows/trial/leaked_pipe.py), a record too. It ran on Windows Server 2022 (run 51535478862), on the code before #936 gave each child pipes of its own, with the random part in the desktop's name, the list that looks at the object and the limit of one handle for each directory, where the tests passed unchanged.

| Broken version | Tests that failed because of it |
| --- | --- |
| The content process inherits the write end of one more pipe | `every_handle_of_a_content_process_is_on_the_written_list` (3 files that cannot be named) |
| The content process inherits one more event of the first process, with no name | `every_handle_of_a_content_process_is_on_the_written_list` (an object of the first process) |
| `--sandbox` without `job-ui` | `what_a_child_can_still_do_under_each_piece` (the message from the user's desktop works) |
| The first process keeps a copy of the end of the control pipe that it puts into the child | `every_handle_of_a_content_process_is_on_the_written_list` (an object of the first process), `what_a_child_can_still_do_under_each_piece` (a child that Windows ended was not seen to end within 60 seconds) |
| The content process inherits a copy of the first process's handle of the directory of the session's names | `every_handle_of_a_content_process_is_on_the_written_list` (2 handles of the directory) |

One more, on Windows Server 2022 (run 51554188035): where the launcher keeps a copy of the end of the child's output pipe that the child writes to, `every_handle_of_a_content_process_is_on_the_written_list` fails under all three descriptions (an object of the first process).

**The open questions of item 11.**

- **`low,no-win32k` as a user who is no administrator** ([5.6](#56-as-a-user-who-is-no-administrator)): the child does not finish because the program that it starts in that attempt, `cmd.exe`, does not come up. In a run on Windows Server 2022 that listed the processes and windows while the probe was silent, `cmd.exe` stood with one thread as a child of the probe's child, started alone and by the launcher alike, and Windows showed a box titled "cmd.exe - Application Error". The probe's child waits for a program that waits for that box. Why `cmd.exe` fails as this user and not as the administrator was not found out. No shape of the design lets a content process start a program.
- **Turning `microsoft-only` on from inside** ([6.5](#65-the-policies)): it can. A PowerShell process on Windows Server 2022 loaded an unsigned library, turned the policy on for itself (`SetProcessMitigationPolicy`), and was then refused another one with error 577. It was not tried in a content process or with servoshell, so whether everything that a content process needs is loaded by the end of `enter` is still open.
- **The job's limits on the window system on other versions** ([5.2](#52-the-other-pieces)): they hold. The child reads all eight (`0xff`) on Windows 11 and on Windows Server 2025, as on 2022.
- **The line about a receiver that the set does not know** ([5.7](#57-the-engine-under-the-pieces)): it did not come in this run. servoshell, built from this change on Windows Server 2022, opened an empty page thirty times with `--sandbox` and thirty times without: all sixty runs ended with exit code 0, none printed the line, none panicked. Why it came before is not known, and no run here shows that it cannot come again.
- **Strict handle checks** ([5.10](#510-what---sandbox-is-since-270)): the policy is already turned on in the form that ends the process. Windows ends a child that asks about, or waits for, a number that is no handle, and not one that closes it, on Windows 11, Server 2025 and Server 2022 alike.
- **The probe on Windows 11** ran, on GitHub's arm machine. Windows 10: see below.

**What this does not show.**

- **Windows 10.** GitHub has no machine with it. It is looked at by hand before the lockdown is offered, along with the other things that are tried by hand (#814); the steps are written in issue #944.
- **The list of handles as a user who is no administrator.** The Windows checks run the test as the administrator. The one run as another user was of the code before the two entries of Windows Server 2022 were added and before #936: what the list did not cover there were those two entries, and the two files that the output of that run was in.
- **Which events and semaphores with no name a child holds.** The list cannot tell one from another, so one more of the child's own would pass, and so would one of a third process. One of the first process fails the test.
- **The handles of servoshell's content process.** The list was of the probe's child only. Issue #945 compares servoshell's too ([5.15](#515-what---sandbox-is-since-945)).
- **servoshell under the `lockdown` token with a desktop.** The smoke test of the Windows check runs with `desktop` as part of `--sandbox`, which is the token at low integrity.
- **What the desktop does not separate.** The clipboard and the atom table belong to the window station, which the children share with the user; what keeps a child from them is its job (`job-ui`). The same holds for the user's desktop: a `low` child can move a thread back to it, and `job-ui` is what then keeps it from the windows of other processes there. Whatever else a thread on `Default` can do was not tried. The content processes share one desktop with each other. The desktop has the list of who may open it of the user's desktop and a low label, so every process of the user's logon session can open it, one at low integrity too.

### 5.14 Text and fonts since #943

Items 4 and 5 of the [work list](#7-the-work-list), as far as text needs them. This changes none of the pieces of `--sandbox`; the first shape of [5.3](#53-the-two-shapes) was still named by the environment variable, until issue #945.

#### What changed

- **DirectWrite is loaded before `enter`.** A process that draws text (content and worker processes, not media processes; `ChildKind::needs_fonts`, issue #1183) calls `fonts::load_before_lockdown` before it locks itself down. It makes DirectWrite's factory and registers the loader for fonts made from bytes, which loads `dwrite.dll` while the process still may.
- **A system font is made from bytes.** The process asks the first process for the file's bytes, as on Linux since #93, and makes the face from them ([process-fonts.md, 4](process-fonts.md#4-windows)). It no longer asks DirectWrite for the system's fonts by name, which opens the font's file and reads the registry. A font whose bytes do not come is not made.
- **This is so for everybody on Windows**, not only under `--sandbox`: in the browser of one process, too, each system font file in use is read whole into memory and kept until the browser ends.
- **A font that cannot be opened is left out.** The first process makes each face of a family when it lists it. A face that DirectWrite cannot make, for example because its file is gone or may not be read, is not listed, and its bytes are not sent.
- **A font whose file is taken away after it was listed** (issue #1183), for example because it is uninstalled while the browser runs: if its bytes were not read yet, they are not sent, a line goes into the log and the text is drawn in the next font. If they were read, `Paint` is given those bytes in place of the file's path. This holds on every system.
- **The index of a face is part of the font's name** (`LocalFontIdentifier::face_index`). The first process finds it when it lists the fonts, so a content process does not ask DirectWrite for it.

#### How it is shown

- The smoke test under `--sandbox` loads each of its six pages of text twice, with the pieces that are turned on and under the first shape. The text and the picture must be the same to the byte, the page's own rules must hold under the shape, and every content process of the second run must be at untrusted integrity (`preck-headless smoke --sandbox`, checks "drawn the same under the first shape of the token"). The first shape holds the piece `desktop` (issue #1183). One page, `scripts.html`, needs fallback fonts for other scripts, a large CJK font and a colour emoji.
- Unit tests of `servo-fonts` on Windows: a font is made from the bytes that the service sends, under a family name that no installed font has; a font whose bytes are not sent is not looked up by name, though it is installed; and "Cambria Math", the second face of `cambria.ttc`, is made from that face, through the real system font service. One more, with a font collection of the test's own and a maker of faces that fails: such a face is left out and gives no bytes. The failure is the test's: DirectWrite still made the faces of a font whose file had been deleted, so no test reaches the check of DirectWrite's answer itself (`create_face`).
- `components/fonts/tests/font_file_gone.rs`, on Linux, with the real system font service: a font file is taken away between listing and use, with one process and with several. On Windows, `windows_unreadable_font.rs` takes a file away and requires that there is no handle of it for `Paint`.

#### What this does not show

- **Pages beyond the smoke test's.** Its pages hold a line each of a few scripts and one emoji. Which font drew each line is not checked: the check is that the picture is the same with the shape and without it. So it does not show that the emoji is drawn, or drawn in colour. In a run of the checks on Windows the picture had 246 yellow pixels under the shape, and it was the same picture without it: far too few for the large emoji in colour, either way.
- **That nothing else is loaded or opened later.** Media and WebGL are skipped on Windows by the smoke test. The rest of item 4 stands for what these pages do not reach.
- **What it costs in memory.** The first process holds every font file that it has sent ([process-fonts.md, 2.1](process-fonts.md#21-the-message-and-the-service)). Not measured on Windows.

### 5.15 The switch (#945)

Items 8 and 12 of the [work list](#7-the-work-list). `--sandbox` on Windows is now the shape of [section 6](#6-the-design): `lockdown,untrusted,job,job-ui,policies,no-win32k,system-fonts,no-child,strict-handles,desktop`, and `no-new-code` as well when the engine makes no machine code at run time (the feature `engine-makes-machine-code` of `preck-process`, which Servo's `js_jit` turns on). This replaces what 5.10, 5.13 and 5.14 say `--sandbox` is.

#### A program without the window system

`no-win32k` needs a content process that does not load `user32.dll`. There is no second program: `servoshell` and `preck-shell` are linked so that Windows loads the window system's libraries only at the first call into them (the linker's `/DELAYLOAD`). A content process makes no such call, so it does not load them. The list is `preck/process/window_system_libraries.txt`, and both build scripts read it. One program cannot differ from itself in the features of its engine, and a download holds no second one.

The price is that nothing in the program's import table shows what a content process loads. So the smoke test asks Windows, from outside, which libraries each content process has loaded, and fails on `user32.dll`. A library that is added later and brings the window system with it is found there, or stops the content process from starting, since Windows refuses the calls.

#### What it holds

- A content process can open nothing by name: no file, no key of the registry, no other process, the first process included, and no pipe or event.
- It cannot load another library from a file (shown with `version.dll`; the libraries that Windows keeps mapped for every process, in `\KnownDlls`, have not been tried), start a program, or call into the window system, in the user's part of it or the kernel's.
- It cannot reach the network with Windows' sockets, which do not start under the token. That is what was observed, not a rule of its own ([5.1](#51-the-tokens)).
- It holds no privilege.

`--sandbox` on Windows puts the shape of section 6 on every content process. The first process reads back from Windows the token, the policies and the job before the child runs, and ends it if one is missing. This section says what it holds and what it does not. It is not a security boundary until the first process checks every message (G7) and the audit of section 8 has been done.

#### What it does not hold

- **A handle that is already open.** The token does not stop its use. The handles of `servoshell`'s content processes are compared with a list (below), at two moments of one run, and the list does not tell one object with no name from another: a section of memory with no name passes, also one that the first process holds too. Nor does it tell one `rust-ipc-*` channel from another: a sending end that this process should not have would pass. Which ones it holds is left to the work on the gates ([F53 of process-broker.md](process-broker.md#6-what-is-left), issue #1566).
- **It has not been audited** ([section 8](#8-the-audit)), and what may be said of it until then is unchanged.
- **The messages.** A content process can open nothing and can still ask the first process for everything that the engine's channels carry. The first process does not yet check all of it (gap G7, item 11 of [process-split.md](process-split.md#6-the-steps-as-proposed-issues)).
- **An engine that writes machine code** (SpiderMonkey's JIT) may make new machine code, so a fault in it can be turned into code of an attacker's choice inside the process.
- **The network** has no rule of its own; an AppContainer would be one ([6.7](#67-an-appcontainer-later-and-on-top)).
- **What runs before `enter`** runs with the starting token. No page has sent anything then.
- **Windows 10** has not been tried.
- **The window**, `preck-shell`, has `--sandbox` too, which implies `--multiprocess` and locks down the content processes only (issue #1171). It is off by default. The checks run its self-check and its page tests under it.

#### How it is shown

- `preck-headless smoke --sandbox` in the Windows check, also as a user who is no administrator: every content process at untrusted integrity, with the policies reported as on, without `user32.dll`; every page holds; six pages of text are drawn the same, to the byte, as without `--sandbox` (this takes the place of the comparison of 5.14, between `--sandbox` and the first shape).
- `smoke --sandbox` also asks for every handle of each content process of `servoshell`, after it has drawn a page and again after a navigation to a page with a frame of another site, and compares them with the written list of [5.13](#513-a-desktop-no-privileges-and-a-list-of-handles-944). Besides that list such a process may hold threads of its own, mutants and sections with no name, and `WaitCompletionPacket`s that cannot be copied. With `servoshell` it may share the engine's channels (the pipes named `rust-ipc-*`) and sections with no name. It may also hold, shared or not, the opened end of a pipe whose other end is closed: Windows gives no name for it, and nothing new can come through it.
- Since issue #1566 the list says more. Each entry has the highest access that a handle may have. A channel that a content process shares, with `servoshell` or with another content process, is its sending end: the end that opened the pipe. A section, shared or not, is memory only, with no file and no program behind it (`NtQuerySection`). The frame of another site is in a content process that was not there before the navigation, or the check fails. Content processes are also compared with each other by the same rules; after the navigation at least two of them must have been. Where something looks wrongly shared, the handles are listed once more, because a channel end can be on its way while the two processes are listed: what is shared counts in the second listing, and everything else that either listing has wrong counts. The log of the run has every handle of each listing of a content process: type, name, access, shared or not, which end of a pipe, whether a section is memory only. The rules are tested one by one in `preck/process/tests/windows_handle_rules.rs`.
- The Windows check runs the page tests of `preck-shell` with the pages in content processes twice: without the lockdown and under it.
- The probe requires of its child under `--sandbox` what it requires of the shape, and that no value of `PRECK_WINDOWS_LOCKDOWN` changes what `--sandbox` asks for.

## 6. The design

### 6.1 The token

**The `lockdown` token**: the user and every group but the logon session for denying only, the null identifier as the only entry of the second list, low integrity when the process is made. It is Chromium's "most restrictive token" [1], and in the probe it is the only token under which the child could open nothing with a name at all ([5.1](#51-the-tokens)).

- `low` is not enough: a child under it can open the user's other programs with the right to end them, read the user's files, and open another content process.
- `restricted` is a token for a program that has to start by itself. It leaves the registry and the files of Windows readable and other programs endable, and the transport does not work under it either, so it buys nothing over `lockdown` with a starting token.
- An AppContainer is [6.7](#67-an-appcontainer-later-and-on-top).

### 6.2 The starting token

As [3.4](#34-the-starting-token): a second token on the first thread, with the access of the first process at low integrity, read back from the thread before it runs, and given up in `enter` before the child is sent anything. Two rules come with it, and both are for the work list and the audit: everything that a content process needs to open or load is opened or loaded before `enter`; and no handle that was opened under the starting token is left open that the process is not meant to keep.

### 6.3 The integrity level

The token is at low integrity before the process is made ([5.8](#58-a-token-that-is-lowered-from-outside)), and the child lowers itself to untrusted in `enter`, as Chromium's renderer and Firefox's content process do [1][3]. Chromium calls the level "a bit redundant with the other measures"; it is kept for the same reason, as a second line that costs nothing.

### 6.4 The job

A job of its own for each content process, nested in the job of #87: one process at most, no dialogue on a crash, and every limit on the window system that the job has. The limits are in the design while a content process can still load the window system's library ([5.7](#57-the-engine-under-the-pieces)); with `no-win32k` they have nothing left to limit, and stay as a second line. The handle of the job is closed once the child runs; the job and its limits last as long as the child does. How the job is asked about is in [6.8](#68-a-piece-that-is-not-there-stops-the-start).

### 6.5 The policies

| Policy | When | Why then |
| --- | --- | --- |
| Images always moved, randomisation from the bottom up and with high entropy, the heap ends the process when it is corrupt, no extension points, no images from other machines or with a low label (`policies`) | Now | The engine's smoke test passes under them ([5.7](#57-the-engine-under-the-pieces)) |
| No child processes (`no-child`) | Now | The same. It is a second line behind the job's limit of one process; Chromium has both, "given that Job levels can be broken out of" [1] |
| Strict handle checks (`strict-handles`) | Now | The same |
| The system's fonts only (`system-fonts`) | Now | The smoke test passes under it too, by itself and together with the others. What it protects is the font code of the window system, which a content process should not reach at all |
| The ban on new machine code (`no-new-code`) | When the content process holds no SpiderMonkey | [6.6](#66-the-ban-on-new-machine-code) |
| No Win32k calls (`no-win32k`) | When the program that is a content process does not link the window system | servoshell.exe as a content process ended with `0xC0000142` under it |
| Microsoft-signed images only (`microsoft-only`) | Not as it is | Given when the process is made, it stops the program's own libraries (`0xC0000428`). A process can turn it on from inside ([5.13](#513-a-desktop-no-privileges-and-a-list-of-handles-944)); it was not tried with servoshell, once everything is loaded |

All of them but strict handle checks are given when the process is made, so that there is no moment at which the process runs without them, and the child cannot be the one that forgets to set them.

### 6.6 The ban on new machine code

`ProhibitDynamicCode`, given when the process is made (`PROCESS_CREATION_MITIGATION_POLICY_PROHIBIT_DYNAMIC_CODE_ALWAYS_ON` [11]), and not the value beside it that allows a thread to opt out. "When turned on, the process cannot generate dynamic code or modify existing executable code" [8]. In the probe, memory that is writable and executable at once, and writable memory made executable, were both refused with error 1655, and Windows reported the policy as on ([5.2](#52-the-other-pieces)). It is the Windows half of [boa-swap.md, 4.8](boa-swap.md) and of the Linux lockdown's `PR_SET_MDWE`.

An engine that writes machine code as it runs cannot run under it: servoshell with SpiderMonkey's JIT ended before it had started ([5.7](#57-the-engine-under-the-pieces)). So whether it is on is decided where the build knows its engine, by the feature that decides it on Linux: `preck-process`'s `engine-makes-machine-code`, which Servo's `js_jit` turns on. Without the feature, the ban is part of the shape. The switch of issue #945 wired the feature to the shape ([5.15](#515-the-switch-945)).

### 6.7 An AppContainer, later and on top

An AppContainer is not the first layer, for three reasons from the probe: it needs a profile for each container, which is state in the user's registry and on the disk that has to be made and removed ([5.5](#55-an-appcontainer)); it leaves more readable than the `lockdown` token does, and the plain one could listen on a port ([5.1](#51-the-tokens)); and neither the launcher nor the engine can start a child in one today. Chromium does not use it instead of the token either: it "takes the existing restricted token and adds the Low Box attributes, without granting any Capabilities, so as to gain the additional protection of no network access" [1].

That is what it is kept for: a later layer on the `lockdown` token, for a rule about the network that does not rest on a side effect, and for an identity of its own for each content process. It needs the profile's life to be designed, the program's folder to be readable by the container, and the pipes to be where a container's pipes may be.

### 6.8 A piece that is not there stops the start

What is put on is then read back from Windows, in the first process before the child runs and in the child before it is sent anything ([3.2](#32-the-order)): the kind of token, the integrity level, each policy but one, the job, and the starting token on the thread. The job is asked about in two ways, because "is the process in a job" is true of every child ([3.2](#32-the-order)). The first process asks with the handle of the job that it made: whether the child is in that job, and whether its two sets of limits are the ones that were set. The child, which holds no handle of its job, reads the limits of the innermost job that it is in, and they have to be those of a child's own job. Something that Windows does not report fails the start with its name, and the child is ended. Three things are set with a call whose failure stops the start, and are not asked about afterwards: the policy of the heap, the AppContainer's profile, and the list of handles that is inherited. A description that cannot be read starts nothing. There is no mode that is meant to let a child run under less than was asked for. Whether a piece can be lost without a question noticing is what the broken versions of [section 4](#4-the-probe) try, and what the audit asks (question 7 of [section 8](#8-the-audit)).

### 6.9 Where this differs from the reference design

Each of these is a decision for the audit to judge, and none is hidden in the code.

| Chromium's sandbox [1] | Here | Why, and what follows |
| --- | --- | --- |
| The most restrictive token has no privileges | The same since issue #944: every privilege is named to be deleted, because `DISABLE_MAX_PRIVILEGE` "Disables all privileges in the new token except the SeChangeNotifyPrivilege privilege" [4] | [5.13](#513-a-desktop-no-privileges-and-a-list-of-handles-944) |
| A desktop of its own for the targets, and Microsoft's advice that "applications that use restricted tokens should run the restricted application on desktops other than the default desktop" [4] | The same since issue #944: one desktop for all content processes, in the user's window station | [5.13](#513-a-desktop-no-privileges-and-a-list-of-handles-944). The desktop alone does not keep a `low` child from the user's desktop, and the token does not either; under `--sandbox` the thread still reaches the user's desktop, and `job-ui` keeps it from the windows of other processes there. Chromium can also make a window station of its own; we do not |
| The broker intercepts some calls of the target and answers them by policy | Nothing is intercepted. What a content process may ask for goes through the engine's own channels | Chromium says of its interception that it "does not provide security; it is designed to provide compatibility" [1]. We own the engine's code and change it instead |
| Renderers get the Low Box attributes on top of the token | Not yet | [6.7](#67-an-appcontainer-later-and-on-top) |
| Loading unsigned code is disabled, "pre-startup" for renderers | Not possible as it is: the one policy of this kind that was tried, `microsoft-only`, stops servoshell's own libraries when it is given as the process is made; turning it on from inside was not tried with servoshell | [6.5](#65-the-policies) |
| Control flow guard, compiled into the programs | Not looked at | It is a matter of how the programs are built, not of the lockdown. Item 13 |
| "Windows" as the versions that Chromium supports | One version was run | [5.9](#59-what-the-probe-does-not-show) |

## 7. The work list

In order. Each item ends with what shows that it is done. Items 1 to 3 are issues #270, #271 and #272; the others are not filed as issues yet.

1. **Turn on what the engine already runs under.** *Done in issue #270: [5.10](#510-what---sandbox-is-since-270).* `--sandbox` on Windows becomes `low,job,job-ui,policies,system-fonts,no-child,strict-handles` in place of the test token; the engine was run under exactly that ([5.7](#57-the-engine-under-the-pieces)). *Shown by:* the smoke test of the Windows check passes under it, also as a user who is no administrator, which the engine has not been run as.
2. **No pipe by name in a content process: the start.** *Done in issue #271: [5.11](#511-the-start-since-271).* The launcher makes the channel that the child makes in step 2 of the start, and the child inherits it with its other two handles. *Shown by:* the launcher starts the probe's child under `restricted`, and under `lockdown` without a starting token on the thread at that step.
3. **No pipe by name in a content process: every channel after that.** *Done in issue #272: [5.12](#512-a-childs-channels-since-272).* A content process asks the first process for a channel, on the control pipe that it has since #91, and gets both ends put into it. Count first how many channels a content process makes while the smoke test runs, because each becomes a round trip; if that is too many, the first process hands a child a stock of ready channels ahead of need. Running many channels over one pipe, as Chromium's transport does, is the larger change and is not proposed. *Shown by:* the probe's row "make a channel as ipc-channel does" says yes under both shapes, and servoshell under `lockdown` passes `servo.rs:1578`. *As it was shown:* the row that says yes under both shapes is a new one, "make a channel (the first process is asked for it)", of the child that the launcher started; the old row is of the child that is started alone, which has no first process to ask, and it still says no there, which is what shows that it is not the token that changed. servoshell under `lockdown` opens an empty page with exit code 0. The count was taken first, and there is no stock.
4. **Everything is loaded before `enter`.** With item 3 done, servoshell runs further under `lockdown` and stops at the first library or file that it reaches for afterwards. (Issue #272 found the first: with a page that has text the content process cannot load `dwrite.dll`, Windows' library for text, and servoshell ends with exit code 1; an empty page opens. [5.12](#the-engine-under-the-tokens).) Each is either loaded before `enter` or not needed in a content process. *Shown by:* an empty page opens under the first shape of [5.3](#53-the-two-shapes). (Since issue #272 an empty page opens under the first shape with nothing of this item done, so that does not show it. A page with text that gets past the load of `dwrite.dll` does.) *`dwrite.dll` is done in issue #943: [5.14](#514-text-and-fonts-since-943). The item stands for what the smoke test's pages do not reach.*
5. **Fonts from the first process on Windows** (gap G4, the Windows half of #93): under the `lockdown` token a content process can open no font file and no registry. *Done in issue #943: [5.14](#514-text-and-fonts-since-943).* *Shown by:* the smoke test's pages of text render under the first shape.
6. **No media library in a content process on Windows** (gap G6, #94). `docs/checks.md` names two libraries beside servoshell.exe that import `OpenProcess`, `gio-2.0-0.dll` and `libwinpthread-1.dll`, which come with GStreamer, and leaves them to this issue. Under the `lockdown` token the call is refused whoever makes it ([5.1](#51-the-tokens)); the libraries go when the media library leaves the content process. (Since issue #269 a published Windows build has no GStreamer, so neither library is beside the program in it; a build made with GStreamer for local testing still has both, and this item still stands for the day media comes back.) *Shown by:* the import check, extended to the libraries that a content process loads.
7. **A desktop of its own**, while a content process can still reach the window system. *Shown by:* a row of the probe that sends a message to a window of the first process. *Done in issue #944: [5.13](#513-a-desktop-no-privileges-and-a-list-of-handles-944).*
8. **A program for content processes that does not link the window system** (gap G14), so that `no-win32k` can be given. *Done in issue #945, with delayed loading in place of a second program: [5.15](#515-the-switch-945).* *Shown by:* a check of the program's import table like the one for `OpenProcess`, and an empty page under the second shape.
9. **No privilege in the token**, and none in the starting token. *Shown by:* a row of the probe that reads the privileges of both from outside. *Done in issue #944: [5.13](#513-a-desktop-no-privileges-and-a-list-of-handles-944).*
10. **A list of every handle that a content process holds after `enter`**, compared with a written list by a test, because of what Chromium says about a leaked handle ([3.4](#34-the-starting-token)). *Done in issue #944, for the probe's child: [5.13](#513-a-desktop-no-privileges-and-a-list-of-handles-944).*
11. **The questions that the probe left open** (*answered in issue #944 as far as the machines we have allow, Windows 10 not among them: [5.13](#513-a-desktop-no-privileges-and-a-list-of-handles-944)*): why the child under `low,no-win32k` does not finish as a user who is no administrator ([5.6](#56-as-a-user-who-is-no-administrator)); whether `microsoft-only` can be turned on from inside ([6.5](#65-the-policies)); the job's limits on the window system on other versions of Windows ([5.2](#52-the-other-pieces)); the line about a receiver that the transport's set does not know, which came in 11 of 33, 1 of 43 and 8 of 43 runs of an empty page in three runs of the engine, under the test token too ([5.7](#57-the-engine-under-the-pieces)), and, as issue #270 found, in 7 of 30 runs without `--sandbox`, and once with an exit code that was not 0 ([5.10](#510-what---sandbox-is-since-270)); why strict handle checks do not end a child that closes a handle that is not one ([5.10](#510-what---sandbox-is-since-270)); the probe on Windows 10 and 11.
12. **The switch.** *Done in issue #945: [5.15](#515-the-switch-945).* `--sandbox` on Windows is the shape, chosen by the build's engine ([6.6](#66-the-ban-on-new-machine-code)); the environment variable goes; the smoke test runs under the shape in the Windows check, and its own check of a content process's level, which requires low (`0x1000`) today (`preck/headless/src/smoke.rs`), follows the shape.
13. **How the programs are built**: control flow guard and the other protections that are a matter of the compiler and the linker.
14. **An AppContainer on top** ([6.7](#67-an-appcontainer-later-and-on-top)).

Item 11 of [process-split.md, section 6](process-split.md#6-the-steps-as-proposed-issues) (the first process checks what a content process asks for, gap G7) is not on this list and is not optional: a content process that can open nothing can still ask for everything.

## 8. The audit

**What the roadmap says.** "The sandbox needs an independent security audit before the browser is described publicly as security-first." And, of review: "Before a public release: an independent human security audit. Fable 5.2 writes most of the code, so this is the outside check."

**Who is independent.** A person or a firm that wrote none of this code and none of this note, that is not one of the project's agents, and that has broken or reviewed a Windows sandbox before. The second review that the roadmap asks for on security-critical code is done by another session of the model that wrote the code; it is a review, and it is not this audit. **Choosing the auditor and paying for the audit is the owner's decision**, and it is the one thing in this plan that nobody else can do.

**When.** Not before there is something to audit, and not after the first public word.

| Before the audit starts | Why |
| --- | --- |
| Items 1 to 12 of [the work list](#7-the-work-list) are done: `--sandbox` on Windows is the shape, and the smoke test passes under it in the Windows check | An audit of pieces that the engine cannot run under is an audit of the probe's child |
| The first process checks what a content process asks for (gap G7; item 11 of process-split.md), with its table of every kind of message that crosses the boundary | "A sandbox that looks finished" is risk R8 of process-split.md: the token is half of the boundary, and the messages are the other half |
| The probe has run on every version of Windows that a release supports, as a user who is no administrator | [5.9](#59-what-the-probe-does-not-show) |
| A page that says what the lockdown promises and what it does not (the threat model) | An auditor checks a claim. This note is a design, not a claim |

**What the auditor is given.** The threat model; this note and its results; the source of `preck/process`, of the Windows half of our fork of `ipc-channel`, and of the content process's start in the engine; the probe, its output for the build that is audited, and the broken versions that it was run against ([section 4](#4-the-probe)); the table of messages; the list of handles of item 10; and a build with its instructions.

**What the audit has to answer.**

1. Can a content process read, change or end anything of the user: files, the registry, other processes, windows, the clipboard, the network, devices; by name, by a handle that it holds, or through a service of the system (COM, RPC, ALPC)?
2. What runs under the starting token, what does it open, and can anything be made to run there that a page controls?
3. Which handles does a content process hold after `enter`, and what can it do with each?
4. Can a content process get the first process to do for it what it may not do itself: through the transport (the tickets of #91, a message that is not what it says), or through a message that is not checked?
5. Can it leave its job, start a process, or reach the window system?
6. Can any policy be taken off from inside, and can new machine code be had in a way that the ban does not see?
7. Does every piece that cannot be put on stop the start, on every path?
8. Is each difference from the reference design ([6.9](#69-where-this-differs-from-the-reference-design)) acceptable?
9. What of this depends on the version of Windows?

**The media process** (issue #2764) is a line of its own: a process that decodes a page's media, with its lockdown and what it is sent and sends ([the media process on Windows](process-broker/2764-media-process-windows.md#the-audit)). A lockdown for Windows' own decoders, if one is built, allows more than a content process's and is asked about by itself.

**What comes of it.** A written report, with each finding and how serious it is. Each finding becomes an issue. Nothing is said in public until the serious ones are fixed and the auditor has looked at the fixes. The report, or a summary that the auditor agrees to, is published with the claim.

**What may be said until then.** What the README says now: "There is no working sandbox, and there has been no security audit." The pieces are "pieces of the Windows lockdown" and `--sandbox` is "a test lockdown". No document, help text, release note or text in the browser says of a content process that it is sandboxed, and none calls the browser security-first. This holds for the pull requests of the work list too, each of which is security-critical code and gets the roadmap's second review.

**Afterwards.** The audit is of a build. A change to the token, to the transport's Windows half, to what the first process checks, or an engine that writes machine code, is a reason to ask the auditor again. Each later platform needs its own.

## 9. What this does not do

| Not done | Why |
| --- | --- |
| Change what `--sandbox` does | Not with this note: the engine could not run under the proposed token then ([5.7](#57-the-engine-under-the-pieces)). Issue #270 ([5.10](#510-what---sandbox-is-since-270)) and then issue #945 ([5.15](#515-the-switch-945)) have since done it |
| Fix the transport | It is the largest item of the work list and a change to our fork of `ipc-channel`; this note is what says that it is needed, and why |
| A desktop of its own, no privileges, a list of handles | Items 7, 9 and 10 |
| Run the engine as a user who is no administrator, or on Windows 10 or 11 | The runner has one version of Windows; the engine's run takes most of an hour. Item 1 and item 11. (Issue #270 ran it as such a user: [5.10](#510-what---sandbox-is-since-270).) |
| Time anything | [5.9](#59-what-the-probe-does-not-show) |
| The audit | [Section 8](#8-the-audit) plans it |
| macOS and other systems | "Each later platform needs its own lockdown layer" (the roadmap) |

## 10. Risks

1. **It looks finished and is not.** There is a type called `WindowsLockdown`, a table full of `no`, and a test that passes. Since issue #945 the engine runs under it with `--sandbox`, which is still a test lockdown and not a security boundary: none of it has been audited, and the first process does not check every message ([5.15](#515-the-switch-945)). The first paragraph of this note, the module's documentation and the README say so; [section 8](#8-the-audit) says what may be said.
2. **The starting token.** For the length of the program's start-up code, the first thread of a content process has the access of the first process at low integrity. Nothing from a page has reached the process then ([3.2](#32-the-order)), but a handle that is opened there and left open is open for good. Item 10 and question 2 of the audit.
3. **The transport's change is large and touches every channel.** Every channel that a content process makes becomes a request to the first process. How many there are is not known. Item 3 counts them first.
4. **We make the process ourselves.** `windows_create.rs` and `command_line.rs` replace what Rust's library did, for a locked-down child: the command line's quoting, the environment, the handles. A mistake there is ours. The quoting has tests that take the line apart again; an argument that cannot be written is an error and not a guess. One thing there is known and not dealt with: the copies of a child's pipes for its standard output and standard error are inheritable for the length of the call that makes it. A program that another thread of the first process starts in that moment with Rust's `Command` inherits them as well, as it would the two handles of #91 ([decision record 0004](../decisions/0004-windows-transport.md)). It could write lines under that child's mark, and keeps the pipe open after the child has ended; it belongs with item 10 of the work list.
5. **One version of Windows, and an administrator's machine.** The second run as a plain user gave the same answers but for one child ([5.6](#56-as-a-user-who-is-no-administrator)). A person's Windows 11 with other security software on it was not tried.
6. **A page of Microsoft's and the runner disagreed** about the job's limits on the window system in a nested job ([5.2](#52-the-other-pieces)). Where the call fails, the start fails; it does not go on without the limits.
7. **A profile that is left behind.** With `profile`, a first process that is killed leaves the entry and the folder of each container. The pieces are for trying; a design that uses an AppContainer has to clean up at the next start.
8. **A question that says nothing.** The first version of the probe required that a child be "in a job", which is true of every child, and it passed without the child's own job ([3.2](#32-the-order)). A reviewer found that by leaving the call out; the test did not. The questions about the job were rewritten, and ten broken versions now fail ([section 4](#4-the-probe)). Other requirements of the probe may be as empty, and only breaking the code shows it. The audit should break more.
9. **The probe writes to the clipboard, on a runner only.** So that a child that may read the clipboard can say so, the test puts a word there, where the environment says that it runs in the automated checks. On a person's own machine it leaves the clipboard alone, and the row then tells an allowed child from a refused one by the error code only.

## 11. Servo files that change

None. `servoshell --sandbox` reaches the pieces through `preck_process::lockdown_for_this_system`, which it called already.

What changes is ours: `preck/process/` (the fourth part of the hook, `ChildProcess`, the pieces, the making of a process, the command line, the probe and its child), `etc/ci/openprocess_allowed.txt` (the probe's child tries `OpenProcess`, as the child of #91's tests does; it is a test program and never a content process), and `docs/`, with the script that makes the tables of this note.

## Sources

Read on 11 December 2026.

1. The Chromium Authors. "Sandbox". <https://chromium.googlesource.com/chromium/src/+/main/docs/design/sandbox.md>
2. The Chromium Authors. "Sandbox FAQ". <https://chromium.googlesource.com/chromium/src/+/main/docs/design/sandbox_faq.md>
3. Mozilla. "Security/Sandbox", the table of content levels on Windows. <https://wiki.mozilla.org/Security/Sandbox>
4. Microsoft. "Restricted Tokens". <https://learn.microsoft.com/en-us/windows/win32/secauthz/restricted-tokens>; "CreateRestrictedToken function". <https://learn.microsoft.com/en-us/windows/win32/api/securitybaseapi/nf-securitybaseapi-createrestrictedtoken>
5. Microsoft. "AppContainer Isolation". <https://learn.microsoft.com/en-us/windows/win32/secauthz/appcontainer-isolation>
6. Microsoft. "Mandatory Integrity Control". <https://learn.microsoft.com/en-us/windows/win32/secauthz/mandatory-integrity-control>
7. Microsoft. "JOBOBJECT_BASIC_UI_RESTRICTIONS structure". <https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-jobobject_basic_ui_restrictions>; "Nested Jobs". <https://learn.microsoft.com/en-us/windows/win32/procthread/nested-jobs>; "JOBOBJECT_BASIC_LIMIT_INFORMATION structure". <https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-jobobject_basic_limit_information>; "QueryInformationJobObject function". <https://learn.microsoft.com/en-us/windows/win32/api/jobapi2/nf-jobapi2-queryinformationjobobject>
8. Microsoft. "SetProcessMitigationPolicy function". <https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-setprocessmitigationpolicy>; "PROCESS_MITIGATION_DYNAMIC_CODE_POLICY structure". <https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-process_mitigation_dynamic_code_policy>
9. Microsoft. "CreateNamedPipeA function". <https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-createnamedpipea>
10. Microsoft. "ImpersonateLoggedOnUser function". <https://learn.microsoft.com/en-us/windows/win32/api/securitybaseapi/nf-securitybaseapi-impersonateloggedonuser>; "SetThreadToken function". <https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-setthreadtoken>
11. Microsoft. "UpdateProcThreadAttribute function". <https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-updateprocthreadattribute>; "CreateProcessAsUserW function". <https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-createprocessasuserw>
12. The library of Rust 1.99.1, `library/std/src/os/windows/process.rs`: `#[unstable(feature = "windows_process_extensions_raw_attribute", issue = "114854")]` on `spawn_with_attributes` and on `ProcThreadAttributeList`.
