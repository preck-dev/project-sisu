<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# What the screen shows of an animation

The window counts the pictures that it takes from the engine. That count does not say how many of
them a person saw as new: a picture can show the old place of a box again. Use this tool for every
change that is meant to make movement smoother (issue #2258). It runs on Windows only and reads
each picture that the screen gets, with DXGI's desktop duplication.

1. Write the pages: `python etc/screen-reading/pages.py <folder>`
2. From a folder that may be written to, with the window on the screen and nothing else running:

       powershell -ExecutionPolicy Bypass -File read-screen.ps1 -Program <preck-shell.exe> -Page <folder>\moving.html -Label before-1 > before-1.log

3. Say what was seen: `python etc/screen-reading/summarise.py before-1.log`

**Pictures left out** (issue #2337): take `-Seconds 20`, and `moving.html`, `static.html` with
`-Scroll` (the wheel turns while the screen is read) or `onebox.html` (one box changes in every
frame). `summarise.py` says how often the screen got no picture in time, how often it got one with
nothing new, and how many whole seconds had neither. A gap is more than 1.5 pictures of the
screen's rate without a picture, and spoils each second in which one was due, also at the start and
the end of the reading. The log says the rate and how long the screen was read; for an older log
give `--hz` (60 without it). `missed=` counts the pictures that the reader itself did not get: a
gap can be one of them. It reads each picture a few later, from several textures in turns, so that
it waits less for the card; where it still misses more than one in twenty, `summarise.py` says so, and
its "new a second" is only the least that there was. The window's own count of what the screen showed
is in `preck-shell --stats` (issue #2497). Read another browser on the same machine too
before blaming ours: on a virtual machine with a virtual 60 Hz screen, another browser had no whole
second without a picture left out either. `python etc/screen-reading/test_summarise.py` tests the
counting.

The figure to compare is "new a second". Compare two programs built the same way, in turns (A, B,
B, A), and write down the computer, its screen's rate and its load beside the figures.

With `-Assistive` the window is read with UI Automation first, as a screen reader does. The engine
then keeps the page's accessibility tree. Say beside such figures that they were taken with it.
Without the switch, close screen readers and other programs that use UI Automation; the script
warns when one has read the window.
