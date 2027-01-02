<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The graphics card for video on Windows (issue #2850)

Decoding on the card needs a lockdown that leaves the window system and the card's driver open. This page says which such
lockdown is the narrowest that works, what the card gains, and what is decided. It goes on from
[the media process on Windows](2764-media-process-windows.md), and the probe is the same program.

## Decision

**The kind for the card stays off. No published build starts it.** Nothing in the browser can start it today.

When it is built, it is this:

| | |
|---|---|
| Token | a less privileged AppContainer (`lpac`) with two capabilities, `lpacCom` and `registryRead`; not the plain AppContainer |
| Other pieces | every piece of the content lockdown except `untrusted` and `no-win32k`. Not `microsoft-only`: it was not tried with the LPAC |
| What it decodes | H.264, on the card |
| VP9 and AV1 by Windows' decoders | not in this kind: none is listed there. They need the plain AppContainer, which is looser; not built |

Reasons:

- **The card gains much** in processor time: for H.264 at 4K60, 0.4 s instead of 21.6 s for 10 seconds of video. There
  the processor was also late for 10 and 5 of 600 pictures, the card for none ([below](#what-the-card-gains)). So the
  kind is worth building.
- **It gains that only while the picture stays on the card.** The browser has no path that shows such a picture. Copied
  back the simple way, 4K60 is late again. That path comes first.
- **The less privileged container was refused what was tried of the network**: one TCP connection to this computer,
  one to another and one TCP listen. The plain one could still listen. UDP was not tried, and neither was what `lpacCom`
  opens (COM servers outside the process). Both read a file of Windows and a key of the user's registry.
- It still reaches the window system's part of the kernel and the card's driver.

### Before it is switched on

The table above names the candidate. It is not ready to be switched on: each of these is a condition.

- **The path that keeps the picture on the card** and shows it from there.
- **A test of the crate that sees the capabilities reach `CreateProcessW`.** None does today.
- **`check()` asks Windows for the less privileged container and for its capabilities**, and refuses a child that has
  another one, one capability more or one fewer. Today it asks only whether the child is in an AppContainer, so it would
  take the plain one for an `lpac` kind.
- **The table of [what each stops](#what-each-stops) is run on Windows 11 and on the oldest Windows 10 that the browser
  supports.** It is from Windows Server 2022 only.
- **What `lpacCom` opens is listed**, that is which COM servers outside the process the container can start or reach,
  with a test that each dangerous one is refused. These servers run with rights of their own, so the container reaches
  as far as they let it. This is the most important condition.
- **UDP is tried**: a datagram sent to another computer, and a port bound.
- **The pace is measured in the LPAC**, not only in the plain AppContainer.
- **`microsoft-only` is either tried in the LPAC** with the card and added, or stays left out by decision.
- **What the kind needs of its own**, as the decoder's lockdown for the processor has it
  ([what is built](2764-media-process-windows.md#what-is-built-2828)): refusal tests of this lockdown on a real child and
  a limit on its memory. And [the audit](2764-media-process-windows.md#the-audit).

## The two tokens that were not measured

The same orders and rows as in [the probe of #2764](2764-media-process-windows.md#the-probe), on Windows 11 with a
GTX 1070 (a virtual machine with a virtual screen). "All but `no-win32k`" is `job`, `job-ui`, `policies`, `no-new-code`,
`system-fonts`, `no-child`, `strict-handles` and `desktop`. "Yes" means 30 pictures; in the card columns the first one was
in the card's memory. The three orders agree in every AppContainer row.

| Token, with all but `no-win32k` | H.264, processor | H.264, card | AV1 and VP9 |
|---|---|---|---|
| `appcontainer` | yes | yes | yes |
| `appcontainer`, and `microsoft-only` | yes | yes | yes |
| `appcontainer` on the restricted token | no: the process does not start | no | no |
| `lpac`, no capability | no: COM refused (0x80070005) | no | no |
| `lpac`, `lpac-com` | no: `MFStartup` fails (0x80004001) | no | no |
| `lpac`, `lpac-media`; or `registry-read` | no: COM refused | no | no |
| `lpac`, `lpac-com`, `lpac-media` | no: `MFStartup` fails | no | no |
| **`lpac`, `lpac-com`, `registry-read`** | **yes** | **yes** | no: none listed (0xC00D5212) |
| `lpac`, `lpac-com`, `lpac-media`, `registry-read` | yes | yes | no: none listed |
| `lpac` with the three capabilities, and `no-win32k` | yes | no device | no: none listed |

- **The fewest capabilities for H.264 are `lpacCom` and `registryRead`.** `lpacMedia` adds nothing here.
- **The AppContainer on the restricted token did not start** (access denied, 0xC0000022). That row is from Windows Server
  2022: the program as it is now was not run with it on Windows 11. The restricted token is the one of the piece
  `restricted`, handed to `CreateProcessAsUserW` with the container. A temporary token for the first thread, as `lockdown`
  has, was tried and did not make it start on the Server either (whether the thread could act under it was not checked);
  on Windows 11 Windows refused to put that token on the thread. Another restricted token, or building the token as
  Chromium does, was not tried.
- **`microsoft-only` did not stop this card's driver** in the plain AppContainer. Only this card and this driver were
  tried, and not in an LPAC.
- Why no AV1 or VP9 decoder is listed in an LPAC was not looked into. Both come as extensions from the Store.

### What each stops

Tried in the child after `enter`, with the libraries of the network and the registry loaded before. On GitHub's Windows
Server 2022, as the runner's administrator account; not on Windows 11.

| Token, with all but `no-win32k` | a file of Windows | a file of the user's | the user's registry | write in the user's folder | connect, this computer | connect, another | listen | start a program | first process's memory |
|---|---|---|---|---|---|---|---|---|---|
| none (no lockdown) | reads | reads | reads | writes | yes | yes | yes | yes | reads |
| `restricted` | reads | refused | reads | refused | **yes** | **yes** | **yes** | refused | refused |
| `appcontainer` | reads | refused | reads | refused | no answer | refused | **yes** | refused | refused |
| `lpac`, `lpac-com`, `registry-read` | reads | refused | reads | refused | refused | refused | refused | refused | refused |
| the same and `lpac-media` | reads | refused | reads | refused | refused | refused | refused | refused | refused |

The user's registry is the one key `HKEY_CURRENT_USER\Environment`. That the LPAC reads it is the price of
`registryRead`, without which nothing decodes.

## What the card gains

A clip of 10 seconds is decoded at its own pace: a picture is due every 1/30 or 1/60 second, and decoded at most four
pictures ahead. A picture is late if it is ready after it is due. Every row ran in an `appcontainer` with all but
`no-win32k`, which VP9 and AV1 need. **The pace was not run in the LPAC.**

**This is decoding only.** No player, no sound, no colour conversion, nothing drawn. "Card" waits until the card has
finished each picture and leaves it there. "Copied back" reads each picture into ordinary memory, one at a time, as plainly
as it can be done; a better readback would do better. The machine is a virtual machine with 4 processor cores, a GTX 1070
and a virtual screen; a desktop computer will give other figures.

Processor time of the decoding process in seconds (the mean of two runs), and late pictures (each of the two runs), of
300 pictures at 30 a second and 600 at 60:

| Clip | processor time: processor | card | copied back | late: processor | card | copied back |
|---|---|---|---|---|---|---|
| H.264 1080p30 | 3.3 | 0.3 | 0.7 | 0, 0 | 0, 0 | 0, 0 |
| H.264 1080p60 | 5.7 | 0.4 | 1.6 | 0, 0 | 0, 0 | 0, 0 |
| H.264 4K30 | 12.3 | 0.5 | 3.3 | 0, 0 | 0, 0 | 2, 0 |
| H.264 4K60 | 21.6 | 0.4 | 5.6 | 10, 5 | 0, 0 | 25, 455 |
| VP9 1080p30 | 4.0 | 0.8 | 1.0 | 0, 0 | 0, 0 | 0, 0 |
| VP9 1080p60 | 6.8 | 1.3 | 1.5 | 0, 0 | 0, 0 | 0, 0 |
| VP9 4K30 | 14.7 | 2.4 | 2.7 | 0, 0 | 0, 0 | 0, 0 |
| VP9 4K60 | 22.9 | 3.5 | 5.7 | 218, 157 | 0, 0 | 589, 592 |
| AV1 1080p30 | 2.7 | 2.1 | 2.4 | 0, 0 | 0, 0 | 0, 0 |
| AV1 1080p60 | 4.4 | 2.6 | 4.7 | 0, 0 | 0, 0 | 0, 0 |
| AV1 4K30 | 7.6 | 5.8 | 7.8 | 0, 0 | 0, 0 | 0, 0 |
| AV1 4K60 | 14.3 | 11.7 | 14.3 | 0, 0 | 2, 0 | 594, 595 |

- **H.264 and VP9 are decoded by the card**: its video decoder was 5 to 38 % busy on average.
- **This card has no AV1 decoder** (it stayed at 0 %). The "card" columns for AV1 are Windows' decoder on the processor
  with a device beside it: no gain to count.
- Processor time is the process's own. The work of the driver outside it is not in the figure.

The clips are made with `ffmpeg`: its moving test pattern with noise, H.264 (High) by libx264, VP9 by libvpx, AV1 by
SVT-AV1, at 6, 9, 20 and 35 Mbit/s for 1080p30, 1080p60, 4K30 and 4K60. Real video may decode faster or slower.

**An earlier run of the same program is left out of the table.** Something else used the machine in it: the processors
were busy for up to 110 s more than the probe's own time in a run, against at most 5 s in the run above. In it the card
columns "left there" were late in six rows, each in one of its two runs (H.264 4K60: 261; VP9 1080p30: 73; VP9 1080p60:
31; VP9 4K30: 2; VP9 4K60: 2; AV1 4K60: 1), so a loaded computer can make the card late too.

## Running it

`2764-probe/run.ps1` builds the probe and writes the rows and the reach table. The measurement needs a machine with a card
and clips of one's own:

```
media-lockdown-probe.exe results.md h264=h264.mp4 av1=av1.mp4 vp9=vp9.mp4
media-lockdown-probe.exe --reach reach.md
media-lockdown-probe.exe --pace pace.md h264-4k60,60=clip.mp4
```
