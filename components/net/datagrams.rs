// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Datagrams for calls (`docs/design/calls.md`, step 1). A page's process has no socket: it asks,
//! and the first process holds the socket, which the door makes ([`crate::door::DatagramSocket`]).
//!
//! The library that speaks ICE runs in the page's process and cannot be trusted, so the rules
//! are here:
//!
//! * to an address that has not answered, only connection checks (STUN) go, and few;
//! * an address has **answered** a socket when a STUN response came from it for a request that
//!   the socket sent to it;
//! * nothing goes to an address of the local network (this computer and its IPv6 /64 among
//!   them) unless a check has come from it;
//! * nothing at all goes to a public address at which this computer has been seen: by servers of
//!   the asking process, or by two that do not belong together;
//! * sockets, addresses and bytes have limits, for one page and for all;
//! * no address of the local network is told to a page as one that this computer was seen at;
//! * nothing at all with a proxy, and everything ends with its page.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use net_traits::request::UnreadableReport;
use net_traits::{DatagramAction, DatagramEvent, DatagramRefusal};
use parking_lot::Mutex;
use servo_base::generic_channel::{CallbackSetter, GenericCallback};
use servo_base::id::PipelineId;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::async_runtime::spawn_task;
use crate::door::{self, DatagramSocket, Gate};

/// The sockets that one page, and all pages, have at once.
pub const SOCKETS_OF_A_PAGE: usize = 4;
pub const SOCKETS: usize = 64;
/// The addresses that the sockets of one page, and of all pages, know at once.
pub const ADDRESSES_OF_A_PAGE: usize = 64;
pub const ADDRESSES: usize = 256;
/// The bytes of one page, and of all pages, in a second, in each direction.
pub const BYTES_OF_A_PAGE: usize = 2 * 1024 * 1024;
pub const BYTES: usize = 8 * 1024 * 1024;
/// What a datagram counts beside what it carries: the IPv6 and UDP headers. Without it the limit
/// of bytes would be none for empty datagrams.
pub const DATAGRAM_HEADERS: usize = 48;
/// The largest datagram.
pub const LARGEST_DATAGRAM: usize = 1500;
/// The largest datagram that goes to an address that has not answered.
pub const LARGEST_CHECK: usize = 576;
/// The connection checks that one socket sends to an address that does not answer.
pub const CHECKS_OF_A_SOCKET: usize = 16;
/// The checks without an answer in [`CHECK_WINDOW`], of all sockets: to one computer, and to all.
/// A page cannot get more by opening another socket or by loading again.
pub const UNANSWERED_TO_A_COMPUTER: usize = 64;
pub const UNANSWERED: usize = 1200;
pub const CHECK_WINDOW: Duration = Duration::from_secs(60);
/// The connection checks of one address that are remembered until they are answered.
const CHECKS_HEARD: usize = 8;
/// What waits to be sent on one socket. What does not fit is lost, as a datagram may be.
const WAITING: usize = 64;
/// How many reads may fail in a row before a socket is given up.
const FAILED_READS: usize = 100;
/// The public addresses of this computer that are remembered, of ordinary and of private pages
/// each: for all processes, and for one.
pub const OWN_ADDRESSES: usize = 256;
pub const OWN_ADDRESSES_OF_A_PROCESS: usize = 8;

/// What the rules have to know about addresses. A test gives its own.
#[derive(Clone, Copy)]
pub struct Surroundings {
    /// Whether an address is one of the local network (or of this computer).
    pub is_local: fn(IpAddr) -> bool,
    /// The address of this computer that a datagram to this one leaves from.
    pub own: fn(SocketAddr) -> Option<IpAddr>,
    /// The address that a socket is bound to, over IPv4 or IPv6: any.
    pub here: fn(bool) -> IpAddr,
}

impl Default for Surroundings {
    fn default() -> Self {
        Self {
            is_local: is_local_network,
            own: door::own_address,
            here: door::any_address,
        }
    }
}

/// Whether `address` is not one of the public internet.
pub fn is_local_network(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_local_v4(address),
        IpAddr::V6(address) => is_local_v6(address),
    }
}

fn is_local_v4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    address.is_private() ||
        address.is_loopback() ||
        address.is_link_local() ||
        address.is_multicast() ||
        address.is_broadcast() ||
        a == 0 ||
        a >= 240 ||
        // Shared between a provider and its customers (RFC 6598).
        (a == 100 && (64..128).contains(&b)) ||
        (a, b, c) == (192, 0, 0) ||
        (a == 198 && (18..20).contains(&b))
}

