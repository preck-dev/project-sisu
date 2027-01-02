// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The system call allow list on Linux (issues #460 and #937): the common base of every
//! lockdown, and the short list that each kind of process has on top of it.
//!
//! What is not listed is refused. A call with a number above [`NEWEST_CALL`] is answered with
//! `ENOSYS`, so that a C library that is newer than the list falls back to an older call.
//!
//! Each entry says who needs it. An entry that nobody can name a user for does not belong here.
//! The calls of content processes are measured with `etc/ci/lockdown_calls.sh`
//! (`docs/design/process-lockdown-linux.md`, section 2.8).

use std::collections::BTreeMap;

use libc::{c_int, c_long};
use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule, sock_filter,
};

use crate::linux;

/// The highest system call number that was there when the list was last read against the
/// kernel's table: `file_setattr`, of Linux 6.17.
pub(crate) const NEWEST_CALL: u32 = 469;

/// The calls, by number, and the conditions on their arguments under which each is let through.
/// An empty list of conditions lets every call of the number through.
pub(crate) type Rules = BTreeMap<i64, Vec<SeccompRule>>;

/// The system calls of the common base that are allowed whatever their arguments.
fn common_calls() -> Vec<c_long> {
    // Only x86-64 adds to the list below.
    #[cfg_attr(not(target_arch = "x86_64"), allow(unused_mut))]
    let mut calls = vec![
        // Rust's standard library, glibc and the engines: reading what may be read, and writing
        // to descriptors that there are (the log, the channels).
        libc::SYS_read,
        libc::SYS_readv,
        libc::SYS_pread64,
        libc::SYS_preadv,
        libc::SYS_write,
        libc::SYS_writev,
        libc::SYS_lseek,
        libc::SYS_close,
        // `ipc-channel` and Rust's standard library: descriptors that came with a message.
        libc::SYS_close_range,
        libc::SYS_dup,
        libc::SYS_dup3,
        // Rust's standard library, glibc and `jiff`: what a file or a directory is. These
        // change nothing; the rule over paths holds what they see.
        libc::SYS_fstat,
        libc::SYS_newfstatat,
        libc::SYS_statx,
        libc::SYS_statfs,
        libc::SYS_fstatfs,
        libc::SYS_faccessat,
        libc::SYS_faccessat2,
        libc::SYS_readlinkat,
        libc::SYS_getdents64,
        libc::SYS_getcwd,
        libc::SYS_fadvise64,
        // glibc's `malloc`, SpiderMonkey's garbage collector and thread stacks (`mmap`,
        // `mprotect` and `memfd_create` have rules of their own).
        libc::SYS_brk,
        libc::SYS_munmap,
        libc::SYS_mremap,
        libc::SYS_madvise,
        // `ipc-channel`: the size of the shared memory that it makes.
        libc::SYS_ftruncate,
        // SpiderMonkey and `crossbeam`: a memory barrier across the process's threads.
        libc::SYS_membarrier,
        // glibc's threads, locks and Rust's standard library: threads and waiting.
        libc::SYS_futex,
        libc::SYS_set_robust_list,
        libc::SYS_set_tid_address,
        libc::SYS_rseq,
        libc::SYS_sched_yield,
        libc::SYS_sched_getaffinity,
        libc::SYS_sched_getparam,
        libc::SYS_sched_getscheduler,
        libc::SYS_sched_get_priority_max,
        libc::SYS_sched_get_priority_min,
        libc::SYS_exit,
        libc::SYS_exit_group,
        libc::SYS_nanosleep,
        libc::SYS_clock_nanosleep,
        libc::SYS_clock_gettime,
        libc::SYS_clock_getres,
        libc::SYS_gettimeofday,
        // `ipc-channel`'s router, `tokio` and the standard library: waiting for descriptors.
        libc::SYS_ppoll,
        libc::SYS_pselect6,
        libc::SYS_epoll_create1,
        libc::SYS_epoll_ctl,
        libc::SYS_epoll_pwait,
        libc::SYS_epoll_pwait2,
        libc::SYS_eventfd2,
        libc::SYS_pipe2,
        libc::SYS_timerfd_create,
        libc::SYS_timerfd_settime,
        libc::SYS_timerfd_gettime,
        // Rust's standard library, SpiderMonkey's Wasm traps, the background hang monitor and
        // the lockdown's own handler: signals (`tgkill` has a rule of its own).
        libc::SYS_rt_sigaction,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigreturn,
        libc::SYS_rt_sigtimedwait,
        libc::SYS_sigaltstack,
        libc::SYS_restart_syscall,
        // glibc, Rust's standard library, `getrandom` and SpiderMonkey: what the process is
        // and what the machine has.
        libc::SYS_getpid,
        libc::SYS_getppid,
        libc::SYS_gettid,
        libc::SYS_getuid,
        libc::SYS_geteuid,
        libc::SYS_getgid,
        libc::SYS_getegid,
        libc::SYS_uname,
        libc::SYS_sysinfo,
        libc::SYS_getrandom,
        libc::SYS_getrusage,
        libc::SYS_getcpu,
        // `ipc-channel`: sockets that there are (none can be made or connected; `socketpair`,
        // the calls that send and receive and `getsockopt` have rules of their own).
        libc::SYS_shutdown,
        libc::SYS_getsockname,
        libc::SYS_getpeername,
        // glibc's `pthread_create`. Which `clone` is let through is for the filter of
        // [`threads_only`] or [`no_new_threads`] to say; `clone3` is answered with `ENOSYS`
        // by a filter of its own, and is listed because a trap would win over that answer.
        libc::SYS_clone,
        libc::SYS_clone3,
    ];
    // The older calls that x86-64 still has and aarch64 never had, for the same users.
    #[cfg(target_arch = "x86_64")]
    calls.extend([
        libc::SYS_stat,
        libc::SYS_lstat,
        libc::SYS_access,
        libc::SYS_readlink,
        libc::SYS_getdents,
        libc::SYS_dup2,
        libc::SYS_poll,
        libc::SYS_select,
        libc::SYS_epoll_create,
        libc::SYS_epoll_wait,
        libc::SYS_pipe,
        libc::SYS_time,
    ]);
    calls
}

