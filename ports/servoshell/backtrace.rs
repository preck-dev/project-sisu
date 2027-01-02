/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Similar to `println!("{:?}", Backtrace::new())`, but doesn’t allocate.
//!
//! Seems to fix some deadlocks: <https://github.com/servo/servo/issues/24881>
//!
//! FIXME: if/when a future version of the `backtrace` crate has
//! <https://github.com/rust-lang/backtrace-rs/pull/265>, use that instead.

use std::ffi::c_void;
use std::fmt::{self, Write};
use std::io::Write as _;

use backtrace::{BytesOrWideString, PrintFmt, SymbolName};

/// The most bytes of the text that names a frame by its place.
pub(crate) const PLACE_CAPACITY: usize = 300;

/// Set by a test, to have the trace written as a process writes it that cannot read its own
/// program.
#[cfg(test)]
pub(crate) static WITHOUT_NAMES: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[inline(never)]
pub(crate) fn print(w: &mut dyn std::io::Write) -> Result<(), std::io::Error> {
    write!(
        w,
        "{:?}",
        Print {
            print_fn_address: (print as *const ()).addr(),
            names: true,
        }
    )
}

/// As [`print`], with every frame by its place and none by its name, which allocates nothing: for
/// a crash that may have happened inside the allocator.
#[cfg(target_os = "linux")]
#[inline(never)]
pub(crate) fn print_places(w: &mut dyn std::io::Write) -> Result<(), std::io::Error> {
    write!(
        w,
        "{:?}",
        Print {
            print_fn_address: (print_places as *const ()).addr(),
            names: false,
        }
    )
}

#[cfg(target_env = "ohos")]
pub(crate) fn print_ohos() {
    // Print to `hilog`
    log::error!(
        "{:?}",
        Print {
            print_fn_address: (print as *const ()).addr(),
            names: true,
        }
    )
}

struct Print {
    /// Function pointer without provenance - do not cast back and dereference.
    print_fn_address: usize,
    /// Whether to look up the names of the frames.
    names: bool,
}

impl fmt::Debug for Print {
    fn fmt(&self, fmt: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Safety: we’re in a signal handler that is about to call `libc::_exit`.
        // Potential data races from using `*_unsynchronized` functions are perhaps
        // less bad than potential deadlocks?
        unsafe {
            let mut print_fn_frame = 0;
            let mut frame_count = 0;
            backtrace::trace_unsynchronized(|frame| {
                let found = frame.symbol_address().addr() == self.print_fn_address;
                if found {
                    print_fn_frame = frame_count;
                }
                frame_count += 1;
                !found
            });

            let mode = PrintFmt::Short;
            let mut p = print_path;
            let mut f = backtrace::BacktraceFmt::new(fmt, mode, &mut p);
            f.add_context()?;
            let mut result = Ok(());
            let mut frame_count = 0;
            backtrace::trace_unsynchronized(|frame| {
                let skip = frame_count < print_fn_frame;
                frame_count += 1;
                if skip {
                    return true;
                }

                let mut frame_fmt = f.frame();
                let mut any_name = false;
                #[cfg(test)]
                let resolve =
                    self.names && !WITHOUT_NAMES.load(std::sync::atomic::Ordering::SeqCst);
                #[cfg(not(test))]
                let resolve = self.names;
                if resolve {
                    backtrace::resolve_frame_unsynchronized(frame, |symbol| {
                        if symbol.name().is_none() {
                            return;
                        }
                        any_name = true;
                        if let Err(e) = frame_fmt.symbol(frame, symbol) {
                            result = Err(e)
                        }
                    });
                }
                // A process under the lockdown may not open its own program to read the names
                // (issue #2005). Where the frame is in its file is known from memory, and
                // `etc/crash_names.py` finds the name from that afterwards.
                if !any_name {
                    let mut buffer = [0; PLACE_CAPACITY];
                    let name = place(frame.ip(), &mut buffer).map(SymbolName::new);
                    if let Err(e) = frame_fmt.print_raw(frame.ip(), name, None, None) {
                        result = Err(e)
                    }
                }
                result.is_ok()
            });
            result?;
            f.finish()
        }
    }
}

/// The file name of the program itself, which the loader's list leaves empty.
#[cfg(target_os = "linux")]
static PROGRAM: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();

/// Keep the program's file name for [`place`], while it can still be asked for.
#[cfg(target_os = "linux")]
pub(crate) fn remember_program() {
    use std::os::unix::ffi::OsStrExt;

    if let Ok(path) = std::env::current_exe() &&
        let Some(name) = path.file_name()
    {
        let _ = PROGRAM.set(name.as_bytes().to_vec());
    }
}

