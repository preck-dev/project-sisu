<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The media process on Windows (issue #2764)

Video is decoded in a process of its own ([the media page](454-media-process.md)). This page is about Windows: what the
launcher starts today, what Windows' own decoders do under each piece of the lockdown, the lockdowns for them (the one
for H.264 on the processor is built, [#2828](https://github.com/preck-dev/project-sisu/issues/2828); the other is
**proposed and not built**), and what is missing before the media process can be on by default.

## What the launcher starts

`ChildKind::Media` is started on Windows under the pieces that a content process has ([section 5.15 of the Windows
lockdown](../process-lockdown-windows.md#515-the-switch-945)), and **under the ban on new machine code in every build**:
it holds no engine, so it has no reason to make code. That is enough for a decoder that works on the processor and is
linked into the program (AV1 in Rust, [#2698](https://github.com/preck-dev/project-sisu/issues/2698)): it opens nothing,
makes no connection and starts nothing. `a_media_process_opens_nothing_makes_no_connection_and_starts_nothing`
(`preck/process/tests/windows_lockdown.rs`) tries each on a real child.

Nothing in the browser starts one on Windows yet (see [What is missing](#what-is-missing-before-it-can-be-on-by-default)),
and Windows' own decoders do not work under these pieces. They have [a lockdown of their own](#lockdowns-for-windows-decoders).

## The probe

[`2764-probe/`](2764-probe/) is a program of its own. The first process, which is not locked down, takes the compressed
pictures of a clip out of its file. A child, made by the three calls of the launcher, starts COM and Media Foundation,
asks for the decoders, makes one and decodes 30 pictures, on the processor and with the graphics card. Each row is one
child under one piece, or a set of them; a piece that is not a token is tried on the token `low`. Three orders:

- `after`: everything after the lockdown;
- `again`: one decoding before the lockdown, thrown away; then everything again with a new decoder;
- `before`: decoder and graphics device made before `enter`, decoding after it.

To run it: `2764-probe/run.ps1`, on a Windows machine with the repository; the program it builds runs alone
(`media-lockdown-probe.exe results.md h264=h264.mp4 av1=av1.mp4 vp9=vp9.mp4`).

### H.264 on GitHub's Windows Server 2022

The runner has no graphics card: the card columns show only where a device can be made.

| Pieces | processor, `after` | processor, `again` | processor, `before` | card, `after` | card, `again` | card, `before` |
|---|---|---|---|---|---|---|
| no lockdown | yes | yes | yes | card refused: 0x80004002 | card refused: 0x80004002 | card refused: 0x80004002 |
| token `low` | yes | yes | yes | card refused: 0x80004002 | card refused: 0x80004002 | card refused: 0x80004002 |
| token `restricted` | yes | yes | yes | card refused: 0x80004002 | card refused: 0x80004002 | card refused: 0x80004002 |
| token `lockdown` | no start: combase.dll not loaded: 0x80070005 | no decoder: 0x80070005 | no decoder: 0x80070005 | no start: combase.dll not loaded: 0x80070005 | no device: 0x887A0004 | no decoder: 0xC00D36B2 |
| `untrusted` | yes | yes | yes | no device: 0x8000FFFF | card refused: 0x80004002 | card refused: 0x80004002 |
| `job` | yes | yes | yes | card refused: 0x80004002 | card refused: 0x80004002 | card refused: 0x80004002 |
| `job`, `job-ui` | yes | yes | yes | card refused: 0x80004002 | card refused: 0x80004002 | card refused: 0x80004002 |
| `policies` | yes | yes | yes | card refused: 0x80004002 | card refused: 0x80004002 | card refused: 0x80004002 |
| `no-new-code` | yes | yes | yes | card refused: 0x80004002 | card refused: 0x80004002 | card refused: 0x80004002 |
| `no-win32k` | yes | yes | yes | no device: 0x8000FFFF | no device: 0x8000FFFF | no device: 0x8000FFFF |
| `microsoft-only` | yes | yes | yes | card refused: 0x80004002 | card refused: 0x80004002 | card refused: 0x80004002 |
| `system-fonts` | yes | yes | yes | card refused: 0x80004002 | card refused: 0x80004002 | card refused: 0x80004002 |
| `no-child` | yes | yes | yes | card refused: 0x80004002 | card refused: 0x80004002 | card refused: 0x80004002 |
| `strict-handles` | yes | yes | yes | card refused: 0x80004002 | card refused: 0x80004002 | card refused: 0x80004002 |
| `desktop` | yes | yes | yes | card refused: 0x80004002 | card refused: 0x80004002 | card refused: 0x80004002 |
| all of the content lockdown | no start: combase.dll not loaded: 0x80070005 | no decoder: 0x80070005 | no decoder: 0x80070005 | no start: combase.dll not loaded: 0x80070005 | no device: 0x8000FFFF | no device: 0x8000FFFF |
| all, and `microsoft-only` | no start: combase.dll not loaded: 0x80070005 | no decoder: 0x80070005 | no decoder: 0x80070005 | no start: combase.dll not loaded: 0x80070005 | no device: 0x8000FFFF | no device: 0x8000FFFF |
| all but `no-win32k` | no start: combase.dll not loaded: 0x80070005 | no decoder: 0x80070005 | no decoder: 0x80070005 | no start: combase.dll not loaded: 0x80070005 | no device: 0x887A0004 | no decoder: 0xC00D36B2 |
| all but `no-win32k`, token `restricted` | yes | yes | yes | card refused: 0x80004002 | card refused: 0x80004002 | card refused: 0x80004002 |
| all but `no-win32k`, token `low` | yes | yes | yes | card refused: 0x80004002 | card refused: 0x80004002 | card refused: 0x80004002 |
| all, token `low` | yes | yes | yes | no device: 0x8000FFFF | no device: 0x8000FFFF | no device: 0x8000FFFF |
| all but `no-win32k`, token `low`, and `microsoft-only`, `untrusted` | yes | yes | yes | no device: 0x8000FFFF | card refused: 0x80004002 | card refused: 0x80004002 |
| all but `no-win32k`, token `restricted`, `untrusted` | yes | yes | yes | no device: 0x8000FFFF | card refused: 0x80004002 | card refused: 0x80004002 |
| all, token `restricted` | yes | yes | yes | no device: 0x8000FFFF | no device: 0x8000FFFF | no device: 0x8000FFFF |
| all, token `restricted`, and `microsoft-only` | yes | yes | yes | no device: 0x8000FFFF | no device: 0x8000FFFF | no device: 0x8000FFFF |
| all but `no-win32k`, `appcontainer` | yes | yes | yes | card refused: 0x80004002 | card refused: 0x80004002 | card refused: 0x80004002 |
| all but `no-win32k`, `lpac` | no start: COM: 0x80070005 | no start: COM: 0x80070005 | no start: COM: 0x80070005 | no start: COM: 0x80070005 | no start: COM: 0x80070005 | no start: COM: 0x80070005 |
| all, `appcontainer` | yes | yes | yes | no device: 0x8000FFFF | no device: 0x8000FFFF | no device: 0x8000FFFF |

"All of the content lockdown" is the token `lockdown`, `untrusted`, the job with its window limits, the policies, the ban
on new code, `no-win32k`, system fonts only, no child process, strict handle checks and a desktop of its own.

AV1 and VP9: the runner lists no decoder for either (`MF_E_TOPO_CODEC_NOT_FOUND`, 0xC00D5212, in every row, also with no
lockdown). They come as extensions from the Store; the rows for them are from the Windows 11 machine below.

### What the table says

1. **On the processor, H.264 is stopped by one piece only: the token `lockdown`.** With it the library of COM cannot be
   loaded, and a process that had loaded it cannot make a decoder (access denied, 0x80070005), also where the first
   decoder was made before `enter`. The child's process has the `lockdown` token from its start; only its first thread
   has the starting token.
2. **Every other piece of the content lockdown can stay, all at once**, with the token `restricted` or `low` in its
   place: also `untrusted`, `no-win32k`, `microsoft-only` and the ban on new machine code.
3. **A graphics device is not made after the lockdown under `no-win32k` or under `untrusted`**, on a machine without a
   card.

### H.264, AV1 and VP9 on Windows 11 with a graphics card

The same program, built by the same job, on a virtual machine with a GTX 1070 and a virtual screen. "Card: yes" means
that 30 pictures came out and the first one was in the card's memory; how busy the card's video engine was is not
measured. H.264 on the processor gave the same answers as on the server. AV1 and VP9 answered alike, on the processor
and with the card.

| Pieces | H.264, processor | H.264, card | AV1 and VP9 |
|---|---|---|---|
| no lockdown | yes | yes | yes |
| token `low` or `restricted`; the same with all but `no-win32k` | yes | yes | no: no decoder (0x80070005) |
| one of `job`, `job-ui`, `policies`, `no-new-code`, `microsoft-only`, `system-fonts`, `no-child`, `strict-handles`, `desktop`, on the token `low` | yes | yes | no, as under `low` alone |
| `untrusted` | yes | `again` and `before` only | no |
| `no-win32k` | yes | no device | no |
| all, token `low` or `restricted` | yes | no device | no: none listed |
| all but `no-win32k`, `appcontainer` | **yes** | **yes** | **yes** |
| all, `appcontainer` | yes | no device | no: none listed |
| token `lockdown`, alone or with the rest | no | no | no |
| `lpac` | no | no | no |

### The AppContainer

The two tokens under which the decoder works still let a process make connections ([5.1 of the Windows
lockdown](../process-lockdown-windows.md#51-the-tokens)). So an AppContainer with no capability was tried as the token,
with a registered profile, and the program readable by every AppContainer:

- **The plain AppContainer** decodes H.264 on the processor in all three orders, with every other piece, `no-win32k`
  too. With a card, and for AV1 and VP9, it decodes only without `no-win32k`. `untrusted` is not among them: Windows
  sets an AppContainer's integrity level.
- **The less privileged one** (`lpac`) does not get as far as COM (access denied, 0x80070005). That row had **no
  capability** (the lockdown passed none then), so the refusal says nothing about an LPAC that has capabilities
  ([tried later](2850-graphics-card-video.md#the-two-tokens-that-were-not-measured)).

## Lockdowns for Windows' decoders

Proposed in [#2764](https://github.com/preck-dev/project-sisu/issues/2764). An AppContainer
without `no-win32k` is the only row that decoded all three codecs, on the processor and on the card, and it leaves much of
the kernel within reach. So it is not the default: each codec gets the strictest process that decodes it, and each row
below is a **kind of process of its own**.

| What is decoded | Process | Default |
|---|---|---|
| AV1 | our Rust decoder ([#2698](https://github.com/preck-dev/project-sisu/issues/2698)) in the media process that the launcher starts today: token `lockdown`, every piece of the content lockdown, `no-new-code` | yes |
| H.264, on the processor | Windows' decoder; the row "all, `appcontainer`": token `appcontainer` with `profile`, no capability, one container for each process; `job`, `job-ui`, `policies`, `no-new-code`, `no-win32k`, `system-fonts`, `no-child`, `strict-handles`, `desktop` (`SystemDecoderLockdown` in `preck-process`) | yes |
| the card; VP9 and AV1 by Windows' decoders | without `no-win32k`: for H.264 on the card an `lpac`; VP9 and AV1 need the plain `appcontainer` ([measured](2850-graphics-card-video.md)) | **no: off**, never started in a published build ([#2850](https://github.com/preck-dev/project-sisu/issues/2850)) |

One container for each process, because two processes in one AppContainer have the same identity.

### What it costs

Both AppContainer kinds, against a content process's lockdown:

- **They are looser.** In the measurement of [5.1](../process-lockdown-windows.md#51-the-tokens) an AppContainer read a
  file of Windows and the user's registry, loaded libraries, and could listen on a port. It reads what every AppContainer
  may read. The registry is the one to weigh: a fault in a decoder could read what the user's programs keep there.
- Its connection to a port of the same computer got no answer: it timed out. A connection to another computer was
  refused by Windows (10013) in the test of the decoder's lockdown
  ([tried in the probe too](2850-graphics-card-video.md#what-each-stops)).
- **The program must be readable by every AppContainer.** A folder under `Program Files` is; one that the user unpacked
  somewhere may not be, and then the process does not start. It must not be started with a looser token instead.
- **A profile** is an entry in the user's registry and a folder, made for each process and deleted with it. The process
  **may write in that folder and in a registry key of its own**, as Windows gives every AppContainer with a profile: a
  fault in a decoder could fill the disk there, or leave data. Where the first process ends without letting go of the
  child (a crash), the profile and what was written in it stay until the next start of such a process, which removes
  the profiles of first processes that no longer run. A profile whose number has since gone to another running program
  stays until that one has ended. **Deleting a profile follows no link in its folder:** in a test, a junction there to a
  folder outside leaves that folder's file, when the profile is deleted with the process, when a later start removes a
  left one, and when one of the same name is made again. The process can set a junction inside its own folder, and in
  the test Windows refuses it one to the user's folder.

The kind that is off reaches more, because it has no `no-win32k`:

- **every call into the window system's part of the kernel**;
- with the card, **the card's driver**: its user-mode part is loaded into the process, and the process can call the
  graphics kernel and the vendor's kernel driver;
- **the user's registry**, and what every AppContainer may read, as above.

That is about what a browser's graphics process has, not what a page's process has.

### What is built (#2828)

`SystemDecoderLockdown`, the second row, for a child of the kind `Media`. The launcher is given it; the child needs
nothing, the lockdown that it takes by itself knows these pieces when the first process names them. Nothing in the
browser starts such a process yet.

- The job lets it commit 1 GiB at most, which the first process and the child ask Windows about like every other piece,
  and the first process is told to hold it to 256 threads. **That limit does not count shared memory**: in the test the
  process makes and maps a section of 1.5 GiB that the page file backs (`CreateFileMapping`).
- The decoders themselves are the crate `servo-media-mf` (`components/media/decoders/mf`): H.264 and AAC, made only in a
  process in an AppContainer. Its test starts itself as a child under this lockdown and decodes two clips there. COM
  is taken from `combase.dll`: a program that imports `ole32.dll` does not start under `no-win32k` (`0xC0000142`).
  servoshell and preck-shell load `ole32.dll` late already; `mfplat.dll` is not on their list, which the change that
  links the crate into them has to look at.
- `the_decoders_process_opens_nothing_makes_no_connection_and_starts_nothing`
  (`preck/process/tests/windows_lockdown.rs`) tries on a real child: the user's files, a connection to this computer
  and one to another (refused by Windows, and not merely unanswered), a program, more memory than the limit, and the
  library of the window system. It also writes a file in the container's own folder and a value in its registry key:
  both work.

**The rows that this page had not tried** are in part measured in [the graphics card for video](2850-graphics-card-video.md):
`lpac` with capabilities decodes H.264, and the AppContainer on the restricted token did not start. `microsoft-only`
with the card was tried only in the plain AppContainer. What is still open before the kind for the card is switched on
is [listed there](2850-graphics-card-video.md#before-it-is-switched-on).

## What is missing before it can be on by default

"On by default" is `media_process_enabled` in a published build.

**On both systems**

1. The media process is started only with several processes and `--sandbox`, and a published build has neither. Either
   `--sandbox` becomes the default, which waits for the audit ([#1595](https://github.com/preck-dev/project-sisu/issues/1595)),
   or the media process is started without it, which is a change to [section 8.3 of the media page](454-media-process.md).
2. A published build has no media library. Video in it needs the decoder in Rust ([#2698](https://github.com/preck-dev/project-sisu/issues/2698))
   and the sound ([#2697](https://github.com/preck-dev/project-sisu/issues/2697)) to run in the media process, over the
   protocol that it has.
3. `decodeAudioData`, `AudioContext` and `MediaElementAudioSourceNode` are the dummy backend's in a locked-down content
   process ([#460](https://github.com/preck-dev/project-sisu/issues/460), step 3).

**Linux**

4. What [the media page lists under the sound](454-media-process.md#what-was-built-for-the-sound-460): the offset between
   picture and sound and a check by ear; pause and resume; the release measurement, the 140 media tests, the pixel check
   and the idle measurement; the system calls measured with `strace`.
5. What `--sandbox` needs to be the default ([#700](https://github.com/preck-dev/project-sisu/issues/700)).

**Windows**

6. The first process does not make what a media process is started with: `media_process_setup` (`components/servo/servo.rs`)
   answers only on Linux, and so does the lockdown that the constellation picks for it
   (`components/constellation/media_processes.rs`).
7. The sound: the pipe to the first process, and the thread that plays it (`preck/media/src/sound.rs`,
   `MediaLockdown`), are Linux only.
8. The strict process has no limit on its memory and no count of its threads: on Linux it has both. The one for
   Windows' decoder has both.
9. A test of the whole path, and the smoke test under the lockdown with a clip.
10. For H.264 by Windows' decoder: the player that uses the decoders, and starting the AppContainer kind above. The
    card, VP9 and AV1 by Windows are not needed for it ([#2850](https://github.com/preck-dev/project-sisu/issues/2850)).
11. For the same: **shared memory is not held by the 1 GiB** (measured, above). Something else has to hold it, or that
    is accepted in writing.

## The audit

The media process is a line of its own in the audit ([#1595](https://github.com/preck-dev/project-sisu/issues/1595)), on
each system: its lockdown, what it is sent and what it sends, gone through by somebody who did not write them. A lockdown
for Windows' decoders is a further one for each kind: it allows more than a content process's.
