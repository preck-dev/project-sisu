// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The system's time zone, which the first process finds out at its start and gives to the content
//! processes in their options (issue #1932): one that is locked down is to read no file and no
//! registry key for it.

/// The IANA name of the system's zone, such as `Europe/Stockholm`: the one of the variable `TZ` if it
/// is set, which is what `Date` of the C library and of SpiderMonkey go by, else the system's. `None`
/// if the system does not tell.
pub(crate) fn of_the_system() -> Option<String> {
    let name = match std::env::var("TZ") {
        Ok(variable) => from_variable(&variable),
        Err(_) => iana_time_zone::get_timezone().ok()?,
    };
    Some(plain(name))
}

/// The zone of a value of `TZ`: `Europe/Stockholm`, `:Europe/Stockholm` or the path of its file. An
/// empty value is UTC.
fn from_variable(value: &str) -> String {
    let value = value.strip_prefix(':').unwrap_or(value);
    let value = value
        .split_once("zoneinfo/")
        .map_or(value, |(_, name)| name);
    if value.is_empty() {
        "UTC".to_owned()
    } else {
        value.to_owned()
    }
}

/// UTC has many names; SpiderMonkey says this one.
fn plain(name: String) -> String {
    match name.as_str() {
        "Etc/UTC" | "Etc/GMT" | "GMT" => "UTC".to_owned(),
        _ => name,
    }
}

#[cfg(test)]
mod tests {
    use super::{from_variable, of_the_system, plain};

    #[test]
    fn the_variable_names_a_zone_in_each_of_its_forms() {
        for value in [
            "Europe/Stockholm",
            ":Europe/Stockholm",
            "/usr/share/zoneinfo/Europe/Stockholm",
            ":/usr/share/zoneinfo/Europe/Stockholm",
        ] {
            assert_eq!(from_variable(value), "Europe/Stockholm", "{value}");
        }
        assert_eq!(from_variable(""), "UTC");
        assert_eq!(plain("Etc/UTC".to_owned()), "UTC");
        assert_eq!(plain("Asia/Kathmandu".to_owned()), "Asia/Kathmandu");
    }

    /// On Linux and on Windows the system tells a name.
    #[test]
    fn the_system_tells_its_zone() {
        assert!(of_the_system().is_some_and(|name| !name.is_empty()));
    }
}
