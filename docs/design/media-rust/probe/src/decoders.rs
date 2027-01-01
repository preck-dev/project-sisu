// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The way into each decoder. A build has one of them.

use crate::Sink;

/// The file: the packets of an IVF file, or its name for Media Foundation.
pub struct Input {
    #[allow(dead_code)]
    pub name: String,
    #[allow(dead_code)]
    pub packets: Vec<Vec<u8>>,
}

impl Input {
    pub fn read(name: &str) -> Input {
        let mut packets = Vec::new();
        if !cfg!(feature = "mf") {
            let data = std::fs::read(name).expect("the file");
            assert!(data.starts_with(b"DKIF"), "not an IVF file");
            let mut rest = &data[32..];
            while rest.len() >= 12 {
                let size = u32::from_le_bytes(rest[..4].try_into().unwrap()) as usize;
                packets.push(rest[12..12 + size].to_vec());
                rest = &rest[12 + size..];
            }
        }
        Input {
            name: name.to_owned(),
            packets,
        }
    }
}

#[cfg(feature = "mf")]
pub fn decode(input: &Input, d3d: bool, sink: &mut Sink) -> Result<(), String> {
    crate::mf::decode(&input.name, d3d, sink).map_err(|error| error.to_string())
}

#[cfg(feature = "rusty-vp9")]
pub fn decode(input: &Input, _: bool, sink: &mut Sink) -> Result<(), String> {
    use rusty_vp9::{Error, Vp9Decoder};

    fn drain(decoder: &mut Vp9Decoder, sink: &mut Sink) -> Result<(), String> {
        loop {
            match decoder.next_frame() {
                Ok(frame) => {
                    if sink.wants_hash() {
                        for (plane, stride) in frame.planes.iter().zip(&frame.strides) {
                            plane.chunks(*stride).for_each(|row| sink.hash_row(row));
                        }
                    }
                    sink.picture(frame.width as usize, frame.height as usize);
                },
                Err(Error::Again | Error::Eof) => return Ok(()),
                Err(error) => return Err(error.to_string()),
            }
        }
    }

    let mut decoder = Vp9Decoder::new();
    for packet in &input.packets {
        decoder.push(packet, None).map_err(|e| e.to_string())?;
        drain(&mut decoder, sink)?;
        if sink.done() {
            return Ok(());
        }
    }
    decoder.flush();
    drain(&mut decoder, sink)
}

#[cfg(feature = "vp9-mt")]
pub fn decode(input: &Input, _: bool, sink: &mut Sink) -> Result<(), String> {
    use vp9_mt::{Error, Vp9Decoder};

    fn drain(decoder: &mut Vp9Decoder, sink: &mut Sink) -> Result<(), String> {
        loop {
            match decoder.next_frame() {
                Ok(frame) => {
                    if sink.wants_hash() {
                        for (plane, stride) in frame.planes.iter().zip(&frame.strides) {
                            plane.chunks(*stride).for_each(|row| sink.hash_row(row));
                        }
                    }
                    sink.picture(frame.width as usize, frame.height as usize);
                },
                Err(Error::Again | Error::Eof) => return Ok(()),
                Err(error) => return Err(error.to_string()),
            }
        }
    }

    let mut decoder = Vp9Decoder::with_threads(0);
    for packet in &input.packets {
        decoder.push(packet, None).map_err(|e| e.to_string())?;
        drain(&mut decoder, sink)?;
        if sink.done() {
            return Ok(());
        }
    }
    decoder.flush();
    drain(&mut decoder, sink)
}

#[cfg(feature = "filmcraft-vp9")]
pub fn decode(input: &Input, _: bool, sink: &mut Sink) -> Result<(), String> {
    use filmcraft_vp9::{Decoder, Picture, Plane};

    fn give(pictures: Vec<Picture>, sink: &mut Sink) {
        for picture in pictures {
            if sink.wants_hash() {
                for (plane, stride) in [
                    (&picture.y, picture.y_stride),
                    (&picture.u, picture.uv_stride),
                    (&picture.v, picture.uv_stride),
                ] {
                    if let Plane::U8(data) = plane {
                        data.chunks(stride).for_each(|row| sink.hash_row(row));
                    }
                }
            }
            sink.picture(picture.width as usize, picture.height as usize);
        }
    }

    let mut decoder = Decoder::new();
    for (pts, packet) in input.packets.iter().enumerate() {
        give(
            decoder
                .decode(packet, pts as i64)
                .map_err(|e| e.to_string())?,
            sink,
        );
        if sink.done() {
            return Ok(());
        }
    }
    give(decoder.flush(), sink);
    Ok(())
}

