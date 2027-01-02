/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

#[cfg(test)]
mod animation_event_times;
#[cfg(test)]
mod console;
#[cfg(test)]
mod encoding_detection;
#[cfg(all(test, feature = "spidermonkey"))]
mod engine_shutdown;
#[cfg(test)]
mod gathering;
#[cfg(all(
    test,
    feature = "boa",
    not(feature = "spidermonkey"),
    target_pointer_width = "64"
))]
mod glue;
#[cfg(test)]
mod held_responses;
#[cfg(test)]
mod htmlareaelement;
#[cfg(test)]
mod idle_period;
#[cfg(all(
    test,
    feature = "boa",
    not(feature = "spidermonkey"),
    target_pointer_width = "64"
))]
mod isolated_worlds;
#[cfg(test)]
mod media_players;
#[cfg(test)]
mod origin;
#[cfg(test)]
mod picture_due;
#[cfg(test)]
mod service_worker;
#[cfg(all(test, target_pointer_width = "64"))]
mod size_of;
#[cfg(test)]
mod srcset;
#[cfg(test)]
mod svg_file;
#[cfg(test)]
mod textinput;
#[cfg(test)]
mod timeranges;
#[cfg(test)]
mod timers;
#[cfg(test)]
mod unminify;
#[cfg(test)]
mod webgl_extensions;

/**
```compile_fail,E0277
extern crate script;

fn cloneable<T: Clone>() {}

fn main() {
    cloneable::<script::test::TrustedPromise>();
}
```
*/
pub fn trustedpromise_does_not_impl_clone() {}