/// Where `address` is in the program or library that it belongs to, written into `buffer` as
/// `file+0x1234`: the name of the file without its directory, and the distance from where it was
/// loaded. `None` for an address in no file, such as compiled script. It opens no file and does
/// not allocate.
///
/// It asks with `dl_iterate_phdr`, not `dladdr`: `dladdr` waits for the lock that a thread
/// holds while it loads a library, so a crash at that time would leave the process waiting for
/// ever. The symbol lookup above takes the lock of `dl_iterate_phdr` already.
#[cfg(target_os = "linux")]
pub(crate) fn place(address: *mut c_void, buffer: &mut [u8; PLACE_CAPACITY]) -> Option<&[u8]> {
    struct Search<'a> {
        address: usize,
        buffer: &'a mut [u8; PLACE_CAPACITY],
        used: usize,
    }

    /// Called for one loaded file after another, until it answers other than zero.
    unsafe extern "C" fn visit(
        info: *mut libc::dl_phdr_info,
        _size: libc::size_t,
        search: *mut c_void,
    ) -> libc::c_int {
        // SAFETY: the loader's record of a loaded file, and the `Search` that was handed to
        // `dl_iterate_phdr`, which nothing else uses meanwhile.
        let (info, search) = unsafe { (&*info, &mut *search.cast::<Search>()) };
        let base = info.dlpi_addr as usize;
        // SAFETY: the file's program headers, as many as the record says.
        let headers =
            unsafe { std::slice::from_raw_parts(info.dlpi_phdr, usize::from(info.dlpi_phnum)) };
        let holds_the_address = headers.iter().any(|header| {
            header.p_type == libc::PT_LOAD &&
                search
                    .address
                    .wrapping_sub(base.wrapping_add(header.p_vaddr as usize)) <
                    header.p_memsz as usize
        });
        if !holds_the_address {
            return 0;
        }
        // SAFETY: the loader's name of the file, which ends in a zero.
        let path = unsafe { std::ffi::CStr::from_ptr(info.dlpi_name) }.to_bytes();
        let file = match path.rsplit(|&byte| byte == b'/').next() {
            Some(file) if !file.is_empty() => file,
            // The program itself.
            _ => PROGRAM.get().map_or(&[][..], Vec::as_slice),
        };
        let offset = search.address.wrapping_sub(base);
        search.used = write_place(search.buffer, file, offset).map_or(0, <[u8]>::len);
        1
    }

    let mut search = Search {
        address: address.addr(),
        buffer,
        used: 0,
    };
    // SAFETY: `visit` takes what `dl_iterate_phdr` gives, does not unwind, and `search` lives
    // until the call returns. Nothing at `address` is read.
    unsafe { libc::dl_iterate_phdr(Some(visit), (&raw mut search).cast()) };
    let Search { buffer, used, .. } = search;
    (used != 0).then(|| &buffer[..used])
}

/// As above.
#[cfg(all(unix, not(target_os = "linux")))]
pub(crate) fn place(address: *mut c_void, buffer: &mut [u8; PLACE_CAPACITY]) -> Option<&[u8]> {
    // SAFETY: a `Dl_info` of zeros is a valid value, and `dladdr` only writes it. It reads no
    // memory at `address`.
    let (found, info) = unsafe {
        let mut info: libc::Dl_info = std::mem::zeroed();
        (libc::dladdr(address, &mut info), info)
    };
    if found == 0 || info.dli_fname.is_null() {
        return None;
    }
    // SAFETY: the loader's name of a loaded file, which ends in a zero.
    let path = unsafe { std::ffi::CStr::from_ptr(info.dli_fname) }.to_bytes();
    let file = path.rsplit(|&byte| byte == b'/').next()?;
    write_place(
        buffer,
        file,
        address.addr().checked_sub(info.dli_fbase.addr())?,
    )
}

/// As above.
#[cfg(windows)]
pub(crate) fn place(address: *mut c_void, buffer: &mut [u8; PLACE_CAPACITY]) -> Option<&[u8]> {
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleFileNameW, GetModuleHandleExW,
    };

    let mut module = std::ptr::null_mut();
    // SAFETY: with `FROM_ADDRESS` the second argument is an address, which is not read.
    let found = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            address.cast_const().cast::<u16>(),
            &mut module,
        )
    };
    if found == 0 {
        return None;
    }
    let mut path = [0u16; 1024];
    // SAFETY: `path` has room for as many units as are named.
    let length = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) };
    let file = path[..length as usize]
        .rsplit(|&unit| unit == u16::from(b'\\'))
        .next()?;
    let mut name = [0; 200];
    let mut rest = &mut name[..];
    for character in std::char::decode_utf16(file.iter().copied()) {
        let character = character.unwrap_or(std::char::REPLACEMENT_CHARACTER);
        let _ = write!(rest, "{character}");
    }
    let used = 200 - rest.len();
    // The handle of a module is the address that it is loaded at.
    write_place(
        buffer,
        &name[..used],
        address.addr().checked_sub(module.addr())?,
    )
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn place(_address: *mut c_void, _buffer: &mut [u8; PLACE_CAPACITY]) -> Option<&[u8]> {
    None
}

#[cfg(any(unix, windows))]
fn write_place<'a>(
    buffer: &'a mut [u8; PLACE_CAPACITY],
    file: &[u8],
    offset: usize,
) -> Option<&'a [u8]> {
    if file.is_empty() {
        return None;
    }
    let mut rest = &mut buffer[..];
    rest.write_all(file).ok()?;
    write!(rest, "+0x{offset:x}").ok()?;
    let used = PLACE_CAPACITY - rest.len();
    Some(&buffer[..used])
}

fn print_path(fmt: &mut fmt::Formatter<'_>, path: BytesOrWideString<'_>) -> fmt::Result {
    match path {
        BytesOrWideString::Bytes(mut bytes) => loop {
            match std::str::from_utf8(bytes) {
                Ok(s) => {
                    fmt.write_str(s)?;
                    break;
                },
                Err(err) => {
                    fmt.write_char(std::char::REPLACEMENT_CHARACTER)?;
                    match err.error_len() {
                        Some(len) => bytes = &bytes[err.valid_up_to() + len..],
                        None => break,
                    }
                },
            }
        },
        BytesOrWideString::Wide(wide) => {
            for c in std::char::decode_utf16(wide.iter().cloned()) {
                fmt.write_char(c.unwrap_or(std::char::REPLACEMENT_CHARACTER))?
            }
        },
    }
    Ok(())
}