fn is_local_v6(address: Ipv6Addr) -> bool {
    if ipv4_within(address).into_iter().flatten().any(is_local_v4) {
        return true;
    }
    match address.segments() {
        // An IPv4 address, written as an IPv6 one or translated to it.
        [0, 0, 0, 0, 0, 0xffff, ..] | [0x64, 0xff9b, 0, 0, 0, 0, ..] => false,
        // Only 2000::/3 is global unicast.
        [first, ..] => first & 0xe000 != 0x2000,
    }
}

/// The IPv4 addresses that an IPv6 address is another way of writing, or leads through.
fn ipv4_within(address: Ipv6Addr) -> [Option<Ipv4Addr>; 2] {
    let joined = |high: u16, low: u16| {
        let [a, b] = high.to_be_bytes();
        let [c, d] = low.to_be_bytes();
        Some(Ipv4Addr::new(a, b, c, d))
    };
    match address.segments() {
        // Mapped, NAT64 (RFC 6052).
        [0, 0, 0, 0, 0, 0xffff, high, low] | [0x64, 0xff9b, 0, 0, 0, 0, high, low] => {
            [joined(high, low), None]
        },
        // 6to4 (RFC 3056).
        [0x2002, high, low, ..] => [joined(high, low), None],
        // Teredo (RFC 4380): its server, and the client with every bit turned over.
        [0x2001, 0, server_high, server_low, _, _, high, low] => {
            [joined(server_high, server_low), joined(!high, !low)]
        },
        // ISATAP (RFC 5214).
        [_, _, _, _, 0 | 0x200, 0x5efe, high, low] => [joined(high, low), None],
        _ => [None, None],
    }
}

/// A public address at which this computer has been seen, as it is compared.
#[derive(Clone, Copy, PartialEq)]
enum Own {
    V4(Ipv4Addr),
    /// An IPv6 one stands for its /64, as in [`Datagrams::is_near`].
    V6([u16; 4]),
}

impl Own {
    fn of(address: IpAddr) -> Self {
        match address.to_canonical() {
            IpAddr::V4(address) => Self::V4(address),
            // 6to4 and Teredo carry the IPv4 address of this side: that is what is its own.
            IpAddr::V6(address) => match (address.segments(), ipv4_within(address)) {
                ([0x2002, ..], [Some(v4), _]) | ([0x2001, 0, ..], [_, Some(v4)]) => Self::V4(v4),
                ([a, b, c, d, ..], _) => Self::V6([a, b, c, d]),
            },
        }
    }

    /// Whether a datagram to `to` would go there, however `to` is written.
    fn is_reached_by(self, to: IpAddr) -> bool {
        match (self, to) {
            (Self::V4(own), IpAddr::V4(to)) => own == to,
            (Self::V4(own), IpAddr::V6(to)) => ipv4_within(to).contains(&Some(own)),
            (Self::V6(own), IpAddr::V6(to)) => own == to.segments()[..4],
            (Self::V6(_), IpAddr::V4(_)) => false,
        }
    }
}

/// Who said an address: a server's IPv4 /16 or IPv6 /32. Servers in one of these may belong
/// together.
fn server_of(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V4(address) => {
            let [a, b, ..] = address.octets();
            Ipv4Addr::new(a, b, 0, 0).into()
        },
        IpAddr::V6(address) => {
            let [a, b, ..] = address.segments();
            Ipv6Addr::new(a, b, 0, 0, 0, 0, 0, 0).into()
        },
    }
}

/// Whose socket it is.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Owner {
    /// A page of the private session.
    pub private: bool,
    /// The content process, as the first process numbers it. With one process all are the same.
    pub process: UnreadableReport,
}

/// A server's word on where it saw this computer.
#[derive(Clone, Copy, PartialEq)]
struct Said {
    own: Own,
    /// See [`server_of`].
    server: IpAddr,
    /// The process whose check it answered.
    process: UnreadableReport,
}

/// Addresses that stand for no one computer. Nothing is ever sent to them.
fn is_no_computer(address: SocketAddr) -> bool {
    let ip = address.ip();
    address.port() == 0 ||
        ip.is_unspecified() ||
        ip.is_multicast() ||
        matches!(ip, IpAddr::V4(ip) if ip.is_broadcast() || ip.octets()[0] == 0)
}

