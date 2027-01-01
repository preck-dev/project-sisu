// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How much memory the system has, and how much of it is free to be used.

/// In bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SystemMemory {
    pub total: u64,
    /// What programs can still get without others being written to disk.
    pub available: u64,
}

/// Asks the system. `None` if it does not say, and on systems where nobody has written this yet. A content process
/// cannot ask: its sandbox does not let it.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn system_memory() -> Option<SystemMemory> {
    read_meminfo(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

#[cfg(target_os = "windows")]
#[expect(unsafe_code)]
pub fn system_memory() -> Option<SystemMemory> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `status` is a valid structure whose length field holds its size.
    let answered = unsafe { GlobalMemoryStatusEx(&mut status) } != 0;
    answered.then_some(SystemMemory {
        total: status.ullTotalPhys,
        available: status.ullAvailPhys,
    })
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "windows")))]
pub fn system_memory() -> Option<SystemMemory> {
    None
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn read_meminfo(text: &str) -> Option<SystemMemory> {
    let bytes = |name: &str| {
        let line = text.lines().find_map(|line| line.strip_prefix(name))?;
        let kib: u64 = line.strip_suffix("kB")?.trim().parse().ok()?;
        kib.checked_mul(1024)
    };
    Some(SystemMemory {
        total: bytes("MemTotal:")?,
        available: bytes("MemAvailable:")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn meminfo_is_read() {
        let text = "MemTotal:       16000 kB\nMemFree:          100 kB\nMemAvailable:    4000 kB\n";
        let memory = SystemMemory {
            total: 16000 * 1024,
            available: 4000 * 1024,
        };
        assert_eq!(read_meminfo(text), Some(memory));
        assert_eq!(read_meminfo("MemTotal:       16000 kB\n"), None);
        assert_eq!(read_meminfo("MemTotal: x kB\nMemAvailable: 1 kB\n"), None);
    }

    #[cfg(any(target_os = "linux", target_os = "android", target_os = "windows"))]
    #[test]
    fn the_system_answers() {
        let memory = system_memory().expect("the system says how much memory it has");
        assert!(memory.available > 0 && memory.available <= memory.total);
    }
}
