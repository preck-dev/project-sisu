// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The calls into Media Foundation. Each decoder is one of its transforms (MFT): a sample goes
//! in, and what is ready comes out.

use std::ffi::c_void;
use std::marker::PhantomData;
use std::mem::{ManuallyDrop, size_of};
use std::ops::ControlFlow;
use std::{fmt, ptr};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::MediaFoundation::{
    IMFMediaBuffer, IMFMediaType, IMFSample, IMFTransform, MF_E_NOTACCEPTING,
    MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE, MF_MT_AAC_PAYLOAD_TYPE,
    MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
    MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_MINIMUM_DISPLAY_APERTURE,
    MF_MT_SUBTYPE, MF_MT_USER_DATA, MF_VERSION, MFAudioFormat_AAC, MFAudioFormat_Float,
    MFCreateAlignedMemoryBuffer, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
    MFMediaType_Audio, MFMediaType_Video, MFSTARTUP_LITE, MFShutdown, MFStartup,
    MFT_MESSAGE_COMMAND_DRAIN, MFT_MESSAGE_COMMAND_FLUSH, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_MESSAGE_TYPE,
    MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES,
    MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFVideoFormat_H264, MFVideoFormat_NV12,
};
use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TokenIsAppContainer};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{GUID, HRESULT, Interface};

use crate::avc;
use crate::nv12::{Layout, PIXEL_LIMIT, Picture};

/// `CLSID_CMSH264DecoderMFT`.
const H264_DECODER: GUID = GUID::from_u128(0x62ce7e72_4c71_4d20_b15d_452831a87d9d);
/// `CLSID_CMSAACDecMFT`.
const AAC_DECODER: GUID = GUID::from_u128(0x32d186a7_218f_4c75_8876_dd77273a8999);
/// The largest packet that is given to a decoder, as large as the reader lets one be.
const PACKET_LIMIT: usize = 16 * 1024 * 1024;
/// How often in a row a decoder may change what it gives before it gives something.
const CHANGES_IN_A_ROW: u32 = 4;

// COM from `combase.dll`, where it is. The `windows` crate takes these three from `ole32.dll`,
// which brings the window system with it: a process under `no-win32k` that imports it does not
// start (`0xC0000142`), and one that loads it later cannot.
#[link(name = "combase.dll", kind = "raw-dylib", modifiers = "+verbatim")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *const c_void, model: u32) -> HRESULT;
    fn CoCreateInstance(
        class: *const GUID,
        outer: *mut c_void,
        context: u32,
        interface: *const GUID,
        object: *mut *mut c_void,
    ) -> HRESULT;
    fn CoUninitialize();
}

#[derive(Debug)]
pub enum Error {
    /// This process is not in an AppContainer, so no decoder is made in it.
    NotInAppContainer,
    /// What was given to the decoder is not what it takes.
    Input,
    /// What the decoder says it gives is more than the limit, or makes no sense.
    Output,
    /// The caller asked for no more.
    Stopped,
    /// A call of Windows that failed. Only its code is kept: the COM object that can come with
    /// it must not outlive COM on this thread.
    Windows(HRESULT),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotInAppContainer => {
                write!(formatter, "Windows' decoders run in an AppContainer only")
            },
            Error::Input => write!(formatter, "the decoder does not take this input"),
            Error::Output => write!(formatter, "the decoder's output is over a limit"),
            Error::Stopped => write!(formatter, "the caller stopped the decoder"),
            Error::Windows(code) => {
                write!(
                    formatter,
                    "Windows' decoder: {} ({:#010x})",
                    code.message(),
                    code.0
                )
            },
        }
    }
}

impl std::error::Error for Error {}

impl From<windows::core::Error> for Error {
    fn from(error: windows::core::Error) -> Error {
        Error::Windows(error.code())
    }
}

