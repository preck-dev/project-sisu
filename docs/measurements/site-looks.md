<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# 40 target sites beside Firefox: what a person sees first

- **Date:** 22 December 2026
- **Issue:** [#622](https://github.com/Preckster/project-sisu/issues/622)
- **Sites:** positions 1 to 45 of [`compatibility-target-sites.csv`](compatibility-target-sites.csv) without 3, 4, 8 and 39 (the front page is only a sign-in form) and 20 (the name has no address). Sites are named by their position.
- **Script and test pages:** [`site-looks/`](site-looks/)

**In short.** Of the 40 sites, 33 open and can be read, three of them only in part. Seven cannot be used: 21, 31, 35 and 45 show an error or nothing of the site, 24 and 29 stay empty below the search field, and the first dialogue of 2 has no text. Most of what is wrong has few causes:

- **One switched-off ability, `IntersectionObserver`, breaks five sites** (2, 21, 24, 25, 29). It is in the engine and works on the four that were tried again with it on. This is the cheapest large gain.
- **The page's CSS does not reach drawings inside the page (inline SVG).** It is the commonest fault, on 11 sites: black or missing icons and logos. It is also the largest piece of work.
- **A text beside an icon does not break into lines** in some boxes (4 sites). The cause is one calculation in the flex layout.
- **Microsoft's servers refuse our user agent** (31, 33, 28). They let the same string in when it also says `Gecko/20100101`.
- **Two faults end the page:** memory without end on 45, and a crash on leaving a page with frames (12).

The ten proposals are in section 4.

## 1. How it was done

| | |
| --- | --- |
| Our browser | Release build of `dev` of 22 December 2026 with the branch of #501 (`mask-image`), so that the fault already mended is not counted again. Started by `preck-headless`, driven over WebDriver, with the engine's default settings |
| The other browser | Firefox 162.0.2, driven by geckodriver 0.37.1, a new empty profile for each site |
| Page area | 1280x800 in both; both ask for American English |
| Machine | Linux (Debian 13) in a container without a graphics card, with an address in the European Union (so sites ask for consent) |
| On each site | The first screen; one screen further down; the same two after the consent dialogue is closed (refused, where one click refuses); the first menu button; `weather` typed into the first search field and not sent; the first ordinary link |

The sites were opened one after another, each once, in both browsers at the same moment. Nobody signed in and no form was sent. Sites whose fault needed a closer look were opened a few times more. On the four adult sites (9, 11, 19, 30) photographs and films were hidden, and they were compared by the positions of their elements, not by eye.

**What this cannot say.**

- One visit is one visit. Sites 13, 14, 18 and 26 gave the two browsers different pages (a bot check, or two designs on trial), so little can be said of them.
- Sound, playing of films and signing in were not tried.
- "Seen in the picture" means that the site shows what the test page shows. It was not proven on each site.
- Differences in advertisements and small differences in fonts are left out, as the issue asks.

To repeat it, with a release build, Firefox and geckodriver (the pictures show other people's pages and stay out of the repository):

```sh
python3 docs/measurements/site-looks/look.py OUT docs/measurements/compatibility-target-sites.csv 1-45 --hide 9,11,19,30
python3 docs/measurements/site-looks/look.py OUT --pages docs/measurements/site-looks/pages/*.html
```

Give the run a limit on memory: site 45 took 6.9 GB before the system ended it (cause E).

## 2. The 40 sites

"Used" is the menu, the search field and a link, as far as the script found them on the first screen. The letters are the causes of section 3.

| Site | Loads | Read | Used | What a person notices | Cause |
| ---: | --- | --- | --- | --- | --- |
| 1 | yes | yes | yes | Of the coloured G at the side, only a blue corner is left after a click on a link | open |
| 2 | yes | **no** | **no** | The consent dialogue has icons and buttons, but no text; round buttons stay empty | A |
| 5 | yes | yes | yes | The icons of the side column are missing; the headline is in another kind of font | H, fonts |
| 6 | yes | yes | partly | No consent dialogue; Google's G is a square of colours; the menu does not open; the send button is black; after a click on a link much of the text is marked blue | G, B, open |
| 7 | yes | yes | yes | The list of languages is one long column | columns |
| 9 | yes | partly | yes | The columns of the list are three times too wide, and part of it is outside the screen | C |
| 10 | yes | yes | nothing found | The logo is black, not green; small arrows are missing | B |
| 11 | yes | yes | yes | Only fonts | fonts |
| 12 | yes | partly | **no** | Headlines run under the photograph beside them; headings are not bold; the search icon is missing; long headlines are not shortened; a click on a link ends in a crash | C, J, B, I, F |
| 13 | bot check | yes | link | Only fonts | fonts |
| 14 | yes | yes | partly | Another page than in Firefox; the log names missing abilities | A and G in the log |
| 15 | yes | yes | yes | An arrow in a white circle is a black disc | B |
| 16 | yes | yes | yes | The logo is black; headlines are cut through in place of being shortened; no consent dialogue | B, I, open |
| 17 | yes | yes | nothing found | Nothing | |
| 18 | yes | yes | yes | Another design than in Firefox; the logo is black in part | B |
| 19 | yes | yes | yes | Only fonts | fonts |
| 21 | **error** | **no** | **no** | "Something went wrong" in place of the site | A |
| 22 | yes | partly | partly | The consent text is one line for each paragraph and is cut off on both sides; the weather picture is black | C, B |
| 23 | yes | yes | yes | Five icons of the consent dialogue are missing | open; A in the log |
| 24 | in part | **no** | search | Only the search field, the rest is empty | A |
| 25 | yes | yes | **no** | The page behind the link is only an error | A |
| 26 | yes | yes | yes | Another page than in Firefox | |
| 27 | yes | yes | yes | The logo of the sign-in window is black, not red | B |
| 28 | yes | yes | yes | No consent bar; the titles of the fold-out texts stand on the right | D, flex-reverse |
| 29 | in part | **no** | search | The same page as 24 | A |
| 30 | yes | yes | yes | Only fonts | fonts |
| 31 | **403** | **no** | **no** | "This request is blocked" | D |
| 32 | yes | yes | yes | Nothing | |
| 33 | yes | yes | **no** | No consent bar; the page behind the link is refused; the arrows under the large picture are too large and push the page down | D, open |
| 34 | yes | yes | yes | Nothing | |
| 35 | **refused** | **no** | **no** | "Please update your browser" | open |
| 36 | yes | yes | partly | The logo is black; headings are not bold; the live film does not play | B, J, open |
| 37 | yes | yes | yes | The logo is stretched to three times its height; the star in it is not orange; no consent bar | aspect ratio, B, fonts.load |
| 38 | yes | yes | yes | The logo and every icon are missing | H |
| 40 | yes | yes | partly | Small icons are missing; on one of two visits the page stopped answering | open |
| 41 | yes | yes | nothing found | Nothing | |
| 42 | yes | yes | yes | Only fonts | fonts |
| 43 | yes | yes | yes | Nothing | |
| 44 | yes | yes | yes | The search icon is missing; far down, a list beside a film runs out of the page | B, C |
| 45 | **no** | **no** | **no** | The memory grows until the page is ended | E |

## 3. The causes, worst first

Each has a small page in [`site-looks/pages/`](site-looks/pages/) where one could be made. Each was opened in both browsers: Firefox shows what the page says, ours shows the fault.

| | Cause | Sites | Test page | How it was found |
| --- | --- | --- | --- | --- |
| **A** | `IntersectionObserver` is not defined. The engine has it, switched off (`dom_intersection_observer_enabled`) | **5:** 2, 21, 24, 25, 29; named in the log of 14 and 23 too | `switched-off.html` | The scripts' own errors. With only this switched on, 2 has its texts and 24/29 its news. 21 is right with all of servoshell's experimental abilities on. 25 prints the error on the page |
| **B** | The page's CSS does not reach inside an inline SVG. The engine writes the drawing out as a picture of its own, without the page's styles (`svgsvgelement.rs`), so `fill`, `stroke`, `color` and `display` from a style sheet are lost | **11:** 6, 10, 12, 15, 16, 18, 22, 27, 36, 37, 44; outside the 40 also 3, 8, 39 | `svg-page-css.html` | Read in the source and shown by the page; on the sites, seen in the picture |
| **C** | A flex row takes the full length of its text as its smallest width, as soon as one part of the row (an icon) cannot shrink. A column of a grid, or a panel, then grows to that length | **4:** 9, 12, 22, 44 | `flex-min-content.html` | Boxes and styles of the four sites; `main_content_sizes` in `flexbox/layout.rs` lets the part that shrinks least decide for all. Without the icon the test page is right |
| **D** | Servers of Microsoft answer 403 to a user agent that has `Firefox/` and not `Gecko/` | **3:** 28, 31, 33 | none, it is the server | The engine with two other user agents, and `curl`: section 5 |
| **E** | Memory without end: `Element.animate` is switched off, so the page rebuilds itself again and again, and each new video took a media player | **1:** 45 | `media-limit.html` in `preck/headless/tests/pages/` (the limit) | The script's errors and the threads of the process: [`site-45-memory.md`](site-45-memory.md). The players are now limited; the page needs #663 to open |
| **F** | Crash when a page with frames is left while a frame is still loading: `assertion failed: parent_proxy.currently_active().is_some()` (`windowproxy.rs`) | **1:** 12, but any site with advertisements in frames can meet it | `leave-frames.html` | The same assertion on the site and on the test page |
| **G** | `Element.animate` is switched off (`dom_web_animations_enabled`), and `getAnimations` does not exist (a comment in `Animatable.webidl`) | **1:** 6; named in the log of 14 and 28 too | `switched-off.html` (`animate` only) | With `animate` and A switched on and a stand-in for `getAnimations` that returns an empty list, 6 shows its consent dialogue and its menu opens. With `animate` alone it does not |
| **H** | SVG `<use>` finds its picture only through `href="#name"`, and only if it is there at the start. Not through `xlink:href`, not in another file, not when a script adds it later | **2:** 5 (another file), 38 (`xlink:href`) | `svg-use-xlink.html`, `svg-use-file.html` | `process_single_use_element` in `svgsvgelement.rs`, and the pages' source |
| **I** | `-webkit-line-clamp` does nothing: a text that should end in dots after two lines goes on, and is cut through or pushes the rest down | **2:** 12, 16 | `line-clamp.html` | There is no code for it in `components/layout` |
| **J** | One font file for all weights is drawn in one weight. The engine has the ability, switched off (`layout_css_font_variations_enabled`) | **2:** 12, 36 | `variable-font.html` | The page is right with the setting on |

## 4. Ten proposals

In the order in which I would do them: how many sites, how badly, and then how cheaply. The sizes are estimates from reading the code, with tests: **S** is a small change in one place, **M** a change in several places or one that needs a search first, **L** a new part of the engine.

| | Proposed issue | Cause | Sites | Size |
| ---: | --- | --- | ---: | --- |
| 1 | **Engine: switch `IntersectionObserver` on**, in the window (`preck/shell/src/engine.rs`) and in `preck-headless`, after a run of its web platform tests | A | 5 | S, more if the tests find faults |
| 2 | **Layout: the smallest width of a flex row is the sum of the smallest widths of its parts**, as Firefox lays it out | C | 4 | S |
| 3 | **User agent: add `Gecko/20100101`** (section 5), after a new run over the target sites | D | 3 | S |
| 4 | **Engine: no crash when a page with frames is left** | F | 1, and by chance many | S to M |
| 5 | **Engine: the page's CSS reaches inline SVG** | B | 11 | L. A first step of size M: write the computed `fill`, `stroke`, `color`, `display` and `opacity` of each element into the picture. Done with issue #660: [`inline-svg-css.md`](inline-svg-css.md) |
| 6 | **Engine: find out why site 45 uses up the memory**, and end such a page before the machine suffers | E | 1 | M, cause open |
| 7 | **SVG `<use>`: `xlink:href`, pictures added later, and other files** | H | 2 | S for the first two, M for other files. Done with issue #662: [`inline-svg-css.md`](inline-svg-css.md) |
| 8 | **Engine: `getAnimations`, and `Element.animate` switched on** | G | 1 to 3 | M |
| 9 | **Layout: `-webkit-line-clamp`** | I | 2 | M |
| 10 | **Fonts: switch variable fonts on**, after a run of their tests | J | 2 | S |

## 5. The user agent and Microsoft

[`design/user-agent.md`](../design/user-agent.md) keeps the token `Firefox/153.0`, because without it more sites are lost than won, and leaves `Gecko/20100101` out, because it "buys nothing". It did not try both together. Asked by `curl` on 22 December 2026, `office.com` (31) and the server of Microsoft's consent bar answered the same:

| String, after `Mozilla/5.0 (X11; Linux x86_64; rv:153.0)` | Answer |
| --- | --- |
| `Servo/0.9.0 UnnamedBrowser/0.9.0 Firefox/153.0` (ours today) | **403** |
| `Gecko/20100101 Servo/0.9.0 UnnamedBrowser/0.9.0 Firefox/153.0` | 200 |
| `Servo/0.9.0 UnnamedBrowser/0.9.0` | 200 |

In the engine, 31 opened and the consent script of 33 loaded with Firefox's own string and with a string without the Firefox token. The second line of the table was tried by `curl` only.

**Recommendation:** add the token. The string still names our engine and our product, and it stays the same for everybody. It is one more claim that is only there for compatibility, so the design note has to say so, and the run over the 200 sites has to be repeated, because another site may take the longer string worse.

Site 35 is another matter. It says "unsupported client" to a string without the Firefox token, and with Firefox's own string it lets us in and then stays blank. So it also misses some ability; which one is open.

## 6. Seen, and not among the ten

**With a known cause**

| What | Sites | Test page |
| --- | --- | --- |
| `flex-direction: row-reverse` with `justify-content: flex-end` packs the row at the wrong side. Small; it can go along with proposal 2 | 28 | `flex-reverse.html` |
| An SVG with a `viewBox` is stretched to its box in place of keeping its shape | 37 | `svg-aspect-ratio.html` |
| CSS columns are not built. The setting `layout_css_columns_enabled` exists and changes nothing | 7 | `switched-off.html` |
| Container queries were not built either on that day. Since [#2176](https://github.com/preck-dev/project-sisu/issues/2176) they are built for the inline size and switched on; `container-type: size` is still missing ([`container-queries.md`](../design/container-queries.md)) | none seen | `switched-off.html` |
| `background-clip: text` is not there: a coloured block stands behind the words | 4, outside the 40 | `background-clip-text.html` |
| Arial and Helvetica are not replaced as the system says, so a much wider font (or, on 5, one with serifs) is taken. Linux only, where these fonts are not installed | 5, 6, 9, 11, 13, 19, 30, 42 | none |
| Other abilities that scripts asked for in vain: `indexedDB` (22, 30, 38, 40, 44), `document.fonts.load` (37), `checkVisibility` (28, 38), `getVideoPlaybackQuality` (40), `caches` (30) | as named | `switched-off.html` for the first |

**With an open cause**

- 1, 6: Google's coloured G is a scrap or a square of colours. It is a drawing that is cut to shape by CSS (`clip-path` on a part of the drawing), so cause B is likely, but it was not tested.
- 6: after a click on a link much of the new page is marked, as if selected. `click-selects.html` does not show it.
- 16: no consent dialogue.
- 23: five icons of the consent dialogue are missing, though they are ordinary drawings inside the page.
- 33: the arrows under the large picture are 300x150 and not 20x20. They are inside a shadow tree and get their size from a style sheet.
- 35: a pattern of black dots over the bot check behind the link, in one picture.
- 36: the live film says "offline"; the log has a 404 for its list of parts.
- 40: the page stopped answering on one of two visits.
- **For our tests, not for people:** a picture over WebDriver runs into its time limit on 16, 24, 29 and 40, and on 1 after the menu is opened. In a real window 1, 16, 24 and 40 were drawn. On a second visit 16 and 24 gave their picture.
