/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `str0m`.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::Instant;

use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::channel::ChannelId;
use str0m::format::Codec;
use str0m::media::{
    Direction, Frequency, KeyframeRequestKind, MediaKind, MediaTime, Mid, Rid, Simulcast,
    SimulcastLayer,
};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};

use crate::side::{Coded, Out, Result, Side, What, text};

struct Track {
    kind: MediaKind,
    names: &'static [&'static str],
    stream: String,
    /// The media section, once it is known.
    mid: Option<Mid>,
    gone: bool,
}

pub struct Str0m {
    rtc: Rtc,
    tracks: Vec<Track>,
    channel_wanted: bool,
    removed: Vec<Mid>,
    pending: Option<SdpPendingOffer>,
    channel: Option<ChannelId>,
    /// Where a picture came from, by the name that `Out` gives it.
    sources: HashMap<String, (Mid, Option<Rid>)>,
    wake: Option<Instant>,
    /// What came out and was not fetched yet. The library must be emptied after every change,
    /// before the next one.
    kept: Out,
    restarting: bool,
    /// Our new address during a restart. The library drops all addresses when the answer comes.
    held: Option<Candidate>,
}

impl Str0m {
    pub fn new() -> Self {
        let rtc = Rtc::builder()
            .clear_codecs()
            .enable_opus(true, false)
            .enable_vp8(true)
            .build(Instant::now());
        Self {
            rtc,
            tracks: Vec::new(),
            channel_wanted: false,
            removed: Vec::new(),
            pending: None,
            channel: None,
            sources: HashMap::new(),
            wake: None,
            kept: Out::default(),
            restarting: false,
            held: None,
        }
    }

    fn write(&mut self, track: usize, size: usize, time: MediaTime, data: &[u8]) -> Result<()> {
        let track = &self.tracks[track];
        let Some(mid) = track.mid.filter(|_| !track.gone) else {
            return Ok(());
        };
        let Some(mut writer) = self.rtc.writer(mid) else {
            return Ok(());
        };
        let wanted = match track.kind {
            MediaKind::Audio => Codec::Opus,
            MediaKind::Video => Codec::Vp8,
        };
        let number = writer
            .payload_params()
            .find(|parameters| parameters.spec().codec == wanted)
            .map(|parameters| parameters.pt());
        let Some(number) = number else {
            return Ok(());
        };
        if track.names.len() > 1 {
            writer = writer.rid(Rid::from(track.names[size]));
        }
        writer
            .write(number, Instant::now(), time, data)
            .map_err(text)?;
        self.empty()
    }

    fn empty(&mut self) -> Result<()> {
        let out = &mut self.kept;
        loop {
            match self.rtc.poll_output().map_err(text)? {
                Output::Timeout(at) => {
                    self.wake = Some(at);
                    return Ok(());
                },
                Output::Transmit(datagram) => {
                    out.datagrams
                        .push((datagram.destination, datagram.contents.to_vec()));
                },
                Output::Event(Event::Connected) => out.states.push("connected".to_owned()),
                Output::Event(Event::IceConnectionStateChange(state)) => {
                    out.states.push(format!("ice-{state:?}"));
                },
                Output::Event(Event::MediaAdded(added)) => {
                    // A section of the other side's offer that a track of ours can use as well.
                    let known = self.tracks.iter().any(|track| track.mid == Some(added.mid));
                    if !known && added.direction.is_sending() {
                        let free = self.tracks.iter_mut().find(|track| {
                            track.mid.is_none() && !track.gone && track.kind == added.kind
                        });
                        if let Some(track) = free {
                            track.mid = Some(added.mid);
                        }
                    }
                },
                Output::Event(Event::MediaData(data)) => {
                    let layer = data.rid.map(|rid| rid.to_string()).unwrap_or_default();
                    let from = format!("{}/{layer}", data.mid);
                    self.sources.insert(from.clone(), (data.mid, data.rid));
                    if data.params.spec().codec == Codec::Opus {
                        out.sounds
                            .push((from, data.time.numer() as u32, data.data.to_vec()));
                    } else {
                        out.pictures.push(Coded {
                            from,
                            layer,
                            stream: String::new(),
                            data: data.data.to_vec(),
                            after_gap: !data.contiguous,
                        });
                    }
                },
                Output::Event(Event::KeyframeRequest(request)) => {
                    for (place, track) in self.tracks.iter().enumerate() {
                        if track.mid != Some(request.mid) {
                            continue;
                        }
                        let size = request.rid.and_then(|rid| {
                            track.names.iter().position(|name| Rid::from(*name) == rid)
                        });
                        out.keys.push((place, size.unwrap_or(0)));
                    }
                },
                Output::Event(Event::ChannelOpen(id, _)) => {
                    self.channel = Some(id);
                    out.channel_open = true;
                },
                Output::Event(Event::ChannelData(data)) => out.messages.push(data.data),
                Output::Event(_) => {},
            }
        }
    }
}

impl Side for Str0m {
    fn add_address(&mut self, address: SocketAddr, base: Option<SocketAddr>) -> Result<String> {
        let candidate = match base {
            None => Candidate::host(address, "udp"),
            Some(base) => Candidate::relayed(address, base, "udp"),
        }
        .map_err(text)?;
        let line = candidate.to_sdp_string();
        if self.restarting {
            self.held = Some(candidate);
            return Ok(line);
        }
        self.rtc.add_local_candidate(candidate);
        self.empty()?;
        Ok(line)
    }

