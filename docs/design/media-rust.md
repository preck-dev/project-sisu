<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Media in Rust

**Status:** design for step 1 ([#2697](https://github.com/preck-dev/project-sisu/issues/2697): sound). Nothing of it is built. The published builds have no media ([licences-native.md, section 4](../licences-native.md#4-gstreamer-the-decision)), and that stays so until a change to the downloads is decided here.

## The decisions

| Question | Answer |
| --- | --- |
| The stack | A backend of its own, `components/media/backends/rust`, behind the traits in `components/media`, beside `dummy` and GStreamer. Chosen at build time: a feature `media-rust`, and `./mach build --media-stack rust`. The default does not change. |
| Reading files and decoding | [Symphonia](https://github.com/pdeljanov/Symphonia) 0.6 with only `mp3`, `flac`, `vorbis`, `pcm`, `adpcm`, `wav` and `ogg`. No `aac`, no `opt-simd`. |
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
| `symphonia-opus` 0.1.3 | MPL 2.0 | 0 (`forbid`) | None | **Young:** first released November 2026, one author. It is the code of a pull request that is open at Symphonia. Its README says that the 12 test vectors of RFC 8251 pass; we have not run them. |
| `opus-pure` 0.2.7 (not taken) | BSD 3-clause | 134 (vector instructions) | None | First released August 2026, 4 contributors, last release December 2026. Also has an encoder, which we do not need. |
| `rubato` 5.2.0 | MIT or Apache 2.0 | 102 | None | Released December 2026, one main author. |
| `cpal` 0.18.2 | Apache 2.0 | 203 | None compiled. Windows: WASAPI through the `windows` crate, which the tree has. Linux: links the system's `libasound.so.2`. | Released August 2026, about 100 contributors. |
| `alsa` 0.11 and `alsa-sys` 0.4 (through `cpal`, Linux) | Apache 2.0 or MIT; MIT | Bindings, all calls are `unsafe` | Bindings only | Maintained (a newer `alsa` is out). |

**Opus: `symphonia-opus`, on two conditions**, both checked in the step that adds it: the RFC 8251 vectors pass in our tests, and it stands the fuzz target. It reads hostile bytes without `unsafe`, which weighs more than age here. If it fails either, `opus-pure` takes its place; the decoder is behind Symphonia's trait, so nothing else changes.

**Linux.** `libasound.so.2` (LGPL 2.1 or later) is taken from the system and not shipped: a row in [licences-native.md, section 2.1](../licences-native.md#21-libraries-that-the-programs-load-from-the-system), in the release's list of system libraries, and `alsa-sys` on that page's list of crates with native code. `cpal` can also speak to PulseAudio in Rust, but it needs `libasound` either way, so one path is taken.

**MP3's patents have run out, Vorbis and FLAC ask for no fee, and the makers of Opus license their own patents on it without one** ([their licences](https://opus-codec.org/license/)). Microsoft's licence there covers a decoder only if it has every required part of the standard, so none is left out. AAC does not belong to these: Symphonia's AAC decoder stays off.

## Where each part runs

| Part | One process | Several processes |
| --- | --- | --- |
| Reading files, decoding, mixing the players, Web Audio's graph | That process | The content process |
| The output device | That process | The first process |
| Between them | Nothing | A pipe of samples, content process to first process |

**Why decoding stays with the page.** The media process ([454-media-process.md](process-broker/454-media-process.md)) exists because GStreamer is C that reads hostile bytes and wants files and programs that a locked-down content process is refused. This stack's readers and decoders have no `unsafe` and open nothing, so the content lockdown is enough for them, as for images. It also works where there is no media process: Windows, where pages run in content processes by default, and Linux without `--sandbox`. And Web Audio already renders in the content process. The price: a decoder bug that panics is caught per player (each decodes on its own thread), and one that exhausts memory takes the page's process.

**Why the device is not opened there.** A client of the sound server can also record, and can do more than that ([454-media-process.md, section 8.3](process-broker/454-media-process.md#83-what-the-media-process-may-open-and-call)). So a content process must not have it, locked down or not. It sends samples instead, as a media process does already ([The sound](process-broker/454-media-process.md#the-sound)): one fixed format, no header, nothing on the pipe is read as a message, and the first process never waits in a read. `preck/media/src/sound.rs` has the mixer, the reader and the thread that plays; it is Linux only today. The first process gets a `cpal` implementation of its `Device` trait.

- **One pipe for each content process**, made by the first process when it starts the process. If `preck-process` can hand the writing end over at the start, there is no new broker message; if it cannot, there is one. Either way it is read by the Senior before it is built, as is the Windows side of the pipe (new `unsafe` unless the standard library's `std::io::pipe` and a reading thread are enough).
- **Mute.** An element's and a web view's mute are applied in the content process. The first process also silences a pipe when every web view of that process is muted. A content process that was taken over, and holds a muted and an unmuted view, can ignore the mute of the one.
- **The clock** (`currentTime`) follows what the pipe has taken, as in the media process.
- Until the pipe is built, the Rust stack in a content process plays **without sound**: the samples are taken at the device's pace and dropped.

**No device, or one that is taken away:** the samples are taken at 48,000 a second and dropped, and a device is looked for every second, as `sound::play` does today. The page sees nothing of it.

## The player

- One thread for each player reads and decodes. Symphonia reads from a source that blocks until `push_data` has brought the bytes; a seek outside what is held asks the element for them (`PlayerEvent::SeekData`).
- `buffered` is an estimate from the bytes held, the length of the file and the duration.
- A file that breaks off plays as far as it goes, and then ends or fails as the element's rules say for a fetch that broke.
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
| Tags and pictures inside a file | Not read where Symphonia lets us switch it off, else at most 1 MiB |
| Players that are live in one process | 64 |

Every limit gets a test. The fuzz target takes bytes through the same readers and decoders with these limits. It is run privately, never as a GitHub job.

## AAC on Windows (step 2)

A proposal. Symphonia reads the container (MP4 or ADTS) and hands the raw AAC frames to the decoder that Windows has (Media Foundation's AAC transform). We ship no decoder and read no file with Windows' code.

- It never runs in the first process of a published build. It runs in the content process, loaded before a lockdown is applied, as DirectWrite is. With one process, `canPlayType` says nothing for AAC.
- If a locked-down content process cannot use it, it needs a media process on Windows, with its own design.
- It is new `unsafe` (COM), so the Senior reads it.

## What steps 2 and 3 need from step 1

- **[#2698](https://github.com/preck-dev/project-sisu/issues/2698), video.** The sound's clock is the clock that pictures follow, so the player reports it. Reading the container and decoding are separate parts, so that a video decoder takes packets from the same reader. A decoder with `unsafe`, assembly or system code does not inherit the reason above for decoding in the content process; that is decided there.
- **[#2699](https://github.com/preck-dev/project-sisu/issues/2699), Media Source Extensions.** The player gets a second kind of source, fed with coded frames that are already taken out of their container, one queue for each track: add a track (codec and its initial data), append frames (times, duration, whether it is a key frame, bytes), remove a range of a track, end the stream. Seeking stays with the player; the buffered ranges and the quota stay with script. #2699 adds this to the `Player` trait. Step 1 keeps the way open: the part that reads a container is apart from the player (bytes in, tracks and frames out), so that script's side can use it piece by piece, first an initial segment and then media segments, and decoders take frames from a queue wherever they come from. Symphonia's readers ask for bytes themselves, so piece by piece means a reader on a thread of its own over a source that waits; that this works for fragmented MP4 and WebM is to be shown in #2699.

## Still pictures in AVIF

We have no decoder for AVIF, so such a picture arrives and stays empty. Of the 200 sites counted for [#2704](https://github.com/preck-dev/project-sisu/issues/2704), two showed this ([#2804](https://github.com/preck-dev/project-sisu/issues/2804)). Looked at on 2 January 2027:

- **The format is AVIF** (the first four broken pictures of each site).
- **The page did not ask for it:** no broken picture seen was in a `<picture>` element or named AVIF in its address. (`<source type="image/avif">` is already passed over.)
- **`Accept` does not change the answer.** Both servers sent AVIF for all of: our value, Firefox's, `*/*`, and values without `image/*` that name PNG and SVG, with and without WebP.
- **A shared cache evidently decides.** One server says `Vary: Accept`, and still answered `Accept: image/png` with AVIF, from a cached copy more than seven days old. The other's address lets the server choose the format; from a second machine the same address gave PNG, whatever `Accept` or user agent was sent, also from a cache.

So `Accept` stays as it is: another value would not bring these pictures back, and a rare one tells people apart. **They stay empty until we decode AVIF.**

A proposal for that, after [#2698](https://github.com/preck-dev/project-sisu/issues/2698) has chosen the AV1 decoder and the walled-off place it runs in:

1. The AVIF container is read in Rust, and its AV1 data, with that of the transparency, is decoded by that same decoder, in that same place. Pictures get limits on size and memory like other pictures.
2. Still pictures first; animated AVIF later.
3. Only with the decoder does `image/avif` join `Accept`, the types that `<source>` takes and the sniffing of pictures.

## The steps

Each is a pull request; the numbers of the web platform tests for media and Web Audio, beside `dummy` and GStreamer, are taken before the first and after the last.

1. This page.
2. The backend and its choice at build time: reading and decoding of the five formats, the player (without a device), `canPlayType`, the limits.
3. The output device, with one process.
4. The sound of content processes.
5. Web Audio: output and `decodeAudioData`.
6. The fuzz target and the figures.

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

**Containers and codecs.** Fragmented MP4 and WebM. Both need readers that step 1 leaves out: Symphonia's `isomp4` and `mkv` features. Sound comes first: Opus in WebM needs only step 1. AAC in MP4 waits for [AAC on Windows](#aac-on-windows-step-2), and pictures for [#2698](https://github.com/preck-dev/project-sisu/issues/2698). `isTypeSupported` answers `true` only for what this build can play, so `false` for everything with another media stack.

### What the player trait lacks

Today a player takes the bytes of one file (`push_data`). It gets a third `StreamType`, fed with coded frames that are already out of their container:

| New | Meaning |
| --- | --- |
| `add_track(track, config)` | Codec and its initial data. Called again for a new quality: it holds for the frames appended after it. |
| `append_frames(track, frames)` | For each frame: presentation and decode time, duration, whether it is a key frame, its bytes. |
| `remove(track, range)` | Drops what is held in that range. |
| `set_duration(duration)` | The trait has no such call. |

`end_of_stream`, `seek`, `play` and `pause` stay. A seek starts at the last key frame before the target. Where nothing is held the player waits, says `NeedData`, and goes on when the frames arrive.

The player holds the bytes. Script holds a list of each frame's times, size and key flag, from which it makes `buffered`, decides what to drop and counts the quota. Which frames an append replaces is decided by that list and sent as `remove`.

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
- An object URL of a `MediaSource` is looked up in the content process that made it. It is not a blob, the first process never hears of it, and no other process can open it.
- The containers are read, and sound is decoded, in the content process, for the reason given [above](#where-each-part-runs). Sound reaches the device through the same pipe.
- Where pictures are decoded is #2698's decision. A decoder that needs another process takes coded frames, not the file, so the reader stays where it is.

### The steps of step 3

Each is a pull request, with the results of the `media-source` web platform tests before the first and after the last.

1. The interfaces, behind the preference.
2. Object URLs, attaching to a media element, `sourceopen`, `duration`, `endOfStream`.
3. The segment readers for WebM and MP4, as a part of their own with its fuzz target. To be shown first: that Symphonia's readers, which ask for bytes themselves, work piece by piece on a thread over a source that waits. If they do not, we write the two segment readers ourselves.
4. Buffers: `appendBuffer`, `remove`, the quota, and the frame source in the player. Sound plays.
5. Pictures, after #2698, and the change of quality.
