// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The pages on the card take the graphics adapter that the embedder's window draws on, so
//! that a picture can stay on the card (#1763). Windows names an adapter by its LUID; other
//! systems give no way to choose by one.

use std::sync::Mutex;

use surfman::{Adapter, Connection, Error};

/// A graphics adapter as Windows names it until it restarts: the two parts of its LUID.
pub type AdapterLuid = (u32, i32);

/// The adapter that the window draws on, if the embedder has said.
static WANTED: Mutex<Option<AdapterLuid>> = Mutex::new(None);

pub(crate) fn want(adapter: Option<AdapterLuid>) {
    if let Ok(mut wanted) = WANTED.lock() {
        *wanted = adapter;
    }
}

pub(crate) fn wanted() -> Option<AdapterLuid> {
    WANTED.lock().ok().and_then(|wanted| *wanted)
}

/// Says whether a context may be on this adapter.
pub type AdapterRule = fn(AdapterLuid) -> bool;

/// The embedder's rule for the adapters that may be drawn on, if it has one.
static RULE: Mutex<Option<AdapterRule>> = Mutex::new(None);

pub(crate) fn only(rule: Option<AdapterRule>) {
    if let Ok(mut kept) = RULE.lock() {
        *kept = rule;
    }
}

/// Whether the adapter that was chosen may be drawn on. Under a rule, one that cannot be
/// named may not.
#[cfg_attr(not(all(windows, feature = "no-wgl")), allow(dead_code))]
fn permitted(rule: Option<AdapterRule>, chosen: Option<AdapterLuid>) -> bool {
    rule.is_none_or(|rule| chosen.is_some_and(rule))
}

/// Where in `available` the wanted adapter is. `None` leaves the choice as it is without one.
#[cfg_attr(not(all(windows, feature = "no-wgl")), allow(dead_code))]
fn pick(wanted: Option<AdapterLuid>, available: &[AdapterLuid]) -> Option<usize> {
    let wanted = wanted?;
    available.iter().position(|adapter| *adapter == wanted)
}

/// The window's adapter, or else the fast card as the connection chooses it.
pub(crate) fn or_hardware(connection: &Connection) -> Result<Adapter, Error> {
    window_or(connection, Connection::create_hardware_adapter)
}

/// The window's adapter, or else the card that saves power as the connection chooses it.
pub(crate) fn or_low_power(connection: &Connection) -> Result<Adapter, Error> {
    window_or(connection, Connection::create_low_power_adapter)
}

/// The adapter that was chosen, whichever way, if the embedder's rule permits it. The choice
/// of the connection can be any card: one that is gone or gives no device is replaced by it.
fn window_or(
    connection: &Connection,
    otherwise: fn(&Connection) -> Result<Adapter, Error>,
) -> Result<Adapter, Error> {
    let adapter = choose(connection, otherwise)?;
    #[cfg(all(windows, feature = "no-wgl"))]
    {
        let rule = RULE.lock().ok().and_then(|rule| *rule);
        if rule.is_some() && !permitted(rule, luid_of(connection, &adapter)) {
            log::warn!("The graphics adapter that was chosen may not be drawn on");
            return Err(Error::NoAdapterFound);
        }
    }
    Ok(adapter)
}

/// Which adapter a device of `adapter` is on.
#[cfg(all(windows, feature = "no-wgl"))]
#[allow(unsafe_code)]
fn luid_of(connection: &Connection, adapter: &Adapter) -> Option<AdapterLuid> {
    let device = connection.create_device(adapter).ok()?;
    // SAFETY: the device comes with a reference for us.
    unsafe { dxgi::adapter_of(device.native_device().d3d11_device) }
}

fn choose(
    connection: &Connection,
    otherwise: fn(&Connection) -> Result<Adapter, Error>,
) -> Result<Adapter, Error> {
    #[cfg(all(windows, feature = "no-wgl"))]
    {
        let mut adapters = dxgi::adapters();
        let names: Vec<_> = adapters.iter().map(|(luid, _)| *luid).collect();
        if let Some(index) = pick(wanted(), &names) {
            let adapter = Adapter::from_dxgi_adapter(adapters.swap_remove(index).1);
            // One that gives no device is passed over.
            match connection.create_device(&adapter) {
                Ok(_) => return Ok(adapter),
                Err(error) => log::warn!("The window's graphics adapter cannot be had: {error:?}"),
            }
        }
    }
    otherwise(connection)
}

