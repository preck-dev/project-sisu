/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

#[cfg(not(any(
    target_os = "macos",
    target_os = "linux",
    target_os = "android",
    target_os = "windows"
)))]
pub fn install() {}

/// Set by a test, to have the filter wait for ever after the first line of its trace.
#[cfg(all(test, target_os = "windows"))]
static FILTER_WAITS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The longest that writing a trace may take before the process is ended all the same.
#[cfg(target_os = "windows")]
const TRACE_TIME_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// A crash inside the allocator leaves its lock held, and writing the trace would wait for it
/// for ever. The process is ended once the crashed thread has used no processor time for this
/// long: it waits then. A trace that is being written may take longer, as it does while the
/// names are looked up in a large debug build.
#[cfg(target_os = "linux")]
const TRACE_STANDSTILL_LIMIT: std::time::Duration = std::time::Duration::from_secs(2);

/// The longest that writing a trace may take before the process is ended all the same, also when
/// the crashed thread goes on using the processor.
#[cfg(target_os = "linux")]
const TRACE_TIME_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// [`TRACE_TIME_LIMIT`] in seconds. A test makes it shorter.
#[cfg(target_os = "linux")]
pub(crate) static TRACE_TIME_LIMIT_SECONDS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(TRACE_TIME_LIMIT.as_secs() as usize);

/// How often the thread that holds a crashed process to those limits looks at it.
#[cfg(target_os = "linux")]
const LIMIT_LOOKS_PER_SECOND: u32 = 10;

/// The bytes of the stack of the thread that holds a crashed process to the time limits.
#[cfg(target_os = "linux")]
const LIMIT_STACK_SIZE: usize = 64 * 1024;

/// The stack of that thread, mapped before any crash. Null until then, and if the system gave
/// none.
#[cfg(target_os = "linux")]
pub(crate) static LIMIT_STACK: std::sync::atomic::AtomicPtr<u8> =
    std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

