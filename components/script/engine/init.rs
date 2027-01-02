/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

#[cfg(feature = "spidermonkey")]
use js::jsapi::JSObject;
#[cfg(feature = "spidermonkey")]
use script_bindings::proxyhandler;
#[cfg(feature = "spidermonkey")]
use servo_config::pref;

use crate::dom::bindings::codegen::RegisterBindings;
#[cfg(feature = "spidermonkey")]
use crate::dom::bindings::conversions::is_dom_proxy;
#[cfg(feature = "spidermonkey")]
use crate::dom::bindings::utils::is_platform_object_static;
use crate::engine::handle::JSEngineSetup;

#[cfg(unix)]
#[expect(unsafe_code)]
fn raise_file_handle_limit() {
    // Chromium uses 8192 as the maximum number of file handles on macOS, Linux,
    // chromeOS and Android. We do the same here for all Unix systems.
    const MAX_FILE_LIMIT: libc::rlim_t = 8192;

    // Bump up our number of file descriptors to save us from impending doom caused by an onslaught
    // of iframes.
    let mut rlimit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };

    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut rlimit) } != 0 {
        warn!("Failed to get file count limit");
        return;
    }

    if rlimit.rlim_cur >= MAX_FILE_LIMIT {
        return;
    }

    rlimit.rlim_cur = match rlimit.rlim_max {
        libc::RLIM_INFINITY => MAX_FILE_LIMIT,
        _ => rlimit.rlim_max.min(MAX_FILE_LIMIT),
    };

    if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &rlimit) } != 0 {
        warn!("Failed to set file count limit");
    }
}

#[cfg(not(unix))]
fn raise_file_handle_limit() {}

// SpiderMonkey's: the memory reporter asks which objects are DOM objects. Boa has no such callback (milestone 4,
// issue 4: `boa/runtime/script_runtime.rs` says what its reporter lacks).
#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
unsafe extern "C" fn is_dom_object(obj: *mut JSObject) -> bool {
    !obj.is_null() && (is_platform_object_static(obj) || unsafe { is_dom_proxy(obj) })
}

/// Returns true if JIT is forbidden
///
/// Spidermonkey will crash if JIT is not allowed on a system, so we do a short detection
/// if jit is allowed or not.
///
/// Note: This implementation should work fine on all Linux systems, perhaps even Unix systems,
/// but for now we only enable it on OpenHarmony, since that is where it is most needed.
// SpiderMonkey's: it crashes where JIT is not allowed, so it asks first. Boa has no JIT.
#[cfg(all(feature = "spidermonkey", target_env = "ohos"))]
#[expect(unsafe_code)]
fn jit_forbidden() -> bool {
    debug!("Testing if JIT is allowed.");

    fn mem_is_writable(ptr: *mut core::ffi::c_void) -> std::io::Result<bool> {
        debug!("Testing if ptr {ptr:?} is writable");
        // Safety: This is cursed, but we can use read to determine if ptr
        // can be written to. `read` is a syscall and will return an error code
        // if ptr can't be written (instead of a segfault as with a regular access).
        // We also take care to always close `fd`.
        #[expect(unsafe_code)]
        unsafe {
            let fd = libc::open(c"/dev/zero".as_ptr(), libc::O_RDONLY);
            if fd < 0 {
                return Err(std::io::Error::last_os_error());
            }
            let writable = libc::read(fd, ptr, 1) > 0;
            if !writable {
                debug!(
                    "addr is not writable. Error: {}",
                    std::io::Error::last_os_error()
                );
            }
            libc::close(fd);
            Ok(writable)
        }
    }

    // We need to allocate at least one page, so we query the page size on the system.
    let map_size: libc::size_t = unsafe { libc::sysconf(libc::_SC_PAGESIZE) as libc::size_t };
    let flags = libc::MAP_NORESERVE | libc::MAP_PRIVATE | libc::MAP_ANON;
    // SAFETY: We mmap one anonymous page, with no special flags, so this has no safety
    // implications.
    let first_mmap = unsafe {
        libc::mmap(
            core::ptr::null_mut(),
            map_size,
            libc::PROT_NONE,
            flags,
            -1,
            0,
        )
    };
    assert_ne!(first_mmap, libc::MAP_FAILED, "mmap not allowed?");

    let remap_flags =
        libc::MAP_ANONYMOUS | libc::MAP_FIXED | libc::MAP_PRIVATE | libc::MAP_EXECUTABLE;
    // remap the page with PROT_EXEC. If this fails, JIT is not possible.
    let second_mmap = unsafe {
        libc::mmap(
            first_mmap,
            map_size,
            libc::PROT_READ | libc::PROT_EXEC,
            remap_flags,
            -1,
            0,
        )
    };
    let mut jit_forbidden = second_mmap == libc::MAP_FAILED;
    if !jit_forbidden {
        // Spidermonkey uses mprotect to make the memory writable.
        // SAFETY: We obtained the memory in question via `mmap` and are not using the memory
        // in any way.
        let res =
            unsafe { libc::mprotect(first_mmap, map_size, libc::PROT_READ | libc::PROT_WRITE) };
        if res != 0 {
            // `mprotect` failed (to add write permissions), so we presume it is because JIT is forbidden.
            jit_forbidden = true;
        } else {
            // Additionally check if `mprotect` actually succeeded in adding `PROT_WRITE`.
            // We observed before that `mprotect` silently ignores the write permission without
            // returning an error.
            let is_writable = mem_is_writable(first_mmap)
                .inspect_err(|_e| {
                    debug!("Failed to determine if JIT is allowed. Conservatively assuming it is forbidden.");
                })
                .unwrap_or(false); // writable == false -> JIT is forbidden.
            jit_forbidden = !is_writable;
        }
    }
    // Ignore the result, since there is nothing we could do if unmap failed for whatever reason.
    // SAFETY: We unmap the `mmap`ed region completely again. There is no other `munmap` call in
    // this function, and we do not have any early returns in this function.
    let _ = unsafe { libc::munmap(first_mmap, map_size) };

    jit_forbidden
}

