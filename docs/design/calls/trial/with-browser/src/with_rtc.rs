/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `rtc`, the core of webrtc-rs.

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::{Bytes, BytesMut};
use rtc::data_channel::RTCDataChannelId;
use rtc::ice::candidate::candidate_relay::CandidateRelayConfig;
use rtc::interceptor::{
    Attribute, Interceptor, Packet, Registry, Slot, StreamInfo, TaggedInterceptorEvent,
    TaggedPacket,
};
use rtc::media::io::sample_builder::SampleBuilder;
use rtc::media_stream::MediaStreamTrack;
use rtc::peer_connection::configuration::interceptor_registry::register_default_interceptors;
use rtc::peer_connection::configuration::media_engine::{
    MIME_TYPE_OPUS, MIME_TYPE_RTX, MIME_TYPE_VP8, MediaEngine,
};
use rtc::peer_connection::configuration::setting_engine::SettingEngineBuilder;
use rtc::peer_connection::event::{RTCDataChannelEvent, RTCPeerConnectionEvent, RTCTrackEvent};
use rtc::peer_connection::message::RTCMessage;
use rtc::peer_connection::sdp::RTCSessionDescription;
use rtc::peer_connection::transport::{
    CandidateConfig, CandidateHostConfig, RTCIceCandidate, RTCIceCandidateInit,
};
use rtc::peer_connection::{RTCPeerConnection, RTCPeerConnectionBuilder};
use rtc::rtcp::payload_feedbacks::full_intra_request::FullIntraRequest;
use rtc::rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication;
use rtc::rtp;
use rtc::rtp::codec::vp8::{Vp8Packet, Vp8Payloader};
use rtc::rtp::packetizer::Payloader;
use rtc::rtp_transceiver::rtp_sender::{
    RTCPFeedback, RTCRtpCodec, RTCRtpCodecParameters, RTCRtpCodingParameters,
    RTCRtpEncodingParameters, RtpCodecKind,
};
use rtc::rtp_transceiver::{RTCRtpReceiverId, RTCRtpSenderId};
use rtc::sansio::Protocol;
use rtc::shared::error::Error;
use rtc::shared::{TaggedBytesMut, TransportContext, TransportProtocol};

use crate::side::{Coded, Out, Result, Side, What, text};

/// One size of a track.
struct Size {
    ssrc: u32,
    name: &'static str,
    sequence: u16,
    cutter: Vp8Payloader,
}

struct Track {
    sender: RTCRtpSenderId,
    video: bool,
    sizes: Vec<Size>,
    gone: bool,
}

struct Incoming {
    receiver: RTCRtpReceiverId,
    layer: String,
    stream: String,
    builder: Option<SampleBuilder<Vp8Packet>>,
}

pub struct WebrtcRs {
    connection: RTCPeerConnection,
    tracks: Vec<Track>,
    /// By SSRC.
    incoming: HashMap<u32, Incoming>,
    /// What `OnOpen` said of a track, by its name: the receiver and the stream.
    open: HashMap<String, (RTCRtpReceiverId, String)>,
    channel: Option<RTCDataChannelId>,
    keys_came: Arc<AtomicU32>,
    /// The sources that `KeyRequests` took requests for, if it takes them.
    taken: Option<Arc<Mutex<Vec<u32>>>>,
}

fn opus() -> RTCRtpCodec {
    RTCRtpCodec::default()
        .with_mime_type(MIME_TYPE_OPUS.to_owned())
        .with_clock_rate(48_000)
        .with_channels(2)
        .with_sdp_fmtp_line("minptime=10;useinbandfec=1".to_owned())
}

fn vp8() -> RTCRtpCodec {
    let feedback = [("ccm", "fir"), ("nack", ""), ("nack", "pli")]
        .into_iter()
        .map(|(typ, parameter)| {
            RTCPFeedback::default()
                .with_typ(typ.to_owned())
                .with_parameter(parameter.to_owned())
        })
        .collect();
    RTCRtpCodec::default()
        .with_mime_type(MIME_TYPE_VP8.to_owned())
        .with_clock_rate(90_000)
        .with_rtcp_feedback(feedback)
}