/// A condition on argument `argument`: its bits under `mask` are `value`.
pub(crate) fn masked(argument: u8, mask: u64, value: u64) -> std::io::Result<SeccompCondition> {
    SeccompCondition::new(
        argument,
        SeccompCmpArgLen::Dword,
        SeccompCmpOp::MaskedEq(mask),
        value,
    )
    .map_err(linux::invalid)
}

pub(crate) fn equals(argument: u8, value: u64) -> std::io::Result<SeccompCondition> {
    SeccompCondition::new(argument, SeccompCmpArgLen::Dword, SeccompCmpOp::Eq, value)
        .map_err(linux::invalid)
}

pub(crate) fn rule(conditions: Vec<SeccompCondition>) -> std::io::Result<SeccompRule> {
    SeccompRule::new(conditions).map_err(linux::invalid)
}

fn one_of(argument: u8, values: &[u64]) -> std::io::Result<Vec<SeccompRule>> {
    values
        .iter()
        .map(|&value| rule(vec![equals(argument, value)?]))
        .collect()
}

/// The bits of `openat`'s flags that write, create or truncate.
pub(crate) const WRITING_FLAGS: u64 =
    (libc::O_ACCMODE | libc::O_CREAT | libc::O_TRUNC | (libc::O_TMPFILE & !libc::O_DIRECTORY))
        as u64;

/// The flags of `clone` that make a new namespace.
pub(crate) const NAMESPACE_FLAGS: [c_int; 7] = [
    libc::CLONE_NEWNS,
    libc::CLONE_NEWCGROUP,
    libc::CLONE_NEWUTS,
    libc::CLONE_NEWIPC,
    libc::CLONE_NEWUSER,
    libc::CLONE_NEWPID,
    libc::CLONE_NEWNET,
];

/// `open` and `openat` to read; the rule over paths says what. No flag that writes, creates or
/// truncates. `openat2` is answered with an error by a filter of its own, which wins over this
/// one: the C library falls back to `openat`, whose flags the filter can read.
fn open_to_read(rules: &mut Rules) -> std::io::Result<()> {
    rules.insert(
        libc::SYS_openat,
        vec![rule(vec![masked(2, WRITING_FLAGS, 0)?])?],
    );
    #[cfg(target_arch = "x86_64")]
    rules.insert(
        libc::SYS_open,
        vec![rule(vec![masked(1, WRITING_FLAGS, 0)?])?],
    );
    rules.insert(libc::SYS_openat2, Vec::new());
    Ok(())
}

