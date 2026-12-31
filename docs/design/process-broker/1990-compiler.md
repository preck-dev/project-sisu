<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Check 68: the WebAssembly compilers of a content process (#1990)

Part of [The first process checks what a content process asks for](../process-broker.md).

A content process may not start a program, so it asks the first process for a compiler of each WebAssembly module: one process that compiles one module and ends. The first process starts it, gives the asker its ends of two channels and keeps neither, and holds its wall time. The module and the compiled code never pass through the first process.

**What the first process lets through.**

- At most two compiles of one process that run or wait. A third is answered with no compiler.
- The first process names the asker itself, and says whose turn its compiles are (its share, #2070). A `Stop` ends a compile only if its sender has one with that number.
- That the asker is gone is said by the first process only, when the last sender of the channel is gone; it ends what the asker still had.

Two compilers run at once in the whole browser. A share is given a second only while no other share waits for its first, and however many of its compiles wait, another share comes before the second of them.

**A share** (#2070) is a window that the person opened, with its frames and workers and every window that its pages open, in whatever process, also over several steps and after the first is closed. Without it a page would have a turn for each window that it opened in another process. The constellation keeps it for each web view. A shared or service worker manager begins in the share of the tab that it was started for. Once a page connects to a shared worker, or asks for a service worker job or match, in a tab whose own page is of the manager's site, its compiles move to that tab's share; a tab that the person opened takes it over from one that a page opened, never the other way round while that one shows a page of the site. A tab that has been closed, or shows another site, gives way to the next such claim of a tab that the person opened, or, if a page had opened it, of any tab of the site. The limit of two compiles is still each process's: the others of a share wait, none is refused.

**Threads of a compiler** (#2124). On Linux the compiler can start none: its filter refuses it (the first process's count, with a limit of one, looks there too). On Windows the limit is 16 threads, and the first process holds it by counting them every 100 ms: it ends a compiler that has more. Windows itself has no such limit. The limits of the compiler's job are on processes (one), memory and processor time, and no mitigation policy (`SetProcessMitigationPolicy`) refuses a new thread.

| Against a compiler that was taken over | |
| --- | --- |
| Threads that stay, more than 16 | Ended at the next look. |
| A count that the first process cannot read | **Not held** while that lasts: the compiler goes on, and the log says so once for each compiler. The job and the wall time still hold. |
| Threads that end before the next look | **Not held** by the count. The job bounds the memory that the process commits, such as a thread's stack and environment block (TEB), and not what the kernel holds for each thread (its kernel stack and thread object): between two looks only the interval of the count bounds that. The wall time ends the compiler. |
| Another process | Held by Windows: the job allows one. |
| Committed memory, and processor time of all threads in the process's own code | Held by Windows: the job. |
| Processor time that the system spends for it, as in making threads | Not in the job's processor time. The wall time ends it. |

**What it does not do.** A manager that only frames of other sites use, or whose site's own tab only gets its fetches answered by the service worker, keeps the share that it has. The share moves only at such a connection, job or match: a manager whose tab has left goes on in that share until such a connection, job or match comes from another tab of its site that may take it over, also while other tabs of the site that used it before stay open. A window that a page opened never takes over from a tab that the person opened. A person's tab that stays on the manager's site holds the share, whatever its other tabs do. A compile that already waits keeps the share that it was asked in. With the process split off the share of #2070 does not apply: a compile waits in turn by window, also by each window that a page opened. The pages then run in the first process, and a compiler gives limits on time and memory but no isolation.