/// Write the trace of an exception that nothing handles, such as a write to memory that is not
/// there. What happens to the process afterwards is what would have happened without this,
/// except that a trace which is not written within [`TRACE_TIME_LIMIT`] ends the process with
/// the exception's code.
#[cfg(target_os = "windows")]
pub fn install() {
    use std::io::Write;
    use std::sync::{OnceLock, atomic};
    use std::thread;

    use windows_sys::Win32::System::Diagnostics::Debug::{
        EXCEPTION_POINTERS, LPTOP_LEVEL_EXCEPTION_FILTER, SetUnhandledExceptionFilter,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};

    /// `EXCEPTION_CONTINUE_SEARCH`: go on as without this filter.
    const CONTINUE_SEARCH: i32 = 0;

    /// The filter that was set before this one.
    static FORMER: OnceLock<LPTOP_LEVEL_EXCEPTION_FILTER> = OnceLock::new();

    /// The code of the exception whose trace is being written, and zero before there is one and
    /// once it is written.
    static CODE: atomic::AtomicU32 = atomic::AtomicU32::new(0);

    /// The thread that ends the process if the filter takes too long.
    static WATCHDOG: OnceLock<thread::Thread> = OnceLock::new();

    unsafe extern "system" fn filter(exception: *const EXCEPTION_POINTERS) -> i32 {
        // Once, in case the printing raises an exception of its own.
        static BEEN_HERE_BEFORE: atomic::AtomicBool = atomic::AtomicBool::new(false);
        if !BEEN_HERE_BEFORE.swap(true, atomic::Ordering::SeqCst) {
            // SAFETY: the system gives the filter a valid record of the exception.
            let code = unsafe { (*(*exception).ExceptionRecord).ExceptionCode };
            // Before anything that may wait: printing takes locks, and the symbol lookup
            // loads a library and waits for a mutex, neither with a time limit.
            CODE.store(code as u32, atomic::Ordering::SeqCst);
            if let Some(watchdog) = WATCHDOG.get() {
                watchdog.unpark();
            }
            let stderr = std::io::stderr();
            let mut stderr = stderr.lock();
            let _ = write!(&mut stderr, "Caught exception 0x{:08x}", code as u32);
            if let Some(name) = thread::current().name() {
                // As below: only the part before a colon.
                let name = name.split_once(':').map_or(name, |(kind, _)| kind);
                let _ = write!(&mut stderr, " in thread \"{}\"", name);
            }
            let _ = writeln!(&mut stderr);
            #[cfg(test)]
            while FILTER_WAITS.load(atomic::Ordering::SeqCst) {
                thread::sleep(TRACE_TIME_LIMIT);
            }
            let _ = crate::backtrace::print(&mut stderr);
            // The trace is written: what comes after this filter may take as long as it likes.
            CODE.store(0, atomic::Ordering::SeqCst);
        }
        match FORMER.get() {
            // SAFETY: the filter that the system would have called, with what it gave us.
            Some(Some(former)) => unsafe { former(exception) },
            _ => CONTINUE_SEARCH,
        }
    }

    // Started now, not by the filter: a thread that starts waits for the loader's lock, which
    // a crashed process may never get.
    let Ok(watchdog) = thread::Builder::new()
        .name("CrashTimeLimit".to_owned())
        .spawn(|| {
            while CODE.load(atomic::Ordering::SeqCst) == 0 {
                thread::park();
            }
            thread::sleep(TRACE_TIME_LIMIT);
            let code = CODE.load(atomic::Ordering::SeqCst);
            if code != 0 {
                // SAFETY: ends this process, without calling into any library that it has loaded.
                unsafe { TerminateProcess(GetCurrentProcess(), code) };
            }
        })
    else {
        // Without the time limit, no filter: the process then ends as it did without one.
        return;
    };
    let _ = WATCHDOG.set(watchdog.thread().clone());

    // SAFETY: `filter` has the type that the system calls, and lives as long as the program.
    let former = unsafe { SetUnhandledExceptionFilter(Some(filter)) };
    let _ = FORMER.set(former);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub fn install() {
    use std::io::Write;
    use std::sync::atomic;
    use std::thread;

    use libc::siginfo_t;

    use crate::backtrace;

    /// The stack that the backtrace is written on, mapped before any crash. Null until then, and
    /// if the system gave none.
    static PRINT_STACK: atomic::AtomicPtr<u8> = atomic::AtomicPtr::new(std::ptr::null_mut());

    PRINT_STACK.store(map_stack(PRINT_STACK_SIZE), atomic::Ordering::SeqCst);
    #[cfg(target_os = "linux")]
    {
        LIMIT_STACK.store(map_stack(LIMIT_STACK_SIZE), atomic::Ordering::SeqCst);
        backtrace::remember_program();
    }

    fn handler(siginfo: &siginfo_t) {
        // Only print crash message and backtrace the first time, to avoid
        // infinite recursion if the printing causes another signal.
        static BEEN_HERE_BEFORE: atomic::AtomicBool = atomic::AtomicBool::new(false);
        if !BEEN_HERE_BEFORE.swap(true, atomic::Ordering::SeqCst) {
            // Before anything that may wait for a lock. Without the limit, nothing below may
            // allocate: this thread may have crashed inside the allocator.
            #[cfg(target_os = "linux")]
            let limited = start_time_limit(siginfo.si_signo);
            #[cfg(not(target_os = "linux"))]
            let limited = true;

            // stderr is unbuffered, so we won’t lose output if we crash later
            // in this handler, and the std::io::stderr() call never allocates.
            // std::io::stdout() allocates the first time it’s called, which in
            // practice will often segfault (see below).
            let stderr = std::io::stderr();
            let mut stderr = stderr.lock();
            let _ = write!(&mut stderr, "Caught signal {}", siginfo.si_signo);
            // A thread that Rust did not start gets its record, in memory, when first asked.
            if limited && let Some(name) = thread::current().name() {
                // Only the kind, the part before a colon: whatever follows it in a name is not
                // for a log to keep.
                let name = name.split_once(':').map_or(name, |(kind, _)| kind);
                let _ = write!(&mut stderr, " in thread \"{}\"", name);
            }
            let _ = writeln!(&mut stderr);

            // This call always allocates, which in practice will segfault if
            // we’re handling a non-main-thread (e.g. layout) segfault. Strictly
            // speaking in POSIX terms, this is also undefined behaviour.
            let mut print = || {
                #[cfg(target_os = "linux")]
                if !limited {
                    // Looking up a name allocates.
                    let _ = backtrace::print_places(&mut stderr);
                    return;
                }
                let _ = backtrace::print(&mut stderr);
            };
            // This handler may be running on the thread's signal stack: SpiderMonkey's handler
            // asks for that one and calls ours. Rust makes it a few pages big, which is too
            // little to read symbols, so the process ended before the first line of the stack.
            let stack = PRINT_STACK.load(atomic::Ordering::SeqCst);
            if stack.is_null() {
                print();
            } else {
                // SAFETY: `stack` is the lowest address of `PRINT_STACK_SIZE` bytes that are
                // mapped for this alone, page aligned, and `BEEN_HERE_BEFORE` lets one thread
                // in, once. `print` does not unwind.
                unsafe { psm::on_stack(stack, PRINT_STACK_SIZE, print) };
            }
        }

        // Outside the BEEN_HERE_BEFORE check, we must only call functions we
        // know to be “async-signal-safe”, which includes sigaction(), raise(),
        // and _exit(), but generally doesn’t include anything that allocates.
        // https://pubs.opengroup.org/onlinepubs/9699919799/functions/V2_chap02.html#tag_15_04_03_03
        raise_signal_or_exit_with_error(siginfo.si_signo);
    }

    unsafe {
        signal_hook_registry::register_unchecked(libc::SIGSEGV, handler)
            .expect("Could not register SIGSEGV handler");
        signal_hook_registry::register_unchecked(libc::SIGILL, handler)
            .expect("Could not register SIGILL handler");
        signal_hook_registry::register_unchecked(libc::SIGIOT, handler)
            .expect("Could not register SIGIOT handler");
        signal_hook_registry::register_unchecked(libc::SIGBUS, handler)
            .expect("Could not register SIGBUS handler");
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
const PRINT_STACK_SIZE: usize = 2 * 1024 * 1024;

/// Map `size` bytes to use as a stack, above a page that stops what would run past them. Null if
/// the system refuses. The memory is only taken when a crash uses it.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn map_stack(size: usize) -> *mut u8 {
    // SAFETY: a new anonymous mapping, of which only the first page is changed afterwards.
    unsafe {
        let page = libc::sysconf(libc::_SC_PAGESIZE) as usize;
        let mapping = libc::mmap(
            std::ptr::null_mut(),
            page + size,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANON,
            -1,
            0,
        );
        if mapping == libc::MAP_FAILED || libc::mprotect(mapping, page, libc::PROT_NONE) != 0 {
            return std::ptr::null_mut();
        }
        mapping.cast::<u8>().add(page)
    }
}

/// Start a thread that ends the process with `signal` once the calling thread has stood still for
/// [`TRACE_STANDSTILL_LIMIT`], and after [`TRACE_TIME_LIMIT`] in any case. False if the system
/// refuses a thread, as it does in the compiler process under its lockdown.
///
/// The thread is made by the crash and not by [`install`], because a process must have one thread
/// when it enters the lockdown. `pthread_create` allocates, so this is `clone` on a stack that is
/// mapped already. It makes only calls that a locked-down process may make (`alarm` is not one).
#[cfg(target_os = "linux")]
fn start_time_limit(signal: i32) -> bool {
    let stack = LIMIT_STACK.load(std::sync::atomic::Ordering::SeqCst);
    if stack.is_null() {
        return false;
    }
    // SAFETY: `stack` is the lowest address of `LIMIT_STACK_SIZE` bytes that are mapped for this
    // alone, and the handler calls this once, so they are the stack of one thread. The sets are
    // written before they are read. `end_after_time_limit` fits what `clone` asks for.
    unsafe {
        // The new thread starts with the mask of this one: no signal handler is to run on it,
        // as it has no thread storage of its own.
        let mut all: libc::sigset_t = std::mem::zeroed();
        let mut before: libc::sigset_t = std::mem::zeroed();
        libc::sigfillset(&mut all);
        CRASHED_THREAD.store(
            libc::syscall(libc::SYS_gettid) as i32,
            std::sync::atomic::Ordering::SeqCst,
        );
        libc::pthread_sigmask(libc::SIG_SETMASK, &all, &mut before);
        let thread = libc::clone(
            end_after_time_limit,
            stack.add(LIMIT_STACK_SIZE).cast(),
            libc::CLONE_VM |
                libc::CLONE_FS |
                libc::CLONE_FILES |
                libc::CLONE_SIGHAND |
                libc::CLONE_THREAD |
                libc::CLONE_SYSVSEM,
            std::ptr::without_provenance_mut(signal as usize),
        );
        libc::pthread_sigmask(libc::SIG_SETMASK, &before, std::ptr::null_mut());
        thread != -1
    }
}

/// The thread that crashed, for the thread of [`start_time_limit`] to look at.
#[cfg(target_os = "linux")]
static CRASHED_THREAD: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// The processor time that `thread` of this process has used, as seconds and nanoseconds. Zeros
/// if the system does not say, which then counts as standing still.
#[cfg(target_os = "linux")]
fn processor_time(thread: i32) -> (libc::time_t, libc::c_long) {
    // The kernel's number for the clock of one thread's processor time.
    let clock: libc::clockid_t = (!thread << 3) | 6;
    // SAFETY: a time of zeros is a valid value, which the system call writes. It takes nothing
    // else but numbers.
    unsafe {
        let mut used: libc::timespec = std::mem::zeroed();
        libc::syscall(libc::SYS_clock_gettime, clock, &raw mut used);
        (used.tv_sec, used.tv_nsec)
    }
}

/// The thread of [`start_time_limit`]. It shares the crashed thread's storage, so it makes system
/// calls and nothing else: no lock, no memory, nothing of Rust's standard library. That is also
/// why it sends the signal with `tgkill` and not with `raise`, which works on the C library's
/// record of the calling thread, here that of the crashed one.
#[cfg(target_os = "linux")]
extern "C" fn end_after_time_limit(signal: *mut std::ffi::c_void) -> i32 {
    use std::sync::atomic::Ordering;

    let signal = signal.addr() as i32;
    let crashed = CRASHED_THREAD.load(Ordering::SeqCst);
    let looks = TRACE_TIME_LIMIT_SECONDS.load(Ordering::SeqCst) * LIMIT_LOOKS_PER_SECOND as usize;
    let standstill_looks = TRACE_STANDSTILL_LIMIT.as_secs() as u32 * LIMIT_LOOKS_PER_SECOND;
    let mut used = processor_time(crashed);
    let mut stood_still = 0;
    // SAFETY: every pointer is to a value on this stack, and the calls take nothing else but
    // numbers.
    unsafe {
        for _ in 0..looks {
            let mut left = libc::timespec {
                tv_sec: 0,
                tv_nsec: (1_000_000_000 / LIMIT_LOOKS_PER_SECOND) as _,
            };
            while libc::syscall(libc::SYS_nanosleep, &raw const left, &raw mut left) != 0 {}
            let now = processor_time(crashed);
            stood_still = if now == used { stood_still + 1 } else { 0 };
            used = now;
            if stood_still >= standstill_looks {
                break;
            }
        }
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = libc::SIG_DFL;
        libc::sigaction(signal, &action, std::ptr::null_mut());
        let mut unblocked: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut unblocked);
        libc::sigaddset(&mut unblocked, signal);
        libc::pthread_sigmask(libc::SIG_UNBLOCK, &unblocked, std::ptr::null_mut());
        let thread = libc::syscall(libc::SYS_gettid);
        libc::syscall(libc::SYS_tgkill, libc::getpid(), thread, signal);
        libc::_exit(1)
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "android")))]
pub(crate) fn raise_signal_or_exit_with_error(_signal: i32) {
    std::process::exit(1);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) fn raise_signal_or_exit_with_error(signal: i32) {
    unsafe {
        // Reset the signal to the default action, and reraise the signal.
        // Unlike libc::_exit(sig), which terminates the process normally,
        // this terminates abnormally just like an uncaught signal, allowing
        // mach (or your shell) to distinguish it from an ordinary exit, and
        // allows your kernel to make a core dump if configured to do so.
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = libc::SIG_DFL;
        libc::sigaction(signal, &action, std::ptr::null_mut());
        libc::raise(signal);
    }
}

