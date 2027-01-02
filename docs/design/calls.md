<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Calls with camera and microphone: what it takes

**Status:** a study ([#2702](https://github.com/preck-dev/project-sisu/issues/2702)), 1 January 2027; the calls with browsers ([#2821](https://github.com/preck-dev/project-sisu/issues/2821)) are of 2 January. Nothing of it is built and nothing in the browser changes. It prepares "Calls and screen sharing" of the [roadmap](../../ROADMAP.md). Screen sharing itself is not looked at here.

## The recommendation

| Question | Answer |
| --- | --- |
| The library for connections | **`rtc`**, the core of webrtc-rs, in the page's process, behind a trait of our own. `str0m` stays as the other side in our tests. Take `rtc` 0.22 when it is no longer an alpha. |
| Sockets | Only the first process has them, in `components/net/door.rs`. It sends to an address only after that address has answered a connection check. |
| Sound | Opus by `opus-pure`. |
| Video, first | VP8 on Windows and Linux: sent by `vp8-encoder`, read by `vp8-decoder` in the page's process, after a fuzz target of ours. |
| Video, second | H.264 by Windows' own encoder. None on Linux. |
| AV1 | Not for calls. `rav1e` and its fork take several cores, and hold four pictures back, which alone is 133 ms. |
| Microphone | Opened by the first process, which is also to play all sound ([#2697](https://github.com/preck-dev/project-sisu/issues/2697)) and so can take the echo out. |
| Camera | Opened by a small process of its own, started by the first process. |
| Echo | Windows' own where the device has it, otherwise `sonora` (Rust). `sonora` is not measured yet. |
| Addresses | No local address is ever given to a page. With a proxy there are no calls, as today (XP12). |

The largest risk is not in this table: call services are made for Google's library, which every major browser uses. Outside the browser `rtc` has now carried calls with Chrome and Firefox ([below](#against-chrome-and-firefox)), on one computer. That does not show that Meet or Discord works: no service was tried.

## 1. The two libraries

Both are state machines without sockets, threads or clocks of their own: the program hands in datagrams and the time, and gets datagrams and events back. That fits an engine whose page processes may not open a socket. `webrtc`, the better known crate of webrtc-rs, is `rtc` with sockets and an async runtime around it. We need neither.

| | `rtc` (webrtc-rs) | `str0m` |
| --- | --- | --- |
| Version looked at | 0.22.0-alpha.2 (24 December 2026); 0.21.5 is the last full release | 0.26.0 (22 November 2026) |
| Licence | MIT or Apache 2.0 | MIT or Apache 2.0 |
| `unsafe` | In two files of its tree: a sample buffer, and the list of network interfaces on Windows | None in the crate, which forbids it. Some in its optional crypto backends |
| Crates it brings that our `Cargo.lock` lacks | 42 | 15 |
| Cryptography | `aws-lc-rs` or `ring`. We have `aws-lc-rs` already | `aws-lc-rs`, OpenSSL or the system's |
| Upkeep | The last 200 commits took 10 days. One person made most of them | The last 200 commits took 7 months. One main author, several regular ones |
| Private reports of security faults on GitHub | On | Off |
| Published security advisories | None found (GitHub, OSV) | None found |
| Downloads in 90 days | 2.6 million | 2.4 million |
| Published crates that use it | Through `webrtc`: `libp2p-webrtc`, `matchbox_socket` | `litep2p` |
| Tested against a browser by its makers | Yes, a suite with Chrome | Not seen in its workflows |

### What is missing

| The page's interface needs | `rtc` | `str0m` |
| --- | --- | --- |
| The model of the standard: offer and answer in all states, transceivers, `rollback`, `pranswer` | Has it | Has offer and answer with an interface of its own. Its README says "no" to a PeerConnection API. No `rollback` or `pranswer` was found |
| `getStats` in the standard's form | Has it | Has statistics in a form of its own |
| A client for TURN (relays) | Has it, beside the connection: the program joins the two | Left to the program |
| Names instead of addresses (mDNS) | Has it | Not found |
| Estimating the bandwidth | Has it, without probing: after a drop it recovers slowly (its open issue 441) | Has it, with probing modelled on Google's |
| A buffer that adapts to a shaky network | Has a jitter buffer; not tried | Fixed only |
| Finding the computer's addresses, asking a STUN server | Left to the program | Left to the program |
| Encoders, decoders, devices | Left to the program | Left to the program |
| Encoded transforms (`RTCRtpScriptTransform`) | Not found | Not found |

This was read in the READMEs, the interfaces and by searching the sources. It was not tested feature by feature.

### The trial

Two programs, in [`calls/trial`](calls/trial), exchange Opus sound over UDP on one computer. They share all code but the library. Each library called itself and the other, 3 times 20 seconds, without loss and with 5 % of the datagrams thrown away on each side.

- **All 24 calls connected, in every pairing.** Without loss each of the 1,000 frames arrived in order and unchanged, both ways. With 5 % loss 936 to 960 did, which is the loss itself.
- **Cost:** the library with its socket took 45 to 136 ms of processor time for 20 s of sound both ways, under 1 % of a core. The machine's speed changed during the run, so this does not rank the two.
- **Delay through both libraries:** under 0.1 ms in the middle, without loss. With loss `str0m` held frames back for up to 380 ms. That is its usual setting (wait for 15 packets), which can be changed, not a fault. `rtc` hands packets on at once, and the program needs a buffer of its own.

The time until the calling side was connected, 40 short calls for each row:

| Calls, answers | No loss: half, longest | 5 % loss: nine of ten, longest | 20 % loss: half, longest | Calls of 40 in which a side gave up at 20 % |
| --- | --- | --- | --- | --- |
| `str0m`, `str0m` | 0.4 ms, 0.5 ms | 980 ms, 8.7 s | 876 ms, 12.9 s | 6 |
| `rtc`, `rtc` | 0.7 ms, 1.5 ms | 403 ms, 0.8 s | 402 ms, 6.2 s | 2 |
| `str0m`, `rtc` | 0.6 ms, 0.7 ms | 507 ms, 1.2 s | 410 ms, 8.4 s | 6 |
| `rtc`, `str0m` | 204 ms, 208 ms | 621 ms, 1.9 s | 613 ms, 7.6 s | 4 |

The times at 20 % loss count only the calls whose calling side was connected: 34, 38, 40 and 36 of 40, from the top row down. The others gave up, so the real middle is a little later than the table says. With 40 calls the differences at 20 % are too small to rank the libraries. The 200 ms when `rtc` calls `str0m` came every time; the cause was not looked for.

**Not tried here:** a real network, a router in between. TURN, video, data channels and a browser on the other side are in the next part.

### Against Chrome and Firefox

**Yes to `rtc`:** it carried calls with both browsers, with one fault of its own that we get round (b) and with additions of ours (next parts).

[`browsers.sh`](calls/trial/browsers.sh) makes calls between a library and a real browser on one computer ([#2821](https://github.com/preck-dev/project-sisu/issues/2821)): Google Chrome 158, which stands for Chromium here, and Firefox 161, both without a window. A call has Opus sound, VP8 video and 40 messages on a data channel, all of them both ways. Every picture and every sound says which one it is, so a mix-up shows. Each case ran 3 times with the library offering and 3 times with the browser offering. A second run added 6 times each for four of the cases: no loss, 10 %, tracks, and the new port that nobody is told of. The two cases with several sizes have one direction each, because a browser sends several sizes only in its own offer. The limits were set before the first run.

On a bad line every datagram also takes 25 ms longer each way. Which ones are lost or late is drawn by dice that start from the number of the round alone. So the 18 calls at 10 % have 6 different starts, not 18, and the 6 calls at 1 % and at 5 % have 3: they say less than as many independent calls would.

Calls passed, of those made:

| Case | `rtc`, Chrome | `rtc`, Firefox | `str0m`, Chrome | `str0m`, Firefox |
| --- | --- | --- | --- | --- |
| Sound, video, messages | 17 of 18 (a) | 18 of 18 | 18 of 18 | 18 of 18 |
| The same, 1 % lost and 1 % late | 6 of 6 | 6 of 6 | 6 of 6 | 6 of 6 |
| The same, 5 % and 5 % | 6 of 6 | 6 of 6 | 6 of 6 | 6 of 6 |
| The same, 10 % and 10 % | 17 of 18 (b) | 18 of 18 | 13 of 18 (c) | 16 of 18 (c) |
| Tracks added, removed, stopped, swapped (second run only) | 12 of 12 | 12 of 12 | 12 of 12 | 6 of 12 (d) |
| Three sizes of one picture, from the browser | 3 of 3 | 3 of 3 | 3 of 3 | 3 of 3 |
| Three sizes, from the library (f) | 3 of 3 | 3 of 3 | 3 of 3 | 3 of 3 |
| A new address, told by a new offer | 6 of 6 | 6 of 6 | 6 of 6 | 6 of 6 |
| A new port that nobody is told of | 18 of 18 | 0 of 18 (e) | 18 of 18 | 0 of 18 (e) |
| Through a relay, UDP | 6 of 6 | 6 of 6 | 6 of 6 | 6 of 6 |
| Through a relay, TCP | 6 of 6 | 6 of 6 | 6 of 6 | 6 of 6 |

In calls that the browser offers, `str0m` names no streams in its answer, and no public way to set them was found. A page then finds its tracks in streams with random names. Calls that failed only by this count as passed here.

- (a) In the first run the number in one picture of about 600 was read wrongly at the browser. It did not come again in the 12 calls of the second run. The cause is not known.
- (b) **The cause is found, and it is the library's:** `rtc` dropped Chrome's requests for a key picture. See [the call without a picture](#the-call-without-a-picture). Six calls of `str0m` with Chrome on a bad line also began before Chrome's DTLS was complete.
- (c) Too few pictures reached the browser in three calls with Chrome (43, 44 and 49 %, where the limit is 50 %) and in one with Firefox (41 %). In one more with Chrome the first picture was read wrongly. The last failure in each column was the trial's own fault, mended for the second run: it used the data channel before it was ready.
- (d) When the library had made the first offer and Firefox added tracks, Firefox refused the answer of `str0m` ("no codecs in common").
- (e) Firefox did not follow to the new port with either library, so this does not rank them. A new offer with an ICE restart brought sound and pictures back in all 24 calls of the second run, within 1 to 4 s of it.
- (f) A browser takes only one size in an ordinary offer. The page therefore rewrites the offer into one section for each size, and the answer back into one section (`divide` and `unite` in `page.html`).

**On a bad line `rtc` brought more pictures to the browser.** At 10 % lost and 10 % late it was 89 % of those filmed in the middle, and 77 to 102 % apart from the call (b) and one in which the page counted 126 %. Why a page counts more than 100 % was not looked into. With `str0m` it was 63 % in the middle, and 41 to 95 %.

**`rtc` connects slowly when it makes the offer**, because it waits before it uses a way that it has not been told of, and longer before it uses a relay. Without loss:

| `rtc` offers | As delivered | Without these waits |
| --- | --- | --- |
| Chrome, direct | 1.6 s | 0.07 to 0.17 s |
| Firefox, direct | 1.0 s | 0.02 s |
| Chrome, relay by UDP | 3.3 s | 0.24 s |
| Firefox, relay by UDP | 2.0 s | 0.04 to 0.08 s |

After a change of address the picture stood still for 2.5 to 6 s with Chrome, with both libraries, and for 0.05 to 1.1 s with Firefox.

**Not tried:** a real network, a router in between, a real camera, a real service, Chrome or Firefox on Windows, H.264.

### The call without a picture

One call of the first run (b), offered by Chrome at 10 % lost and 10 % late, showed no picture in 20 seconds ([#2896](https://github.com/preck-dev/project-sisu/issues/2896)). Its start was repeated in calls of 8 seconds that look only at the first picture. Every datagram was written down.

| Calls, all offered by Chrome | No picture | Requests for a key picture: at the library, at our program |
| --- | --- | --- |
| The dice of that call | 35 of 260 | 1,555, 217 |
| Other dice for each call | 11 of 260 | 515, 95 |
| The same other dice, with a key picture of our own (`rtc-key`) | 0 of 260 | 119, 83 |
| Our first 60 ms lost on purpose, else a good line | 0 of 40 | 45, 45 |
| The same on a bad line, other dice | 1 of 120 | 196, 155 |
| The same, 90 of these dice, with a key picture of our own | 0 of 90 | 63, 62 |
| The dice of that call, requests read by our interceptor (`rtc-taken`) | 0 of 260 | 412, 412 |
| The other dice, requests read by our interceptor | 0 of 260 | 136, 136 |

So at 10 % lost and 10 % late about one call in 24 began without a picture. That call's own dice are worse than most: one in 7. The same dice do not make the same call, because the moment of each datagram differs.

**Two things have to come together:**

1. **The first key picture is lost.** This happened in two ways. In 37 of the 46 failed calls of the first two rows (35 and 2) the handshake was the reason: `rtc` sends as soon as its own side is done, and if the last message of the handshake is late or lost, Chrome throws away what comes before it ("Received non-DTLS packet before DTLS complete"). In the other 9, all with other dice, the line simply lost our first video packet. Either way Chrome only asks again for packets that are missing after the first one it took, so the key picture does not come again.
2. **The library drops the request for a new one.** Chrome sends the request in one datagram behind its receiver report. `handle_rtcp_message` passes on all or nothing, by the first stream that the first report names, and it does not know our stream of packets sent again. As soon as Chrome has received one packet of that stream, its report names both streams, and every request behind it is lost. A request behind a report that names no stream yet is dropped too.

So the requests were sent and arrived, and were not handed on: in the 46 failed calls of the first two rows Chrome asked 1,842 times, 1,625 requests reached the library, and none our program. Where the datagrams were kept (those 46 and 6 good calls), their sizes tell on how many streams the report in front of a request is: behind a report on one stream every request reached our program, behind a report on two or on none not one did. That Chrome names the stream of packets sent again first is read in its source, not seen, since the reports are encrypted.

The start of a call is only where it shows most. By the same rule every later request is lost too, once a packet has been sent again.

**A key picture of our own mends the start, not the cause.** It is sent when the first sound, picture or report of the other side arrives, for then its handshake is surely done. No call of 350 failed with it. But in 36 of them a later request still did not reach our program, and by the same rule the picture would stand still again when a later one is needed (not tried).

**What we do:** our own interceptor reads the requests, before the library sorts the reports (`rtc-taken` in `with_rtc.rs`). In 520 calls with it, none was without a picture. Chrome counted 594 requests and 548 reached our program; the line loses one in ten. Without it, in the first two rows, Chrome counted 2,322 and 312 reached our program. The library mended its side on 25 December 2026 (pull request 484 of `webrtc-rs/rtc`), after the version tried here, and no release has it yet. We keep our interceptor then too: it does not depend on how the library sorts.

### What we have to add to `rtc`

Seen while writing the trial, with version 0.22.0-alpha.2:

| What | Why | In the trial |
| --- | --- | --- |
| The way through a relay | The TURN client is a part of its own beside the connection. The program asks for the relay's address, gives it to the connection, asks for permission for each address, and on TCP cuts the stream into messages | `net.rs` |
| Requests for a key picture | The library keeps the other side's reports to itself. An interceptor of the program can mark them, but then the library still [drops some](#the-call-without-a-picture). So ours reads the requests itself | `KeyRequests` in `with_rtc.rs`, as `rtc-taken` |
| Several sizes of one picture, sending | The program writes the names of the media section and of the size into the header of each packet | `write` in `with_rtc.rs` |
| Order and gaps of pictures | The library hands on packets. Its `SampleBuilder` puts pictures together, but the program sets its limits and asks for a key picture after a gap | `meet`, `drain` in `with_rtc.rs` |
| Shorter waits before a way is taken | The table above | `rtc-prompt` in `with_rtc.rs` |
| A new offer when the line goes silent | Firefox does not follow to a new port by itself | `moved` in `page.html` |
| A test against a live Firefox | The makers' own suite drives Chrome; for Firefox it holds a recorded offer only | `browsers.sh` |

### Why `rtc`

Between themselves both did the work. Against the browsers `rtc` did better: it names the streams in its answers, Firefox took its answer when tracks were added, and on a bad line more pictures arrived. `str0m` connected sooner when it made the offer. The larger difference is what we would have to write. A page speaks to `RTCPeerConnection`, whose rules fill a long standard, and `rtc` is built along those rules. With `str0m` we would write that layer, a TURN client and the statistics ourselves.

Against it: `rtc` moves very fast, depends on one person, and 0.22 breaks its interface. So:

- Our trait stands between the engine and the library, so that the library can be replaced.
- The version is pinned, and raised only when our tests against Chromium and Firefox pass.
- **Requests for a key picture are read by our own interceptor** from step 6 on, because of [the call without a picture](#the-call-without-a-picture) (b). The test for it: on a bad line, as many requests reach our encoder as the browser counts, less those that the line lost. What our interceptor counts is no measure for it, since it cannot count what it does not see.
- **Change to `str0m`** if `rtc` fails against the two browsers once it is built in, or if its upkeep stops.

## 2. Encoders

A camera at 1280 x 720 gives a picture every 33 ms. An encoder has to stay well under that, since the computer also decodes the others. Each encoder got 240 pictures of a clip with four people at a table, at the pace of a camera, with 1.5 Mbit/s wanted. "Likeness" is the PSNR of the brightness; higher is better.

**On Linux**, one run on each of two of GitHub's machines. The slower one is an AMD EPYC 7763, the faster one a 9V74. "Processor" is the work for 8 seconds of pictures, in per cent of one core for those 8 seconds.

| Encoder | Processor: slower, faster machine | Middle delay: slower, faster | 8 seconds took | Likeness |
| --- | --- | --- | --- | --- |
| `vp8-encoder` 0.1.3 | 49 %, 40 % | 16 ms, 13 ms | 8.0 s | 38.6 dB |
| `rusty_h264` 1.0.0 | 45 %, 37 % | 15 ms, 12 ms | 8.0 s | 38.7 dB |
| `rav1e` 0.8.1, fastest setting, 4 threads, with assembly | 366 %, 268 % | 206 ms, 163 ms | 10.2 s, 8.1 s | 39.4 dB |
| `rusty_av1e` 0.8.2, the same | 321 %, 235 % | 187 ms, 159 ms | 9.2 s, 8.1 s | 39.4 dB |
| `rav1e`, the same without assembly | 1,660 %, 1,308 % | 925 ms, 731 ms | 45 s, 36 s | 39.4 dB |
| In C, to compare: libvpx (VP8) | 35 %, 29 % | Not measured | | 40.2 dB |
| x264 (H.264) | 22 %, 19 % | Not measured | | 38.4 dB |
| libaom (AV1) | 74 %, no figure | Not measured | | 41.0 dB |
| SVT-AV1 | 77 %, 62 % | Not measured | | 40.8 dB |

The rows in C were made with `ffmpeg` and include its own work. libaom has no figure for the faster machine because its `ffmpeg` run failed there ("Conversion failed!"); the cause was not looked for. The likeness is from the run on the slower machine.

**On Windows** (GitHub's machine, AMD EPYC 9V45, a faster one; 3 rounds):

| Encoder | Processor | Delay: middle, 95 % | Likeness |
| --- | --- | --- | --- |
| `vp8-encoder` | 34 to 36 % of a core | 11 to 12 ms, 13 ms | Not worked out there |
| `rusty_h264` | 34 to 37 % | 11 to 12 ms, 13 ms | 38.7 dB |
| Windows' H.264 in software (Media Foundation) | 23 to 25 % | 3.5 ms, 4 ms | 39.8 dB |
| Windows' H.264 on the graphics card | **Not measured yet:** GitHub's machines have no such encoder | | |

A later run on a slower Windows machine (AMD EPYC 7763) took 50 to 51 %, 52 % and 31 to 33 % of a core for the first three rows, with middle delays of 17 ms, 17 ms and 4 to 5 ms. The order is the same.

What follows from it:

- **VP8 first.** The standard ([RFC 7742](https://www.rfc-editor.org/rfc/rfc7742)) asks browsers for VP8 and H.264, so VP8 is understood by every browser. It asks no fee, and one encoder in Rust serves both systems. `vp8-encoder` is two months old. It has no `unsafe` of its own, but it is built on `vp8-decoder`, which has some (below). It needs its own tests against the decoders of Chromium and Firefox.
- **H.264 by Windows** is cheaper and quicker than anything in Rust, and Microsoft supplies it. `rusty_h264` worked too. We do not take it, for the reason that the [roadmap](../../ROADMAP.md) gives for playing: formats under patents come from the system.
- **No AV1.** With assembly and four threads the Rust encoders just kept up on the faster machine and fell behind on the slower one. They took two and a half to three and a half cores, for a likeness less than 1 dB better than VP8's. A picture came 160 to 200 ms late. About 133 ms of that is not work: with these settings both always held four pictures back, and gave the last four only at the end of the stream. A faster computer does not shorten that part. Without assembly they are far too slow. libaom and SVT-AV1 need less than one core, but they are C.

**The VP8 decoder** reads pictures from strangers, so it matters more than the encoder. The choice is `vp8-decoder` 0.1.3, by the makers of `vp8-encoder`:

| Stream, 240 pictures of 1280 x 720 | Machine | For one picture: mean, 95 %, longest | At 30 a second |
| --- | --- | --- | --- |
| From `vp8-encoder` | Linux | 2.6 ms, 3.0 ms, 7.1 ms | 8 % of a core |
| From libvpx | Linux | 2.5 ms, 3.8 ms, 11.9 ms | 7 to 8 % |
| From `vp8-encoder` | Windows | 2.8 ms, 3.2 ms, 9.6 ms | 8 % |

Both machines are GitHub's, with an AMD EPYC 7763; 3 rounds on one thread. On Linux every byte of both streams was the same as from `ffmpeg`'s own decoder. These are two undamaged streams of one clip, so this says nothing about damaged ones.

- **Age and upkeep:** first published on 6 November 2026, by one person. 295,000 downloads; `vp8-encoder`, which needs it, has 253,000. MIT or Apache 2.0, with a BSD part whose notice has to be shipped.
- **`unsafe`:** only in the loop filter's vector code, one file for SSE2 (x86-64) and one for NEON (ARM). The rest of the crate denies it. Each of these functions checks the length of its slices first. The build flag `--cfg vp8_portable` leaves both files out; then all of it is safe Rust, and slower.
- **Tests:** its makers say that it gives the right bytes for the 59 test streams of the WebM project. We have not run those.
- **Fuzzing:** no fuzz target was found in its repository. **Ours comes before the decoder reads anything from the network** (step 6): whole streams, damaged pictures and changes of size, run privately like the one of [media-rust.md](media-rust.md).
- **Process:** the page's, like the decoders of sound. It opens nothing and needs no system library, so the lockdown of content processes is enough for it. If the fuzzer finds a fault in the vector code, we build without it. A panic has to end the picture, not the page: the decoder gets a thread of its own.
- **Limits:** it refuses pictures above 4096 x 2304 unless told otherwise. We set a lower limit. After an error it waits for the next key picture, which we then ask the other side for.

**Opus**, 20 ms of speech, one channel, 32 kbit/s wanted, on the Linux machine:

| Encoder | Time at complexity 5 | At complexity 10 | Bits a second |
| --- | --- | --- | --- |
| libopus (C) | 145 µs | 217 µs | 30,400 |
| `rusty-opus` 1.2.4 | 136 µs | 199 µs | 33,900 |
| `opus-pure` 0.2.7 | 154 µs | 228 µs | 30,300 |
| `opus-rs` 0.1.42 | 181 µs | 320 µs | 30,600 |
| `ropus` 0.14.0 | 199 µs | 344 µs | 30,600 |

Every one of them takes less than 2 % of a core, so speed does not decide. `opus-pure` behaves most like libopus at nearly its speed. `rusty-opus` is a little faster and sends 11 % more. Sound quality was only compared by a rough measure, in which all were alike; nobody listened. `opus-pure` has vector instructions in `unsafe` code (about 140 lines with the word), and it reads packets from strangers: it gets a fuzz target before use. The codecs G.711 and telephone tones are required too ([RFC 7874](https://www.rfc-editor.org/rfc/rfc7874)); they are small.

## 3. Microphone, camera, echo

| | Windows | Linux |
| --- | --- | --- |
| Microphone | WASAPI. The `wasapi` crate can mark the stream as a call, which lets Windows apply what the device offers. In `cpal`, which plays our sound, no such switch was found | PipeWire or PulseAudio, through ALSA as for playing ([media-rust.md](media-rust.md)) |
| Camera | Media Foundation | V4L2, or PipeWire through the [camera portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Camera.html), which asks the person itself |
| Echo | Only if the device's driver brings it. A program can ask whether it is there, and since build 22621 may [choose the loudspeaker](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nn-audioclient-iacousticechocancellationcontrol) it listens to | PipeWire has a [module](https://docs.pipewire.org/page_module_echo_cancel.html) for it, which has to be set up. We cannot count on it |

So the roadmap's "Windows' built-in echo cancellation" is not enough by itself. `sonora` 0.3 is a Rust version of the sound processing in Google's library (echo, noise, level; BSD 3-clause). Its cost and quality have to be measured with a real loudspeaker and microphone, which no build machine has.

**Which process may hold the device:**

- **Never the page's process.** One that was taken over could listen at any time. What a page gets is a stream, after the person said yes, and the first process can end it.
- **Microphone: the first process.** Taking out an echo needs exactly the sound that is played, and the first process is to mix and play all of it. Today it does so only on Linux with the media process; everywhere else that comes with [#2697](https://github.com/preck-dev/project-sisu/issues/2697). Samples of one fixed format need no parser. They go to the page through a pipe, the other way round from the sound that is played.
- **Camera: a process of its own.** Many cameras send JPEG pictures, and Media Foundation loads much code to read them. [#2698](https://github.com/preck-dev/project-sisu/issues/2698) rules that no system decoder runs in the first process. Chromium has such a process too, [without a sandbox](https://github.com/chromium/chromium/blob/main/docs/security/process-sandboxes-by-platform.md); Firefox reads the camera [in its parent process](https://github.com/mozilla-firefox/firefox/blob/main/dom/media/systemservices/CamerasParent.h). How far ours can be locked down has to be tried.
- **Encoding and decoding:** the Rust encoders and decoders run in the page's process. Windows' H.264 encoder runs where #2698 puts Windows' decoder.

**Two things in today's code must change first.** Both are behind `dom_webrtc_enabled`, which is off. `getUserMedia` opens the devices without a question, and `enumerateDevices` gives a page the real names and numbers of the devices. The rules for the question and the sign that a device is in use are in [permission-prompts.md](ux/permission-prompts.md).

## 4. Privacy

**What a call tells.** To connect, each side names the addresses at which it can be reached, and the page reads them. A page can start this without a camera, a microphone or a question.

| Address | Who learns it in other browsers | Here |
| --- | --- | --- |
| Local address (`192.168.…`) | Hidden behind a random name. Chromium shows it once the page may use the camera or microphone | **Never given**, with or without permission |
| Public address | The page, its STUN server and the other side | The same. The page's server knows it already from loading the page. **The other person in the call is new** |
| Public address of a second way out (a VPN beside the normal line) | Possible when all interfaces are used | Never: only the way that web pages take |
| The relay's address (TURN) | The other side sees only this | The same |

This is mode 3 of [RFC 8828](https://www.rfc-editor.org/rfc/rfc8828), stricter than the mode 2 it suggests. The price: two computers behind one public IPv4 address (one home, or an address that a provider shares among customers) need a relay, and without one their calls over IPv4 fail. Random names (mDNS) would mend that, but the draft for them has expired, and they announce the browser in the local network. They can be added later if calls fail often.

- **Strict setting:** relays only, so that the other person does not learn the public address. Calls fail on sites without a relay. Off by default, as the roadmap says.
- **Allowed for one site:** the roadmap's "per-site override" gives mode 2 to that site.
- **Proxy:** [XP12](proxy.md#3-rules) stays. With a proxy `RTCPeerConnection` is refused, and an open call ends. Later a relay over TCP could go through the proxy, by the same door. Until the leak test (XT1) covers it, nothing changes.
- **Private windows:** the same address rules. They start without permissions and forget theirs (PA9). The numbers by which a page knows a device are new for each site and for each private session. The key of a connection is made for that connection and not kept.
- **A page must not use us to send datagrams at strangers.** Chromium's network process lets through only connection checks, and few of them, until the address has answered ([`socket_udp.cc`](https://github.com/chromium/chromium/blob/main/services/network/p2p/socket_udp.cc)). Our first process needs the same rule, because the library runs in the page's process and cannot be trusted with it.

## 5. What must be there before

| What | Needed for | Now |
| --- | --- | --- |
| Sound in Rust, with the device in the first process ([#2697](https://github.com/preck-dev/project-sisu/issues/2697)) | Steps 3 and 4 | Designed |
| Video in Rust, and where Windows' codecs run ([#2698](https://github.com/preck-dev/project-sisu/issues/2698)) | Steps 6 and 7 | Open |
| The process split | The division above | On by default on Windows, not on Linux |
| The lockdown | Not for building. Before calls are on by default: this code reads datagrams from strangers | [Not the default yet](process-split/README.md) |
| The media process ([#460](https://github.com/preck-dev/project-sisu/issues/460)) | Not for VP8 and Opus in Rust. For H.264 if #2698 puts Windows' codecs there | Linux only |
| The question for camera and microphone, and the sign that they are in use | Steps 3 and 5 | Specified, not built |

Steps 1 and 2 need none of these and can begin now.

## 6. The steps

All behind `dom_webrtc_enabled`, which stays off until step 8. The sizes are rough guesses in changed lines with tests; none was worked out in detail.

| Step | Content | Size |
| --- | --- | --- |
| 1. Datagrams | UDP in the door of `components/net`; only to addresses that answered; limits; refused with a proxy; a row in the leak test; a broker check. The Senior reads it | 1,500 |
| 2. Data channels | `rtc` behind our trait in place of GStreamer's; the states of `RTCPeerConnection` ([#591](https://github.com/preck-dev/project-sisu/issues/591)); STUN and TURN; no local addresses. What [`rtc` lacks](#what-we-have-to-add-to-rtc) for relays, waits and a silent line. **Tests against Chromium and Firefox, from the trial, now with our engine** | 4,000 |
| 3. Microphone | `getUserMedia` for sound with the question, the sign and the stop; device names only after a yes; echo, with a measurement of `sonora` | 3,000 |
| 4. Calls with sound | Opus both ways, a buffer against a shaky network, tracks, `replaceTrack`, `getStats` | 3,500 |
| 5. Camera | The camera's process, on both systems; the picture of oneself | 2,500 |
| 6. Calls with video | First the fuzz target for `vp8-decoder`. VP8 both ways, bandwidth, key pictures on request, several sizes at once for group calls | 3,500 |
| 7. H.264 on Windows | First the measurement that is missing here: Windows' encoder on a graphics card. Then Windows' encoder and decoder, in software and on the card | 1,500 |
| 8. Real services | Jitsi, Meet, Discord, Zoom; the faults found there; then the decision to switch it on. **Before it is switched on,** the browser has to learn its public address itself, from a server that no page chose: a page that asks no server is [not refused the router's public address](process-broker/2822-datagram-sockets.md#what-this-does-not-do) | Open |

Screen sharing comes after that and needs a study of its own. The web platform tests in `webrtc` and `mediacapture-streams` are counted before step 2 and after each step.

## How it was measured

[`calls/trial`](calls/trial) is a workspace of its own and no part of the browser's build. `job.sh` runs everything as a [job by hand](../checks.md): on Linux in two parts, the sound, then the encoders and the VP8 decoder; on Windows the encoders and the decoder. The clip is `FourPeople` (1280 x 720) of [media.xiph.org](https://media.xiph.org/video/derf/), every second picture. The speech is `speech.wav` of the web platform tests, 3 seconds.

- What the programs printed is in [`calls/trial/results`](calls/trial/results). `linux-1` is the run on the faster machine, before the sound trial numbered its frames, so its sound part is left out. `vp8` is the decoder, from a later run.
- The calls with browsers are run by `browsers.sh`, also as a job by hand on Linux, with Chrome in part 1 and Firefox in part 2. `chrome-1` and `firefox-1` are the full run, `chrome-2` and `firefox-2` the second one (6 rounds, `rtc` and `str0m` only, and of the lossy lines only 10 %). Lines with `rtc-prompt` are `rtc` without its waits. In `chrome-1` and `firefox-1` two kinds of fault are the trial's own and were mended afterwards: every `came in the stream` of `rtc` in `tracks` (the page kept the name of a track's first stream), and every `after a restart` in `rebind` (the library was told its old port).
- The calls that look only at the first picture (`TRIAL_CASES=begin`) are in `begin-*.txt`, one file for each row of [their table](#the-call-without-a-picture), in the same order: `same-dice`, `new-dice`, `new-dice-key`, `blind-good-line`, `blind-bad-line`, `blind-bad-line-key`, `same-dice-taken`, `new-dice-taken`. The head of `browsers.sh` names the settings.
- The trial has no `Cargo.lock` in the repository. The libraries and encoders are pinned; what they bring is taken new at each run.
- The machines are shared virtual ones. Differences of a few per cent mean nothing.
- On Windows processor time is counted in cycles. Windows' usual counter missed up to half of it in a first run.
- The Opus figures are from the slower Linux machine. On the faster one all were 14 to 21 % lower, in nearly the same order.
- Figures of upkeep, downloads and versions are of 1 January 2027, from GitHub and crates.io.
