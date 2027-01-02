<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The window's icons

- **Issue:** [#537](https://github.com/Preckster/project-sisu/issues/537). Interface icons come from Lucide. Icons of sites come only from the site.
- **Source:** [Lucide](https://lucide.dev) **1.94.0** (ISC licence; MIT for the icons that come from Feather). The files are in [`preck/shell/icons/`](../../../preck/shell/icons/), unchanged, with the licence. Only the icons that the window draws are there.
- **One module:** `preck/shell/src/icons.rs` draws them all, with the `resvg` that the engine already has. To add an icon, put its file in that folder and its line in the module's list; its size is an `icon_*` of `palette.toml`, and its colour is the text's where it stands.
- **State described:** the window (`preck/shell/`) as issues #537 and #547 leave it.
- **Names:** the proposed Lucide names are those of section 5 of [`main-window.md`](main-window.md). A blank cell means that no name is settled; a candidate may stand in the notes.

## How to read the table

- **Built today** is **yes** with the code that draws the control (files are under `preck/shell/src/`), or **not built, no code**. A control that is there as words only is "yes", and its drawing says so.
- **Colours** are role names of [`palette.toml`](../../../preck/shell/palette.toml). "Button colours" means: `text` on `button` with `edge`; under the pointer or pressed, `button_active_text` on `button_hover` or `button_pressed`; disabled, `disabled_text` on `disabled`.
- **Sizes** are logical pixels. The window's scale factor is applied on top.
- **Name** is what the control is called in the accessibility tree, where it is built or a specification gives it.

## The table

| Control | Meaning (name) | Spec reference | Built today | Current drawing | Proposed Lucide name | Notes |
| --- | --- | --- | --- | --- | --- | --- |
| Site button, blocking on | Blocking is on ("Site information") | [Site button 3.1](site-button.md#31-four-appearances), SB2, SB6; sketches 1 | **yes**: `site_view.rs` `site_button` | Lucide, 15. Button colours | `shield` | |
| Site button, blocking off | Blocking is off for this site ("Site information") | [Site button 3.1](site-button.md#31-four-appearances), SB2, SB6 | **yes**: `site_view.rs` `site_button` | Lucide, 15. Button colours | `shield-off` | Must stay distinct from `shield` (test ST2) |
| Site button, not secure | Connection not secure ("Site information") | [Site button 3.1](site-button.md#31-four-appearances), SB2, SB3 | **yes**: `site_view.rs` `site_button` | Lucide, 15. The words "Not secure" follow it in `text`, 13 | `triangle-exclamation-point` | Formerly `triangle-alert` |
| Site button, not from a site | A file or a page of the browser's own ("Site information") | [Site button 3.1](site-button.md#31-four-appearances), SB5 | **yes**: `site_view.rs` `site_button` | Lucide, 15. Button colours | `file` | |
| Star, page not kept | Keep this page ("Bookmark this page"; greyed: "This page cannot be bookmarked") | [Bookmarks](bookmarks.md) BK1, BK4; [site button 3.1](site-button.md#31-four-appearances); sketches 1 | **yes**: `bookmarks_view.rs` `star` | Lucide, 16, in a 24 x 24 button. Button colours | `star` | |
| Star, page kept | The page is a bookmark ("Edit this bookmark") | [Bookmarks](bookmarks.md) BK1 | **yes**: `bookmarks_view.rs` `star` | The same, filled | `star` | Lucide is outline only, so the module also fills the path |
| Tab, close button | Close this tab (command "Close the tab") | [Tabs](tabs.md) TB3; sketches 1 | **yes**: `tab_view.rs` `tab` | Lucide, 12, in a 24 x 24 button. Button colours; on the shown tab, the tab under the pointer and the tab with the keyboard | `x` | The button has no tooltip and no node of its own in the tree |
| Window button, minimise | Minimize | [The title bar](title-bar.md) section 9 | **yes**: `title_bar_view.rs` `buttons` | Lucide, 14, in a 32 x 32 button. Button colours | `minus` | |
| Window button, maximise | Maximize, or Restore while maximised | [The title bar](title-bar.md) section 9 | **yes**: `title_bar_view.rs` `buttons` | Lucide, 12, in a 32 x 32 button. Button colours | `square` | The same picture while maximised |
| Window button, close | Close | [The title bar](title-bar.md) section 9 | **yes**: `title_bar_view.rs` `buttons` | Lucide, 15, in a 32 x 32 button. Button colours | `x` | |
| New tab button | Open a new tab ("Open a new tab") | [Tabs](tabs.md) TB1, TB4; sketches 1 | **yes**: `tab_view.rs` `tab_row` | Lucide, 16, in a 28 x 28 button. Button colours | `plus` | |
| Tab icon, the site's | None: the name of the tab says what the page is | [Tabs](tabs.md) TB3 | **yes**: `tab_view.rs` `mark` | The site's own picture, 14 | | Not an interface icon; kept with the tab in memory. The tiles of the new tab page keep a copy in `site-icons.bin` ([where the data is](data-folder.md), section 5) |
| Tab icon, a page without one | None | [Tabs](tabs.md) TB3 | **yes**: `tab_view.rs` `mark` | Lucide, 14, `text` | `file` | |
| Tab icon, the new tab page | None | [Tabs](tabs.md) TB3 | **yes**: `tab_view.rs` `mark` | Lucide, 14 | `plus` | |
| Tab icon, the window's own pages | None | [Tabs](tabs.md) TB3 | **yes**: `tab_view.rs` `mark` | Lucide, 14 | | `settings`, `bookmark`, `rotate-ccw-clock`, `download` |
| Tab icon, a page that failed or crashed | None | [Tabs](tabs.md) TB3 | **yes**: `tab_view.rs` `mark` | Lucide, 14 | `circle-exclamation-point` | Formerly `circle-alert` |
| Label beside the site button, narrow window | The words of the label | [Permissions](permission-prompts.md) PI8 | **yes**: `question_view.rs` `label` | Words; in a window narrower than 640, Lucide, 15. Button colours | `map-pin`, `bell`, `clipboard`, `video` | #1188. `video` stands for the camera and the microphone, which are not asked about yet |
| Tab mark, camera in use | None: the tab's name says it | [Tabs](tabs.md) TB10 | **yes**: `tab_view.rs` `tab` | Lucide, 14 | `video` | Drawn only when the engine reports the use |
| Check box tick | A box is ticked, or a mode chosen (name: the box's label) | [Settings](settings.md) EP1; [history](history.md) CL1 | **yes**: `check_box.rs` `check_box`, Iced's box styled by `paint.rs` `Paint::checkbox`; used in `settings_view.rs` `item`, `history_view.rs` `entry`, `report_view.rs` `page`, `start_view.rs` `welcome` | Lucide, 18, in a 24 x 24 box. Tick `check_mark`, box `check` or `field`, line `edge` or `disabled_text` | `check` | Iced's own glyph was not cut at the edge of a scrolling area (#500) |
| Radio button dot | The chosen problem on the report page (name: the choice) | [A broken site](broken-site.md) | **yes**: Iced `radio`, styled by `paint.rs` `Paint::radio`; `report_view.rs` `page` | Two filled circles drawn by Iced: 24, dot 12. `check` on `field` (`button_hover` under the pointer), line `edge` | | Not a glyph or a picture; no Lucide icon needed |
| Downloads button, "did not finish" mark | The last download failed ("Downloads, one did not finish") | [Downloads](downloads.md) DL5 | **yes**: `download_view.rs` `button_words` | Text "!" after the word "Downloads", size 13. Button colours | | DL5 asks for words. Part of the label, not a separate picture |
| Downloads button, running without a size | A file is arriving ("Downloads, 1 in progress") | [Downloads](downloads.md) DL5 | **yes**: `download_view.rs` `button_words` | Text "…" after the word "Downloads", size 13. Button colours | | Punctuation in the label |
| Downloads button | Show downloads ("Downloads") | [Downloads](downloads.md) DL5, DL6; sketches 1, 8, 11 | **yes**: `download_view.rs` `button_of` | Words and a line 3 high (`ring`). In a narrow window the share and the line; with no share, Lucide `download`, 16 | `download` | DL5: words; the icon only where the words do not fit and there is no share to show |
| Back | Go back ("Back") | [Commands, note 21](commands.md#3-what-the-notes-say); sketches 1 | **yes**: `app/view.rs` `icon_button` | Lucide, 17, in a 32 x 32 button. The word is in the tooltip and the name | `arrow-left` | |
| Forward | Go forward ("Forward") | [Commands, note 21](commands.md#3-what-the-notes-say); sketches 1 | **yes**: `app/view.rs` `icon_button` | Lucide, 17, in a 32 x 32 button. The word is in the tooltip and the name | `arrow-right` | |
| Reload | Load the page again ("Reload") | [Commands, note 21](commands.md#3-what-the-notes-say); sketches 1 | **yes**: `app/view.rs` `icon_button` | Lucide, 16, in a 32 x 32 button. The word is in the tooltip and the name | `rotate-cw` | |
| Downloads row, pause | "Pause" | [Downloads](downloads.md) DL8; sketches 8 | **yes**: `download_view.rs` `row` | Lucide, 16, in a 30 x 30 button | `pause` | |
| Downloads page, Open folder | "Open folder" | [Downloads](downloads.md) DL7; sketches 8 | **yes**: `download_view.rs` `page` | Lucide, 15, before the words | `folder-open` | |
| Downloads row, resume | "Resume" | [Downloads](downloads.md) DL8 | **yes**: `download_view.rs` `row` | Words; no icon | | Candidate `play`; the design does not draw a paused row |
| Downloads row, cancel | "Cancel" | [Downloads](downloads.md) DL8; sketches 8 | **yes**: `download_view.rs` `row` | Lucide, 15, in a 30 x 30 button | `x` | |
| Downloads row, show in folder | "Show in folder" | [Downloads](downloads.md) DL8; sketches 8 | **yes**: `download_view.rs` `row` | Lucide, 16, in a 30 x 30 button | `folder-open` | |
| Find bar, previous match | "Previous match" | [Find and zoom](find-and-zoom.md) FP3; sketches 12 | **yes**: `app/find.rs` `find_row` | Words; in a window narrower than 640, Lucide, 16, in a 32 x 32 button | `chevron-up` | The sign is for narrow windows only (#1106) |
| Find bar, next match | "Next match" | [Find and zoom](find-and-zoom.md) FP3; sketches 12 | **yes**: `app/find.rs` `find_row` | Words; in a window narrower than 640, Lucide, 16, in a 32 x 32 button | `chevron-down` | #1106 |
| Find bar, close | "Close find bar" | [Find and zoom](find-and-zoom.md) FP3; sketches 12 | **yes**: `app/find.rs` `find_row` | Words; in a window narrower than 640, Lucide, 16, in a 32 x 32 button | `x` | #1106 |
| Bookmarks page, search field | Search the bookmarks | [Bookmarks](bookmarks.md) BK8; sketches 8 | **yes**: `bookmarks_view.rs` `field` | Words in an empty field; no icon | `search` | Also the search fields of history and Settings (`history_view.rs`, `settings_view.rs`) |
| Bookmarks page, New folder | "New folder" | [Bookmarks](bookmarks.md); sketches 8 | **yes**: `bookmarks_view.rs` `page` | Lucide, 15, before the words | `folder-plus` | |
| Bookmarks page, Import and Export | "Import", "Export" | [Bookmarks](bookmarks.md); sketches 8 | **yes**: `bookmarks_view.rs` `page` | Lucide, 15, before the words | `download`, `upload` | |
| Delete buttons and "Clear browsing data" | Delete a bookmark or history entry; clear data | [Bookmarks](bookmarks.md) BK7; [history](history.md) CL1, HI6; sketches 8 | **yes**: `bookmarks_view.rs` `dots` (words); `history_view.rs` `page` and `line` | Bookmarks: words; no icon. History: Lucide, 15, on "Clear browsing data", and 16 in the row's menu | `trash` | Formerly `trash-2` |
| History row, delete | "Delete: " and the page's name | [History](history.md) HI4, HI6; sketches 8 | **yes**: `history_view.rs` `line` | Lucide, 15, in a 30 x 30 button, in `placeholder` | `x` | |
| History row, more | "More for " and the page's name | [History](history.md) HI4; sketches 8 | **yes**: `history_view.rs` `line` | Lucide, 16, in a 30 x 30 button, in `placeholder` | `ellipsis` | |
| History row, open in a new tab | "Open in a new tab" | [History](history.md) HI4; sketches 8 | **yes**: `history_view.rs` `line` | Lucide, 16, in the row's menu | `external-link` | |
| History row, the square at its start | None | [History](history.md) HI4; sketches 8 | **yes**: `history_view.rs` `line` | Lucide, 16, in a 32 x 32 square | `globe` | The list keeps no icons of sites |
| Error page, "Try again" | Load the page again | [A broken site](broken-site.md) section 5; sketches 9 | **yes**: `notice_view.rs` `page` | Lucide, 15, before the words | `rotate-cw` | #552 |
| Menu button | Open the menu ("Menu") | [Menu](menu.md) MN1, MN13; sketches 1, 6 | **yes**: `menu_view.rs` `menu_button` | Lucide, 18, in a 32 x 32 button. Button colours | `menu` | MN1: three plain lines |
| Menu button, update dot | "An update is waiting." | [Menu](menu.md) MN9; sketches 6 | **yes**: `menu_view.rs` `menu_button` | A dot of 7 in `text`, with a ring in `background` | | A plain dot; no Lucide icon needed |
| Menu, Open a new tab | "Open a new tab" | [Menu](menu.md) MN2; sketches 6 | **yes**: `menu_view.rs` `before_words` | Lucide, 16, in `placeholder`; in high contrast and while greyed, the colour of the words | `plus` | MN2 names the entries; the entry icons come from the design (#547) |
| Menu, New window | "New window" | [Menu](menu.md) MN2, MN4 | **yes**: `menu_view.rs` `before_words` | Lucide, 16, in `placeholder`; in high contrast and while greyed, the colour of the words | `app-window` | |
| Menu, New private window | "New private window" | [Menu](menu.md) MN2, MN4 | **yes**: `menu_view.rs` `before_words` | Lucide, 16, in `placeholder`; in high contrast and while greyed, the colour of the words | `eye-off` | |
| Menu, Bookmarks | "Bookmarks" | [Menu](menu.md) MN2 | **yes**: `menu_view.rs` `before_words` | Lucide, 16, in `placeholder`; in high contrast and while greyed, the colour of the words | `bookmark` | |
| Menu, History | "History" | [Menu](menu.md) MN2 | **yes**: `menu_view.rs` `before_words` | Lucide, 16, in `placeholder`; in high contrast and while greyed, the colour of the words | `rotate-ccw-clock` | |
| Menu, Downloads | "Downloads" | [Menu](menu.md) MN2 | **yes**: `menu_view.rs` `before_words` | Lucide, 16, in `placeholder`; in high contrast and while greyed, the colour of the words | `download` | |
| Menu, Zoom row | "Zoom" | [Menu](menu.md) MN6 | **yes**: `menu_view.rs` `before_words` | Lucide, 16, in `placeholder`; in high contrast and while greyed, the colour of the words | `zoom-in` | |
| Menu, Zoom out | "Zoom out" | [Menu](menu.md) MN6; sketches 6 | **yes**: `menu_view.rs` `menu` | Lucide, 14, in a 28 x 28 button. Button colours | `minus` | MN6: a minus sign |
| Menu, Zoom in | "Zoom in" | [Menu](menu.md) MN6; sketches 6 | **yes**: `menu_view.rs` `menu` | Lucide, 14, in a 28 x 28 button. Button colours | `plus` | MN6: a plus sign |
| Menu, Find in page | "Find in page" | [Menu](menu.md) MN2 | **yes**: `menu_view.rs` `before_words` | Lucide, 16, in `placeholder`; in high contrast and while greyed, the colour of the words | `search` | |
| Menu, Print | "Print" | [Menu](menu.md) MN2, MN4 | **not built, no code** | | `printer` | |
| Menu, Settings | "Settings" | [Menu](menu.md) MN2 | **yes**: `menu_view.rs` `before_words` | Lucide, 16, in `placeholder`; in high contrast and while greyed, the colour of the words | `settings` | |
| Menu, About | "About" | [Menu](menu.md) MN2, MN4 | **yes**: `menu_view.rs` `before_words` | Lucide, 16, in `placeholder`; in high contrast and while greyed, the colour of the words | `info` | |
| Suggestion row, open tab | "Switch to tab" | [Address field](address-field.md#41-the-rules) G9; sketches 2 | **not built, no code** | | | G9 asks for a shape per kind; the design shows the site's icon instead (#551) |
| Suggestion row, bookmark | "Bookmark" | [Address field](address-field.md#41-the-rules) G9; sketches 2 | **not built, no code** (the row is built, `bookmarks_view.rs` `suggestions`, with words only) | | `bookmark` | See the note on G9 above |
| Suggestion row, history | "History" | [Address field](address-field.md#41-the-rules) G9; sketches 2 | **not built, no code** (row built as above) | | `rotate-ccw-clock` | |
| Suggestion row, search engine | "Suggestion from" and the engine | [Address field](address-field.md#41-the-rules) G9 | **not built, no code** | | `search` | |
| Enter line | What Enter will do | [Address field 4.2](address-field.md#42-the-enter-line-and-what-happens-with-no-match); sketches 2 | **not built, no code** | | `search` | |
| Mark "in use" on a tab | Camera or microphone in use (in the tab's name) | [Permissions](permission-prompts.md) PI3; [tabs](tabs.md) TB10; sketches 1 | **not built, no code** | | `video` | Microphone alone has no name; candidate `mic`. Beside the site button the mark is words (PI2) |
| New tab page, pin a site | "Pin a site" | Sketches 5 | **not built, no code** | | `plus` | |
| New tab page, blocked line | What was blocked | [Settings](settings.md) EG5; sketches 5 | `start_view.rs` `new_tab` | | `shield` | |
| Window, minimise | "Minimise" | `main-window.md` section 5 | **not built, no code** (the system's title bar) | | `minus` | #546 |
| Window, maximise | "Maximise" | `main-window.md` section 5 | **not built, no code** (the system's title bar) | | `square` | #546 |
| Window, close | "Close" | `main-window.md` section 5 | **not built, no code** (the system's title bar) | | `x` | #546 |
| Failed page heading | The page could not be loaded | [A broken site](broken-site.md) section 5; `main-window.md` section 5 | **yes**: `notice_view.rs` `page` | Lucide, 28, above the heading. Quiet colour; the text's in high contrast. No name. A warning's page has `triangle-exclamation-point` there | `circle-exclamation-point` | Formerly `circle-alert` |
| Tab of a failed page | The page could not be loaded | [A broken site](broken-site.md) section 5; `main-window.md` section 5 | **yes**: `tab.rs` `own_icon` | | `circle-exclamation-point` | |
| Line under the toolbar, information | An information mark | [A broken site](broken-site.md) NM3; `main-window.md` section 5 | **yes**: `notice_view.rs` `line` | Lucide, 16. Quiet colour; the text's in high contrast. No name | `info` | NM3: carries no meaning |
| Sidebar, the Library | Bookmarks; History; Downloads | [Settings](settings.md) EL2; `main-window.md` section 5 | **yes**: `sidebar_view.rs` `face` | Lucide, 17 (15 in a narrow window). Quiet colour; the text's on the shown page and in high contrast | `bookmark`, `rotate-ccw-clock`, `download` | #548 |
| Sidebar, Settings categories | The seven categories | [Settings](settings.md) EL2; `main-window.md` section 5 | **yes**: `sidebar_view.rs` `face` | As above | `sliders-horizontal`, `shield`, `search`, `palette`, `keyboard`, `person-wheelchair-mobility`, `info` | #548. The accessibility one is formerly `accessibility` |
| Settings filter | "Only settings that can send something" | [Settings](settings.md) EF11 | **yes**: `settings_view.rs` | 15, beside the words | `funnel` | #548. Formerly `filter` |
| Row that opens further; list that opens | Opens more | `main-window.md` section 5 | **yes**: `settings_view.rs` | 15 | `chevron-right`, `chevron-down` | #548. The row and the list are named by their words |
| Folder | A bookmark folder | `main-window.md` section 5 | **yes**: `bookmarks_view.rs` `line` | Lucide, 16, in a 32 x 32 square; before it `chevron-down` or `chevron-right`, 16 | `folder` | The row is named by the folder's name |
| Row menu | More actions ("More for " and the row's name) | [Bookmarks](bookmarks.md) BK7; [history](history.md) HI4; [downloads](downloads.md) DL8; sketches 8 | **yes**: `bookmarks_view.rs`, `history_view.rs`, `download_view.rs` `dots` and `line` | Lucide, 16, in a 30 x 30 button | `ellipsis` | |
| "Open in a new tab" | Open in a new tab | [History](history.md) HI4; sketches 8 | **yes**: `history_view.rs` `line` | Lucide, 16, in the row's menu | `external-link` | |
| Downloaded file, its kind | None: the file's name says it | `main-window.md` section 5; sketches 8 | **yes**: `download_view.rs` `kind_of` | Lucide, in the square at the start of the row. A text or PDF file; an archive; any other | `file-text`, `archive`, `file` | By the end of the name |
| Panel, clear the site's data | "Clear this site's cookies and data" | [Site button](site-button.md) SD2; sketches 3 | **yes**: `site_view.rs` `rows` | Lucide, 15, before the words. Button colours | `trash` | #552, #2876 |
| Panel, settings for all sites | "Settings for all sites" | [Site button](site-button.md) SD8; sketches 3 | **yes**: `site_view.rs` `rows` | Lucide, 15, before the words. Button colours | `settings` | #552 |
| Permission question, what is asked for | None: the sentence says it | [Permission questions](permission-prompts.md) PQ5; sketches 4 | **yes**: `question_view.rs` `card` | Lucide, 18, `text` | `map-pin`, `video`, `mic`, `bell`, `clipboard` | Camera and microphone together have `video` |
| Downloads row, try again | "Try again" | [Downloads](downloads.md) DL8; sketches 8 | **yes**: `download_view.rs` `row` | Words; no icon | `rotate-cw` | As drawn (#549) |
| Cookies | Cookies and site data | `main-window.md` section 5 (palettes page) | **not built, no code** | | `cookie` | |

The two names used only in the layouts that were set aside (`panel-left`, `notebook-pen`) are left out: nothing in them is built.

## Drawn shapes that are not icons

These are plain bars and lines. No icon set replaces them.

| What | Where | Colour and size |
| --- | --- | --- |
| Line while a page loads | `notice_view.rs` `loading_bar` | `ring`, 2 high |
| Download progress line | `download_view.rs` `line` | `ring`, 3 high |
| Bar on the shown tab | `tab_view.rs` `tab` | `text`, 3 high |
| Keyboard focus ring | `paint.rs` `ring` | `ring`, 2 wide |
| Text cursor in the fields of the browser's own pages | `bookmarks_view.rs`, `history_view.rs`, `settings_view.rs` | The character `\|` in `text` |

The window's only icon files are Lucide's, in `preck/shell/icons/`. The only other images it draws are the frames of the web page (`page_view.rs`).

## Icons of sites (favicons)

**The window shows no site icon today, and draws no stand-in from a library.**

- The engine offers one (`WebView::favicon`, `notify_favicon_changed`); the window does not use either.
- The engine still asks the site itself for `/favicon.ico` when a page names no icon (`maybe_fetch_fallback_favicon`, [the browser's own requests](../own-requests.md)). The blocker may stop it. This is a request to the page's own site, not to an icon service.
- Importing bookmarks skips the icons in the file (`bookmarks/html.rs`).
- The program sets no window icon (`app.rs` `run`, default `window::Settings`).

Where a site's icon is to appear, all **not built, no code**:

| Place | Spec reference | Without a stored icon |
| --- | --- | --- |
| Tabs | `main-window.md` section 2, sketch 1 | The plain shape of the specification |
| Suggestion rows under the address field | [Address field](address-field.md#41-the-rules) G2; `main-window.md` sketch 2 | "A plain shape" (G2); no Lucide name is settled |
| Lists and pinned sites on the browser's own pages | `main-window.md` sections 2 and 5 | As above |

The design's `globe`, `search`, `log-in`, `users`, `book-open` and `shopping-basket` stand for the icons of made-up sites. They are not interface icons and must not be shipped as stand-ins. A site's icon comes only from a visit to that site and is never fetched for a list or from a service.
