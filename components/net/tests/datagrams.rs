// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The datagrams of calls (`net::datagrams`, `docs/design/calls.md`, step 1): each rule and each
//! refusal. Its own program: one test changes preferences of the whole process.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use DatagramRefusal::*;
use crossbeam_channel::Receiver;
use embedder_traits::{EventLoopWaker, GenericEmbedderProxy};
use net::datagrams::{self, *};
use net::door::Gate;
use net::protocols::ProtocolRegistry;
use net::resource_thread::new_resource_threads;
use net_traits::request::{UnreadableListener, UnreadableReport};
use net_traits::{CoreResourceMsg, DatagramAction, DatagramEvent, DatagramRefusal};
use profile_traits::mem::ProfilerChan as MemProfilerChan;
use profile_traits::time::ProfilerChan;
use servo_base::generic_channel::{
    self, GenericCallback, GenericSender, LazyCallback, lazy_callback,
};
use servo_base::id::{Index, PipelineId, PipelineNamespaceId, TEST_PIPELINE_ID};
use servo_config::prefs;
use tempfile::TempDir;

const WAIT: Duration = Duration::from_secs(20);

#[derive(Clone)]
struct NoWaker;

impl EventLoopWaker for NoWaker {
    fn wake(&self) {}
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }
}

/// The network of public and of private pages. A program starts it once; what has to be kept
/// while it is used is never let go.
fn networks() -> (
    GenericSender<CoreResourceMsg>,
    GenericSender<CoreResourceMsg>,
) {
    static NETWORKS: OnceLock<
        Mutex<(
            GenericSender<CoreResourceMsg>,
            GenericSender<CoreResourceMsg>,
        )>,
    > = OnceLock::new();
    let networks = NETWORKS.get_or_init(|| Mutex::new(start_network()));
    networks.lock().expect("the network").clone()
}

/// The network of public pages.
fn network() -> GenericSender<CoreResourceMsg> {
    networks().0
}

/// The threads of public and of private pages.
fn start_network() -> (
    GenericSender<CoreResourceMsg>,
    GenericSender<CoreResourceMsg>,
) {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let (profiler, profiler_port) = generic_channel::channel().unwrap();
    let (memory, memory_port) = generic_channel::channel().unwrap();
    let (embedder, _) = crossbeam_channel::unbounded();
    let directory = TempDir::new().unwrap();
    let (threads, private_threads, factory, runtime) = new_resource_threads(
        None,
        ProfilerChan(Some(profiler)),
        MemProfilerChan(memory),
        GenericEmbedderProxy {
            sender: embedder,
            event_loop_waker: Box::new(NoWaker),
        },
        directory.path().to_owned(),
        directory.path().to_owned(),
        None,  /* certificate_path */
        false, /* ignore_certificate_errors */
        Arc::new(ProtocolRegistry::default()),
    );
    let networks = (
        threads.core_thread.clone(),
        private_threads.core_thread.clone(),
    );
    std::mem::forget((
        threads,
        private_threads,
        factory,
        runtime,
        profiler_port,
        memory_port,
        directory,
    ));
    networks
}

/// This computer's address where it is none of those that a test sends to.
fn elsewhere(_: SocketAddr) -> Option<IpAddr> {
    Some(Ipv4Addr::new(192, 0, 2, 1).into())
}

/// A local network of 10.0.0.0/8, in which this computer is 10.0.0.1.
fn rules() -> Arc<Datagrams> {
    Datagrams::new(Surroundings {
        is_local: |address| matches!(address, IpAddr::V4(a) if a.octets()[0] == 10),
        // This computer has two networks: 10.0.0.1 is its address towards 10.0.0.x, and
        // 10.1.0.1 towards the others.
        own: |to| match to.ip() {
            IpAddr::V4(to) => Some(Ipv4Addr::new(10, to.octets()[1], 0, 1).into()),
            IpAddr::V6(_) => None,
        },
        ..Surroundings::default()
    })
}

fn pages<const N: usize>() -> [PipelineId; N] {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    std::array::from_fn(|_| PipelineId {
        namespace_id: PipelineNamespaceId(2822),
        index: Index::new(NEXT.fetch_add(1, Ordering::Relaxed)).unwrap(),
    })
}

fn address(text: &str) -> SocketAddr {
    text.parse().unwrap()
}

fn server(last: u8) -> SocketAddr {
    SocketAddr::from(([93, 184, 216, last], 3478))
}

/// A STUN message of the given type, with the transaction `number`.
fn stun(kind: u16, number: u16, attributes: &[u8]) -> Vec<u8> {
    let mut data = kind.to_be_bytes().to_vec();
    data.extend((attributes.len() as u16).to_be_bytes());
    data.extend([0x21, 0x12, 0xa4, 0x42]);
    data.extend([0; 10]);
    data.extend(number.to_be_bytes());
    data.extend(attributes);
    data
}

const REQUEST: u16 = 0x0001;
const INDICATION: u16 = 0x0011;
const ANSWER: u16 = 0x0101;
const ERROR_ANSWER: u16 = 0x0113;
const ALLOCATE_REQUEST: u16 = 0x0003;

fn check(number: u16) -> Vec<u8> {
    stun(REQUEST, number, &[])
}

/// `XOR-MAPPED-ADDRESS` (or the plain `MAPPED-ADDRESS`) of an IPv4 address.
fn mapped(kind: u16, ip: [u8; 4]) -> Vec<u8> {
    let mut data = kind.to_be_bytes().to_vec();
    data.extend([0, 8, 0, 1, 0, 0]);
    let mask = if kind == 0x0020 {
        [0x21, 0x12, 0xa4, 0x42]
    } else {
        [0; 4]
    };
    data.extend(ip.iter().zip(mask).map(|(a, b)| a ^ b));
    data
}

fn socket(rules: &Datagrams, page: PipelineId, now: Instant) -> u64 {
    rules
        .add(page, Owner::default(), false, now)
        .expect("a place")
        .0
}

