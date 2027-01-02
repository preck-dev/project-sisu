<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# A model of the first-run screen's rules

This folder belongs to [../../first-run.md](../../first-run.md). It holds the small program that produced the drawings and the worked tables of that document (sections 3.3, 5.1, 5.3, 5.5, 6.1, 6.3, 6.4, 7.1, 7.2, 8.3, 8.4, 10.2, 10.3 and 12), and its output. It was changed on 10 December 2026 with the document, after the legal review (issue #175): the record with one entry for each time step 1 was finished (FR9), step 1 shown again (FR11), the room for the short notice in the drawing of section 5.1, and the check on names (FX3). It was changed again on 11 December 2026 (issue #218), after [the specification of the requests the browser makes on its own](../../own-requests.md): the last row of the comparison of section 6.4 reads "Sent about you to the makers of this browser", and a check keeps those words there. It was changed a third time on that day (issue #233), after the legal review of the questions that that specification puts to a lawyer: the short notice takes about nine lines, in the placeholder's own words and in the room that the drawing of section 5.1 leaves. Both come from one number, and a check fails if the placeholder does not name it.

It is a throwaway. It is written in JavaScript, not Rust, so that it can be run with nothing to build, like the model of the site button, which issue #278 replaced with unit tests. It is not part of the browser and nothing depends on it. When the unit tests of section 13.1 of the document exist, this folder should be deleted.

| File | What it is |
| --- | --- |
| `model.mjs` | Every word of the screen (FX1); what each mode sets (FP1, FP2); which steps a start shows (FR1, FR11, FI2 to FI4); what the record holds (FR9); the screen as a machine that takes one key at a time (FN, FM, FK); switching the mode and closing the browser (FC2 to FC10). Each part is marked with the rules it carries out |
| `examples.mjs` | The starts, key presses, switches and closes of the document's tables, the drawings, and the checks |
| `expected.txt` | What `examples.mjs` printed on 11 December 2026, after the change of issue #233 |

## Running it

It needs Node 22 or later and nothing else:

```sh
cd docs/design/first-run/model
node examples.mjs > out.txt
diff out.txt expected.txt && echo same
```

The output is written as the drawings and tables of the document, so each can be compared with its section line by line. The last section, `Check`, is not in the document: it counts what was worked and says whether the model's own checks passed.

## What it was run with

Node 22.23.3, on Linux.

## What the checks are

`examples.mjs` ends with a non-zero exit code if any of these fails:

- a run of key presses ends somewhere else than its row says it should;
- a run that did not reach the end wrote something to the profile, or any run sent something;
- a run of step 1 shown again changed anything in the record but its new, last entry, or reached the end and wrote nothing;
- a correction of wording shows a screen, a changed notice asks for the terms to be accepted again, or step 1 shown again leads to the welcome page;
- a hand-over that is behind only by a correction of wording shows a step, or one that is behind by a change that matters shows none (FI4);
- a run that reached the end has no mode, or a run that quit kept the address it was started with;
- the address of a second start is not opened after the screen in the order in which it came, is kept after quitting, or more than 20 are kept, or a second start sends or writes something (FR12);
- Tab does not visit the controls of a view in the order in which they stand on the screen, does not come round to the first, or Shift+Tab is not the same order backwards;
- a setting that a mode sets has no sentence in a description, or a sentence of a description states no setting;
- a switch of the mode leaves a setting away from the new mode's value;
- the list of sites to keep keeps the data of a site shown inside a kept site;
- a string has no place in the table of section 12; a string mentions donations, or holds the name of the product or of the project; a string that is not legal wording holds the company's name; a string of legal wording is not marked as a placeholder, or another string is;
- a sentence of a description is longer than 25 words;
- the placeholder of the short notice does not name the number of lines that the drawing of section 5.1 leaves room for (FN1);
- the last row of the comparison, or the sentence above the two choices, is without the words "about you to the makers of this browser" (section 6.4 and FX5): without them the row would say that nothing at all is sent, which stops being true with the first check for updates.

## Where it falls short of the rules

- **It draws nothing.** A view is a list of controls in the order in which they stand. Sizes, colours, the focus ring, wrapping at large text and scrolling are not in it.
- **The text regions do not scroll.** The arrow keys in a full text or in the comparison do nothing in the model; in the browser they scroll.
- **Nothing is stored and nothing is deleted.** A profile is a value in memory, and closing the browser is a function that says which sites' data would go. Whether the engine can delete it is section 14 of the document.
- **The installer is a value too:** what it handed over, and for which account.
- **So is the list of versions.** The model is told which version is a change that matters; in the project that mark is set by those who write the texts. The line that says what changed is not in the model, and the drawing of section 5.5 shows where it stands.
- **The seven lines of dots in the drawing of section 5.1 are not on the screen.** They mark the room that the short notice takes.
- **No pointer.** Clicking is not modelled; every control that a key can press, a click can press.
- **The mode's four settings do nothing here.** The model holds their values; cookies, connections and fingerprinting are not in it.
- **Nothing about time.** What test FT2 must see in the 70 minutes after the screen is finished is not in this model. The moment of the first check is worked in [the model of the browser's own requests](../../own-requests/model/README.md), row 2 of its worked days.
