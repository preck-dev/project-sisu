// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The child's end of the start: what a program does first when it is started as a child.

use std::io;

use ipc_channel::ipc::{self, IpcReceiver, IpcSender};

use crate::kind::{ChildKind, Confinement};
use crate::lockdown::{Lockdown, lockdown_for_this_system};
use crate::protocol::{FromChild, ToChild};
use crate::{Payload, first_channel};

/// A child that is connected, locked down if it was to be, and has its payload, but has not yet
/// said that it has started.
pub struct Bootstrap<P: Payload> {
    kind: ChildKind,
    payload: P,
    connection: IpcSender<FromChild<P>>,
}

impl<P: Payload> Bootstrap<P> {
    pub fn kind(&self) -> ChildKind {
        self.kind
    }

    /// What this child is to run. Set up what it needs (options, preferences, the engine), then
    /// call [`started`](Bootstrap::started).
    pub fn payload(&self) -> &P {
        &self.payload
    }

    /// Tell the launcher that this child is set up and about to run its payload, and hand the
    /// payload over. A child that does not get this far ends, and the launcher sees its end at
    /// once.
    pub fn started(self) -> io::Result<P> {
        send_to_launcher(&self.connection, FromChild::Started)?;
        Ok(self.payload)
    }

    /// For a test only: as [`started`](Bootstrap::started), but the channel to the launcher
    /// is kept, as a child that was taken over would keep it. What is returned with the payload
    /// writes to it once more, a message with a handle in it, which on Windows asks the first
    /// process to take that handle over.
    ///
    /// # Panics
    /// The returned function panics if no channel can be made to put into the message.
    ///
    /// # Errors
    /// If the launcher cannot be told that the child has started.
    #[doc(hidden)]
    pub fn started_and_write_on(self) -> io::Result<(P, impl FnMut() -> io::Result<()>)> {
        send_to_launcher(&self.connection, FromChild::Started)?;
        let connection = self.connection;
        Ok((self.payload, move || {
            let (sender, _receiver) = ipc::channel::<ToChild<P>>().expect("a channel");
            send_to_launcher(&connection, FromChild::Connected(Some(sender)))
        }))
    }
}

/// The first thing a child does, with the lockdown that this build has for this system. See
/// [`enter_with`].
pub fn enter<P: Payload>(token: String) -> io::Result<Bootstrap<P>> {
    let lockdown = lockdown_for_this_system();
    enter_with(token, lockdown.as_deref())
}

/// The first thing a child does: reach the launcher that started it with what `token` says (on
/// Windows the three handles that the child inherited, elsewhere the name of a connection), enter
/// the lockdown if the launcher says so, and only then receive what it is to run.
///
/// Nothing is received before the lockdown has been entered. A lockdown that fails, or that is
/// asked for and not there, ends the start before any data has been sent: the launcher is told
/// why, and this returns an error.
///
/// On Windows the child makes no channel here (issue #271): the launcher made the one on which
/// the child is told things, and the child inherited its receiving end. So this works under a
/// token that can make no pipe with a name and open none. A channel that the child makes later
/// it asks the first process for (issue #272); the start needs none, and the probe of the
/// Windows lockdown requires that a child has asked for none when it enters its lockdown.
pub fn enter_with<P: Payload>(
    token: String,
    lockdown: Option<&dyn Lockdown>,
) -> io::Result<Bootstrap<P>> {
    let first_channel::Ends {
        to_launcher: connection,
        from_launcher,
        for_launcher,
    } = first_channel::connect::<P>(&token)?;
    send_to_launcher(&connection, FromChild::Connected(for_launcher))?;

    let (kind, confinement) = match receive(&from_launcher)? {
        ToChild::Begin { kind, confinement } => (kind, confinement),
        ToChild::Payload(_) => {
            return fail(
                &connection,
                "it was sent its data before it was told to begin",
            );
        },
    };

    if confinement == Confinement::LockedDown {
        let Some(lockdown) = lockdown else {
            return fail(
                &connection,
                "it was told to lock itself down, and this build has no lockdown for this system",
            );
        };
        if let Err(error) = lockdown.enter(kind) {
            return fail(&connection, &format!("the lockdown failed: {error}"));
        }
        send_to_launcher(&connection, FromChild::LockedDown)?;
    }

    match receive(&from_launcher)? {
        ToChild::Payload(payload) => Ok(Bootstrap {
            kind,
            payload,
            connection,
        }),
        ToChild::Begin { .. } => fail(&connection, "it was told to begin twice"),
    }
}

fn receive<P: Payload>(from_launcher: &IpcReceiver<ToChild<P>>) -> io::Result<ToChild<P>> {
    from_launcher.recv().map_err(|error| {
        io::Error::new(
            io::ErrorKind::ConnectionAborted,
            format!("the process that started this one went away ({error})"),
        )
    })
}

fn send_to_launcher<P: Payload>(
    connection: &IpcSender<FromChild<P>>,
    message: FromChild<P>,
) -> io::Result<()> {
    connection.send(message).map_err(|error| {
        io::Error::new(
            io::ErrorKind::BrokenPipe,
            format!("the process that started this one could not be told ({error})"),
        )
    })
}

/// Tell the launcher why this child cannot go on, and return the same as an error.
fn fail<T, P: Payload>(connection: &IpcSender<FromChild<P>>, reason: &str) -> io::Result<T> {
    // If this fails, the launcher has gone, and it sees the end of this process instead.
    let _ = connection.send(FromChild::Failed(reason.to_owned()));
    Err(io::Error::other(reason.to_owned()))
}