#[cfg(all(feature = "spidermonkey", not(target_env = "ohos")))]
fn jit_forbidden() -> bool {
    false
}

/// The name of a time zone as the data in the program knows it, which the first process asks for
/// before it gives a name to other processes (issues #1932 and #1976). `None` if the data does not
/// know it.
pub fn known_time_zone(name: &str) -> Option<String> {
    let known = name_in_the_zone_data(name);
    if known.is_none() {
        // Not `warn!`: the embedder sets up logging only after the first process has started.
        let start: String = name.chars().take(64).collect();
        eprintln!("Dates of pages stay in UTC, the time zone {start:?} is not known");
    }
    known
}

#[cfg(all(feature = "boa", not(feature = "spidermonkey")))]
fn name_in_the_zone_data(name: &str) -> Option<String> {
    js::intl::known_time_zone(name).map(str::to_owned)
}

/// SpiderMonkey reads the system's zone itself; the name is for `document.lastModified`.
#[cfg(not(all(feature = "boa", not(feature = "spidermonkey"))))]
fn name_in_the_zone_data(name: &str) -> Option<String> {
    let name = name
        .strip_prefix("posix/")
        .or_else(|| name.strip_prefix("right/"))
        .unwrap_or(name);
    jiff_tzdb::get(name).map(|(name, _)| name.to_owned())
}

/// Tells the engine what `Intl` and `Date` show where a script names none (issue #1932): the locale of
/// `navigator.language` and the system's time zone, which the options hold. SpiderMonkey reads both
/// from the system itself.
#[cfg(all(feature = "boa", not(feature = "spidermonkey")))]
fn set_intl_defaults() {
    // Without a usable zone it is UTC, and the locale is set all the same.
    let time_zone = servo_config::opts::get()
        .time_zone
        .clone()
        .unwrap_or_else(|| js::intl::DEFAULT_TIME_ZONE.to_owned());
    let locale = &net_traits::get_current_locale().0;
    if let Err(error) = js::intl::set_intl_defaults(locale, &time_zone)
        .or_else(|_| js::intl::set_intl_defaults(js::intl::DEFAULT_LOCALE, &time_zone))
    {
        warn!("Intl stays in UTC, the time zone {time_zone:?} is not taken: {error}");
    }
}

#[cfg_attr(feature = "spidermonkey", expect(unsafe_code))]
#[servo_tracing::instrument(name = "script::init")]
pub fn init() -> JSEngineSetup {
    // SpiderMonkey's JIT and its proxy handlers. Boa has neither: it has no machine code to forbid, and its proxies
    // (`js::dom::proxy`) need nothing registered at start.
    #[cfg(feature = "spidermonkey")]
    {
        if pref!(js_disable_jit) || jit_forbidden() {
            let reason = if pref!(js_disable_jit) {
                "preference `js_disable_jit` is set to true"
            } else {
                "runtime test determined JIT is forbidden on this system"
            };
            warn!(
                "Disabling JIT for Javascript, since {reason}. This may cause subpar performance"
            );
            // SAFETY: This function has no particular preconditions.
            unsafe {
                js::jsapi::DisableJitBackend();
            }
        }
        proxyhandler::set_document_shadow_check(crate::dom::document::document_shadow_check);
        proxyhandler::init();
    }

    // Create the global vtables used by the (generated) DOM
    // bindings to implement JS proxies.
    RegisterBindings::RegisterProxyHandlers::<crate::DomTypeHolder>();
    RegisterBindings::InitAllStatics::<crate::DomTypeHolder>();

    // SpiderMonkey's: the memory reporter's question about DOM objects (`is_dom_object`, above).
    #[cfg(feature = "spidermonkey")]
    unsafe {
        js::glue::InitializeMemoryReporter(Some(is_dom_object));
    }

    raise_file_handle_limit();

    #[cfg(all(feature = "boa", not(feature = "spidermonkey")))]
    set_intl_defaults();

    JSEngineSetup::default()
}
