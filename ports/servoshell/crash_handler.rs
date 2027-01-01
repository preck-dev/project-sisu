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

/// Write the trace of an exception that nothing handles, such as a write to memory that is not
/// there. What happens to the process afterwards is what would have happened without this.
#[cfg(target_os = "windows")]
pub fn install() {
    use std::io::Write;
    use std::sync::{OnceLock, atomic};
    use std::thread;

    use windows_sys::Win32::System::Diagnostics::Debug::{
        EXCEPTION_POINTERS, LPTOP_LEVEL_EXCEPTION_FILTER, SetUnhandledExceptionFilter,
    };

    /// `EXCEPTION_CONTINUE_SEARCH`: go on as without this filter.
    const CONTINUE_SEARCH: i32 = 0;

    /// The filter that was set before this one.
    static FORMER: OnceLock<LPTOP_LEVEL_EXCEPTION_FILTER> = OnceLock::new();

    unsafe extern "system" fn filter(exception: *const EXCEPTION_POINTERS) -> i32 {
        // Once, in case the printing raises an exception of its own.
        static BEEN_HERE_BEFORE: atomic::AtomicBool = atomic::AtomicBool::new(false);
        if !BEEN_HERE_BEFORE.swap(true, atomic::Ordering::SeqCst) {
            let stderr = std::io::stderr();
            let mut stderr = stderr.lock();
            // SAFETY: the system gives the filter a valid record of the exception.
            let code = unsafe { (*(*exception).ExceptionRecord).ExceptionCode };
            let _ = write!(&mut stderr, "Caught exception 0x{:08x}", code as u32);
            if let Some(name) = thread::current().name() {
                // As below: only the part before a colon.
                let name = name.split_once(':').map_or(name, |(kind, _)| kind);
                let _ = write!(&mut stderr, " in thread \"{}\"", name);
            }
            let _ = writeln!(&mut stderr);
            let _ = crate::backtrace::print(&mut stderr);
        }
        match FORMER.get() {
            // SAFETY: the filter that the system would have called, with what it gave us.
            Some(Some(former)) => unsafe { former(exception) },
            _ => CONTINUE_SEARCH,
        }
    }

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

#[cfg(all(
    test,
    any(target_os = "macos", target_os = "linux", target_os = "windows")
))]
mod tests {
    use std::process::Command;
    use std::sync::atomic::Ordering;
    use std::{env, thread};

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

    /// Run the test `name` again, as the run that crashes, check how it ended and give what it
    /// wrote.
    fn crashed_run(name: &str) -> String {
        let output = Command::new(env::current_exe().expect("this program"))
            .args([
                "--exact",
                &format!("crash_handler::tests::{name}"),
                "--nocapture",
            ])
            .env(CRASH, "1")
            .output()
            .expect("the second run");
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
}
