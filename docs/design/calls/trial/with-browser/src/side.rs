/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What a library must do here. Everything else is the same for both.

use std::net::SocketAddr;

pub type Result<T> = std::result::Result<T, String>;

/// Turns the error of a library into its text.
pub fn text<E: std::fmt::Debug>(error: E) -> String {
    format!("{error:?}")
}

pub enum What {
    Sound,
    Video,
    /// One video in several sizes, with these names.
    Sizes(&'static [&'static str]),
}

/// A whole coded picture that arrived.
pub struct Coded {
    pub from: String,
    pub layer: String,
    pub stream: String,
    pub data: Vec<u8>,
    /// The one before it is missing.
    pub after_gap: bool,
}

#[derive(Default)]
pub struct Out {
    pub datagrams: Vec<(SocketAddr, Vec<u8>)>,
    /// From where, the time at 48 kHz, Opus.
    pub sounds: Vec<(String, u32, Vec<u8>)>,
    pub pictures: Vec<Coded>,
    pub messages: Vec<Vec<u8>>,
    /// The track (as `add` numbered it) and the size of which the other side wants a key picture.
    pub keys: Vec<(usize, usize)>,
    pub channel_open: bool,
    /// Changes of the connection's state.
    pub states: Vec<String>,
}

pub trait Side {
    /// `base`: behind a relay, the address that the relay sees. Gives the line for the other side.
    fn add_address(&mut self, address: SocketAddr, base: Option<SocketAddr>) -> Result<String>;
    fn add_candidate(&mut self, line: &str) -> Result<()>;
    fn add_channel(&mut self) -> Result<()>;
    /// The tracks are numbered from 0. `stream` is the name of the stream they belong to.
    fn add(&mut self, what: What, stream: &str) -> Result<usize>;
    fn remove(&mut self, track: usize) -> Result<()>;
    /// `restart`: with new names for the connection, and without the old addresses.
    fn offer(&mut self, restart: bool) -> Result<String>;
    fn answer(&mut self, offer: &str) -> Result<String>;
    fn accept(&mut self, answer: &str) -> Result<()>;
    fn receive(&mut self, from: SocketAddr, to: SocketAddr, datagram: &[u8]) -> Result<()>;
    /// Tells the library the time if it asked for that, and empties it.
    fn drain(&mut self, out: &mut Out) -> Result<()>;
    fn send_sound(&mut self, track: usize, time: u32, opus: &[u8]) -> Result<()>;
    fn send_picture(&mut self, track: usize, size: usize, time: u32, data: &[u8]) -> Result<()>;
    /// False if the library has no room for it now.
    fn send_message(&mut self, message: &str) -> Result<bool>;
    fn ask_key(&mut self, from: &str) -> Result<()>;
    /// How many requests for a key picture came as far as the library, if it lets us look.
    fn keys_came(&self) -> String {
        "?".to_owned()
    }
}
