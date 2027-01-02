<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Fields for a colour, a date or a time

- **Status:** the colour field is built (issue #2684). The calendar of section 2 is a proposal: nothing of it is built.
- **Builds on:** [the list of a `<select>`](select.md) (where a thing stands), [a page's messages](page-messages.md) (the box).

## 1. The colour field

A press or a key press on `<input type=color>` asks the window for a colour, by the rule of a file field: only for a frame that the press reaches, and one dialog or one tab for each press.

- On Windows the system's colour dialog opens. It keeps nothing: its "custom colours" end with it, in a private window too.
- Elsewhere the window draws its own box, the one of a page's messages: 16 colours, a field for `#rrggbb`, Cancel and OK. OK is greyed while the field holds no colour. Escape and Cancel change nothing. The box goes when its tab does.
- The page gets `input` and `change` when the value changes, and nothing when the dialog is closed.
- Not offered: the alpha and the Display P3 colours that `alpha` and `colorspace` allow. Neither dialog has them.

## 2. Date, time, month and week (proposal)

**Today.** Each is a text field: the person types `2027-03-04`, `13:45`, `2027-03`, `2027-W09` or `2027-03-04T13:45`, and the field has a value once the whole of it is there. Nothing shows the form that is wanted. A screen reader is given the kind of the field, as far as it is given a page's fields at all ([limitations](../../limitations.md#screen-readers)).

**Proposed**, in this order:

1. **DT1. The form is shown.** An empty field shows `yyyy-mm-dd`, `hh:mm` and so on in grey. This alone removes most of the guessing and needs no new window part.
2. **DT2. Typing stays.** A calendar is a second way and never the only one.
3. **DT3. A button in the field,** drawn by the page's field as other browsers do, opens the calendar: also Alt+Down. A press on the text only puts the caret there.
4. **DT4. The window draws the calendar,** not the page, on Windows and Linux alike, so that it is the same on both and the page cannot read or restyle it. It is asked for as the colour is, and stands as the list of a `<select>` does (SL1, SL2).
5. **DT5. A grid of one month,** weeks from Monday, with the week's number at the left. A button and a list for the month and the year over it. `min`, `max` and `step` grey what cannot be chosen.
6. **DT6. Keys:** arrows move by day and week, Page Up and Page Down by month, with Shift by year, Home and End to the ends of the week. Enter chooses, Escape changes nothing.
7. **DT7. A screen reader** gets a dialog with a grid; each day is named in full ("Thursday 4 March 2027"), and a greyed one says so.
8. **DT8. Time** has no calendar: the field and DT1 are enough. `datetime-local` opens the calendar for its date and keeps the time that was typed. `month` shows twelve months, `week` picks whole rows.

Not proposed: the form of the person's own country (`4.3.2027`). The value the page gets is always the one above; showing another form is a separate decision.