impl WebrtcRs {
    /// `prompt`: takes the first way that works. By default the library, when it offers, waits one
    /// second before it takes an address that it learned from a check, and two before a relay.
    /// `take`: requests for a key picture are read in our interceptor and not handed on.
    pub fn new(prompt: bool, take: bool) -> Self {
        let mut media = MediaEngine::default();
        let again = RTCRtpCodec::default()
            .with_mime_type(MIME_TYPE_RTX.to_owned())
            .with_clock_rate(90_000)
            .with_sdp_fmtp_line("apt=96".to_owned());
        for (codec, number, kind) in [
            (opus(), 111, RtpCodecKind::Audio),
            (vp8(), 96, RtpCodecKind::Video),
            (again, 97, RtpCodecKind::Video),
        ] {
            let parameters = RTCRtpCodecParameters::default()
                .with_rtp_codec(codec)
                .with_payload_type(number);
            media.register_codec(parameters, kind).unwrap();
        }
        let keys_came = Arc::new(AtomicU32::new(0));
        let taken = take.then(Arc::default);
        let requests = KeyRequests {
            came: keys_came.clone(),
            taken: taken.clone(),
            ..Default::default()
        };
        let registry = register_default_interceptors(Registry::new(), &mut media)
            .unwrap()
            .with(Slot::App.wire_side(1), requests);
        let mut settings =
            SettingEngineBuilder::new().with_discard_local_candidates_during_ice_restart(true);
        if prompt {
            settings = settings
                .with_srflx_acceptance_min_wait(Some(Duration::ZERO))
                .with_prflx_acceptance_min_wait(Some(Duration::ZERO))
                .with_relay_acceptance_min_wait(Some(Duration::ZERO));
        }
        let connection = RTCPeerConnectionBuilder::new()
            .with_media_engine(media)
            .with_interceptor_registry(registry)
            .with_setting_engine(settings.build())
            .build(Instant::now())
            .unwrap();
        Self {
            connection,
            tracks: Vec::new(),
            incoming: HashMap::new(),
            open: HashMap::new(),
            channel: None,
            keys_came,
            taken,
        }
    }

    /// The name of the media section that a sender belongs to.
    fn section(&mut self, sender: RTCRtpSenderId) -> Option<String> {
        let ids: Vec<_> = self.connection.get_transceivers().collect();
        for id in ids {
            if let Some(transceiver) = self.connection.rtp_transceiver(id) &&
                transceiver.sender() == Some(sender)
            {
                return transceiver.mid().map(str::to_owned);
            }
        }
        None
    }

    fn write(&mut self, track: usize, size: usize, mut packet: rtp::Packet) -> Result<()> {
        if self.tracks[track].gone {
            return Ok(());
        }
        let several = self.tracks[track].sizes.len() > 1;
        let section = if several {
            self.section(self.tracks[track].sender)
        } else {
            None
        };
        let track = &mut self.tracks[track];
        let wanted = if track.video {
            MIME_TYPE_VP8
        } else {
            MIME_TYPE_OPUS
        };
        // None: the browser has stopped the section, and the sender has ended with it.
        let Some(mut sender) = self.connection.rtp_sender(track.sender) else {
            return Ok(());
        };
        let parameters = &sender.get_parameters().rtp_parameters;
        let Some(number) = parameters
            .codecs
            .iter()
            .find(|codec| codec.rtp_codec.mime_type.eq_ignore_ascii_case(wanted))
            .map(|codec| codec.payload_type)
        else {
            // Not agreed on yet.
            return Ok(());
        };
        let extension = |name: &str| {
            parameters
                .header_extensions
                .iter()
                .find(|extension| extension.uri.ends_with(name))
                .map(|extension| extension.id as u8)
        };
        let (section_id, name_id) = (extension(":sdes:mid"), extension(":sdes:rtp-stream-id"));
        let size = &mut track.sizes[size];
        packet.header.version = 2;
        packet.header.ssrc = size.ssrc;
        packet.header.sequence_number = size.sequence;
        packet.header.payload_type = number;
        if several {
            // Each packet of a video in several sizes has to name its media section and its size.
            // The library leaves that to the program.
            let (Some(section), Some(section_id), Some(name_id)) = (section, section_id, name_id)
            else {
                return Err("the sizes were not agreed on".to_owned());
            };
            let header = &mut packet.header;
            header
                .set_extension(section_id, Bytes::from(section))
                .map_err(text)?;
            header
                .set_extension(name_id, Bytes::from_static(size.name.as_bytes()))
                .map_err(text)?;
        }
        size.sequence = size.sequence.wrapping_add(1);
        sender.write_rtp(Instant::now(), packet).map_err(text)
    }