const MAGIC_COOKIE: [u8; 4] = [0x21, 0x12, 0xa4, 0x42];
const BINDING: u16 = 0x001;
const ALLOCATE: u16 = 0x003;

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Request,
    Indication,
    Response,
}

/// A STUN message (RFC 8489).
struct Stun<'a> {
    class: Class,
    method: u16,
    transaction: [u8; 12],
    attributes: &'a [u8],
}

impl<'a> Stun<'a> {
    fn read(data: &'a [u8]) -> Option<Self> {
        let (header, attributes) = data.split_first_chunk::<20>()?;
        let kind = u16::from_be_bytes([header[0], header[1]]);
        let length = usize::from(u16::from_be_bytes([header[2], header[3]]));
        if kind & 0xc000 != 0 ||
            header[4..8] != MAGIC_COOKIE ||
            length != attributes.len() ||
            length % 4 != 0
        {
            return None;
        }
        let class = match kind & 0x0110 {
            0x0000 => Class::Request,
            0x0010 => Class::Indication,
            _ => Class::Response,
        };
        Some(Self {
            class,
            method: (kind & 0x000f) | ((kind & 0x00e0) >> 1) | ((kind & 0x3e00) >> 2),
            transaction: header[8..20].try_into().ok()?,
            attributes,
        })
    }

    /// The addresses of `MAPPED-ADDRESS` and `XOR-MAPPED-ADDRESS`: where the other side saw the
    /// receiver of this message.
    fn mapped(&self) -> Vec<IpAddr> {
        let mut found = Vec::new();
        let mut rest = self.attributes;
        while let Some((header, after)) = rest.split_first_chunk::<4>() {
            let kind = u16::from_be_bytes([header[0], header[1]]);
            let length = usize::from(u16::from_be_bytes([header[2], header[3]]));
            let Some(value) = after.get(..length) else {
                break;
            };
            if kind == 0x0001 || kind == 0x0020 {
                let mut mask = [0; 16];
                if kind == 0x0020 {
                    mask[..4].copy_from_slice(&MAGIC_COOKIE);
                    mask[4..].copy_from_slice(&self.transaction);
                }
                let unmasked: Vec<u8> =
                    value.iter().skip(4).zip(mask).map(|(a, b)| a ^ b).collect();
                match (value.get(1), unmasked.len()) {
                    (Some(1), 4) => {
                        found.extend(<[u8; 4]>::try_from(unmasked).ok().map(IpAddr::from))
                    },
                    (Some(2), 16) => {
                        found.extend(<[u8; 16]>::try_from(unmasked).ok().map(IpAddr::from))
                    },
                    _ => {},
                }
            }
            rest = after.get(length.next_multiple_of(4)..).unwrap_or_default();
        }
        found
    }
}

/// What one address is to one socket.
#[derive(Default)]
struct Peer {
    /// It has answered a check of this socket: anything may go to it.
    answered: bool,
    /// A check has come from it.
    heard: bool,
    /// The checks that were sent to it and have no answer, by their transaction.
    asked: Vec<[u8; 12]>,
    /// The checks that came from it and have not been answered, by their transaction.
    theirs: VecDeque<[u8; 12]>,
    /// When the socket first knew it: the smaller, the longer ago.
    since: u64,
}

impl Peer {
    /// Nothing but its own checks says that it is there, and they can have any sender written
    /// on them. It makes room for a new address.
    fn only_heard(&self) -> bool {
        !self.answered && self.asked.is_empty()
    }
}

struct Socket {
    page: PipelineId,
    owner: Owner,
    ipv6: bool,
    peers: HashMap<SocketAddr, Peer>,
}

/// So many bytes in a second, and no more at once.
struct Bytes {
    most: f64,
    left: f64,
    at: Instant,
}

impl Bytes {
    fn new(most: usize, now: Instant) -> Self {
        Self {
            most: most as f64,
            left: most as f64,
            at: now,
        }
    }

    fn has(&mut self, bytes: usize, now: Instant) -> bool {
        let passed = now.saturating_duration_since(self.at).as_secs_f64();
        self.left = (self.left + passed * self.most).min(self.most);
        self.at = now;
        self.left >= bytes as f64
    }