/// The common base: each call that every locked-down process may make, with the conditions on
/// its arguments. It holds no way to open a file: each kind adds its own. To be called in the
/// process that the filter is for, whose number is in it.
///
/// Not in it, among others: `kill` and `tkill`, `unshare`, `setns`, `fallocate`, `connect`,
/// `bind`, `listen`, `accept`, `socket`, `execve`, `ptrace`, `io_uring_setup`, and every call
/// that changes a file by its name or its metadata.
///
/// A kernel that does not know `MFD_NOEXEC_SEAL` (before Linux 6.3, `knows_noexec_seal`) gets
/// `memfd_create` without it too.
fn common_rules(knows_noexec_seal: bool) -> std::io::Result<Rules> {
    let mut rules: Rules = common_calls()
        .into_iter()
        .map(|call| (call, Vec::new()))
        .collect();
    // SAFETY: `getpid` takes no arguments.
    let own = unsafe { libc::getpid() } as u64;

    // Never writable and executable at once (`malloc`, thread stacks, the JIT's two states).
    rules.insert(
        libc::SYS_mprotect,
        vec![
            rule(vec![masked(2, libc::PROT_WRITE as u64, 0)?])?,
            rule(vec![masked(2, libc::PROT_EXEC as u64, 0)?])?,
        ],
    );
    // `ipc-channel`'s shared memory: a file in memory that cannot be made a program. The flag
    // does not keep it from being mapped as code; the rule for `mmap` keeps `mmap` from that.
    rules.insert(
        libc::SYS_memfd_create,
        vec![rule(vec![masked(
            1,
            (libc::MFD_NOEXEC_SEAL | libc::MFD_EXEC) as u64,
            libc::MFD_NOEXEC_SEAL as u64,
        )?])?],
    );
    // `ipc-channel` asks again without the flag where the kernel does not know it.
    if !knows_noexec_seal && let Some(memory) = rules.get_mut(&libc::SYS_memfd_create) {
        memory.push(rule(vec![masked(
            1,
            (libc::MFD_NOEXEC_SEAL | libc::MFD_EXEC) as u64,
            0,
        )?])?);
    }
    // `ipc-channel`: sending and receiving on those sockets, never out-of-band data. Each call
    // is given with the place of its flags.
    for (call, flags) in [
        (libc::SYS_sendto, 3),
        (libc::SYS_sendmsg, 2),
        (libc::SYS_sendmmsg, 3),
        (libc::SYS_recvfrom, 3),
        (libc::SYS_recvmsg, 2),
        (libc::SYS_recvmmsg, 3),
    ] {
        rules.insert(
            call,
            vec![rule(vec![masked(flags, libc::MSG_OOB as u64, 0)?])?],
        );
    }
    // `ipc-channel`: the size of a socket's send buffer, and no other option. No option is
    // set.
    rules.insert(
        libc::SYS_getsockopt,
        vec![rule(vec![
            equals(1, libc::SOL_SOCKET as u64)?,
            equals(2, libc::SO_SNDBUF as u64)?,
        ])?],
    );
    // `ipc-channel`: a connected pair, of the two types that cannot be sent to another address.
    let mut pairs = Vec::new();
    for socket_type in [libc::SOCK_STREAM, libc::SOCK_SEQPACKET] {
        pairs.push(rule(vec![
            equals(0, libc::AF_UNIX as u64)?,
            masked(1, 0xf, socket_type as u64)?,
        ])?);
    }
    rules.insert(libc::SYS_socketpair, pairs);
    // Rust's standard library and `ipc-channel`: flags of descriptors, and the seals of shared
    // memory.
    rules.insert(
        libc::SYS_fcntl,
        one_of(
            1,
            &[
                libc::F_DUPFD as u64,
                libc::F_GETFD as u64,
                libc::F_SETFD as u64,
                libc::F_GETFL as u64,
                libc::F_SETFL as u64,
                libc::F_DUPFD_CLOEXEC as u64,
                libc::F_ADD_SEALS as u64,
                libc::F_GET_SEALS as u64,
            ],
        )?,
    );
    // The short list of `ioctl`s: non-blocking and close-on-exec flags and the bytes that wait
    // (Rust's standard library and `tokio`), and "is this a terminal" (glibc, loggers).
    rules.insert(
        libc::SYS_ioctl,
        one_of(
            1,
            &[libc::FIONBIO, libc::FIONREAD, libc::FIOCLEX, libc::TCGETS],
        )?,
    );
    // The names of threads (Rust's standard library) and of mappings (glibc).
    rules.insert(
        libc::SYS_prctl,
        one_of(
            0,
            &[
                libc::PR_SET_NAME as u64,
                libc::PR_GET_NAME as u64,
                libc::PR_SET_VMA as u64,
            ],
        )?,
    );
    // Its own threads (`abort`, the hang monitor's sampler) and its own memory (the lockdown's
    // handler), and no other process's.
    for call in [libc::SYS_tgkill, libc::SYS_process_vm_readv] {
        rules.insert(call, vec![rule(vec![equals(0, own)?])?]);
    }
    // glibc and Rust's standard library read their own limits (thread stacks, descriptors).
    rules.insert(
        libc::SYS_prlimit64,
        vec![
            rule(vec![equals(0, 0)?, reads_a_limit()?])?,
            rule(vec![equals(0, own)?, reads_a_limit()?])?,
        ],
    );

    Ok(rules)
}

