<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Media in Rust

**Status:** design for step 1 ([#2697](https://github.com/preck-dev/project-sisu/issues/2697): sound). [The steps](#the-steps) 1 to 4 are built: the backend decodes, and plays on the output device, with one process and with content processes. The published builds have no media ([licences-native.md, section 4](../licences-native.md#4-gstreamer-the-decision)), and that stays so until a change to the downloads is decided here.

## The decisions

| Question | Answer |
| --- | --- |
| The stack | A backend of its own, `components/media/backends/rust`, behind the traits in `components/media`, beside `dummy` and GStreamer. Chosen at build time: a feature `media-rust`, and `./mach build --media-stack rust`. The default does not change. |
| Reading files and decoding | [Symphonia](https://github.com/pdeljanov/Symphonia) 0.6 with only `mp3`, `flac`, `vorbis`, `pcm`, `adpcm`, `wav`, `ogg`, `isomp4` and `mkv` (WebM). No `aac`, no `opt-simd`. |
| Opus | `symphonia-opus`, a decoder that plugs into Symphonia. |
| Sample rate | `rubato`, to the one format that is played: 48,000 samples a second, two channels, 32-bit floating point. |
| Output | `cpal`: WASAPI on Windows, ALSA on Linux (which PipeWire and PulseAudio serve through their ALSA plug-ins). |
| Where it decodes | In the process of the page. |
| Where the device is opened | Only in the first process (with one process, that is the only one). A content process never opens it. |

## The crates

The `unsafe` column counts lines that hold the word in `src`, in the version named. Upkeep is as seen on 1 January 2027.

| Crate | Licence | `unsafe` | C it brings | Upkeep |
| --- | --- | --- | --- | --- |
| `symphonia` 0.6.1 with the crates above | MPL 2.0 | 0 | None | Released August 2026, 56 contributors, one main author. Used widely. |
| `symphonia-opus` 0.1.3 | MPL 2.0 | 0 (`forbid`) | None | **Young:** first released November 2026, one author. It is the code of a pull request that is open at Symphonia. Its README says that the 12 test vectors of RFC 8251 pass; its own test of them passed when we ran it. |
| `opus-pure` 0.2.7 (not taken) | BSD 3-clause | 134 (vector instructions) | None | First released August 2026, 4 contributors, last release December 2026. Also has an encoder, which we do not need. |
| `rubato` 5.2.0 | MIT or Apache 2.0 | 102 | None | Released December 2026, one main author. |
| `cpal` 0.18.2 | Apache 2.0 | 203 | None compiled. Windows: WASAPI through the `windows` crate, which the tree has. Linux: links the system's `libasound.so.2`. | Released August 2026, about 100 contributors. |
| `alsa` 0.11 and `alsa-sys` 0.4 (through `cpal`, Linux) | Apache 2.0 or MIT; MIT | Bindings, all calls are `unsafe` | Bindings only | Maintained (a newer `alsa` is out). |

**Opus: `symphonia-opus`, on two conditions**: the RFC 8251 vectors pass, checked in the step that adds it, and it stands the fuzz target, checked in step 6. It reads hostile bytes without `unsafe`, which weighs more than age here. If it fails either, `opus-pure` takes its place; the decoder is behind Symphonia's trait, so nothing else changes.

**Linux.** `libasound.so.2` (LGPL 2.1 or later) is taken from the system and not shipped: a row in [licences-native.md, section 2.1](../licences-native.md#21-libraries-that-the-programs-load-from-the-system), in the release's list of system libraries, and `alsa-sys` on that page's list of crates with native code. `cpal` can also speak to PulseAudio in Rust, but it needs `libasound` either way, so one path is taken.

**MP3's patents have run out, Vorbis and FLAC ask for no fee, and the makers of Opus license their own patents on it without one** ([their licences](https://opus-codec.org/license/)). Microsoft's licence there covers a decoder only if it has every required part of the standard, so none is left out. AAC does not belong to these: Symphonia's AAC decoder stays off.

## Where each part runs

| Part | One process | Several processes |
| --- | --- | --- |
| Reading files, decoding, mixing the players, Web Audio's graph | That process | The content process |
| The output device | That process | The first process |
| Between them | Nothing | A pipe of samples, content process to first process |

**Why decoding stays with the page.** The media process ([454-media-process.md](process-broker/454-media-process.md)) exists because GStreamer is C that reads hostile bytes and wants files and programs that a locked-down content process is refused. This stack's readers and decoders have no `unsafe` and open nothing, so the content lockdown is enough for them, as for images. It also works where there is no media process: Windows, where pages run in content processes by default, and Linux without `--sandbox`. And Web Audio already renders in the content process. The price: a decoder bug that panics is caught per player ([below](#broken-and-hostile-files)), and one that exhausts memory takes the page's process.

**Why the device is not opened there.** A client of the sound server can also record, and can do more than that ([454-media-process.md, section 8.3](process-broker/454-media-process.md#83-what-the-media-process-may-open-and-call)). So a content process must not have it, locked down or not. It sends samples instead, as a media process does already ([The sound](process-broker/454-media-process.md#the-sound)): one fixed format, no header, nothing on the pipe is read as a message, and the first process never waits in a read. `preck/media/src/sound.rs` has the mixer, the reader and the thread that plays; it is Linux only today. The first process gets a `cpal` implementation of its `Device` trait.

- **One pipe for each content process** (`std::io::pipe`, both systems), made by the first process before it starts the process. The process is given the writing end as its **standard input**, at which it otherwise has nothing ([process-launch.md](process-launch.md)): that is a descriptor that can be given and taken without `unsafe`. There is no new broker message; the start of a process says whether it has the pipe. With `--sandbox` on Linux the lockdown puts `/dev/null` in the place of the descriptors that the process was started with, and leaves this one because it is a pipe that is written. In the process, its mixer writes into the pipe where it would give a device its periods (`content.rs`). In the first process a thread for each pipe reads it into the mixer that has the device.
- **Nothing on the pipe is a message.** The format is one and fixed. A sample that is not a number is silence, and each is held within -1 and 1.
- **Limits.** One stream for each content process: there is one pipe, and the players are mixed before it. The first process reads at the pace of the device into one period (7,680 bytes) and holds at most three periods of each process in its mixer; a process that writes faster waits. The pipe's own buffer is the system's.
- **Mute.** An element's mute is applied in the content process. So is a web view's: its pages are told (`SetMediaMuted`), and the media backend mutes their players. The first process also silences a pipe when every open web view that has a page in that process is muted, which does not rest on the content process. A muted view that shares its process with one that is not muted rests on that process alone. What was queued at the time of a mute, three periods and the device's buffer, is still heard.
- **A stream ends with its process, not only with its pipe.** When the process has ended, the first process takes its stream out of the mix, also if the writing end was passed on and is still open. The thread that reads it waits until bytes come or the last writer is gone, and then closes its end: a passed-on end costs a waiting thread and no sound. Ending the read itself would take `unsafe` on both systems.
- **The clock** (`currentTime`) follows what the content process's mixer has written, and a write waits while the pipe is full, so the clock is ahead of the first process by what the pipe holds.
  - **Windows** has no way to ask without `unsafe`, and needs none: a pipe made with no size of its own gets the system's default, some kilobytes (10 ms are 3,840 bytes).
  - **Linux:** a pipe holds 64 KiB (170 ms), so before each period the content process waits until no more than one period is in it (`FIONREAD`). A pipe that has been full for 600 ms counts as not read: the samples are then taken at their own pace and dropped until there is room. Its lockdown allows `FIONREAD` and refuses `F_SETPIPE_SZ` (`preck/process/tests/linux_lockdown.rs`). Without `--sandbox` a process can make its pipe hold more, up to the system's limit, which delays its own sound and nothing else.

**No device, or one that is taken away:** the samples are taken at 48,000 a second and dropped, and a device is looked for every second, as `sound::play` does today. While a device takes nothing (one that has just been opened, a sound server that stands still) the samples are taken at their own pace too, and what does not fit is dropped; after 5 seconds of that it counts as taken away. A device is opened and closed on threads of their own, so one that does not answer holds up nothing. The page sees nothing of it.

## The player

- Two threads for each player: one reads and decodes, up to 2 s ahead, and one hands the sound on at the pace of the device, so that what is decoded plays on while the reader waits for bytes. Symphonia reads from a source that blocks until `push_data` has brought the bytes. A place that is not held is asked of the element (`PlayerEvent::SeekData`), and so is the rest of a file when the player was full and the element has stopped fetching.
- `buffered` is an estimate from the bytes held, the length of the file and the duration.
- A file that breaks off plays as far as it goes, and then ends or fails as the element's rules say for a fetch that broke.
- A known limit: a seek in an MP3 file reads every frame from the start, or from the current place when it goes forward, so a far seek in a long file downloads all that is before it.
- A known limit: a seek in a WebM file reads it from the start, as for MP3. Symphonia's seek by cues is not used: it gives wrong times for files as FFmpeg writes them.
- A change of speed changes the pitch too. Nothing plays backwards. Of a chain of Ogg streams only the first plays.
- `canPlayType` answers from a fixed table of the types above: `probably` with a codec that is decoded, `maybe` for a container without one, nothing else.
- `decodeAudioData` runs the same readers over the whole buffer.

## Broken and hostile files

| Limit | Value |
| --- | --- |
| Channels | 8 (played as two) |
| Sample rate | 3,000 to 192,000 a second; `decodeAudioData` gives the context's rate |
| Compressed bytes held by one player | 32 MiB; beyond that the player says that it has enough |
| Decoded sound held ahead by one player | 2 s |
| Result of one `decodeAudioData` | 512 MiB of samples; more rejects the promise |
| Players | Those of the media element: 16 sounds and 8 videos for each script thread, and the next one waits for a place (`players.rs`). This stack has no limit of its own. |

Every limit gets a test. The fuzz target takes bytes through the same readers and decoders with these limits. It is run privately, never as a GitHub job.

**Tags and pictures.** ID3v2 tags at the start of a file are skipped by the length in their header and never read: Symphonia's `id3v2` feature is off, because its reader takes a whole frame whatever the limit says, and without the feature a large tag is searched byte by byte for the start of the sound. FLAC and Ogg pictures are read by Symphonia, which does not apply a limit to them; they are parts of the file, and take as much memory as their bytes in it.

**A decoder that panics** ends its player, with an `error` at the element. Each player decodes on a thread of its own, inside `pixels::catch_decoder_panic`, which also tells servoshell's panic hook not to end the program.

## AAC on Windows (step 2)

A proposal. Symphonia reads the container (MP4 or ADTS) and hands the raw AAC frames to the decoder that Windows has (Media Foundation's AAC transform). We ship no decoder and read no file with Windows' code.

- It never runs in the first process of a published build, and not in the content process either: it runs in a media process on Windows ([#2764](https://github.com/preck-dev/project-sisu/issues/2764)), as all of Windows' decoders do ([below](#windows-decoders)). Until then, and with one process, `canPlayType` says nothing for AAC.
- It is new `unsafe` (COM), so the Senior reads it.

## What steps 2 and 3 need from step 1

- **[#2698](https://github.com/preck-dev/project-sisu/issues/2698), video.** The sound's clock is the clock that pictures follow (`player::SoundClock`, read from any thread). Reading the container and decoding are separate parts (`reader::Reader`: bytes in, tracks and packets with their times out), so that a video decoder takes packets from the same reader. Pictures go out through the element's `VideoFrameRenderer`; there is no second path. A decoder with `unsafe`, assembly or system code does not inherit the reason above for decoding in the content process; that is decided there.
- **[#2699](https://github.com/preck-dev/project-sisu/issues/2699), Media Source Extensions.** The player gets a second kind of source, fed with coded frames that are already taken out of their container, one queue for each track: add a track (codec and its initial data), append frames (times, duration, whether it is a key frame, bytes), remove a range of a track, end the stream. Seeking stays with the player; the buffered ranges and the quota stay with script. #2699 adds this to the `Player` trait. Step 1 keeps the way open: the part that reads a container is apart from the player (bytes in, tracks and frames out), so that script's side can use it piece by piece, first an initial segment and then media segments, and decoders take frames from a queue wherever they come from. Symphonia's readers ask for bytes themselves and their packets do not say which are key frames, so #2699 has readers of its own for fragmented MP4 and WebM, in `components/media/segments`.

## Still pictures in AVIF

We have no decoder for AVIF, so such a picture arrives and stays empty. Of the 200 sites counted for [#2704](https://github.com/preck-dev/project-sisu/issues/2704), two showed this ([#2804](https://github.com/preck-dev/project-sisu/issues/2804)). Looked at on 2 January 2027:

- **The format is AVIF** (the first four broken pictures of each site).
- **The page did not ask for it:** no broken picture seen was in a `<picture>` element or named AVIF in its address. (`<source type="image/avif">` is already passed over.)
- **The servers choose by `Accept`, and our value already gets PNG** from both, for an address that no cache holds yet. Firefox's value gets AVIF.
- **A shared cache in front of them does not look at `Accept`:** it gives everybody the format that the first visitor got. So the pictures of these pages came as AVIF for all six values tried, `*/*` and values without `image/*` among them. One server even says `Vary: Accept`.

So `Accept` stays as it is: another value would not bring these pictures back, and a rare one tells people apart. **They stay empty wherever a cache holds the AVIF copy, until we decode AVIF.**

A proposal for that, after [#2698](https://github.com/preck-dev/project-sisu/issues/2698) has chosen the AV1 decoder and the walled-off place it runs in:

1. The AVIF container is read in Rust, and its AV1 data, with that of the transparency, is decoded by that same decoder, in that same place. Pictures get limits on size and memory like other pictures.
2. Still pictures first; animated AVIF later.
3. Only with the decoder does `image/avif` join `Accept`, the types that `<source>` takes and the sniffing of pictures.

## The steps

Each is a pull request; the numbers of the web platform tests for media and Web Audio, beside `dummy` and GStreamer, are taken before the first and after the last.

1. This page.
2. The backend and its choice at build time: reading and decoding of the five formats, the player (without a device), `canPlayType`, the limits.
3. The output device, with one process (`output.rs`, `device.rs`). The program is linked to `libasound.so.2` and does not start where the library is missing: [licences-native.md, section 2.1](../licences-native.md#21-libraries-that-the-programs-load-from-the-system) lists it. Loading it at run time would take `unsafe` of our own in the place of `cpal`. The clock follows what the mixer has taken, so it is ahead of the ear by what the device holds.
4. The sound of content processes, through a pipe to the first process ([Where each part runs](#where-each-part-runs): `content.rs`).
5. Web Audio: output and `decodeAudioData`.
6. The fuzz target and the figures.

## Video (step 2): the trial

Measured on 1 January 2027 for [#2698](https://github.com/preck-dev/project-sisu/issues/2698), outside the browser. Nothing of the video playback is built. The programs are in [media-rust/probe](media-rust/probe); [video-trial.sh](../../etc/job/video-trial.sh) builds them on GitHub (Rust 1.99.1, NASM 3.02), makes the clips and takes a checksum of the first 120 pictures. The decoders in Rust of one format give the same one. That Windows' decoders give the same pictures is **not shown**: its AV1 and VP9 decoders did not run on GitHub, and for H.264 there was nothing to compare with.

**The computer:** a virtual machine with Windows 11, 4 processors, 6 GB and a GTX 1070. Its screen is virtual (60 Hz), and no picture was shown: these are the costs of decoding alone. **The clips:** 30 s of Big Buck Bunny (c) Blender Foundation, CC BY 3.0, 1920x1080, 8 bit. AV1 3.0 / 4.5 Mbit/s (libaom), VP9 4 / 6, H.264 6 / 9, at 30 / 60 pictures a second.

### As fast as possible

Means of four runs of each, in the order A B B A. Processor time is of all threads together, for one picture. "Memory" is the peak of private memory at 60; it holds the whole clip for the decoders in Rust (33 MB AV1, 51 MB VP9), not for the system's.

| Format | Decoder | ms of processor, 30 / 60 | pictures a second, 30 / 60 | Memory, MB |
| --- | --- | --- | --- | --- |
| AV1 | `rav1d` with assembly | 6.3 / 6.4 | 560 / 651 | 84 |
| AV1 | `rusty_av1d` with assembly | 6.4 / 6.2 | 572 / 647 | 84 |
| AV1 | `rav1d` without | 34 / 34 | 100 / 105 | 84 |
| AV1 | `rusty_av1d` without | 27 / 26 | 131 / 141 | 84 |
| AV1 | Windows, processor | 8.6 / 6.7 | 454 / 523 | 89 |
| AV1 | Windows, with the card's device | 9.5 / 7.3 | 115 / **68** | 154 |
| VP9 | `rusty_vp9` (one thread) | 10 / 10 | 94 / 104 | 69 |
| VP9 | `vp9dec` | 14 / 12 | 197 / 217 | 51 |
| VP9 | `vp9-mt` | 23 / 21 | 91 / 98 | 81 |
| VP9 | `filmcraft-vp9` | 26 / 24 | 103 / 114 | 229 |
| VP9 | Windows, processor | 11 / 7.0 | 279 / 367 | 36 |
| VP9 | Windows, card | 1.0 / 0.5 | 564 / 764 | 218 |
| H.264 | Windows, processor | 12 / 12 | 273 / 289 | 102 |
| H.264 | Windows, card | 0.8 / 0.6 | 510 / 622 | 204 |

The machine is virtual and single runs spread widely (VP9 by Windows at 30: 100 to 388 pictures a second), so differences of some tens of percent say little. With the card's device the pictures stay textures on the card. This card has no AV1 decoder of its own. Windows' AV1 and VP9 decoders are on this Windows 11 and **not** on GitHub's Windows Server, so a computer may lack them.

### At the pace of playing

One picture was asked for each 1/30 or 1/60 s, with 200 ms decoded ahead. A picture that is ready after its time is **late** (a player would drop it). Two runs of each, one in each order. The time to open the file and the decoder counts.

| Format | Decoder | ms of processor, 30 / 60 | Late at 30, of 902 | Late at 60, of 1800 |
| --- | --- | --- | --- | --- |
| AV1 | `rav1d` with assembly | 14 / 10 | 0, 0 | 0, 0 |
| AV1 | `rusty_av1d` with assembly | 14 / 11 | 0, 0 | 0, 0 |
| AV1 | `rav1d` without | 65 / 46 | 9, 0 | 662, 821 |
| AV1 | `rusty_av1d` without | 51 / 36 | 0, 0 | 0, 49 |
| AV1 | Windows, processor | 14 / 13 | 0, 2 | 0, 0 |
| AV1 | Windows, with the card's device | 14 / 13 | 14, 13 | 60, 841 |
| VP9 | `rusty_vp9` | 15 / 13 | 0, 0 | 0, 0 |
| VP9 | `vp9dec` | 58 / 42 | 1, 0 | 643, 1070 |
| VP9 | `vp9-mt` | 58 / 39 | 8, 0 | 1283, 1442 |
| VP9 | `filmcraft-vp9` | 43 / 40 | 0, 0 | 1770, 1444 |
| VP9 | Windows, processor | 20 / 14 | 0, 0 | 0, 0 |
| VP9 | Windows, card | 1.8 / 1.3 | 11, 13 | 5, 30 |
| H.264 | Windows, processor | 23 / 21 | 4, 1 | 5, 5 |
| H.264 | Windows, card | 1.9 / 1.9 | 14, 10 | 19, 19 |

A picture costs more processor time here than at full speed. Why `vp9dec` goes from 12 to 42 ms a picture and is late at 60, although it reaches 217 a second at full speed, is not known; the load of the computer that hosts the virtual machine was not seen. The few late pictures with the card are probably the first ones, while the device is set up (not checked). AV1 by Windows with the card's device at 60 is the exception: 841 late pictures in one run, which the start does not explain.

### The decoders

`unsafe` counts the lines that hold the whole word in `src`, comments included (the count [below](#why-a-build-without-assembly-changes-nothing) leaves them out).

| Crate | Licence | `unsafe` | Assembly files | Upkeep, as seen on 1 January 2027 |
| --- | --- | --- | --- | --- |
| `rav1d` 1.1.0 | BSD 2-clause | 481 | 91 | First released 2019 under this name, last release May 2025; [memorysafety/rav1d](https://github.com/memorysafety/rav1d) |
| `rusty_av1d` 1.3.0 | BSD 2-clause | 518 | 91 | A fork of it, first released July 2026 |
| `rusty_vp9` 0.4.0 | Apache 2.0 | 216 | 0 | First released July 2026 |
| `vp9dec` 0.2.0 | MIT | 167 | 0 | First released July 2026, small use |
| `vp9-mt` 0.1.1 | Apache 2.0 | 76 | 0 | Two releases, October 2026 |
| `filmcraft-vp9` 0.9.0 | MIT or Apache 2.0 | 0 | 0 | One release, October 2026, no repository named |
| Media Foundation | Part of Windows | Our COM calls are all `unsafe` | Not ours | Microsoft |

`rav1d-safe` was not built: its licence (AGPL 3.0 or a paid one) does not fit ours.

### The recommendation

**Patents.** Which formats a published build may hold is open ([#2773](https://github.com/preck-dev/project-sisu/issues/2773)); until it is answered the downloads have no video. We ship no H.264 or AAC decoder of our own. AV1's makers license their patents on it without a fee to decoders that conform ([AOMedia Patent License 1.0](https://aomedia.org/license/patent-license/)); its text goes with the program.

| Format | Take | Why |
| --- | --- | --- |
| AV1 | `rav1d` with assembly, 8 and 16 bit, on both systems | Five times cheaper than without assembly. With it the fork is no faster, and `rav1d` is the older one. Needs NASM to build, and four exceptions to the ban on duplicate crates in `deny.toml` (`zerocopy`, `zerocopy-derive`, `strum`, `strum_macros`). |
| H.264 | Windows' decoder only. Linux: does not play | No decoder of our own. |
| VP9 | Windows: the system's decoder. Linux: does not play yet | The system's is far cheaper with a card. The decoders in Rust are young; `rusty_vp9` is the first to try (no late picture, and the least processor time, but one thread: little room above 1080p at 60), after the VP9 test vectors and a fuzz run. |

**`rav1d`, not `rusty_av1d`.** The fork has a safe interface, where `rav1d` has dav1d's C-shaped one, and without assembly it keeps up at 30 pictures a second; against it stand its age (first released July 2026) and its one maintainer (one owner on crates.io). We take `rav1d`, the older one with two owners, because we build with assembly, where the fork is no faster. Its safe interface would only spare us a handful of `unsafe` calls in one place, over insides that are no less `unsafe` ([the counts](#why-a-build-without-assembly-changes-nothing)).

**Linux, plainly:** with nothing shipped or installed beyond the program, AV1 could be decoded (not tried on Linux); H.264, AAC and VP9 could not. Under the proposal below, a published build plays AV1 there only with several processes and a media process, and today's runs one process.

### Where the decoders run (a proposal, to be read by the Senior before it is built)

**A published build makes a video decoder in the media process and nowhere else:** not in the first process and not in the process of a page. The media process has a lockdown of its own ([454-media-process.md, section 8.3](process-broker/454-media-process.md#83-what-the-media-process-may-open-and-call)). AV1 plays in a published build once that lockdown has been audited as a boundary ([#1595](https://github.com/preck-dev/project-sisu/issues/1595), or an issue beside it). A lockdown that is merely on is not enough.

`rav1d` opens nothing, but the reason given above for decoding sound with the page (no `unsafe`) does not hold for it. It takes coded frames and gives pictures, so the reader of the file stays in the process of the page.

| A published build | One process | Several processes |
| --- | --- | --- |
| **Linux** | **Does not play.** The first process would have to read the media process. Waits for the window to run several processes, which it does not today (nearest issue: [#700](https://github.com/preck-dev/project-sisu/issues/700)); then the cell to the right holds. | Plays in the media process once [#2698](https://github.com/preck-dev/project-sisu/issues/2698) has put AV1 there, [#460](https://github.com/preck-dev/project-sisu/issues/460) is closed (the media process on by default; today it needs a preference), `--sandbox` is on by default ([#700](https://github.com/preck-dev/project-sisu/issues/700): the media process starts only with it, [section 8 of the media process note](process-broker/454-media-process.md), so closing #460 alone does not start it) and [#1595](https://github.com/preck-dev/project-sisu/issues/1595) has audited it. |
| **Windows** | **Does not play,** for the same reason. | Plays in the media process once [#2764](https://github.com/preck-dev/project-sisu/issues/2764) has made one, [#2698](https://github.com/preck-dev/project-sisu/issues/2698) has put AV1 there, a published build starts it and [#1595](https://github.com/preck-dev/project-sisu/issues/1595) has audited it. Starting it waits for the same kind of switch as on Linux: `--sandbox` on by default on Windows ([#2784](https://github.com/preck-dev/project-sisu/issues/2784)), unless #2764 has the process start without it. #2764 also lists what else is missing before it can be on by default. |

**With one process AV1 waits for several processes.** The player would sit in the first process and read the answers of the media process, and the media process's design rules that out: the first process reads nothing from it. No reader for those answers is built there.

#### The gate

- **How a published build is told apart:** when it is built. A Cargo feature, `media-video-in-page-process`, off by default, lets the process of a page (with one process, the only one) make a video decoder, for development and tests. The release never names it, so every build without it counts as published.
- **Where it holds:** at the making of the decoder, the only way to one. Without the feature it takes a value that only the start of a media process makes, after its lockdown is on. So it also holds for a file without a type, for a type that was sniffed, and later for Media Source Extensions. `canPlayType`, `isTypeSupported` and `addSourceBuffer` answer by the same rule: no video where there is no media process to decode it.
- **The test:** a page with a `<video>` whose source is an AV1 file with no `type`, in a build without the feature and with no media process: the element fires `error`, no `loadedmetadata`, and the count of decoders made stays zero.
- **The release check:** the release runs the same page with the program from the download, with one process (so that a download that has a media process does not play it there), and fails on anything but that result. Its mutant: with the gate taken out, the element loads and the release check fails. The check and its mutant come with the change that first puts this media stack into a release; with `dummy` it could not fail.

#### Why a build without assembly changes nothing

Without assembly `rav1d` is still not fit for a process without a lockdown.

| Lines of code with the word `unsafe` in `src` | All | Behind `feature = "asm"` | Left without assembly |
| --- | --- | --- | --- |
| `rav1d` 1.1.0 | 469 | 85 | 384 |
| `rusty_av1d` 1.3.0 | 502 | 92 | 410 |

- **Method:** `.rs` files under `src`; comments and string literals are not counted; a line counts as behind assembly if it is in an item under a `#[cfg(...)]` that asks for `feature = "asm"` outside any `not(...)`. `cfg_if!` is not followed, so read the split as approximate. The [table of decoders](#the-decoders) counts comments too (481 and 518), so its numbers are higher.
- **The threads:** what keeps two of them from writing the same pixels is checked only in builds with debug assertions (`src/disjoint_mut.rs`). A release build has no such check, with or without assembly.
- **Speed** ([At the pace of playing](#at-the-pace-of-playing), late pictures of two runs):

| AV1 without assembly | Late at 30, of 902 | Late at 60, of 1800 |
| --- | --- | --- |
| `rav1d` | 9, 0 | 662, 821 |
| `rusty_av1d` | 0, 0 | 0, 49 |

#### Windows' decoders

**A media process from the start** ([#2764](https://github.com/preck-dev/project-sisu/issues/2764)), with no try in the process of the page. The lockdown that `--sandbox` puts on a content process ([process-lockdown-windows.md, section 5.15](process-lockdown-windows.md#515-the-switch-945)) is `lockdown`, `untrusted`, `job`, `job-ui`, `policies`, `no-win32k`, `system-fonts`, `no-child`, `strict-handles` and `desktop`, and `no-new-code` when the engine makes no machine code at run time. Media Foundation is expected to need holes in it (none of this is tried):

- `no-win32k`: the path through the graphics card makes Win32k calls.
- The lockdown token opens nothing by name, and Media Foundation finds and makes a decoder by name, for each new one.
- `no-new-code`, where it is on: not known whether every decoder keeps to it.

`microsoft-only` is not on today: given when the process is made, it stops our own unsigned program ([section 6.5](process-lockdown-windows.md#65-the-policies)). Turned on from inside, it would be a further obstacle: the card makers' decoders are not Microsoft's, and whether those from the Store load is not known.

It would not bring video sooner either: that lockdown is not yet a boundary. The media process on Windows can decode AV1 first, on the processor, under the pieces that `--sandbox` has (it is expected to need no hole in them; not tried), and Windows' decoders later under a lockdown of their own. With one process they do not play, as AV1 does not.

**The probe, before that lockdown is designed:** the probe of [process-lockdown-windows.md, section 4](process-lockdown-windows.md#4-the-probe) with Media Foundation added. Each piece of section 3.3 alone (`microsoft-only` turned on from inside), and the pieces of `--sandbox` all together (the columns), against these rows:

| Row | GitHub's Windows | Windows 11 with a graphics card |
| --- | --- | --- |
| Start Media Foundation | Yes | Yes |
| Find and make the H.264 decoder | Yes | Yes |
| Decode 30 pictures on the processor | Yes | Yes |
| Decode 30 pictures with the card | No (no card) | Yes |
| The same for AV1 and VP9 | No (no decoders) | Yes |

The lockdown for Windows' decoders is written from that table and read by the Senior before it is built.

## Reading MP4 and WebM (step 2)

Built for [#2698](https://github.com/preck-dev/project-sisu/issues/2698): the reader lists video tracks with their codec and size, and gives their packets with times. Only the development build of [Playing AV1](#playing-av1-step-2) shows pictures. The sound of such a file plays if it is Vorbis or Opus.

Symphonia does not say which packet is a key frame, so the first bytes of the picture are read (`keyframe.rs`: AV1, VP9, VP8, and H.264 with lengths before its units). The limit on tags ([Broken and hostile files](#broken-and-hostile-files)) holds here too. **One packet** (a WebM block, an MP4 sample) **may take 16 MiB**: the file names its size, and Symphonia reads that much, so the reader stops the bytes of one read of a packet there and the resource fails. This counts the bytes taken from the source, so some tens of KiB that were read ahead come on top.

**AV1 decoding** (`components/media/decoders/av1`, `rav1d` with assembly, 8 and 10 bit) is built and tested on its own, only with the feature `media-video-in-page-process` ([The gate](#the-gate)). A picture may have 8192 × 4320 pixels. `rav1d` has the C interface of dav1d: a panic inside it ends the process.

A packet's time from WebM is when it is presented. From MP4 it is when it is decoded: Symphonia applies neither `ctts` nor edit lists, so with B-frames or an edit list the two differ. [#2828](https://github.com/preck-dev/project-sisu/issues/2828) (H.264) has to take that into account.

## Playing AV1 (step 2)

Only with the feature `media-video-in-page-process` (`servoshell` and the window forward it): `./mach build --media-stack rust --features media-video-in-page-process`. No release names it. `<video>` then plays AV1 from WebM and MP4, with Opus or Vorbis sound or without sound, and `canPlayType` says so.

- **Time.** Pictures follow the sound's clock. A file without sound, and one whose sound is not decoded (AAC), is played with silence in its place, as are pictures after the end of the sound. Pictures that are read 10 s past the sound show that it is over or has a gap: a file whose sound comes later than that beside its pictures plays out of step. A gap of more than half a second inside the sound is played as silence; a shorter one is not, and what follows it plays that much early. A seek into a gap goes on where the sound does. While playing, a late picture is shown if none was for 250 ms, so that a decoder that is too slow still shows some.
- **Threads.** A third thread for each player decodes and converts. `rav1d` gets at most 4 threads and works on at most 2 pictures; 3 decoded ones wait ahead of the clock. A picture whose successor is due is dropped.
- **Coded pictures** that the decoder has not had are held, at most 64 MiB, from the last key frame before the clock on; with 16 MiB of them the reader of the file waits. A hidden tab decodes nothing; shown again, it has no more than the pictures from that key frame to catch up with.
- **To the screen.** A picture is converted from the decoder's memory into BGRA once, on the processor, and those bytes are what paint is given: no other copy in the player. With a graphics card the same bytes are uploaded by WebRender; there are no YUV textures yet. The matrix and range are those of the sequence header; HDR is not mapped.
- **A known limit:** a seek in a file with pictures reads it from the start, as for WebM above, also for MP4.
- **Not shown yet:** H.264, VP9 and VP8 ([#2828](https://github.com/preck-dev/project-sisu/issues/2828)).

## Media Source Extensions (step 3)

[#2699](https://github.com/preck-dev/project-sisu/issues/2699). Large video sites hand the video over in pieces: their script fetches segments and appends them through [Media Source Extensions](https://w3c.github.io/media-source/) (MSE). Nothing below is built except as the issue says. It all stays behind `dom_mediasource_enabled`, which is off until sound and pictures work together.

### What is needed first

This list comes from the standard and from how adaptive players are generally written. It has not been measured on sites.

| First | Later |
| --- | --- |
| `isTypeSupported`, object URLs, `sourceopen` | `ManagedMediaSource` |
| One buffer for sound and one for pictures; `appendBuffer` with its events and `updating` | MSE in workers |
| `buffered`, seeking in what is there, `duration`, `endOfStream` | `sequence` mode |
| `remove`, `timestampOffset`, `QuotaExceededError` | The append window |
| A new initialization segment with another quality of the same codec | `changeType` (another codec) |

**Containers and codecs.** Fragmented MP4 and WebM. Both are read by our own readers in `components/media/segments`, not by Symphonia's `isomp4` and `mkv` (step 3 below). Sound comes first: Opus in WebM needs only step 1. AAC in MP4 waits for [AAC on Windows](#aac-on-windows-step-2), and pictures for [#2698](https://github.com/preck-dev/project-sisu/issues/2698). `isTypeSupported` answers `true` only for what this build can play, so `false` for everything with another media stack.

### What the player trait lacks

Today a player takes the bytes of one file (`push_data`). It gets a third `StreamType`, fed with coded frames that are already out of their container:

| New | Meaning |
| --- | --- |
| `add_track(track, config)` | Codec and its initial data. Called again for a new quality: it holds for the frames appended after it. |
| `append_frames(track, frames)` | For each frame: presentation and decode time, duration, whether it is a key frame, its bytes. |
| `remove(track, range)` | Drops what is held in that range. |
| `set_duration(duration)` | The trait has no such call. |

`end_of_stream`, `seek`, `play` and `pause` stay. A seek starts at the last key frame before the target. Where nothing is held the player waits, says `NeedData`, and goes on when the frames arrive.

The player holds the bytes. Script holds a list of each frame's times, size and key flag, from which it makes `buffered`, decides what to drop and counts the quota. Which frames an append replaces or cuts short is decided by that list, which says so by the number of each frame; the player is sent the same.

### Limits

| Limit | Value |
| --- | --- |
| Bytes held by one sound buffer | 12 MiB |
| Bytes held by one picture buffer, or one with both | 150 MiB |
| Bytes held by all buffers of one process | 512 MiB |
| Frames listed for one buffer | 500,000 |
| Initialization segment | 1 MiB |
| Buffers of one `MediaSource` | 4 |
| Tracks in one buffer | 2 |

These take the place of the 32 MiB of one player's file. A segment that has not yet arrived whole counts. An append that would pass a limit first drops frames that have been played, oldest first and up to a key frame, never the ones around the current position. If that is not enough it throws `QuotaExceededError`, and the page removes or waits. Each limit gets a test, and the segment readers go into the fuzz target.

### Under the process split

- The page's script fetches the segments as it fetches anything. MSE adds no way to the network and no broker message.
- An object URL of a `MediaSource` is looked up in the window that made it. It is not a blob, the first process never hears of it, and no other window or process can open it. (The standard lets other windows of the same origin open it too; nothing known needs that.)
- The containers are read, and sound is decoded, in the content process, for the reason given [above](#where-each-part-runs). Sound reaches the device through the same pipe.
- Where pictures are decoded is #2698's decision. A decoder that needs another process takes coded frames, not the file, so the reader stays where it is.

### The steps of step 3

Each is a pull request, with the results of the `media-source` web platform tests before the first and after the last.

1. The interfaces, behind the preference.
2. Object URLs, attaching to a media element, `sourceopen`, `duration`, `endOfStream`.
3. The segment readers for WebM and MP4, as a part of their own with its fuzz target. They are our own, in `components/media/segments`: every frame must say whether it is a key frame, and the packets of Symphonia 0.6 do not. They take the bytes as they come, so they need no thread.
4. Buffers: `appendBuffer`, `remove`, the quota, and the frame source in the player. Sound plays. Script's side comes first: until the player takes the frames, their bytes are dropped after they are listed, the element gets `buffered` and the duration but no metadata, no type is claimed without the preference `dom_testing_mediasource_types_enabled`, and the limit for all buffers of one process is not there. The readers do not yet do two things that the MP4 byte stream format asks for: the offset of an edit list, and several `mdat` boxes for one `moof` box. The list of a buffer's frames (what an append replaces, what `remove` and the quota drop, what `buffered` says) is in `components/media/segments` too, with no append window yet.
5. Pictures, after #2698, and the change of quality.