    fn take(&mut self, bytes: usize) {
        self.left -= bytes as f64;
    }
}

/// The bytes of both directions.
struct Traffic {
    sent: Bytes,
    received: Bytes,
}

impl Traffic {
    fn new(most: usize, now: Instant) -> Self {
        Self {
            sent: Bytes::new(most, now),
            received: Bytes::new(most, now),
        }
    }
}

struct Page {
    traffic: Traffic,
    /// Cancelled when the page is gone.
    gone: CancellationToken,
}

/// What the rules count and remember, for all sockets.
struct Ledger {
    sockets: HashMap<u64, Socket>,
    pages: HashMap<PipelineId, Page>,
    /// The checks without an answer, the oldest first: when, to whom, of which socket.
    unanswered: VecDeque<(Instant, SocketAddr, u64)>,
    /// The public addresses at which this computer has been seen, the oldest first: as ordinary
    /// pages have learned them, and as those of the private session have.
    own: [VecDeque<Said>; 2],
    traffic: Traffic,
    next: u64,
}

/// Why a datagram does not go now.
enum Held {
    Refused(DatagramRefusal),
    /// Nothing is against it so far, but the system has to be asked about its address.
    AskTheSystem,
}

impl From<DatagramRefusal> for Held {
    fn from(why: DatagramRefusal) -> Self {
        Self::Refused(why)
    }
}

impl Ledger {
    /// Remember that `server` saw this computer at `address`, as it told a socket of `owner`.
    /// A process makes room for a new word from its own. When all is full, the one that has
    /// most does, the newest of equals: so what others have learned stays.
    fn seen_at(&mut self, owner: Owner, address: IpAddr, server: IpAddr) {
        let own = &mut self.own[usize::from(owner.private)];
        let said = Said {
            own: Own::of(address),
            server: server_of(server),
            process: owner.process,
        };
        if own.contains(&said) {
            return;
        }
        let of = |process| own.iter().filter(|said| said.process == process).count();
        let full = if of(owner.process) >= OWN_ADDRESSES_OF_A_PROCESS {
            Some(owner.process)
        } else if own.len() >= OWN_ADDRESSES {
            own.iter()
                .map(|said| said.process)
                .max_by_key(|process| of(*process))
        } else {
            None
        };
        if let Some(full) = full &&
            let Some(oldest) = own.iter().position(|said| said.process == full)
        {
            own.remove(oldest);
        }
        own.push_back(said);
    }

    /// Whether `to` is a public address of this computer for a socket of `owner`: a server said
    /// so to its process, or two servers that do not belong together said so to any. One server
    /// alone, which a page chooses, takes nothing from other processes.
    fn is_own(&self, owner: Owner, to: IpAddr) -> bool {
        let mut first = None;
        self.own[usize::from(owner.private)]
            .iter()
            .filter(|said| said.own.is_reached_by(to))
            .any(|said| {
                said.process == owner.process || *first.get_or_insert(said.server) != said.server
            })
    }

    /// What has to be forgotten so that a socket of `page` may know one more address: nothing
    /// while there is room, else the address that was only heard longest ago. `Err` if there is
    /// none to forget.
    fn room_for_an_address(&self, page: PipelineId) -> Result<Option<(u64, SocketAddr)>, ()> {
        let (mut all, mut of_page) = (0, 0);
        for socket in self.sockets.values() {
            all += socket.peers.len();
            if socket.page == page {
                of_page += socket.peers.len();
            }
        }
        let page_is_full = of_page >= ADDRESSES_OF_A_PAGE;
        if !page_is_full && all < ADDRESSES {
            return Ok(None);
        }
        self.sockets
            .iter()
            // Forgetting another page's address makes no room for a page that is full.
            .filter(|(_, socket)| !page_is_full || socket.page == page)
            .flat_map(|(id, socket)| socket.peers.iter().map(move |(to, peer)| (*id, *to, peer)))
            .filter(|(.., peer)| peer.only_heard())
            .min_by_key(|(.., peer)| peer.since)
            .map(|(id, address, _)| Some((id, address)))
            .ok_or(())
    }

