/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The network of this side: its socket, a bad line in both directions, and the way through a relay.
//! Both libraries use it. The relay's client is the one of `rtc`, since `str0m` has none.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fmt::Write as _;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

use bytes::BytesMut;
use rtc::crypto;
use rtc::sansio::Protocol as _;
use rtc::shared::{TaggedBytesMut, TransportContext, TransportProtocol};
use rtc::turn::client::{Client, ClientConfig, Event};
use trial_common::Random;

pub struct Line {
    /// Of 1,000 datagrams in each direction so many are lost, and as many others come late.
    pub bad: u64,
    /// Every datagram takes this long, if the line is bad.
    pub delay: Duration,
    /// From our first RTP or RTCP on, all of it is lost for this long. So it goes when the other
    /// side ends its handshake later than we do.
    pub blind: Duration,
}

/// What a datagram is, as far as it shows without the keys: the head of RTP and RTCP is not encrypted
/// (RFC 3711, sections 3.1 and 3.4). Of several reports in one datagram only the first one shows.
fn kind(data: &[u8]) -> String {
    let word = |at: usize| {
        data.get(at..at + 4)
            .map_or(0, |four| u32::from_be_bytes(four.try_into().unwrap()))
    };
    match data {
        [0..=3, ..] => "stun".to_owned(),
        [20..=63, ..] => format!("dtls {}", data[0]),
        [128..=191, 192..=223, ..] => {
            let name = match (data[1], data[0] & 31) {
                (200, _) => "sender-report",
                (201, _) => "receiver-report",
                (205, 1) => "packets-wanted",
                (205, 15) => "arrivals",
                (206, 1 | 4) => "key-wanted",
                _ => "other",
            };
            format!("rtcp {name} {}/{} by {}", data[1], data[0] & 31, word(4))
        },
        [128..=191, second, ..] => format!(
            "rtp {} number {} of {}",
            second & 127,
            word(0) & 0xFFFF,
            word(8)
        ),
        _ => "unknown".to_owned(),
    }
}

/// RTP or RTCP.
pub fn is_media(data: &[u8]) -> bool {
    matches!(data.first(), Some(128..=191))
}

/// (when it is due, a number to keep the order, outwards, the other address, the bytes)
type Waiting = Reverse<(Instant, u64, bool, SocketAddr, Vec<u8>)>;

enum Way {
    Direct(UdpSocket),
    RelayUdp(UdpSocket, Relay),
    RelayTcp(TcpStream, Vec<u8>, Relay),
}

struct Relay {
    client: Client,
    server: SocketAddr,
    from: SocketAddr,
    address: Option<SocketAddr>,
}

pub struct Net {
    way: Way,
    /// The address that the library knows. After `rebind` datagrams leave from another port.
    pub here: SocketAddr,
    line: Line,
    begin: Instant,
    first_media: Option<Instant>,
    /// For each datagram the time in ms, the direction, what became of it and what it is.
    pub log: String,
    /// Requests for a key picture that came to the socket, and those of them that the dice lost.
    pub keys_at_socket: (u32, u32),
    random: Random,
    waiting: BinaryHeap<Waiting>,
    count: u64,
    pub sent: u64,
    pub lost: u64,
    pub late: u64,
}

impl Relay {
    fn new(server: SocketAddr, from: SocketAddr, protocol: TransportProtocol) -> Self {
        // The name and the word that `browsers.sh` starts the relay with.
        let config = ClientConfig::default()
            .with_turn_serv_addr(server)
            .with_local_addr(from)
            .with_transport_protocol(protocol)
            .with_username("trial".to_owned())
            .with_password("trial".to_owned())
            .with_realm("trial.test".to_owned());
        let mut client = Client::new(config, crypto::default_provider().unwrap()).unwrap();
        client.allocate(Instant::now()).unwrap();
        Self {
            client,
            server,
            from,
            address: None,
        }
    }

    fn read(&mut self, data: &[u8], protocol: TransportProtocol) {
        let way = TransportContext::new(self.from, self.server, protocol);
        let message = TaggedBytesMut::new(Instant::now(), way, BytesMut::from(data));
        if let Err(error) = self.client.handle_read(message) {
            eprintln!("relay: {error}");
        }
    }