    fn want_keys(&self, wanted: &[u32], out: &mut Out) {
        for (place, track) in self.tracks.iter().enumerate() {
            for (number, size) in track.sizes.iter().enumerate() {
                if wanted.contains(&size.ssrc) {
                    out.keys.push((place, number));
                }
            }
        }
    }

    /// The first packet of a source.
    fn meet(&mut self, track: &str, ssrc: u32) -> Result<Incoming> {
        let Some((id, stream)) = self.open.get(track).cloned() else {
            return Err(format!("a packet of {track}, which is not open"));
        };
        let receiver = self.connection.rtp_receiver(id).ok_or("no receiver")?;
        let video = receiver.track().kind() == RtpCodecKind::Video;
        Ok(Incoming {
            receiver: id,
            layer: receiver.track().rid(ssrc).cloned().unwrap_or_default(),
            stream,
            builder: video.then(|| {
                SampleBuilder::new(300, Vp8Packet::default(), 90_000)
                    .with_max_time_delay(Duration::from_millis(400))
                    .with_complete_samples()
            }),
        })
    }
}

impl Side for WebrtcRs {
    fn add_address(&mut self, address: SocketAddr, base: Option<SocketAddr>) -> Result<String> {
        let common = CandidateConfig::default()
            .with_network("udp".to_owned())
            .with_address(address.ip().to_string())
            .with_port(address.port())
            .with_component(1);
        let candidate = match base {
            None => CandidateHostConfig::default()
                .with_base_config(common)
                .new_candidate_host(),
            Some(base) => CandidateRelayConfig::default()
                .with_base_config(common)
                .with_rel_addr(base.ip().to_string())
                .with_rel_port(base.port())
                .new_candidate_relay(),
        };
        let line = RTCIceCandidate::from(&candidate.map_err(text)?)
            .to_json()
            .map_err(text)?;
        self.connection
            .add_local_candidate(line.clone())
            .map_err(text)?;
        Ok(line.candidate)
    }

    fn add_candidate(&mut self, line: &str) -> Result<()> {
        let candidate = RTCIceCandidateInit::default().with_candidate(line.to_owned());
        self.connection
            .add_remote_candidate(candidate)
            .map_err(text)
    }

    fn add_channel(&mut self) -> Result<()> {
        self.connection
            .create_data_channel("trial", None)
            .map(drop)
            .map_err(text)
    }