#[test]
fn test_datagrams_only_checks_go_to_an_address_that_has_not_answered() {
    let (rules, now) = (rules(), Instant::now());
    let id = socket(&rules, pages::<1>()[0], now);
    let to = server(1);
    let mut wrong_cookie = check(1);
    wrong_cookie[4] = 0;
    let mut wrong_length = check(1);
    wrong_length.extend([0; 4]);
    for data in [
        b"hello".to_vec(),
        wrong_cookie,
        wrong_length,
        stun(INDICATION, 1, &[]),
        // An answer to a check that never came.
        stun(ANSWER, 1, &[]),
        // A method that only makes sense to a server that has answered.
        stun(0x0008, 1, &[]),
        stun(REQUEST, 1, &[0; LARGEST_CHECK]),
    ] {
        assert_eq!(rules.may_send(id, to, &data, now), Err(NotAnswered));
    }
    assert_eq!(rules.may_send(id, to, &check(1), now), Ok(()));
    assert_eq!(
        rules.may_send(id, to, &stun(ALLOCATE_REQUEST, 2, &[]), now),
        Ok(())
    );
    // A check is still no answer, and an answer to another transaction is none either.
    assert_eq!(rules.may_send(id, to, b"hello", now), Err(NotAnswered));
    assert!(!rules.received(id, to, &stun(ANSWER, 9, &[]), now));
    assert!(!rules.received(id, to, b"hello", now));
    assert!(!rules.received(id, to, &stun(INDICATION, 1, &[]), now));
    // Nor is the right answer from another address.
    assert!(!rules.received(id, server(2), &stun(ANSWER, 1, &[]), now));
    assert_eq!(rules.may_send(id, to, b"hello", now), Err(NotAnswered));

    assert!(rules.received(id, to, &stun(ERROR_ANSWER, 2, &[]), now));
    assert_eq!(rules.may_send(id, to, b"hello", now), Ok(()));
    assert!(rules.received(id, to, b"hello", now));
    // It answered this socket, not another one.
    let other = socket(&rules, pages::<1>()[0], now);
    assert_eq!(rules.may_send(other, to, b"hello", now), Err(NotAnswered));
}

#[test]
fn test_datagrams_a_check_that_came_is_answered_once() {
    let (rules, now) = (rules(), Instant::now());
    let id = socket(&rules, pages::<1>()[0], now);
    let peer = server(1);
    assert!(rules.received(id, peer, &check(7), now));
    // That it sent a check does not say that it answers.
    assert_eq!(rules.may_send(id, peer, b"hello", now), Err(NotAnswered));
    assert_eq!(
        rules.may_send(id, peer, &stun(ANSWER, 8, &[]), now),
        Err(NotAnswered)
    );
    assert_eq!(rules.may_send(id, peer, &stun(ANSWER, 7, &[]), now), Ok(()));
    assert_eq!(
        rules.may_send(id, peer, &stun(ANSWER, 7, &[]), now),
        Err(NotAnswered)
    );
    // The same check again, as when the answer was lost.
    assert!(rules.received(id, peer, &check(7), now));
    assert_eq!(rules.may_send(id, peer, &stun(ANSWER, 7, &[]), now), Ok(()));
}

#[test]
fn test_datagrams_checks_without_an_answer_are_few() {
    let (rules, now) = (rules(), Instant::now());
    let [page] = pages();
    let to = server(1);
    let mut number = 0;
    let mut send = |id, to, now| {
        number += 1;
        rules.may_send(id, to, &check(number), now)
    };
    // Of one socket to one address.
    let first = socket(&rules, page, now);
    for _ in 0..CHECKS_OF_A_SOCKET {
        assert_eq!(send(first, to, now), Ok(()));
    }
    assert_eq!(send(first, to, now), Err(TooManyChecks));
    // To one computer, whatever the socket and the port.
    let mut sent = CHECKS_OF_A_SOCKET;
    let mut port = 5000;
    while sent < UNANSWERED_TO_A_COMPUTER {
        let id = socket(&rules, page, now);
        port += 1;
        for _ in 0..CHECKS_OF_A_SOCKET.min(UNANSWERED_TO_A_COMPUTER - sent) {
            assert_eq!(send(id, SocketAddr::new(to.ip(), port), now), Ok(()));
            sent += 1;
        }
        // The socket is closed, and what it sent is not forgotten.
        rules.remove(id);
    }
    let again = socket(&rules, page, now);
    assert_eq!(send(again, to, now), Err(TooManyChecks));
    assert_eq!(send(again, server(2), now), Ok(()));
    // Later there is room again.
    assert_eq!(send(again, to, now + CHECK_WINDOW), Ok(()));
}

#[test]
fn test_datagrams_checks_without_an_answer_are_few_for_all() {
    let (rules, now) = (rules(), Instant::now());
    let [page] = pages();
    let mut sent = 0;
    let mut refused = None;
    'all: for socket_number in 0.. {
        let id = socket(&rules, page, now);
        for address_number in 0..ADDRESSES_OF_A_PAGE {
            let to = SocketAddr::from(([93, socket_number, address_number as u8, 1], 3478));
            match rules.may_send(id, to, &check(address_number as u16), now) {
                Ok(()) => sent += 1,
                Err(why) => {
                    refused = Some(why);
                    break 'all;
                },
            }
        }
        rules.remove(id);
    }
    assert_eq!((sent, refused), (UNANSWERED, Some(TooManyChecks)));
}

#[test]
fn test_datagrams_an_answered_check_is_not_counted() {
    let (rules, now) = (rules(), Instant::now());
    let [page] = pages();
    let to = server(1);
    for number in 0..2 * UNANSWERED_TO_A_COMPUTER as u16 {
        let id = socket(&rules, page, now);
        assert_eq!(rules.may_send(id, to, &check(number), now), Ok(()));
        assert!(rules.received(id, to, &stun(ANSWER, number, &[]), now));
        rules.remove(id);
    }
}

#[test]
fn test_datagrams_local_addresses_only_when_the_other_side_is_there() {
    let (rules, now) = (rules(), Instant::now());
    let id = socket(&rules, pages::<1>()[0], now);
    let neighbour = address("10.0.0.2:5000");
    assert_eq!(
        rules.may_send(id, neighbour, &check(1), now),
        Err(LocalAddress)
    );
    // What is no check does not show that it is there.
    assert!(!rules.received(id, neighbour, b"hello", now));
    assert_eq!(
        rules.may_send(id, neighbour, &check(1), now),
        Err(LocalAddress)
    );
    assert!(rules.received(id, neighbour, &check(2), now));
    assert_eq!(
        rules.may_send(id, neighbour, &stun(ANSWER, 2, &[]), now),
        Ok(())
    );
    assert_eq!(rules.may_send(id, neighbour, &check(3), now), Ok(()));
    // Its port, not its computer.
    let other_port = address("10.0.0.2:5001");
    assert_eq!(
        rules.may_send(id, other_port, &check(4), now),
        Err(LocalAddress)
    );
}