/// COM and Media Foundation, started for one thread. Only here do decoders come from, and the
/// decoders do not outlive it.
pub struct MediaFoundation(
    // Not sent to another thread: COM was started for this one.
    PhantomData<*const ()>,
);

impl MediaFoundation {
    /// Fails in a process that is not in an AppContainer.
    pub fn start() -> Result<MediaFoundation, Error> {
        if !in_app_container()? {
            return Err(Error::NotInAppContainer);
        }
        // SAFETY: a plain call; each success is matched by `CoUninitialize` on this thread.
        unsafe { CoInitializeEx(ptr::null(), COINIT_MULTITHREADED.0 as u32) }.ok()?;
        // SAFETY: a plain call; a success is matched by `MFShutdown`.
        let started = unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }.map_err(Error::from);
        if let Err(error) = started {
            // SAFETY: COM was started above.
            unsafe { CoUninitialize() };
            return Err(error);
        }
        Ok(MediaFoundation(PhantomData))
    }
}

impl Drop for MediaFoundation {
    fn drop(&mut self) {
        // SAFETY: both were started by `start` on this thread, and every decoder that borrowed
        // `self` is gone.
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

fn in_app_container() -> windows::core::Result<bool> {
    let mut token = HANDLE::default();
    let mut answer = 0u32;
    let mut length = 0;
    // SAFETY: valid places of the sizes that are named; the token is closed once.
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        let asked = GetTokenInformation(
            token,
            TokenIsAppContainer,
            Some(ptr::from_mut(&mut answer).cast()),
            size_of::<u32>() as u32,
            &mut length,
        );
        let _ = CloseHandle(token);
        asked?;
    }
    Ok(answer != 0)
}

/// What the two decoders share: a transform with one stream in and one out.
struct Transform(IMFTransform);

impl Transform {
    fn new(class: &GUID) -> Result<Transform, Error> {
        // SAFETY: COM is started, as every caller borrows `MediaFoundation`.
        // A success gives one reference to the interface that was asked for, which
        // `from_raw` takes over.
        let transform = unsafe {
            let mut object = ptr::null_mut();
            CoCreateInstance(
                class,
                ptr::null_mut(),
                CLSCTX_INPROC_SERVER.0,
                &IMFTransform::IID,
                &mut object,
            )
            .ok()?;
            IMFTransform::from_raw(object)
        };
        Ok(Transform(transform))
    }

    fn tell(&self, message: MFT_MESSAGE_TYPE) -> Result<(), Error> {
        // SAFETY: a message without an argument.
        unsafe { self.0.ProcessMessage(message, 0) }?;
        Ok(())
    }

    /// Forgets all that the transform holds.
    fn flush(&self) -> Result<(), Error> {
        self.tell(MFT_MESSAGE_COMMAND_FLUSH)?;
        self.tell(MFT_MESSAGE_NOTIFY_START_OF_STREAM)
    }

    /// Takes the first output type of `subtype` that the decoder offers.
    fn choose_output(&self, subtype: GUID) -> Result<IMFMediaType, Error> {
        for index in 0.. {
            // SAFETY: plain calls on COM objects. The list ends with an error.
            unsafe {
                let offered = self.0.GetOutputAvailableType(0, index)?;
                if offered.GetGUID(&MF_MT_SUBTYPE)? == subtype {
                    self.0.SetOutputType(0, &offered, 0)?;
                    return Ok(offered);
                }
            }
        }
        Err(Error::Output)
    }

