// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Processor time and memory of this process. Windows only; zero elsewhere.

pub struct Memory {
    pub peak_private: f64,
    pub peak_working_set: f64,
}

#[cfg(windows)]
pub fn cpu_seconds() -> f64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

    let mut times = [FILETIME::default(); 4];
    let [created, ended, kernel, user] = &mut times;
    // SAFETY: four valid places for the process's own times.
    unsafe { GetProcessTimes(GetCurrentProcess(), created, ended, kernel, user) }
        .expect("GetProcessTimes");
    let seconds = |t: &FILETIME| {
        ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) as f64 / 1e7
    };
    seconds(kernel) + seconds(user)
}

#[cfg(windows)]
pub fn memory() -> Memory {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;

    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: a structure of the size that is given.
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) }
        .expect("GetProcessMemoryInfo");
    Memory {
        peak_private: counters.PeakPagefileUsage as f64 / 1_048_576.0,
        peak_working_set: counters.PeakWorkingSetSize as f64 / 1_048_576.0,
    }
}

#[cfg(not(windows))]
pub fn cpu_seconds() -> f64 {
    0.0
}

#[cfg(not(windows))]
pub fn memory() -> Memory {
    Memory {
        peak_private: 0.0,
        peak_working_set: 0.0,
    }
}
