// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The system's location service on Windows (issue #376, rules LS1 to LS4 of
//! `docs/design/location.md`): `Windows.Devices.Geolocation`, through the library `windows`.
//!
//! It is asked only when a page that is allowed under the source "the system's service" asks for
//! a position (rule LS3), from a thread of its own, since the system may take a while and the
//! window must not wait for it. The browser sends nothing itself and does not look at Wi-Fi
//! networks: Microsoft encourages programs not to make a Wi-Fi scan for the location "unless
//! strictly necessary" and to use this interface instead, and the window uses nothing else of
//! Windows' Wi-Fi interfaces.
//!
//! `RequestAccessAsync` is called first, as Microsoft's page for the class asks: "Always call
//! RequestAccessAsync before attempting to access location data." If it says that access is
//! not allowed, or Windows answers that access is denied, the answer is a refusal (rule LS4).
//! Whether Windows asks the person a question of its own the first time cannot be known from
//! here (rule LS4 says so); the call is made when a site that was just allowed asks, which is
//! when such a question can be understood.
//!
//! What this file does cannot be run on the host that builds the browser for Linux. The Windows
//! job of the automated checks compiles it and runs `preck-shell --check-system-location`, which
//! asks the real service once on the runner (which has no location service on, so the answer
//! it expects is a refusal or no position) and runs the stand-in's checks beside it.

use windows::Devices::Geolocation::{GeolocationAccessStatus, Geolocator, PositionAccuracy};
use windows::Foundation::Uri;
use windows::System::Launcher;
use windows::Win32::Foundation::E_ACCESSDENIED;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::HSTRING;

use crate::permission::location::{Found, Position, SystemService};

/// The page of Windows' settings that holds the location (the string that Microsoft names for
/// `Launcher.LaunchUriAsync`).
const SETTINGS_PAGE: &str = "ms-settings:privacy-location";

/// Windows' location service, as the engine asks it.
pub(super) struct WindowsService;

impl SystemService for WindowsService {
    /// Windows is not asked while a proxy is set: what it sends would not go through it.
    fn find(&self, high_accuracy: bool) -> Found {
        servo::unless_proxied(|| found(ask(high_accuracy))).unwrap_or(Found::Nothing)
    }
}

/// What a call to Windows came to: a refusal when Windows says that access is denied, no
/// position for any other failure.
pub(super) fn found(result: windows::core::Result<Found>) -> Found {
    match result {
        Ok(found) => found,
        Err(error) if error.code() == E_ACCESSDENIED => Found::Refused,
        Err(_) => Found::Nothing,
    }
}

/// Windows needs to be told that a thread of ours may call it on any apartment. A thread that
/// has an apartment already is as good: the answer is not looked at.
fn this_thread_may_call_windows() {
    // SAFETY: `RoInitialize` has no preconditions beyond being called on the thread that it
    // is for.
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
}

/// One position, or why not. Blocks the thread until Windows has answered.
pub(super) fn ask(high_accuracy: bool) -> windows::core::Result<Found> {
    this_thread_may_call_windows();
    if Geolocator::RequestAccessAsync()?.join()? != GeolocationAccessStatus::Allowed {
        return Ok(Found::Refused);
    }
    let locator = Geolocator::new()?;
    locator.SetDesiredAccuracy(if high_accuracy {
        PositionAccuracy::High
    } else {
        PositionAccuracy::Default
    })?;
    let position = locator.GetGeopositionAsync()?.join()?;
    let coordinate = position.Coordinate()?;
    let point = coordinate.Point()?.Position()?;
    Ok(Found::Position(Position {
        latitude: point.Latitude,
        longitude: point.Longitude,
        accuracy: coordinate.Accuracy()?,
    }))
}

/// Opens Windows' settings at the page of the location (the button of rule LS4): from a thread of
/// its own, since nothing waits for the answer.
pub(super) fn open_settings() {
    std::thread::spawn(|| {
        this_thread_may_call_windows();
        let opened = Uri::CreateUri(&HSTRING::from(SETTINGS_PAGE))
            .and_then(|uri| Launcher::LaunchUriAsync(&uri))
            .and_then(|opening| opening.join());
        if let Err(error) = opened {
            note!("preck-shell: Windows' settings could not be opened: {error}");
        }
    });
}

#[cfg(test)]
mod tests {
    use windows::Win32::Foundation::E_FAIL;

    use super::*;

    /// What a call to Windows comes to (rule LS4): "access denied" is a refusal, any other
    /// failure is no position, and a position is passed on as it is.
    #[test]
    fn windows_answers_come_to_a_refusal_no_position_or_the_position() {
        assert_eq!(found(Err(E_ACCESSDENIED.into())), Found::Refused);
        assert_eq!(found(Err(E_FAIL.into())), Found::Nothing);
        let position = Position {
            latitude: 61.5,
            longitude: 23.8,
            accuracy: 40.0,
        };
        assert_eq!(
            found(Ok(Found::Position(position))),
            Found::Position(position)
        );
        assert_eq!(found(Ok(Found::Refused)), Found::Refused);
    }
}