    /// The entry of `address` for the socket `id`, made if there is none, for which `forgotten`
    /// (of [`Self::room_for_an_address`]) goes.
    fn peer(
        &mut self,
        id: u64,
        address: SocketAddr,
        forgotten: Option<(u64, SocketAddr)>,
    ) -> Option<&mut Peer> {
        if let Some((socket, address)) = forgotten &&
            let Some(socket) = self.sockets.get_mut(&socket)
        {
            socket.peers.remove(&address);
        }
        self.next += 1;
        let since = self.next;
        let peers = &mut self.sockets.get_mut(&id)?.peers;
        Some(peers.entry(address).or_insert_with(|| Peer {
            since,
            ..Peer::default()
        }))
    }
}

/// The rules and the counts of all datagram sockets. The browser has one ([`Datagrams::shared`]).
pub struct Datagrams {
    ledger: Mutex<Ledger>,
    around: Surroundings,
}

impl Datagrams {
    pub fn new(around: Surroundings) -> Arc<Self> {
        Arc::new(Self {
            ledger: Mutex::new(Ledger {
                sockets: HashMap::new(),
                pages: HashMap::new(),
                unanswered: VecDeque::new(),
                own: Default::default(),
                traffic: Traffic::new(BYTES, Instant::now()),
                next: 0,
            }),
            around,
        })
    }