    /// One output, if the decoder has one. `changed` is called when the decoder changes what it
    /// gives, and must choose the type again.
    fn take(
        &self,
        mut changed: impl FnMut() -> Result<(), Error>,
    ) -> Result<Option<IMFSample>, Error> {
        for _ in 0..=CHANGES_IN_A_ROW {
            // SAFETY: a plain call.
            let info = unsafe { self.0.GetOutputStreamInfo(0) }?;
            let provides = (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 |
                MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32;
            let ours = if info.dwFlags & provides == 0 {
                if u64::from(info.cbSize) > PIXEL_LIMIT * 2 {
                    return Err(Error::Output);
                }
                // SAFETY: plain calls that make COM objects. The alignment is given as
                // Windows takes it, one less than the number of bytes.
                unsafe {
                    let buffer = match info.cbAlignment {
                        0 => MFCreateMemoryBuffer(info.cbSize)?,
                        bytes => MFCreateAlignedMemoryBuffer(info.cbSize, bytes - 1)?,
                    };
                    let sample = MFCreateSample()?;
                    sample.AddBuffer(&buffer)?;
                    Some(sample)
                }
            } else {
                None
            };
            let mut output = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: ManuallyDrop::new(ours),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            }];
            let mut status = 0;
            // SAFETY: one buffer structure for the one stream. What it holds is taken out
            // right after, once, whatever the call says.
            let (result, sample) = unsafe {
                let result = self.0.ProcessOutput(0, &mut output, &mut status);
                drop(ManuallyDrop::take(&mut output[0].pEvents));
                (result, ManuallyDrop::take(&mut output[0].pSample))
            };
            match result {
                Ok(()) => return Ok(sample),
                Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => changed()?,
                Err(error) => return Err(error.into()),
            }
        }
        Err(Error::Output)
    }

    /// Gives `packet` to the decoder. `ready` takes what comes out, and is also called when
    /// the decoder wants to be emptied before it takes more.
    fn send(
        &self,
        packet: &[u8],
        time: i64,
        mut ready: impl FnMut() -> Result<bool, Error>,
    ) -> Result<(), Error> {
        let length = u32::try_from(packet.len()).map_err(|_| Error::Input)?;
        if packet.is_empty() || packet.len() > PACKET_LIMIT {
            return Err(Error::Input);
        }
        // SAFETY: a locked buffer holds `largest` bytes at `data`. That `data` is not null and
        // that `largest` is enough is checked before the packet is written.
        let sample = unsafe {
            let buffer = MFCreateMemoryBuffer(length)?;
            let mut data = ptr::null_mut();
            let mut largest = 0;
            buffer.Lock(&mut data, Some(&mut largest), None)?;
            if data.is_null() || length > largest {
                buffer.Unlock()?;
                return Err(Error::Output);
            }
            ptr::copy_nonoverlapping(packet.as_ptr(), data, packet.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(length)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(time)?;
            sample
        };
        loop {
            // SAFETY: a sample with one buffer, on the one stream.
            match unsafe { self.0.ProcessInput(0, &sample, 0) } {
                Ok(()) => break,
                // Full: it must give something first. If it gives nothing, it is stuck.
                Err(error) if error.code() == MF_E_NOTACCEPTING => {
                    if !ready()? {
                        return Err(error.into());
                    }
                },
                Err(error) => return Err(error.into()),
            }
        }
        while ready()? {}
        Ok(())
    }

    /// Says that no more input comes, and takes all that is left.
    fn drain(&self, mut ready: impl FnMut() -> Result<bool, Error>) -> Result<(), Error> {
        self.tell(MFT_MESSAGE_NOTIFY_END_OF_STREAM)?;
        self.tell(MFT_MESSAGE_COMMAND_DRAIN)?;
        while ready()? {}
        self.tell(MFT_MESSAGE_NOTIFY_START_OF_STREAM)
    }
}

/// The bytes of a sample, in one piece, for as long as `read` runs.
fn read_sample<T>(sample: &IMFSample, read: impl FnOnce(&[u8]) -> T) -> Result<T, Error> {
    // SAFETY: a locked buffer holds `length` bytes at `data` until it is unlocked, which is
    // after the last use of the slice. A slice is made only of an address that is not null and
    // of no more than the buffer's largest length; for no bytes, Windows' address is not used.
    unsafe {
        let buffer: IMFMediaBuffer = sample.ConvertToContiguousBuffer()?;
        let mut data = ptr::null_mut();
        let mut largest = 0;
        let mut length = 0;
        buffer.Lock(&mut data, Some(&mut largest), Some(&mut length))?;
        let bytes: Option<&[u8]> = if length == 0 {
            Some(&[])
        } else if data.is_null() || length > largest {
            None
        } else {
            Some(std::slice::from_raw_parts(data, length as usize))
        };
        let value = bytes.map(read).ok_or(Error::Output);
        buffer.Unlock()?;
        value
    }
}

/// Windows' H.264 decoder, on the processor.
pub struct H264Decoder<'a> {
    transform: Transform,
    config: avc::Config,
    /// Where the picture lies, from the output type that was chosen last.
    layout: Layout,
    /// Whether the decoder has the parameter sets.
    started: bool,
    _media_foundation: PhantomData<&'a MediaFoundation>,
}