#[test]
fn test_datagrams_no_address_of_this_computer_is_told() {
    let (rules, now) = (rules(), Instant::now());
    let id = socket(&rules, pages::<1>()[0], now);
    // As the sender, on either network.
    for own in [address("10.0.0.1:5000"), address("10.1.0.1:5000")] {
        assert!(!rules.received(id, own, &check(1), now));
        assert_eq!(rules.may_send(id, own, &check(1), now), Err(LocalAddress));
    }
    // The other side says where it saw this computer.
    let peer = server(1);
    for (number, kind) in [(1, 0x0001), (2, 0x0020)] {
        assert_eq!(rules.may_send(id, peer, &check(number), now), Ok(()));
        // Any local address: a second network's is not the one on the way to the peer.
        for local in [[10, 0, 0, 1], [10, 9, 0, 7]] {
            let told = stun(ANSWER, number, &mapped(kind, local));
            assert!(!rules.received(id, peer, &told, now));
        }
        // The public one is what a STUN server is asked for.
        let public = stun(ANSWER, number, &mapped(kind, [93, 0, 0, 1]));
        assert!(rules.received(id, peer, &public, now));
    }
}

/// A router may send a page's own datagram back: where the system does not say which address
/// is this computer's, no local sender is taken.
#[test]
fn test_datagrams_a_local_sender_is_dropped_when_the_system_does_not_say() {
    let rules = Datagrams::new(Surroundings {
        is_local: |address| matches!(address, IpAddr::V4(a) if a.octets()[0] == 10),
        own: |_| None,
        ..Surroundings::default()
    });
    let now = Instant::now();
    let id = socket(&rules, pages::<1>()[0], now);
    let neighbour = address("10.0.0.2:5000");
    assert!(!rules.received(id, neighbour, &check(1), now));
    assert_eq!(
        rules.may_send(id, neighbour, &check(1), now),
        Err(LocalAddress)
    );
    // Nor is anything sent to an address that it does not say this of.
    assert_eq!(
        rules.may_send(id, server(1), &check(1), now),
        Err(LocalAddress)
    );
}

/// This computer's public addresses, and over IPv6 the computers of its /64.
#[test]
fn test_datagrams_public_addresses_that_are_near() {
    let rules = Datagrams::new(Surroundings {
        is_local: |_| false,
        own: |to| match to.ip() {
            IpAddr::V4(_) => Some(Ipv4Addr::new(93, 184, 216, 9).into()),
            IpAddr::V6(to) if to.segments()[..4] == [0x2001, 0xdb8, 1, 2] => {
                "2001:db8:1:2::10".parse().ok()
            },
            IpAddr::V6(_) => "2001:db8:ff::10".parse().ok(),
        },
        ..Surroundings::default()
    });
    let (now, [page]) = (Instant::now(), pages());
    let four = socket(&rules, page, now);
    let (six, _) = rules.add(page, Owner::default(), true, now).unwrap();
    for (id, to) in [
        (six, "[2001:db8:1:2::10]:5353"),
        (six, "[2001:db8:1:2::1]:53"),
        (four, "93.184.216.9:1900"),
        // Its own IPv4 address, written as an IPv6 one: NAT64 and 6to4.
        (six, "[64:ff9b::93.184.216.9]:1900"),
        (six, "[2002:5db8:d809::1]:1900"),
    ] {
        assert_eq!(
            rules.may_send(id, address(to), &check(1), now),
            Err(LocalAddress),
            "{to}"
        );
    }
    for (id, to) in [(six, "[2001:db8:9::1]:3478"), (four, "93.184.216.1:3478")] {
        assert_eq!(
            rules.may_send(id, address(to), &check(1), now),
            Ok(()),
            "{to}"
        );
    }
    // As one of the local network: once a check has come from there.
    let neighbour = address("[2001:db8:1:2::1]:53");
    assert!(rules.received(six, neighbour, &check(2), now));
    assert_eq!(rules.may_send(six, neighbour, &check(3), now), Ok(()));
}

/// Rules under which only what a server says is this computer's public address.
fn public_rules() -> Arc<Datagrams> {
    Datagrams::new(Surroundings {
        own: elsewhere,
        ..Surroundings::default()
    })
}

/// `MAPPED-ADDRESS` of `ip`.
fn seen_at(ip: &str) -> Vec<u8> {
    let (family, octets) = match ip.parse().unwrap() {
        IpAddr::V4(ip) => (1, ip.octets().to_vec()),
        IpAddr::V6(ip) => (2, ip.octets().to_vec()),
    };
    let mut data = vec![0, 1, 0, 4 + octets.len() as u8, 0, family, 0, 0];
    data.extend(octets);
    data
}

/// `server` answers a check of the socket `id` and says where it saw this computer.
fn told(rules: &Datagrams, id: u64, server: SocketAddr, ip: &str, number: u16) {
    let now = Instant::now();
    assert_eq!(rules.may_send(id, server, &check(number), now), Ok(()));
    assert!(rules.received(id, server, &stun(ANSWER, number, &seen_at(ip)), now));
}

#[test]
fn test_datagrams_nothing_goes_to_a_public_address_of_this_computer() {
    let (rules, now) = (public_rules(), Instant::now());
    let [page, other] = pages();
    let four = socket(&rules, page, now);
    let (six, _) = rules.add(other, Owner::default(), true, now).unwrap();
    let own = address("203.0.113.7:53");

    // Before it is known, it is an address like any other, and may even have answered.
    told(&rules, four, own, "198.51.100.1", 1);
    assert_eq!(rules.may_send(four, own, b"data", now), Ok(()));
    told(&rules, four, server(1), "203.0.113.7", 2);
    assert_eq!(
        rules.may_send(four, own, b"data", now),
        Err(LocalAddress),
        "also one that has answered"
    );
    // A check from there does not open it.
    assert!(rules.received(four, own, &check(3), now));
    assert_eq!(rules.may_send(four, own, &check(4), now), Err(LocalAddress));
    assert_eq!(
        rules.may_send(four, address("203.0.113.8:3478"), &check(5), now),
        Ok(())
    );
    // In each form, and for each page.
    for to in [
        "[64:ff9b::203.0.113.7]:53",
        "[2002:cb00:7107::1]:53",
        "[2001:0:5db8:d801::34ff:8ef8]:53",
        "[2606:4700::5efe:203.0.113.7]:53",
    ] {
        assert_eq!(
            rules.may_send(six, address(to), &check(6), now),
            Err(LocalAddress),
            "{to}"
        );
    }
}

#[test]
fn test_datagrams_a_public_ipv6_address_of_this_computer_and_its_64() {
    let (rules, now) = (public_rules(), Instant::now());
    let (six, _) = rules
        .add(pages::<1>()[0], Owner::default(), true, now)
        .unwrap();
    told(
        &rules,
        six,
        address("[2606:4700::1]:3478"),
        "2001:db8:7:7::1",
        1,
    );
    assert_eq!(
        rules.may_send(six, address("[2001:db8:7:7::2]:53"), &check(2), now),
        Err(LocalAddress)
    );
    assert_eq!(
        rules.may_send(six, address("[2001:db8:7:8::1]:53"), &check(3), now),
        Ok(())
    );
}