#[cfg(all(
    test,
    any(target_os = "macos", target_os = "linux", target_os = "windows")
))]
mod tests {
    use std::process::Command;
    use std::sync::atomic::Ordering;
    use std::{env, thread};
    #[cfg(windows)]
    use std::{
        process::Stdio,
        time::{Duration, Instant},
    };

    use crate::backtrace::{PLACE_CAPACITY, WITHOUT_NAMES, place};

    /// Set for the second run of a test, which is the one that crashes.
    const CRASH: &str = "PRECK_TEST_CRASH";

    #[inline(never)]
    fn the_function_that_crashes() {
        // SAFETY: `raise` takes a number and reads no memory of ours.
        #[cfg(unix)]
        unsafe {
            libc::raise(libc::SIGSEGV)
        };
        // SAFETY: none. Nothing is mapped at this address, and the write ends the process, which
        // is what this is for.
        #[cfg(windows)]
        unsafe {
            std::ptr::write_volatile(std::ptr::without_provenance_mut::<u8>(16), 1)
        };
        // Keep this function's frame: without it the call above could be a jump.
        std::hint::black_box(());
    }

    /// Crash on a Rust thread. On Unix with the handler on that thread's signal stack, where
    /// SpiderMonkey's own handler puts it in the browser.
    fn crash() {
        super::install();
        // SAFETY: `action` is read from the system and given back with two flags more.
        #[cfg(unix)]
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            assert_eq!(
                libc::sigaction(libc::SIGSEGV, std::ptr::null(), &mut action),
                0
            );
            action.sa_flags |= libc::SA_ONSTACK | libc::SA_NODEFER;
            assert_eq!(
                libc::sigaction(libc::SIGSEGV, &action, std::ptr::null_mut()),
                0
            );
        }
        let _ = thread::Builder::new()
            .name("WW:https://example.org/private".to_owned())
            .spawn(the_function_that_crashes)
            .expect("a thread")
            .join();
    }

    /// The command that runs the test `name` again, as the run that crashes.
    fn second_run(name: &str) -> Command {
        let mut command = Command::new(env::current_exe().expect("this program"));
        command
            .args([
                "--exact",
                &format!("crash_handler::tests::{name}"),
                "--nocapture",
            ])
            .env(CRASH, "1");
        command
    }

    /// Run the test `name` again, as the run that crashes, check how it ended and give what it
    /// wrote.
    fn crashed_run(name: &str) -> String {
        let output = second_run(name).output().expect("the second run");
        let error = String::from_utf8_lossy(&output.stderr).into_owned();
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            assert_eq!(output.status.signal(), Some(libc::SIGSEGV), "{error}");
            assert!(
                error.contains("Caught signal 11 in thread \"WW\"\n"),
                "{error}"
            );
        }
        #[cfg(windows)]
        {
            assert_eq!(
                output.status.code(),
                Some(0xc000_0005_u32 as i32),
                "{error}"
            );
            assert!(
                error.contains("Caught exception 0xc0000005 in thread \"WW\"\n"),
                "{error}"
            );
        }
        assert!(!error.contains("example.org"), "{error}");
        error
    }

    #[test]
    fn a_crash_writes_the_stack_from_a_signal_stack() {
        if env::var_os(CRASH).is_some() {
            crash();
            return;
        }
        let error = crashed_run("a_crash_writes_the_stack_from_a_signal_stack");
        assert!(error.contains("the_function_that_crashes"), "{error}");
    }

    /// Under the lockdown no name can be read (issue #2005): the frames say where they are in
    /// the program, and that place leads back to the function.
    #[test]
    fn a_crash_without_names_writes_where_each_frame_is() {
        if env::var_os(CRASH).is_some() {
            WITHOUT_NAMES.store(true, Ordering::SeqCst);
            crash();
            return;
        }
        let error = crashed_run("a_crash_without_names_writes_where_each_frame_is");
        assert!(!error.contains("the_function_that_crashes"), "{error}");

        // The run that crashed did this in `install`.
        #[cfg(target_os = "linux")]
        crate::backtrace::remember_program();
        let mut buffer = [0; PLACE_CAPACITY];
        let function = the_function_that_crashes as fn() as *mut std::ffi::c_void;
        let start = place(function, &mut buffer).expect("the place of a function");
        let start = std::str::from_utf8(start).expect("a name in UTF-8");
        let (file, start) = start.rsplit_once("+0x").expect("a place");
        assert!(!file.contains(['/', '\\']), "{file}");
        let start = usize::from_str_radix(start, 16).expect("a number");
        let prefix = format!("{file}+0x");
        let inside = error.lines().any(|line| {
            line.split_once(&prefix)
                .and_then(|(_, offset)| usize::from_str_radix(offset.trim(), 16).ok())
                .is_some_and(|offset| offset > start && offset < start + 0x200)
        });
        assert!(inside, "no frame in {file} at 0x{start:x}:\n{error}");
    }

    /// A filter that never gets through its trace, as one that waits for a lock which is not
    /// given back: the process still ends, with the exception's code.
    #[cfg(windows)]
    #[test]
    fn a_filter_that_waits_for_ever_does_not_keep_the_process() {
        if env::var_os(CRASH).is_some() {
            super::FILTER_WAITS.store(true, Ordering::SeqCst);
            crash();
            return;
        }
        let mut child = second_run("a_filter_that_waits_for_ever_does_not_keep_the_process")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the second run");
        let started = Instant::now();
        while child.try_wait().expect("its state").is_none() {
            if started.elapsed() > Duration::from_secs(45) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the crashed process did not end");
            }
            thread::sleep(Duration::from_millis(100));
        }
        let took = started.elapsed();
        let output = child.wait_with_output().expect("its output");
        let error = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(0xc000_0005_u32 as i32),
            "{error}"
        );
        assert!(error.contains("Caught exception 0xc0000005"), "{error}");
        assert!(took >= super::TRACE_TIME_LIMIT, "{took:?}\n{error}");
    }

    /// Once the trace is written the time limit is over: a filter that was set before this one,
    /// and takes longer than the limit, ends the process the way it chooses.
    #[cfg(windows)]
    #[test]
    fn a_former_filter_that_outlasts_the_limit_is_not_cut_off() {
        use windows_sys::Win32::System::Diagnostics::Debug::{
            EXCEPTION_POINTERS, SetUnhandledExceptionFilter,
        };
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};

        unsafe extern "system" fn outlasts_the_limit(_: *const EXCEPTION_POINTERS) -> i32 {
            thread::sleep(super::TRACE_TIME_LIMIT + Duration::from_secs(2));
            // SAFETY: ends this process.
            unsafe { TerminateProcess(GetCurrentProcess(), 7) };
            0
        }

        if env::var_os(CRASH).is_some() {
            // SAFETY: a function of the type that the system calls.
            unsafe { SetUnhandledExceptionFilter(Some(outlasts_the_limit)) };
            crash();
            return;
        }
        let output = second_run("a_former_filter_that_outlasts_the_limit_is_not_cut_off")
            .output()
            .expect("the second run");
        let error = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(7), "{error}");
        assert!(error.contains("the_function_that_crashes"), "{error}");
    }
}
