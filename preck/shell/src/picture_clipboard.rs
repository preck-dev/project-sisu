// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! "Copy picture" (issue #2575): the pixels that the page's process handed over go on the
//! system's clipboard. Nothing is decoded here. A private window's picture carries the marks that
//! keep it out of the clipboard's history and the cloud (rule PV2), as its copied text does.
//!
//! Packing a large picture takes about a second, so it is done on a thread of its own (issue
//! #2619), which also holds the clipboard that the picture is on.

use std::sync::{Mutex, mpsc};
use std::thread;

use servo::ClipboardImage;

type Job = Box<dyn FnOnce() + Send>;

/// The thread that copies pictures, from the first picture on.
static WRITER: Mutex<Option<(mpsc::Sender<Job>, thread::JoinHandle<()>)>> = Mutex::new(None);

/// Runs `job` on the thread that copies pictures, after those that were given to it before.
fn on_writer(job: impl FnOnce() + Send + 'static) {
    let mut writer = WRITER.lock().unwrap_or_else(|held| held.into_inner());
    if writer.is_none() {
        let (sender, jobs) = mpsc::channel::<Job>();
        let started = thread::Builder::new()
            .name("PictureClipboard".to_owned())
            .spawn(move || jobs.into_iter().for_each(|job| job()));
        match started {
            Ok(handle) => *writer = Some((sender, handle)),
            Err(error) => note!("preck-shell: could not copy a picture: {error}"),
        }
    }
    if let Some((sender, _)) = writer.as_ref() &&
        sender.send(Box::new(job)).is_err()
    {
        note!("preck-shell: could not copy a picture: the thread for it has ended");
    }
}

/// Waits until the pictures given so far are on the clipboard and lets go of it, as the window
/// does when it ends: on X11 a clipboard manager is handed what was copied then.
pub(crate) fn finish() {
    let writer = WRITER
        .lock()
        .unwrap_or_else(|held| held.into_inner())
        .take();
    if let Some((sender, handle)) = writer {
        drop(sender);
        if handle.join().is_err() {
            note!("preck-shell: the thread that copies pictures failed");
        }
    }
}

/// Returns when the pictures given so far are on the clipboard, which is still held.
#[cfg(test)]
pub(crate) fn wait() {
    let (done, waiting) = mpsc::channel();
    on_writer(move || {
        let _ = done.send(());
    });
    waiting.recv().expect("the thread that copies pictures");
}

/// Holds the thread back until what is returned is dropped.
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn hold() -> mpsc::Sender<()> {
    let (release, held) = mpsc::channel::<()>();
    on_writer(move || {
        let _ = held.recv();
    });
    release
}

/// Puts `image` on the clipboard, without waiting for that. One whose sizes do not fit its
/// pixels, or the limit, is dropped.
pub(crate) fn write(private: bool, image: ClipboardImage) {
    if !image.fits() {
        note!("preck-shell: a picture that does not fit was not copied");
        return;
    }
    on_writer(move || set(private, &image));
}

/// Linux: a PNG, which keeps transparency, on X11 and Wayland.
#[cfg(not(target_os = "windows"))]
fn set(private: bool, image: &ClipboardImage) {
    crate::private_clipboard::with_system(|system| {
        let set = system.set();
        #[cfg(target_os = "linux")]
        let set = {
            use arboard::SetExtLinux;

            if private {
                set.exclude_from_history()
            } else {
                set
            }
        };
        // No mark is known for other systems.
        #[cfg(not(target_os = "linux"))]
        let _ = private;
        let picture = arboard::ImageData {
            width: image.width as usize,
            height: image.height as usize,
            bytes: image.pixels().into(),
        };
        if let Err(error) = set.image(picture) {
            note!("preck-shell: could not copy a picture: {error}");
        }
    });
}

