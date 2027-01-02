<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Sketches of the whole window

> **Replaced on 21 December 2026** by [the design of the main window](main-window.md), which wins where the two differ. The sketches below, and the page that can be pressed, are kept as a record and are not to be built from.

- **Status:** rough sketches for the owner and the team to look at. They are not a visual design and not a specification, and they decide nothing
- **Date:** 20 December 2026
- **Issue:** [#480](https://github.com/Preckster/project-sisu/issues/480); the nine open points it found are settled by [#485](https://github.com/Preckster/project-sisu/issues/485)
- **Builds on:** [the UX direction](../ux-direction.md) (#63) as the owner decided it on 10 December 2026; the specifications in this folder and [the first-run screen](../first-run.md); [the fresh look at the big browsers](fresh-look.md) of the same day as this page
- **Files:** fourteen SVG files in [`sketches/`](sketches), written by a small program in [`sketches/make/`](sketches/make) ([How the files are made](#how-the-files-are-made)); and one page that can be pressed, [`sketches/prototype/main-window.html`](sketches/prototype/main-window.html) ([A sketch that can be pressed](#a-sketch-that-can-be-pressed))

The direction and the specifications say in words how the interface is meant to be laid out. None of them shows the whole window, or its states side by side. This page does: fourteen sketches, in the order in which a person meets the things, each with what it shows, which specification it follows, and where the window of today differs much from it.

## In brief

| Question | Answer |
| --- | --- |
| What is here? | The main window; the address field with what it suggests; the site button's panel; a permission question; the new tab page; the menu; Settings; downloads, bookmarks and history; a page that failed to load; the first-run screen; a narrow window; the order of the keyboard; and, small, the two layouts that were set aside. |
| What do they follow? | The decided direction and the specifications. The words in a sketch are the specification's words. Where a sketch had to choose because no specification says, or two say different things, [the list of departures](#where-a-sketch-departs-from-a-specification) says so and why. |
| Is this what the window looks like today? | No. The sketches show the intended design. Under each one, **Today** says where the window on the development branch differs much. |
| Do the two protection modes look different? | Not in the main window. The mode is named in the site button's panel (sketch 3) and chosen in Settings (sketch 7) and on the first-run screen (sketch 10). What differs is what happens: in Privacy first a page without encryption opens only after the person agrees, and cookies go when the browser closes. |
| What did drawing them show? | Nine places where two specifications said different things or nothing was decided. All nine are [settled](#where-specifications-disagreed-or-something-was-undecided) by issue #485 and written into the specifications, and two [questions for the owner](#questions-for-the-owner) remain. |

## How to read them

- **Greys and boxes.** A shape stands for "a button is here". No colour, no artwork, no logo and no name is proposed: those are the owner's and are set late, in one place ([the direction](../ux-direction.md#7-decisions-for-the-owner), under its table of decisions). Where the title bar would name the browser it says "(name of the browser)".
- **Numbers in black circles** point at things. The numbered list under each sketch says what each is and which rule it follows.
- **Made up, to show the layout:** every number in a sketch (11 requests blocked, 214 requests on 37 sites, 45%, version 1.4.3), every name of a file, and the pages. The names of sites are the ones kept for documents (`example.org` and its like), and the three rows of sketch 2 are the ones that the address field's own drawing uses.
- **Each sketch is a text file** that holds its own title and a description in words. On this page the same description stands beside the picture, as its alternative text, and the caption and the numbered list say the rest.
- **Today** means the window on the development branch at commit `f4eac863c1`, as it was read in the code of `preck/shell`, in [`docs/shell.md`](../../shell.md) and in the pictures of [the pilot walk](../research-plan.md#74-what-a-walk-through-the-window-showed). The window was not run for this page.

## The sketches

### 1. The main window

![Sketch 1. A window with the system's title bar, a row of three tabs under it, one toolbar and the page. The toolbar holds Back, Forward and Reload, then the address field with the site button at its left end and the bookmark star at its right end, then the downloads button and the menu button. Below the window, the address field is drawn six more times, once for each state of the site button.](sketches/01-main-window.svg)

*The whole window with three tabs and a page, and under it the address field in each state of the site button. It follows the layout of [the direction](../ux-direction.md#52-layout) (section 5.2), [tabs](tabs.md), [the address field](address-field.md), [the site button](site-button.md), [bookmarks](bookmarks.md) and [downloads](downloads.md).*

1. The system's own title bar, with the page's title and then the browser's name. The row of tabs is under it and is its own part of the layout ([tabs](tabs.md), rule TB1; [the title bar](title-bar.md), section 5).
2. The tab that is shown has a bar along its top and its name in bold, so it is told by more than colour (TB3). Each tab has a button that closes it.
3. The button that opens a tab (TB4).
4. Back, Forward and Reload. Forward is greyed because there is nowhere to go forward to.
5. The site button, the first thing in the address field, always in the same place (rule SB1). Its shape and the number beside it say what is true of this page.
6. The address at rest: no `https://`, the name of the site in the strongest colour and the rest dimmer (rules D4 and D7).
7. The star, inside the right end of the field: one press keeps the page ([bookmarks](bookmarks.md), rules BK1 and BK2).
8. The downloads button, which is there only from the first download on, with its share in words and a line that fills (rule DL5).
9. The menu, at the right end (sketch 6).
10. The six states. A shield while blocking is on, with the number of requests blocked once there is one; a shield struck through while blocking is off for this site; a triangle and the words "Not secure" for a connection without encryption; a page for what is not from a site (rules SB2 to SB5). The last field shows the mark "Camera in use" with "Stop" ([permission questions](permission-prompts.md), rule PI2).

**Today:** Back, Forward and Reload are buttons with words. The site button stands between Reload and the address field, not inside it. The address is shown whole, with `https://`, in one weight. The button that opens a tab is at the right edge of the row. There is no menu button: the findings of the pilot walk say so as W1 ([#472](https://github.com/Preckster/project-sisu/issues/472)). The mark "Camera in use" has nothing to show yet, because the engine does not say when a camera is in use (TB10).

### 2. The address field, open, with what it suggests

![Sketch 2. The address field has the keyboard and holds the typed words rust bo. A list hangs from it, as wide as the field. Its first line says what Enter does: search with Qwant for the typed words. Under it are three rows from this computer, each with a title, an address and its kind in words at the right: Switch to tab, Bookmark, History.](sketches/02-address-field-suggestions.svg)

*The field while a person types. It follows [the address field](address-field.md), section 4, and [the direction](../ux-direction.md#54-the-address-field), section 5.4.*

1. The field has the keyboard, shown by the ring, and holds what was typed. The site button goes on describing the page that is on screen (rule SB8).
2. The Enter line says what Enter will do with the text, and names the engine. The drawing names Qwant, the default when it was made; since 1 January 2027 the default is Brave Search (decision 2).
3. Up to seven rows from the computer: open tabs, bookmarks, then history (rules G1, G5 and G6). Building the list sends nothing (G2).
4. Every row says its kind in words at its right-hand end (G9).

**Today:** bookmarks and visited pages are suggested ([bookmarks](bookmarks.md), rule BK11; [history](history.md), rule HI7). There is no Enter line and no search: words that are not an address are refused. Open tabs are not suggested.

### 3. The site button's panel

![Sketch 3. A panel hangs from the site button, under the toolbar, and covers the left part of the page. From top to bottom it has: the site's name and the host; a sentence on the connection; the switch that blocks ads and trackers on this site, the number of requests blocked, and the protection mode with a button that changes it; what this site may do; two steps for a site that is not working; and two last lines, for clearing the site's data and for the settings of all sites.](sketches/03-site-panel.svg)

*Everything about this site, in one place. The words are those of [the site button](site-button.md), section 5.1.*

1. The site's name, and the host the person is on.
2. The connection, in a sentence. "Encrypted" never says "safe" (rule SC4).
3. Blocking: the switch for this site, which reloads the page and says so first (SW3); the count, with "Show" for the list; and the protection mode with "Change mode". The box at the right shows the same line in the other mode: this line is where the panel names the mode.
4. What this site may do, each with its state in words and "Remove". The words of the state are those of [permission prompts](permission-prompts.md#82-the-rows), section 8.2, which replaced the ones the site button's specification drew.
5. "Site not working?", in two steps: turn blocking off here, and if that does not help, report it ([a broken site](broken-site.md), rule NR1).
6. Clearing this site's cookies and data, which asks first inside the panel (SD3), and the way to the settings for all sites (SD8).

**Today:** the panel is built ([`docs/shell.md`](../../shell.md#the-site-button-and-its-panel-issue-278)). "Clear this site's cookies and data" is not, because the engine cannot yet clear every kind of storage a site has.

### 4. A permission question

![Sketch 4. A small panel hangs from the site button and covers a strip at the left of the page under the toolbar. It says: example.org wants to know your location. Under the sentence are three answers drawn alike: Block, Allow this time, Always allow. A last line says that the answer can be changed later, in Site information. Beside the site button, in the address field, a label repeats the question: Use your location?](sketches/04-permission-question.svg)

*A site asks for the location. The words are those of [permission questions](permission-prompts.md), section 3.1.*

1. A label beside the site button repeats the question for as long as it is open.
2. The sentence names the site that asks (rule PQ7). The question hangs from the site button and never covers the middle of the page (PQ5).
3. Three answers of equal weight, none chosen in advance (PQ11). The two that allow wait half a second before they can be pressed (PQ10).
4. Where the answer can be changed later.

**Today:** built for the location and for notifications. The camera and the microphone have no question yet, because the engine never asks the window for them. With no place chosen, the question for the location has one more line that says so ([the location](../location.md)).

### 5. The new tab page

![Sketch 5. A new tab, in front of two others. The address field is empty, has the keyboard and says: Search or enter an address. The page under it has the heading Your sites, a button with a plus sign and the line: Nothing is here until you pin a site. Under that, two lines count what was blocked in the last 7 days and say that the count is kept on this computer and never sent anywhere.](sketches/05-new-tab-page.svg)

*What a new tab shows. It follows [the direction](../ux-direction.md#55-the-new-tab-page), section 5.5.*

The drawing is of the first page, before issue #2661. The page now has a drawn background, the tiles, a search field, two cards and "Customise this page" ([the direction](../ux-direction.md#55-the-new-tab-page), section 5.5).

1. The page opens with the cursor in the address field.
2. The site button has its plain form, a page, because this is not a page from a site (rule SB5). The star is there and greyed, because this page cannot be kept ([bookmarks](bookmarks.md), rule BK4).
3. The person's own sites, and none to begin with. Nothing is preset.
4. What was blocked in the last 7 days, which the switch "Cards" takes off the page.

**Today:** built as section 5.5 of the direction says.

### 6. The menu

![Sketch 6. The menu hangs from the button at the right end of the toolbar, which carries a dot because an update is waiting. Its first line says that version 1.4.3 has been downloaded and is installed at the next start. Then four groups: Open a new tab, New window, New private window; Bookmarks, History, Downloads; Zoom with a minus button, 100% and a plus button, Find in page, Print; Settings, About. Commands that have keys show them at the right. The menu is drawn complete; an entry whose command is not built yet is left out until it is.](sketches/06-menu.svg)

*The one menu. It follows [the menu's specification](menu.md), which takes its list from [the direction](../ux-direction.md#52-layout), section 5.2, and its labels and keys from [the commands](commands.md). The sketch is drawn complete: an entry whose command is not built yet is left out of the menu until it is (rule MN4).*

1. The menu button, the last of the toolbar (rule MN1). The dot means that an update has waited a few days, or is urgent (MN9; [the direction](../ux-direction.md#512-updates-and-attention), section 5.12).
2. The line that says so, in the words of [the browser's own requests](../own-requests.md) (its string `about_waiting`), at the top of the menu (MN8). It is there only while there is a line to say, and at most one.
3. Commands with the labels and the keys of the one table (MN2, MN3). "New window", "New private window", "Print" and "About" have no command yet, so they show no keys, and in the window they are left out until their commands are built (MN4).
4. Zoom as one row: smaller, the number, larger ([find and zoom](find-and-zoom.md), rule PZ1; MN6).
5. Settings and About. About is the last category of Settings ([settings](settings.md), section 5.7).

**Today:** there is no menu. Settings, Bookmarks and History open by their keys or by a typed address only; [#472](https://github.com/Preckster/project-sisu/issues/472) is mending that (W1). A second window, a private window and printing are not built.

### 7. Settings, with Privacy and protection open

![Sketch 7. Settings is a page in a tab. At the top it has its heading, a search field and one button that shows the settings that can send something from this computer. At the left is the list of the seven categories, with the button Put all settings back under it. To the right is the category that is shown, Privacy and protection: the two protection modes, User-friendly and Privacy first, each with its sentences, and under them the settings that the mode sets, each with one sentence that says what it does.](sketches/07-settings.svg)

*Settings with one category open: the one that holds the two protection modes. It follows [settings](settings.md), sections 3.1 and 5.2.*

1. The search field finds a setting by its words (rule EF1).
2. One button shows only the settings that can send something from this computer (EF11).
3. The seven categories, in a fixed order (EL3). The list is part of the page and not a panel of the window (EL2).
4. The protection mode is the first control (EP1). The sentences are the same as on the first-run screen (rule FM11 of [the first-run screen](../first-run.md)). The mode that may break sites says so on a line of its own.
5. What the mode sets, each setting with one sentence.
6. A setting changed by hand says so and can be put back.

**Today:** the page is built. In the picture of the pilot walk the two modes are drawn as tick boxes, not as the circles of a choice between two.

### 8. Downloads, bookmarks and history

![Sketch 8. Three parts, one under the other. First, the window with the downloads button in the toolbar and its panel open: two files, each with its name, the site it came from, its state in words and its buttons, and at the foot Show all downloads and Clear the list. Second, the Bookmarks page: a search field, the buttons New folder, Import and Export, and a list with one folder and three bookmarks, each with Edit and Delete, and a line that says what was deleted, with Undo. Third, the History page: a search field, the button Clear browsing data, and three visited pages, each with Delete and Delete all from this site.](sketches/08-downloads-bookmarks-history.svg)

*The three lists a person keeps. They follow [downloads](downloads.md), [bookmarks](bookmarks.md) and [history](history.md). The second and third parts show the page alone, under the name of its tab and its address.*

1. The downloads button, with the ring: it has the keyboard, and its panel hangs from it (rule DL6).
2. A row: the name, the site the file came from, the state in words, and the buttons that fit the state (DL8). A file is never opened by itself.
3. "Show all downloads" opens the page with every row (DL7). "Clear the list" empties the list and leaves the files.
4. Bookmarks is a page in a tab, `about:bookmarks` (rule BK5).
5. Search finds what has every word typed (BK8). "Import" and "Export" read and write an HTML file.
6. Each row has "Edit" and "Delete". A folder shows what is in it, indented.
7. Deleting acts at once and offers "Undo", in place of a question (BK7).
8. History is a page in a tab, `about:history` (rule HI4).
9. "Clear browsing data" opens one form with a time and a box for each kind of data (CL1).
10. "Delete all from this site" removes history only, and its name promises no more (HI6).

**Today:** all three are built. To bring bookmarks in, the path of the file has to be typed (W2 of [#472](https://github.com/Preckster/project-sisu/issues/472)).

### 9. A page that failed to load, and the line under the toolbar

![Sketch 9. Two parts. Above, a window whose page is one of the browser's own: the heading example.org could not be found, two sentences on what happened and what to try, and the buttons Try again, Report this site and Details. The address field keeps the address that failed. Below, a window in which one line stands between the toolbar and the page: This browser cannot play protected video yet, with a Close button.](sketches/09-page-failed.svg)

*Saying what went wrong, and saying what the browser cannot do. Both follow [a broken site](broken-site.md), sections 5 and 4.*

1. The address field keeps the address that failed, so that it can be read and corrected (rule NP8).
2. The site button has its plain form: this page is the browser's.
3. Four parts in one order: a heading that names the trouble and the host, what happened, what to try, then the buttons (NP2).
4. "Try again" comes first. "Report this site" stands where the fault may be the browser's (NP4). "Details" holds the engine's own words (NP5).
5. The line: one sentence in a row of its own between the toolbar and the page, covering nothing, until it is closed (NM3, NM5).

**Today:** the pages and the line are built in part. The engine does not yet tell a name that was not found from other failures, so this heading is not shown; the window says "This page could not be loaded." in its place (rules NP7 and NV3).

### 10. The first-run screen

![Sketch 10. Two windows side by side, the two steps of one screen. Step 1, Before you start: the privacy notice and the terms of use, each a box of words that a lawyer and the owner still have to write, each with a button that shows the full text, then a sentence on what accepting means, also still to be written, and the buttons Quit and Accept and continue, drawn alike. Step 2, Choose a protection mode: User-friendly and Privacy first, neither chosen, each with its sentences, a button that compares the two, and the buttons Quit, Back and Start browsing.](sketches/10-first-run.svg)

*What a person sees before the browser can be used: decisions 3 and 6. The words are those of [the first-run screen](../first-run.md), sections 5.1 and 6.1.*

1. Step 1 is a window of its own, not a tab (rule FL1). The short privacy notice is on the screen, and each full text is one press away (FN1, FN2).
2. The dashed boxes are places for words that are not written. They wait for a lawyer and the owner ([#172](https://github.com/Preckster/project-sisu/issues/172)); a release with a placeholder in it must fail its check (FN9).
3. "Quit" and "Accept and continue" are drawn alike, and neither is the default (FL3, FN3).
4. Step 2: two modes, neither chosen in advance, the same weight (FM2, FM3). The warning of Privacy first stands on a line of its own (FM4).
5. "Start browsing" with nothing chosen says what is missing (FM8).

**Today:** the screen is not built. A welcome page exists, and an option on the command line stands in for the hand-over to it.

### 11. A narrow window

![Sketch 11. Two parts side by side. At the left, the window at a little over half its usual width: five tabs at their least width and the edge of a sixth, the button that opens a tab still at the end of the row, and a toolbar in which the address field has shrunk to its least width and shows the whole name of the site with the rest of the address cut, and the downloads button has lost its words and shows only its line and its share, 45%. At the right, Settings in a window that is narrower still: the list of categories stands above the category, as one row that wraps.](sketches/11-narrow-window.svg)

*What gives way when the window is narrow, by [rule D12 of the address field](address-field.md#32-the-rules) (its part on the field's width). The widths are those of the sketch and were not measured in the window.*

1. Tabs share the row and are never narrower than 96 pixels; past that the row scrolls sideways, and the tab that is shown is brought into sight (rule TB2).
2. The button that opens a tab follows the last tab until the row is full, and from then on is fixed at the end of the row and does not scroll away (TB1, TB2). The sketch has more tabs than room, so it is fixed.
3. The address is cut from its end first, and the name of the site stays whole (rule D12). The field keeps room for at least 24 characters, about 200 pixels, down to the window's least width of 600 pixels.
4. The downloads button has lost its words and shows its line and its share, which is the first thing to give way (D12). Nothing else leaves the toolbar: the other buttons are whole at 600 pixels (D12). [Item 7 of the settled points](#where-specifications-disagreed-or-something-was-undecided).
5. In Settings the list of categories stands above the category, as one row that wraps ([settings](settings.md), rule EL2).

**Today:** not tried. No record says what the window does when it is this narrow.

### 12. The order of the keyboard, and the ring

![Sketch 12. The window with every control that can be there: three tabs, the button that opens a tab, Back, Forward, Reload, the site button, the address field, the zoom button, the star, the downloads button and the menu button; under the toolbar a line with a Close button, and under that the find bar with its field and three buttons; then the page. Numbers from 1 to 18 give the order in which Tab visits them. Forward is greyed and has no number: it is skipped. A thick ring is drawn round the address field, which has the keyboard. An arrow at the right, marked F6, joins the toolbar and the page.](sketches/12-keyboard-focus.svg)

*Here the numbers are the order in which Tab goes through the window. It follows [the commands](commands.md), section 4, which now holds the whole order (item 4 of the settled points).*

- **1 to 4:** each tab, then the button that opens one.
- **5 and 6:** Back and Reload. Forward cannot be pressed now, so Tab skips it, as a browser skips a greyed button.
- **7 to 10:** the site button; the address field, here with the ring; the zoom button, which is there only while the page is not at its usual zoom ([find and zoom](find-and-zoom.md), rule PZ5); the star ([bookmarks](bookmarks.md), rule BK1).
- **11 and 12:** the downloads button ([downloads](downloads.md), rule DL5), and the menu button, which ends the toolbar ([the menu](menu.md), rule MN1).
- **13:** the button of the line under the toolbar ([a broken site](broken-site.md), rule NK6).
- **14 to 17:** the find bar: its field, "Previous match", "Next match", "Close find bar" ([find and zoom](find-and-zoom.md), rule FP3).
- **18:** the page. From there Tab comes round to the first tab, and Shift+Tab goes the other way.

**F6** jumps between the interface and the page without stopping at each control. **The ring** is drawn on whatever has the keyboard, on every control, and is never covered by a panel of ours. A panel or a question, while it is open, keeps Tab inside it, and Escape or F6 leaves it in one press (rule SK2 of [the site button](site-button.md) and rule PK4 of [permission questions](permission-prompts.md)).

**Today:** this is the order that the window's code keeps (`Focus::order` in `preck/shell/src/focus.rs`), read and not run, without the menu button, which does not exist.

### 13 and 14. The two layouts that were set aside

<img src="sketches/13-set-aside-sidebar-first.svg" width="470" alt="Sketch 13. A layout that was rejected. A panel down the left side of the window holds everything: Back, Forward, Reload and the menu in one row, the address field under them, a list of pinned sites, a line that opens a new tab, and the list of tabs. The page fills the rest of the window.">

<img src="sketches/14-set-aside-workbench.svg" width="470" alt="Sketch 14. A layout that was not chosen. Tabs along the top and one toolbar, as in the main window, with one more button, Panels. A strip down the left edge has four buttons that open panels: bookmarks, history, downloads and notes. A status bar along the bottom shows the link under the pointer and the zoom.">

*For comparison only: the two alternatives of [section 6 of the direction](../ux-direction.md#6-two-alternatives), drawn small. **Sidebar first** (13) was rejected by decision 1, which rules out sidebars, side panels and tabs down the side. **Workbench** (14) was not chosen; its panels down the side fall under the same ruling. In the second sketch B, H, D and N stand for bookmarks, history, downloads and notes. Nothing on this page proposes either.*

## A sketch that can be pressed

[`sketches/prototype/main-window.html`](sketches/prototype/main-window.html) is the main window of sketch 1 as one page that can be pressed: tabs, the address field with what it suggests, the site button and its panel, a permission question, the downloads button, the menu, the zoom label, the find bar and the star. It is as rough as the sketches, in the same greys, and its words are theirs.

GitHub shows the file as text. To try it, download it from its page there and open it in any browser; it is one file, fetches no font, picture, script or style, and sends nothing. Its pages are pretend pages: no address typed into it is ever loaded.

What it adds to the drawings is what a press does:

- **The site button changes with the site.** Turning blocking off for a site strikes the shield through and takes the count away (sketch 1, the six states); the tab "Sign in" shows the triangle and "Not secure".
- **A question does not take the keyboard.** "Use my location" in the pretend page opens the question of sketch 4; the two answers that allow wait half a second; a press elsewhere, or Escape in the question, closes it with nothing remembered. The answer then stands in the panel as a row with "Remove".
- **Typing in the address field** shows the first line that says what Enter will do, and under it the pages that match, each with its kind in words (sketch 2). A name that does not exist gives the page of sketch 9.
- **The downloads button is there only while the list has something in it** (sketch 8).
- **Settings, Bookmarks, History and Downloads open in a tab, one of each in a window.** This is rule TB12 of [the tabs](tabs.md#2-what-we-do-and-why), which BK5, HI4, EL1 and DL7 share ([item 3 of the settled points](#where-specifications-disagreed-or-something-was-undecided)). What is on the four pages is in sketches 7 and 8, not in the prototype.
- **Tab stays inside an open panel and Escape leaves it in one press,** with the keyboard back on the button that opened it.

A box under the window says in words what each press did. Those sentences are the prototype's explanations, not words of the browser, except where they repeat a line of the window as it is built ("Bookmark kept: …", "Allowed this time for …").

It is not the browser and proves nothing about it: F6 and the keys with Ctrl belong to the browser the file is opened in, so the order of sketch 12 cannot be tried in it; the list of suggestions is plain buttons reached with Tab, where [the address field](address-field.md) reaches it with the arrow keys, and the menu is plain buttons too; and no screen reader has been run on it.

## Where a sketch departs from a specification

Where a sketch had to choose because no specification said, or two said different things, this page said so. The nine open points are settled in the specifications ([next section](#where-specifications-disagreed-or-something-was-undecided)), and the sketches now follow them. What is left:

| Sketch | What it does | Why |
| --- | --- | --- |
| 2 | Names Qwant in the Enter line | The address field's drawing says "Example Search", a stand-in; its section 6 and the first answer to decision 2 name Qwant. |
| 5 | Shows the site button as a page, and a greyed star | The direction's drawing of the new tab page has neither; rule SB5 of the site button and rule BK4 of bookmarks came later and say so. |
| 6 | Draws the menu complete, with four entries whose commands are not built | The menu's specification leaves an entry out until its command is built (MN4); the sketch shows the finished menu. |
| 7 | Puts the heading "Protection mode" above the two modes | Section 3.3 of the settings names the group so; its drawing in section 5.2 leaves the heading out. |
| 8 | Shows two rows in the downloads panel, and the button "Remove from the list" | The panel holds up to five (DL6); two are enough to show a row. The button's words are the window's own; rule DL8 says "Remove". |
| 11 | Chooses the widths | The specification gives the least width of the window (600 pixels) and the field's least width (about 200 pixels), and the sketch's units are not pixels. |

## Where specifications disagreed, or something was undecided

All nine were settled by issue [#485](https://github.com/Preckster/project-sisu/issues/485), following the recommendations that this page first gave, and are written into the specification each belongs to. The table says where. Item 7 gives the order in which things give way as the specification now states it; the window's own issue ([#472](https://github.com/Preckster/project-sisu/issues/472)) builds it, as it builds item 8.

| # | What | Where it showed | Settled | Written in |
| --- | --- | --- | --- | --- |
| 1 | **The menu was named by four documents and specified by none.** [Settings](settings.md) says "Settings" in the menu opens the page (rule EL1); [the browser's own requests](../own-requests.md) and [the updater](../updater.md) put a line in the menu and a dot on its button; [the direction](../ux-direction.md#52-layout) lists what is in it. The window had none when this was found. | Sketch 6 | **Settled.** The menu has a specification of its own: eleven entries in four groups, with the words and keys of the commands table; an entry whose command is not built is left out, not greyed; the line about an update stands at the top, at most one; the dot is for a waiting update after a few days and for an urgent one at once; and the keys inside the menu. | [The menu](menu.md), MN1 to MN13 |
| 2 | **The star on a page that cannot be kept.** [Bookmarks](bookmarks.md) says the star is there, greyed (rule BK4), and is the stop of Tab after the field (BK1). The drawings of the address field and of the site button left it out on such pages, and the address field's drawing left it out while the field has the keyboard. | Sketches 2, 5, 7 and 9 | **Settled.** The star is kept in every state, greyed on a page that cannot be kept. Both drawings are brought into line. | [Address field, section 3.1](address-field.md#31-two-forms); [site button, section 3.1](site-button.md#31-four-appearances) |
| 3 | **Where a page of the browser's own opens.** Bookmarks, History and Settings each said there is one in a window, and that asking for it brings that tab forward (rules BK5, HI4 and EL1). [Downloads](downloads.md) said only that Ctrl+J opens it "in this tab" (DL7). | Sketch 6, where the four stand side by side | **Settled.** One sentence for all four: each shows in the tab that is in front, or the tab that already shows it is brought forward; DL7 joins the other three. | [Tabs, TB12](tabs.md#2-what-we-do-and-why); [downloads, DL7](downloads.md#2-what-we-do-and-why) |
| 4 | **The order of Tab was written down in two lengths.** Section 4 of [the commands](commands.md) listed the tabs, the button that opens one, Back, Forward, Reload, the address field and the page. Later specifications add the site button, the zoom button, the star, the downloads button, the line's buttons and the find bar, and the window's code has them all. | Sketch 12 | **Settled.** Section 4 of the commands holds the order of the window's code, with the menu button at the end of the toolbar, so that one page holds it. | [Commands, section 4](commands.md#4-f6-and-the-order-of-the-keyboard) |
| 5 | **Where the button that opens a tab stands.** After the last tab in the direction's drawing; "at the end of the row" in rule TB1; at the right edge of the row in the window of today. | Sketch 1 | **Settled.** After the last tab until the row is full, and from then on fixed at the end; TB1 says so, in line with TB2. | [Tabs, TB1 and TB2](tabs.md#2-what-we-do-and-why) |
| 6 | **The downloads button: a shape or words.** The direction draws a shape; rule DL5 gives it words and a share ("Downloads 45%"). | Sketches 1 and 11 | **Settled.** Words and its share, as DL5 says. | [Downloads, DL5](downloads.md#2-what-we-do-and-why) |
| 7 | **A narrow window.** Rule D12 keeps the address field at least 24 characters wide and said that "other buttons give way first". Which buttons, in which order, and how narrow the window may get, no specification said. | Sketch 11 | **Settled.** The downloads button loses its words first, then what stands beside the site button gives way as PI8 says, then the address is cut; no button is left out, moved or cut off at the window's least width of 600 pixels, and the field keeps about 200 pixels. The figures are those that the mending of W1 of #472 (pull request [#481](https://github.com/Preckster/project-sisu/pull/481)) is held to: that pull request was not merged when this page was written, so the order is the one the issue gives, and the figures stay judgements until it is. | [Address field, D12](address-field.md#32-the-rules) |
| 8 | **Back, Forward and Reload: words or shapes.** The direction draws shapes, and its section 8 foresees buttons that are only a shape, each with a tooltip. The window of today has words. | Sketch 1 | **Settled.** Shapes drawn as plain lines, as the four shapes of the site button are, each with its word as its name and its tooltip. The window's own issue builds them. | [Commands, note 21](commands.md#3-what-the-notes-say) |
| 9 | **The bookmarks bar.** The direction shows it on the new tab page only (section 5.2); [bookmarks](bookmarks.md) says there is none yet and calls it a follow-up (rule BK10). | Sketch 5, which draws none | **Settled.** No bookmarks bar until people ask for it; BK10 stays a follow-up. | [Bookmarks, BK10](bookmarks.md#2-what-we-do-and-why) |

Not sketched, because nothing specifies them yet: the first page of a private window, and the mark on a tab that uses the camera or the microphone.

## Questions for the owner

Two. Neither holds up any work.

1. **Should closing the last tab go on closing the window?** Our rule says yes ([tabs](tabs.md), rule TB5), as Firefox and Chrome do on Windows and Linux. Edge changed this month: it now asks whether to go on using the browser, and has a setting that keeps the window open ([the fresh look](fresh-look.md#2-what-was-read-and-what-it-means-for-us)). **Recommendation:** leave it as it is, and let the first sessions with people show whether anyone loses a window that way ([the research plan](../research-plan.md)). "Reopen the last closed tab" reopens a tab and nothing else ([the commands](commands.md), note 12), so a window closed this way does not come back; if people lose windows, that is the thing to mend first.
2. **Is there a person with a Windows 11 machine who can try the tabs in the title bar by hand?** Every sketch keeps the system's title bar with the row of tabs under it, as the trial of #80 concluded, so our window is one row taller than those of Chrome, Edge and Firefox, which put their tabs in the title bar ([the title bar](title-bar.md), In brief). Moving ours waits for one thing that no program can do: [ten things to try by hand](title-bar.md#6-what-a-person-must-try-by-hand) on such a machine. **Recommendation:** keep the title bar until someone has, which costs nothing and is safe.

## What the fresh look added

[The note](fresh-look.md) is short. Nothing in it changes the decided direction. It sharpened four things that the sketches draw: a menu short enough to need no search of its own (6), a toolbar button that is there only once there is something for it (1), one button for everything about the site (1 and 3), and a suggestion that says its kind in words (2). It is also where question 1 above comes from.

## How the files are made

The sketches are written by a program, so that they stay alike and a change to one word is a change in one place:

```console
$ node docs/design/ux/sketches/make/make.mjs
$ node docs/design/ux/sketches/make/make.mjs --check
```

The first line writes the fourteen files; the second fails if a file is not what the program writes. It needs Node and nothing else, and asks no server for anything. [`kit.mjs`](sketches/make/kit.mjs) draws boxes, words and the window's frame; [`window.mjs`](sketches/make/window.mjs) and [`pages.mjs`](sketches/make/pages.mjs) hold the sketches. No check of the repository runs it: change the program, run it, and look at the pictures.

The page that can be pressed is written by hand, in one file with its style and its script inside it. The program does not write it, so a word changed in a sketch has to be changed there too.

## Assumptions and limits

- **Nobody outside the team has seen these.** They are one person's reading of the specifications, drawn so that others can disagree with something they can point at.
- **Sizes are not measured.** A sketch is 960 units wide and its text is a guess at widths; where a width matters (sketch 11) the page says so.
- **Words were copied by hand** from the specifications into the program. A specification that changes its words leaves a sketch behind, and nothing checks that.
- **Today's window was read, not run:** the code at the commit named above, `docs/shell.md`, and the pictures of the pilot walk. `docs/shell.md` still lists as missing several things that have been built since, so the code was preferred where the two differ.
- **No picture of another browser is here,** and none was copied from. What other browsers do is in words, in [the direction](../ux-direction.md) and in [the fresh look](fresh-look.md).
- **The settled points are judgements.** They follow the recommendations that the first version of this page gave, and the questions for the owner are the same kind of thing.