/// `prlimit64` with no new limit.
fn reads_a_limit() -> std::io::Result<SeccompCondition> {
    SeccompCondition::new(2, SeccompCmpArgLen::Qword, SeccompCmpOp::Eq, 0).map_err(linux::invalid)
}

/// The list of a media process: the common base, and opening what the rule over paths leaves it,
/// to read.
pub(crate) fn media_rules() -> std::io::Result<Rules> {
    // Asked here, before the filter is on.
    media_rules_for(kernel_knows_noexec_seal())
}

/// [`media_rules`] for a kernel that knows `MFD_NOEXEC_SEAL`, or does not.
fn media_rules_for(knows_noexec_seal: bool) -> std::io::Result<Rules> {
    let mut rules = common_rules(knows_noexec_seal)?;
    // GStreamer loads its registry and its tables.
    open_to_read(&mut rules)?;
    // No new mapping is executable, whatever it maps: a file in memory that the process wrote,
    // or was sent, would otherwise be code of its own making, which the ban on new machine code
    // does not see.
    rules.insert(
        libc::SYS_mmap,
        vec![rule(vec![masked(2, libc::PROT_EXEC as u64, 0)?])?],
    );
    Ok(rules)
}

/// The list of a compiler process (issue #1990): the common base, which opens no file, and
/// memory that is never mapped as code, nor made code once it is mapped.
pub(crate) fn compiler_rules() -> std::io::Result<Rules> {
    let mut rules = common_rules(kernel_knows_noexec_seal())?;
    // The base lets memory that is not writable be made executable. A compiler has no use for
    // that, and a kernel before Linux 6.3 has no ban on new machine code to refuse it.
    rules.insert(
        libc::SYS_mprotect,
        vec![rule(vec![masked(2, libc::PROT_EXEC as u64, 0)?])?],
    );
    rules.insert(
        libc::SYS_mmap,
        vec![rule(vec![masked(2, libc::PROT_EXEC as u64, 0)?])?],
    );
    Ok(rules)
}

/// The list of a content or worker process: the common base, and
///
/// * `open` and `openat` to read, of what the rule over paths leaves it (issue #938);
/// * where the engine makes machine code (SpiderMonkey's JIT), memory of no file that is mapped
///   executable and not writable;
/// * what Servo itself asks for: a higher limit on its own descriptors, and its threads pinned
///   to the larger cores.
pub(crate) fn content_rules(makes_machine_code: bool) -> std::io::Result<Rules> {
    // Asked here, before the filter is on.
    content_rules_for(makes_machine_code, kernel_knows_noexec_seal())
}

/// Whether `memfd_create` takes `MFD_NOEXEC_SEAL` here: a kernel before Linux 6.3 answers it
/// with `EINVAL`.
fn kernel_knows_noexec_seal() -> bool {
    // SAFETY: a NUL-terminated name and flags.
    let made =
        unsafe { libc::memfd_create(c"probe".as_ptr(), libc::MFD_CLOEXEC | libc::MFD_NOEXEC_SEAL) };
    if made < 0 {
        return std::io::Error::last_os_error().raw_os_error() != Some(libc::EINVAL);
    }
    // SAFETY: the descriptor that was just made, which nothing else holds.
    unsafe { libc::close(made) };
    true
}