#[cfg(feature = "vp9dec")]
pub fn decode(input: &Input, _: bool, sink: &mut Sink) -> Result<(), String> {
    let mut decoder = vp9dec::Decoder::new();
    for packet in &input.packets {
        for decoded in decoder.decode_frame(packet).map_err(|e| e.to_string())? {
            let Some(frame) = decoded.frame else {
                continue;
            };
            if sink.wants_hash() {
                let chroma_width = (frame.width as usize).div_ceil(2);
                for (plane, width) in [
                    (&frame.y, frame.width as usize),
                    (&frame.u, chroma_width),
                    (&frame.v, chroma_width),
                ] {
                    if let vp9dec::PlaneData::U8(data) = plane {
                        data.chunks(width).for_each(|row| sink.hash_row(row));
                    }
                }
            }
            sink.picture(frame.width as usize, frame.height as usize);
        }
        if sink.done() {
            break;
        }
    }
    Ok(())
}

#[cfg(feature = "rav1d-safe")]
pub fn decode(input: &Input, _: bool, sink: &mut Sink) -> Result<(), String> {
    use rav1d_safe::{Decoder, Frame, Planes, Settings};

    fn give(frame: Frame, sink: &mut Sink) {
        if sink.wants_hash() {
            if let Planes::Depth8(planes) = frame.planes() {
                planes.y().rows().for_each(|row| sink.hash_row(row));
                if let Some(u) = planes.u() {
                    u.rows().for_each(|row| sink.hash_row(row));
                }
                if let Some(v) = planes.v() {
                    v.rows().for_each(|row| sink.hash_row(row));
                }
            }
        }
        sink.picture(frame.width() as usize, frame.height() as usize);
    }

    let mut settings = Settings::default();
    settings.threads = 0;
    let mut decoder = Decoder::with_settings(settings).map_err(|e| e.to_string())?;
    for packet in &input.packets {
        if let Some(frame) = decoder.decode(packet).map_err(|e| e.to_string())? {
            give(frame, sink);
        }
        while let Some(frame) = decoder.get_frame().map_err(|e| e.to_string())? {
            give(frame, sink);
        }
        if sink.done() {
            return Ok(());
        }
    }
    for frame in decoder.flush().map_err(|e| e.to_string())? {
        give(frame, sink);
    }
    Ok(())
}

#[cfg(feature = "rusty-av1d")]
pub fn decode(input: &Input, _: bool, sink: &mut Sink) -> Result<(), String> {
    use rusty_av1d::{Decoder, PlanarImageComponent, Rav1dError};

    fn take(decoder: &mut Decoder, sink: &mut Sink) -> Result<bool, String> {
        match decoder.get_picture() {
            Ok(picture) => {
                let (width, height) = (picture.width() as usize, picture.height() as usize);
                if sink.wants_hash() && picture.bit_depth() == 8 {
                    for (component, w, h) in [
                        (PlanarImageComponent::Y, width, height),
                        (
                            PlanarImageComponent::U,
                            width.div_ceil(2),
                            height.div_ceil(2),
                        ),
                        (
                            PlanarImageComponent::V,
                            width.div_ceil(2),
                            height.div_ceil(2),
                        ),
                    ] {
                        let stride = picture.stride(component) as usize;
                        let plane = picture.plane(component);
                        plane
                            .chunks(stride)
                            .take(h)
                            .for_each(|row| sink.hash_row(&row[..w]));
                    }
                }
                sink.picture(width, height);
                Ok(true)
            },
            Err(Rav1dError::TryAgain) => Ok(false),
            Err(error) => Err(format!("{error:?}")),
        }
    }

    let mut decoder = Decoder::new().map_err(|e| format!("{e:?}"))?;
    for packet in &input.packets {
        let mut sent = decoder.send_data(packet.clone().into_boxed_slice(), None, None, None);
        loop {
            match sent {
                Ok(()) => break,
                Err(Rav1dError::TryAgain) => {
                    take(&mut decoder, sink)?;
                    sent = decoder.send_pending_data();
                },
                Err(error) => return Err(format!("{error:?}")),
            }
        }
        take(&mut decoder, sink)?;
        if sink.done() {
            return Ok(());
        }
    }
    while take(&mut decoder, sink)? {}
    Ok(())
}