    fn send(&mut self, to: SocketAddr, data: &[u8]) {
        let Some(address) = self.address else {
            return;
        };
        let now = Instant::now();
        let mut relay = self.client.relay(address).unwrap();
        // Until the relay lets this address through, what is sent is lost. The checks of the
        // connection come again by themselves.
        if relay.send_to(now, data, to).is_err() {
            relay.create_permission(now, to).unwrap();
        }
    }

    /// What the client has to say: bytes for the server, and datagrams from others.
    fn drain(&mut self, out: &mut Vec<Vec<u8>>, came: &mut Vec<(SocketAddr, Vec<u8>)>) {
        let now = Instant::now();
        if self.client.poll_timeout().is_some_and(|at| at <= now) {
            self.client.handle_timeout(now).unwrap();
        }
        while let Some(event) = self.client.poll_event() {
            match event {
                Event::AllocateResponse(_, address) => self.address = Some(address),
                Event::DataIndicationOrChannelData(_, from, data) => {
                    came.push((from, data.to_vec()));
                },
                Event::AllocateError(_, error) | Event::CreatePermissionError(_, error) => {
                    eprintln!("relay: {error}");
                },
                _ => {},
            }
        }
        while let Some(message) = self.client.poll_write() {
            out.push(message.message.to_vec());
        }
    }
}

/// On TCP nothing says where a message to or from the relay ends but its own length (RFC 8656,
/// section 12.5, and RFC 8489, section 6.2.2).
fn length_of_message(data: &[u8]) -> Option<usize> {
    let length = usize::from(u16::from_be_bytes([*data.get(2)?, *data.get(3)?]));
    Some(if data[0] & 0xC0 == 0x40 {
        (4 + length).next_multiple_of(4)
    } else {
        20 + length
    })
}

fn socket(address: SocketAddr) -> UdpSocket {
    let socket = UdpSocket::bind(address).unwrap();
    socket.set_nonblocking(true).unwrap();
    socket
}

impl Net {
    /// `relay`: `-`, `udp` or `tcp`.
    pub fn new(
        address: SocketAddr,
        relay: &str,
        server: SocketAddr,
        line: Line,
        seed: u64,
    ) -> Self {
        let (way, here) = match relay {
            "udp" => {
                let socket = socket(address);
                let from = socket.local_addr().unwrap();
                let relay = Relay::new(server, from, TransportProtocol::UDP);
                (Way::RelayUdp(socket, relay), from)
            },
            "tcp" => {
                let stream = TcpStream::connect(server).unwrap();
                stream.set_nodelay(true).unwrap();
                stream.set_nonblocking(true).unwrap();
                let from = stream.local_addr().unwrap();
                let relay = Relay::new(server, from, TransportProtocol::TCP);
                (Way::RelayTcp(stream, Vec::new(), relay), from)
            },
            _ => {
                let socket = socket(address);
                let here = socket.local_addr().unwrap();
                (Way::Direct(socket), here)
            },
        };
        let mut net = Self {
            way,
            here,
            line,
            begin: Instant::now(),
            first_media: None,
            log: String::new(),
            keys_at_socket: (0, 0),
            random: Random(seed * 7_919 + 1),
            waiting: BinaryHeap::new(),
            count: 0,
            sent: 0,
            lost: 0,
            late: 0,
        };
        if relay != "-" {
            let begin = Instant::now();
            while net.relayed().is_none() {
                assert!(begin.elapsed() < Duration::from_secs(5), "no relay");
                net.receive();
                std::thread::sleep(Duration::from_millis(2));
            }
            net.here = net.relayed().unwrap();
        }
        net
    }

    fn relayed(&self) -> Option<SocketAddr> {
        match &self.way {
            Way::Direct(_) => None,
            Way::RelayUdp(_, relay) | Way::RelayTcp(_, _, relay) => relay.address,
        }
    }

    /// The address that the relay sees, if there is one.
    pub fn base(&self) -> Option<SocketAddr> {
        match &self.way {
            Way::Direct(_) => None,
            Way::RelayUdp(_, relay) | Way::RelayTcp(_, _, relay) => Some(relay.from),
        }
    }

    /// As when a router gives the same connection another port: nobody tells the library.
    pub fn rebind(&mut self) {
        self.way = Way::Direct(socket(SocketAddr::new(self.here.ip(), 0)));
    }

    /// The address that datagrams leave from now, for when the library is told it anew.
    pub fn settle(&mut self) {
        if let Way::Direct(socket) = &self.way {
            self.here = socket.local_addr().unwrap();
        }
    }