#[cfg(all(windows, feature = "no-wgl"))]
pub(crate) mod dxgi {
    #![allow(unsafe_code)]

    use std::ffi::c_void;
    use std::ptr;

    use winapi::Interface;
    use winapi::shared::dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_DESC, DXGI_ADAPTER_DESC1, IDXGIAdapter, IDXGIDevice,
        IDXGIFactory1,
    };
    use winapi::shared::winerror::SUCCEEDED;
    use winapi::um::d3d11::ID3D11Device;
    use winapi::um::winnt::LARGE_INTEGER;
    use wio::com::ComPtr;

    use super::AdapterLuid;

    /// Every adapter that the system has now.
    pub(crate) fn adapters() -> Vec<(AdapterLuid, ComPtr<IDXGIAdapter>)> {
        let mut found = Vec::new();
        let mut factory: *mut IDXGIFactory1 = ptr::null_mut();
        // SAFETY: the result is a local, of the interface that is asked for.
        let made = unsafe {
            CreateDXGIFactory1(
                &IDXGIFactory1::uuidof(),
                &mut factory as *mut *mut IDXGIFactory1 as *mut *mut c_void,
            )
        };
        if !SUCCEEDED(made) {
            return found;
        }
        // SAFETY: a new factory, with a reference that is ours.
        let factory = unsafe { ComPtr::from_raw(factory) };
        for index in 0.. {
            let mut adapter = ptr::null_mut();
            // SAFETY: the result is a local.
            if !SUCCEEDED(unsafe { factory.EnumAdapters1(index, &mut adapter) }) {
                break;
            }
            // SAFETY: a new adapter, with a reference that is ours.
            let adapter = unsafe { ComPtr::from_raw(adapter) };
            // SAFETY: all zeroes is a value of this structure of numbers.
            let mut description: DXGI_ADAPTER_DESC1 = unsafe { std::mem::zeroed() };
            // SAFETY: the result is a local.
            if SUCCEEDED(unsafe { adapter.GetDesc1(&mut description) }) {
                let luid = description.AdapterLuid;
                found.push(((luid.LowPart, luid.HighPart), adapter.up()));
            }
        }
        found
    }

    /// The maker's PCI number and the user-mode driver's version of the adapter `wanted`.
    pub(crate) fn driver_of(wanted: AdapterLuid) -> Option<(u32, [u16; 4])> {
        let (_, adapter) = adapters().into_iter().find(|(luid, _)| *luid == wanted)?;
        // SAFETY: all zeroes is a value of this structure of numbers.
        let mut description: DXGI_ADAPTER_DESC = unsafe { std::mem::zeroed() };
        // SAFETY: the result is a local.
        if !SUCCEEDED(unsafe { adapter.GetDesc(&mut description) }) {
            return None;
        }
        // SAFETY: all zeroes is a value of this union of numbers.
        let mut version: LARGE_INTEGER = unsafe { std::mem::zeroed() };
        // SAFETY: the result is a local; `IDXGIDevice` is the interface that Windows gives
        // the driver's version for.
        if !SUCCEEDED(unsafe {
            adapter.CheckInterfaceSupport(&IDXGIDevice::uuidof(), &mut version)
        }) {
            return None;
        }
        // SAFETY: the call has written the whole number.
        let version = unsafe { *version.QuadPart() } as u64;
        let parts = [48, 32, 16, 0].map(|shift| (version >> shift) as u16);
        Some((description.VendorId, parts))
    }

    /// The adapter of a Direct3D 11 device. Releases the caller's reference to the device.
    ///
    /// # Safety
    ///
    /// `device` is an `ID3D11Device` with a reference that nothing else releases.
    pub(crate) unsafe fn adapter_of(device: *mut ID3D11Device) -> Option<AdapterLuid> {
        // SAFETY: the caller says so.
        let device = unsafe { ComPtr::from_raw(device) };
        let device = device.cast::<IDXGIDevice>().ok()?;
        let mut adapter = ptr::null_mut();
        // SAFETY: the result is a local.
        if !SUCCEEDED(unsafe { device.GetAdapter(&mut adapter) }) {
            return None;
        }
        // SAFETY: a new adapter, with a reference that is ours.
        let adapter = unsafe { ComPtr::from_raw(adapter) };
        // SAFETY: all zeroes is a value of this structure of numbers.
        let mut description: DXGI_ADAPTER_DESC = unsafe { std::mem::zeroed() };
        // SAFETY: the result is a local.
        if !SUCCEEDED(unsafe { adapter.GetDesc(&mut description) }) {
            return None;
        }
        let luid = description.AdapterLuid;
        Some((luid.LowPart, luid.HighPart))
    }
}

