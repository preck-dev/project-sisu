/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The sound program on rtc, the core of webrtc-rs.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use bytes::{Bytes, BytesMut};
use rtc::interceptor::Registry;
use rtc::media_stream::MediaStreamTrack;
use rtc::peer_connection::configuration::interceptor_registry::register_default_interceptors;
use rtc::peer_connection::configuration::media_engine::{MIME_TYPE_OPUS, MediaEngine};
use rtc::peer_connection::event::RTCPeerConnectionEvent;
use rtc::peer_connection::message::RTCMessage;
use rtc::peer_connection::sdp::RTCSessionDescription;
use rtc::peer_connection::state::RTCPeerConnectionState;
use rtc::peer_connection::transport::{CandidateConfig, CandidateHostConfig, RTCIceCandidate};
use rtc::peer_connection::{RTCPeerConnection, RTCPeerConnectionBuilder};
use rtc::rtp;
use rtc::rtp_transceiver::RTCRtpSenderId;
use rtc::rtp_transceiver::rtp_sender::{
    RTCRtpCodec, RTCRtpCodecParameters, RTCRtpCodingParameters, RTCRtpEncodingParameters,
    RtpCodecKind,
};
use rtc::sansio::Protocol;
use rtc::shared::{TaggedBytesMut, TransportContext, TransportProtocol};
use trial_common::{Drained, Options, Peer, run};

struct WebrtcRs {
    connection: RTCPeerConnection,
    sender: RTCRtpSenderId,
    ssrc: u32,
    sequence: u16,
}

impl WebrtcRs {
    fn new(ssrc: u32) -> Self {
        let opus = RTCRtpCodec::default()
            .with_mime_type(MIME_TYPE_OPUS.to_owned())
            .with_clock_rate(48_000)
            .with_channels(2);
        let mut media = MediaEngine::default();
        let parameters = RTCRtpCodecParameters::default()
            .with_rtp_codec(opus.clone())
            .with_payload_type(111);
        media
            .register_codec(parameters, RtpCodecKind::Audio)
            .unwrap();
        let registry = register_default_interceptors(Registry::new(), &mut media).unwrap();
        let mut connection = RTCPeerConnectionBuilder::new()
            .with_media_engine(media)
            .with_interceptor_registry(registry)
            .build(Instant::now())
            .unwrap();
        let encoding = RTCRtpEncodingParameters::default()
            .with_rtp_coding_parameters(RTCRtpCodingParameters::default().with_ssrc(ssrc))
            .with_codec(opus);
        let track = MediaStreamTrack::new(
            "stream".to_owned(),
            "sound".to_owned(),
            "sound".to_owned(),
            RtpCodecKind::Audio,
            vec![encoding],
        );
        let sender = connection.add_track(track).unwrap();
        Self {
            connection,
            sender,
            ssrc,
            sequence: 0,
        }
    }
}

impl Peer for WebrtcRs {
    fn add_address(&mut self, address: SocketAddr) {
        let candidate = CandidateHostConfig::default()
            .with_base_config(
                CandidateConfig::default()
                    .with_network("udp".to_owned())
                    .with_address(address.ip().to_string())
                    .with_port(address.port())
                    .with_component(1),
            )
            .new_candidate_host()
            .unwrap();
        let candidate = RTCIceCandidate::from(&candidate).to_json().unwrap();
        self.connection.add_local_candidate(candidate).unwrap();
    }

    fn offer(&mut self) -> String {
        let offer = self.connection.create_offer(None).unwrap();
        self.connection
            .set_local_description(Instant::now(), offer)
            .unwrap();
        self.connection.local_description().unwrap().sdp
    }

    fn answer(&mut self, offer: &str) -> String {
        let offer = RTCSessionDescription::offer(offer.to_owned()).unwrap();
        self.connection
            .set_remote_description(Instant::now(), offer)
            .unwrap();
        let answer = self.connection.create_answer(None).unwrap();
        self.connection
            .set_local_description(Instant::now(), answer)
            .unwrap();
        self.connection.local_description().unwrap().sdp
    }

    fn accept(&mut self, answer: &str) {
        let answer = RTCSessionDescription::answer(answer.to_owned()).unwrap();
        self.connection
            .set_remote_description(Instant::now(), answer)
            .unwrap();
    }

    fn receive(&mut self, from: SocketAddr, to: SocketAddr, datagram: &[u8]) {
        let way = TransportContext::new(to, from, TransportProtocol::UDP);
        let datagram = TaggedBytesMut::new(Instant::now(), way, BytesMut::from(datagram));
        self.connection.handle_read(datagram).unwrap();
    }

    fn timeout(&mut self) {
        self.connection.handle_timeout(Instant::now()).unwrap();
    }

    fn drain(&mut self, out: &mut Drained) -> Instant {
        while let Some(datagram) = self.connection.poll_write() {
            out.datagrams
                .push((datagram.transport.peer_addr, datagram.message.to_vec()));
        }
        while let Some(event) = self.connection.poll_event() {
            if let RTCPeerConnectionEvent::OnConnectionStateChangeEvent(state) = event {
                out.connected |= state == RTCPeerConnectionState::Connected;
                out.failed |= state == RTCPeerConnectionState::Failed;
            }
        }
        while let Some(message) = self.connection.poll_read() {
            if let RTCMessage::RtpPacket(_, packet) = message.message {
                out.frames
                    .push((packet.header.timestamp, packet.payload.to_vec()));
            }
        }
        self.connection
            .poll_timeout()
            .unwrap_or_else(|| Instant::now() + Duration::from_secs(1))
    }

    fn send(&mut self, rtp_time: u32, opus: &[u8]) {
        let mut sender = self.connection.rtp_sender(self.sender).unwrap();
        let mut packet = rtp::Packet::default();
        packet.header.version = 2;
        packet.header.ssrc = self.ssrc;
        packet.header.sequence_number = self.sequence;
        packet.header.timestamp = rtp_time;
        packet.header.payload_type = sender
            .get_parameters()
            .rtp_parameters
            .codecs
            .first()
            .unwrap()
            .payload_type;
        packet.payload = Bytes::copy_from_slice(opus);
        self.sequence = self.sequence.wrapping_add(1);
        sender.write_rtp(Instant::now(), packet).unwrap();
    }
}

fn main() {
    let options = Options::read();
    run(
        &mut WebrtcRs::new(if options.offers { 1_111 } else { 2_222 }),
        &options,
    );
}
