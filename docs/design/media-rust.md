<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Media in Rust

**Status:** design for step 1 ([#2697](https://github.com/preck-dev/project-sisu/issues/2697): sound). [The steps](#the-steps) 1 and 2 are built: the backend decodes and plays without a device. The published builds have no media ([licences-native.md, section 4](../licences-native.md#4-gstreamer-the-decision)), and that stays so until a change to the downloads is decided here.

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
| `symphonia-opus` 0.1.3 | MPL 2.0 | 0 (`forbid`) | None | **Young:** first released November 2026, one author. It is the code of a pull request that is open at Symphonia. Its README says that the 12 test vectors of RFC 8251 pass; its own test of them passed when we ran it. |
| `opus-pure` 0.2.7 (not taken) | BSD 3-clause | 134 (vector instructions) | None | First released August 2026, 4 contributors, last release December 2026. Also has an encoder, which we do not need. |
| `rubato` 5.2.0 | MIT or Apache 2.0 | 102 | None | Released December 2026, one main author. |
| `cpal` 0.18.2 | Apache 2.0 | 203 | None compiled. Windows: WASAPI through the `windows` crate, which the tree has. Linux: links the system's `libasound.so.2`. | Released August 2026, about 100 contributors. |
| `alsa` 0.11 and `alsa-sys` 0.4 (through `cpal`, Linux) | Apache 2.0 or MIT; MIT | Bindings, all calls are `unsafe` | Bindings only | Maintained (a newer `alsa` is out). |

**Opus: `symphonia-opus`, on two conditions**: the RFC 8251 vectors pass, checked in the step that adds it, and it stands the fuzz target, checked in step 6. It reads hostile bytes without `unsafe`, which weighs more than age here. If it fails either, `opus-pure` takes its place; the decoder is behind Symphonia's trait, so nothing else changes.

**Linux.** `libasound.so.2` (LGPL 2.1 or later) is taken from the system and not shipped: a row in [licences-native.md, section 2.1](../licences-native.md#21-libraries-that-the-programs-load-from-the-system), in the release's list of system libraries, and `alsa-sys` on that page's list of crates with native code. `cpal` can also speak to PulseAudio in Rust, but it needs `libasound` either way, so one path is taken.

**MP3's patents have run out; Vorbis, FLAC and Opus ask for no fee.** AAC does not belong to these: Symphonia's AAC decoder stays off.

## Where each part runs

| Part | One process | Several processes |
| --- | --- | --- |
| Reading files, decoding, mixing the players, Web Audio's graph | That process | The content process |
| The output device | That process | The first process |
| Between them | Nothing | A pipe of samples, content process to first process |

**Why decoding stays with the page.** The media process ([454-media-process.md](process-broker/454-media-process.md)) exists because GStreamer is C that reads hostile bytes and wants files and programs that a locked-down content process is refused. This stack's readers and decoders have no `unsafe` and open nothing, so the content lockdown is enough for them, as for images. It also works where there is no media process: Windows, where pages run in content processes by default, and Linux without `--sandbox`. And Web Audio already renders in the content process. The price: a decoder bug that panics is caught per player ([below](#broken-and-hostile-files)), and one that exhausts memory takes the page's process.

**Why the device is not opened there.** A client of the sound server can also record, and can do more than that ([454-media-process.md, section 8.3](process-broker/454-media-process.md#83-what-the-media-process-may-open-and-call)). So a content process must not have it, locked down or not. It sends samples instead, as a media process does already ([The sound](process-broker/454-media-process.md#the-sound)): one fixed format, no header, nothing on the pipe is read as a message, and the first process never waits in a read. `preck/media/src/sound.rs` has the mixer, the reader and the thread that plays; it is Linux only today. The first process gets a `cpal` implementation of its `Device` trait.

- **One pipe for each content process**, made by the first process when it starts the process. If `preck-process` can hand the writing end over at the start, there is no new broker message; if it cannot, there is one. Either way it is read by the Senior before it is built, as is the Windows side of the pipe (new `unsafe` unless the standard library's `std::io::pipe` and a reading thread are enough).
- **Mute.** An element's and a web view's mute are applied in the content process. The first process also silences a pipe when every web view of that process is muted. A content process that was taken over, and holds a muted and an unmuted view, can ignore the mute of the one.
- **The clock** (`currentTime`) follows what the pipe has taken, as in the media process.
- Until the pipe is built, the Rust stack in a content process plays **without sound**: the samples are taken at the device's pace and dropped.

**No device, or one that is taken away:** the samples are taken at 48,000 a second and dropped, and a device is looked for every second, as `sound::play` does today. The page sees nothing of it.

## The player

- Two threads for each player: one reads and decodes, up to 2 s ahead, and one hands the sound on at the pace of the device, so that what is decoded plays on while the reader waits for bytes. Symphonia reads from a source that blocks until `push_data` has brought the bytes. A place that is not held is asked of the element (`PlayerEvent::SeekData`), and so is the rest of a file when the player was full and the element has stopped fetching.
- `buffered` is an estimate from the bytes held, the length of the file and the duration.
- A file that breaks off plays as far as it goes, and then ends or fails as the element's rules say for a fetch that broke.
- A known limit: a seek in an MP3 file reads every frame from the start, or from the current place when it goes forward, so a far seek in a long file downloads all that is before it.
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

- It never runs in the first process of a published build. It runs in the content process, loaded before a lockdown is applied, as DirectWrite is. With one process, `canPlayType` says nothing for AAC.
- If a locked-down content process cannot use it, it needs a media process on Windows, with its own design.
- It is new `unsafe` (COM), so the Senior reads it.

## What steps 2 and 3 need from step 1

- **[#2698](https://github.com/preck-dev/project-sisu/issues/2698), video.** The sound's clock is the clock that pictures follow (`player::SoundClock`, read from any thread). Reading the container and decoding are separate parts (`reader::Reader`: bytes in, tracks and packets with their times out), so that a video decoder takes packets from the same reader. Pictures go out through the element's `VideoFrameRenderer`; there is no second path. A decoder with `unsafe`, assembly or system code does not inherit the reason above for decoding in the content process; that is decided there.
- **[#2699](https://github.com/preck-dev/project-sisu/issues/2699), Media Source Extensions.** The player gets a second kind of source, fed with coded frames that are already taken out of their container, one queue for each track: add a track (codec and its initial data), append frames (times, duration, whether it is a key frame, bytes), remove a range of a track, end the stream. Seeking stays with the player; the buffered ranges and the quota stay with script. #2699 adds this to the `Player` trait. Step 1 keeps the way open: the part that reads a container is apart from the player (bytes in, tracks and frames out), so that script's side can use it piece by piece, first an initial segment and then media segments, and decoders take frames from a queue wherever they come from. Symphonia's readers ask for bytes themselves, so piece by piece means a reader on a thread of its own over a source that waits; that this works for fragmented MP4 and WebM is to be shown in #2699.

## The steps

Each is a pull request; the numbers of the web platform tests for media and Web Audio, beside `dummy` and GStreamer, are taken before the first and after the last.

1. This page.
2. The backend and its choice at build time: reading and decoding of the five formats, the player (without a device), `canPlayType`, the limits.
3. The output device, with one process. A program that is linked to `libasound.so.2` does not start where the library is missing; this step either loads it at run time or says so where the system libraries are listed.
4. The sound of content processes. To be answered before it is built: how the clock learns on Windows what the pipe has taken (there is no `FIONREAD`); that content processes on Linux are refused `F_SETPIPE_SZ` and allowed `FIONREAD`; and that a stream ends with its process, not only with its pipe. Also open: with several processes, the first process's opaque response blocking refuses a FLAC file, or an MP3 without an ID3 tag, that a media element fetches from another site or from a `file:` page, because it does not know them by their bytes. This is so with every backend.
5. Web Audio: output and `decodeAudioData`.
6. The fuzz target and the figures.
