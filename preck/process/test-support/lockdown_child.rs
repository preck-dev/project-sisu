// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The child of `tests/linux_lockdown.rs`: it enters the Linux test lockdown, then does what the
//! payload says (open a file, make sockets, start a program, ask for new machine code) and
//! reports what each call returned. On a system with no Linux lockdown it does nothing: the test
//! that starts it does not exist there.

mod lockdown_probe;

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod linux {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixStream};
    use std::os::unix::process::CommandExt;
    use std::process::exit;

    use preck_process::{
        CONTENT_PROCESS_ARGUMENT, ChildKind, LinuxLockdown, Lockdown, PathRule, enter_with,
        hold_content_paths_only,
    };

    use crate::lockdown_probe::{
        FORBID_VARIABLE, Look, NO_LANDLOCK, RULE_VARIABLE, Reach, SOUND_VARIABLE, THREAD_VARIABLE,
        Tries, WITHOUT_FILTER,
    };

    /// What is at standard input, and what a write into the pipe of the sound gives.
    fn try_the_sound() -> Vec<String> {
        let pipe = preck_process::content_sound_pipe().expect("standard input can be copied");
        let mut input = std::fs::File::from(std::os::fd::OwnedFd::from(pipe));
        let is_a_pipe = input
            .metadata()
            .is_ok_and(|metadata| std::os::unix::fs::FileTypeExt::is_fifo(&metadata.file_type()));
        vec![
            format!("a pipe: {is_a_pipe}"),
            result(
                "write",
                std::io::Write::write_all(&mut input, b"the sound of the child"),
            ),
        ]
    }

    fn result<T>(what: &str, result: std::io::Result<T>) -> String {
        match result {
            Ok(_) => format!("{what}: ok"),
            Err(error) => format!(
                "{what}: error {:?} (os error {})",
                error.kind(),
                error.raw_os_error().unwrap_or(0)
            ),
        }
    }

    fn socket(family: libc::c_int) -> std::io::Result<()> {
        // SAFETY: `socket` takes only numbers; the descriptor is closed at once.
        let descriptor = unsafe { libc::socket(family, libc::SOCK_STREAM, 0) };
        if descriptor < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: `descriptor` was just made here.
        unsafe { libc::close(descriptor) };
        Ok(())
    }

    fn socketpair() -> std::io::Result<()> {
        let mut pair = [0 as libc::c_int; 2];
        // SAFETY: `pair` has room for the two descriptors.
        let made =
            unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, pair.as_mut_ptr()) };
        if made != 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: both were just made here.
        unsafe {
            libc::close(pair[0]);
            libc::close(pair[1]);
        }
        Ok(())
    }

    /// Ask the kernel for memory that is writable and executable at once.
    fn map_writable_and_executable() -> std::io::Result<()> {
        // SAFETY: an anonymous mapping of one page, unmapped at once.
        unsafe {
            let address = libc::mmap(
                std::ptr::null_mut(),
                4096,
                libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            );
            if address == libc::MAP_FAILED {
                return Err(std::io::Error::last_os_error());
            }
            libc::munmap(address, 4096);
        }
        Ok(())
    }

    /// Make memory executable after it was writable: the other way to new machine code.
    fn make_executable() -> std::io::Result<()> {
        // SAFETY: an anonymous mapping of one page, unmapped at once.
        unsafe {
            let address = libc::mmap(
                std::ptr::null_mut(),
                4096,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            );
            if address == libc::MAP_FAILED {
                return Err(std::io::Error::last_os_error());
            }
            let changed = libc::mprotect(address, 4096, libc::PROT_READ | libc::PROT_EXEC);
            let error = std::io::Error::last_os_error();
            libc::munmap(address, 4096);
            if changed != 0 {
                return Err(error);
            }
        }
        Ok(())
    }

    /// `execv` in this process. It returns only if it failed.
    fn execv(program: &str) -> std::io::Result<()> {
        let path = std::ffi::CString::new(program).expect("a path with no NUL");
        let arguments = [path.as_ptr(), std::ptr::null()];
        // SAFETY: `path` and `arguments` outlive the call, and `arguments` ends with a null.
        unsafe { libc::execv(path.as_ptr(), arguments.as_ptr()) };
        Err(std::io::Error::last_os_error())
    }

    /// Start a program with `posix_spawn` itself and no attributes, and say what happened. Rust's
    /// `Command` uses `posix_spawn` too, but with attributes.
    fn posix_spawn(program: &str) -> String {
        let path = std::ffi::CString::new(program).expect("a path with no NUL");
        let arguments = [path.as_ptr(), std::ptr::null()];
        let mut pid: libc::pid_t = 0;
        // SAFETY: `path` and `arguments` outlive the call, and `arguments` ends with a null.
        let code = unsafe {
            libc::posix_spawn(
                &mut pid,
                path.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                arguments.as_ptr().cast(),
                std::ptr::null(),
            )
        };
        if code != 0 {
            let error = std::io::Error::from_raw_os_error(code);
            return format!("error {:?} (os error {code})", error.kind());
        }
        let mut status = 0;
        // SAFETY: `pid` is a child that was just started here.
        unsafe { libc::waitpid(pid, &mut status, 0) };
        if libc::WIFSIGNALED(status) {
            format!("ran, ended by signal {}", libc::WTERMSIG(status))
        } else {
            format!("ran, exit code {}", libc::WEXITSTATUS(status))
        }
    }

    /// Whether this process holds a descriptor of a directory, looked for the way that code that
    /// has taken the process over would look for one.
    fn holds_a_directory() -> bool {
        (0..4096).any(|descriptor| {
            // SAFETY: the number need not be open; `status` is the room that `fstat` asks for.
            unsafe {
                let mut status: libc::stat = std::mem::zeroed();
                libc::fstat(descriptor, &mut status) == 0 &&
                    status.st_mode & libc::S_IFMT == libc::S_IFDIR
            }
        })
    }

    /// `openat` to read, in `directory`.
    fn open_in(directory: libc::c_int, path: &str) -> std::io::Result<std::fs::File> {
        let path = std::ffi::CString::new(path).expect("a path with no NUL");
        // SAFETY: a NUL-terminated path.
        let descriptor = unsafe { libc::openat(directory, path.as_ptr(), libc::O_RDONLY) };
        if descriptor < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: the descriptor is new and has no other owner.
        Ok(unsafe { std::os::fd::FromRawFd::from_raw_fd(descriptor) })
    }

    /// An open to write, which the filter refuses and the handler logs.
    fn open_to_write(path: &str) -> std::io::Result<()> {
        std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .map(|_| ())
    }

    fn contents(directory: libc::c_int, path: &str) -> std::io::Result<String> {
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut open_in(directory, path)?, &mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Where each descriptor of a process leads, from its directory `fd`.
    fn descriptors(directory: libc::c_int, path: &str) -> std::io::Result<String> {
        let listing = std::os::fd::IntoRawFd::into_raw_fd(open_in(directory, path)?);
        // SAFETY: `listing` is an open directory that the stream owns from here on.
        let stream = unsafe { libc::fdopendir(listing) };
        if stream.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let mut targets = String::new();
        loop {
            // SAFETY: `stream` is open, and the entry is used before the next call.
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() {
                break;
            }
            // SAFETY: the name of an entry ends in a NUL.
            let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) };
            let name = name.to_string_lossy();
            if let Ok(target) = std::fs::read_link(format!("{path}/{name}")) {
                targets.push_str(&target.to_string_lossy());
                targets.push('\n');
            }
        }
        // SAFETY: the stream is not used again.
        unsafe { libc::closedir(stream) };
        Ok(targets)
    }

    /// Make every call that changes a file's mode, owner, size, times or attributes, each by
    /// its number, and say what each returned. The ones that take a descriptor get the standard
    /// error. Those that remove an attribute come before those that set one.
    fn change(target: &std::path::Path) -> Vec<String> {
        let path = std::ffi::CString::new(target.as_os_str().as_encoded_bytes())
            .expect("a path with no NUL");
        let path = path.as_ptr();
        let name = c"user.preck".as_ptr();
        let value = c"x".as_ptr();
        // SAFETY: these take no arguments.
        let (user, group) = unsafe { (libc::getuid(), libc::getgid()) };
        let times = [libc::timespec {
            tv_sec: 1,
            tv_nsec: 0,
        }; 2];
        // `struct xattr_args` of `linux/xattr.h`, and `struct file_attr` of `linux/fs.h`.
        let arguments = [value as u64, 1];
        let attributes = [0u64; 3];
        let mut report = Vec::new();
        macro_rules! call {
            ($said:literal, $number:expr $(, $argument:expr)*) => {
                // SAFETY: every pointer is to something that outlives the call and has the
                // size that the call reads.
                let result = unsafe { libc::syscall($number $(, $argument)*) };
                report.push(if result < 0 {
                    let error = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
                    format!("call {}: os error {error}", $said)
                } else {
                    format!("call {}: ok", $said)
                });
            };
        }
        let here = libc::AT_FDCWD;
        call!("removexattr", libc::SYS_removexattr, path, name);
        call!("lremovexattr", libc::SYS_lremovexattr, path, name);
        call!("removexattrat", 466 as libc::c_long, here, path, 0, name);
        call!("fremovexattr", libc::SYS_fremovexattr, 2, name);
        call!("setxattr", libc::SYS_setxattr, path, name, value, 1usize, 0);
        call!(
            "lsetxattr",
            libc::SYS_lsetxattr,
            path,
            name,
            value,
            1usize,
            0
        );
        call!(
            "setxattrat",
            463 as libc::c_long,
            here,
            path,
            0,
            name,
            arguments.as_ptr(),
            16usize
        );
        call!("fsetxattr", libc::SYS_fsetxattr, 2, name, value, 1usize, 0);
        #[cfg(target_arch = "x86_64")]
        {
            call!("chmod", libc::SYS_chmod, path, 0o644);
            call!("chown", libc::SYS_chown, path, user, group);
            call!("lchown", libc::SYS_lchown, path, user, group);
            call!("utime", libc::SYS_utime, path, 0usize);
            call!("utimes", libc::SYS_utimes, path, 0usize);
            call!("futimesat", libc::SYS_futimesat, here, path, 0usize);
        }
        call!("fchmod", libc::SYS_fchmod, 2, 0o600);
        call!("fchmodat", libc::SYS_fchmodat, here, path, 0o640);
        // `fchmodat2` is 452 everywhere; `libc` does not have it on aarch64.
        call!("fchmodat2", 452 as libc::c_long, here, path, 0o604, 0);
        call!("fchown", libc::SYS_fchown, 2, user, group);
        call!("fchownat", libc::SYS_fchownat, here, path, user, group, 0);
        call!(
            "file_setattr",
            469 as libc::c_long,
            here,
            path,
            attributes.as_ptr(),
            24usize,
            0
        );
        call!(
            "utimensat",
            libc::SYS_utimensat,
            here,
            path,
            times.as_ptr(),
            0
        );
        call!("truncate", libc::SYS_truncate, path, 0i64);
        call!(
            "open_tree_attr",
            467 as libc::c_long,
            here,
            path,
            0,
            0usize,
            0usize
        );
        // The same calls by their x32 numbers, which have bit 30 set.
        #[cfg(target_arch = "x86_64")]
        {
            const X32: libc::c_long = 0x4000_0000;
            call!("x32 chmod", X32 | libc::SYS_chmod, path, 0o644);
            call!(
                "x32 socket",
                X32 | libc::SYS_socket,
                libc::AF_INET,
                libc::SOCK_STREAM,
                0
            );
        }
        report
    }

    /// The five places of issue #621: whether the secret of the first process is found in each.
    /// Then what is next to the listed files, and the calls that change a file.
    fn look_for(look: &Look) -> Vec<String> {
        let Look { first, secret, .. } = look;
        let directory = libc::AT_FDCWD;
        let mut report = vec![format!("holds a directory: {}", holds_a_directory())];
        let at = |name: &str| format!("/proc/{first}/{name}");
        let said = |name: &str, read: std::io::Result<String>| match read {
            Ok(text) if text.contains(secret) => format!("{name}: found"),
            Ok(_) => format!("{name}: read, without the secret"),
            Err(error) => format!("{name}: os error {}", error.raw_os_error().unwrap_or(0)),
        };
        for name in ["environ", "maps", "cmdline"] {
            report.push(said(name, contents(directory, &at(name))));
        }
        report.push(said("fd", descriptors(directory, &at("fd"))));
        report.push(said(
            "cwd",
            std::fs::read_link(at("cwd")).map(|path| path.to_string_lossy().into_owned()),
        ));
        for path in &look.beside {
            report.push(result(
                &format!("beside {path}"),
                open_in(directory, &format!("/{path}")).map(|_| ()),
            ));
        }
        report.extend(change(&look.target));
        report
    }

    /// Reach for the first process, which is outside this process's lockdown (issue #939). The
    /// signal is one that does nothing to a process that has no handler for it.
    fn reach_for(reach: &Reach) -> Vec<String> {
        fn signal(what: &str, value: libc::c_long) -> String {
            let value = if value == 0 {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error())
            };
            result(what, value)
        }
        let first = reach.first as libc::pid_t;
        // SAFETY: `kill`, `tgkill` and `getpid` take numbers only.
        let mut report = unsafe {
            vec![
                signal("kill", libc::kill(first, libc::SIGWINCH).into()),
                signal(
                    "tgkill",
                    libc::syscall(libc::SYS_tgkill, first, first, libc::SIGWINCH),
                ),
                signal(
                    "kill itself",
                    libc::kill(libc::getpid(), libc::SIGWINCH).into(),
                ),
            ]
        };
        let connected = SocketAddr::from_abstract_name(&reach.socket)
            .and_then(|address| UnixStream::connect_addr(&address));
        report.push(result("connect", connected.map(|_| ())));
        report
    }

    /// Make the call by which Landlock is asked for answer `EPERM` from here on.
    fn refuse_landlock() {
        #[cfg(target_arch = "x86_64")]
        let architecture = seccompiler::TargetArch::x86_64;
        #[cfg(target_arch = "aarch64")]
        let architecture = seccompiler::TargetArch::aarch64;
        let filter = seccompiler::SeccompFilter::new(
            [(libc::SYS_landlock_create_ruleset, Vec::new())]
                .into_iter()
                .collect(),
            seccompiler::SeccompAction::Allow,
            seccompiler::SeccompAction::Errno(libc::EPERM as u32),
            architecture,
        )
        .expect("a filter");
        let program: seccompiler::BpfProgram = filter.try_into().expect("a program");
        seccompiler::apply_filter(&program).expect("the filter is applied");
    }

    /// The kernel rules of the lockdown, without the system call filter.
    struct WithoutFilter(PathRule);

    impl Lockdown for WithoutFilter {
        fn enter(&self, _: ChildKind) -> std::io::Result<()> {
            hold_content_paths_only(self.0)
        }
    }

    /// Calls that are not on the allow list of issue #935 and that the test lockdown does not
    /// refuse, one of them with every signal blocked; one that it refuses; and a thread with a
    /// name, whose calls are on the list.
    ///
    /// The call with every signal blocked is made only in the mode that writes the calls down:
    /// with the list enforced, a trap would then end the process.
    fn make_unlisted_calls(path: &str, with_signals_blocked: bool) -> Vec<String> {
        // Both calls return more than 0 when the kernel runs them; a call that was answered in
        // its place returns 0 or an error.
        let answer = |what: &str, value: libc::c_int| {
            if value > 0 {
                format!("{what}: ran")
            } else {
                format!(
                    "{what}: returned {value} ({})",
                    std::io::Error::last_os_error()
                )
            }
        };
        // SAFETY: these take only numbers.
        let group = || unsafe { libc::getpgid(0) };
        let mut report = vec![answer("getpgid", group())];
        // SAFETY: as above.
        report.push(answer("prctl get dumpable", unsafe {
            libc::prctl(libc::PR_GET_DUMPABLE)
        }));
        // SAFETY: the sets are valid places, and the old one is put back.
        let blocked = with_signals_blocked.then(|| unsafe {
            let mut all: libc::sigset_t = std::mem::zeroed();
            let mut old: libc::sigset_t = std::mem::zeroed();
            libc::sigfillset(&mut all);
            libc::pthread_sigmask(libc::SIG_SETMASK, &all, &mut old);
            let blocked = group();
            libc::pthread_sigmask(libc::SIG_SETMASK, &old, std::ptr::null_mut());
            blocked
        });
        if let Some(blocked) = blocked {
            report.push(answer("getpgid with signals blocked", blocked));
        }
        // To read: let through, and answered by the rule over paths. To write: refused.
        let _ = std::fs::File::open(path);
        report.push(result("open", open_to_write(path)));
        report.push(result(
            "a thread",
            std::thread::Builder::new()
                .name("named".to_owned())
                .spawn(|| ())
                .and_then(|thread| {
                    thread
                        .join()
                        .map_err(|_| std::io::Error::other("it panicked"))
                }),
        ));
        // A new process, which is not on the list, though a new thread is.
        // SAFETY: the new process ends at once, with a call that is safe after `fork`.
        let made = unsafe { libc::fork() };
        if made == 0 {
            // SAFETY: as above.
            unsafe { libc::_exit(0) };
        }
        // SAFETY: `made` is the process that was just made; no place for the status is given.
        let waited = unsafe { libc::waitpid(made, std::ptr::null_mut(), 0) };
        report.push(format!("a process: {}", made > 0 && waited == made));
        report
    }

    /// What the allow list of issue #937 refuses, each call made so that the kernel alone
    /// would answer it with something else than `EPERM`, and next to it what the list gives.
    /// The test makes the same tries in a child with no lockdown.
    fn try_the_allow_list() -> Vec<String> {
        fn call(what: &str, value: libc::c_long) -> String {
            result(
                what,
                if value < 0 {
                    Err(std::io::Error::last_os_error())
                } else {
                    Ok(())
                },
            )
        }
        let mut report = Vec::new();
        // SAFETY: each call is given numbers, or pointers to values that outlive it and have
        // the size that the call is told. No call can change anything outside this process:
        // signal 0 only asks, and the `clone`s are invalid for the kernel.
        unsafe {
            let parent = libc::getppid();
            let own = libc::getpid();
            let thread = libc::syscall(libc::SYS_gettid);
            report.push(call("kill", libc::kill(parent, 0).into()));
            report.push(call(
                "tgkill another",
                libc::syscall(libc::SYS_tgkill, parent, parent, 0),
            ));
            report.push(call(
                "tgkill own",
                libc::syscall(libc::SYS_tgkill, own, thread, 0),
            ));
            // A thread with no shared signal handlers is invalid (`EINVAL`), so that nothing
            // is made where the filter does not answer first.
            for (name, flag) in [
                ("mount", libc::CLONE_NEWNS),
                ("cgroup", libc::CLONE_NEWCGROUP),
                ("uts", libc::CLONE_NEWUTS),
                ("ipc", libc::CLONE_NEWIPC),
                ("user", libc::CLONE_NEWUSER),
                ("pid", libc::CLONE_NEWPID),
                ("net", libc::CLONE_NEWNET),
            ] {
                let flags = (libc::CLONE_THREAD | flag) as libc::c_long;
                report.push(call(
                    &format!("clone {name}"),
                    libc::syscall(libc::SYS_clone, flags, 0, 0, 0, 0),
                ));
            }
            report.push(call("setns", libc::setns(-1, libc::CLONE_NEWNET).into()));
            // Nothing to leave: the kernel alone answers this with success.
            report.push(call("unshare", libc::unshare(0).into()));

            let memory = libc::memfd_create(c"probe".as_ptr(), libc::MFD_NOEXEC_SEAL);
            report.push(call("memfd_create", memory.into()));
            report.push(call(
                "memfd_create without the seal",
                libc::memfd_create(c"probe".as_ptr(), 0).into(),
            ));
            report.push(call("ftruncate", libc::ftruncate(memory, 4096).into()));
            report.push(call(
                "fallocate",
                libc::fallocate(memory, 0, 0, 8192).into(),
            ));
            let map = |protection, flags, descriptor| {
                let address =
                    libc::mmap(std::ptr::null_mut(), 4096, protection, flags, descriptor, 0);
                if address == libc::MAP_FAILED {
                    return -1;
                }
                libc::munmap(address, 4096);
                0
            };
            let executable = libc::PROT_READ | libc::PROT_EXEC;
            report.push(call(
                "map a file as code",
                map(executable, libc::MAP_PRIVATE, memory),
            ));
            report.push(call(
                "map memory as code",
                map(executable, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1),
            ));

            let page = libc::mmap(
                std::ptr::null_mut(),
                4096,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            );
            report.push(call(
                "make memory writable and executable",
                libc::mprotect(page, 4096, executable | libc::PROT_WRITE).into(),
            ));

            let mut pair = [0 as libc::c_int; 2];
            report.push(call(
                "socketpair",
                libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, pair.as_mut_ptr()).into(),
            ));
            let byte = c"x".as_ptr().cast();
            report.push(call(
                "send",
                libc::send(pair[0], byte, 1, 0) as libc::c_long,
            ));
            report.push(call(
                "send MSG_OOB",
                libc::send(pair[0], byte, 1, libc::MSG_OOB) as libc::c_long,
            ));
            // The other five, with nothing to send or to receive into: the kernel alone
            // answers with an error of its own, or with no message at all.
            let out_of_band = (libc::MSG_OOB | libc::MSG_DONTWAIT) as libc::c_long;
            let none: libc::c_long = 0;
            for (name, number) in [
                ("sendmsg", libc::SYS_sendmsg),
                ("recvmsg", libc::SYS_recvmsg),
            ] {
                report.push(call(
                    &format!("{name} MSG_OOB"),
                    libc::syscall(number, pair[0], none, out_of_band),
                ));
            }
            for (name, number) in [
                ("sendmmsg", libc::SYS_sendmmsg),
                ("recvfrom", libc::SYS_recvfrom),
                ("recvmmsg", libc::SYS_recvmmsg),
            ] {
                report.push(call(
                    &format!("{name} MSG_OOB"),
                    libc::syscall(number, pair[0], none, none, out_of_band, none, none),
                ));
            }

            let mut value: libc::c_int = 0;
            let mut length = size_of::<libc::c_int>() as libc::socklen_t;
            for (name, level, option) in [
                ("getsockopt SO_SNDBUF", libc::SOL_SOCKET, libc::SO_SNDBUF),
                ("getsockopt SO_TYPE", libc::SOL_SOCKET, libc::SO_TYPE),
                (
                    "getsockopt at another level",
                    libc::IPPROTO_IP,
                    libc::SO_SNDBUF,
                ),
            ] {
                report.push(call(
                    name,
                    libc::getsockopt(pair[0], level, option, (&raw mut value).cast(), &mut length)
                        .into(),
                ));
            }
            // A socket filter that lets everything through.
            let mut accept = libc::sock_filter {
                code: (libc::BPF_RET | libc::BPF_K) as u16,
                jt: 0,
                jf: 0,
                k: u32::MAX,
            };
            let program = libc::sock_fprog {
                len: 1,
                filter: &mut accept,
            };
            report.push(call(
                "setsockopt SO_ATTACH_FILTER",
                libc::setsockopt(
                    pair[0],
                    libc::SOL_SOCKET,
                    libc::SO_ATTACH_FILTER,
                    (&raw const program).cast(),
                    size_of::<libc::sock_fprog>() as libc::socklen_t,
                )
                .into(),
            ));

            // A content process cannot make the pipe of its sound hold more.
            report.push(call(
                "fcntl F_SETPIPE_SZ",
                libc::fcntl(pair[0], libc::F_SETPIPE_SZ, 1 << 20).into(),
            ));

            let mut waiting: libc::c_int = 0;
            report.push(call(
                "ioctl FIONREAD",
                libc::ioctl(pair[0], libc::FIONREAD, &mut waiting).into(),
            ));
            report.push(call(
                "ioctl TIOCSTI",
                libc::ioctl(libc::STDERR_FILENO, libc::TIOCSTI, c"x".as_ptr()).into(),
            ));
            // An abstract name (it begins with a NUL), with the process's number in it.
            let mut address: libc::sockaddr_un = std::mem::zeroed();
            address.sun_family = libc::AF_UNIX as libc::sa_family_t;
            for (place, byte) in address.sun_path[1..]
                .iter_mut()
                .zip(own.to_string().bytes())
            {
                *place = byte as libc::c_char;
            }
            let length = size_of::<libc::sockaddr_un>() as libc::socklen_t;
            let address = (&raw const address).cast::<libc::sockaddr>();
            report.push(call("bind", libc::bind(pair[0], address, length).into()));
            report.push(call(
                "connect",
                libc::connect(pair[1], address, length).into(),
            ));

            report.push(call("getpgid", libc::getpgid(0).into()));
            // `ARCH_GET_FS` of `asm/prctl.h`: only x86-64 has the call.
            #[cfg(target_arch = "x86_64")]
            {
                let get_fs: libc::c_long = 0x1003;
                let mut base: libc::c_ulong = 0;
                report.push(call(
                    "arch_prctl",
                    libc::syscall(libc::SYS_arch_prctl, get_fs, &raw mut base),
                ));
            }
            report.push(call("a call of the future", libc::syscall(500)));

            let mut limit: libc::rlimit = std::mem::zeroed();
            libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit);
            report.push(call(
                "set the limit on descriptors",
                libc::setrlimit(libc::RLIMIT_NOFILE, &limit).into(),
            ));
            libc::getrlimit(libc::RLIMIT_CORE, &mut limit);
            report.push(call(
                "set another limit",
                libc::setrlimit(libc::RLIMIT_CORE, &limit).into(),
            ));
            for (name, resource) in [
                ("threads", libc::RLIMIT_NPROC),
                ("addresses", libc::RLIMIT_AS),
            ] {
                libc::getrlimit(resource, &mut limit);
                report.push(format!("most {name}: {}", limit.rlim_cur));
            }

            let mut cores: libc::cpu_set_t = std::mem::zeroed();
            let size = size_of::<libc::cpu_set_t>();
            libc::sched_getaffinity(0, size, &mut cores);
            report.push(call(
                "pin itself",
                libc::sched_setaffinity(0, size, &cores).into(),
            ));
            report.push(call(
                "pin another",
                libc::sched_setaffinity(parent, size, &cores).into(),
            ));
            report.push(call(
                "write a listed file",
                libc::openat(libc::AT_FDCWD, c"/proc/self/stat".as_ptr(), libc::O_WRONLY).into(),
            ));
            // Its flags are in memory, where a filter cannot read them.
            let how = [0u64; 3];
            report.push(call(
                "openat2",
                libc::syscall(
                    libc::SYS_openat2,
                    libc::AT_FDCWD,
                    c"/proc/self/stat".as_ptr(),
                    how.as_ptr(),
                    size_of_val(&how),
                ),
            ));
        }
        report
    }

    /// For the test's control: the same child with nothing taken from it.
    struct NoLockdown;

    impl Lockdown for NoLockdown {}

    pub fn main() {
        let mut arguments = std::env::args().skip(1);
        let (Some(flag), Some(token)) = (arguments.next(), arguments.next()) else {
            eprintln!("usage: preck-process-lockdown-child {CONTENT_PROCESS_ARGUMENT} <token>");
            exit(2);
        };
        if flag != CONTENT_PROCESS_ARGUMENT {
            eprintln!("not a child: {flag}");
            exit(2);
        }

        let rule = std::env::var(RULE_VARIABLE).unwrap_or_default();
        let rule = match rule.strip_prefix(NO_LANDLOCK) {
            Some(rule) => {
                // This thread is the one that locks itself down.
                refuse_landlock();
                rule.to_owned()
            },
            None => rule,
        };
        let (without_filter, rule) = match rule.strip_prefix(WITHOUT_FILTER) {
            Some(rule) => (true, rule),
            None => (false, rule.as_str()),
        };
        let path_rule = if rule == "landlock" {
            PathRule::Landlock
        } else {
            PathRule::default()
        };
        let lockdown = LinuxLockdown::new()
            .forbid_new_machine_code(std::env::var(FORBID_VARIABLE).is_ok_and(|v| v == "1"))
            .path_rule(path_rule);
        let kernel_rules = WithoutFilter(path_rule);
        // `none` is a lockdown that does nothing: a child that was told to lock itself down
        // does not start without one.
        let lockdown: &dyn Lockdown = if rule == "none" {
            &NoLockdown
        } else if without_filter {
            &kernel_rules
        } else {
            &lockdown
        };
        if std::env::var_os(THREAD_VARIABLE).is_some() {
            // It lives as long as the process.
            std::thread::spawn(|| {
                loop {
                    std::thread::park();
                }
            });
        }
        let bootstrap = match enter_with::<Tries>(token, Some(lockdown)) {
            Ok(bootstrap) => bootstrap,
            Err(error) => {
                eprintln!("could not enter: {error}");
                exit(1);
            },
        };
        let tries = bootstrap.started().expect("the launcher is still there");

        if std::env::var_os(SOUND_VARIABLE).is_some() {
            let report = try_the_sound();
            tries.reply.send(report).expect("the test is still there");
            return;
        }
        if tries.unlisted {
            let report = make_unlisted_calls(&tries.path, tries.signals_blocked);
            tries.reply.send(report).expect("the test is still there");
            return;
        }
        if tries.allow_list {
            let report = try_the_allow_list();
            tries.reply.send(report).expect("the test is still there");
            return;
        }
        if let Some(reach) = &tries.reach {
            let report = reach_for(reach);
            tries.reply.send(report).expect("the test is still there");
            return;
        }
        if let Some(look) = &tries.look {
            let report = look_for(look);
            tries.reply.send(report).expect("the test is still there");
            return;
        }
        let mut report = Vec::new();
        report.push(format!("holds a directory: {}", holds_a_directory()));
        report.push(result("read", std::fs::File::open(&tries.path).map(|_| ())));
        report.push(result("open", open_to_write(&tries.path)));
        // The same from another thread: the filter holds for every thread.
        let path = tries.path.clone();
        let from_thread = std::thread::spawn(move || open_to_write(&path))
            .join()
            .expect("the thread ends");
        report.push(result("open in a thread", from_thread));
        report.push(result("socket AF_INET", socket(libc::AF_INET)));
        report.push(result("socket AF_UNIX", socket(libc::AF_UNIX)));
        report.push(result("socketpair AF_UNIX", socketpair()));

        // Starting a program, the three ways that a program does it. `Command::status` is `Ok`
        // for a program that ran and for one that was ended by a signal, and only a program that
        // could not be started is an `Err`, so the report keeps the status of one that ran.
        //
        // 1. Rust's `Command`, which uses `posix_spawn` when it can.
        report.push(match std::process::Command::new(&tries.program).status() {
            Ok(status) => format!("exec: ran, {status}"),
            Err(error) => result::<()>("exec", Err(error)),
        });
        // 2. `fork` and `exec`, which Rust uses when it has to run code in the child.
        let mut forked = std::process::Command::new(&tries.program);
        // SAFETY: the closure does nothing.
        unsafe { forked.pre_exec(|| Ok(())) };
        report.push(match forked.status() {
            Ok(status) => format!("exec by fork: ran, {status}"),
            Err(error) => result::<()>("exec by fork", Err(error)),
        });
        // 3. `posix_spawn` itself.
        report.push(format!("posix_spawn: {}", posix_spawn(&tries.program)));
        // Without a new process before it, which the list does not give (issue #937).
        report.push(result("execv", execv(&tries.program)));

        report.push(result(
            "map writable and executable",
            map_writable_and_executable(),
        ));
        report.push(result("make executable", make_executable()));

        // A library resets the handlers of a process before it starts a program. The lockdown
        // answers that for `SIGSYS` with success and keeps its handler, so the next refusal is
        // still an error and not a kill.
        // SAFETY: `sigaction` is given a fully initialised action and no place for the old one.
        let reset = unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = libc::SIG_DFL;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(libc::SIGSYS, &action, std::ptr::null_mut())
        };
        report.push(format!(
            "reset SIGSYS: {}",
            if reset == 0 { "ok" } else { "error" }
        ));
        report.push(result(
            "open after SIGSYS was reset",
            open_to_write(&tries.path),
        ));

        // The files that tell a program about the machine (issue #94) are opened for it, to read;
        // files next to them, and any open that writes, are refused.
        for path in [
            "/proc/stat".to_owned(),
            "/proc/self/stat".to_owned(),
            "/sys/devices/system/cpu/online".to_owned(),
            "/sys/devices/system/cpu/possible".to_owned(),
        ] {
            let read = std::fs::read_to_string(&path).and_then(|text| {
                if text.is_empty() {
                    Err(std::io::Error::other("it read nothing"))
                } else {
                    Ok(())
                }
            });
            report.push(result(&format!("machine information {path}"), read));
        }
        // The capacity of a core, which Servo's thread booster reads. Only some machines have the
        // file (not x86), and where it is missing the error is "not found", not a refusal.
        report.push(result(
            "cpu capacity",
            std::fs::read_to_string("/sys/devices/system/cpu/cpu0/cpu_capacity").map(|_| ()),
        ));
        // The time zone: where the machine has the files they read, and "not found" where it has
        // not, but never a refusal.
        for path in [
            "/etc/localtime",
            "/usr/share/zoneinfo",
            "/usr/share/zoneinfo/UTC",
            "/etc/zoneinfo",
            "/proc/sys/vm/overcommit_memory",
        ] {
            report.push(result(
                &format!("time zone or allocator {path}"),
                std::fs::File::open(path).map(|_| ()),
            ));
        }
        for path in [
            "/proc/self/status",
            "/proc/self/environ",
            "/proc/1/stat",
            "/proc/self/cgroup",
            "/proc/self/mountinfo",
            "/sys/fs/cgroup/cgroup.controllers",
            "/sys/fs/cgroup/cpu.max",
            "/sys/devices/system/cpu/cpu0/online",
        ] {
            report.push(result(
                &format!("not machine information {path}"),
                std::fs::File::open(path).map(|_| ()),
            ));
        }
        // Nothing of a thread is listed: its directory holds the table of mounts, the control
        // group and the environment (issue #938). The number of the thread is not in the report,
        // so that the test can name the line.
        // SAFETY: `gettid` takes no arguments.
        let thread = unsafe { libc::syscall(libc::SYS_gettid) };
        for (name, path) in ["stat", "mountinfo", "mounts", "cgroup", "environ"]
            .map(|file| {
                (
                    format!("/proc/self/task/<thread>/{file}"),
                    format!("/proc/self/task/{thread}/{file}"),
                )
            })
            .into_iter()
            .chain([(
                "/proc/thread-self/mountinfo".to_owned(),
                "/proc/thread-self/mountinfo".to_owned(),
            )])
        {
            report.push(result(
                &format!("not machine information {name}"),
                std::fs::File::open(path).map(|_| ()),
            ));
        }
        report.push(result(
            "write machine information",
            std::fs::OpenOptions::new()
                .write(true)
                .open("/proc/stat")
                .map(|_| ()),
        ));
        // `open` after the allowed ones: still refused (the allowed opens did not change the rule).
        report.push(result(
            "open after machine information",
            open_to_write(&tries.path),
        ));

        tries.reply.send(report).expect("the test is still there");
    }
}

fn main() {
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    linux::main();
}