/// Over Teredo it is the IPv4 address that is this computer's: other clients of the same server
/// are not.
#[test]
fn test_datagrams_a_public_address_seen_through_teredo() {
    let (rules, now) = (public_rules(), Instant::now());
    let [page] = pages();
    let four = socket(&rules, page, now);
    let (six, _) = rules.add(page, Owner::default(), true, now).unwrap();
    told(
        &rules,
        six,
        address("[2606:4700::1]:3478"),
        "2001:0:5db8:d801::34ff:8ef8",
        1,
    );
    assert_eq!(
        rules.may_send(four, address("203.0.113.7:53"), &check(2), now),
        Err(LocalAddress)
    );
    assert_eq!(
        rules.may_send(
            six,
            address("[2001:0:5db8:d801::a247:27dd]:53"),
            &check(3),
            now
        ),
        Ok(())
    );
}

/// Content processes, as the first process numbers them. The listeners keep the numbers.
fn processes(count: usize) -> (Vec<UnreadableListener>, Vec<Owner>) {
    let listeners: Vec<_> = (0..count)
        .map(|_| UnreadableListener::new(|_| {}, || {}))
        .collect();
    let owners = listeners
        .iter()
        .map(|listener| Owner {
            private: false,
            process: listener.report(),
        })
        .collect();
    (listeners, owners)
}

fn socket_of(rules: &Datagrams, owner: Owner) -> u64 {
    let now = Instant::now();
    rules
        .add(pages::<1>()[0], owner, false, now)
        .expect("a place")
        .0
}

/// Whether the socket `id` is refused `to` as this computer's address. Nothing is counted.
fn is_own(rules: &Datagrams, id: u64, to: &str) -> bool {
    rules.may_send(id, address(to), b"data", Instant::now()) == Err(LocalAddress)
}

/// A process makes room from what it has learned itself, and when all is full the one that has
/// most does: what others have learned stays.
#[test]
fn test_datagrams_one_process_cannot_push_out_what_others_learned() {
    let rules = public_rules();
    // The quiet one, as many as fill the rest, and one that comes when all is full.
    let filling = OWN_ADDRESSES / OWN_ADDRESSES_OF_A_PROCESS;
    let (_listeners, owners) = processes(filling + 2);
    let ids: Vec<_> = owners
        .iter()
        .map(|owner| socket_of(&rules, *owner))
        .collect();
    let (quiet, late) = (ids[0], ids[filling + 1]);
    told(&rules, quiet, server(1), "203.0.113.1", 1);
    told(&rules, quiet, server(1), "203.0.113.2", 2);

    let own = |process: usize, number: usize| format!("192.88.{process}.{number}");
    let refused = |process: usize, number: usize| {
        is_own(&rules, ids[process], &format!("{}:9", own(process, number)))
    };
    let tell = |process: usize, number: usize| {
        told(
            &rules,
            ids[process],
            server(1),
            &own(process, number),
            100 + number as u16,
        );
    };
    for number in 0..=OWN_ADDRESSES_OF_A_PROCESS {
        tell(1, number);
    }
    assert!(!refused(1, 0), "the oldest of its own made room");
    assert!(refused(1, 1) && refused(1, OWN_ADDRESSES_OF_A_PROCESS));

    // All is full: 2 of the quiet one, and the last of these has 2 fewer than the others.
    for process in 2..=filling {
        let many = OWN_ADDRESSES_OF_A_PROCESS - if process == filling { 2 } else { 0 };
        for number in 0..many {
            tell(process, number);
        }
    }
    assert!(refused(1, 1) && refused(filling - 1, 0));
    told(&rules, late, server(1), "203.0.113.3", 3);
    assert!(is_own(&rules, late, "203.0.113.3:9"));
    assert!(is_own(&rules, quiet, "203.0.113.1:9") && is_own(&rules, quiet, "203.0.113.2:9"));
    // Of those with most, the newest gave up its oldest.
    assert!(!refused(filling - 1, 0) && refused(filling - 1, 1));
    assert!(refused(1, 1) && refused(filling, 0));
}

/// What one server says holds for the process that asked it. For the others it takes two
/// servers that do not belong together.
#[test]
fn test_datagrams_two_servers_for_what_holds_for_all_processes() {
    let rules = public_rules();
    let (_listeners, owners) = processes(3);
    let [first, second, third] = [0, 1, 2].map(|i| socket_of(&rules, owners[i]));
    told(&rules, first, server(1), "203.0.113.7", 1);
    assert!(is_own(&rules, first, "203.0.113.7:9"));
    assert!(!is_own(&rules, third, "203.0.113.7:9"));
    // Of the same IPv4 /16: they may belong together.
    told(&rules, second, server(2), "203.0.113.7", 2);
    assert!(!is_own(&rules, third, "203.0.113.7:9"));
    told(
        &rules,
        second,
        address("151.101.1.1:3478"),
        "203.0.113.7",
        3,
    );
    assert!(is_own(&rules, third, "203.0.113.7:9"));
    assert!(!is_own(&rules, third, "203.0.113.8:9"));

    // The same over IPv6, where it is the /32.
    let six = |owner| {
        let now = Instant::now();
        rules.add(pages::<1>()[0], owner, true, now).unwrap().0
    };
    let [first, second, third] = [0, 1, 2].map(|i| six(owners[i]));
    let there = "[2001:db8:7:7::2]:9";
    told(
        &rules,
        first,
        address("[2606:4700::1]:3478"),
        "2001:db8:7:7::1",
        4,
    );
    told(
        &rules,
        second,
        address("[2606:4700:1::1]:3478"),
        "2001:db8:7:7::1",
        5,
    );
    assert!(!is_own(&rules, third, there));
    told(
        &rules,
        second,
        address("[2a00:1450::1]:3478"),
        "2001:db8:7:7::1",
        6,
    );
    assert!(is_own(&rules, third, there));
}

/// Ordinary and private pages learn apart, and what the private ones learned goes with their
/// session.
#[test]
fn test_datagrams_private_pages_learn_apart() {
    let (rules, now) = (public_rules(), Instant::now());
    let private = Owner {
        private: true,
        ..Owner::default()
    };
    let ordinary = socket_of(&rules, Owner::default());
    let hidden = socket_of(&rules, private);
    told(&rules, ordinary, server(1), "203.0.113.1", 1);
    told(&rules, hidden, server(1), "203.0.113.2", 2);
    assert!(is_own(&rules, ordinary, "203.0.113.1:9"));
    assert!(!is_own(&rules, ordinary, "203.0.113.2:9"));
    assert!(is_own(&rules, hidden, "203.0.113.2:9"));
    assert!(!is_own(&rules, hidden, "203.0.113.1:9"));

    rules.end_private_session();
    assert_eq!(
        rules.may_send(hidden, server(1), &check(3), now),
        Err(PageGone)
    );
    assert!(is_own(&rules, ordinary, "203.0.113.1:9"));
    let later = socket_of(&rules, private);
    assert!(!is_own(&rules, later, "203.0.113.2:9"));
}