    fn add_candidate(&mut self, line: &str) -> Result<()> {
        // It knows no names in place of addresses. What it cannot read is left out.
        if let Ok(candidate) = Candidate::from_sdp_string(line) {
            self.rtc.add_remote_candidate(candidate);
        }
        self.empty()
    }

    fn add_channel(&mut self) -> Result<()> {
        self.channel_wanted = true;
        Ok(())
    }

    fn add(&mut self, what: What, stream: &str) -> Result<usize> {
        let (kind, names): (_, &'static [&'static str]) = match what {
            What::Sound => (MediaKind::Audio, &[""]),
            What::Video => (MediaKind::Video, &[""]),
            What::Sizes(names) => (MediaKind::Video, names),
        };
        self.tracks.push(Track {
            kind,
            names,
            stream: stream.to_owned(),
            mid: None,
            gone: false,
        });
        Ok(self.tracks.len() - 1)
    }

    fn remove(&mut self, track: usize) -> Result<()> {
        self.tracks[track].gone = true;
        self.removed.extend(self.tracks[track].mid);
        Ok(())
    }

    fn offer(&mut self, restart: bool) -> Result<String> {
        let mut directions = Vec::new();
        for mid in std::mem::take(&mut self.removed) {
            let receives = self
                .rtc
                .media(mid)
                .is_some_and(|media| media.direction().is_receiving());
            directions.push((
                mid,
                if receives {
                    Direction::RecvOnly
                } else {
                    Direction::Inactive
                },
            ));
        }
        let mut change = self.rtc.sdp_api();
        for (mid, direction) in directions {
            change.set_direction(mid, direction);
        }
        for track in &mut self.tracks {
            if track.mid.is_some() || track.gone {
                continue;
            }
            let (direction, sizes) = if track.names.len() > 1 {
                let mut sizes = Simulcast::new();
                for name in track.names {
                    sizes.add_send_layer(SimulcastLayer::new(name));
                }
                (Direction::SendOnly, Some(sizes))
            } else {
                (Direction::SendRecv, None)
            };
            let stream = Some(track.stream.clone());
            track.mid = Some(change.add_media(track.kind, direction, stream, None, sizes));
        }
        if std::mem::take(&mut self.channel_wanted) {
            change.add_channel("trial".to_owned());
        }
        if restart {
            change.ice_restart(false);
        }
        let (offer, pending) = change.apply().ok_or("nothing to offer")?;
        self.pending = Some(pending);
        self.restarting = restart;
        self.empty()?;
        Ok(offer.to_sdp_string())
    }

    fn answer(&mut self, offer: &str) -> Result<String> {
        let offer = SdpOffer::from_sdp_string(offer).map_err(text)?;
        let answer = self.rtc.sdp_api().accept_offer(offer).map_err(text)?;
        self.empty()?;
        Ok(answer.to_sdp_string())
    }

    fn accept(&mut self, answer: &str) -> Result<()> {
        let answer = SdpAnswer::from_sdp_string(answer).map_err(text)?;
        let pending = self.pending.take().ok_or("no offer")?;
        self.rtc
            .sdp_api()
            .accept_answer(pending, answer)
            .map_err(text)?;
        self.restarting = false;
        if let Some(candidate) = self.held.take() {
            self.rtc.add_local_candidate(candidate);
        }
        self.empty()
    }

    fn receive(&mut self, from: SocketAddr, to: SocketAddr, datagram: &[u8]) -> Result<()> {
        let Ok(contents) = datagram.try_into() else {
            return Ok(());
        };
        let receive = Receive {
            proto: Protocol::Udp,
            source: from,
            destination: to,
            contents,
        };
        let input = Input::Receive(Instant::now(), receive);
        if self.rtc.accepts(&input) {
            self.rtc.handle_input(input).map_err(text)?;
            self.empty()?;
        }
        Ok(())
    }

    fn drain(&mut self, out: &mut Out) -> Result<()> {
        let now = Instant::now();
        if self.wake.is_some_and(|at| at <= now) {
            self.rtc.handle_input(Input::Timeout(now)).map_err(text)?;
        }
        self.empty()?;
        *out = std::mem::take(&mut self.kept);
        Ok(())
    }

    fn send_sound(&mut self, track: usize, time: u32, opus: &[u8]) -> Result<()> {
        let time = MediaTime::new(u64::from(time), Frequency::FORTY_EIGHT_KHZ);
        self.write(track, 0, time, opus)
    }

    fn send_picture(&mut self, track: usize, size: usize, time: u32, data: &[u8]) -> Result<()> {
        let time = MediaTime::new(u64::from(time), Frequency::NINETY_KHZ);
        self.write(track, size, time, data)
    }

    fn send_message(&mut self, message: &str) -> Result<bool> {
        let id = self.channel.ok_or("no channel")?;
        let mut channel = self.rtc.channel(id).ok_or("no channel")?;
        let taken = channel.write(false, message.as_bytes()).map_err(text)?;
        self.empty()?;
        Ok(taken)
    }

    fn ask_key(&mut self, from: &str) -> Result<()> {
        let (mid, rid) = self.sources[from];
        let mut writer = self.rtc.writer(mid).ok_or("no media")?;
        writer
            .request_keyframe(rid, KeyframeRequestKind::Pli)
            .map_err(text)?;
        self.empty()
    }
}