/// Windows is written here and not with `arboard`, which leaves the marks of a private copy off a
/// picture. The marks go on while the clipboard is still open, so that its history never sees the
/// picture without them.
#[cfg(target_os = "windows")]
fn set(private: bool, image: &ClipboardImage) {
    if let Err(error) = set_windows(private, image) {
        note!("preck-shell: could not copy a picture: {error}");
    }
}

#[cfg(target_os = "windows")]
fn set_windows(private: bool, image: &ClipboardImage) -> Result<(), String> {
    use clipboard_win::{Clipboard, formats, raw, register_format};

    let named = |name| register_format(name).ok_or_else(|| format!("no format {name}"));
    let failed = |error: clipboard_win::ErrorCode| error.to_string();

    let mut png = Vec::new();
    image::ImageEncoder::write_image(
        image::codecs::png::PngEncoder::new(&mut png),
        image.pixels(),
        image.width,
        image.height,
        image::ExtendedColorType::Rgba8,
    )
    .map_err(|error| error.to_string())?;
    let png_format = named("PNG")?;
    let bitmap = device_independent_bitmap(image.width, image.height, image.pixels());

    let _open = Clipboard::new_attempts(10).map_err(failed)?;
    raw::empty().map_err(failed)?;
    // The marks first: what follows them is never there without them.
    if private {
        for name in [
            "ExcludeClipboardContentFromMonitorProcessing",
            "CanIncludeInClipboardHistory",
            "CanUploadToCloudClipboard",
        ] {
            raw::set_without_clear(named(name)?.get(), &0u32.to_ne_bytes()).map_err(failed)?;
        }
    }
    // PNG first: programs that take the first format they know get the exact transparency.
    raw::set_without_clear(png_format.get(), &png).map_err(failed)?;
    raw::set_without_clear(formats::CF_DIBV5, &bitmap).map_err(failed)
}

/// A `CF_DIBV5` of RGBA pixels: a `BITMAPV5HEADER` of 32 bits with an alpha mask, in sRGB, then the
/// rows from the bottom (some programs cannot paste a bitmap that is given from the top), each
/// pixel as blue, green, red, alpha.
#[cfg(any(target_os = "windows", test))]
fn device_independent_bitmap(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    const HEADER: u32 = 124;
    const BITFIELDS: u32 = 3;
    const SRGB: u32 = 0x7352_4742;
    const IMAGES: u32 = 4;

    let mut bitmap = Vec::with_capacity(HEADER as usize + rgba.len());
    // Size, width, height, planes and bits, compression, bytes of the pixels, two resolutions,
    // two counts of colours, the four masks, the colour space.
    for field in [
        HEADER,
        width,
        height,
        1 | (32 << 16),
        BITFIELDS,
        rgba.len() as u32,
        0,
        0,
        0,
        0,
        0x00ff_0000,
        0x0000_ff00,
        0x0000_00ff,
        0xff00_0000,
        SRGB,
    ] {
        bitmap.extend_from_slice(&field.to_le_bytes());
    }
    // The end points and gammas, which sRGB does not use; then the intent and three unused.
    bitmap.resize(108, 0);
    bitmap.extend_from_slice(&IMAGES.to_le_bytes());
    bitmap.resize(HEADER as usize, 0);
    for row in rgba.chunks_exact(width as usize * 4).rev() {
        for pixel in row.as_chunks::<4>().0 {
            bitmap.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
    }
    bitmap
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bitmap_has_its_sizes_and_the_rows_from_the_bottom() {
        // One pixel wide, two high.
        let bitmap = device_independent_bitmap(1, 2, &[1, 2, 3, 4, 5, 6, 7, 8]);
        let field = |at: usize| u32::from_le_bytes(bitmap[at..at + 4].try_into().expect("four"));
        assert_eq!(field(0), 124);
        assert_eq!((field(4), field(8)), (1, 2));
        assert_eq!(field(20), 8);
        assert_eq!(field(52), 0xff00_0000, "the alpha mask");
        assert_eq!(bitmap.len(), 124 + 8);
        assert_eq!(bitmap[124..], [7, 6, 5, 8, 3, 2, 1, 4]);
    }
}