/// What is against a datagram without asking the system is found without asking it.
#[test]
fn test_datagrams_the_system_is_asked_last() {
    static ASKED: AtomicU32 = AtomicU32::new(0);
    let rules = Datagrams::new(Surroundings {
        own: |to| {
            ASKED.fetch_add(1, Ordering::Relaxed);
            elsewhere(to)
        },
        ..Surroundings::default()
    });
    let now = Instant::now();
    let id = socket(&rules, pages::<1>()[0], now);
    for (to, data, why) in [
        ("93.184.216.1:0", check(1), NoSuchAddress),
        ("[2606:4700::1]:80", check(1), NoSuchAddress),
        ("192.168.1.1:80", check(1), LocalAddress),
        ("93.184.216.1:80", b"data".to_vec(), NotAnswered),
        ("93.184.216.1:80", vec![0; LARGEST_DATAGRAM + 1], TooLarge),
    ] {
        assert_eq!(
            rules.may_send(id, address(to), &data, now),
            Err(why),
            "{to}"
        );
    }
    assert_eq!(ASKED.load(Ordering::Relaxed), 0);
    assert_eq!(rules.may_send(id, server(1), &check(1), now), Ok(()));
    assert_eq!(ASKED.load(Ordering::Relaxed), 1);
}

/// A socket that the system does not give.
#[test]
fn test_datagrams_a_socket_that_cannot_be_made() {
    network();
    let rules = Datagrams::new(Surroundings {
        // An address for documentation: no computer has it.
        here: |_| Ipv4Addr::new(192, 0, 2, 1).into(),
        ..Surroundings::default()
    });
    let open = open_on(&rules, pages::<1>()[0], &Gate::default());
    assert_eq!(open.next(), DatagramEvent::Closed(Failed));
    assert_eq!(rules.sockets(), 0);
}

#[test]
fn test_datagrams_no_such_address() {
    let (rules, now) = (rules(), Instant::now());
    let [page] = pages();
    let id = socket(&rules, page, now);
    for to in [
        "93.184.216.1:0",
        "0.0.0.0:80",
        "0.1.2.3:80",
        "224.0.0.1:80",
        "255.255.255.255:80",
        "[2606:4700::1]:80",
    ] {
        assert_eq!(
            rules.may_send(id, address(to), &check(1), now),
            Err(NoSuchAddress),
            "{to}"
        );
    }
    let (six, _) = rules.add(page, Owner::default(), true, now).unwrap();
    for to in [
        "93.184.216.1:80",
        "[::]:80",
        "[ff02::1]:80",
        "[::ffff:93.184.216.1]:80",
    ] {
        assert_eq!(
            rules.may_send(six, address(to), &check(1), now),
            Err(NoSuchAddress),
            "{to}"
        );
    }
    assert!(!rules.received(id, address("[2606:4700::1]:80"), &check(1), now));
}

#[test]
fn test_datagrams_what_is_of_the_local_network() {
    for local in [
        "127.0.0.1",
        "10.1.2.3",
        "172.16.0.1",
        "192.168.1.1",
        "169.254.169.254",
        "100.64.0.1",
        "100.127.255.255",
        "192.0.0.8",
        "198.18.0.1",
        "240.0.0.1",
        "0.0.0.0",
        "::1",
        "::",
        "fe80::1",
        "fc00::1",
        "fd12::1",
        "fec0::1",
        "ff02::1",
        "::ffff:192.168.1.1",
        "64:ff9b::10.0.0.1",
        "2002:c0a8:101::1",
        // Teredo: a server of the local network, and a client of it (192.168.1.1, turned over).
        "2001:0:a00:1::a247:27dd",
        "2001:0:5db8:d801::3f57:fefe",
        // ISATAP.
        "2606:4700::5efe:10.0.0.1",
        "2606:4700::200:5efe:192.168.1.1",
    ] {
        assert!(is_local_network(local.parse().unwrap()), "{local}");
    }
    for public in [
        "93.184.216.34",
        "100.63.255.255",
        "100.128.0.0",
        "172.32.0.1",
        "2606:4700::1",
        "::ffff:93.184.216.34",
        "64:ff9b::93.184.216.34",
        "2002:5db8:d822::1",
        "2001:0:5db8:d801::a247:27dd",
        "2606:4700::5efe:93.184.216.34",
    ] {
        assert!(!is_local_network(public.parse().unwrap()), "{public}");
    }
}

#[test]
fn test_datagrams_sockets_are_limited() {
    let (rules, now) = (rules(), Instant::now());
    let pages: [PipelineId; SOCKETS / SOCKETS_OF_A_PAGE + 1] = pages();
    for page in &pages[..SOCKETS / SOCKETS_OF_A_PAGE] {
        for _ in 0..SOCKETS_OF_A_PAGE {
            rules.add(*page, Owner::default(), false, now).unwrap();
        }
        assert_eq!(
            rules.add(*page, Owner::default(), false, now).err(),
            Some(TooManySockets)
        );
    }
    let last = pages[pages.len() - 1];
    assert_eq!(
        rules.add(last, Owner::default(), false, now).err(),
        Some(TooManySockets)
    );
    rules.page_gone(pages[0]);
    assert!(rules.add(last, Owner::default(), false, now).is_ok());
}

#[test]
fn test_datagrams_addresses_are_limited() {
    let (rules, now) = (rules(), Instant::now());
    let pages: [PipelineId; ADDRESSES / ADDRESSES_OF_A_PAGE + 1] = pages();
    let peer =
        |page: usize, number: usize| SocketAddr::from(([93, page as u8, number as u8, 1], 3478));
    let mut ids = Vec::new();
    for (p, page) in pages[..pages.len() - 1].iter().enumerate() {
        // The addresses of a page are counted over its sockets.
        let two = [socket(&rules, *page, now), socket(&rules, *page, now)];
        // Addresses that were asked: none of them makes room.
        for n in 0..ADDRESSES_OF_A_PAGE {
            assert_eq!(
                rules.may_send(two[n % 2], peer(p, n), &check(1), now),
                Ok(())
            );
        }
        let over = peer(p, ADDRESSES_OF_A_PAGE);
        assert!(!rules.received(two[0], over, &check(1), now));
        assert_eq!(
            rules.may_send(two[0], over, &check(1), now),
            Err(TooManyAddresses)
        );
        // A known one is not a new one.
        assert_eq!(rules.may_send(two[0], peer(p, 0), &check(1), now), Ok(()));
        ids.push(two[0]);
    }
    let last = socket(&rules, pages[pages.len() - 1], now);
    assert_eq!(
        rules.may_send(last, server(1), &check(1), now),
        Err(TooManyAddresses)
    );
    assert!(!rules.received(last, server(1), &check(1), now));
    rules.remove(ids[0]);
    assert_eq!(rules.may_send(last, server(1), &check(1), now), Ok(()));
}

