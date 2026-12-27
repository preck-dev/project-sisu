// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the browser keeps in memory and never writes to the profile (section 17 of
//! `docs/design/ux/broken-site.md`): the lines the person closed (NM6), the certificates they
//! went on with (NC5) and the hosts they agreed to open without encryption (NH4). Each is kept
//! for one kind of window. What the ordinary windows kept ends when the browser is closed; what
//! the private windows kept ends when the last private window is closed.
//!
//! There is no way to write any of it out: the type has no serialisation and no file.

use std::collections::BTreeSet;

use crate::window_kind::WindowKind;

#[derive(Clone, Debug, Default)]
struct Kept {
    closed: BTreeSet<String>,
    certificates: BTreeSet<String>,
    answers: BTreeSet<String>,
}

/// Everything kept, for both kinds of window. It starts empty, and a new browser starts with a
/// new one.
#[derive(Clone, Debug, Default)]
pub struct Memory {
    ordinary: Kept,
    private: Kept,
}

impl Memory {
    fn kept(&self, window: WindowKind) -> &Kept {
        match window {
            WindowKind::Ordinary => &self.ordinary,
            WindowKind::Private => &self.private,
        }
    }

    fn kept_mut(&mut self, window: WindowKind) -> &mut Kept {
        match window {
            WindowKind::Ordinary => &mut self.ordinary,
            WindowKind::Private => &mut self.private,
        }
    }

    /// NM6: the person closed this line, on this site (its name, not its host), in this kind of
    /// window.
    pub fn close_line(&mut self, window: WindowKind, site: &str, line: &str) {
        self.kept_mut(window)
            .closed
            .insert(format!("{site}|{line}"));
    }

    pub fn is_line_closed(&self, window: WindowKind, site: &str, line: &str) -> bool {
        self.kept(window).closed.contains(&format!("{site}|{line}"))
    }

    /// NC5: the person went on with this certificate for this host.
    pub fn accept_certificate(&mut self, window: WindowKind, host: &str, certificate: &str) {
        self.kept_mut(window)
            .certificates
            .insert(format!("{host}|{certificate}"));
    }

    /// NC5: whether the warning is shown for a certificate that could not be checked. Not where
    /// the person went on with that certificate for that host in this kind of window; always
    /// for a site that has asked always to be reached with encryption, which has no way past.
    pub fn is_warning_shown(
        &self,
        window: WindowKind,
        host: &str,
        certificate: &str,
        always_encrypted: bool,
    ) -> bool {
        always_encrypted ||
            !self
                .kept(window)
                .certificates
                .contains(&format!("{host}|{certificate}"))
    }

    /// NH4: the person agreed to open this host without encryption.
    pub fn agree_without_encryption(&mut self, window: WindowKind, host: &str) {
        self.kept_mut(window).answers.insert(host.to_owned());
    }

    pub fn has_agreed(&self, window: WindowKind, host: &str) -> bool {
        self.kept(window).answers.contains(host)
    }

    /// The last private window was closed: what it kept ends. Ordinary windows keep theirs.
    pub fn close_last_private_window(&mut self) {
        self.private = Kept::default();
    }

    /// Whether anything at all is kept for this kind of window.
    pub fn is_empty(&self, window: WindowKind) -> bool {
        let kept = self.kept(window);
        kept.closed.is_empty() && kept.certificates.is_empty() && kept.answers.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_line_is_closed_for_that_site_and_that_line_in_that_kind_of_window() {
        let mut memory = Memory::default();
        memory.close_line(WindowKind::Ordinary, "films.example", "video");
        assert!(memory.is_line_closed(WindowKind::Ordinary, "films.example", "video"));
        assert!(!memory.is_line_closed(WindowKind::Ordinary, "other.example", "video"));
        assert!(!memory.is_line_closed(WindowKind::Ordinary, "films.example", "pdf"));
        assert!(!memory.is_line_closed(WindowKind::Private, "films.example", "video"));
    }

    #[test]
    fn what_a_private_window_kept_ends_with_the_last_private_window_and_the_rest_stays() {
        let mut memory = Memory::default();
        memory.close_line(WindowKind::Private, "films.example", "video");
        memory.accept_certificate(WindowKind::Private, "example.org", "cert");
        memory.agree_without_encryption(WindowKind::Private, "example.org");
        memory.close_line(WindowKind::Ordinary, "films.example", "video");
        memory.accept_certificate(WindowKind::Ordinary, "example.org", "cert");
        memory.agree_without_encryption(WindowKind::Ordinary, "example.org");
        assert!(!memory.is_empty(WindowKind::Private));
        memory.close_last_private_window();
        assert!(memory.is_empty(WindowKind::Private));
        assert!(!memory.is_empty(WindowKind::Ordinary));
        assert!(memory.is_line_closed(WindowKind::Ordinary, "films.example", "video"));
        assert!(memory.has_agreed(WindowKind::Ordinary, "example.org"));
        assert!(!memory.has_agreed(WindowKind::Private, "example.org"));
    }

    #[test]
    fn a_new_browser_remembers_nothing() {
        let memory = Memory::default();
        assert!(memory.is_empty(WindowKind::Ordinary));
        assert!(memory.is_empty(WindowKind::Private));
    }

    #[test]
    fn going_on_holds_for_one_host_one_certificate_and_one_kind_of_window() {
        let mut memory = Memory::default();
        let shown = |memory: &Memory, window, host, certificate| {
            memory.is_warning_shown(window, host, certificate, false)
        };
        assert!(shown(&memory, WindowKind::Ordinary, "example.org", "a"));
        memory.accept_certificate(WindowKind::Ordinary, "example.org", "a");
        assert!(!shown(&memory, WindowKind::Ordinary, "example.org", "a"));
        // Another certificate for the same host brings the warning again (NC5).
        assert!(shown(&memory, WindowKind::Ordinary, "example.org", "b"));
        assert!(shown(&memory, WindowKind::Ordinary, "example.net", "a"));
        assert!(shown(&memory, WindowKind::Private, "example.org", "a"));
    }

    #[test]
    fn a_site_with_no_way_past_always_shows_the_warning() {
        let mut memory = Memory::default();
        memory.accept_certificate(WindowKind::Ordinary, "bank.example", "a");
        assert!(memory.is_warning_shown(WindowKind::Ordinary, "bank.example", "a", true));
    }

    #[test]
    fn how_long_a_choice_holds_depends_on_the_kind_of_window() {
        assert_eq!(WindowKind::Ordinary.until(), "until you close the browser");
        assert_eq!(
            WindowKind::Private.until(),
            "until the last private window is closed"
        );
    }
}