    /// The one of the browser: its limits for all hold for public and private pages together.
    pub fn shared() -> &'static Arc<Self> {
        static SHARED: LazyLock<Arc<Datagrams>> =
            LazyLock::new(|| Datagrams::new(Surroundings::default()));
        &SHARED
    }

    /// Whether `to` is near, though its address alone does not say so: this computer, or over
    /// IPv6 one of the same /64, where a home network has public addresses. So is an address
    /// for which the system does not say.
    fn is_near(&self, to: SocketAddr) -> bool {
        // This computer's own IPv4 address written as an IPv6 one. That the system has no way
        // to an IPv4 address says nothing here: a network of IPv6 alone reaches it this way.
        if let IpAddr::V6(ip) = to.ip() &&
            ipv4_within(ip).into_iter().flatten().any(|v4| {
                (self.around.own)(SocketAddr::new(v4.into(), to.port())) == Some(v4.into())
            })
        {
            return true;
        }
        match ((self.around.own)(to), to.ip()) {
            (Some(IpAddr::V6(own)), IpAddr::V6(to)) => own.segments()[..4] == to.segments()[..4],
            (Some(own), to) => own == to,
            (None, _) => true,
        }
    }

    /// A place for one more socket of `page`: its number, and what is cancelled with the page.
    pub fn add(
        &self,
        page: PipelineId,
        owner: Owner,
        ipv6: bool,
        now: Instant,
    ) -> Result<(u64, CancellationToken), DatagramRefusal> {
        let mut ledger = self.ledger.lock();
        let of_page = ledger.sockets.values().filter(|s| s.page == page).count();
        if of_page >= SOCKETS_OF_A_PAGE || ledger.sockets.len() >= SOCKETS {
            return Err(DatagramRefusal::TooManySockets);
        }
        ledger.next += 1;
        let id = ledger.next;
        ledger.sockets.insert(
            id,
            Socket {
                page,
                owner,
                ipv6,
                peers: HashMap::new(),
            },
        );
        let gone = ledger
            .pages
            .entry(page)
            .or_insert_with(|| Page {
                traffic: Traffic::new(BYTES_OF_A_PAGE, now),
                gone: CancellationToken::new(),
            })
            .gone
            .clone();
        Ok((id, gone))
    }

    /// The socket is closed. What its page has sent and been given stays counted until the page
    /// is gone, so that a new socket gives it nothing new.
    pub fn remove(&self, id: u64) {
        self.ledger.lock().sockets.remove(&id);
    }

    /// The page is gone, and with it its sockets.
    pub fn page_gone(&self, page: PipelineId) {
        let mut ledger = self.ledger.lock();
        if let Some(page) = ledger.pages.remove(&page) {
            page.gone.cancel();
        }
        ledger.sockets.retain(|_, socket| socket.page != page);
    }

    /// The private session is over: its sockets close, and what it learned of this computer is
    /// forgotten.
    pub fn end_private_session(&self) {
        let pages: Vec<_> = {
            let mut ledger = self.ledger.lock();
            ledger.own[1].clear();
            let private = ledger.sockets.values().filter(|s| s.owner.private);
            private.map(|s| s.page).collect()
        };
        for page in pages {
            self.page_gone(page);
        }
    }

    /// The sockets that are open.
    pub fn sockets(&self) -> usize {
        self.ledger.lock().sockets.len()
    }

    /// Whether the socket `id` may send `data` to `to` now. If it may, it is counted.
    pub fn may_send(
        &self,
        id: u64,
        to: SocketAddr,
        data: &[u8],
        now: Instant,
    ) -> Result<(), DatagramRefusal> {
        // The system is asked only about what nothing else is against, and not while the
        // ledger is held.
        let mut near = None;
        loop {
            match self.send_if_known(id, to, data, now, near) {
                Ok(()) => return Ok(()),
                Err(Held::Refused(why)) => return Err(why),
                Err(Held::AskTheSystem) => near = Some(self.is_near(to)),
            }
        }
    }

    /// [`Self::may_send`], where `near` is what the system has said of `to`, if it was asked.
    fn send_if_known(
        &self,
        id: u64,
        to: SocketAddr,
        data: &[u8],
        now: Instant,
        near: Option<bool>,
    ) -> Result<(), Held> {
        use DatagramRefusal::*;
        if data.len() > LARGEST_DATAGRAM {
            Err(TooLarge)?;
        }
        let mut ledger = self.ledger.lock();
        let ledger = &mut *ledger;
        let socket = ledger.sockets.get(&id).ok_or(PageGone)?;
        let page = socket.page;
        if is_no_computer(to) ||
            to.is_ipv6() != socket.ipv6 ||
            matches!(to.ip(), IpAddr::V6(ip) if ip.to_ipv4_mapped().is_some())
        {
            Err(NoSuchAddress)?;
        }
        // Also an address that was known before it was learned to be this computer's.
        if ledger.is_own(socket.owner, to.ip()) {
            Err(LocalAddress)?;
        }
        let peer = socket.peers.get(&to);
        // A known address was asked about when it was new, or has sent a check.
        let local = (self.around.is_local)(to.ip()) || near == Some(true);
        if local && !peer.is_some_and(|peer| peer.heard) {
            Err(LocalAddress)?;
        }
        let forgotten = match peer {
            Some(_) => None,
            None => ledger
                .room_for_an_address(page)
                .map_err(|()| TooManyAddresses)?,
        };

        // What is to be noted once nothing else is against it.
        let mut answers = None;
        let mut check = None;
        if !peer.is_some_and(|peer| peer.answered) {
            let stun = Stun::read(data)
                .filter(|_| data.len() <= LARGEST_CHECK)
                .ok_or(NotAnswered)?;
            match stun.class {
                // One answer for each check that came.
                Class::Response
                    if stun.method == BINDING &&
                        peer.is_some_and(|peer| peer.theirs.contains(&stun.transaction)) =>
                {
                    answers = Some(stun.transaction);
                },
                Class::Request if matches!(stun.method, BINDING | ALLOCATE) => {
                    while ledger
                        .unanswered
                        .front()
                        .is_some_and(|(at, ..)| now.saturating_duration_since(*at) >= CHECK_WINDOW)
                    {
                        ledger.unanswered.pop_front();
                    }
                    let to_computer = ledger
                        .unanswered
                        .iter()
                        .filter(|(_, address, _)| address.ip() == to.ip())
                        .count();
                    if peer.is_some_and(|peer| peer.asked.len() >= CHECKS_OF_A_SOCKET) ||
                        to_computer >= UNANSWERED_TO_A_COMPUTER ||
                        ledger.unanswered.len() >= UNANSWERED
                    {
                        Err(TooManyChecks)?;
                    }
                    check = Some(stun.transaction);
                },
                _ => Err(NotAnswered)?,
            }
        }

        let of_page = &mut ledger.pages.get_mut(&page).ok_or(PageGone)?.traffic.sent;
        let bytes = data.len() + DATAGRAM_HEADERS;
        if !of_page.has(bytes, now) || !ledger.traffic.sent.has(bytes, now) {
            Err(TooManyBytes)?;
        }
        if peer.is_none() && near.is_none() {
            return Err(Held::AskTheSystem);
        }
        of_page.take(bytes);
        ledger.traffic.sent.take(bytes);
        let peer = ledger.peer(id, to, forgotten).ok_or(PageGone)?;
        if let Some(transaction) = answers {
            peer.theirs.retain(|other| *other != transaction);
        }
        if let Some(transaction) = check {
            peer.asked.push(transaction);
            ledger.unanswered.push_back((now, to, id));
        }
        Ok(())
    }

    /// Whether what came from `from` to the socket `id` is given to the page.
    pub fn received(&self, id: u64, from: SocketAddr, data: &[u8], now: Instant) -> bool {
        if data.len() > LARGEST_DATAGRAM || is_no_computer(from) {
            return false;
        }
        let stun = Stun::read(data);
        // No address of this computer in the local network is told to a page. Where the other
        // side saw this computer may be any of its addresses (of a VPN, of a second network),
        // so no local one is passed on.
        if stun
            .as_ref()
            .is_some_and(|s| s.mapped().into_iter().any(self.around.is_local))
        {
            return false;
        }
        // Nor is one told as the sender: a router may send a page's own datagram back so. Each
        // network has its own way there, so the system is asked about this one.
        // Where the system does not say, it counts as this computer's.
        if (self.around.is_local)(from.ip()) &&
            (self.around.own)(from).is_none_or(|own| own == from.ip())
        {
            return false;
        }

        let mut ledger = self.ledger.lock();
        let ledger = &mut *ledger;
        let Some(socket) = ledger.sockets.get(&id) else {
            return false;
        };
        let (page, owner) = (socket.page, socket.owner);
        if from.is_ipv6() != socket.ipv6 {
            return false;
        }
        let peer = socket.peers.get(&from);
        let forgotten = match peer {
            Some(_) => None,
            None => match ledger.room_for_an_address(page) {
                Ok(forgotten) => forgotten,
                Err(()) => return false,
            },
        };
        let answered = peer.is_some_and(|peer| peer.answered);
        let check = stun
            .as_ref()
            .filter(|s| s.class == Class::Request && s.method == BINDING);
        let answer = stun.as_ref().filter(|s| {
            s.class == Class::Response && peer.is_some_and(|p| p.asked.contains(&s.transaction))
        });
        // Before an address has answered, only checks and answers to checks are taken from it.
        if !answered && check.is_none() && answer.is_none() {
            return false;
        }
        let Some(of_page) = ledger.pages.get_mut(&page).map(|p| &mut p.traffic.received) else {
            return false;
        };
        let bytes = data.len() + DATAGRAM_HEADERS;
        if !of_page.has(bytes, now) || !ledger.traffic.received.has(bytes, now) {
            return false;
        }
        of_page.take(bytes);
        ledger.traffic.received.take(bytes);

        // Where a server says that it saw this computer, whoever asked it.
        if (answered || answer.is_some()) &&
            let Some(stun) = stun.as_ref().filter(|s| s.class == Class::Response)
        {
            for address in stun.mapped() {
                ledger.seen_at(owner, address, from.ip());
            }
        }

        let Some(peer) = ledger.peer(id, from, forgotten) else {
            return false;
        };
        if let Some(check) = check {
            peer.heard = true;
            // It is there, later than it was asked, or it has begun anew (an ICE restart): a
            // socket that has used up its checks may ask again. The limits of a minute hold.
            if peer.asked.len() >= CHECKS_OF_A_SOCKET {
                peer.asked.clear();
            }
            if !peer.theirs.contains(&check.transaction) {
                if peer.theirs.len() >= CHECKS_HEARD {
                    peer.theirs.pop_front();
                }
                peer.theirs.push_back(check.transaction);
            }
        }
        if answer.is_some() {
            peer.answered = true;
            // Its checks were not unanswered after all.
            ledger
                .unanswered
                .retain(|(_, address, socket)| (*address, *socket) != (from, id));
        }
        true
    }
}

