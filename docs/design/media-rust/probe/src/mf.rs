// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Media Foundation: the system's reader and decoder, to NV12. With a D3D11 device the
//! decoder may use the graphics card and the pictures stay on it.

use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11CreateDevice, ID3D11Device,
};
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFDXGIBuffer, IMFDXGIDeviceManager, IMFSample, MF_MT_FRAME_SIZE,
    MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SOURCE_READER_D3D_MANAGER, MF_SOURCE_READERF_ENDOFSTREAM,
    MF_VERSION, MFCreateAttributes, MFCreateDXGIDeviceManager, MFCreateMediaType,
    MFCreateSourceReaderFromURL, MFMediaType_Video, MFSTARTUP_FULL, MFStartup, MFVideoFormat_NV12,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::{Error, HSTRING, Interface, Result};

use crate::Sink;

const VIDEO: u32 = 0xFFFF_FFFC; // MF_SOURCE_READER_FIRST_VIDEO_STREAM

fn device_manager() -> Result<IMFDXGIDeviceManager> {
    let mut device: Option<ID3D11Device> = None;
    // SAFETY: a valid place for the device.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    let device = device.expect("a device");
    // SAFETY: calls on live interfaces with valid places.
    unsafe {
        let _ = device
            .cast::<ID3D10Multithread>()?
            .SetMultithreadProtected(true);
        let mut token = 0;
        let mut manager = None;
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.expect("a manager");
        manager.ResetDevice(&device, token)?;
        Ok(manager)
    }
}

pub fn decode(name: &str, d3d: bool, sink: &mut Sink) -> Result<()> {
    // SAFETY: calls on live interfaces with valid places, on one thread.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let mut attributes: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attributes, 1)?;
        let attributes = attributes.expect("attributes");
        if d3d {
            attributes.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &device_manager()?)?;
        }
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(name), &attributes)?;
        let wanted = MFCreateMediaType()?;
        wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        reader.SetCurrentMediaType(VIDEO, None, &wanted)?;
        let size = reader
            .GetCurrentMediaType(VIDEO)?
            .GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (width, height) = ((size >> 32) as usize, (size & 0xffff_ffff) as usize);

        let mut on_card = None;
        while !sink.done() {
            let mut flags = 0;
            let mut sample: Option<IMFSample> = None;
            reader.ReadSample(VIDEO, 0, None, Some(&mut flags), None, Some(&mut sample))?;
            if let Some(sample) = sample {
                let buffer = sample.GetBufferByIndex(0)?;
                let is_texture = buffer.cast::<IMFDXGIBuffer>().is_ok();
                on_card.get_or_insert(is_texture);
                if sink.wants_hash() {
                    let whole = sample.ConvertToContiguousBuffer()?;
                    let mut start = std::ptr::null_mut();
                    let mut length = 0;
                    whole.Lock(&mut start, None, Some(&mut length))?;
                    sink.hash_row(std::slice::from_raw_parts(start, length as usize));
                    whole.Unlock()?;
                }
                sink.picture(width, height);
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
        }
        if d3d && on_card != Some(true) {
            return Err(Error::new(
                windows::Win32::Foundation::E_FAIL,
                "a D3D11 device was given, but the pictures are not textures",
            ));
        }
        Ok(())
    }
}
