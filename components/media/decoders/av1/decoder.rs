// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The calls into `rav1d`, whose interface is the C one of dav1d.

use std::ffi::c_int;
use std::fmt;
use std::mem::{self, MaybeUninit};
use std::ptr::{self, NonNull};

use rav1d::include::dav1d::data::Dav1dData;
use rav1d::include::dav1d::dav1d::{Dav1dContext, Dav1dLogger, Dav1dSettings};
use rav1d::include::dav1d::picture::Dav1dPicture;
use rav1d::src::lib::{
    dav1d_close, dav1d_data_create, dav1d_data_unref, dav1d_default_settings, dav1d_flush,
    dav1d_get_picture, dav1d_open, dav1d_picture_unref, dav1d_send_data,
};

/// The most pixels that a picture may have: 8192 by 4320.
const PIXEL_LIMIT: u32 = 8192 * 4320;
/// Threads of one decoder, and pictures that it works on at once. `rav1d` would take one thread
/// for each processor, and hold more pictures for it. Neither may be 1, on a computer with one
/// processor either: `rav1d` 1.1.0 then ends the process at every broken picture (mended after
/// that release).
const THREADS: c_int = 4;
const PICTURES_IN_WORK: c_int = 2;
const AGAIN: c_int = -libc::EAGAIN;

/// What `rav1d` answered.
#[derive(Debug)]
pub struct Error(pub c_int);

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "the AV1 decoder failed with {}", self.0)
    }
}

impl std::error::Error for Error {}

/// A decoded picture, in the memory of the decoder: nothing is copied.
pub struct Picture(Dav1dPicture);

impl Picture {
    pub fn width(&self) -> usize {
        self.0.p.w as usize
    }

    pub fn height(&self) -> usize {
        self.0.p.h as usize
    }

    /// What [`Decoder::decode`] was told of the packet that holds this picture.
    pub fn timestamp(&self) -> i64 {
        self.0.m.timestamp
    }

    /// The matrix coefficients of the sequence header (ITU-T H.273), and whether the samples use
    /// the full range.
    pub fn colour(&self) -> (u32, bool) {
        // SAFETY: the header of a decoded picture lives as long as the picture.
        self.0.seq_hdr.map_or((2, false), |header| unsafe {
            let header = header.as_ref();
            (header.mtrx, header.color_range != 0)
        })
    }

    /// 8, 10 or 12. A sample of more than 8 bits takes two bytes.
    pub fn bit_depth(&self) -> u8 {
        self.0.p.bpc as u8
    }

    /// The width and height of a plane: 0 is luma, 1 and 2 are chroma. `None` for the chroma of
    /// a grey picture.
    pub fn plane_size(&self, plane: usize) -> Option<(usize, usize)> {
        let (width, height) = (self.width(), self.height());
        // The layouts of dav1d: grey, 4:2:0, 4:2:2, 4:4:4.
        match (plane, self.0.p.layout) {
            (0, _) | (1 | 2, 3) => Some((width, height)),
            (1 | 2, 1) => Some((width.div_ceil(2), height.div_ceil(2))),
            (1 | 2, 2) => Some((width.div_ceil(2), height)),
            _ => None,
        }
    }

    /// The bytes of one row of a plane.
    pub fn row(&self, plane: usize, row: usize) -> Option<&[u8]> {
        let (width, height) = self.plane_size(plane)?;
        if row >= height {
            return None;
        }
        let start = self.0.data[plane]?.as_ptr().cast::<u8>();
        let stride = self.0.stride[usize::from(plane > 0)];
        let bytes = width * if self.bit_depth() > 8 { 2 } else { 1 };
        // SAFETY: a row that a plane of this size has. The plane lives until the picture is
        // given back, which is when `self` is dropped.
        Some(unsafe { std::slice::from_raw_parts(start.offset(row as isize * stride), bytes) })
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: a picture that `dav1d_get_picture` filled, given back once.
        unsafe { dav1d_picture_unref(Some(NonNull::from(&mut self.0))) };
    }
}

pub struct Decoder {
    context: Dav1dContext,
}

impl Decoder {
    pub fn new() -> Result<Self, Error> {
        Self::with_pixel_limit(PIXEL_LIMIT)
    }

