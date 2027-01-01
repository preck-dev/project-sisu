<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Pictures of hidden pages (issue #2531)

A decoded picture takes four bytes for each pixel. A tab that nobody sees does not need them.

## When

A page whose `WebView` is hidden (another tab is shown, or the window is minimised) for
`image_hidden_release_delay_ms`, 30 seconds by default, gives its pictures back. Each frame of the
page does so, in whichever process it is. A picture that arrives later, while the page is still
hidden, is given back as soon as it is loaded. Little memory on the computer is no second trigger:
the engine has no sign of it yet.

## What goes, and what stays

- The decoded pixels go: in the image cache of the page, and in painting, where a picture of an
  eighth of the width and height takes their place under the same key (1/64 of the memory).
- The encoded bytes stay, in the image cache of the page, until the page goes. The HTTP cache may
  drop its copy, and nothing is asked of the network. They are kept only for pictures that may be
  given back, so a page that is shown holds them too.
- These stay decoded: pictures of less than 64 KiB, pictures whose source is larger than half of
  the pixels, animated pictures (painting holds all their frames, and the animation goes on from
  where it is), rasterised SVG pictures, and pictures that script made (canvas, `ImageBitmap`).

## What a script sees

Nothing. `complete`, `naturalWidth`, the layout and `decode()` do not depend on the pixels. A
script that reads them, for example by drawing the picture into a canvas, has them decoded again
on its own thread, and they stay until the page is hidden again.

## Going back

Painting shows the page at once, with the small pictures stretched: soft, not blank. Each picture
is decoded on the threads for decoding and replaced when it is ready. For a screenshot all are
decoded before the page says that it is ready. A `border-image` may be cut in the wrong places for
the time of the decoding.

Printing and small views of a page do not read the pictures of a hidden page. Whoever adds one has
to show the page or call `restore_pictures_now` for a shown one.

## Processes and private windows

No message is new: painting is told with `UpdateImage`, which a content process may send for its
own images. Everything is in memory and goes with the page, so a private window leaves nothing
behind.
