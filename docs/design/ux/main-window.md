<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The main window: the design

- **Status:** the design path for the interface for now, decided by the owner on 21 December 2026
- **Issue:** [#543](https://github.com/Preckster/project-sisu/issues/543)
- **Replaces:** [the greyscale sketches](sketches.md) of issue #480
- **Built by:** issues #537, #538 and #544 to #555, named beside each part below

## Contents

1. [How to read it](#1-how-to-read-it)
2. [The pictures](#2-the-pictures)
3. [The greys and the roles of the palettes](#3-the-greys-and-the-roles-of-the-palettes)
4. [Measures](#4-measures)
5. [Icons](#5-icons)
6. [Rules the design changes](#6-rules-the-design-changes)
7. [Where the design is not followed as drawn](#7-where-the-design-is-not-followed-as-drawn)
8. [What the pictures do not draw](#8-what-the-pictures-do-not-draw)

## 1. How to read it

- **The design wins** where it differs from an earlier specification or sketch. The pull request that builds a part changes the specification of that part, as the table of [section 6](#6-rules-the-design-changes) says.
- **The drawn words win.** A drawn label, heading or sentence replaces the specified one, and the building issue changes the specification in the same pull request. [Section 7](#words) lists them and says what is kept beside them.
- **What the design does not show stays as specified:** keys, names for screen readers, wording rules for words it does not draw, what is sent.
- **For every part of the window:** names and roles in the accessibility tree stay as specified; every control can be reached by key and shows the ring; a press area is at least 24 by 24 logical pixels even where the drawing is smaller; it works at 600 pixels wide, at 100%, 150% and 200% scale, and in the high-contrast variant.
- **The drawings are grey on purpose.** The colours come from the palettes. [Section 3](#3-the-greys-and-the-roles-of-the-palettes) says which role each grey stands for.
- **The black numbered circles and the text under each window** explain the picture. They are not part of the window. A "Today" line in that text speaks of the day the picture was made.
- **The sites, names, numbers, dates and the version "1.4.3" are made up.** The grey bars in a page stand for a page's text.

## 2. The pictures

### Prototype

![The prototype. A browser window with a tab group named Research, the tabs Example Domain, rust books - Qwant, Sign in and Blue room, a toolbar with Back, Forward, Reload, an address field with a shield, the number 11 and a star, and the menu button with a dot. Under the window, buttons that switch the six states of the site button.](main-window/prototype.png)

The design also has a page that can be pressed; this is how it opens. Its file is not in the repository. **Not part of the browser:** its heading, the buttons "Wide, 1180 px" and "Narrow, 820 px", the pretend page with "Use my location" and "Download report-2026.pdf", the buttons for the six states, the box that says what a press did, and the list "Things to try". The window in it is that of the pictures below. The older [page that can be pressed](sketches/prototype/main-window.html) is replaced.

### Palettes

![The palettes Fjord, Birch and Aurora, each light and dark, and Kaamos, dark only. Each shows its twelve roles with their values and a sample of tabs, address field, buttons, switch and marks. Then a sample of a settings page on black, and six tab group colours.](main-window/palettes.png)

Four palettes of twelve roles each (Background, Surface, Raised, Border, Text, Muted text, Accent, On accent, Success, Warning, Danger, Info), six tab group colours shared by all four (blue, green, orange, purple, pink, teal), and a sample of a settings page in Kaamos. Fjord is the usual one and follows the system's light or dark. The values are built into [`palette.toml`](../../../preck/shell/palette.toml) by #544; the choice in Settings is #550.

### 1. The main window

![Sketch 1. The main window with tabs in the title bar, a tab group, the toolbar and a page, and under it the address field in the six states of the site button.](main-window/01-main-window.png)

- **Title bar (#546, group #538):** the group label "Research" on a band of its colour with its two tabs; flat tabs with the site's icon and name; the shown tab raised, bold, with its close button; a thin line between tabs that are not shown; the camera mark on "Blue room"; the button that opens a tab; Minimise, Maximise and Close.
- **Toolbar (#545):** Back, Forward (greyed), Reload; the address field with the site button (shield and count) at its left and the star at its right; the downloads button, "Downloads 45%" and its line; the menu button.
- **Six states of the field (#545):** shield with the count; shield; shield struck through ("Blocking off"); triangle and "Not secure"; page ("Not from a site", star greyed); the mark "Camera in use" with the button "Stop".

### 2. The address field while a person types

![Sketch 2. The address field holds the words rust bo, and a list under it has the line that says what Enter will do and three rows, each with an icon, a title, an address and its kind.](main-window/02-suggestions.png)

The field with the ring; the list as wide as the field; the Enter line, "Enter: search with Qwant for “rust bo”" (the default when the drawing was made; since 1 January 2027 it is Brave Search), on a raised row; rows of icon, title, address with the site name strong, and the kind at the right ("Switch to tab", "Bookmark", "History"). Built by #551.

### 3. The site button's panel

![Sketch 3. The panel of the site button: the site's name, the connection, the switch for blocking, what the site may do, two steps for a site that does not work, clearing the site's data and the settings for all sites. Beside it, the line of the protection mode in the other mode.](main-window/03-site-panel.png)

Heading and host; the connection; "Block ads and trackers on this site" with a switch, "Changing this reloads the page.", the count with "Show", the protection mode with "Change mode"; "What this site may do" with a row and "Remove"; "Site not working?" with its two buttons; "Clear this site’s cookies and data" and "Settings for all sites", each with an icon. The box at the right is the same line in the other mode. Built by #552.

### 4. A permission question

![Sketch 4. A label beside the site button reads Use your location?, and a question hangs from it with the buttons Block, Allow this time and Always allow.](main-window/04-permission-question.png)

The label "Use your location?" in the field; the question with an icon of its kind, the sentence with the host, three buttons of equal width, and "You can change your answer later, in Site information." Built by #552.

### 5. The new tab page

![Sketch 5. A new tab: the address field has the keyboard, and the page has Your sites, a dashed tile with a plus sign, and the line that counts what was blocked.](main-window/05-new-tab.png)

The tab's own icon (a plus sign); the field empty, with "Search or enter an address" and the ring; "Your sites", a dashed tile "Pin a site", "Nothing is here until you pin a site."; a dividing line; a shield, "Blocked in the last 7 days: 214 requests." and "Counted on this computer. Never sent anywhere." Built by #552. The picture also says "on 37 sites", which is left out: counting each site once over several days would need its name to be kept. The tile waits for pinning.

### 6. The menu

![Sketch 6. The menu with a box about an update, the button Restart now, and eleven entries in four groups, each with an icon and, where it has one, its key.](main-window/06-menu.png)

The dot on the menu button; the box of the update line with "Restart now"; Open a new tab, New window, New private window; Bookmarks, History, Downloads; Zoom with minus, "100%" and plus, Find in page, Print; Settings, About. An icon before each, the key at the right. Built by #547; a second and a private window are #554, printing is #555. An entry that is not built is left out (MN4).

### 7. Settings

![Sketch 7. Settings with a sidebar of Library and Settings, a search field, a filter button, the two protection modes and cards of settings with lists, a switch and arrows.](main-window/07-settings.png)

The sidebar, "Library" (Bookmarks 24, History, Downloads 3) over "Settings" (General, Privacy and protection, Search, Appearance, Keyboard, Accessibility, About 1.4.3); "Search settings" and "Only settings that can send something"; the category's title and sentence; "Protection mode" as two circles of one choice; "What this mode sets" with three lists and "Changed by you" with "Put back"; "Blocking" with a switch and two rows with an arrow, "Sites where blocking is off" and "Clear browsing data". Built by #548; the choice of palette on "Appearance" is built by #550: four circles with a name, a sentence and four squares of the palette, as the design has no drawing of that page.

### 8. Downloads, bookmarks and history

![Sketch 8. Four windows: the downloads button with its panel, and the pages Bookmarks, History and Downloads, which share the sidebar with Settings.](main-window/08-library.png)

- **Panel of the downloads button:** two rows with a file icon, name, host and state, a line for a running one, buttons to pause and cancel, or "Open" and show in folder; "Show all downloads", "Clear the list", "The files stay where they are." (#549)
- **All three pages:** the shared sidebar (#548), a search field, a title, one sentence and the page's buttons (#549).
- **Bookmarks:** "New folder", "Import", "Export"; "Bookmarks bar" and "Other bookmarks" as cards with their counts; a folder that opens in place; a button with three dots on each row; the bar "Deleted: Rust news" with "Undo".
- **History:** "Clear browsing data"; days as headings; the time before each row; three dots and a cross on each row; the row's menu "Open in a new tab" and "Delete all from this site".
- **Downloads:** "Clear the list", "Open folder"; "In progress" and days with their counts; per state: pause and cancel, "Open", show in folder, "Try again", three dots. The toolbar button shows its share and line only.

### 9. A page that failed, and the line under the toolbar

![Sketch 9. A page that says nowhere.example could not be found, with three buttons; and a window with a line under the toolbar about protected video.](main-window/09-failed-page.png)

An icon of its own on the tab and above the heading; heading, what happened, what to try, "Try again" with an icon, "Report this site", "Details" (#552). The line: an information icon, one sentence, "Close", on a surface of its own with a border under it. Built by #552.

### 10. The first-run screen

![Sketch 10. Two windows with no tabs: step 1 with the privacy notice and the terms as places for text, and step 2 with the two protection modes, neither chosen.](main-window/10-first-run.png)

A title bar with the three window buttons only; "Step 1 of 2", "Before you start", two texts with "Show the full text", three dashed places for words that are not written, "Quit" and "Accept and continue" drawn alike; "Step 2 of 2", "Choose a protection mode", the two modes in one card, "Compare the two", "Quit", "Back", "Start browsing". Built by #553.

### 11. A narrow window

![Sketch 11. A window 600 pixels wide whose tabs scroll and whose downloads button shows only its share, and a narrow Settings page with the sidebar as rows above the page.](main-window/11-narrow.png)

At 600 pixels: tabs at their least width that scroll, the folded group "Shop 2" as one label, the button that opens a tab fixed at the end, the address cut at its end, the downloads button as "45%" and its line. In Settings the sidebar becomes rows that wrap above the page, "Library" first, then a dividing line under all of them. Built by #545, #546, #538 and #548.

### 12. The order of the keyboard

![Sketch 12. The window with every control, numbered 1 to 18 in the order of the Tab key, with a zoom button, a line under the toolbar and the find bar.](main-window/12-keyboard-order.png)

The order of [the commands, section 4](commands.md#4-f6-and-the-order-of-the-keyboard), unchanged. It also draws the zoom button "125%" inside the field, before the star; the line under the toolbar; and the find bar with "Find in page", "Previous match", "Next match" and "Close find bar". The find bar and the line run from edge to edge under the toolbar, each with a thin line below it; the line is on the surface, the bar on the background, and their buttons have an edge. In a window narrower than 640 logical pixels the buttons of the bar become signs, and they go to a second row only below 360 ([rule FP3](find-and-zoom.md)).

### 13 and 14. Set aside

<img src="main-window/13-set-aside-sidebar-first.png" width="470" alt="Sketch 13, rejected: a panel down the left side holds the navigation, the address field and the tabs.">

<img src="main-window/14-set-aside-workbench.png" width="470" alt="Sketch 14, not chosen: a strip of panel buttons down the left edge and a status bar.">

**Both stay set aside** (decision 1 of [the direction](../ux-direction.md#7-decisions-for-the-owner)). Nothing in them is built: no panel down the side, no tabs down the side, no "Panels" button, no status bar. The sidebar of sketches 7 and 8 is a part of the browser's own pages and not a panel of the window.

## 3. The greys and the roles of the palettes

| Grey in the drawings | Where | Role |
| --- | --- | --- |
| `#ececec` | the title bar; the chosen row of the sidebar, the highlighted suggestion | Raised |
| `#ffffff` | the toolbar and the page; the shown tab, menus, panels, buttons, the focused field | Background |
| `#f6f6f6` | the address field, search fields, cards, the line under the toolbar, the update box | Surface |
| `#dcdcdc` | dividing lines; the edges of the address field, cards and the site button; the empty part of a progress line | Border |
| `#bdbdbd` | the edges of buttons, lists, menus and panels; the line between tabs; the edge of the window | Border |
| `#1c1c1c` | text and icons | Text |
| `#1c1c1c` | the ring | Accent (decided with #544) |
| `#1c1c1c` with `#ffffff` | a switch that is on, the chosen circle, a progress line, the dot on the menu button | Accent with On accent. The drawings have them in the text's grey; the palettes page draws a switch and the main button in Accent |
| `#1c1c1c` with `#ffffff` | the bar "Deleted: …" with "Undo" | Text as the ground, Background for the words |
| `#595959` | the dimmer part of an address, second lines, keys, headings of the sidebar | Muted text |
| `#7a7a7a` | the edge of an unchosen circle and of a dashed box | Muted text |
| `#8a8a8a` | the edge of "Undo" on the dark bar | Border |
| `#a3a3a3` | a button that cannot be pressed | the disabled colour of `palette.toml`, which #544 sets |
| `#dbe4fb` with `#1d4ed8`, `#fbe3d6` with `#b03a0a` | the tab groups | the group colours of the palettes page |

Success, Warning, Danger and Info are not used in the drawings of the window. Nothing may rest on them alone: "Not secure" stays words and a shape.

## 4. Measures

In logical pixels, from the numbered pages. A radius is that of a corner. #544 puts the sizes in `palette.toml`.

### Text and corners

| What | Size |
| --- | --- |
| Text | 13, line height 1.45, typeface Inter |
| Small text: second lines, keys, sidebar headings, tabs, buttons in the field | 12 |
| Headings: of a browser page and of a step or a failed page / of the new tab page / group of settings / panel | 20 / 18 / 14 / 16, weight 600 |
| Bold: shown tab, site name in the address, labels of headings | weight 600; a row's title 500 |
| Radius: cards, menus, panels, lists of suggestions | 12 |
| Radius: address field, search fields, the "Undo" bar | 10 |
| Radius: buttons, tabs, menu rows | 8 |
| Radius: small buttons in the address field | 6 |

### Title bar and tabs (#546)

| What | Size |
| --- | --- |
| Row | 5 above and below, 6 at the left; about 42 high (the prototype: at least 44) |
| Tab | 30 high, 96 to 224 wide; padding 10 left and 4 right (10 without a close button); gap 8 |
| Shown tab | shadow `0 1px 3px` black at 16%, with the graphics card only: the software renderer lays it over the tab again with each redraw |
| Tab icon / close button / its cross | 14 / 22 (press area at least 24) / 12 |
| Line between tabs | 1 by 16 |
| Button that opens a tab | 28; icon 16 |
| Window buttons | 32; icons 12 to 15; 8 before them and 6 after |
| Gap between tabs / inside a group | 4 / 2 |
| Group | band with 2 around, radius 10; label 26 high, 12 bold, 10 at each side, no wider than a tab; a folded label is 30 high, has the pale colour behind it and no band. In high contrast an edge takes the place of the colour ([tab groups](tab-groups.md), GR12) |

### Toolbar and address field (#545)

| What | Size |
| --- | --- |
| Toolbar | padding 6 above and below, 8 at the sides; gap 4; a line of 1 under it |
| Back, Forward, Reload, menu | 32; icons 17, 17, 16, 18 |
| Address field | 36 high, padding 4 at each side, gap 8, edge 1; with the keyboard, 2 of ring |
| Site button | 26 high, padding 7, gap 5, icon 15, text 12 bold |
| Star | 26; icon 16 |
| Zoom button in the field | 24 high, padding 8 |
| "Stop" | 24 high, padding 8 |
| Downloads button | 32 high, padding 10 at the sides; a line 3 high, 9 in from each side and 4 up |
| Dot on the menu button | 7, with 2 of Background around, 3 from the top and right |

### Panels, menu and pages

| What | Size |
| --- | --- |
| Panel under the toolbar | 6 below it; shadow `0 8px 28px` black at 16% |
| Width: site panel / question / menu / downloads panel / a row's menu | 440 / 420 / 330 / 400 / 220 |
| Section of a panel | padding 12 by 16, gap 8, a line of 1 between sections |
| Suggestion row | 38 high, padding 12 at the sides, list padding 6 |
| Menu row | 34 high, padding 10, gap 12; the zoom row 38; a line with 6 above and below |
| Button | 30 high, padding 12; 36 high and 16 at the sides on the first-run screen; 36 high for the question and the filter |
| Switch | 40 by 22, knob 18 |
| Circle of a choice | 18, edge 2 |
| A row's menu | rows 34 high, padding 10, gap 10 |
| Sidebar (#548) | 226 wide, padding 14 by 10, a line of 1 at its right |
| Sidebar row | 34 high, padding 12, gap 10, icon 17, radius 8, 1 between rows |
| Narrow sidebar entry | 30 high, padding 9, gap 6, icon 15, 2 between entries; the narrow page's padding is 16 above, 22 at the sides and below |
| Browser page | padding 18 by 30; search field 36 high; 20 under the search |
| Card | edge 1, a line of 1 between rows |
| Row padding: a mode, a running download on the page / a setting / a bookmark, a history entry, another download | 12 by 14 / 11 by 14 / 10 by 14 |
| Icon buttons in rows (pause, cancel, show in folder, three dots, cross) | 30, 4 between them |
| Zoom minus and plus / "100%" / "Undo" | 28 / 28 high, padding 9 / 28 high |
| File icon's box | 32, radius 8, edge 1 |
| Progress line in rows | 4 high (that of the toolbar button is 3) |
| Icons: menu row / chevron of a list / arrow of a row / information line / blocked line on the new tab page / failed page | 16 / 15 / 16 / 16 / 18 / 28 |
| Find bar (#552) | field 220 by 30, radius 8, gap 10 |
| List in a settings row | 200 wide, 32 high |
| Failed page / new tab column | at most 600 / 620 wide, centred |
| New tab tile | 72, dashed edge, radius 12, icon 22 |
| Line under the toolbar | padding 7 above and below, 18 left, 10 right, gap 10 |

The prototype and sketch 12 differ in small ways, and the numbered pages above are followed: the prototype's tab name is 13 and its star 28; its toolbar icons are 18, its toolbar gap 6, its dot 8, its window buttons 34 by 28 and the weight of its site name 700; sketch 12 draws the toolbar and the line under it a little taller, to make room for the numbers.

## 5. Icons

Lucide (ISC licence), by name in Lucide's repository on 22 December 2026. The former name is in brackets where Lucide renamed an icon; which version is vendored is #537's to say, in its list of icons.

| Where | Lucide name |
| --- | --- |
| Close a tab, the window, the find bar; cancel; delete a history row | `x` |
| Open a new tab (row and menu); pin a site; larger zoom; the "New tab" tab | `plus` |
| Minimise; smaller zoom | `minus` |
| Maximise | `square` |
| Back / Forward / Reload and "Try again" | `arrow-left` / `arrow-right` / `rotate-cw` |
| Menu button | `menu` |
| Star | `star` |
| Site button: blocking on (also "Privacy and protection", the blocked line) / blocking off | `shield` / `shield-off` |
| Site button: not secure | `triangle-exclamation-point` (`triangle-alert`) |
| Site button: not from a site; a file of no other kind | `file` |
| Failed page and its tab | `circle-exclamation-point` (`circle-alert`) |
| Information line; About | `info` |
| Camera in use | `video` |
| Location question | `map-pin` |
| Search: fields, the Enter line, "Search", "Find in page" | `search` |
| Zoom (menu row) | `zoom-in` |
| Bookmarks | `bookmark` |
| History | `rotate-ccw-clock` (`history`) |
| Downloads; "Import" / "Export" | `download` / `upload` |
| New window / New private window | `app-window` / `eye-off` |
| Print | `printer` |
| Settings | `settings` |
| General / Appearance / Keyboard / Accessibility | `sliders-horizontal` / `palette` / `keyboard` / `person-wheelchair-mobility` (`accessibility`) |
| Filter "Only settings that can send something" | `funnel` (`filter`) |
| Rows that open further / open and closed folder or list | `chevron-right` / `chevron-down` |
| Folder / "New folder" / show in folder and "Open folder" | `folder` / `folder-plus` / `folder-open` |
| Row menu | `ellipsis` (`more-horizontal`) |
| "Open in a new tab" | `external-link` |
| Delete; clear data | `trash` (`trash-2`) |
| Pause | `pause` |
| A text or PDF file / an archive | `file-text` / `archive` |
| Cookies (palettes page) | `cookie` |
| In the pages set aside only (13 and 14) | `panel-left`, `notebook-pen` |

**Stand-ins for sites' icons, not interface icons:** `globe`, `search`, `log-in`, `users`, `book-open` and `shopping-basket` stand for the icons of the made-up sites on tabs, in suggestions and in lists. The browser shows a site's own icon, kept from a visit, and no icon is ever fetched for a list ([#537](https://github.com/Preckster/project-sisu/issues/537)). A site with none has the plain shape the specification names.

## 6. Rules the design changes

A rule changes in the pull request of the issue named. "Old" is the text or the gist of the rule today.

| Rule | Old | New | Issue |
| --- | --- | --- | --- |
| [Direction 5.2](../ux-direction.md#52-layout), [TB1](tabs.md#2-what-we-do-and-why), [direction, section 8, item 11](../ux-direction.md#8-what-the-minimal-window-of-55-should-already-respect) | "One row of tabs, under the system's title bar"; an ordinary title bar until it has been tried on Windows 11; "Do not draw a custom one yet" | The tabs sit in the title bar, on Linux too. An option brings the system's title bar back. The hand trial of [the title bar, section 6](title-bar.md#6-what-a-person-must-try-by-hand) is a condition of the first release | #546 |
| [Title bar, section 5](title-bar.md#5-what-to-do) | "Keep the system's title bar" for now | Move the row, with the conditions on names and high contrast kept | #546 |
| [TB2](tabs.md#2-what-we-do-and-why) | A tab is at most 220 wide | At most 224 | #546 |
| [TB3](tabs.md#2-what-we-do-and-why) | "Its name is bold, and it is raised out of the band of the tabs … In high contrast it has a bar along its top as well" (every tab had its close button) | Flat tabs with a thin line between; the shown tab is raised on Background, bold, with a shadow, and a bar in high contrast only. Its close button shows; the others show theirs when pointed at or reached by key | #546 |
| [Tabs](tabs.md), "Not here"; [direction 5.3](../ux-direction.md#53-the-tab-model) | Groups come later; none is built | Groups with a name and a colour on a band, folded to one label with a count | #538 |
| [TB10](tabs.md#2-what-we-do-and-why), PI3 | A tab in use says so in its name; a drawn mark is a follow-up | A camera mark drawn on the tab | #546 |
| [Commands, note 21](commands.md#3-what-the-notes-say) | Back, Forward and Reload are plain lines "described, not artwork" | The Lucide icons of section 5; names and tooltips unchanged | #537, #545 |
| [Site button 3.1](site-button.md#31-four-appearances) | "These are descriptions, not artwork. The look of the icons … is set late" | The Lucide icons; a button with an edge, 26 high, inside the field | #537, #545 |
| [SB10](site-button.md#32-the-rules); [direction, section 8, item 10](../ux-direction.md#8-what-the-minimal-window-of-55-should-already-respect) | At least 24, "preferably 32" | Buttons inside the field are drawn 22 to 26; the press area is at least 24 | #545 |
| [SB1](site-button.md#32-the-rules), [BK1](bookmarks.md#2-what-we-do-and-why) | The site button and the star are inside the field | No change of rule. The window of today has the site button outside; it moves in | #545 |
| [DL5](downloads.md#2-what-we-do-and-why) | Words, share and a line | Unchanged in words; drawn as a button with an edge, the share and line alone when narrow | #545 |
| [DL6, DL8](downloads.md#2-what-we-do-and-why) | Rows with worded buttons; "Retry"; "Remove" | Icon buttons for pause, cancel and show in folder, each with its word as name and tooltip; "Try again"; "Remove" in the row's menu; a line "The files stay where they are." | #549 |
| [DL7](downloads.md#2-what-we-do-and-why) | The page has the rows and buttons of the panel | Also a search field, "Open folder", and groups "In progress" and by day | #549 |
| [BK5](bookmarks.md#2-what-we-do-and-why) | A row has two buttons, "Edit" and "Delete" | A button with three dots that opens a menu with both | #549 |
| [BK10](bookmarks.md#2-what-we-do-and-why) | No bookmarks bar | Still none in the window. The bookmarks page has two parts, "Bookmarks bar" and "Other bookmarks" | #549 |
| [HI4](history.md#2-what-we-do-and-why) | One list; "3 hours ago"; buttons "Delete" and "Delete all from this site" | Days as headings, the time before each row, a cross for "Delete", a menu with "Open in a new tab" and "Delete all from this site". The times are those of the system's time zone | #549 |
| [EL2](settings.md#32-the-rules) | At the left the seven categories | A sidebar with "Library" (Bookmarks, History, Downloads, with counts) over "Settings", shared by the four pages, with icons; "About" shows the version. "Put all settings back", which is not drawn, stands at the end of General | #548 |
| [EF11](settings.md#61-the-rules) | A button under the search field, "Show the settings that can send something from this computer" | Beside the field, "Only settings that can send something". Its name is the words on it; the long sentence becomes its description | #548 |
| [EP1](settings.md#52-privacy-and-protection) | Two choices; tick boxes in the window of today | Circles of one choice, in one card; other settings as rows in cards | #548 |
| [Settings 5.4](settings.md#54-appearance) | Colours: light, dark or the system's | Also one of the four palettes, each with a sample | #550 |
| [Palette](palette.md) and [`palette.toml`](../../../preck/shell/palette.toml) | Before #544: light, dark and high contrast; greys with one dark blue; 32 as the smallest control | Fjord, Birch, Aurora and Kaamos, twelve roles each, six group colours, Inter, the radii of section 4; high contrast unchanged and above them all | #544 |
| [MN1](menu.md#2-what-we-do-and-why) | Three plain lines | Lucide `menu` | #537, #547 |
| [MN2](menu.md#2-what-we-do-and-why) | Entries with words and keys | An icon before each entry | #547 |
| [MN8](menu.md#2-what-we-do-and-why) | The update line is "in a box set apart by a rule" | A box on Surface with its button under the words | #547 |
| [G9, G10](address-field.md#41-the-rules) | "Each kind also has its own icon shape" | A row's icon is the site's own; the words at its end say the kind. Title and address stand side by side | #551 |
| [PQ5](permission-prompts.md#32-the-rules) | A label beside the site button | Drawn as a button with an edge; the question has an icon of its kind and three buttons of equal width | #552 |
| [Site panel 5.1](site-button.md#51-what-it-looks-like) | The drawing in text | The layout of sketch 3, with a switch and icons on the last two buttons | #552 |
| [SP6](site-button.md#52-the-rules) | The panel is 360 wide | 440 wide, at most 600 high before it scrolls | #552 |
| [MN12](menu.md#2-what-we-do-and-why) | The menu is as wide as its longest entry and key need | 330 wide, and never wider than the window | #547 |
| [NM3](broken-site.md#41-the-rules) | "The line has no icon that carries meaning" | An information icon, which carries none, on Surface | #552 |
| [Broken site 5](broken-site.md#5-a-page-that-could-not-be-loaded) | Four parts | The same four in a centred column under an icon | #552 |
| [Sketches](sketches.md) and [the direction's drawings](../ux-direction.md#52-layout) of the window, the new tab page and the panel | The greyscale drawings | This page | #543 |

## 7. Where the design is not followed as drawn

The design is not redrawn here. Where something in it would harm privacy or access, or would be untrue, the nearest thing that does not is built.

1. **The connection's second line** (sketch 3) lacks "This says nothing about who runs the site." The sentence stays: a person needs that fact to judge the line ([SC4](site-button.md#41-the-rules)).
2. **Press areas** drawn under 24 are at least 24.
3. **The shown tab in high contrast** cannot be told by a shadow. It has a bar along its top, of the system's colour, as well as the bold name. An edge all round is not used for this: every tab has an edge there, and the ring of a tab that has the keyboard would look like a second kind of edge.
4. **Icons of sites** are the sites' own, from visits only, never fetched for a list or from a service.
5. **The label of the filter button** is shorter than today's; its name must hold the words that are seen, so that speech input can press it (WCAG 2.2, success criterion 2.5.3).
6. **Buttons with an icon alone** (pause, cancel, show in folder, the three dots, the cross) keep a name in words and a tooltip.
7. **Unbuilt commands** are left out of the menu (MN4), and "Clear this site's cookies and data" stays out until the engine can do it (SD2).
8. **The mark "Camera in use" and "Stop"** appear only when the engine says that the camera is in use, which it does not yet (TB10).
9. **The word "On" or "Off" stays beside each switch** (sketches 3 and 7 draw none), so that colour and position are not the only sign ([SP5](site-button.md#52-the-rules), [EE7](settings.md#41-the-rules); #548, #552).
10. **"Deleting them signs you out of every site."** (sketch 7) is untrue where a site is kept. The sentence says that the sites a person keeps stay signed in (#548).
11. **"nowhere.example could not be found"** (sketch 9) is shown only once the engine tells this case from other failures ([NP7](broken-site.md#41-the-rules)); until then the page is "This page could not be loaded".

**The page goes to the edges of the window** (#827). A page of the web starts right under the line of the toolbar and has no margin. When the keyboard has moved to it, its ring is drawn inside its edges, over the page, with a line of 2 in the colour of the window inside the ring; the page does not move or change its size. The window's own pages and the panels and cards that hang over the page keep their 6 and the ring's 4 from the edges. The line under the toolbar and the find bar go to the edges too, and the page starts right under their line (#552). In a window with its own title bar the outer 4 at each edge resize it, also over the page; a maximised window has no such strip.

**Built by #545, and not yet as drawn:** the toolbar's buttons are 8 apart and not 4, because every control has room for its ring round it; the line that fills the downloads button is there only while a file is coming.

### Words

The drawn words replace the specified ones. Where a shorter label loses a fact that a person needs to decide, the label stays as drawn and the fact goes into the sentence under the setting, or into the list's entry when it is open. A name for a screen reader stays complete where the drawn word only makes sense beside its heading. The issue named changes the specification.

| Drawn | Specified before | Kept beside the drawn words | Issue |
| --- | --- | --- | --- |
| "Cookies and site data on close" | "Cookies and site data when you close the browser" | | #548 |
| "Deleting them signs you out of every site." | "Decides whether what sites have stored is deleted every time you close the browser, which signs you out of them." | The exception of item 10 | #548 |
| "Kept apart per site" | "Kept apart for each site it is shown in" | The full phrase in the list's entry | #548 |
| "Ask first" | "Tried with encryption first; opened without it only after you agree" | The full phrase in the list's entry | #548 |
| "Whether an embedded site, like a video, can keep cookies there." | "Decides whether a site shown inside another site, such as an embedded video, can keep cookies there." | | #548 |
| "Opens at once, or only after you agree." | "Decides whether a page without encryption opens at once or only after you agree." | | #548 |
| Group "Blocking" | "Blocking ads and trackers" | | #548 |
| "On every site, unless you turn it off for one in its site panel." | "Requests to known advertising and tracking services are not sent, except on the sites listed below." | | #548 |
| "Clear browsing data", with "History, cookies, cached files" | "Clear data" | The form says what else it can clear | #548 |
| "Only settings that can send something" | "Show the settings that can send something from this computer" | The long sentence as the description (EF11) | #548 |
| "What sites may store and see, and what is blocked." | no sentence | | #548 |
| The modes: "You stay signed in to sites when you close the browser. A page without encryption opens, marked “Not secure”." and "Cookies and site data are deleted every time you close the browser. A page without encryption opens only after you agree." | `uf_1` to `uf_3` and `pf_1` to `pf_3` of [the first-run screen](../first-run.md#12-every-word-of-the-screen) | What a mode does to embedded sites' cookies is in the comparison, and in Settings in the setting below | #553 |
| "Show the full text" | "Read the full privacy notice", "Read the full terms of use" | Named "Show the full text of the privacy notice" and "Show the full text of the terms of use" | #553 |
| "Compare the two" | "Compare the two modes" | Named "Compare the two modes" | #553 |
| "Pages you visited, newest first. Kept on this computer only." | no sentence | | #549 |
| "Pages you keep. Stored on this computer." | no sentence | | #549 |
| "Bookmarks bar", "Other bookmarks" | no parts; the folder button said "None (the top)" for the top level | The top level is "Other bookmarks" | #549 |

## 8. What the pictures do not draw

- **The zoom button in the field** is part of #545.
- **The form "Clear browsing data"**, the edit form of a bookmark, the forms of import and export, the search results of Settings, the list behind "Show", the certificate warning and the crash and report pages are not drawn. They keep their specified layout, with the colours and shapes of #544.
