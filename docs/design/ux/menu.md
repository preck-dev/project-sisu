<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The menu

- **Status:** specification. The window has the menu since issue [#547](https://github.com/Preckster/project-sisu/issues/547); what is not built yet is named under MN4 and MN8
- **Date:** 20 December 2026; 22 December 2026 (the design of the main window: the width, the icons; About; MN14 removed)
- **Issue:** [#485](https://github.com/Preckster/project-sisu/issues/485), from the findings of [the sketches](sketches.md) (issue #480; its sketch 6 draws this page)
- **Builds on:** [the UX direction](../ux-direction.md), sections 5.2 (the layout and its one menu) and 5.12 (updates and attention); [the commands table](commands.md) (the labels and the keys); [the settings](settings.md) (rule EL1); [the browser's own requests](../own-requests.md) and [the updater](../updater.md) (the line about an update and the dot); [the tabs](tabs.md); [the site button](site-button.md) (its panel is the model for the keys); [find and zoom](find-and-zoom.md) (the zoom row)
- **Not here:** what the entries do, which is the business of their own specifications; the look of the button's shape and of the dot, which is set late and in one place ([the direction](../ux-direction.md#7-decisions-for-the-owner)); any key that opens the menu from anywhere in the window ([section 4](#4-what-is-not-decided))

## In brief

| Question | Answer |
| --- | --- |
| What is it? | One short list that hangs from one button at the right end of the toolbar. It holds what a person looks for when nothing else in the window leads there: a new tab, the pages the browser keeps for the person, zoom, find, settings. |
| What is in it? | Eleven entries in four groups, and one line about an update when there is one ([section 2](#2-what-we-do-and-why), MN2). |
| What if a command is not built yet? | Its entry is not there. A button that does nothing is not shown, as the downloads button is not shown before there is a download (MN4). |
| Where is the line about an update? | At the top of the menu, above the first group, with its one button (MN8). |
| When does the button carry a dot? | When an update waits to be put in place and has waited a few days, and at once if the update mends a flaw that is being attacked. Never for anything else (MN9). |
| Can it be used without a pointer? | Yes: Tab reaches the button, Enter or Space opens the menu, the arrow keys go through the entries, Escape closes it (MN10, MN11). |

## 1. What the browsers do

Both menus that were looked at put the same things in nearly the same order (seen, [the direction](../ux-direction.md#52-layout)): tabs and windows first, then bookmarks, history and downloads, then zoom, find and print, then settings. The direction asks for ours to be short. [The fresh look](fresh-look.md) found that Chrome has given its menu a search field; a menu of eleven entries needs none.

## 2. What we do, and why

Each rule has an identifier. The names begin with MN.

**The button and the entries**

- **MN1. One menu button, the last of the toolbar,** after the downloads button when there is one. It is named "Menu", is always there, and is never left out when the window is narrow ([D12 of the address field](address-field.md#32-the-rules)). Its shape is three plain lines, the icon `menu` of the window's one icon set ([the main window](main-window.md)). A press, or Enter or Space when it has the keyboard, opens the menu; another press closes it.
- **MN2. Eleven entries in four groups,** a thin rule between the groups, in this order. The words and the keys are those of the commands table; an entry with no row there yet has the words of the direction.

  | Group | Entry | Command | Keys now | Built |
  | --- | --- | --- | --- | --- |
  | 1 | Open a new tab | `tabs.new` | Ctrl+T | yes |
  | 1 | New window | `window.new` | Ctrl+N | yes |
  | 1 | New private window | `window.new_private` | Ctrl+Shift+N | yes |
  | 2 | Bookmarks | `bookmark.show` | Ctrl+Shift+O | yes |
  | 2 | History | `history.show` | Ctrl+H | yes |
  | 2 | Downloads | `downloads.open` | Ctrl+J | yes |
  | 3 | Zoom | `zoom.out`, `zoom.reset`, `zoom.in` | | yes (MN6) |
  | 3 | Find in page | `find.open` | Ctrl+F | yes |
  | 3 | Print | | | no |
  | 4 | Settings | `settings.open` | Ctrl+, | yes |
  | 4 | About | | | yes |

  The column "Built" is true of this page's date. Each entry has an icon before its words, the words are 13 and the keys 12 logical pixels, and a row is 34 high, as the design of the main window draws them. About has no command: it opens Settings at its last category, About ([settings, section 5.7](settings.md#57-about)). New private window has a second key, Ctrl+Shift+P ([a second window, and a private window](windows.md), WN9).
- **MN3. A button and its entry send the same command.** An entry is the button of a command, as every other button of the window is ([section 1 of the commands](commands.md#1-how-the-page-and-the-code-stay-the-same)), so an entry cannot do what its key does not. The first key of the table's Windows or Linux column stands at the right end of the entry, written as the tooltips write it (`Ctrl+Shift+O`). An entry with no key has nothing there.
- **MN4. An entry whose command is not built is not shown.** It is left out, not greyed: an entry that does nothing is a promise the window cannot keep, and the window already shows a control only once there is something for it (the downloads button, DL5). Today Print is left out, and the menu has ten entries. An entry joins the menu, at the place that MN2 gives it, in the pull request that builds its command. A group with no entry left is left out with its rule.
- **MN5. An entry that cannot be used now is greyed and stays.** The command exists, but not on this page ("Find in page" on the page of settings, where Ctrl+F goes to the page's own search, [note 17 of the commands](commands.md#3-what-the-notes-say)). Arrow keys skip it, as Tab skips a button that cannot be pressed. Zoom is greyed where the page cannot be zoomed: a page of the browser's own.
- **MN6. Zoom is one row of three buttons:** "Zoom out" (a minus sign), the number ("100%"), and "Zoom in" (a plus sign), after the word "Zoom" ([find and zoom](find-and-zoom.md), rule PZ1). Pressing the number sets the zoom back to the default, as Ctrl+0 does. The menu stays open after each of the three, so that a person can press a button more than once. The row shows no key.
- **MN7. The pages of the browser's own** that the menu opens (Bookmarks, History, Downloads, Settings) open as [rule TB12 of the tabs](tabs.md#2-what-we-do-and-why) says: in the tab that is in front, or, if a tab already shows that page, that tab is brought forward. Every other entry acts as its command does.

**The line about an update, and the dot**

- **MN8. The line about an update stands at the top of the menu,** above the first group, in a box on the surface colour with its button under the words, and only while there is one. It is one line of words: the string that [the updater](../updater.md#13-what-the-person-sees) and [the browser's own requests](../own-requests.md#103-the-words) give for the case (`about_waiting`: "Version 1.4.3 has been downloaded. It is installed when you next start the browser."). **At most one line is shown**, the one that [the updater's section 12.2](../updater.md#122-before-a-package-is-fetched) puts first; the other lines are under About. A line may have one button, as the updater says ("Restart now", "Download now"); the line itself is not a control. It is the first thing a screen reader reads when the menu opens (MN13). The line does not urge, and it is not repeated anywhere else in the window.
- **MN9. The dot is on the button for two cases only,** which are the two that [the direction](../ux-direction.md#512-updates-and-attention) names: a package that waits to be put in place and has waited a few days (`about_waiting`, `about_metered`), and a version that mends a flaw that is being attacked, at once (`about_urgent`, and `about_metered_urgent` and `about_not_downloaded_urgent` as the updater says). The number of days is the updater's to fix; the nearest figure in the sources is Firefox's four days ([the updater, section 15](../updater.md#15-beside-the-others)). **The lines that say something went wrong** (`about_failed`, `about_not_downloaded` without "urgent", `about_held_back`, `about_went_back`, `about_two_answers`, `about_cannot_install`) **have no dot.** This answers the question that the updater's follow-up 16 leaves to this page. Reason: the dot is for what a person can act on by restarting, and the direction's list of times the browser speaks first names "an update is waiting" and nothing else; a failed check is said to a person who opens the menu or About, and is not pressed on one who does not. The dot is a shape, never colour alone, and the button's description says it in words (MN13). It goes when the update is put in place or when the person has pressed "Restart now".

**Keys, closing, and what a reader is given**

- **MN10. Inside the menu,** Down and Up go to the next and the previous entry, and come round from the last to the first and the first to the last; Home and End go to the first and the last. The zoom row is one entry to these four keys, taken at "Zoom out", and they pass over the button of the line about an update. Tab and Shift+Tab go through every control of the menu in the order it is drawn, which is the same order with the three buttons of the zoom row and the button of the line about an update added. Left and Right go between the three buttons of the zoom row when it has the keyboard. Enter or Space presses what has the keyboard. The ring is drawn on it ([the commands, section 4](commands.md#4-f6-and-the-order-of-the-keyboard)). A greyed entry is skipped (MN5).
- **MN11. Opening, closing, and where the keyboard goes.** Opening the menu from the keyboard puts the keyboard on its first entry that can be used; opening it with the pointer puts it nowhere, as the site button's panel does for a press. While the menu is open Tab stays inside it, and Escape, F6, Ctrl+L, or a press outside lets the person out in one action; there is no trap ([rule SK2 of the site button](site-button.md)). Choosing an entry closes the menu and runs its command (except the three buttons of the zoom row, MN6). Closing puts the keyboard back on the menu button, except when the person went somewhere else (F6, Ctrl+L, a press on another control), as for the site button's panel (SK3). The menu is closed when the person leaves the tab, as the site panel is (TB9 of the tabs).
- **MN12. The menu hangs from the button** at the right edge of the window, below the toolbar, and never covers the button or any other part of the toolbar. It is 330 logical pixels wide, as the design of the main window draws it, and never wider than the window; where the window is too low for it, it scrolls, and the entry that has the keyboard is brought into view. It covers part of the page and is drawn over it. The design gives it a soft shadow; it has none while the window is drawn by the software renderer, which smears a shadow over the menu when it redraws a part of it. It is one list: **no submenu, no search field, no entry for an account, a sync, an assistant, a VPN or a donation, and no entry that asks to be the default browser** ([the direction, section 4.1](../ux-direction.md#41-patterns-that-serve-a-business-we-do-not-have)).
- **MN13. What a screen reader is given.** The button is named "Menu"; it says whether the menu is open; while the dot is shown its description is "An update is waiting." The open menu has the type `Menu` and the name "Menu"; each entry is a `MenuItem` that names itself by its words and has its key as its accelerator; the zoom row is a group named "Zoom" of three buttons; the number's name is "Reset the zoom" and its description is the number. The line about an update comes first, as text, before the first entry.

## 3. The words

| Name | Words | Where |
| --- | --- | --- |
| `menu_button` | Menu | The button's name and its tooltip (with no key) |
| `menu_dot` | An update is waiting. | The button's description while the dot is shown |
| `menu_zoom` | Zoom | The word of the zoom row |
| `menu_zoom_out`, `menu_zoom_in`, `menu_zoom_reset` | Zoom out, Zoom in, Reset the zoom | The names of the three buttons of the row (the labels of the commands table) |

The entries' words are those of the commands table, and the line about an update has those of the updater: this page adds four strings and no other sentence.

## 4. What is not decided

- **A key that opens the menu from anywhere in the window.** None is proposed, and neither browser's page was read for one. The menu button is a stop of Tab and takes Enter or Space, which is enough for the first build. If a key is wanted, it is a new row in the table of the commands.
- **A key for each of the four entries that have no command** (MN4), as section 5 of the commands says.
- **Whether the menu should list the pages most visited or the tabs recently closed.** Neither is in the direction, and the person's own pages are one entry away.

## 5. What a build must show

- The tree of the window has a `Menu` button as the last child of the toolbar, and the open menu has the entries of MN2 that are built, in order (no entry that is not built).
- Every entry sends the command that its key sends, and the keys at the right of the entries are those of the table (a test reads this page and the table).
- A window 600 pixels wide shows the whole button ([D12](address-field.md#32-the-rules)).
- Tab, Down, Up, Home, End, Escape and F6 do what MN10 and MN11 say, with the keyboard back on the button after Escape.
- With an update that waits: the line is the first thing in the menu, and the dot follows MN9. With a line that says something went wrong: no dot.

## Sources

- The UX direction, [sections 5.2 and 5.12](../ux-direction.md), whose own sources are numbered there.
- [The updater](../updater.md), rules VA7, VD2 and VD9, section 13 and its follow-up 16; [the browser's own requests](../own-requests.md), section 10.
- [The commands table](commands.md) and its notes 15 to 20, for the keys that the menu shows.

What was not checked: that the keys of the menu inside the menu (MN10) are those of every desktop's menus, which is the usual use of the arrow keys and was not read from a page in this issue; and what any other browser's menu does with Tab.
