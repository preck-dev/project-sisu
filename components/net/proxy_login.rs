// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The passwords of proxies (`docs/design/proxy.md`, rule XP9): asked for when a proxy first
//! wants one, and kept in memory only, until the browser is closed. Nothing here is written to a
//! file or a log, and no `Debug` shows a password.

use std::fmt;
use std::sync::{Arc, LazyLock};

use parking_lot::Mutex;
use rustc_hash::FxHashMap;

/// Which proxy, spoken to how, and as whom: a password is never sent anywhere else.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct LoginKey {
    /// The host and port of the proxy.
    pub(crate) server: String,
    pub(crate) socks: bool,
    /// The configured user name; empty where none is written.
    pub(crate) user: String,
}

/// What a person answered.
#[derive(Clone)]
pub(crate) struct Answer {
    pub(crate) user: String,
    pub(crate) password: String,
}

#[derive(Default)]
struct Login {
    answer: Option<Answer>,
    /// Counts the answers, so that the rejection of an old one does not throw a newer one away.
    generation: u64,
    /// The proxy has served a request that was sent with the answer held now, so a 407 to a
    /// forwarded request may be the site's, passed on by the proxy.
    accepted: bool,
    /// The question was closed without an answer. Only a navigation asks again.
    declined: bool,
}

#[derive(Default)]
struct State {
    logins: Mutex<FxHashMap<LoginKey, Login>>,
    /// One question at a time: the requests that are refused meanwhile wait for its answer.
    asking: tokio::sync::Mutex<()>,
}

/// The passwords of a run. A copy shares what it holds.
#[derive(Clone, Default)]
pub(crate) struct Logins(Arc<State>);

impl Logins {
    /// The one store of the process, which outlives every change of the configuration.
    pub(crate) fn of_the_process() -> Self {
        static PROCESS: LazyLock<Logins> = LazyLock::new(Logins::default);
        PROCESS.clone()
    }

    pub(crate) fn answer(&self, key: &LoginKey) -> Option<Answer> {
        self.0.logins.lock().get(key)?.answer.clone()
    }

    pub(crate) fn generation(&self, key: &LoginKey) -> u64 {
        self.0
            .logins
            .lock()
            .get(key)
            .map_or(0, |login| login.generation)
    }

    pub(crate) fn is_accepted(&self, key: &LoginKey) -> bool {
        self.0
            .logins
            .lock()
            .get(key)
            .is_some_and(|login| login.accepted)
    }

    /// The proxy served a request that was sent when `generation` answers had been given. With
    /// no answer held, that says nothing about whether the proxy wants a password: it may let
    /// some sites through without one.
    pub(crate) fn accept(&self, key: &LoginKey, generation: u64) {
        if let Some(login) = self.0.logins.lock().get_mut(key) &&
            login.answer.is_some() &&
            login.generation == generation
        {
            login.accepted = true;
        }
    }

    /// The proxy refused a request that was sent with the answer of `generation`. Returns
    /// whether it is worth sending again: somebody has answered meanwhile, or `ask` does now.
    /// After a question that was not answered, only a `navigation` asks again.
    pub(crate) async fn refused(
        &self,
        key: &LoginKey,
        generation: u64,
        navigation: bool,
        ask: impl Future<Output = Option<Answer>>,
    ) -> bool {
        let _turn = self.0.asking.lock().await;
        {
            let mut logins = self.0.logins.lock();
            let login = logins.entry(key.clone()).or_default();
            if login.generation != generation && login.answer.is_some() {
                return true;
            }
            if login.declined && !navigation {
                return false;
            }
            login.answer = None;
            login.accepted = false;
        }
        // No lock of the map is held while the person types.
        let answer = ask.await;
        let mut logins = self.0.logins.lock();
        let login = logins.entry(key.clone()).or_default();
        login.declined = answer.is_none();
        if answer.is_some() {
            login.generation += 1;
        }
        login.answer = answer;
        login.answer.is_some()
    }
}

impl fmt::Debug for Logins {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Logins(..)")
    }
}

/// The passwords are no part of a configuration: two that differ in them alone are the same one,
/// and an answer closes no connection.
impl PartialEq for Logins {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Logins {}
