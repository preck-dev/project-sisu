<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Commands and keys: the one table

Issue #73, follow-up 2 of [`ux-direction.md`](../ux-direction.md) (section 10). Every action of the browser window is a named command with a default key on Windows and on Linux. This page is the list of them, and the key that Firefox and Chrome use for the same thing. `preck/shell/src/commands.rs` holds the same table as code, and a unit test reads this page and fails when the two differ, so one cannot change without the other.

## Contents

1. [How the page and the code stay the same](#1-how-the-page-and-the-code-stay-the-same)
2. [The table](#2-the-table)
3. [What the notes say](#3-what-the-notes-say)
4. [F6 and the order of the keyboard](#4-f6-and-the-order-of-the-keyboard)
5. [Keys that are not taken yet](#5-keys-that-are-not-taken-yet)
6. [Adding or changing a command](#6-adding-or-changing-a-command)
7. [Sources](#7-sources)

## 1. How the page and the code stay the same

- **One list in the code.** `Command::ALL` in `commands.rs` is the list of commands. Each has a name, a label (the words on the button or in the tooltip, from `strings.rs`) and its keys. A button, a key and the window's self-check all send the same `Command`, so a button cannot do something its key does not.
- **One table here.** Section 2 has one row for each command, in the order of `Command::ALL`. The columns "Name", "Label", "Windows" and "Linux" are read by the test `the_page_and_the_code_agree` in `commands.rs` (with `include_str!`, so the page is compiled into the test). It fails, naming the row, when:
  - a command has no row, a row has no command, or the rows are in another order;
  - a label differs from the code's label;
  - the keys in the "Windows" or "Linux" column differ from the code's keys, which must be in the same order (the first is the one the tooltip names), though the modifiers of one key may be in any order (`Ctrl+Alt+L` is `Alt+Ctrl+L`);
  - two rows have a key in common on Windows, or on Linux (the test `no_two_commands_share_a_key` checks the code the same way; both use one function, and a test gives that function a table with a key twice, to see that it notices);
  - the "Firefox" or "Chrome" column of a row has no number in square brackets, or a number that section 7 does not define.
- **Why checked and not generated.** A generated page could not hold the "Firefox", "Chrome" and "Notes" columns, which a person writes and reads against the browsers' own pages. A check does not need a build step and fails in the same unit tests (`cargo test -p preck-shell --no-default-features`) that run on Linux and on Windows in every pull request.
- **Windows and Linux.** The two columns are the same today, because the keys are the same. They are two columns so that a difference, when there is one, shows in the table; the code has one list for both until then. A key that Windows or a desktop on Linux keeps for itself (for example Alt+F4, or Alt+Space for the system menu) is not taken by any command.

## 2. The table

Keys are written as the window's tooltips write them (`Shortcut::describe`): modifiers in the order Ctrl, Alt, Shift, then the key. A cell with more than one key lists them separated by commas, the first being the one the tooltip names. The Firefox and Chrome columns say what their pages list for the same action on Windows and Linux; the number is the source in section 7. "Not listed" means that the page has no row for it.

| Name | Label | Windows | Linux | Firefox | Chrome | Notes |
| --- | --- | --- | --- | --- | --- | --- |
| `navigation.back` | Back | Alt+Left | Alt+Left | Alt+Left (Linux also Ctrl+[) [1] | Alt+Left [2] | Note 1. |
| `navigation.forward` | Forward | Alt+Right | Alt+Right | Alt+Right (Linux also Ctrl+]) [1] | Alt+Right [2] | Note 1. |
| `navigation.reload` | Reload | F5, Ctrl+R | F5, Ctrl+R | F5, Ctrl+R [1] | F5, Ctrl+R [2] | |
| `address.go` | Go to the typed address | Enter | Enter | Not listed [1] | Enter [2] | Note 2. |
| `address.focus` | Go to the address | Ctrl+L, Alt+D | Ctrl+L, Alt+D | Ctrl+L, Alt+D, F6 [1] | Ctrl+L, Alt+D, F6 [2] | Note 3. |
| `address.cancel` | Put back the address | Escape | Escape | Esc stops loading [1] | Esc stops loading [2] | Note 4. |
| `focus.next` | Go to the next control | Tab | Tab | Tab [1] | Tab [2] | Note 5. |
| `focus.previous` | Go to the previous control | Shift+Tab | Shift+Tab | Shift+Tab [1] | Shift+Tab [2] | Note 5. |
| `focus.switch` | Switch between the interface and the page | F6 | F6 | F6 [1] | F6, Ctrl+F6 [2] | Note 6, and section 4. |
| `focus.press` | Press the button that has the keyboard | Space | Space | Not listed [1] | Space, Enter [2] | Note 7. |
| `site.information` | Show site information | None | None | Not listed [1] | Not listed [2] | Note 8. |
| `site.blocking` | Turn blocking off (or on) for this site | None | None | Not listed [1] | Not listed [2] | Note 8. |
| `settings.open` | Settings | Ctrl+, | Ctrl+, | Not listed [1] | Not listed [2] | Note 9. |
| `bookmark.add` | Bookmark this page | Ctrl+D | Ctrl+D | Ctrl+D [1] | Ctrl+D [2] | Note 15. |
| `bookmark.show` | Bookmarks | Ctrl+Shift+O | Ctrl+Shift+O | Ctrl+Shift+O [1] | Ctrl+Shift+O [2] | Note 15. |
| `history.show` | History | Ctrl+H | Ctrl+H | Ctrl+H [1] | Ctrl+H [2] | Note 19. |
| `history.clear` | Clear browsing data | Ctrl+Shift+Delete | Ctrl+Shift+Delete | Ctrl+Shift+Delete [1] | Ctrl+Shift+Delete [2] | Note 20. |
| `tabs.new` | Open a new tab | Ctrl+T | Ctrl+T | Ctrl+T [1] | Ctrl+T [2] | Note 10. |
| `tabs.close` | Close the tab | Ctrl+W, Ctrl+F4 | Ctrl+W, Ctrl+F4 | Ctrl+W, Ctrl+F4 [1] | Ctrl+W, Ctrl+F4 [2] | Note 10. |
| `tabs.next` | Go to the next tab | Ctrl+Tab, Ctrl+Page Down | Ctrl+Tab, Ctrl+Page Down | Ctrl+Page Down, Ctrl+Tab [1] | Ctrl+Tab, Ctrl+Page Down [2] | Note 11. |
| `tabs.previous` | Go to the previous tab | Ctrl+Shift+Tab, Ctrl+Page Up | Ctrl+Shift+Tab, Ctrl+Page Up | Ctrl+Page Up, Ctrl+Shift+Tab [1] | Ctrl+Shift+Tab, Ctrl+Page Up [2] | Note 11. |
| `tabs.reopen` | Reopen the last closed tab | Ctrl+Shift+T | Ctrl+Shift+T | Ctrl+Shift+T [1] | Ctrl+Shift+T [2] | Note 12. |
| `tabs.move_left` | Move the tab to the left | Ctrl+Shift+Page Up | Ctrl+Shift+Page Up | Ctrl+Shift+Page Up [1] | Ctrl+Shift+Page Up [2] | Note 13. |
| `tabs.move_right` | Move the tab to the right | Ctrl+Shift+Page Down | Ctrl+Shift+Page Down | Ctrl+Shift+Page Down [1] | Ctrl+Shift+Page Down [2] | Note 13. |
| `tabs.go_to_1` | Go to tab 1 | Ctrl+1 | Ctrl+1 | Ctrl+1 (Alt+1 on GNOME) [3] | Ctrl+1 [2] | Note 14. |
| `tabs.go_to_2` | Go to tab 2 | Ctrl+2 | Ctrl+2 | Ctrl+2 (Alt+2 on GNOME) [3] | Ctrl+2 [2] | Note 14. |
| `tabs.go_to_3` | Go to tab 3 | Ctrl+3 | Ctrl+3 | Ctrl+3 (Alt+3 on GNOME) [3] | Ctrl+3 [2] | Note 14. |
| `tabs.go_to_4` | Go to tab 4 | Ctrl+4 | Ctrl+4 | Ctrl+4 (Alt+4 on GNOME) [3] | Ctrl+4 [2] | Note 14. |
| `tabs.go_to_5` | Go to tab 5 | Ctrl+5 | Ctrl+5 | Ctrl+5 (Alt+5 on GNOME) [3] | Ctrl+5 [2] | Note 14. |
| `tabs.go_to_6` | Go to tab 6 | Ctrl+6 | Ctrl+6 | Ctrl+6 (Alt+6 on GNOME) [3] | Ctrl+6 [2] | Note 14. |
| `tabs.go_to_7` | Go to tab 7 | Ctrl+7 | Ctrl+7 | Ctrl+7 (Alt+7 on GNOME) [3] | Ctrl+7 [2] | Note 14. |
| `tabs.go_to_8` | Go to tab 8 | Ctrl+8 | Ctrl+8 | Ctrl+8 (Alt+8 on GNOME) [3] | Ctrl+8 [2] | Note 14. |
| `tabs.go_to_last` | Go to the last tab | Ctrl+9 | Ctrl+9 | Ctrl+9 (Alt+9 on GNOME) [3] | Ctrl+9 [2] | Note 14. |
| `find.open` | Find in page | Ctrl+F | Ctrl+F | Ctrl+F [1] | Ctrl+F, F3 [2] | Note 17. |
| `find.next` | Next match | F3, Ctrl+G | F3, Ctrl+G | F3, Ctrl+G [1] | Ctrl+G [2] | Note 17. |
| `find.previous` | Previous match | Shift+F3, Ctrl+Shift+G | Shift+F3, Ctrl+Shift+G | Shift+F3, Ctrl+Shift+G [1] | Ctrl+Shift+G [2] | Note 17. |
| `find.close` | Close find bar | None | None | Esc, with the bar focused [1] | Not listed [2] | Note 17. |
| `zoom.in` | Zoom in | Ctrl+Plus, Ctrl+= | Ctrl+Plus, Ctrl+= | Ctrl++ [1] | Ctrl++ [2] | Note 18. |
| `zoom.out` | Zoom out | Ctrl+Minus | Ctrl+Minus | Ctrl+- [1] | Ctrl+- [2] | Note 18. |
| `zoom.reset` | Reset the zoom | Ctrl+0 | Ctrl+0 | Ctrl+0 [1] | Ctrl+0 [2] | Note 18. |
| `downloads.open` | Downloads | Ctrl+J | Ctrl+J | Ctrl+J on Windows, Ctrl+Shift+Y on Linux [1] | Ctrl+J [2] | Note 15. |
| `window.new` | New window | Ctrl+N | Ctrl+N | Ctrl+N [1] | Ctrl+N [2] | Note 22. |
| `window.close` | Close the window | Ctrl+Shift+W | Ctrl+Shift+W | Ctrl+Shift+W [1] | Ctrl+Shift+W [2] | Note 22. |
| `window.new_private` | New private window | Ctrl+Shift+N, Ctrl+Shift+P | Ctrl+Shift+N, Ctrl+Shift+P | Ctrl+Shift+P [1] | Ctrl+Shift+N [2] | Note 22. |

## 3. What the notes say

1. **Back and Forward.** Firefox also goes back with Backspace and forward with Shift+Backspace, but only when `browser.backspace_action` is set to 0, which is not the default;[1] on Linux it also has Ctrl+[ for Back and Ctrl+] for Forward (the page lists them when it is read as Linux, and Firefox's own `browser-sets.inc.xhtml` has them under `#ifdef XP_UNIX`),[1][3] and the page lists other keys for macOS, which this page does not claim. Chrome lists only the two Alt keys for Windows and Linux.[2] The shell takes the two that both agree on, Alt+Left and Alt+Right, on both systems. Ctrl+[ and Ctrl+] are not taken by any command, so they stay free; if a command takes them later, it is a key in its own row, and the tests check it like any other.
2. **Enter.** Both browsers go to what is typed in the address bar on Enter. Chrome's page says so ("Type a search term + Enter").[2] Firefox's page lists only variants of it (Alt+Enter, Shift+Enter, Ctrl+Enter),[1] and Enter for opening a focused link or bookmark. In the shell Enter is also the second key of "Press the button that has the keyboard" (note 7): in the address field it goes to the address, on a button it presses the button, and elsewhere it does nothing. It is written in this table once, against the command it is the key of in the address field, so that no key is in two rows.
3. **The address.** Ctrl+L and Alt+D are in both browsers' pages. Both pages also list F6 for it. The shell does not use F6 for it: see section 4.
4. **Escape.** Both browsers stop loading the page on Escape.[1][2] The shell puts back the address of the page if the address field was edited, or showed a message, and closes the message. Otherwise, while a page loads, it stops the load: at once where the keyboard is in the window's own controls, and with the keyboard on the page only if the page leaves the key alone (it has the key first, and an Escape whose default it prevents, or that it uses, stops nothing). With nothing to put back or stop, Escape in the address field over a page of the web moves the keyboard into the page, and the page is not given that press. Whatever else takes the key (the suggestions, a panel, the menu, the find bar, a question) takes it first.
5. **Tab and Shift+Tab** go to the next and the previous "link or input field" (Firefox)[1] or "clickable item" (Chrome).[2] In the shell they go through every control of the window as well, and into the page (section 4). **Where it differs:** Tab and Shift+Tab are the window's with the keyboard in the page too, so they leave the page at once, and a page with its own links and fields cannot be tabbed through. That is a limit, not a choice: the engine does not say when the last field of a page has been passed (`docs/shell.md`, follow-up 1).
6. **F6** is two things in the browsers, and the shell takes the one that `ux-direction.md` (section 8, item 6) asks for. See section 4.
7. **Press the button that has the keyboard.** Neither page lists a key for pressing a button of the toolbar (on a web page, Space scrolls down a screen in both).[1][2] Chrome does list Space or Enter for the header of a tab group that has the keyboard.[2] This is the key of any button in a browser, of the system's own controls, and so of the shell's. Space is the only key in the shell's list for it, and Enter does the same when a button or a stop of the window's own pages has the keyboard (note 2). The address field has its own use of Space: it types a space.
8. **The site button's commands (issue #278).** The specification of the site button (`site-button.md`, section 9.1) names three commands and proposes **no key** for any of them: "Show site information", "Turn blocking off (or on) for this site" and "Clear this site's cookies and data". Two are in the table and say `None` where a key would be; the test reads that word as "no key". The third is not built yet (the engine cannot clear every kind of storage a site has, and the specification forbids the words until it can: rule SD2), so it has no row until it has a command. The button is reached by Tab, in the toolbar's order after Reload, and Enter or Space on it opens the panel; Enter or Space on the switch in the panel turns it. Neither browser's page lists a key for the panel that its shield or its padlock opens:[1][2] Chrome's page has no row for it, and Firefox's `browser-sets.inc.xhtml` has no key for it either (it has `key_viewInfo`, for Page Info, which is a window of details about the page and not this panel).[3] A key can be given later in a row of its own (section 6).
9. **Settings (issue #285).** The specification of the page of settings (`settings.md`, section 5.5) gives the command "Settings" the key Ctrl+, in its example tables, and says that a command with no key gets one (rule EK2). Neither Firefox's page nor Chrome's lists a key for opening settings on Windows or on Linux (Firefox keeps Ctrl+, for the Mac), so the key is not one that either browser has given to something else, and nothing is taken from another command. The page of settings lets a person change it, in the category "Keyboard"; the address `about:settings`, typed into the address field, opens it too. The same page is opened by "Open settings" and "Change mode" of the site button's panel when the panel has them (rule EL7), which it does not yet.
10. **New tab and close the tab (issue #344).** Both browsers list Ctrl+T and Ctrl+W, and Ctrl+F4 as a second key for closing.[1][2] The shell takes all three. The new tab button at the end of the row of tabs and the button on each tab send the same two commands, so a button cannot do what its key does not (section 1).
11. **Next and previous tab.** Both browsers list Ctrl+Tab and Ctrl+Page Down for the next tab, and Ctrl+Shift+Tab and Ctrl+Page Up for the previous.[1][2] The shell takes all four. **Where it differs:** Firefox can be set to go through the tabs in the order they were last used instead, with Ctrl+Tab (its page says "if enabled in Settings"), and then Ctrl+Shift+Tab shows all tabs;[1] the shell has no such setting, and goes in the order of the row (rule TB6 of [the tabs](tabs.md)). Ctrl+Tab is not Tab, and Ctrl+Shift+Tab is not Shift+Tab: a key with other modifiers than a row lists is not that row's (section 4).
12. **Reopen the last closed tab.** Both browsers list Ctrl+Shift+T. Firefox's page says "Reopens last closed tab or window, in the order closed", and restores the previous session if there is nothing to reopen;[1] Chrome's says "Reopen previously closed tabs in the order they were closed".[2] The shell reopens a closed tab and nothing else, and does nothing when there is none (rule TB8).
13. **Move the tab.** Both browsers list Ctrl+Shift+Page Up to move the tab left and Ctrl+Shift+Page Down to move it right.[1][2] Neither says it is for people who cannot drag; the shell takes them for that reason too (rule TB7: the success criterion 2.5.7 of WCAG 2.2, "Dragging Movements", asks for another way to do what a drag does). Firefox also moves a tab to the start or the end with Ctrl+Shift+Home and Ctrl+Shift+End, when the tab has the keyboard;[1] the shell does not take them.
14. **Go to a tab by number.** Chrome lists Ctrl+1 to Ctrl+8 for the tab in that place and Ctrl+9 for the last tab, on Windows and on Linux.[2] Firefox's source gives the same keys with Ctrl on Windows and on Linux in general, and with Alt where the desktop is GNOME (`NUM_SELECT_TAB_MODIFIER` in its `browser-sets.inc.xhtml`), which is why its page, read on Linux, says Alt+1 to 8.[1][3] The shell takes Ctrl for both systems, which is what Chrome has and what Firefox has on Windows. Alt+1 to Alt+9 are not taken by any command, so they stay free (as Ctrl+[ and Ctrl+] do, note 1); if a command takes them later, it is a key in its own row. The first eight tabs have a command each, and the ninth key goes to the last tab, whatever its number.
15. **Bookmarks (issue #345).** "Bookmark this page" has the key that both pages list for it, Ctrl+D (the row of section 5 for it is gone, as section 6 asks). "Bookmarks", which opens `about:bookmarks`, has Ctrl+Shift+O, the key that opens the Library in Firefox (`bookmarks.md`, source 1) and the Bookmark Manager in Chrome (Chrome's list has "Open the Bookmarks Manager"); the two pages differ in what opens, not in the key. Ctrl+Shift+B (show or hide the bookmarks bar in Chrome) and Ctrl+Shift+D (bookmark every open tab, in both) are not taken: the window has no bar and no tabs to bookmark together yet (`bookmarks.md`, rule BK10).
16. **Downloads (issue #348).** Chrome lists Ctrl+J for its page of downloads on Windows and on Linux.[2] Firefox's page, read as Windows, lists Ctrl+J, and read as Linux, Ctrl+Shift+Y.[1][3] The shell takes Ctrl+J for both systems, which is what Chrome has and what Firefox has on Windows; Ctrl+Shift+Y is not taken by any command. The downloads button and the "Show all downloads" button of its panel send the same command, so a button cannot do what its key does not (section 1). The page it opens is `about:downloads` (`downloads.md`, rule DL7).
17. **Find in the page (issue #365, `find-and-zoom.md`).** Ctrl+F opens the find bar in both browsers. Chrome also opens it with F3, which the shell does not take for that, since in Firefox F3 is "Find Again".[1][2] Next and previous are Ctrl+G and Ctrl+Shift+G in both, and F3 and Shift+F3 in Firefox;[1] the shell takes all four, so that the person who knows either has their key. Chrome's page does not list F3 for the next match, and Firefox's page lists it for the next one; where they differ, both are kept, since neither key is used for anything else. Escape closes the bar in Firefox when the bar has the keyboard;[1] in the shell that is the key of the bar's field, and the command "Close find bar" is the button's and has no key. On the settings page Ctrl+F still goes to that page's own search field, as the page's specification says; `find.open` does nothing there.
18. **Zoom (issue #365).** Both browsers list Ctrl and +, Ctrl and -, and Ctrl and 0.[1][2] On a keyboard where a plus needs Shift, Ctrl+Plus is pressed with Shift too, and its key may be the one that types an equals sign: the shell does not count Shift for the plus and the equals sign (`keys::shortcut`), and has Ctrl+= as the second key of "Zoom in", which both browsers also accept on such a keyboard. The table writes the keys as `Ctrl+Plus` and `Ctrl+Minus`, because it joins keys with a plus. The wheel with Ctrl held is zoom too, and is not a command (`find-and-zoom.md`, rule PZ1).
19. **History (issue #358).** Both pages list Ctrl+H for the history: Firefox opens it in a sidebar and Chrome in a tab.[1][2] The shell takes Ctrl+H for both systems and opens a tab, `about:history` (`history.md`, rule HI4), which the address field opens too when `about:history` is typed. There is one history page in a window: the command brings forward the tab that shows it.
20. **Clear browsing data (issue #358).** Both pages list Ctrl+Shift+Delete for it, on Windows and on Linux.[1][2] The command shows the history page, with the form that clears browsing data open and the keyboard on it (`history.md`, rule CL1); on that page the button "Clear browsing data" opens the same form, and so does the button "Clear browsing data" of Settings, Privacy and protection. Shift+Delete on its own is not this command: on a highlighted row of the address field it takes the page out of the history (rule HI7).
21. **Back, Forward and Reload are shapes, with the word as their name (issue #485).** The three buttons are drawn as plain lines, and carry no words: an arrow to the left, an arrow to the right and an arrow that goes round. They are drawn as the four shapes of the site button are ([the site button](site-button.md#31-four-appearances)): described, not artwork, so that nothing waits for the owner's decision on the look ([the direction](../ux-direction.md#7-decisions-for-the-owner)). Each has its word from the table ("Back", "Forward", "Reload") as its name for a screen reader and as its tooltip, which also names the first key ([section 8, item 7 of the direction](../ux-direction.md#8-what-the-minimal-window-of-55-should-already-respect)). A shape is never the only thing that says what the button is, and a button that cannot be pressed is greyed as before. The window of today still has words on them; changing that is the window's own issue.
22. **Windows (issue #600).** Both pages list Ctrl+N for a new window and Ctrl+Shift+W for closing one.[1][2] "New window" opens another window over the same profile ([a second window](windows.md), rule WN1); "Close the window" closes the window with its tabs, and the program ends with the last one (rule WN7). "New private window" has both Firefox's Ctrl+Shift+P and Chrome's Ctrl+Shift+N, so that a person who presses the key of their old browser does not end up typing into an ordinary window (rule WN9).

## 4. F6 and the order of the keyboard

This is the description of issue #117 ([`shell.md`](../../shell.md#keyboard-focus) has the pictures and the history); `preck/shell/src/focus.rs` holds the code, and its tests press the keys.

**The order of Tab.** Tab goes through every control of the window that can take the keyboard, in this order:

1. each tab, left to right, and then the button that opens a new tab (the keyboard goes to a tab and not into the row as a whole: one stop for each tab, as in Chrome, whose page says "To switch focus to a specific tab, press Tab to move forward or Shift + Tab to move backward";[2] Space or Enter on a tab shows it);
2. Back, Forward and Reload, but not a button that cannot be pressed now (Back and Forward when there is nowhere to go; Reload on a blank page), as a browser skips a disabled button;
3. the site button, and after it, only while there is one, the label "Location blocked" that stands beside it ([rule PA6 of the permission questions](permission-prompts.md));
4. the address field;
5. the zoom button inside the field, only while the page's zoom is not the default ([rule PZ5 of find and zoom](find-and-zoom.md));
6. the star inside the field, but not a greyed one, as with any button that cannot be pressed ([rule BK1 of the bookmarks](bookmarks.md); the star is drawn in every state, BK4);
7. the downloads button, from the first download of the window ([rule DL5](downloads.md));
8. the menu button, which ends the toolbar ([rule MN1 of the menu](menu.md)); while the menu is open, Tab goes round its controls only (rule MN11);
9. the buttons of the line under the toolbar, while one is shown ([rule NK6 of the pages for a broken site](broken-site.md));
10. the find bar, while it is open: its field, then "Previous match", "Next match" and "Close find bar", those of them that can be pressed ([rule FP3 of find and zoom](find-and-zoom.md));
11. the button that closes the card of a notification, while one is shown;
12. the page: on a page of the web, the page itself (the engine's own order inside it is not reachable: Tab is the window's key, so it does not reach the page); on the window's own pages (the new tab page and the welcome page), each of their stops in turn (each pinned site; each choice and "Continue").

While the site button's panel, the downloads panel or the menu is open, Tab goes round the controls of that panel and nothing else (rules SK2, DL6 and MN11); the question for a permission is not in the round at all, and F6 goes to it (rules PK2 and PK4 of the permission questions). This list is the order of `Focus::order` in `focus.rs`, and the one place that holds the order: the other specifications name their own stops and point here.

After the last, Tab comes round to the first tab. **Shift+Tab** is the same order backwards, and from the first control it comes round to the page. A window opens with the keyboard on the page. If a button loses the keyboard because it has just been disabled, the keyboard moves to the address field.

**F6** jumps between the two halves of the window, and does not stop at each control:

- from any control of the interface (a tab, a button, the address field) to the page; on one of the window's own pages, to its first stop;
- from the page (or a stop of the window's own page) to the address field, with all its text selected, as Ctrl+L leaves it.

So F6 pressed twice from the page ends on the page again, with the address field between, and the keyboard is never stuck in either half: Tab and Shift+Tab always leave the page, as they are the window's keys.

**What the page gets (issue #331).** With the keyboard on the page, every key press and release goes to the page, and so does the text of an input method, except the keys of the table above, and the keys that a person has given a command on the page of settings (a command whose keys were changed answers to the new ones, and its old keys are the page's). A key the table owns does not reach the page, and neither does its release. Three of its keys are the page's, since the window has nothing to do with them there: **Enter** (it sends a form; in the address field it is Go), **Space** (it types a space or scrolls; on a button of the window it presses the button) and **Escape**, which is the window's only while it has something to do (the address field was edited, or the window said something about the address) and the page's otherwise (while a page loads, the load is stopped once the page has left the key alone, note 4), as rule PK6 of [the permission questions](permission-prompts.md) says. A key with other modifiers than the table lists is not the table's: Ctrl+Shift+L is not Ctrl+L, and the page has it. `Command::kept_from_page` in `commands.rs` says which commands keep their keys on the page, and has no wildcard: a command that is added must be placed. `preck/shell/src/keys.rs` has the rest, and the page test `typing_page` presses the keys.

**Where this differs from Firefox and Chrome, and why.** Firefox's page lists F6 under "Focus Address Bar", and also as "Move to Next Frame, Pop-Up" (Shift+F6 goes the other way).[1] Chrome's lists F6 as "Jump to the address bar", and also as the key that switches the focus to a dialog and the toolbars; Ctrl+F6 is "Skip to web contents".[2] Each of them cycles through more places than two (the toolbars, the sidebar, a dialog), so the same key lands in the address bar from the page and elsewhere from the toolbar. The shell has two halves, and `ux-direction.md` (section 8, item 6) asks for a key that jumps between them without stopping at the controls in between. F6 does that. The keys that go straight to the address field are Ctrl+L and Alt+D, which both browsers have too. Whether Ctrl+F6 should also go to the page, and Shift+F6 should go the other way, is not decided; neither is a command yet, and a command would be a new row here (section 6).

**The ring and the tree.** A ring two pixels wide, dark blue, is drawn on the control that has the keyboard, on every control. The node that the window's accessibility tree calls focused is that control, and an assistive tool that asks for the keyboard to be put on a control gets it. A button that Tab skips cannot be given the keyboard from outside either.

## 5. Keys that are not taken yet

The window has no command and no key for the actions in the table below, since it does not have them yet (bookmarks, downloads, find, zoom, history and clearing browsing data have them: Ctrl+D and Ctrl+Shift+O, note 15; Ctrl+J, note 16; Ctrl+F, F3 and Ctrl+G, note 17; Ctrl+plus, Ctrl+minus and Ctrl+0, note 18; Ctrl+H, note 19; Ctrl+Shift+Delete, note 20; Ctrl+N and Ctrl+Shift+W, note 22). Where the two browsers agree on a key for one of these, the key is **not available for another use**: when the command is built, it takes that key in a new row of the table. Where they differ, the choice is made in the pull request that builds it, with the two pages in front of it. What both pages list today (Windows and Linux):

| Action | Firefox | Chrome | Same? |
| --- | --- | --- | --- |
| Full screen | F11 [1] | F11 [2] | Yes |
| Reload, ignoring the cache | Ctrl+F5, Ctrl+Shift+R [1] | Shift+F5, Ctrl+Shift+R [2] | Only Ctrl+Shift+R. Chrome's page gives Ctrl+F5 another meaning ("Move cursor to the address bar").[2] |

This table is not read by any test: it is a note for whoever builds the next command.

## 6. Adding or changing a command

One pull request changes three places, and the unit tests fail until all three agree:

1. `commands.rs`: the new `Command`, in `Command::ALL`, with its `name`, `label` and keys. The `match`es in `access.rs` and `focus.rs` that list every command will not compile until the command is in them.
2. A row in the table of section 2, in the order of `Command::ALL`, with the Firefox and Chrome columns filled in from their pages (with the number of the source), or "Not listed [n]" where the page has no such row.
3. If the key is in section 5, its row there goes.

A key already in the table cannot be given to a second command: the tests fail for the code and for this page. If the same action has a different key in Firefox and in Chrome, say so in the Notes column and say which the shell took, and why.

## 7. Sources

Read on 11 December 2026. The Mozilla page [1] shows different keys depending on the reader's system (it follows the browser's user agent), so the table is written for two readings, Windows and Linux, and a key that differs between them is written for its system only. A script cannot fetch the page (the site asks for a captcha), so whoever checks it must open it in a browser on each system; the keys that differ between Windows and Linux (Ctrl+[ and Ctrl+] for Back and Forward, Ctrl+J or Ctrl+Shift+Y for Downloads) are also checked against Firefox's own source, [3], which gives them for each system (Linux builds define `XP_UNIX`, and `XP_GNOME` for the Downloads key). Google's page [2] is read with its "Windows & Linux" part. The pages change; a key that a page no longer lists is a reason to look again, not a reason to change the table by itself. Both pages were read again on 13 December 2026 for the rows about tabs (Windows & Tabs in [1], Tab & window shortcuts and Mouse shortcuts in [2]); the Mozilla page was got by a script that day, and showed the Linux reading.

- [1] Mozilla Support: "Keyboard shortcuts - Perform common Firefox tasks quickly", https://support.mozilla.org/en-US/kb/keyboard-shortcuts-perform-firefox-tasks-quickly. The rows used: Navigation (Back, Forward, Reload, Stop), Current Page (Focus Next Link or Input Field, Focus Previous Link or Input Field, Move to Next Frame, Pop-Up), Miscellaneous (Focus Address Bar), Windows & Tabs, Bookmarks, History and Tools.
- [2] Google Chrome Help: "Chrome keyboard shortcuts", the "Windows & Linux" part, https://support.google.com/chrome/answer/157179?hl=en&co=GENIE.Platform%3DDesktop. The rows used: Tab & window shortcuts, Google Chrome feature shortcuts (Switch focus to unfocused dialog and all toolbars; Skip to web contents), Address bar shortcuts (Jump to the address bar) and Webpage shortcuts (Reload, Stop the page loading, Browse clickable items).
- [3] Firefox source, `browser/base/content/browser-sets.inc.xhtml` (the keys `goBackKb2` and `goForwardKb2` under `#ifdef XP_UNIX`, with `[` and `]` in `browser/locales/en-US/browser/browserSets.ftl`; and `key_openDownloads`, with `accel,shift` under `#ifdef XP_GNOME`, and `downloads-shortcut`, which is `Y` for `[linux]` and `J` otherwise), https://github.com/mozilla-firefox/firefox/blob/main/browser/base/content/browser-sets.inc.xhtml. Read on 11 December 2026 as a second source, for the keys that differ on Linux. Read again on 13 December 2026 for the keys of the tabs (`key_selectTab1` to `key_selectTab8` and `key_selectLastTab`, whose modifier is `alt` under `#ifdef XP_GNOME` and `accel` otherwise, and `key_newNavigatorTab`, `key_close` and `key_restoreLastClosedTabOrWindowOrSession`).