    fn add(&mut self, what: What, stream: &str) -> Result<usize> {
        let place = self.tracks.len();
        let (video, names): (bool, &[&'static str]) = match what {
            What::Sound => (false, &[""]),
            What::Video => (true, &[""]),
            What::Sizes(names) => (true, names),
        };
        let mut sizes = Vec::new();
        let mut encodings = Vec::new();
        for (i, name) in names.iter().copied().enumerate() {
            let ssrc = 10_000 + 10 * place as u32 + i as u32;
            let mut coding = RTCRtpCodingParameters::default().with_ssrc(ssrc);
            if !name.is_empty() {
                coding = coding.with_rid(name.to_owned());
            }
            encodings.push(
                RTCRtpEncodingParameters::default()
                    .with_rtp_coding_parameters(coding)
                    .with_codec(if video { vp8() } else { opus() }),
            );
            let mut cutter = Vp8Payloader::default();
            cutter.enable_picture_id = true;
            sizes.push(Size {
                ssrc,
                name,
                sequence: 100,
                cutter,
            });
        }
        let (kind, name) = if video {
            (RtpCodecKind::Video, format!("{stream}-video"))
        } else {
            (RtpCodecKind::Audio, format!("{stream}-sound"))
        };
        let track = MediaStreamTrack::new(stream.to_owned(), name.clone(), name, kind, encodings);
        let sender = self.connection.add_track(track).map_err(text)?;
        self.tracks.push(Track {
            sender,
            video,
            sizes,
            gone: false,
        });
        Ok(place)
    }

    fn remove(&mut self, track: usize) -> Result<()> {
        self.tracks[track].gone = true;
        self.connection
            .remove_track(self.tracks[track].sender)
            .map_err(text)
    }

    fn offer(&mut self, restart: bool) -> Result<String> {
        if restart {
            self.connection.restart_ice();
        }
        let offer = self.connection.create_offer(None).map_err(text)?;
        let sdp = offer.sdp.clone();
        self.connection
            .set_local_description(Instant::now(), offer)
            .map_err(text)?;
        Ok(sdp)
    }

    fn answer(&mut self, offer: &str) -> Result<String> {
        let now = Instant::now();
        let offer = RTCSessionDescription::offer(offer.to_owned()).map_err(text)?;
        self.connection
            .set_remote_description(now, offer)
            .map_err(text)?;
        let answer = self.connection.create_answer(None).map_err(text)?;
        let sdp = answer.sdp.clone();
        self.connection
            .set_local_description(now, answer)
            .map_err(text)?;
        Ok(sdp)
    }

    fn accept(&mut self, answer: &str) -> Result<()> {
        let answer = RTCSessionDescription::answer(answer.to_owned()).map_err(text)?;
        self.connection
            .set_remote_description(Instant::now(), answer)
            .map_err(text)
    }

    fn receive(&mut self, from: SocketAddr, to: SocketAddr, datagram: &[u8]) -> Result<()> {
        let way = TransportContext::new(to, from, TransportProtocol::UDP);
        let datagram = TaggedBytesMut::new(Instant::now(), way, BytesMut::from(datagram));
        self.connection.handle_read(datagram).map_err(text)
    }

    fn drain(&mut self, out: &mut Out) -> Result<()> {
        let now = Instant::now();
        if self.connection.poll_timeout().is_some_and(|at| at <= now) {
            self.connection.handle_timeout(now).map_err(text)?;
        }
        while let Some(event) = self.connection.poll_event() {
            match event {
                RTCPeerConnectionEvent::OnConnectionStateChangeEvent(state) => {
                    out.states.push(state.to_string());
                },
                RTCPeerConnectionEvent::OnTrack(RTCTrackEvent::OnOpen(track)) => {
                    let stream = track.stream_ids.first().cloned().unwrap_or_default();
                    self.open
                        .insert(track.track_id, (track.receiver_id, stream));
                },
                RTCPeerConnectionEvent::OnDataChannel(RTCDataChannelEvent::OnOpen(id)) => {
                    self.channel = Some(id);
                    out.channel_open = true;
                },
                _ => {},
            }
        }
        while let Some(message) = self.connection.poll_read() {
            match message.message {
                RTCMessage::RtpPacket(track, packet) => {
                    let ssrc = packet.header.ssrc;
                    if !self.incoming.contains_key(&ssrc) {
                        let incoming = self.meet(&track, ssrc)?;
                        self.incoming.insert(ssrc, incoming);
                    }
                    match &mut self.incoming.get_mut(&ssrc).unwrap().builder {
                        Some(builder) => builder.push(now, packet),
                        None => {
                            let time = packet.header.timestamp;
                            out.sounds
                                .push((ssrc.to_string(), time, packet.payload.to_vec()));
                        },
                    }
                },
                RTCMessage::RtcpPacket(_, packets) => {
                    self.want_keys(&sources_wanted(&packets), out);
                },
                RTCMessage::DataChannelMessage(_, message) => {
                    out.messages.push(message.data.to_vec());
                },
                _ => {},
            }
        }
        if let Some(taken) = &self.taken {
            let wanted = std::mem::take(&mut *taken.lock().unwrap());
            self.want_keys(&wanted, out);
        }
        for (ssrc, incoming) in &mut self.incoming {
            let Some(builder) = &mut incoming.builder else {
                continue;
            };
            while let Some(sample) = builder.pop(now) {
                out.pictures.push(Coded {
                    from: ssrc.to_string(),
                    layer: incoming.layer.clone(),
                    stream: incoming.stream.clone(),
                    after_gap: sample.prev_dropped_packets > sample.prev_padding_packets,
                    data: sample.data.to_vec(),
                });
            }
        }
        while let Some(datagram) = self.connection.poll_write() {
            out.datagrams
                .push((datagram.transport.peer_addr, datagram.message.to_vec()));
        }
        Ok(())
    }

    fn send_sound(&mut self, track: usize, time: u32, opus: &[u8]) -> Result<()> {
        let mut packet = rtp::Packet::default();
        packet.header.timestamp = time;
        packet.payload = Bytes::copy_from_slice(opus);
        self.write(track, 0, packet)
    }

    fn send_picture(&mut self, track: usize, size: usize, time: u32, data: &[u8]) -> Result<()> {
        let pieces = self.tracks[track].sizes[size]
            .cutter
            .payload(1_150, &Bytes::copy_from_slice(data))
            .map_err(text)?;
        let count = pieces.len();
        for (i, piece) in pieces.into_iter().enumerate() {
            let mut packet = rtp::Packet::default();
            packet.header.timestamp = time;
            packet.header.marker = i + 1 == count;
            packet.payload = piece;
            self.write(track, size, packet)?;
        }
        Ok(())
    }

    fn send_message(&mut self, message: &str) -> Result<bool> {
        let id = self.channel.ok_or("no channel")?;
        let mut channel = self.connection.data_channel(id).ok_or("no channel")?;
        channel.send_text(Instant::now(), message).map_err(text)?;
        Ok(true)
    }

    fn ask_key(&mut self, from: &str) -> Result<()> {
        let ssrc: u32 = from.parse().unwrap();
        let id = self.incoming[&ssrc].receiver;
        let mut receiver = self.connection.rtp_receiver(id).ok_or("no receiver")?;
        let loss = PictureLossIndication::default().with_media_ssrc(ssrc);
        receiver
            .write_rtcp(Instant::now(), vec![Box::new(loss)])
            .map_err(text)
    }

    fn keys_came(&self) -> String {
        self.keys_came.load(Ordering::Relaxed).to_string()
    }
}

/// The sources that a bundle of reports wants a key picture of.
fn sources_wanted(packets: &[Box<dyn rtc::rtcp::Packet>]) -> Vec<u32> {
    let mut wanted = Vec::new();
    for packet in packets {
        let packet = packet.as_any();
        if let Some(loss) = packet.downcast_ref::<PictureLossIndication>() {
            wanted.push(loss.media_ssrc);
        }
        if let Some(request) = packet.downcast_ref::<FullIntraRequest>() {
            wanted.extend(request.fir.iter().map(|entry| entry.ssrc));
        }
    }
    wanted
}

/// The library keeps the reports of the other side to itself unless an interceptor of the program
/// marks them. Without this one a program never learns that a key picture is wanted.
///
/// Marking them is not enough (issue #2896): the library then drops a whole bundle if its first
/// report begins with our stream of packets sent again. So a real program takes the requests here.
#[derive(Default)]
struct KeyRequests {
    /// Counted here, because the library can still drop a marked report on its way to the program.
    came: Arc<AtomicU32>,
    /// If set, the sources go here, and nothing is marked.
    taken: Option<Arc<Mutex<Vec<u32>>>>,
    read: VecDeque<TaggedPacket>,
    write: VecDeque<TaggedPacket>,
}

impl Protocol<TaggedPacket, TaggedPacket, TaggedInterceptorEvent> for KeyRequests {
    type Rout = TaggedPacket;
    type Wout = TaggedPacket;
    type Eout = TaggedInterceptorEvent;
    type Error = Error;
    type Time = Instant;

