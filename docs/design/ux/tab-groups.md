<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Tab groups

- **Status:** built ([#538](https://github.com/preck-dev/project-sisu/issues/538))
- **Date:** 23 December 2026
- **Builds on:** [the tabs](tabs.md) (rules TB1 to TB12), [the main window](main-window.md) (the look and the sizes), [the palette](palette.md) (the six colours), [the commands table](commands.md)
- **Not here:** saved groups that stay after they are closed, a list of the tabs of a folded group on pointing at its label, choosing several tabs at once, a second window, vertical tabs

## In brief

Tabs in the one row can be put in a group. A group has a name, one of six colours and two states: open and folded. Its label and its tabs stand together on a pale band of its colour. Pressing the label folds the group into the label alone, which then says how many tabs it holds. Everything that the pointer does with a group, the keys do too. A group is kept with the tabs of last time and nowhere else.

## 1. What the browsers do

| | Firefox [1] | Chrome [2][3] |
| --- | --- | --- |
| Making a group | Drag a tab onto another and wait for the highlight; or from the tab's menu. The name and colour are asked for at once | From the tab's menu |
| Adding and removing | Menu, or drag in and out; a group with no tab left is deleted | Menu, or drag in; menu to remove |
| Folding | Press the label. The tab that is shown stays in sight | Press the name or circle; Space or Enter on it with the keyboard |
| The group's menu | Name, colour, new tab in group, move to a new window, save and close, ungroup, delete | Name, colour, add tabs, close, ungroup |
| Keys | None of its own listed | The Menu key opens a group's menu from a tab; Ctrl+Left and Ctrl+Right move a tab or group that has the keyboard |
| Kept | On the device | Saved, and synced when the person syncs |

## 2. Rules

**The group**

- **GR1. A group holds one tab or more, and its tabs stand side by side.** A tab is in one group at most. There is no group in a group. When its last tab leaves or closes, the group is gone.
- **GR2. A group has a name and a colour.** The colours are blue, green, orange, purple, pink and teal, from `[groups-light]` and `[groups-dark]` of the palette. A new group takes the first of blue, orange, green, purple, pink and teal that no group has, and blue when all are taken. The name is the person's, at most 64 characters, without tabs or line breaks, and may be empty. **Colour is never the only mark:** a group with no name shows its colour's name ("Blue") on its label.

**Making and changing**

- **GR3. The menu of a tab** opens with a right press on the tab, or with Shift+F10 or the Menu key on the tab that has the keyboard. It has: "Add to new group"; "Add to group “Name”" for each other group; "Remove from group" for a tab in a group; "Move to a new window" if the window has more than one tab, and "Move to window: …" for each other window of the same kind (rules WN5 and WN6 of [windows.md](windows.md)); "Close tab". "Add to new group" makes the group and opens its menu with the keyboard in the name. A tab that is added to a group moves to the group's end. A tab that is removed moves to just after the group.
- **GR4. The menu of a group** opens with a right press on its label, or with Shift+F10 or the Menu key on the label. It has: the field "Group name"; the six colours, each with its name, the present one marked; "New tab in group"; "Ungroup" (the tabs stay); "Close group" (its tabs close). A change of name or colour takes effect at once; Enter in the name closes the menu. A new tab of the group has the keyboard in the address field (TB4). Escape closes the menu and gives the keyboard back to where it was.
- **GR5. Dragging a tab onto another** makes a group of the two, or adds the dragged tab to the other's group. "Onto" is from where the front edge of the dragged tab is a quarter of the way across the other tab's face (a quarter of the narrower of the two) to where the two change places (TB7), on the side that the hand is going to, so that a tab just passed is not marked; the hand has turned when it has come back more than 8 pixels. A tab held there for half a second is marked with the ring, and letting go then groups. Letting go without the mark leaves the tab where the drag has moved it and groups nothing. A tab is not marked on a tab or the label of its own group. A label is the same: a tab held there for half a second marks it, and letting go then adds the tab to that group, folded or open; a drag that does not wait passes the label. Escape puts everything back as it was at the press.
- **GR6. Moving a tab into and out of a group.** A tab that a drag puts between two tabs of an open group, or between its label and its first tab, joins it. A tab of a group leaves it to the left when it passes the label (TB7), and to the right when its middle passes the outer edge of the band (after the last tab), even if the tab then stands right beside the group. By key (Ctrl+Shift+Page Up and Page Down, rule TB7), a tab at the edge of its group first leaves it without changing place; a tab beside an open group first joins it without changing place; a folded group is passed over whole.
- **GR7. Moving a group.** Dragging its label, or Ctrl+Shift+Page Up and Page Down with the keyboard on the label, moves the whole group. It passes another group whole. A dragged label is drawn under the pointer with its tabs, as a dragged tab is (TB7), and passes what stands beside it by the same rule. Escape puts a dragged group back. A press on a label that moves less than 4 pixels is a press (GR8), not a drag.

**Folding**

- **GR8. Pressing the label** (a click, Space or Enter) folds or opens the group. A folded group is its label alone, with the number of its tabs ("Shop 2"). If the shown tab is in the group, the first tab that is not in a folded group is shown. If there is none, the group does not fold, and the window says "Every tab is in this group, so it cannot be folded."
- **GR9. The shown tab is never in a folded group, and a folded tab is out of the way.** Whatever would show a tab of a folded group, or put the shown tab into one, opens that group: a reopened tab, a page of the browser's own that is already open, "Add to group" or a drop on a folded label (GR3, GR5), and the last tab in sight closing. The next and previous tab, and the numbers 1 to 9, count only the tabs that are in sight, and Tab does not stop on a hidden tab.

**Other tabs and windows**

- **GR10. A new tab** (rule TB4) is after the last tab and in no group. "New tab in group" opens one at the group's end. A closed tab that is reopened (TB8) comes back into its group if the group is still there, and into no group if it is gone. "Close group" closes its tabs as if each were closed; if it held every tab, the window closes (TB5).

**Keeping**

- **GR11. A group is kept with the tabs of last time, and only then.** It is in the same file as their addresses (rule TB11), and goes when that file goes. A group is written as one line before its tabs and one after them:

  ```text
  https://example.org/
  #group <tab> blue <tab> open <tab> Research
  https://example.org/one
  https://example.org/two
  #end
  ```

  `<tab>` stands for one tab character. The second field is `open` or `folded`, the last is the name and may be empty. Only tabs with a page of the web are written (TB11), and a group with none of them is not written. At the start the window shows the first tab that is in no folded group; if there is none, it shows the first tab and opens its group. A file without such lines is read as before. A line that is not understood is passed over, and the addresses are still opened. Nothing about groups is sent anywhere. The groups of a private window, when there is one, are never written, as its tabs are not.

**Look**

- **GR12. The look** is [the main window's](main-window.md#4-measures): the band in the group's pale colour, 2 round its contents, corners 10, 2 between what is in it; the label in the strong colour, bold 12, 26 high (30 when folded). The label takes the width of its words, but is at most as wide as a tab (`tab_max_width`); a longer name ends in "…" as a tab's does (TB2), and the whole name stays in its tooltip and in its name for a screen reader. The number on a folded label is never cut off. The tabs share what is left (TB2). There is no thin line (TB3) between the tabs of a group, or beside a group. The shown tab is as anywhere else (TB3). In high contrast there is no band of colour: the group has an edge round it, and the label is in the window's text colour.

**Screen readers**

- **GR13. The group is said in words.** A label is a button named "Tab group Research, 2 tabs" whose state is expanded or collapsed. A group of one is "1 tab". A tab in a group has the group at the end of its name: "Rust books, in group Research"; what rule TB10 says of the camera or microphone comes before it ("Blue room, camera and microphone in use, in group Research"). An unnamed group is named by its colour: "Blue". The menus are menus, the colours are radio items, and the chosen one says so. Making, folding, opening, ungrouping and closing a group are each said once in the window's status.

## 3. How it is tested

- The list of tabs and the row, without the window: GR1, GR2, GR6 to GR10, and the drag of GR5.
- The file of GR11: written, read back with names, colours and folded state; which tab a start shows when the first group, or every written tab, is folded; an old file; a broken line; nothing on disk while the setting does not ask for the tabs of last time.
- The page test of the tabs: a group is made, named and folded, and is there after a restart.
- The keys reach every action of GR3, GR4, GR7 and GR8 with no pointer, and the accessibility tree names each group.

## Sources

Read on 23 December 2026.

- [1] Mozilla Support, "Tab groups in Firefox", https://support.mozilla.org/en-US/kb/tab-groups
- [2] Google Chrome Help, "Manage tabs in Chrome", https://support.google.com/chrome/answer/2391819
- [3] Google Chrome Help, "Chrome keyboard shortcuts", https://support.google.com/chrome/answer/157179
