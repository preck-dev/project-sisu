<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# A seek before the length is known (issue #1488)

## What the specification says

The [seek algorithm](https://html.spec.whatwg.org/multipage/#dom-media-seek):

- Before the metadata (`HAVE_NOTHING`), setting `currentTime` sets the default playback start position, and the element goes there once it has the metadata.
- After that, the new position is moved into one of the `seekable` ranges. If there is no range, the seek ends and nothing happens. Which ranges there are is left to the browser.
- A resource whose length is not known has the `duration` Infinity.

## What Chrome and Firefox do

Measured on Linux with Chromium 156 and Firefox 162, headless, against a local server with range requests: a WebM video of 20 seconds that names no length, sent whole and with its last 40 per cent 8 seconds late, and a seek to 8 seconds, once on `loadedmetadata` and once while it plays.

| | Chromium | Firefox |
| --- | --- | --- |
| `duration` before the end has arrived | Infinity | the end of what has arrived, and it grows |
| `seekable` then | from 0 to Infinity | from 0 to that `duration` |
| The seek | kept and carried out | kept and carried out |

A WebM that names its length in the header, and an Ogg video, have their length at `loadedmetadata` in both, also when the end is late.

## Here

The length is unknown (`duration` Infinity) in two cases:

- For a moment, when the engine has the tracks before it has the length: on a busy computer. If the server answers range requests, `seekable` then runs from 0 to Infinity, as in Chromium, so the seek is kept and carried out. `TimeRanges.end()` can therefore answer Infinity. No server can make this moment last, so a unit test holds the rule (`seekable_range`).
- For good, for a live stream. A server without range requests leaves only the buffered ranges, as before.

With the media process (`media_process_enabled`) the ranges come from it at most every 250 ms. The content process therefore sets `seekable` from the metadata itself, so that a seek on `loadedmetadata` is not dropped.

A WebM that names no length is different here: the length is the end of what has arrived and grows, as in Firefox.

A paused element of unknown length gives its player up like any other when others need it.

## A WebM without an index (issue #1745)

A WebM without an index (`Cues`, as what a browser records) cannot be sought by the GStreamer demuxer as we feed it, whether its length is known or not. The demuxer answers that it can, and GstPlay makes a fatal error of the seek that fails. So the player reads the start of the file (`webm_index.rs`): if the first `Cluster` comes and no index was there or named, then

- `seekable` is empty, and a seek leaves the video where it is, as the seek algorithm says;
- the player is not told to seek, nor to change its rate, which is a seek too: `playbackRate` takes the new value and the video plays at the usual speed;
- a player that stopped elsewhere than at the start or the end is not given up, as a new one could not go there;
- playing it again after its end, by `play()` or `loop`, takes a new player, which fetches the file anew (an element that feeds an `AudioContext` cannot, and is left as before);
- a fetch that was broken off because the player had enough goes on from the first byte that the player has not taken, not by a seek.