impl<'a> H264Decoder<'a> {
    /// `avcc` is the box of that name, `width` and `height` are what the container says.
    pub fn new(
        _: &'a MediaFoundation,
        avcc: &[u8],
        width: u32,
        height: u32,
    ) -> Result<H264Decoder<'a>, Error> {
        let config = avc::Config::parse(avcc).ok_or(Error::Input)?;
        if u64::from(width) * u64::from(height) > PIXEL_LIMIT {
            return Err(Error::Input);
        }
        let transform = Transform::new(&H264_DECODER)?;
        // SAFETY: plain calls on COM objects.
        unsafe {
            let input = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            if width > 0 && height > 0 {
                input.SetUINT64(
                    &MF_MT_FRAME_SIZE,
                    u64::from(width) << 32 | u64::from(height),
                )?;
            }
            transform.0.SetInputType(0, &input, 0)?;
        }
        let layout = choose_picture(&transform)?;
        transform.tell(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING)?;
        transform.tell(MFT_MESSAGE_NOTIFY_START_OF_STREAM)?;
        Ok(H264Decoder {
            transform,
            config,
            layout,
            started: false,
            _media_foundation: PhantomData,
        })
    }

    /// Takes one sample of the file, with the time at which its picture is to be shown (the
    /// presentation time, not the decode time that our MP4 reader gives) in units of 100 ns.
    /// A picture can come some samples later: [`H264Decoder::finish`] gives the last ones.
    ///
    /// `ready` gets each picture as it comes, so that no more than one is held here: one sample
    /// of a hostile file can hold very many. If it says [`ControlFlow::Break`], the call fails
    /// with [`Error::Stopped`] and the decoder is flushed.
    pub fn decode(
        &mut self,
        sample: &[u8],
        time: i64,
        mut ready: impl FnMut(Picture) -> ControlFlow<()>,
    ) -> Result<(), Error> {
        let stream = self
            .config
            .annex_b(sample, !self.started)
            .ok_or(Error::Input)?;
        let Self {
            transform, layout, ..
        } = self;
        let sent = transform.send(&stream, time, || picture(transform, layout, &mut ready));
        self.started = true;
        self.flush_if_stopped(sent)
    }

    /// Gives `ready` the pictures that the decoder still holds, as [`H264Decoder::decode`] does.
    pub fn finish(
        &mut self,
        mut ready: impl FnMut(Picture) -> ControlFlow<()>,
    ) -> Result<(), Error> {
        let Self {
            transform, layout, ..
        } = self;
        let drained = transform.drain(|| picture(transform, layout, &mut ready));
        self.flush_if_stopped(drained)
    }

    /// Forgets what it holds, for a seek. The next sample must be a key frame.
    pub fn flush(&mut self) -> Result<(), Error> {
        self.started = false;
        self.transform.flush()
    }

    fn flush_if_stopped(&mut self, result: Result<(), Error>) -> Result<(), Error> {
        if let Err(Error::Stopped) = result {
            self.flush()?;
        }
        result
    }
}

