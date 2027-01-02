/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! One call between a library and a real browser (issue #2821):
//! `trial-browser <rtc|rtc-prompt|rtc-key|rtc-taken|str0m> <case> <library|browser> <bad of 1,000>
//! <blind for so many ms> <seconds> <round> <dice> <address> <second address> <relay or -> <folder>
//! <command of the browser...>`
//!
//! `rtc-taken` is `rtc` with the requests for a key picture read in our own interceptor.
//!
//! The program serves `page.html` to the browser on this computer and starts the browser with it.
//! The page conducts: it asks the program for offers and answers, for tracks and for other
//! addresses, looks at what arrives on both sides, and in the end gives the line that is printed.

mod media;
mod net;
mod side;
mod with_rtc;
mod with_str0m;

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use media::{Audience, Camera, Microphone};
use net::{Line, Net};
use side::{Out, Result, Side, What};

const PAGE: &str = include_str!("page.html");
const SIZES: &[&str] = &["q", "h", "f"];
/// How many messages each side sends over the data channel.
const MESSAGES: usize = 40;

/// What a library warns of goes to `program.log`. `rtc` says nowhere else that it could not read a
/// datagram.
struct Warnings;

impl log::Log for Warnings {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        eprintln!("{}: {}", record.target(), record.args());
    }

    fn flush(&self) {}
}

/// What the page asks for, and where the answer goes.
struct Question {
    what: String,
    body: String,
    answer: Sender<Result<String>>,
}

fn serve(mut stream: TcpStream, questions: &Sender<Question>) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    let mut words = first.split_whitespace();
    let (method, path) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    let (status, kind, text) = if method == "POST" {
        let (answer, answered) = channel();
        let _ = questions.send(Question {
            what: path.trim_start_matches('/').to_owned(),
            body: String::from_utf8_lossy(&body).into_owned(),
            answer,
        });
        match answered.recv() {
            Ok(Ok(text)) => ("200 OK", "text/plain", text),
            Ok(Err(text)) => ("500 Error", "text/plain", text),
            Err(_) => (
                "500 Error",
                "text/plain",
                "the program has ended".to_owned(),
            ),
        }
    } else if path.starts_with("/?") {
        ("200 OK", "text/html", PAGE.to_owned())
    } else {
        ("404 Not Found", "text/plain", String::new())
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    )
}

/// `page.html` makes the same ones.
fn message(number: usize) -> String {
    let length = if number == MESSAGES / 2 {
        60_000
    } else {
        number * 997 % 8_000
    };
    let letter = char::from(b'a' + (number % 26) as u8);
    format!("{number}:{}", letter.to_string().repeat(length))
}

struct Call {
    side: Box<dyn Side>,
    net: Net,
    audience: Audience,
    cameras: Vec<(usize, Camera, Instant)>,
    microphones: Vec<(usize, Microphone, Instant)>,
    connected: bool,
    channel_open: bool,
    to_say: VecDeque<String>,
    heard: usize,
    wrong_messages: usize,
    /// Lines about our addresses that the page has not fetched yet.
    lines: Vec<String>,
    second: SocketAddr,
    /// The address has changed, and the next description has to tell.
    changed: bool,
    keys_wanted: u32,
    /// `rtc-key`: a key picture of our own once RTP or RTCP of the other side arrives. Only then it
    /// surely has ended its handshake. What we sent before that may be lost.
    key_of_our_own: bool,
    states: Vec<String>,
    begin: Instant,
    folder: PathBuf,
    descriptions: u32,
}

impl Call {
    fn keep(&mut self, what: &str, text: &str) {
        self.descriptions += 1;
        let name = format!("{:02}-{what}.sdp", self.descriptions);
        std::fs::write(self.folder.join(name), text).unwrap();
    }

    fn tell_address(&mut self) -> Result<()> {
        let line = self.side.add_address(self.net.here, self.net.base())?;
        self.lines.push(line);
        Ok(())
    }

    fn after_description(&mut self) -> Result<()> {
        if std::mem::take(&mut self.changed) {
            self.net.settle();
            self.tell_address()?;
        }
        Ok(())
    }