/// Checks can have any sender written on them: they cannot keep the places for good.
#[test]
fn test_datagrams_the_oldest_address_that_was_only_heard_makes_room() {
    let (rules, now) = (rules(), Instant::now());
    let id = socket(&rules, pages::<1>()[0], now);
    let peer = |number: usize| SocketAddr::from(([93, 0, number as u8, 1], 3478));
    for n in 0..ADDRESSES_OF_A_PAGE {
        assert!(rules.received(id, peer(n), &check(n as u16), now));
    }
    let answer = |n: usize| rules.may_send(id, peer(n), &stun(ANSWER, n as u16, &[]), now);
    // A new one that sends a check takes the place of the first.
    let new = ADDRESSES_OF_A_PAGE;
    assert!(rules.received(id, peer(new), &check(new as u16), now));
    assert_eq!(answer(0), Err(NotAnswered));
    assert_eq!(answer(1), Ok(()));
    assert_eq!(answer(new), Ok(()));
    // So does one that the page asks: the second, which is now the oldest.
    assert_eq!(rules.may_send(id, peer(new + 1), &check(1), now), Ok(()));
    assert!(!rules.received(id, peer(1), &stun(ANSWER, 1, &[]), now));
    assert_eq!(answer(1), Err(NotAnswered));
    assert_eq!(answer(2), Ok(()));
}

#[test]
fn test_datagrams_a_check_from_there_gives_the_checks_again() {
    let (rules, now) = (rules(), Instant::now());
    let id = socket(&rules, pages::<1>()[0], now);
    let to = server(1);
    for number in 0..CHECKS_OF_A_SOCKET as u16 {
        assert_eq!(rules.may_send(id, to, &check(number), now), Ok(()));
    }
    assert_eq!(rules.may_send(id, to, &check(100), now), Err(TooManyChecks));
    assert!(rules.received(id, to, &check(7), now));
    assert_eq!(rules.may_send(id, to, &check(100), now), Ok(()));
}

/// A new socket gives a page no new bytes.
#[test]
fn test_datagrams_bytes_stay_counted_when_a_socket_closes() {
    let (rules, now) = (rules(), Instant::now());
    let [page] = pages();
    let peer = server(1);
    let data = [0; 1024];
    let open = |number: u16| {
        let id = socket(&rules, page, now);
        assert_eq!(rules.may_send(id, peer, &check(number), now), Ok(()));
        assert!(rules.received(id, peer, &stun(ANSWER, number, &[]), now));
        id
    };
    let first = open(1);
    while rules.may_send(first, peer, &data, now).is_ok() {}
    while rules.received(first, peer, &data, now) {}
    rules.remove(first);
    let second = socket(&rules, page, now);
    assert_eq!(
        rules.may_send(second, peer, &check(2), now),
        Ok(()),
        "a check still fits in what is left"
    );
    assert!(rules.received(second, peer, &stun(ANSWER, 2, &[]), now));
    assert_eq!(rules.may_send(second, peer, &data, now), Err(TooManyBytes));
    assert!(!rules.received(second, peer, &data, now));
}

#[test]
fn test_datagrams_bytes_are_limited() {
    let (rules, now) = (rules(), Instant::now());
    let pages: [PipelineId; BYTES / BYTES_OF_A_PAGE + 1] = pages();
    let peer = server(1);
    // Each counts for 1,024 bytes.
    let data = [0; 1024 - DATAGRAM_HEADERS];
    let open = |page| {
        let id = socket(&rules, page, now);
        assert_eq!(rules.may_send(id, peer, &check(1), now), Ok(()));
        assert!(rules.received(id, peer, &stun(ANSWER, 1, &[]), now));
        id
    };
    let ids = pages.map(open);
    assert_eq!(
        rules.may_send(ids[0], peer, &[0; LARGEST_DATAGRAM + 1], now),
        Err(TooLarge)
    );
    assert!(!rules.received(ids[0], peer, &[0; LARGEST_DATAGRAM + 1], now));
    // A second later the checks of above are forgotten.
    let now = now + Duration::from_secs(1);
    for (number, id) in ids[..ids.len() - 1].iter().enumerate() {
        for _ in 0..BYTES_OF_A_PAGE / (data.len() + DATAGRAM_HEADERS) {
            assert_eq!(
                rules.may_send(*id, peer, &data, now),
                Ok(()),
                "page {number}"
            );
            assert!(rules.received(*id, peer, &data, now), "page {number}");
        }
        if number == 0 {
            // The page's own limit, before the one for all is reached.
            assert_eq!(rules.may_send(*id, peer, &data, now), Err(TooManyBytes));
            assert!(!rules.received(*id, peer, &data, now));
        }
    }
    let last = ids[ids.len() - 1];
    assert_eq!(rules.may_send(last, peer, &data, now), Err(TooManyBytes));
    assert!(!rules.received(last, peer, &data, now));
    let later = now + Duration::from_secs(1);
    assert_eq!(rules.may_send(last, peer, &data, later), Ok(()));
    assert!(rules.received(last, peer, &data, later));
}

/// An empty datagram costs its headers.
#[test]
fn test_datagrams_empty_ones_are_counted() {
    let (rules, now) = (rules(), Instant::now());
    let id = socket(&rules, pages::<1>()[0], now);
    let peer = server(1);
    assert_eq!(rules.may_send(id, peer, &check(1), now), Ok(()));
    assert!(rules.received(id, peer, &stun(ANSWER, 1, &[]), now));
    // A second later the two above are forgotten.
    let now = now + Duration::from_secs(1);
    for number in 0..BYTES_OF_A_PAGE / DATAGRAM_HEADERS {
        assert_eq!(rules.may_send(id, peer, &[], now), Ok(()), "{number}");
        assert!(rules.received(id, peer, &[], now), "{number}");
    }
    assert_eq!(rules.may_send(id, peer, &[], now), Err(TooManyBytes));
    assert!(!rules.received(id, peer, &[], now));
}

#[test]
fn test_datagrams_a_page_that_is_gone() {
    let (rules, now) = (rules(), Instant::now());
    let [page, other] = pages();
    let (id, gone) = rules.add(page, Owner::default(), false, now).unwrap();
    let (_, kept) = rules.add(other, Owner::default(), false, now).unwrap();
    rules.page_gone(page);
    assert!(gone.is_cancelled() && !kept.is_cancelled());
    assert_eq!(rules.sockets(), 1);
    assert_eq!(rules.may_send(id, server(1), &check(1), now), Err(PageGone));
    assert!(!rules.received(id, server(1), &check(1), now));
}