/// Whether a read failed only for the one datagram or notice that it used up. Windows says so of
/// a datagram larger than the buffer (`WSAEMSGSIZE`, where Linux cuts it), and of an earlier
/// datagram that found nobody (`WSAECONNRESET`).
fn is_of_one_datagram(error: &io::Error) -> bool {
    const WSAEMSGSIZE: i32 = 10040;
    const WSAECONNRESET: i32 = 10054;
    cfg!(windows) && matches!(error.raw_os_error(), Some(WSAEMSGSIZE | WSAECONNRESET))
}

/// Open a socket for `page` and serve it until the page closes it or goes away, or `gate` is
/// closed, which is when the proxy setting changes. The page is told of the end.
#[expect(clippy::too_many_arguments)]
pub fn open(
    datagrams: &Arc<Datagrams>,
    page: PipelineId,
    private: bool,
    ipv6: bool,
    events: GenericCallback<DatagramEvent>,
    actions: CallbackSetter<DatagramAction>,
    gate: Gate,
    unreadable_report: UnreadableReport,
) {
    let owner = Owner {
        private,
        process: unreadable_report,
    };
    let (id, gone) = match datagrams.add(page, owner, ipv6, Instant::now()) {
        Ok(place) => place,
        Err(why) => {
            let _ = events.send(DatagramEvent::Closed(why));
            return;
        },
    };
    let (sender, receiver) = mpsc::channel(WAITING);
    let closed = CancellationToken::new();
    // Dropped when the page says so, and with the callback when its process is gone.
    let mut close = Some(closed.clone().drop_guard());
    // This route lasts as long as the page's process keeps its sender, also after the socket is
    // closed, and so does its descriptor here. What `events` holds for the process (in the
    // broker, the socket's place and its descriptors) is counted as long.
    let held = events.clone();
    // The page's process writes these, and they are read on the router, which is one thread for
    // every process: an action that cannot be read ends this socket only.
    actions.set_callback_in_group(unreadable_report.group(), move |action| {
        let _end = unreadable_report.end_at_panic();
        let _held = &held;
        match action {
            Ok(DatagramAction::Send(to, mut data)) => {
                // What waits is small. One byte more stays, so that it is still refused.
                data.truncate(LARGEST_DATAGRAM + 1);
                data.shrink_to_fit();
                let _ = sender.try_send((to, data));
            },
            Ok(DatagramAction::Close) => drop(close.take()),
            Err(error) => {
                unreadable_report.tell(&error.to_string());
                drop(close.take());
            },
        }
    });
    let datagrams = datagrams.clone();
    spawn_task(async move {
        let mut events = events;
        let bound = DatagramSocket::bind((datagrams.around.here)(ipv6), &gate).await;
        let why = match bound {
            Ok(socket) => {
                serve(
                    &datagrams,
                    id,
                    socket,
                    &mut events,
                    receiver,
                    closed,
                    gone,
                    gate,
                )
                .await
            },
            Err(_) if gate.is_closed() => DatagramRefusal::Proxy,
            Err(_) => DatagramRefusal::Failed,
        };
        datagrams.remove(id);
        let _ = events.send(DatagramEvent::Closed(why));
    });
}

