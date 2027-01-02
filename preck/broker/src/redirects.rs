// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How much the redirects of one process's navigations can have waiting for the constellation
//! (#719). The gate of the network tells of them on a thread that all processes share, which
//! cannot wait, so over the bound the request is ended in a network error.

use std::sync::{Arc, Mutex, PoisonError};

use net_traits::response::PendingRedirect;

/// The most redirects of one process that wait for the constellation.
pub const MOST_WAITING_REDIRECTS: usize = 1024;

/// The most bytes of them, addresses and headers counted; one larger redirect waits alone.
pub const MOST_WAITING_REDIRECT_BYTES: usize = 16 << 20;

/// What waits of one process: redirects, and their bytes.
#[derive(Default)]
pub(crate) struct WaitingRedirects(Arc<Mutex<(usize, usize)>>);

impl WaitingRedirects {
    /// A place for one more redirect of `bytes`, if the process is within its bounds.
    pub(crate) fn place(&self, bytes: usize) -> Option<RedirectPlace> {
        let mut waiting = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (number, total) = *waiting;
        if number >= MOST_WAITING_REDIRECTS ||
            (number > 0 && total.saturating_add(bytes) > MOST_WAITING_REDIRECT_BYTES)
        {
            return None;
        }
        *waiting = (number + 1, total.saturating_add(bytes));
        Some(RedirectPlace {
            waiting: Arc::clone(&self.0),
            bytes,
        })
    }
}

/// One redirect that waits. Whoever is told of the redirect keeps this until it has taken it.
#[derive(Debug)]
pub struct RedirectPlace {
    waiting: Arc<Mutex<(usize, usize)>>,
    bytes: usize,
}

impl Drop for RedirectPlace {
    fn drop(&mut self) {
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        *waiting = (waiting.0 - 1, waiting.1.saturating_sub(self.bytes));
    }
}

/// What became of telling of a redirect to another site.
pub(crate) enum Told {
    /// The page is taken over.
    Taken,
    /// No one takes it over: the answer goes on to the process.
    NoOne,
    /// Too many redirects of the process wait already.
    TooMany,
}

/// The bytes that `redirect` holds: its addresses and headers.
pub(crate) fn size_of_redirect(redirect: &PendingRedirect) -> usize {
    let response = &redirect.response;
    let location = match &response.location_url {
        Some(Ok(url)) => url.as_str().len(),
        Some(Err(error)) => error.len(),
        None => 0,
    };
    size_of::<PendingRedirect>() +
        response.url.as_str().len() +
        location +
        response
            .referrer
            .as_ref()
            .map_or(0, |url| url.as_str().len()) +
        response
            .headers
            .iter()
            .map(|(name, value)| name.as_str().len() + value.len())
            .sum::<usize>() +
        redirect
            .url_list
            .iter()
            .map(|url| size_of_val(url) + url.as_str().len())
            .sum::<usize>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_redirect_larger_than_the_bound_waits_alone() {
        let waiting = WaitingRedirects::default();
        let large = waiting
            .place(MOST_WAITING_REDIRECT_BYTES + 1)
            .expect("alone");
        assert!(waiting.place(0).is_none());
        drop(large);
        assert!(waiting.place(0).is_some());
    }
}