#[cfg(test)]
mod test {
    use super::{AdapterLuid, permitted, pick};

    #[test]
    fn under_a_rule_only_a_permitted_adapter_is_drawn_on() {
        let first: fn(AdapterLuid) -> bool = |luid| luid == (1, 0);
        assert!(permitted(None, Some((2, 0))));
        assert!(permitted(None, None));
        assert!(permitted(Some(first), Some((1, 0))));
        assert!(!permitted(Some(first), Some((2, 0))));
        // An adapter that cannot be named has a driver that nobody has compared.
        assert!(!permitted(Some(first), None));
    }

    #[test]
    fn the_window_s_adapter_is_taken_where_there_is_one() {
        let available = [(1, 0), (2, 0), (2, 1)];
        assert_eq!(pick(Some((2, 0)), &available), Some(1));
        assert_eq!(pick(Some((2, 1)), &available), Some(2));
        // Gone, or nothing said: the choice is the one without a window.
        assert_eq!(pick(Some((3, 0)), &available), None);
        assert_eq!(pick(None, &available), None);
    }

    /// Every adapter of the system can be the window's: a runner offers one or more
    /// software adapters.
    #[cfg(all(windows, feature = "no-wgl"))]
    #[test]
    fn the_pages_are_drawn_on_the_adapter_that_is_named() {
        use dpi::PhysicalSize;

        use crate::rendering_context::{RenderingContext, SoftwareRenderingContext};

        let context = || {
            SoftwareRenderingContext::new_on_system_adapter_for_test(PhysicalSize::new(8, 8))
                .expect("a context")
        };
        let adapters: Vec<_> = super::dxgi::adapters()
            .into_iter()
            .map(|(luid, _)| luid)
            .collect();
        eprintln!("adapters: {adapters:?}");
        assert!(!adapters.is_empty());
        for adapter in &adapters {
            let driver = SoftwareRenderingContext::driver_of_adapter(*adapter);
            eprintln!("driver: {driver:?}");
            let (vendor_id, version) = driver.expect("the driver's version");
            assert!(vendor_id != 0 && version != [0; 4]);
            SoftwareRenderingContext::draw_beside(Some(*adapter));
            let context = context();
            assert_eq!(context.adapter_luid(), Some(*adapter));
            assert!(!context.adapter_changed());
        }

        // Another one is named while the context is there, and it is renewed.
        let context = context();
        let other = *adapters.first().expect("one");
        SoftwareRenderingContext::draw_beside(Some((u32::MAX, -1)));
        assert!(context.adapter_changed());
        // No adapter has that name: the choice as without a window, and no second attempt.
        context.renew().expect("a new device");
        assert!(context.adapter_luid().is_some());
        assert!(!context.adapter_changed());
        SoftwareRenderingContext::draw_beside(Some(other));
        context.renew().expect("a new device");
        assert_eq!(context.adapter_luid(), Some(other));

        // A rule that refuses every card: the adapter that is named and the one that the
        // connection chooses are both refused, and the processor still draws.
        SoftwareRenderingContext::draw_only_on(Some(|_| false));
        assert!(context.renew().is_err());
        SoftwareRenderingContext::draw_beside(None);
        assert!(context.renew().is_err());
        SoftwareRenderingContext::draw_only_on(Some(|_| true));
        context.renew().expect("a permitted device");
        SoftwareRenderingContext::draw_only_on(Some(|_| false));
        context.renew_in_software().expect("a software device");
        assert!(!context.draws_on_card());
        SoftwareRenderingContext::draw_only_on(None);
    }
}