    fn handle_read(&mut self, mut message: TaggedPacket) -> std::result::Result<(), Error> {
        let wanted = match &message.message.packet {
            Packet::Rtcp(packets) => sources_wanted(packets),
            _ => Vec::new(),
        };
        if !wanted.is_empty() {
            self.came.fetch_add(1, Ordering::Relaxed);
            if let Some(taken) = &self.taken {
                taken.lock().unwrap().extend(wanted);
            } else {
                message.message.add(Attribute::DeliverToApplication);
            }
        }
        self.read.push_back(message);
        Ok(())
    }

    fn poll_read(&mut self) -> Option<TaggedPacket> {
        self.read.pop_front()
    }

    fn handle_write(&mut self, message: TaggedPacket) -> std::result::Result<(), Error> {
        self.write.push_back(message);
        Ok(())
    }

    fn poll_write(&mut self) -> Option<TaggedPacket> {
        self.write.pop_front()
    }

    fn handle_timeout(&mut self, _: Instant) -> std::result::Result<(), Error> {
        Ok(())
    }

    fn poll_timeout(&mut self) -> Option<Instant> {
        None
    }
}

impl Interceptor for KeyRequests {
    fn bind_local_stream(&mut self, _: &StreamInfo) {}
    fn unbind_local_stream(&mut self, _: &StreamInfo) {}
    fn bind_remote_stream(&mut self, _: &StreamInfo) {}
    fn unbind_remote_stream(&mut self, _: &StreamInfo) {}
}
