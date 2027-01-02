// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The system's time zone, which the first process finds out at its start and gives to the content
//! processes in their options (issues #1932 and #1976): one that is locked down is to read no file
//! and no registry key for it.

/// The IANA name of the system's zone, such as `Europe/Stockholm`: the one of the variable `TZ` if it
/// is set, which is what `Date` of the C library and of SpiderMonkey go by, else the system's. `None`
/// if the system does not tell.
pub(crate) fn of_the_system() -> Option<String> {
    let name = match std::env::var("TZ") {
        Ok(variable) => from_variable(&variable)?,
        Err(_) => iana_time_zone::get_timezone().ok()?,
    };
    Some(plain(name))
}

/// What the first process gives to the others: a name that the engine's zone data knows, or nothing.
pub(crate) fn checked(name: Option<String>) -> Option<String> {
    script::known_time_zone(&name?).map(plain)
}

/// The zone of a value of `TZ`: `Europe/Stockholm`, `:Europe/Stockholm` or the path of its file. An
/// empty value is UTC. Another absolute path, such as `/etc/localtime`, names no zone: it stands for
/// the system's setting, so the system is asked.
fn from_variable(value: &str) -> Option<String> {
    let value = value.strip_prefix(':').unwrap_or(value);
    if let Some((_, name)) = value.split_once("zoneinfo/") {
        Some(name.to_owned())
    } else if value.starts_with('/') {
        iana_time_zone::get_timezone().ok()
    } else if value.is_empty() {
        Some("UTC".to_owned())
    } else {
        Some(value.to_owned())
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
            assert_eq!(
                from_variable(value).as_deref(),
                Some("Europe/Stockholm"),
                "{value}"
            );
        }
        for value in ["/etc/localtime", ":/etc/localtime"] {
            assert_eq!(
                from_variable(value),
                iana_time_zone::get_timezone().ok(),
                "{value}"
            );
        }
        // `checked` takes `posix/` off.
        assert_eq!(
            from_variable("/usr/share/zoneinfo/posix/Europe/Stockholm").as_deref(),
            Some("posix/Europe/Stockholm")
        );
        assert_eq!(from_variable("").as_deref(), Some("UTC"));
        assert_eq!(plain("Etc/UTC".to_owned()), "UTC");
        assert_eq!(plain("Asia/Kathmandu".to_owned()), "Asia/Kathmandu");
    }

    /// On Linux and on Windows the system tells a name.
    #[test]
    fn the_system_tells_its_zone() {
        assert!(of_the_system().is_some_and(|name| !name.is_empty()));
    }
}

#[test]
fn only_a_name_of_the_zone_data_is_given_on() {
    assert_eq!(
        checked(Some("posix/Europe/Stockholm".to_owned())).as_deref(),
        Some("Europe/Stockholm")
    );
    assert_eq!(checked(Some("Etc/UTC".to_owned())).as_deref(), Some("UTC"));
    assert_eq!(checked(Some("CET-1CEST,M3.5.0,M10.5.0/3".to_owned())), None);
    assert_eq!(checked(Some("../../etc/passwd".to_owned())), None);
    assert_eq!(checked(None), None);
}
