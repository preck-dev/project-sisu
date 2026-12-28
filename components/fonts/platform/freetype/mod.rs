/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The lists of fonts on the machine, for Linux and FreeBSD (Fontconfig), Android (its font
//! configuration files) and OpenHarmony (its font service).
//!
//! The directory keeps the name it had when it also held the FreeType backend, which was removed
//! in step 6 of `docs/design/fonts-skrifa.md`: leaving the name keeps the diff against Servo's
//! tree small at each merge. No FreeType code is left in it. The fonts themselves are read by
//! the Skrifa backend in `platform/skrifa`.

#[cfg(any(
    all(target_os = "linux", not(target_env = "ohos"), not(ohos_mock)),
    target_os = "freebsd"
))]
pub mod font_list;
#[cfg(any(
    all(target_os = "linux", not(target_env = "ohos"), not(ohos_mock)),
    target_os = "freebsd"
))]
pub(crate) mod same_widths;

#[cfg(target_os = "android")]
mod android {
    pub mod font_list;
    mod xml;
}
#[cfg(target_os = "android")]
pub use self::android::font_list;

#[cfg(any(target_env = "ohos", ohos_mock))]
mod ohos {
    mod font_cache;
    pub mod font_list;
}
#[cfg(any(target_env = "ohos", ohos_mock))]
pub use self::ohos::font_list;