    fn with_pixel_limit(pixels: u32) -> Result<Self, Error> {
        let mut settings = MaybeUninit::<Dav1dSettings>::uninit();
        // SAFETY: `dav1d_default_settings` writes the whole structure.
        let mut settings = unsafe {
            dav1d_default_settings(NonNull::new_unchecked(settings.as_mut_ptr()));
            settings.assume_init()
        };
        settings.frame_size_limit = pixels;
        let processors = std::thread::available_parallelism().map_or(1, |count| count.get());
        settings.n_threads = (processors as c_int).clamp(PICTURES_IN_WORK, THREADS);
        settings.max_frame_delay = PICTURES_IN_WORK;
        // One picture for a packet, also where a file has spatial layers.
        settings.all_layers = 0;
        // Else every broken packet is written to stderr.
        // SAFETY: no callback and no cookie: nothing is called.
        settings.logger = unsafe { Dav1dLogger::new(None, None) };
        let mut context: Option<Dav1dContext> = None;
        // SAFETY: valid places for the context and the settings.
        let opened = unsafe {
            dav1d_open(
                Some(NonNull::from(&mut context)),
                Some(NonNull::from(&mut settings)),
            )
        };
        match (opened.0, context) {
            (0, Some(context)) => Ok(Self { context }),
            (error, _) => Err(Error(error)),
        }
    }

    /// Takes one packet of the container, and appends the pictures that are ready. A picture
    /// can come some packets later: [`Decoder::finish`] gives the last ones. Each picture says
    /// the `timestamp` of its packet.
    pub fn decode(
        &mut self,
        packet: &[u8],
        timestamp: i64,
        pictures: &mut Vec<Picture>,
    ) -> Result<(), Error> {
        if packet.is_empty() {
            return Ok(());
        }
        let mut data = Dav1dData::default();
        // SAFETY: `data` is empty; the room that is returned holds `packet.len()` bytes.
        unsafe {
            let room = dav1d_data_create(Some(NonNull::from(&mut data)), packet.len());
            if room.is_null() {
                return Err(Error(-libc::ENOMEM));
            }
            ptr::copy_nonoverlapping(packet.as_ptr(), room, packet.len());
        }
        data.m.timestamp = timestamp;
        let result = self.send(&mut data, pictures);
        if data.sz > 0 {
            // SAFETY: data that the decoder did not take.
            unsafe { dav1d_data_unref(Some(NonNull::from(&mut data))) };
        }
        result
    }

    /// Asks for one picture after each send. To ask again without a send tells `rav1d` that no
    /// more data comes, and it then waits for every picture in work.
    fn send(&mut self, data: &mut Dav1dData, pictures: &mut Vec<Picture>) -> Result<(), Error> {
        let mut stuck = false;
        while data.sz > 0 {
            // SAFETY: an open context, and data from `dav1d_data_create`.
            let sent =
                unsafe { dav1d_send_data(Some(self.context), Some(NonNull::from(&mut *data))) };
            if sent.0 != 0 && sent.0 != AGAIN {
                return Err(Error(sent.0));
            }
            let picture = self.picture()?;
            // It takes no data and gives no picture, twice: do not ask for ever.
            let nothing = sent.0 == AGAIN && picture.is_none();
            if nothing && stuck {
                return Err(Error(AGAIN));
            }
            stuck = nothing;
            pictures.extend(picture);
        }
        Ok(())
    }

    /// The pictures that are still in the decoder, after the last packet.
    pub fn finish(&mut self, pictures: &mut Vec<Picture>) -> Result<(), Error> {
        // The first time that there is none only says that no more data comes.
        let mut none = 0;
        while none < 2 {
            match self.picture()? {
                Some(picture) => pictures.push(picture),
                None => none += 1,
            }
        }
        Ok(())
    }

    /// Forgets everything, for a seek. The next packet must be a key frame.
    pub fn reset(&mut self) {
        // SAFETY: an open context.
        unsafe { dav1d_flush(self.context) };
    }

    fn picture(&mut self) -> Result<Option<Picture>, Error> {
        // SAFETY: an all-zero `Dav1dPicture` is the empty picture of the C interface.
        let mut picture: Dav1dPicture = unsafe { mem::zeroed() };
        // SAFETY: an open context and an empty picture.
        let result =
            unsafe { dav1d_get_picture(Some(self.context), Some(NonNull::from(&mut picture))) };
        match result.0 {
            0 => Ok(Some(Picture(picture))),
            AGAIN => Ok(None),
            error => Err(Error(error)),
        }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let mut context = Some(self.context);
        // SAFETY: the context of `dav1d_open`, closed once and not used again.
        unsafe { dav1d_close(Some(NonNull::from(&mut context))) };
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