    fn answer(&mut self, what: &str, body: &str) -> Result<String> {
        match what {
            "offer" => {
                let offer = self.side.offer(body == "restart")?;
                self.keep("offer-of-library", &offer);
                self.after_description()?;
                return Ok(offer);
            },
            "answer" => {
                self.keep("offer-of-browser", body);
                let answer = self.side.answer(body)?;
                self.keep("answer-of-library", &answer);
                self.after_description()?;
                return Ok(answer);
            },
            "accept" => {
                self.keep("answer-of-browser", body);
                self.side.accept(body)?;
            },
            "candidate" => self.side.add_candidate(body)?,
            "candidates" => return Ok(std::mem::take(&mut self.lines).join("\n")),
            "channel" => self.side.add_channel()?,
            "sound" | "video" | "sizes" => {
                let source: u32 = body.parse().unwrap();
                let stream = format!("s{source}");
                let now = Instant::now();
                if what == "sound" {
                    let track = self.side.add(What::Sound, &stream)?;
                    self.microphones.push((track, Microphone::new(source), now));
                } else {
                    let all = [(160, 90, 200_000), (320, 180, 400_000), (640, 360, 900_000)];
                    let (what, sizes) = if what == "sizes" {
                        (What::Sizes(SIZES), &all[..])
                    } else {
                        (What::Video, &all[2..])
                    };
                    let track = self.side.add(what, &stream)?;
                    self.cameras.push((track, Camera::new(source, sizes), now));
                }
            },
            "remove" => {
                let source: u32 = body.parse().unwrap();
                let cameras = self
                    .cameras
                    .iter()
                    .map(|(track, one, _)| (*track, one.source));
                let sounds = self
                    .microphones
                    .iter()
                    .map(|(track, one, _)| (*track, one.source));
                let (track, _) = cameras.chain(sounds).find(|one| one.1 == source).unwrap();
                self.cameras.retain(|one| one.0 != track);
                self.microphones.retain(|one| one.0 != track);
                self.side.remove(track)?;
            },
            "rebind" => {
                self.net.rebind();
                // If the connection is started again later, the library needs its address anew.
                self.changed = true;
            },
            "change" => {
                self.net.change(self.second);
                self.changed = true;
            },
            "note" => std::fs::write(self.folder.join("page.log"), body).unwrap(),
            "say" => self.to_say.extend((0..MESSAGES).map(message)),
            "seen" => {
                let report = self.audience.report();
                return Ok(format!(
                    "{report}t heard={} wrong_messages={} wrong_pictures={} keys_asked={} keys_wanted={} keys_came={} keys_at_socket={} keys_lost={} sent={} lost={} late={} states={}",
                    self.heard,
                    self.wrong_messages,
                    self.audience.wrong,
                    self.audience.keys_asked,
                    self.keys_wanted,
                    self.side.keys_came(),
                    self.net.keys_at_socket.0,
                    self.net.keys_at_socket.1,
                    self.net.sent,
                    self.net.lost,
                    self.net.late,
                    self.states.join(","),
                ));
            },
            _ => return Err(format!("what is {what}?")),
        }
        Ok(String::new())
    }

    fn step(&mut self) -> Result<()> {
        for (from, datagram) in self.net.receive() {
            if self.key_of_our_own && self.connected && net::is_media(&datagram) {
                self.key_of_our_own = false;
                for (_, camera, _) in &mut self.cameras {
                    camera.request_all_keys();
                }
            }
            self.side.receive(from, self.net.here, &datagram)?;
        }
        let mut out = Out::default();
        self.side.drain(&mut out)?;
        for (to, datagram) in out.datagrams {
            self.net.send(to, datagram);
        }
        for state in out.states {
            self.connected |= state == "connected";
            self.states
                .push(format!("{state}@{}", self.begin.elapsed().as_millis()));
        }
        self.channel_open |= out.channel_open;
        for (from, time, opus) in out.sounds {
            self.audience.sound(&from, time, &opus);
        }
        for one in out.pictures {
            let ask =
                self.audience
                    .picture(&one.from, &one.layer, &one.stream, &one.data, one.after_gap);
            if ask {
                self.side.ask_key(&one.from)?;
            }
        }
        for text in out.messages {
            if text != message(self.heard).as_bytes() {
                self.wrong_messages += 1;
            }
            self.heard += 1;
        }
        for (track, size) in out.keys {
            self.keys_wanted += 1;
            if let Some((_, camera, _)) = self.cameras.iter_mut().find(|one| one.0 == track) {
                camera.request_key(size);
            }
        }
        if self.channel_open &&
            let Some(text) = self.to_say.front() &&
            self.side.send_message(text)?
        {
            self.to_say.pop_front();
        }
        if !self.connected {
            return Ok(());
        }
        let now = Instant::now();
        for (track, microphone, due) in &mut self.microphones {
            if *due <= now {
                let (time, opus) = microphone.speak();
                self.side.send_sound(*track, time, &opus)?;
                *due = (*due + Duration::from_millis(20)).max(now - Duration::from_millis(100));
            }
        }
        for (track, camera, due) in &mut self.cameras {
            if *due <= now {
                let (time, pictures) = camera.film();
                for (size, data) in pictures {
                    self.side.send_picture(*track, size, time, &data)?;
                }
                *due = (*due + Duration::from_micros(33_333)).max(now - Duration::from_millis(66));
            }
        }
        Ok(())
    }