/// [`content_rules`] for a kernel that knows `MFD_NOEXEC_SEAL`, or does not.
#[expect(clippy::fn_params_excessive_bools)]
fn content_rules_for(makes_machine_code: bool, knows_noexec_seal: bool) -> std::io::Result<Rules> {
    let mut rules = common_rules(knows_noexec_seal)?;
    // The files that describe the machine (`linux::readable_paths`).
    open_to_read(&mut rules)?;

    let mut mappings = vec![rule(vec![masked(2, libc::PROT_EXEC as u64, 0)?])?];
    if makes_machine_code {
        // SpiderMonkey reserves the memory for its JIT's code this way. `mmap` never maps a
        // file as code, also not one in memory. One that is mapped to read and then made
        // executable with `mprotect` is code all the same: only the ban on new machine code
        // stops that, and such an engine runs without it.
        mappings.push(rule(vec![
            masked(2, libc::PROT_WRITE as u64, 0)?,
            masked(3, libc::MAP_ANONYMOUS as u64, libc::MAP_ANONYMOUS as u64)?,
        ])?);
    }
    rules.insert(libc::SYS_mmap, mappings);

    // `raise_file_handle_limit` in `components/script/engine/init.rs`. The hard limit cannot be
    // raised without a capability, which the process does not have.
    let descriptors = equals(1, libc::RLIMIT_NOFILE as u64)?;
    if let Some(limits) = rules.get_mut(&libc::SYS_prlimit64) {
        limits.push(rule(vec![equals(0, 0)?, descriptors])?);
    }
    // `pin_thread_to_medium_or_large_cpus` in `components/shared/base/threadboost.rs`, on a
    // machine with small and large cores.
    rules.insert(
        libc::SYS_sched_setaffinity,
        vec![rule(vec![equals(0, 0)?])?],
    );
    Ok(rules)
}

/// A thread, not a process and not a namespace: any other `clone` is answered with `EPERM`. It is
/// not trapped, and so not logged: the C library blocks every signal while it starts a program
/// (`posix_spawn`), and a trap would then end the process.
pub(crate) fn threads_only() -> std::io::Result<BpfProgram> {
    let mut not_a_thread = vec![rule(vec![masked(0, libc::CLONE_THREAD as u64, 0)?])?];
    for namespace in NAMESPACE_FLAGS {
        not_a_thread.push(rule(vec![masked(0, namespace as u64, namespace as u64)?])?);
    }
    SeccompFilter::new(
        BTreeMap::from([(libc::SYS_clone, not_a_thread)]),
        SeccompAction::Allow,
        SeccompAction::Errno(libc::EPERM as u32),
        linux::ARCHITECTURE,
    )
    .map_err(linux::invalid)?
    .try_into()
    .map_err(linux::invalid)
}

/// No new thread and no new process, for the compiler, which runs on the one thread that it has:
/// every `clone` is answered with `EPERM` (and `clone3`, as everywhere, with `ENOSYS`).
pub(crate) fn no_new_threads() -> std::io::Result<BpfProgram> {
    SeccompFilter::new(
        BTreeMap::from([(libc::SYS_clone, Vec::new())]),
        SeccompAction::Allow,
        SeccompAction::Errno(libc::EPERM as u32),
        linux::ARCHITECTURE,
    )
    .map_err(linux::invalid)?
    .try_into()
    .map_err(linux::invalid)
}