/// Gives `ready` one picture if the decoder has one.
fn picture(
    transform: &Transform,
    layout: &mut Layout,
    ready: &mut impl FnMut(Picture) -> ControlFlow<()>,
) -> Result<bool, Error> {
    let sample = transform.take(|| {
        *layout = choose_picture(transform)?;
        Ok(())
    })?;
    let Some(sample) = sample else {
        return Ok(false);
    };
    // SAFETY: a plain call.
    let time = unsafe { sample.GetSampleTime() }?;
    let picture = read_sample(&sample, |data| layout.picture(data, time))?;
    match ready(picture.ok_or(Error::Output)?) {
        ControlFlow::Continue(()) => Ok(true),
        ControlFlow::Break(()) => Err(Error::Stopped),
    }
}

fn choose_picture(transform: &Transform) -> Result<Layout, Error> {
    let chosen = transform.choose_output(MFVideoFormat_NV12)?;
    // SAFETY: plain calls; the blob is written into the array, whose length is passed with it.
    unsafe {
        let size = chosen.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (width, rows) = ((size >> 32) as usize, (size & 0xffff_ffff) as usize);
        if (width as u64).saturating_mul(rows as u64) > PIXEL_LIMIT {
            return Err(Error::Output);
        }
        let stride = chosen
            .GetUINT32(&MF_MT_DEFAULT_STRIDE)
            .map_or(width, |stride| stride as usize);
        let mut layout = Layout {
            stride,
            rows,
            left: 0,
            top: 0,
            width,
            height: rows,
        };
        // The part that is shown, an `MFVideoArea`: two offsets of a fraction and a whole
        // number each, then the width and the height.
        let mut area = [0u8; 16];
        if chosen
            .GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut area, None)
            .is_ok()
        {
            let whole = |at: usize| usize::from(u16::from_le_bytes([area[at], area[at + 1]]));
            let long = |at: usize| {
                u32::from_le_bytes([area[at], area[at + 1], area[at + 2], area[at + 3]]) as usize
            };
            (layout.left, layout.top) = (whole(2), whole(6));
            (layout.width, layout.height) = (long(8), long(12));
        }
        Ok(layout)
    }
}

/// One piece of decoded sound.
#[derive(Debug)]
pub struct Pcm {
    /// Samples a second and channels, as the decoder says them.
    pub rate: u32,
    pub channels: u32,
    /// The samples, the channels in turns.
    pub samples: Vec<f32>,
}

/// Windows' AAC decoder.
pub struct AacDecoder<'a> {
    transform: Transform,
    rate: u32,
    channels: u32,
    _media_foundation: PhantomData<&'a MediaFoundation>,
}

