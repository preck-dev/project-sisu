<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Scroll bars of pages and of boxes within them

- **Status:** design (issue #2847). Nothing of it is built.
- **Builds on:** [the wheel without script](../wheel-without-script.md), [values without a new display list](../animated-properties.md), [the palette](palette.md).

## The proposal in short

1. **The page gets a bar that lies over it,** at the right edge, and one at the lower edge if it is too wide. No site's layout changes.
2. **The page's bar is always there,** thin at rest, so that one sees how long the page is. It gets wider under the pointer and can be dragged.
3. **`Paint` draws and moves it,** in the browser's first process. It follows the wheel and the pointer while the page's script is busy.
4. **A page is told nothing of it.** How the bar looks never reaches a content process.
5. **Boxes come after the page, and after `scrollbar-width`:** many sites hide the browser's bar in a box and draw their own. Without that they would show two.

![A browser window whose page has a bar at its right edge, wide and dark because it is held, on a pale track. A box in the page has a thin bar at its right and lower edge. Below, six enlarged views of the bar: at rest, with the pointer on it, held, at rest on a dark page, at rest on a grey as dark as the thumb, and in high contrast.](scroll-bars/scroll-bars.png)

1. The thumb of the page, held. 2. The track, seen only while the pointer is on the bar or holds it. 3. A box with the pointer in it: both its bars are thin until the pointer is on one of them. The six views below are four times as large.

## What the others do

Read in the source of Chromium and Firefox on 2 January 2027; only the widths marked "measured" were seen in a running browser (Chromium 156, Linux, without a window). Edge and Brave are built on Chromium. Edge's own settings are from a guide and not tried; Brave was not looked at separately.

| | Chromium (Chrome, Brave, Edge) | Firefox |
| --- | --- | --- |
| Place | Beside the page, on Windows and Linux. A kind that lies over it exists and is off [1] | Windows 11: over the page if Windows hides scroll bars by itself ("Always show scrollbars" off), else beside it. Windows 10: beside it. Linux: over it [5][6] |
| When shown | Always. The kind over the page fades after 0.75 s, in 0.1 s. Edge has a setting, "Always show scrollbars", on by default [2][9] | The kind over the page: when scrolled or when the pointer moves. It fades after 2.5 s in 0.35 s (Windows), after 1 s in 0.4 s (Linux) [5][6] |
| Width, logical pixels | 15, the thumb 9 (measured: 15 for the page and for a box) [3] | Windows: 17 or the system's size. Over the page: 12, the thumb 2 at rest and 6 under the pointer [7] |
| 125 to 200 % | Scaled and rounded to whole pixels; 15 CSS pixels at 125, 150 and 200 % (measured) | Scaled the same way |
| Press on the track | One screen towards the pointer, again after 0.25 s while held. With Shift, and on Linux with the middle button, to that place [4] | One screen too, with Shift to that place. On Linux also with the middle button, and GTK's setting decides what a plain press does [6][8] |
| Pointer leaves the bar while dragging | The drag goes on. Windows: farther aside than 8 times the bar's width, the page goes back to where the drag began, until the pointer returns. Linux: never [4] | The same with 6 times the thumb's width on Windows, never on Linux [8] |
| Page gets longer while dragging | The page does not jump [4] | Not looked at |
| Keyboard | The bar never has it; the page's keys move it | The same |
| High contrast | The system's colours | The system's colours, with a line round the parts [7] |

## How ours looks and behaves

**Sizes** in logical pixels; on the screen they are rounded to whole pixels.

| | 100 % | 125 % | 150 % | 175 % | 200 % |
| --- | ---: | ---: | ---: | ---: | ---: |
| The zone that takes the press | 14 | 18 | 21 | 25 | 28 |
| Thumb at rest | 4 | 5 | 6 | 7 | 8 |
| Thumb under the pointer and held | 8 | 10 | 12 | 14 | 16 |
| From the thumb to the edge | 3 | 4 | 5 | 5 | 6 |
| Shortest thumb | 32 | 40 | 48 | 56 | 64 |
| Light line round the thumb | 1 | 1 | 2 | 2 | 2 |

- **SB1. Where there is something to scroll, and only there.** A page that fits has no bar, nor has one that forbids the person to scroll (`overflow: hidden`). None while a page fills the whole screen with one of its parts.
- **SB2. The page's bar is always shown.** The bars of a box are shown while the pointer is in the box and while it scrolls, and fade one second later. They would otherwise cover text all over a page.
- **SB3. Colours without asking the page.** The thumb is an opaque grey, `#767676`, with a white line round it; held it is `#5e5e5e`. The grey has 4.5 to 1 against white and 4.6 against black, and the line 4.5 against the grey, so the bar can be seen on every page (WCAG asks for 3 to 1). The track is `#808080`, 20 % opaque.
- **SB4. The thumb stays under the pointer** from the press to the release, wherever the pointer goes, also outside the window. On Windows the page goes back to where the drag began while the pointer is more than 120 pixels beside the bar, as people there are used to; on Linux never.
- **SB5. A page that changes its length during a drag does not jump.** The drag goes on from where page and pointer are at that moment.
- **SB6. A press on the track** glides as far as the Page Down key towards the pointer; held, it goes on after 0.25 s until the thumb is under the pointer. With Shift the thumb comes to the pointer at once and can be dragged on.
- **SB7. The wheel and the keys work as before,** also with the pointer on the bar. The bar is never reached with the Tab key.
- **SB8. Right to left:** the page's bar stays at the right; a box whose text runs from right to left has it at the left. Two bars leave the corner free.
- **SB9. Zoom.** The page's bar keeps its size when the page is zoomed. The bars of a box grow and shrink with the page: its process knows only the product of zoom and screen scale.
- **SB10. The system's wishes.** In a contrast theme the thumb has the theme's text colour on a track of its window colour, always wide. With Windows' "Always show scrollbars" on, all bars are always shown, and wide. Without animations nothing fades or grows.
- **SB11. A finger** scrolls the page as before and goes through the bar to the page. Dragging the bar by finger is not planned yet.

At the edge of a window that is not maximised, the outermost 4 pixels resize the window. 10 of the 14 are left for the bar, among them 7 of the thumb's 8. In a maximised window the zone reaches the edge of the screen.

## What a page can notice

- **The zone takes the mouse from the page,** 14 pixels at the edge, also where the page has a button there. A page is told that the pointer left, and gets no press. A bar beside the page does the same to sites in other browsers, except that there nothing of the page lies under it.
- A button that was pressed on the page stays the page's: while it is held, the zone does nothing.
- **The zone is the same for everybody,** in high contrast and with "Always show" too. Otherwise a page could find out the setting by watching where the pointer disappears.
- `innerWidth` and `clientWidth` stay equal, and media queries stay as they are. That says which browser it is, which a page knows anyway, and nothing about the person.
- **The look is no preference that content processes get.** They are given the groups in `CONTENT_PROCESS_PREFIXES` (`components/config/prefs.rs`), `layout_` among them, so the switch is named `gfx_scroll_bars_enabled`, and the colours go from the window to `Paint` only. `prefers-contrast` keeps its fixed answer.
- As in every browser, a page sees from its scroll positions that somebody jumps or drags.

## Who draws it

**The bar of the page: `Paint`, in its own list.** `Painter::send_root_pipeline_display_list_in_transaction` already puts each page into a list of `Paint`'s own. The bar comes there after the page, outside the frame that zooms with two fingers.

- **Its place is a bound transform, its colours are bound colours.** So scrolling, the pointer on it and fading need a new frame but no new scene. The thumb is in the list twice, thin and wide, and one of the two is transparent.
- **Only a new length of the thumb needs a new scene.** It comes with the page's new list, so the two go in one transaction, as with a changed scale in `install_display_list` today.
- **The place is computed from the scroll range of this moment,** so the thumb ends exactly at the end of the track even if its length is a little old.
- It lies in a stacking context with `IS_SCROLLBAR_CONTAINER`. WebRender then keeps it in tiles of its own, and the page's are not drawn again for it. Processor and graphics card take the same list.
- **To watch for:** today bound values go out only when one has changed. Each transaction that sets a scroll offset must carry the bar's place too, or the thumb lags behind the page.

**The pointer: `Paint`, before the hit test.** `WebViewRenderer::notify_input_event` asks first whether the pointer is in the zone or a drag is on. If so, the event does not go to script. Of many moves between two pictures, only the last counts. The new offset takes the way of a wheel that waits for nobody: it ends glides, and it is reported to layout.

**The bars of boxes and frames: layout says where, `Paint` says how.** Only layout knows what lies over a box. It puts both thumbs, the track and a hit-test item into the page's list, directly after the last thing that is painted inside the box, with bindings that `Paint` fills. So colours, place and fading stay in the first process. The hit-test item says "bar of this scroll node" in two free bits of its tag.

- It is the same list in a process of its own, and no new message is needed.
- A process that lies about its bars can only scroll its own page.
- Bars take their numbers from the 1,024 bindings that a list may have. When those are used up, a box has no bar.

**Off in the engine, on in the window.** Web platform tests and the smoke tests compare pictures and must not change.

**An open risk: the background in a long page.** While a page changes, layout lists only some viewports around the visible one. A drag jumps farther than that, and shows the background until the next list. Step 3 measured it beside Edge: at rest we show none and Edge does; while a page changes we show it a little longer than Edge. The figures, the cause and a proposal are in [`docs/measurements/scroll-bars`](../../measurements/scroll-bars/README.md). #2831 and #2363 touch the same.

## Styles that sites give

| | What we do | Step |
| --- | --- | --- |
| `scrollbar-width: none` | No bar; wheel, keys and script scroll as before. Stylo has the property, switched off | 5, before boxes |
| `scrollbar-width: thin` | Thumb 6 wide under the pointer; the zone stays 14 | 5 |
| `::-webkit-scrollbar` with `display: none` or a width or height of 0 | The same as `none`. It is the older way to hide a bar, and still common | 6, before boxes |
| `::-webkit-scrollbar` with sizes, colours, pictures | Ignored. It is not a standard, and the working group calls it a mistake [10] | none |
| `scrollbar-color` | The thumb and the track take the site's colours; the line round the thumb stays, as the site may choose badly. Not in high contrast | 9 |
| `scrollbar-gutter` | Has no effect on bars that lie over the page [11]. Only understood, so that `@supports` is right | 9 |

If `scrollbar-width` or `scrollbar-color` is not `auto`, the older pseudo-elements do not count, as the standard says. What the root element says goes for the page; what `<body>` says does not.

## What bars beside the page would cost

Not proposed. It would be a project of its own:

- **Layout in two passes.** Whether a bar is needed depends on the height, the height on the width, and the width on the bar: for the page and for each box that scrolls. `scrollbar_width` for grid and flex boxes returns 0 today.
- **Two widths.** `innerWidth`, width media queries and `vw` include the bar; `clientWidth` and percentages do not. A box of `100vw` then makes a page scroll sideways, a known nuisance elsewhere. `visualViewport`, `IntersectionObserver` and `scrollbar-gutter` follow.
- **Pages move** when a bar comes or goes.
- **A page can read the width of the bar,** and with it the system or a setting.

What speaks for it: nothing of a page is ever covered. If sites turn out to have buttons at the very edge, making the zone narrower is the first answer.

## Steps

Each is one issue, for one sitting. Steps 1 to 4 can be published without the others. **Steps 7 and 8 are switched on together,** and not before 5 and 6.

| | Step | Needs |
| --- | --- | --- |
| 1 | The page has a bar that can be dragged | |
| 2 | The track: a press, holding, Shift, and back to the start on Windows | 1 |
| 3 | A drag through a long page, measured | 1 |
| 4 | High contrast, "Always show scrollbars", no animations | 1 |
| 5 | `scrollbar-width` | 1 |
| 6 | `::-webkit-scrollbar` that hides a bar | 5 |
| 7 | Boxes and frames show bars | 5, 6 |
| 8 | The bars of boxes and frames can be dragged and pressed | 2, 7 |
| 9 | `scrollbar-color`, and `scrollbar-gutter` is understood | 7 |

### 1. The page has a bar that can be dragged

- [ ] SB1 to SB5 for the page, without the way back on Windows; SB7 and the sizes at 100 to 200 %. Upright and sideways. The preference is on in the window.
- [ ] While a script runs for one second, the bar follows the wheel, and a drag moves the page. With the processor and with the card, with one process and with several.
- [ ] Scrolling and the pointer on the bar build no new scene (counted in a test).
- [ ] A page gets no press and no move from the zone, its `:hover` ends there, and the pointer is an arrow. A drag that began on the page goes on through the zone.
- [ ] `innerWidth`, `clientWidth` and a width media query are the same with the preference on and off.
- [ ] The press on the track does nothing yet, and does not reach the page.

### 2. The track

- [ ] SB6, and the way back of SB4. The distance is that of Page Down, from one place in the code.
- [ ] It stops when the thumb is under the pointer, when the button is let go and at the end of the page.

### 3. A drag through a long page, measured

- [ ] A page of 20,000 rows, at rest and with a script that changes it, dragged from top to bottom in two seconds: how many pictures show background, here and in Edge, with one process and with several.
- [ ] If there are more than in Edge: the cause, and a proposal. One to try first: while the bar is held, a list holds the surroundings of the newest place reported and not of an older one.

### 4. The system's wishes

- [ ] SB10. The window reads them where it reads the contrast theme today (`appearance.rs`) and tells `Paint`; a change shows within a second.
- [ ] A test that a page's measurable answers and the zone are the same with each of them, as `check_pages_not_told_palette.py` does for the palette.

### 5. `scrollbar-width`

- [ ] Stylo's `layout.css.scrollbar-styling.enabled` is on, with `scrollbar-color` computed and not yet drawn. If a site could be misled by that, the two get a switch each.
- [ ] Each scroll node of the list says `auto`, `thin` or `none`. The page takes the root element's.
- [ ] The web platform tests in `css/css-scrollbars` are run, and the list of failures is renewed.

### 6. `::-webkit-scrollbar` that hides a bar

- [ ] The pseudo-element in our Stylo, styled only for elements that scroll and only if a style sheet names it.
- [ ] `display: none`, `width: 0` (upright) and `height: 0` (sideways) hide the bar; `scrollbar-width` other than `auto` wins.
- [ ] The time to style a page that does not use it does not change.

### 7. Boxes and frames show bars

- [ ] The list has the bars directly after the last thing painted in the box: a menu over the box covers them, a positioned child of the box does not. This is the hard part.
- [ ] They follow the wheel without script, in rounded, turned and scaled boxes, in frames and in several processes. SB2, SB8 and SB9.
- [ ] A page with 2,000 boxes that scroll is not slower to list by more than 2 %.

### 8. The bars of boxes and frames can be dragged and pressed

- [ ] SB4 to SB6 for them; in a turned box along its own edge.
- [ ] A box that disappears during a drag ends it.
- [ ] Two bits in the tag of the hit test; what a content process sends there can scroll only its own nodes.

### 9. The colours of a site

- [ ] `scrollbar-color` for the page and for boxes, not in high contrast. `scrollbar-gutter` is parsed and changes nothing.

## Not checked

- No other browser was tried on Windows. The widths, times and distances in the table are those of the source, which a published version may change.
- How many sites have something to press in the last 14 pixels is not known. Step 1's trial by hand should look at some target sites.
- The colours and sizes were drawn and not tried in the window.

## Sources

Chromium at `eff504b926`, Firefox at `266a687117`.

1. Chromium, [`native_theme_features.cc`](https://github.com/chromium/chromium/blob/eff504b9264dfd7d4eb9cba7db74c9fd9f27f600/ui/native_theme/features/native_theme_features.cc) and ["Intent to Ship: Fluent Scrollbars"](https://groups.google.com/a/chromium.org/g/blink-dev/c/vabF61VwINk/m/X7J1jbghEgAJ).
2. Chromium, [`overlay_scrollbar_constants.cc`](https://github.com/chromium/chromium/blob/eff504b9264dfd7d4eb9cba7db74c9fd9f27f600/ui/native_theme/overlay_scrollbar_constants.cc).
3. Chromium, [`native_theme_fluent.h`](https://github.com/chromium/chromium/blob/eff504b9264dfd7d4eb9cba7db74c9fd9f27f600/ui/native_theme/native_theme_fluent.h) and `native_theme_fluent.cc`.
4. Chromium, [`scrollbar_controller.cc`](https://github.com/chromium/chromium/blob/eff504b9264dfd7d4eb9cba7db74c9fd9f27f600/cc/input/scrollbar_controller.cc), `cc/input/scrollbar.h` and [`scrollbar_theme_aura.cc`](https://github.com/chromium/chromium/blob/eff504b9264dfd7d4eb9cba7db74c9fd9f27f600/third_party/blink/renderer/core/scroll/scrollbar_theme_aura.cc).
5. Firefox, [`WindowsUIUtils.cpp`](https://github.com/mozilla-firefox/firefox/blob/266a6871171236d59fa173bfd43792f10ecbf647/widget/windows/WindowsUIUtils.cpp) (`ComputeOverlayScrollbars`) and `widget/windows/nsLookAndFeel.cpp`.
6. Firefox, [`widget/gtk/nsLookAndFeel.cpp`](https://github.com/mozilla-firefox/firefox/blob/266a6871171236d59fa173bfd43792f10ecbf647/widget/gtk/nsLookAndFeel.cpp).
7. Firefox, [`ScrollbarDrawingWin11.cpp`](https://github.com/mozilla-firefox/firefox/blob/266a6871171236d59fa173bfd43792f10ecbf647/widget/ScrollbarDrawingWin11.cpp).
8. Firefox, [`nsSliderFrame.cpp`](https://github.com/mozilla-firefox/firefox/blob/266a6871171236d59fa173bfd43792f10ecbf647/layout/xul/nsSliderFrame.cpp) and `slider.snapMultiplier` in `StaticPrefList.yaml`.
9. Windows 11 Forum, ["Turn On or Off Always Show Scrollbars in Microsoft Edge"](https://www.elevenforum.com/t/turn-on-or-off-always-show-scrollbars-in-microsoft-edge.17004/).
10. W3C, [CSS Scrollbars Styling Module Level 1](https://drafts.csswg.org/css-scrollbars-1/).
11. W3C, [CSS Overflow Module Level 3](https://www.w3.org/TR/css-overflow-3/), "overlay scrollbars" and `scrollbar-gutter`.
