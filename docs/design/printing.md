<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Printing a page

- **Status:** a plan. Steps 1 and 2 are built (`WebView::save_as_pdf` gives a PDF with one sheet that holds the page's text; no boxes or pictures yet, and no menu offers it), and step 10, the trial on Windows, is done ([what it showed](#what-the-trial-on-windows-showed))
- **Date:** 1 January 2027, read on `dev` at `8db3d4e4b0`
- **Issue:** [#555](https://github.com/preck-dev/project-sisu/issues/555)
- **Builds on:** [the menu](ux/menu.md) (MN2 and MN4: "Print" is left out until it works), [the process broker](process-broker.md), [fonts through the first process](process-fonts.md)
- **How it was found out:** by reading our source, our Stylo fork at the pinned `649b9871`, the source of the crates and the pages under [Sources](#8-sources). Nothing was built or run for it, except the trial of step 10 (issue [#2727](https://github.com/preck-dev/project-sisu/issues/2727), 1 January 2027). What is still to be shown is marked **to try**

## In brief

| Question | Answer |
| --- | --- |
| What comes first? | **"Save page as PDF".** It needs no printer and no system dialog, and everything in it is used again for paper. It takes steps 1 to 7 of [section 7](#7-the-steps). |
| Can the engine break a page into sheets? | No. Layout makes one endless page; nothing in it knows of a page's end. |
| Do we build that first? | No. We lay the page out once at the width of the paper, then **choose where to cut** the long strip, between lines and not through them. Real fragmentation is a project of its own, and the plan does not wait for it. |
| Print styles? | `@media print` is parsed, and the style system can answer "print". Nothing ever asks it to. `@page` is not parsed in our build. |
| Which crate writes the PDF? | **krilla.** Rust without `unsafe` of its own, MIT or Apache 2.0, takes glyphs that are already placed, and embeds only the glyphs used. |
| Where is the PDF written? | In the process of the page. The first process gets finished bytes and treats them as a download from a stranger. |
| What does Windows need? | An object that says how many pages there are and draws page N, for the preview and for the printer. We give it **pictures of the pages, not the PDF**, so that the first process never reads a PDF that a page had a hand in. Tried on Windows 11: the preview and "Microsoft Print to PDF" both take them. |

## 1. What the engine has

| Part | State | Where |
| --- | --- | --- |
| `@media print` | Parsed. The media type is set to `screen` once, when layout starts, and never changed | `components/layout/layout_impl.rs`, `LayoutThread::new` |
| Changing the media type | Stylo allows it (`media_data_mut`), and names the two calls that must follow | Stylo, `style/device/servo.rs` |
| `<link media="print">` | Fetched already, without holding up the page | `components/script/css/stylesheet_loader.rs`, `load_with_element` |
| `break-before`, `break-after`, `break-inside`, and the old `page-break-*` | Parsed by Stylo, but behind `layout.css.break-properties.enabled`, which is off. Layout does not read them | Stylo, `longhands.toml`, `shorthands.toml`, `preferences.toml` |
| `orphans`, `widows` | Not in Stylo at all | |
| `@page`, with `size`, `page` and `page-orientation` | The code is there, for Gecko only | Stylo, `rule_parser.rs`, `longhands.toml` |
| `print-color-adjust` | For Gecko only | Stylo, `longhands.toml` |
| Breaking boxes over pages or columns | None. Columns are off too (`layout.css.columns.enabled`); layout only knows that a box with columns is a formatting context of its own | `components/layout/style_ext.rs` |
| Painting to something other than the screen | **A good place exists.** `PaintTraversal` walks the page in painting order and calls a `PaintTraversalHandler`. The display list and hit testing are two handlers; a PDF painter is a third. Its hook `leaves_out` already skips what is outside an area, which is what one sheet needs | `components/layout/display_list/paint_traversal.rs` |
| Text for a PDF | A text fragment holds its font, its shaped glyphs and the text they came from, so text in the PDF can be selected and searched | `components/layout/fragment_tree/fragment.rs`, `TextFragment` |
| The bytes of a font | `Font::font_data_and_index` | `components/fonts/font.rs` |
| `window.print()` | Commented out. The `beforeprint` and `afterprint` handlers exist; nothing fires them | `Window.webidl`, `components/script/dom/macros.rs` |
| WebDriver's Print command | Not handled | `components/webdriver_server/lib.rs` |
| Web platform tests | `css-page` and `printing` are skipped. `css-break` runs, but 1,335 of its 1,413 test pages mention columns. 340 tests in the three folders end in `-print.html`, and our runner has no way to run that kind | `tests/wpt/include.ini` |
| The window | The menu knows the entry "Print" and leaves it out. There is no key. "Save page" in the page's menu saves the HTML | `preck/shell/src/menu.rs`, `page_menu.rs` |

Servo has had an open question on how to do fragmentation since 2018.[1]

## 2. Breaking into pages

**The two ways.**

| | Cut the strip (recommended) | Real fragmentation |
| --- | --- | --- |
| How | Lay out once, as tall as it gets. Afterwards walk the fragments and choose the heights at which one sheet ends and the next begins | Layout itself knows how much room is left on a sheet and continues a box on the next |
| Touches | New code beside layout. Ordinary pages run nothing of it | Block, inline, float, table, flex and grid layout, and the caches |
| Gives | Whole lines and pictures, forced breaks, `break-inside: avoid` | The same, and: columns of different length that each break well, borders closed at the break, room made for repeated table headers, sheets of different width |
| Size | Steps 6 and 8 | Chrome shipped it in parts: blocks in version 102, flex and grid in 103, tables in 106, printing in 108[2] |

If columns (`column-count`) are ever built, they need real fragmentation, and printing should then move onto it. The painter, the PDF, the window and the dialog stay as they are.

**The rules of the cut.**

1. A sheet ends at the lowest height that still fits and that crosses no line of text, no picture or other replaced box, and no table row that is shorter than a sheet.
2. A forced break (`break-before` or `break-after` with `page`, `left`, `right` or `always`) ends the sheet there. It counts only where every box around it is an ordinary block; inside a flex row or a float it is ignored. `left` and `right` are treated as `page`.
3. `break-inside: avoid` makes a box count as a picture does, if it is shorter than a sheet. `avoid` before or after a box forbids the height between the two.
4. If rule 1 finds nothing in the lower half of the sheet (two columns side by side whose lines never agree), the sheet ends at its full height. A line that crosses that height is drawn whole on the next sheet and reaches into its top margin; it is never cut in two or printed twice.
5. Something taller than a sheet is cut at the full height.
6. A `position: fixed` box is drawn on every sheet, and table headers are repeated, only from step 14 on. Until then each is drawn once.

## 3. The print layout

The page is on the screen while it is printed, and its boxes hang on its elements. There is one set of them, so there are two ways to get a second layout:

- **Borrow (recommended).** In one task of the script thread: set the media type to `print` and the viewport to the paper, lay out, paint the PDF, set everything back, lay out again. No script runs in between, and painting on the screen is told nothing.
- **Copy the document** and lay the copy out. The page is not held up, but there is no such copy today, and form values, canvases, shadow trees and scroll positions all have to go into it. This is the way out if borrowing turns out to leak.

**What must not leak from a borrowed layout.** An ordinary reflow has effects, so this one gets a goal of its own (`ReflowGoal::Print`), which:

- sends no display list and no scroll position, and no new size to frames;
- reports no largest paint, and does not touch the accessibility tree;
- starts no transitions: with `transition: all`, the change to print styles would itself begin to animate, and the sheet would show the beginning of it. It works on a copy of the animations. **To try**, it is the likeliest fault;
- fires no `resize` and no `change` of a media query.

The test for all of it is one page that records every event, size, scroll position and animation, and must read the same before and after.

**Pictures and fonts that only the print styles use** are not loaded when printing begins. The first pass collects them, the page goes back to the screen, and the second pass runs when they are there or after five seconds.

**Width.** The layout is as wide as the paper without its margins: about 718 CSS pixels for A4 with 10 mm on each side. Many sites show their narrow form at that width, as in other browsers. A page that is wider all the same is made smaller to fit, down to half; what is still too wide is cut off.

**Cost.** Two whole layouts and the painting hold up the scripts of that page. Measured in step 5, on the longest of the target sites.

**As built (step 5, first part).** The screen's layout is not made twice: the script thread takes the style and layout data off the nodes, layout sets aside its trees and its device, the page is styled and laid out for paper from nothing (so no style is compared with another, and no transition can start), the PDF is written, and all of it is put back. A `@font-face` rule that stands inside `@media print` is not loaded yet. Fitting a wider page comes with the cutting.

## 4. The PDF

| | [krilla](https://github.com/LaurenzV/krilla) 0.8.2 | [pdf-writer](https://github.com/typst/pdf-writer) 0.16.0 | [printpdf](https://github.com/fschutt/printpdf) 0.14.0 |
| --- | --- | --- | --- |
| Level | Fills, strokes, placed glyphs, pictures, gradients, clips, masks, blending, links, tags[3] | The objects of the file format. Fonts, text and pictures would be ours to encode | Similar to krilla[3], on top of `lopdf` |
| Glyphs already placed | Yes: `Surface::draw_glyphs`, each glyph with its range of the text | By hand | Not looked at further |
| Parts of fonts | Built in, TrueType and CFF, variable fonts too | With `subsetter`, by hand | Through `allsorts-azul` |
| `unsafe` | Forbidden in the crate[3] | Not counted | Not counted |
| Tests | Snapshots, and pictures from six PDF readers[3] | | |
| Licence | MIT or Apache 2.0 | MIT or Apache 2.0 | MIT and BSD 3-Clause |
| Last release | 4 June 2026; the repository was changed on 21 December 2026 | 14 December 2026 | 19 December 2026 |

**krilla**, because it starts where our layout ends: it has no layout of its own and says that programs with finished layout are whom it is for.[3] pdf-writer, which krilla uses, is the way out if krilla stops. printpdf brings its own HTML layout as an option, which we have.

**What it added to the lock file** (step 1): `krilla` 0.8.2, `pdf-writer` 0.15.0, `subsetter`, `write-fonts` and `xmp-writer`; a fifth copy of `skrifa` (0.42; we have 0.37, 0.44, 0.49 and 0.50), with one more copy each of `read-fonts` (0.39) and `font-types` (0.11), all three of which `deny.toml` already lets through, so it is unchanged. krilla's own repository is on `skrifa` 0.50, so its next release should take the fifth copy away. We leave out its feature `simple-text`, which shapes text and brings `rustybuzz`. `check_native_code.py` passes: no new C. krilla asks for Rust 1.92, so `rust-version` in `Cargo.toml` was raised from 1.89 to it.

**What a PDF cannot show as the screen does,** and what the first version does:

| On the page | In the PDF |
| --- | --- |
| Blurred shadows, `filter`, `backdrop-filter` | Left out; the box itself is drawn |
| 3D transforms | Flattened |
| Frames, canvas, WebGL, video | An empty box until step 15 |
| Backgrounds | Drawn. Other browsers leave them out unless asked; then white text on a dark box must be darkened to be read, which is a second feature. A switch comes with the dialog |
| Scrolled boxes | What they show at that moment |
| Emoji and other glyphs that are bitmaps only | Left blank: krilla is built without its feature `raster-images` |
| Arabic lam-alef | `pdftotext` (poppler) and MuPDF give the two letters in the wrong order |

**What the file says about the person:** the page's title and language, and nothing else: no address, no time, no user name. Step 1 looks at what krilla writes by itself.

## 5. Processes and private windows

Fonts, pictures and fragments are in the process of the page, so the PDF is written there. It needs memory only, no file.

- **One question, one answer.** The first process asks with a number; the answer carries that number and the bytes in shared memory. The broker lets through one answer for each question, from the process that was asked, up to 256 MiB. New messages get their rows in `preck/broker/tests/inventory.rs`.
- **The bytes are a stranger's.** A process that a page has taken over can send any bytes. The first process checks that they begin with `%PDF-`, writes them where the person said, and never opens them.
- **The Senior's review** is needed for step 1 (the message) and step 11 (pictures of pages for the printer).
- **Private windows:** the file goes where the person says and stays there, as a download does. The system's window for it must be the private one (`private_dialog.rs`), which today only opens files and has to learn to save. The name of a print job is shown in the printer's queue, so a private window gives "Document" and not the page's title. **"Microsoft Print to PDF" leaves traces:** Windows opens its question for the file inside our process, as an ordinary file dialog, and the file's name then stands in the recent items and in the lists of the file dialogs (seen in the trial). `private_dialog.rs` does not reach that dialog. Step 12 has to find a way or say so in the private window; "Save page as PDF" has no such trace once its own window is the private one.

## 6. Windows and Linux

### Which dialog on Windows

| | `PrintManager` (recommended) | `PrintDlgEx` |
| --- | --- | --- |
| What the person sees | The system's print window with a preview | The older property sheet; its documentation has no preview[6] |
| How a desktop window opens it | `IPrintManagerInterop::GetForWindow` and `ShowPrintUIForWindowAsync`, with the window's handle[4][5] | One call, which waits until the sheet is closed |
| What we write | Two COM objects: `IPrintDocumentPageSource` (`GetPreviewPageCollection`, `MakeDocument`) and `IPrintPreviewPageCollection` (`Paginate`, `MakePage`) | Nothing for the dialog; then the same drawing |
| After the person changes the paper | `Paginate` is called again with the new choices. The number of pages can be told later (`SetJobPageCount`), which we need: our layout is in another process | The paper is known only when the sheet has closed |

All of these are in the `windows` crate 0.62 that the window uses already, behind features that are not on yet (`Graphics_Printing`, `Win32_System_WinRT_Printing`, `Win32_Graphics_Printing`, `Win32_Storage_Xps_Printing`, `Win32_Graphics_Direct2D`). The trial of step 10 went well on Windows 11, so `PrintManager` stays. `PrintDlgEx` is the way out where the print window does not open (below); Microsoft has a whole sample for it.[7]

### What is drawn

In both cases a page reaches the printer as a Direct2D command list, one for each page, through `ID2D1PrintControl`.[8] Something has to turn our pages into Direct2D:

1. **Pictures of the pages (recommended).** The process of the page turns its own PDF into pixels, with [hayro](https://github.com/LaurenzV/hayro) 0.10 (Rust, by krilla's author), and sends them. The first process gets a picture of a size that it asked for, and draws it. An A4 page at 300 dots per inch is 2,480 by 3,508 pixels, 35 MB, so one page is sent at a time. Text on paper is then as fine as 300 dots per inch.
2. **Windows' own PDF reader** (`IPdfRendererNative::RenderPageToDeviceContext`). Less to write, but a PDF reader in C++ would read a stranger's bytes with the person's rights, and we would have to put it into a locked process. Microsoft's pages also disagree on whether desktop programs may use it, and say that the page comes out as a bitmap.[9][10]
3. **A second painter,** from the fragments to Direct2D. The finest print, and every later mend of the painter twice.

Whether the preview and "Microsoft Print to PDF" take such pictures, the time for each page, and how 300 dots per inch look beside another browser's: the next section.

### What the trial on Windows showed

A small program of its own (issue #2727; it is not kept) opened the print window from a plain desktop window. One thread stood for the process of the page: it held a PDF of four A4 pages that Edge had made and drew page N with hayro 0.10 at the size asked for. The rest stood for the first process and never saw the PDF. It ran on Windows 11 26H2 (a virtual machine with 4 cores, a GTX 1070 and a virtual screen at 96 dots per inch), and on GitHub's Windows Server 2022.

| Question | Answer |
| --- | --- |
| Does the preview take pictures of pages? | **Yes.** `DrawPage` takes a Direct3D texture that is filled straight from the picture's bytes; no Direct2D is needed for the preview |
| Does "Microsoft Print to PDF" take them? | **Yes,** through the print window and without it. Each page is one picture in the file, with all its pixels. Windows packs it as JPEG, and the text cannot be selected, so "Save page as PDF" gives the better file |
| May a picture come late? | **Yes.** `MakePage` may return at once, and `DrawPage` may be called 0.7 seconds later from another thread. The number of pages may be corrected later from another thread too (`SetJobPageCount`, first `IntermediatePageCount`, then `FinalPageCount`) |
| Is our window held up? | No. All calls come on threads of the system, not on the window's: in seven of eight runs its thread was not away for more than 59 ms, and 146 ms in one run beside another program. `MakeDocument` may wait there for each picture |
| Does the preview ask again when the person zooms in? | **No,** it enlarges what it has. It asked for 415 by 536 pixels for a Letter page, which is blurred when enlarged. Twice the pixels, with `DrawPage` told 192 dots per inch, was taken and looks better enlarged: step 12 should do that |
| And when the paper is turned? | `Paginate` is called with the new size, then `MakePage` for page 0xFFFFFFFF, which means "the page that you choose": the current page that `Paginate` named |
| When is the paper known? | At the first `Paginate`. In `PrintTaskRequested`, `GetPageDescription` fails with 0x80070015 |
| What if the person cancels the question for the file? | The print window stays open and we are told nothing; `MakeDocument` has not been called yet |

**Time and memory,** four pages in portrait printed through the window on that Windows 11, three runs at 300 (in one of them the pictures were held back on purpose; its drawing and its total are left out) and one at 600; drawing and printing were in one program, so the way between two processes is not in it:

| | 300 dots per inch | 600 dots per inch |
| --- | --- | --- |
| One page as a picture (Letter) | 2,550 by 3,300, 32 MB | 5,100 by 6,600, 128 MB |
| Drawing it with hayro, with one copy | 20 to 104 ms | 113 to 136 ms |
| Giving it to the printer | 127 to 458 ms | 592 to 749 ms |
| Closing the job | 0.9 to 1.9 s | 2.3 s |
| All four pages | 1.9 and 3.8 s | 5.7 s |
| Most memory of the program | 200 MB | 402 MB |
| The file | 3.4 MB | 9.5 MB |

**How it looks.** The same page from Edge's own PDF and from ours, both drawn at 600 dots per inch and looked at enlarged: at 300 the edges of letters are a little soft, seen in 6 and 8 point text, and everything can be read; at 600 no difference was seen by eye. Nothing was printed on paper. So the first version asks for 300, the size stays a number that the first process chooses, and step 12 compares both on a real printer before it is settled.

**Where the print window does not open.** On Windows Server 2022, `ShowPrintUIForWindowAsync` ended with 0x80070057 ("The parameter is incorrect"), as an administrator and with an ordinary user's rights (`runas /trustlevel`), although `PrintManager::IsSupported` said yes. Why was not found out. Microsoft has an open report that the call also fails for a program that runs as an administrator on Windows 11.[12] So `IsSupported` is not enough: step 12 needs an answer for the error itself, `PrintDlgEx` or at least a message that points to "Save page as PDF".

**Not tried:** Windows 10, a real printer, a screen with more than 96 dots per inch, and a page process that ends while the print window is open.

### Linux

The desktop portal's Print interface shows the dialog (`PreparePrint`), and then takes a file to print (`Print`).[11] It takes our PDF as it is, and `zbus` is in the window already. The system's print service then reads the PDF, as it does with any file that a person prints.

## 7. The steps

Each is one pull request. The sizes are estimates from reading: S is under 300 changed lines without tests, M under 800, L more.

| | Step | Size | After |
| --- | --- | --- | --- |
| 1 | **The way through.** `WebView::save_as_pdf`, the question and the answer, the broker's check, krilla in the tree. The PDF has one empty sheet of the right size and the page's title. Done when it works in one process and in several, and a second or unasked answer is refused | M | |
| 2 | **Text.** A PDF painter as a `PaintTraversalHandler`: glyphs with their fonts and colours, the text behind them, underlines. Done when the text read back from the PDF is the page's, also for right-to-left text, ligatures, a variable font and a web font | M | 1 |
| 3 | **Boxes.** Background colours, borders, round corners, clips, 2D transforms, opacity, outlines. Done when the PDF, drawn by hayro in the test, looks like the screenshot, within a set difference. hayro (MIT or Apache 2.0) is in the lock file since step 2, for tests only; step 11 puts it into the browser | M | 2 |
| 4 | **Pictures.** Images, SVG, background images and gradients. JPEG files go in as they are. Pictures that a hidden page gave back are decoded first ([hidden pictures](hidden-pictures.md)) | M | 3 |
| 5 | **The print layout** ([section 3](#3-the-print-layout)): `ReflowGoal::Print`, print styles, the paper's width, fitting, and what only print styles load. Done when the page that records everything reads the same afterwards | L | 1 |
| 6 | **Cutting into sheets,** rules 1, 4 and 5 of [section 2](#2-breaking-into-pages). Done when no line is cut or lost on the pages of the test, among them two columns side by side | M | 2, 5 |
| 7 | **"Save page as PDF"** in the page's menu, with the system's window for the file, a private window's too, and a line in the download list. A4, or Letter where the system uses it, and 10 mm margins. **From here on people have something** | M | 4, 6 |
| 8 | **Forced and avoided breaks,** rules 2 and 3. The Stylo preference goes on | S | 6 |
| 9 | **`@page`** with `size`, `margin` and `:first`. A topic in our Stylo fork, then the pin | M | 6 |
| 10 | **Trial on Windows: done** ([what it showed](#what-the-trial-on-windows-showed)). A small program of its own opened the print window from a desktop window, showed a preview and printed to "Microsoft Print to PDF" | S | |
| 11 | **Pictures of pages:** the process of the page draws page N at the size asked for, with hayro; the broker checks number and size | M | 4, 6 |
| 12 | **"Print" on Windows:** the two COM objects, the menu's entry, Ctrl+P, the rows in [menu](ux/menu.md) and [commands](ux/commands.md), the switch for backgrounds. Also what the trial left: an answer where the print window does not open, the traces of "Microsoft Print to PDF" in a private window, and 300 or 600 dots per inch on a real printer. **This is the goal of #555 on Windows** | L | 10, 11 |
| 13 | **"Print" on Linux,** through the portal. Whichever of 12 and 13 lands first brings the menu's entry, Ctrl+P and the rows in the two documents, each system showing the entry only once it works there (MN4) | S | 7 |
| 14 | **On every sheet:** fixed boxes, and table headers, for which the cut leaves room | M | 6 |
| 15 | **Frames, canvas and video.** A frame may be in another process, so its sheet comes as a picture through the first process | M | 11 |
| 16 | **`window.print()`,** `beforeprint` and `afterprint`. Only for a page that is shown, one window at a time, and after a press of the person | M | 12 |
| 17 | **Links, headings and tags** in the PDF, so that a screen reader finds the structure of the page in the file | M | 7 |
| 18 | **WebDriver's Print** and the print tests of the web platform tests, whose list of failures then says what is missing | M | 9 |

Two people can work side by side: 2, 3 and 4 are the painter, 5 is layout, and 10 waits for nothing. For a first release, steps 1 to 8; for "Print" on Windows, 10 to 12 on top of those.

**The likeliest to go wrong:** step 5 (a borrowed layout that the page notices), step 12 (COM objects called from the system's threads), and pages made of side-by-side columns, where the cut is a compromise.

## 8. Sources

Read on 1 January 2027.

- [1] Servo, issue 22397, "RFC: Fragmentation/pagination/multicol/inline layout models": `https://github.com/servo/servo/issues/22397`
- [2] Chrome for Developers, "LayoutNG block fragmentation": https://developer.chrome.com/docs/chromium/renderingng-fragmentation
- [3] krilla's README: https://github.com/LaurenzV/krilla. Versions, licences, dates and dependencies of all crates are from crates.io; `draw_glyphs`, the features and `forbid(unsafe_code)` were read in the source of 0.8.2
- [4] Microsoft, `IPrintManagerInterop::ShowPrintUIForWindowAsync`: https://learn.microsoft.com/en-us/windows/win32/api/printmanagerinterop/nf-printmanagerinterop-iprintmanagerinterop-showprintuiforwindowasync
- [5] Microsoft, "Print from your app": https://learn.microsoft.com/en-us/windows/apps/develop/devices-sensors/print-from-your-app. The COM methods named in the table were read in the source of the `windows` crate 0.62.2
- [6] Microsoft, "Print Property Sheet": https://learn.microsoft.com/en-us/windows/win32/dlgbox/print-property-sheet
- [7] Microsoft, sample `D2DPrintingFromDesktopApps`: https://github.com/microsoft/Windows-classic-samples/tree/main/Samples/D2DPrintingFromDesktopApps
- [8] Microsoft, "Printing and command lists": https://learn.microsoft.com/en-us/windows/win32/direct2d/printing-and-command-lists
- [9] Microsoft, `IPdfRendererNative`, "desktop apps | UWP apps": https://learn.microsoft.com/en-us/windows/win32/api/windows.data.pdf.interop/nn-windows-data-pdf-interop-ipdfrenderernative
- [10] Microsoft, `RenderPageToDeviceContext`, "UWP apps only", "as a bitmap image": https://learn.microsoft.com/en-us/windows/win32/api/windows.data.pdf.interop/nf-windows-data-pdf-interop-ipdfrenderernative-renderpagetodevicecontext
- [11] XDG Desktop Portal, Print: https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Print.html
- [12] Microsoft, Windows App SDK, issue 3293, "Calling PrintManagerInterop.ShowPrintUIForWindowAsync() fails if app is run elevated": `https://github.com/microsoft/WindowsAppSDK/issues/3293`