    /// The computer is in another network: the old address is gone.
    pub fn change(&mut self, address: SocketAddr) {
        let socket = socket(address);
        self.here = socket.local_addr().unwrap();
        self.way = Way::Direct(socket);
        self.waiting.clear();
    }

    fn note(&mut self, now: Instant, outwards: bool, fate: &str, data: &[u8]) {
        let kind = kind(data);
        if !outwards && kind.starts_with("rtcp key-wanted") {
            self.keys_at_socket.0 += 1;
            self.keys_at_socket.1 += u32::from(fate == "lost");
        }
        let time = (now - self.begin).as_millis();
        let way = if outwards { "out" } else { "in" };
        writeln!(self.log, "{time} {way} {fate} {kind}, {} bytes", data.len()).unwrap();
    }

    fn put(&mut self, outwards: bool, other: SocketAddr, data: Vec<u8>) {
        let now = Instant::now();
        let mut due = now;
        let mut fate = "ok".to_owned();
        if outwards && is_media(&data) {
            let first = *self.first_media.get_or_insert(now);
            if now - first < self.line.blind {
                self.note(now, outwards, "blind", &data);
                return;
            }
        }
        if self.line.bad > 0 {
            due += self.line.delay;
            let dice = self.random.next() % 1_000;
            if dice < self.line.bad {
                self.lost += 1;
                self.note(now, outwards, "lost", &data);
                return;
            }
            if dice < 2 * self.line.bad {
                self.late += 1;
                let more = 20 + self.random.next() % 80;
                due += Duration::from_millis(more);
                fate = format!("late-{more}");
            }
        }
        self.note(now, outwards, &fate, &data);
        self.count += 1;
        self.waiting
            .push(Reverse((due, self.count, outwards, other, data)));
    }

    pub fn send(&mut self, to: SocketAddr, data: Vec<u8>) {
        self.sent += 1;
        self.put(true, to, data);
    }

    fn write(&mut self, to: SocketAddr, data: &[u8]) {
        match &mut self.way {
            // An address that cannot be reached from here is no fault of the library's.
            Way::Direct(socket) => drop(socket.send_to(data, to)),
            Way::RelayUdp(_, relay) | Way::RelayTcp(_, _, relay) => relay.send(to, data),
        }
    }

    /// Everything that is due, in both directions. What is returned goes into the library.
    pub fn receive(&mut self) -> Vec<(SocketAddr, Vec<u8>)> {
        let mut buffer = [0u8; 65_536];
        let mut came = Vec::new();
        match &mut self.way {
            Way::Direct(socket) => {
                while let Ok((length, from)) = socket.recv_from(&mut buffer) {
                    came.push((from, buffer[..length].to_vec()));
                }
            },
            Way::RelayUdp(socket, relay) => {
                while let Ok((length, _)) = socket.recv_from(&mut buffer) {
                    relay.read(&buffer[..length], TransportProtocol::UDP);
                }
                let mut out = Vec::new();
                relay.drain(&mut out, &mut came);
                for message in out {
                    socket.send_to(&message, relay.server).unwrap();
                }
            },
            Way::RelayTcp(stream, data, relay) => {
                loop {
                    match stream.read(&mut buffer) {
                        Ok(0) => panic!("the relay hung up"),
                        Ok(length) => data.extend_from_slice(&buffer[..length]),
                        Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                        Err(error) => panic!("the relay: {error}"),
                    }
                }
                while let Some(length) = length_of_message(data).filter(|n| *n <= data.len()) {
                    let message: Vec<u8> = data.drain(..length).collect();
                    relay.read(&message, TransportProtocol::TCP);
                }
                let mut out = Vec::new();
                relay.drain(&mut out, &mut came);
                stream.set_nonblocking(false).unwrap();
                for message in out {
                    stream.write_all(&message).unwrap();
                }
                stream.set_nonblocking(true).unwrap();
            },
        }
        for (from, data) in came {
            self.put(false, from, data);
        }
        let now = Instant::now();
        let mut inwards = Vec::new();
        while self
            .waiting
            .peek()
            .is_some_and(|Reverse((due, ..))| *due <= now)
        {
            let Reverse((_, _, outwards, other, data)) = self.waiting.pop().unwrap();
            if outwards {
                self.write(other, &data);
            } else {
                inwards.push((other, data));
            }
        }
        inwards
    }
}