#[expect(clippy::too_many_arguments)]
async fn serve(
    datagrams: &Datagrams,
    id: u64,
    socket: DatagramSocket,
    events: &mut GenericCallback<DatagramEvent>,
    mut actions: mpsc::Receiver<(SocketAddr, Vec<u8>)>,
    closed: CancellationToken,
    gone: CancellationToken,
    gate: Gate,
) -> DatagramRefusal {
    if events.send(DatagramEvent::Opened).is_err() {
        return DatagramRefusal::PageGone;
    }
    // One byte more, so that what is too large is seen to be.
    let mut buffer = [0; LARGEST_DATAGRAM + 1];
    let mut failed = 0;
    loop {
        let event = tokio::select! {
            biased;
            () = gone.cancelled() => return DatagramRefusal::PageGone,
            () = gate.closed() => return DatagramRefusal::Proxy,
            () = closed.cancelled() => return DatagramRefusal::Asked,
            Some((to, data)) = actions.recv() => {
                match datagrams.may_send(id, to, &data, Instant::now()) {
                    // A datagram may be lost, and the system's words could name an address.
                    Ok(()) => {
                        let _ = socket.send_to(&data, to).await;
                        continue;
                    },
                    Err(why) => DatagramEvent::NotSent(to, why),
                }
            },
            read = socket.recv_from(&mut buffer) => match read {
                Ok((length, from)) => {
                    failed = 0;
                    let data = &buffer[..length];
                    if !datagrams.received(id, from, data, Instant::now()) {
                        continue;
                    }
                    DatagramEvent::Received(from, data.to_vec())
                },
                // Any sender can cause these, and each takes one datagram or notice with it.
                Err(error) if is_of_one_datagram(&error) => continue,
                Err(_) if failed < FAILED_READS => {
                    failed += 1;
                    continue;
                },
                Err(_) => return DatagramRefusal::Failed,
            },
        };
        if events.send(event).is_err() {
            return DatagramRefusal::PageGone;
        }
    }
}
