/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "android")))]
pub fn install() {}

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

    PRINT_STACK.store(map_print_stack(), atomic::Ordering::SeqCst);

    fn handler(siginfo: &siginfo_t) {
        // Only print crash message and backtrace the first time, to avoid
        // infinite recursion if the printing causes another signal.
        static BEEN_HERE_BEFORE: atomic::AtomicBool = atomic::AtomicBool::new(false);
        if !BEEN_HERE_BEFORE.swap(true, atomic::Ordering::SeqCst) {
            // stderr is unbuffered, so we won’t lose output if we crash later
            // in this handler, and the std::io::stderr() call never allocates.
            // std::io::stdout() allocates the first time it’s called, which in
            // practice will often segfault (see below).
            let stderr = std::io::stderr();
            let mut stderr = stderr.lock();
            let _ = write!(&mut stderr, "Caught signal {}", siginfo.si_signo);
            if let Some(name) = thread::current().name() {
                // The threads of workers and parsers are named after an address of their page
                // (`WW:https://...`), which a log must not keep.
                let name = name.split_once(':').map_or(name, |(kind, _)| kind);
                let _ = write!(&mut stderr, " in thread \"{}\"", name);
            }
            let _ = writeln!(&mut stderr);

            // This call always allocates, which in practice will segfault if
            // we’re handling a non-main-thread (e.g. layout) segfault. Strictly
            // speaking in POSIX terms, this is also undefined behaviour.
            let mut print = || {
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

/// Map [`PRINT_STACK_SIZE`] bytes to use as a stack, above a page that stops what would run past
/// them. Null if the system refuses. The memory is only taken when a crash uses it.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn map_print_stack() -> *mut u8 {
    // SAFETY: a new anonymous mapping, of which only the first page is changed afterwards.
    unsafe {
        let page = libc::sysconf(libc::_SC_PAGESIZE) as usize;
        let mapping = libc::mmap(
            std::ptr::null_mut(),
            page + PRINT_STACK_SIZE,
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

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests {
    use std::os::unix::process::ExitStatusExt;
    use std::process::Command;
    use std::{env, thread};

    /// Set for the second run of the test, which is the one that crashes.
    const CRASH: &str = "PRECK_TEST_CRASH";

    #[inline(never)]
    fn the_function_that_crashes() {
        // SAFETY: `raise` takes a number and reads no memory of ours.
        unsafe { libc::raise(libc::SIGSEGV) };
        // Keep this function's frame: without it the call above could be a jump.
        std::hint::black_box(());
    }

    /// Crash on a Rust thread with the handler on that thread's signal stack, where
    /// SpiderMonkey's own handler puts it in the browser.
    fn crash() {
        super::install();
        // SAFETY: `action` is read from the system and given back with two flags more.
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

    #[test]
    fn a_crash_writes_the_stack_from_a_signal_stack() {
        if env::var_os(CRASH).is_some() {
            crash();
            return;
        }
        let output = Command::new(env::current_exe().expect("this program"))
            .args([
                "--exact",
                "crash_handler::tests::a_crash_writes_the_stack_from_a_signal_stack",
                "--nocapture",
            ])
            .env(CRASH, "1")
            .output()
            .expect("the second run");
        let error = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.signal(), Some(libc::SIGSEGV), "{error}");
        assert!(
            error.contains("Caught signal 11 in thread \"WW\"\n"),
            "{error}"
        );
        assert!(error.contains("the_function_that_crashes"), "{error}");
        assert!(!error.contains("example.org"), "{error}");
    }
}
