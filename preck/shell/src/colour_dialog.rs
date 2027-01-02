// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Windows' colour dialog (`ChooseColorW`). It keeps nothing: the "custom colours" live in the
//! array given here and end with the dialog, also in a private window.

use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::UI::Controls::Dialogs::{
    CC_ANYCOLOR, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, ChooseColorW,
};

/// Shows the dialog over `owner` with `current` chosen, and waits for it. `None` if it was
/// closed without a choice, or could not be shown.
pub fn choose(owner: Option<isize>, current: [u8; 3]) -> Option<[u8; 3]> {
    let mut custom = [COLORREF(0x00ff_ffff); 16];
    let [red, green, blue] = current;
    let mut ask = CHOOSECOLORW {
        lStructSize: size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: HWND(owner.unwrap_or_default() as *mut _),
        rgbResult: COLORREF(u32::from_le_bytes([red, green, blue, 0])),
        lpCustColors: custom.as_mut_ptr(),
        Flags: CC_ANYCOLOR | CC_FULLOPEN | CC_RGBINIT,
        ..Default::default()
    };
    // SAFETY: `ask` has its size set, and `custom` has the 16 places that the dialog writes to
    // and outlives the call.
    if !unsafe { ChooseColorW(&mut ask) }.as_bool() {
        return None;
    }
    let [red, green, blue, _] = ask.rgbResult.0.to_le_bytes();
    Some([red, green, blue])
}
