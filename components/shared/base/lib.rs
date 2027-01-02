/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

#![deny(unsafe_code)]

//! A crate to hold very common types in Servo.
//!
//! You should almost never need to add a data type to this crate. Instead look for
//! a more shared crate that has fewer dependents.

pub mod cross_process_instant;
pub mod endable;
pub mod generic_channel;
pub mod gpu_name;
#[macro_use]
pub mod id;
pub mod print_tree;
mod rope;
pub mod system_memory;
pub mod text;
pub mod threadboost;
pub mod threadpool;
mod unicode_block;

use std::fs::File;
use std::io::{self, BufReader, BufWriter};
use std::path::Path;

use log::{trace, warn};
use malloc_size_of_derive::MallocSizeOf;
pub use rope::{Rope, RopeChars, RopeIndex, RopeMovement, RopeSlice};
use serde::{Deserialize, Serialize};
use webrender_api::Epoch as WebRenderEpoch;

pub struct ReadJSONFromFileError;

pub fn read_json_from_file<T>(config_dir: &Path, filename: &str) -> Result<T, ReadJSONFromFileError>
where
    T: for<'de> Deserialize<'de>,
{
    let path = config_dir.join(filename);
    let display = path.display();

    let file = match File::open(&path) {
        Err(why) => {
            warn!("couldn't open {}: {}", display, why);
            return Err(ReadJSONFromFileError);
        },
        Ok(file) => file,
    };
    let buf_reader = BufReader::new(file);

    match serde_json::from_reader(buf_reader) {
        Ok(decoded_buffer) => Ok(decoded_buffer),
        Err(why) => {
            warn!("Could not deserialize file {}", why);
            Err(ReadJSONFromFileError)
        },
    }
}

/// Writes `data` beside the file and renames it into place, so that the file is never left half
/// written. A failure is logged and the program goes on. The file is then as it was, except where
/// [`try_write_json_to_file`] says otherwise.
pub fn write_json_to_file<T>(data: &T, config_dir: &Path, filename: &str) -> bool
where
    T: Serialize,
{
    try_write_json_to_file(data, config_dir, filename)
        .inspect_err(|why| {
            warn!(
                "couldn't write {}: {why}",
                config_dir.join(filename).display()
            )
        })
        .is_ok()
}

/// [`write_json_to_file`] for a caller that logs the failure itself, such as one that tries
/// again and again.
///
/// An error does not always mean the old content: on Windows the new content can be in place
/// and yet not known to be on the disk.
pub fn try_write_json_to_file<T>(data: &T, config_dir: &Path, filename: &str) -> io::Result<()>
where
    T: Serialize,
{
    let path = config_dir.join(filename);
    let display = path.display();
    let temporary = config_dir.join(format!("{filename}.new"));

    let written = File::create(&temporary).and_then(|file| {
        let mut writer = BufWriter::new(file);
        serde_json::to_writer_pretty(&mut writer, data)?;
        writer.into_inner()?.sync_all()?;
        rename_into_place(&temporary, &path)
    });
    if written.is_ok() {
        trace!("successfully wrote to {display}");
    }
    // The change of name is on the disk once the folder is; on Windows the rename itself is
    // written through. Some file systems cannot sync a folder: the file is in place all the
    // same, so it counts as written.
    #[cfg(unix)]
    if written.is_ok() &&
        let Err(why) = File::open(config_dir).and_then(|folder| folder.sync_all())
    {
        warn!("couldn't sync the folder of {display}: {why}");
    }
    written
}

#[cfg(not(windows))]
fn rename_into_place(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::rename(from, to)
}

/// `std::fs::rename` does not wait for the disk on Windows: after a power cut the old file could
/// be back. But it can replace a file that another program holds open and lets be deleted, as
/// scanners and indexers do, where `MoveFileExW` is refused. So a refusal falls back to it, and
/// the new content is in place. Nothing says that this rename is on the disk, also not after a
/// sync of the file, so it is still an error: a later call writes the file through.
#[cfg(windows)]
#[expect(unsafe_code)]
fn rename_into_place(from: &Path, to: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };

    let wide_from = wide_path(from)?;
    let wide_to = wide_path(to)?;
    // SAFETY: both are strings of UTF-16 that end in a zero and live across the call.
    let moved = unsafe {
        MoveFileExW(
            wide_from.as_ptr(),
            wide_to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved != 0 {
        return Ok(());
    }
    let why = io::Error::last_os_error();
    if why.kind() != io::ErrorKind::PermissionDenied {
        return Err(why);
    }
    std::fs::rename(from, to)?;
    Err(io::Error::new(
        why.kind(),
        format!("replaced, but maybe not on the disk yet: {why}"),
    ))
}

/// The path as the system's calls take it. A long one needs the prefix that the standard
/// library adds for its own calls.
#[cfg(windows)]
fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;

    let mut wide: Vec<u16> = std::path::absolute(path)?
        .as_os_str()
        .encode_wide()
        .collect();
    // `MAX_PATH` is 260, the ending zero included.
    if wide.len() >= 248 && !wide.starts_with(&[b'\\' as u16, b'\\' as u16, b'?' as u16]) {
        let (skipped, prefix) = if wide.starts_with(&[b'\\' as u16, b'\\' as u16]) {
            (2, r"\\?\UNC\")
        } else {
            (0, r"\\?\")
        };
        wide.splice(..skipped, prefix.encode_utf16());
    }
    wide.push(0);
    Ok(wide)
}

/// A struct for denoting the age of messages; prevents race conditions.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    Deserialize,
    Eq,
    Hash,
    Ord,
    PartialEq,
    PartialOrd,
    Serialize,
    MallocSizeOf,
)]
pub struct Epoch(pub u32);

impl Epoch {
    pub fn next(&self) -> Self {
        Self(self.0 + 1)
    }
}

impl From<Epoch> for WebRenderEpoch {
    fn from(val: Epoch) -> Self {
        WebRenderEpoch(val.0)
    }
}

pub trait WebRenderEpochToU16 {
    fn as_u16(&self) -> u16;
}

impl WebRenderEpochToU16 for WebRenderEpoch {
    /// The value of this [`Epoch`] as a u16 value. Note that if this Epoch's
    /// value is more than u16::MAX, then the return value will be modulo
    /// u16::MAX.
    fn as_u16(&self) -> u16 {
        (self.0 % u16::MAX as u32) as u16
    }
}