#[cfg(feature = "rav1d")]
pub fn decode(input: &Input, _: bool, sink: &mut Sink) -> Result<(), String> {
    use std::ptr::NonNull;

    use rav1d::include::dav1d::data::Dav1dData;
    use rav1d::include::dav1d::dav1d::{Dav1dContext, Dav1dSettings};
    use rav1d::include::dav1d::picture::Dav1dPicture;
    use rav1d::src::lib::{
        dav1d_close, dav1d_data_create, dav1d_data_unref, dav1d_default_settings,
        dav1d_get_picture, dav1d_open, dav1d_picture_unref, dav1d_send_data,
    };

    /// libdav1d's EAGAIN on Windows.
    const AGAIN: i32 = -11;

    fn take(context: Dav1dContext, sink: &mut Sink) -> Result<bool, String> {
        // SAFETY: an all-zero `Dav1dPicture` is the empty picture of the C interface.
        let mut picture: Dav1dPicture = unsafe { std::mem::zeroed() };
        // SAFETY: an open context and an empty picture.
        let result = unsafe { dav1d_get_picture(Some(context), Some(NonNull::from(&mut picture))) };
        if result.0 == AGAIN {
            return Ok(false);
        }
        if result.0 != 0 {
            return Err(format!("dav1d_get_picture: {}", result.0));
        }
        let (width, height) = (picture.p.w as usize, picture.p.h as usize);
        if sink.wants_hash() && picture.p.bpc == 8 {
            let chroma = (width.div_ceil(2), height.div_ceil(2));
            for (plane, (w, h)) in [(width, height), chroma, chroma].into_iter().enumerate() {
                let stride = picture.stride[usize::from(plane > 0)];
                let start = picture.data[plane].expect("a plane").as_ptr().cast::<u8>();
                for y in 0..h {
                    // SAFETY: row `y` of a plane of this size, which lives until the unref.
                    sink.hash_row(unsafe {
                        std::slice::from_raw_parts(start.offset(y as isize * stride), w)
                    });
                }
            }
        }
        sink.picture(width, height);
        // SAFETY: a picture that `dav1d_get_picture` filled.
        unsafe { dav1d_picture_unref(Some(NonNull::from(&mut picture))) };
        Ok(true)
    }

    let mut settings = std::mem::MaybeUninit::<Dav1dSettings>::uninit();
    // SAFETY: `dav1d_default_settings` writes the whole structure.
    let mut settings = unsafe {
        dav1d_default_settings(NonNull::new(settings.as_mut_ptr()).unwrap());
        settings.assume_init()
    };
    let mut context: Option<Dav1dContext> = None;
    // SAFETY: valid places for the context and the settings.
    let opened = unsafe {
        dav1d_open(
            Some(NonNull::from(&mut context)),
            Some(NonNull::from(&mut settings)),
        )
    };
    let handle = match (opened.0, context) {
        (0, Some(value)) => value,
        _ => return Err(format!("dav1d_open: {}", opened.0)),
    };
    'packets: for packet in &input.packets {
        let mut data = Dav1dData::default();
        // SAFETY: `data` is empty; the returned room is `packet.len()` bytes.
        unsafe {
            let room = dav1d_data_create(Some(NonNull::from(&mut data)), packet.len());
            assert!(!room.is_null(), "no memory");
            std::ptr::copy_nonoverlapping(packet.as_ptr(), room, packet.len());
        }
        while data.sz > 0 {
            // SAFETY: an open context and data from `dav1d_data_create`.
            let sent = unsafe { dav1d_send_data(Some(handle), Some(NonNull::from(&mut data))) };
            if sent.0 != 0 && sent.0 != AGAIN {
                // SAFETY: data that the decoder did not take.
                unsafe { dav1d_data_unref(Some(NonNull::from(&mut data))) };
                return Err(format!("dav1d_send_data: {}", sent.0));
            }
            take(handle, sink)?;
        }
        if sink.done() {
            break 'packets;
        }
    }
    while !sink.done() && take(handle, sink)? {}
    // SAFETY: the context of `dav1d_open`, not used again.
    unsafe { dav1d_close(Some(NonNull::from(&mut context))) };
    Ok(())
}