/// The filter of a list: what is on it is let through, a number above [`NEWEST_CALL`] is answered
/// with `ENOSYS`, and everything else is trapped, so that the handler can say what was asked for.
///
/// Both answers are in one program: of two filters the kernel takes the stricter answer, and a
/// trap is stricter than an error.
pub(crate) fn filter(rules: Rules) -> std::io::Result<BpfProgram> {
    let listed: BpfProgram = SeccompFilter::new(
        rules,
        SeccompAction::Trap,
        SeccompAction::Allow,
        linux::ARCHITECTURE,
    )
    .map_err(linux::invalid)?
    .try_into()
    .map_err(linux::invalid)?;

    let step = |code: u32, jt, jf, k| sock_filter {
        code: code as u16,
        jt,
        jf,
        k,
    };
    let jump_if_above = libc::BPF_JMP | libc::BPF_JGT | libc::BPF_K;
    let jump_if_at_least = libc::BPF_JMP | libc::BPF_JGE | libc::BPF_K;
    let mut program = vec![
        // The number is the first field of what the filter is given (`struct seccomp_data`).
        step(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, 0),
        step(jump_if_above, 0, 2, NEWEST_CALL),
        // A call of the x32 interface of x86-64 has bit 30 set. It is no newer call: it goes on
        // to the list, which does not hold it.
        step(jump_if_at_least, 1, 0, 0x4000_0000),
        step(
            libc::BPF_RET | libc::BPF_K,
            0,
            0,
            libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32,
        ),
    ];
    program.extend(listed);
    Ok(program)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use seccompiler::{BpfProgram, SeccompAction, SeccompFilter, apply_filter};

    use super::{Rules, compiler_rules, content_rules_for, media_rules_for};
    use crate::linux;

    /// Whether `rules` let through `memfd_create` with `flags`, as the kernel reads them: in a
    /// thread of its own, under a filter that answers what matches with `EPERM`.
    fn lets_memory_be_made(rules: &Rules, flags: libc::c_uint) -> bool {
        let filter: BpfProgram = SeccompFilter::new(
            BTreeMap::from([(
                libc::SYS_memfd_create,
                rules[&libc::SYS_memfd_create].clone(),
            )]),
            SeccompAction::Allow,
            SeccompAction::Errno(libc::EPERM as u32),
            linux::ARCHITECTURE,
        )
        .unwrap()
        .try_into()
        .unwrap();
        std::thread::spawn(move || {
            apply_filter(&filter).unwrap();
            // SAFETY: a NUL-terminated name and flags.
            let made = unsafe { libc::memfd_create(c"probe".as_ptr(), flags) };
            let refused = std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
            if made >= 0 {
                // SAFETY: the descriptor that was just made.
                unsafe { libc::close(made) };
            }
            made < 0 && refused
        })
        .join()
        .unwrap()
    }

    #[test]
    fn memory_without_the_seal_is_listed_only_for_a_kernel_that_has_none() {
        for (new, old) in [
            (
                content_rules_for(false, true).unwrap(),
                content_rules_for(false, false).unwrap(),
            ),
            (
                media_rules_for(true).unwrap(),
                media_rules_for(false).unwrap(),
            ),
        ] {
            for rules in [&new, &old] {
                assert!(lets_memory_be_made(rules, libc::MFD_NOEXEC_SEAL));
                assert!(!lets_memory_be_made(rules, libc::MFD_EXEC));
            }
            assert!(!lets_memory_be_made(&new, 0));
            assert!(lets_memory_be_made(&old, libc::MFD_CLOEXEC));
        }
    }

    /// Whether `rules` let a page of memory be made `protection`, asked as above.
    fn lets_memory_be_protected(rules: &Rules, protection: libc::c_int) -> bool {
        let filter: BpfProgram = SeccompFilter::new(
            BTreeMap::from([(libc::SYS_mprotect, rules[&libc::SYS_mprotect].clone())]),
            SeccompAction::Allow,
            SeccompAction::Errno(libc::EPERM as u32),
            linux::ARCHITECTURE,
        )
        .unwrap()
        .try_into()
        .unwrap();
        std::thread::spawn(move || {
            // SAFETY: a new mapping of one page, which nothing else holds.
            let page = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    4096,
                    libc::PROT_READ,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                    -1,
                    0,
                )
            };
            assert_ne!(page, libc::MAP_FAILED);
            apply_filter(&filter).unwrap();
            // SAFETY: the page that was just mapped, which is not read or written.
            let done = unsafe { libc::mprotect(page, 4096, protection) };
            let refused = std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
            // SAFETY: as above.
            unsafe { libc::munmap(page, 4096) };
            done < 0 && refused
        })
        .join()
        .unwrap()
    }

    #[test]
    fn a_compiler_makes_no_memory_executable() {
        let rules = compiler_rules().unwrap();
        assert!(lets_memory_be_protected(&rules, libc::PROT_READ));
        assert!(lets_memory_be_protected(
            &rules,
            libc::PROT_READ | libc::PROT_WRITE
        ));
        assert!(!lets_memory_be_protected(
            &rules,
            libc::PROT_READ | libc::PROT_EXEC
        ));
    }
}
