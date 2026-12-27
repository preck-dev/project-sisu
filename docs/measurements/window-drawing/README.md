<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The window as the processor and as `wgpu` draw it

The browser window is drawn by `wgpu` (on a graphics card, or on the system's stand-in adapter
with `ICED_BACKEND=wgpu`) or by the processor (`--software`). `compare.ps1` puts the two side by
side on Windows (issue #1615): tabs, menus, a panel, the four pages with the sidebar and a page
with text, at the text sizes 100, 150 and 200 per cent. Of each it takes a picture from the
screen and reads the tree through UI Automation; `tables.py` writes what differs.

Run it as a job (`docs/checks.md`, "Jobs by hand"), with `system` `windows`.

What it does not cover: a real graphics card, and the scale of the display (the text size scales
the window by the same factor, but Windows stays at 96 dots per inch).

## Result, 25 December 2026

Windows on GitHub's runner, stand-in adapter, `dev` at `4e9871746206`, run 51811045384. All 30
pairs were read.

- **Screen reader tree:** the same, line for line, in all 30.
- **Pictures:** no difference a person would see. All 30 pairs were looked at side by side, with a
  magnified cut of the place where each differs most. What differs is the smoothing at the edges of
  letters, icons, rounded corners and focus rings. Text is equally sharp in both.

Differences are of a colour's value, out of 255. "Pixels" counts every pixel that differs at all.

| scene | pixels at 100 / 150 / 200 % | by more than 32 | largest |
|---|---|---|---|
| page with text | 2243 / 6070 / 7008 | 0 / 0 / 0 | 13 / 8 / 9 |
| tabs | 2675 / 8977 / 7662 | 12 / 8 / 9 | 55 / 45 / 36 |
| main menu | 2786 / 9452 / 8167 | 8 / 16 / 0 | 37 / 53 / 27 |
| a tab's menu | 1892 / 5682 / 6241 | 8 / 198 / 0 | 37 / 60 / 27 |
| site panel | 5962 / 12181 / 14403 | 48 / 6 / 19 | 43 / 56 / 58 |
| new tab | 1965 / 5527 / 6393 | 0 / 0 / 9 | 32 / 30 / 36 |
| Settings | 9978 / 19446 / 23097 | 16 / 10 / 4 | 45 / 41 / 38 |
| Bookmarks | 4416 / 11571 / 11470 | 0 / 10 / 9 | 32 / 41 / 36 |
| History | 3662 / 10390 / 9867 | 0 / 10 / 9 | 32 / 41 / 36 |
| Downloads | 3752 / 9862 / 10172 | 0 / 8 / 0 | 18 / 41 / 9 |

A second picture of the same window, taken 0.8 seconds later, was identical for each drawer in
every scene but the new tab (18, 52 and 68 pixels, the same number for both drawers).