    /// Until the page gives its line.
    fn run(&mut self, questions: &Receiver<Question>, limit: Duration) -> Result<String> {
        loop {
            for question in questions.try_iter() {
                if question.what == "done" {
                    let _ = question.answer.send(Ok(String::new()));
                    return Ok(question.body);
                }
                let answer = self.answer(&question.what, &question.body);
                let _ = question.answer.send(answer);
            }
            self.step()?;
            if self.begin.elapsed() > limit {
                return Err("the page did not end in time".to_owned());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

struct Browser(Child);

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [
        library,
        case,
        offers,
        bad,
        blind,
        seconds,
        round,
        dice,
        address,
        second,
        relay,
        folder,
        browser @ ..,
    ] = &args[..]
    else {
        panic!("see the head of main.rs");
    };
    log::set_logger(&Warnings).unwrap();
    log::set_max_level(log::LevelFilter::Warn);
    let folder = PathBuf::from(folder);
    std::fs::create_dir_all(&folder).unwrap();
    let address: SocketAddr = format!("{address}:0").parse().unwrap();
    let line = Line {
        bad: bad.parse().unwrap(),
        delay: Duration::from_millis(25),
        blind: Duration::from_millis(blind.parse().unwrap()),
    };
    let seed = dice.parse().unwrap();
    let server = SocketAddr::new(address.ip(), 3_478);
    let net = Net::new(address, relay, server, line, seed);
    let side: Box<dyn Side> = match library.as_str() {
        "rtc" | "rtc-key" => Box::new(with_rtc::WebrtcRs::new(false, false)),
        "rtc-taken" => Box::new(with_rtc::WebrtcRs::new(false, true)),
        "rtc-prompt" => Box::new(with_rtc::WebrtcRs::new(true, false)),
        "str0m" => Box::new(with_str0m::Str0m::new()),
        _ => panic!("which library?"),
    };

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (sender, questions) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let sender = sender.clone();
            std::thread::spawn(move || serve(stream, &sender));
        }
    });
    let page =
        format!("http://127.0.0.1:{port}/?case={case}&offers={offers}&bad={bad}&seconds={seconds}");
    let log = std::fs::File::create(folder.join("browser.log")).unwrap();
    let _browser = Browser(
        Command::new(&browser[0])
            .args(&browser[1..])
            .arg(page)
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .unwrap(),
    );

    let mut call = Call {
        side,
        net,
        audience: Audience::new(),
        cameras: Vec::new(),
        microphones: Vec::new(),
        connected: false,
        channel_open: false,
        to_say: VecDeque::new(),
        heard: 0,
        wrong_messages: 0,
        lines: Vec::new(),
        second: format!("{second}:0").parse().unwrap(),
        changed: false,
        keys_wanted: 0,
        key_of_our_own: library == "rtc-key",
        states: Vec::new(),
        begin: Instant::now(),
        folder,
        descriptions: 0,
    };
    call.tell_address().unwrap();
    let limit = Duration::from_secs(150 + seconds.parse::<u64>().unwrap());
    let line = match call.run(&questions, limit) {
        Ok(line) => line,
        Err(error) => format!(
            "FAILED the program: {error}; states {}",
            call.states.join(",")
        ),
    };
    std::fs::write(call.folder.join("net.log"), &call.net.log).unwrap();
    println!("{library} | {case} | {offers} offers | {bad} bad | round {round} | {line}");
}