/// What a page has of one socket.
struct Open {
    events: Receiver<DatagramEvent>,
    actions: LazyCallback<DatagramAction>,
}

impl Open {
    fn next(&self) -> DatagramEvent {
        self.events.recv_timeout(WAIT).expect("an event")
    }

    fn send(&self, to: SocketAddr, data: Vec<u8>) {
        self.actions.send(DatagramAction::Send(to, data)).unwrap();
    }
}

fn channels() -> (GenericCallback<DatagramEvent>, Receiver<DatagramEvent>) {
    let (sender, events) = crossbeam_channel::unbounded();
    let callback = GenericCallback::new(move |event| {
        let _ = sender.send(event.expect("an event"));
    })
    .unwrap();
    (callback, events)
}

fn open_on(datagrams: &Arc<Datagrams>, page: PipelineId, gate: &Gate) -> Open {
    let (callback, events) = channels();
    let (actions, setter) = lazy_callback::<DatagramAction>();
    datagrams::open(
        datagrams,
        page,
        false,
        false,
        callback,
        setter,
        gate.clone(),
        Default::default(),
    );
    Open { events, actions }
}

/// [`open_on`] for a page of the given process and kind.
fn open_as(datagrams: &Arc<Datagrams>, private: bool, process: UnreadableReport) -> Open {
    let (callback, events) = channels();
    let (actions, setter) = lazy_callback::<DatagramAction>();
    datagrams::open(
        datagrams,
        pages::<1>()[0],
        private,
        false,
        callback,
        setter,
        Gate::default(),
        process,
    );
    let open = Open { events, actions };
    assert_eq!(open.next(), DatagramEvent::Opened);
    open
}

/// The rules are told whose socket it is. Nothing here leaves this computer: what would is
/// refused, as this computer's address or as not answered.
#[test]
fn test_datagrams_a_socket_says_whose_it_is() {
    network();
    let rules = Datagrams::new(Surroundings {
        is_local: |_| false,
        own: elsewhere,
        ..Surroundings::default()
    });
    let stun_server = UdpSocket::bind("127.0.0.1:0").unwrap();
    stun_server.set_read_timeout(Some(WAIT)).unwrap();
    let at = stun_server.local_addr().unwrap();
    let (_listeners, owners) = processes(2);
    let asking = open_as(&rules, false, owners[0].process);
    let other = open_as(&rules, false, owners[1].process);
    let hidden = open_as(&rules, true, owners[0].process);

    asking.send(at, check(1));
    let mut buffer = [0; 2048];
    let (_, from) = stun_server.recv_from(&mut buffer).unwrap();
    let answer = stun(ANSWER, 1, &seen_at("203.0.113.7"));
    stun_server
        .send_to(&answer, SocketAddr::from(([127, 0, 0, 1], from.port())))
        .unwrap();
    assert_eq!(asking.next(), DatagramEvent::Received(at, answer));

    let own = address("203.0.113.7:9");
    for (open, why) in [
        (&asking, LocalAddress),
        (&other, NotAnswered),
        (&hidden, NotAnswered),
    ] {
        open.send(own, b"data".to_vec());
        assert_eq!(open.next(), DatagramEvent::NotSent(own, why));
    }
}

/// A socket of the network on this computer, and the other side of it. The rules take this
/// computer for one of the internet.
#[test]
fn test_datagrams_go_and_come() {
    // The network's runtime, on which a socket is served.
    network();
    let rules = Datagrams::new(Surroundings {
        is_local: |_| false,
        own: elsewhere,
        ..Surroundings::default()
    });
    let other = UdpSocket::bind("127.0.0.1:0").unwrap();
    other.set_read_timeout(Some(WAIT)).unwrap();
    let peer = other.local_addr().unwrap();
    let gate = Gate::default();
    let [page] = pages();

    let open = open_on(&rules, page, &gate);
    assert_eq!(open.next(), DatagramEvent::Opened);
    open.send(peer, b"too early".to_vec());
    assert_eq!(open.next(), DatagramEvent::NotSent(peer, NotAnswered));
    open.send(peer, check(1));
    let mut buffer = [0; 2048];
    let (length, from) = other.recv_from(&mut buffer).unwrap();
    // The first that arrives is the check: what was refused was not sent.
    assert_eq!(buffer[..length], check(1));
    other
        .send_to(&stun(ANSWER, 1, &[]), ("127.0.0.1", from.port()))
        .unwrap();
    assert_eq!(
        open.next(),
        DatagramEvent::Received(peer, stun(ANSWER, 1, &[]))
    );
    open.send(peer, b"now".to_vec());
    let (length, _) = other.recv_from(&mut buffer).unwrap();
    assert_eq!(&buffer[..length], b"now");
    // What is cut before it waits is still refused, and not sent cut.
    open.send(peer, vec![0; 100 * LARGEST_DATAGRAM]);
    assert_eq!(open.next(), DatagramEvent::NotSent(peer, TooLarge));

    open.actions.send(DatagramAction::Close).unwrap();
    assert_eq!(open.next(), DatagramEvent::Closed(Asked));
    assert_eq!(rules.sockets(), 0);

    // The page goes.
    let open = open_on(&rules, page, &gate);
    assert_eq!(open.next(), DatagramEvent::Opened);
    rules.page_gone(page);
    assert_eq!(open.next(), DatagramEvent::Closed(PageGone));

    // The process goes, and with it the sender of what the page says.
    let open = open_on(&rules, page, &gate);
    assert_eq!(open.next(), DatagramEvent::Opened);
    drop(open.actions);
    assert_eq!(
        open.events.recv_timeout(WAIT),
        Ok(DatagramEvent::Closed(Asked))
    );

    // A limit is told to the page.
    let held: Vec<_> = (0..SOCKETS_OF_A_PAGE)
        .map(|_| open_on(&rules, page, &gate))
        .collect();
    assert_eq!(
        open_on(&rules, page, &gate).next(),
        DatagramEvent::Closed(TooManySockets)
    );
    assert_eq!(held[0].next(), DatagramEvent::Opened);
}

/// A socket of the network that has sent a check to `other`, and its address there.
fn open_and_ask(other: &UdpSocket) -> (Open, SocketAddr) {
    network();
    let rules = Datagrams::new(Surroundings {
        is_local: |_| false,
        own: elsewhere,
        ..Surroundings::default()
    });
    other.set_read_timeout(Some(WAIT)).unwrap();
    let open = open_on(&rules, pages::<1>()[0], &Gate::default());
    assert_eq!(open.next(), DatagramEvent::Opened);
    open.send(other.local_addr().unwrap(), check(1));
    let mut buffer = [0; 2048];
    let (_, from) = other.recv_from(&mut buffer).unwrap();
    (open, SocketAddr::from(([127, 0, 0, 1], from.port())))
}