impl<'a> AacDecoder<'a> {
    /// `config` is the `AudioSpecificConfig` of the file (ISO/IEC 14496-3), `rate` and
    /// `channels` are what the container says.
    pub fn new(
        _: &'a MediaFoundation,
        config: &[u8],
        rate: u32,
        channels: u32,
    ) -> Result<AacDecoder<'a>, Error> {
        if config.len() < 2 || config.len() > 64 {
            return Err(Error::Input);
        }
        // What follows the `WAVEFORMATEX` of a `HEAACWAVEINFO`: raw frames (payload type 0),
        // no profile named, then the configuration.
        let mut user_data = vec![0u8; 12];
        user_data.extend_from_slice(config);
        let transform = Transform::new(&AAC_DECODER)?;
        // SAFETY: plain calls on COM objects.
        unsafe {
            let input = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
            input.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            input.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate)?;
            input.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, channels)?;
            input.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
            input.SetBlob(&MF_MT_USER_DATA, &user_data)?;
            transform.0.SetInputType(0, &input, 0)?;
        }
        let (rate, channels) = choose_sound(&transform)?;
        transform.tell(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING)?;
        transform.tell(MFT_MESSAGE_NOTIFY_START_OF_STREAM)?;
        Ok(AacDecoder {
            transform,
            rate,
            channels,
            _media_foundation: PhantomData,
        })
    }

    /// Takes one raw frame of the file. `ready` gets each piece of sound as it comes; if it
    /// says [`ControlFlow::Break`], the call fails with [`Error::Stopped`] and the decoder is
    /// flushed.
    pub fn decode(
        &mut self,
        frame: &[u8],
        time: i64,
        mut ready: impl FnMut(Pcm) -> ControlFlow<()>,
    ) -> Result<(), Error> {
        let Self {
            transform,
            rate,
            channels,
            ..
        } = self;
        let sent = transform.send(frame, time, || sound(transform, rate, channels, &mut ready));
        self.flush_if_stopped(sent)
    }

    /// Gives `ready` the sound that the decoder still holds, as [`AacDecoder::decode`] does.
    pub fn finish(&mut self, mut ready: impl FnMut(Pcm) -> ControlFlow<()>) -> Result<(), Error> {
        let Self {
            transform,
            rate,
            channels,
            ..
        } = self;
        let drained = transform.drain(|| sound(transform, rate, channels, &mut ready));
        self.flush_if_stopped(drained)
    }

    /// Forgets what it holds, for a seek.
    pub fn flush(&mut self) -> Result<(), Error> {
        self.transform.flush()
    }

    fn flush_if_stopped(&mut self, result: Result<(), Error>) -> Result<(), Error> {
        if let Err(Error::Stopped) = result {
            self.flush()?;
        }
        result
    }
}

/// Gives `ready` one piece of sound if the decoder has one.
fn sound(
    transform: &Transform,
    rate: &mut u32,
    channels: &mut u32,
    ready: &mut impl FnMut(Pcm) -> ControlFlow<()>,
) -> Result<bool, Error> {
    let sample = transform.take(|| {
        (*rate, *channels) = choose_sound(transform)?;
        Ok(())
    })?;
    let Some(sample) = sample else {
        return Ok(false);
    };
    let samples = read_sample(&sample, |data| {
        data.as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect()
    })?;
    let pcm = Pcm {
        rate: *rate,
        channels: *channels,
        samples,
    };
    match ready(pcm) {
        ControlFlow::Continue(()) => Ok(true),
        ControlFlow::Break(()) => Err(Error::Stopped),
    }
}

/// The rate and the channels of the floating-point output that was chosen.
fn choose_sound(transform: &Transform) -> Result<(u32, u32), Error> {
    let chosen = transform.choose_output(MFAudioFormat_Float)?;
    // SAFETY: plain calls.
    let (rate, channels) = unsafe {
        (
            chosen.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?,
            chosen.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?,
        )
    };
    if rate == 0 || rate > 192_000 || channels == 0 || channels > 8 {
        return Err(Error::Output);
    }
    Ok((rate, channels))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No decoder is made here, so this needs no AppContainer.
    #[test]
    fn a_sample_of_no_bytes_is_read_as_an_empty_slice() {
        // SAFETY: plain calls; each start is matched on this thread, after every object that was
        // made is released.
        unsafe {
            CoInitializeEx(ptr::null(), COINIT_MULTITHREADED.0 as u32)
                .ok()
                .unwrap();
            MFStartup(MF_VERSION, MFSTARTUP_LITE).unwrap();
            {
                let buffer = MFCreateMemoryBuffer(0).unwrap();
                let mut data = ptr::null_mut();
                buffer.Lock(&mut data, None, None).unwrap();
                println!("a buffer of no bytes is locked at {data:p}");
                buffer.Unlock().unwrap();
                let sample = MFCreateSample().unwrap();
                sample.AddBuffer(&buffer).unwrap();
                assert_eq!(read_sample(&sample, <[u8]>::len).unwrap(), 0);
            }
            MFShutdown().unwrap();
            CoUninitialize();
        }
    }
}