/// Windows fails the read of a datagram that does not fit, where Linux cuts it. Anyone who knows
/// the port can send such ones.
#[test]
fn test_datagrams_too_large_ones_do_not_end_a_socket() {
    let other = UdpSocket::bind("127.0.0.1:0").unwrap();
    let peer = other.local_addr().unwrap();
    let (open, to) = open_and_ask(&other);
    for _ in 0..101 {
        other.send_to(&[0; 2000], to).unwrap();
        // So that none is lost for want of room.
        std::thread::sleep(Duration::from_millis(2));
    }
    other.send_to(&check(2), to).unwrap();
    assert_eq!(open.next(), DatagramEvent::Received(peer, check(2)));
}

/// Windows fails a read for each earlier datagram that found nobody.
#[test]
fn test_datagrams_ports_where_nobody_is_do_not_end_a_socket() {
    let other = UdpSocket::bind("127.0.0.1:0").unwrap();
    let peer = other.local_addr().unwrap();
    let (open, to) = open_and_ask(&other);
    // Two computers, since one is asked no more than 64 times without an answer.
    for computer in [1, 2] {
        // The ports are free once the sockets are dropped, which is at once.
        let nobody: [u16; 4] = std::array::from_fn(|_| {
            let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
            socket.local_addr().unwrap().port()
        });
        for port in nobody {
            for number in 0..CHECKS_OF_A_SOCKET as u16 {
                open.send(
                    SocketAddr::from(([127, 0, 0, computer], port)),
                    check(number),
                );
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
    other.send_to(&check(2), to).unwrap();
    // The last check of the first computer is one too many for it.
    let event = loop {
        match open.next() {
            DatagramEvent::NotSent(_, TooManyChecks) => {},
            event => break event,
        }
    };
    assert_eq!(event, DatagramEvent::Received(peer, check(2)));
}

/// What the first process holds for a socket, which its events carry, is kept as long as the
/// page's process keeps its sender: the route for that sender is still there.
#[test]
fn test_datagrams_a_closed_socket_is_held_until_its_sender_goes() {
    network();
    let rules = Datagrams::new(Surroundings::default());
    let held = Arc::new(());
    let (sender, events) = crossbeam_channel::unbounded();
    let callback = GenericCallback::new({
        let held = held.clone();
        move |event| {
            let _held = &held;
            let _ = sender.send(event.expect("an event"));
        }
    })
    .unwrap();
    let (actions, setter) = lazy_callback::<DatagramAction>();
    datagrams::open(
        &rules,
        pages::<1>()[0],
        false,
        false,
        callback,
        setter,
        Gate::default(),
        Default::default(),
    );
    let open = Open { events, actions };
    assert_eq!(open.next(), DatagramEvent::Opened);
    open.actions.send(DatagramAction::Close).unwrap();
    assert_eq!(open.next(), DatagramEvent::Closed(Asked));
    // Time for the socket's task to end.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(Arc::strong_count(&held), 2, "let go with the sender kept");
    drop(open.actions);
    let start = Instant::now();
    while Arc::strong_count(&held) > 1 {
        assert!(start.elapsed() < WAIT, "held without the sender");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn test_datagrams_no_socket_behind_a_closed_gate() {
    network();
    let rules = Datagrams::new(Surroundings::default());
    let gate = Gate::default();
    gate.close();
    let open = open_on(&rules, pages::<1>()[0], &gate);
    assert_eq!(open.next(), DatagramEvent::Closed(Proxy));
    assert_eq!(rules.sockets(), 0);
}

/// The thread of private pages opens no socket once their session is over.
#[test]
fn test_datagrams_none_after_the_end_of_the_private_session() {
    let (_public, private) = networks();
    let rules = Datagrams::shared();
    let owner = Owner {
        private: true,
        ..Owner::default()
    };
    let (open, _) = rules
        .add(pages::<1>()[0], owner, false, Instant::now())
        .unwrap();
    private.send(CoreResourceMsg::EndPrivateSession).unwrap();
    assert_eq!(
        open_through(&private, TEST_PIPELINE_ID).next(),
        DatagramEvent::Closed(PageGone)
    );
    // The rules of the browser were told.
    assert_eq!(
        rules.may_send(open, server(1), &check(1), Instant::now()),
        Err(PageGone)
    );
}

fn open_through(network: &GenericSender<CoreResourceMsg>, page: PipelineId) -> Open {
    let (callback, events) = channels();
    let (actions, setter) = lazy_callback::<DatagramAction>();
    network
        .send(CoreResourceMsg::OpenDatagrams {
            page,
            ipv6: false,
            events: callback,
            actions: setter,
            unreadable_report: Default::default(),
        })
        .unwrap();
    Open { events, actions }
}

/// Through the network's own message: the preference, the proxy and the end of a page. The only
/// test of this program that changes preferences.
#[test]
fn test_datagrams_of_the_network() {
    let set = |webrtc: bool, proxy: &str| {
        let mut preferences = prefs::get().clone();
        preferences.dom_webrtc_enabled = webrtc;
        preferences.network_proxy_mode = proxy.into();
        preferences.network_proxy_url = "http://127.0.0.1:1".into();
        prefs::set(preferences);
    };
    set(false, "none");
    let network = network();
    let page = TEST_PIPELINE_ID;

    assert_eq!(
        open_through(&network, page).next(),
        DatagramEvent::Closed(Off)
    );
    set(true, "manual");
    assert_eq!(
        open_through(&network, page).next(),
        DatagramEvent::Closed(Proxy)
    );
    set(true, "none");
    let open = open_through(&network, page);
    assert_eq!(open.next(), DatagramEvent::Opened);
    // The real rules: this computer is of the local network.
    let here = address("127.0.0.1:9");
    open.send(here, check(1));
    assert_eq!(open.next(), DatagramEvent::NotSent(here, LocalAddress));
    // A proxy is set while the socket is open.
    set(true, "manual");
    assert_eq!(open.next(), DatagramEvent::Closed(Proxy));
    set(true, "none");

    let open = open_through(&network, page);
    assert_eq!(open.next(), DatagramEvent::Opened);
    network
        .send(CoreResourceMsg::ForgetPreloadsOfPage(page))
        .unwrap();
    assert_eq!(open.next(), DatagramEvent::Closed(PageGone));
    assert_eq!(
        open_through(&network, page).next(),
        DatagramEvent::Closed(PageGone)
    );
}
