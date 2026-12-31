<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# What a page gives a screen reader, and what it takes to give it the rest

- **Status:** research. Its proposed issues ([section 12](#12-proposed-issues)) are not filed, and its decisions ([section 9](#9-decisions-for-the-owner)) are the owner's
- **Date:** 10 December 2026
- **Issue:** [#121](https://github.com/Preckster/project-sisu/issues/121)
- **Builds on:** [the route for screen readers on Windows](accessibility-route.md), limits 2 to 4 in its section 6 and follow-up 7 in its section 11

The trial of the route found that a page's headings and links reach a screen reader's interface on Windows, and that the words of a paragraph, lists, buttons, form fields and images do not. It called this the larger unknown. This document measures it: what Servo's tree of a page holds for each kind of content, what of that reaches UI Automation, where in Servo each missing kind would come from, what Servo's own developers have under way, and what is left for us.

**One thing was not done, as before: nobody listened to a screen reader.** Everything here is what UI Automation offers, read by a program of ours on the checks' Windows runner, and what Servo hands over before any platform is involved, read on Linux. What NVDA or Narrator say of it needs a person ([proposed issue 4](#12-proposed-issues)).

**Nothing was opened, commented on or reacted to upstream.** Servo's and AccessKit's issues and pull requests were read, and nothing else.

**What was looked at.** Everything was read or run on 10 December 2026.

| | Version | Where |
| --- | --- | --- |
| This repository | branch `dev` at `71d2d19` for every measurement. `dev` was at `bda538c` when this was written; nothing under `components/` or `ports/` had changed in between. The engine is Servo at the baseline `5118b4a` (9 December 2026) | paths without a link are in this repository, and line numbers are those of `71d2d19` |
| Upstream Servo | `main` at `2ad3e20` (10 December 2026), eleven commits past our baseline, none of which touches a file of the accessibility code | [`results/upstream-state.txt`](accessibility-page-content/results/upstream-state.txt) |
| AccessKit | `accesskit` 0.25.2, `accesskit_consumer` 0.39.2, `accesskit_windows` 0.35.2: the versions in our `Cargo.lock` | crates.io |
| The Windows runner | GitHub's `windows-2022` image 20261129.381.1, Windows Server 2022 (10.0.20348) | [`results/environment.txt`](accessibility-page-content/results/environment.txt) |
| Linux | a build container, Debian 13, Rust 1.99.1, a debug build | the same file |

## In brief

| Question | Answer |
| --- | --- |
| What does a page give a screen reader today? | Its skeleton. On a page of ours with one of each kind of content, 135 elements in all, 48 reached UI Automation and 18 of them had a name: the headings, the links, and the regions that the page names with `aria-label`. That is enough to move through a page by headings, links and regions ([section 3](#3-the-census-what-reaches-a-screen-reader-today)). |
| What is missing? | Everything a person reads or fills in. Paragraphs are there as groups with no words. Lists, buttons, every kind of form field, images, tables and the content of frames are not there at all. Twenty-one kinds are listed in [section 3.3](#33-the-table-of-missing-content). |
| Are the words lost inside Servo? | No. Servo's tree holds the words of every text node. They are dropped one step later, because the library that speaks to the platform passes over text nodes of the kind Servo sends, and offers a document's text only for a role that Servo does not give its pages ([section 4.1](#41-text-is-the-hard-one)). |
| Is Servo working on it? | Yes, steadily and in small steps: at least 67 pull requests on accessibility merged in 2026, five of them in the first eight days of December, 50 of the 67 by one person. Lists, names from other elements, text selection and more requests from outside each have an open issue from the last ten days. Form fields, images, tables and frames have none of their own ([section 6](#6-upstream-servo-what-is-under-way-and-how-likely-it-is-to-land)). |
| How likely is it to land? | The simple roles and names: likely, and soon, on the evidence of the last month. Reading text and filling in forms: uncertain and not soon. They wait on a question upstream has had open since August with nobody assigned, and on AccessKit, whose own description says it does not yet support rich text. The public funding that paid for the work so far is listed by its funder as past ([section 6](#6-upstream-servo-what-is-under-way-and-how-likely-it-is-to-land)). |
| What happens when the tree does hold these things? | A throwaway change of 253 lines to one file of Servo gave lists, buttons, fields, images and tables a role from the element's name and attributes. On the Windows runner 98 of the 135 elements then reached UI Automation, 43 with a name, and a button pressed from outside was pressed in the page. Typing into a field from outside was accepted and did nothing, and five things turned up that a real mapping has to get right, a leaked password among them ([section 5](#5-the-probe-what-a-platform-is-given-once-the-tree-holds-more)). |
| What is ours to write? | Not the mapping inside Servo: upstream is rewriting that file week by week, and it would be the same work done twice. Ours are the measurement kept as a check, so that every monthly merge of Servo shows what a screen reader gained; the embedder's half of keyboard focus; an honest statement of what works; and the test by a person ([section 7](#7-what-is-ours-to-write-and-what-is-not)). |
| How honest can a "screen-reader ready" claim be? | For pages, today, not at all. What can be said truthfully is narrower: with a preference switched on, a page's headings, links and named regions are offered to assistive tools; its text and its forms are not; nobody has tested it with a screen reader ([section 8](#8-how-honest-a-claim-can-be)). |

## 1. What issue #121 asks for, and where it is

| Asked for | Where |
| --- | --- |
| Each missing kind of content, measured at a named commit | [Section 3](#3-the-census-what-reaches-a-screen-reader-today), at `dev` `71d2d19` |
| Where in Servo each would come from | [Section 4](#4-where-each-missing-kind-would-come-from) |
| The state of Servo's own work on each, with links | Sections [4](#4-where-each-missing-kind-would-come-from) and [6](#6-upstream-servo-what-is-under-way-and-how-likely-it-is-to-land) |
| Proposed issues for what is ours to write, with testable criteria | [Section 12](#12-proposed-issues) |
| Nothing opened or commented upstream | Nothing was. What is worth telling upstream is [decision 2](#9-decisions-for-the-owner) |

## 2. How Servo makes a page's tree

Servo describes each page as a tree in the form AccessKit defines, and hands it to the application that embeds it; the application passes it to AccessKit's adapter for the platform, which on Windows answers UI Automation.[1] The [route document](accessibility-route.md), section 3.1, describes the join. What matters here is how the tree is filled, in `components/layout/accessibility/`:

- **One node for every element and every text node.** The tree follows the page's flat tree, the one layout walks (`accessibility_node.rs:250`). That includes the inner parts Servo itself builds for a text field or a video player, and leaves out what CSS generates.
- **A role from a table.** An element's role is looked up by its name in a table of 25 entries (`accessibility_node.rs:1111`); links and the six headings are handled beside it (lines 353 to 364). Everything else becomes a generic container. A `role` attribute is honoured for 37 ARIA roles, chosen because they need no states and no name (`components/shared/layout/accessibility.rs:33`).
- **A name for some.** A heading or a link is named from the text inside it (`accessibility_node.rs:1149`). Fourteen roles take a name from `aria-label` (lines 998 and 1153). No other source of a name is read.
- **Text nodes become text runs** that carry the text as layout rendered it (lines 326 and 477 to 482).
- **Hidden means `display: none`** and nothing else (line 469).
- **Three requests from outside are carried out:** press, take the keyboard, and scroll into view. Any other is dropped without an answer (`components/script/dom/window/window.rs:4112` to `4157`).
- **Only the top document of a web view has a tree** (`components/constellation/constellation.rs:3577`). Servo's own description says frames are not supported.[2]
- **All of it is off by default** (`components/config/prefs.rs:562`), "while the system is being developed".[3]

Between Servo and the platform sits AccessKit's reader of trees, `accesskit_consumer`, which every adapter is built on. It passes over generic containers and text runs and keeps their children (`src/filters.rs:32`), and leaves out whatever is marked hidden.

## 3. The census: what reaches a screen reader today

### 3.1 The page and the method

[`census/page.html`](accessibility-page-content/census/page.html) has one of each kind of content a screen reader has to be given: text in its forms, lists, buttons, every common form field, images, a table, a frame, and the things that are easy to get wrong, such as hidden text and generated text. Every element has an `id`, 135 in all, and the words in it say what it is, so that every line of every result can be traced to its element. **The evidence below is cited by `id`, not by line number.**

It was read in two ways.

- **On Linux, before any platform.** [`census/accessibility_census.rs`](accessibility-page-content/census/accessibility_census.rs) loads the page through Servo's embedding interface with accessibility switched on, and prints every node Servo sends, marked `+` if AccessKit's reader keeps it, `-` if it is passed over, and `x` if it is left out with everything under it. Then it prints the tree a platform adapter walks. This is not the Linux screen-reader interface (AT-SPI); it is the step before it, and it is the same on every system. The output is [`results/census-as-it-is.txt`](accessibility-page-content/results/census-as-it-is.txt).
- **On the Windows runner, through UI Automation.** The Windows build job of a trial branch started the servoshell it had just built on the page, with `--pref accessibility_enabled=true`, and read its window with `uia-dump`, the client of the route's trial, extended to print four more patterns. The output is [`results/uia-as-it-is.txt`](accessibility-page-content/results/uia-as-it-is.txt).

The Web Platform Tests have directories for accessibility, which Servo's usual run leaves out. They were run as a third measure ([section 6](#6-upstream-servo-what-is-under-way-and-how-likely-it-is-to-land)).

### 3.2 What was found

Servo sent 497 nodes for the page. AccessKit's reader kept 51, passed over 322 and left out 124.

| Of the page's 135 elements with an `id` | Number |
| --- | --- |
| Kept, and so offered to the platform | 48 |
| Passed over as generic containers | 81 |
| Left out as hidden: the words inside a closed `details`, and the `title` of the drawing | 2 |
| Not in the tree at all: the four `option` elements | 4 |

On Windows the same 48 reached UI Automation, under one more element for the document, and 18 of them had a name: eight headings, two links, seven regions named by `aria-label`, and the navigation. The two runs agree element for element.

Of the 264 text nodes, 88 carried words in the tree, 66 carried a single space, and 110 were hidden or empty. **None of the 88 reached UI Automation.** A paragraph on Windows is this, and nothing below it:

```text
Group "" said-as="group" id="p-plain" aria-role="paragraph"
```

The part of the page with the buttons, the form and the images is this, in full:

```text
Group "Buttons" said-as="region" id="controls" aria-role="region"
  Text "Buttons" said-as="heading" id="h2-controls" aria-role="heading" aria-properties="level=2" level=3
Group "Form fields" said-as="region" id="fields" aria-role="region"
  Text "Form fields" said-as="heading" id="h2-fields" aria-role="heading" aria-properties="level=2" level=3
Group "Images" said-as="region" id="images" aria-role="region"
  Text "Images" said-as="heading" id="h2-images" aria-role="heading" aria-properties="level=2" level=3
  Hyperlink "" said-as="link" id="link-image" aria-role="link" focusable patterns=[Invoke, Value="https://example.org/image"]
```

Ten buttons and the like, twenty-odd form fields and nine images and drawings are behind those seven lines. The last line is a link around an image: a link with no name.

### 3.3 The table of missing content

"In Servo's tree" is what `census-as-it-is.txt` shows for the `id`s named; "reaches UI Automation" is what `uia-as-it-is.txt` shows.

| # | Kind of content | `id`s in the census page | In Servo's tree at `71d2d19` | Reaches UI Automation |
| --- | --- | --- | --- | --- |
| 1 | The words of a paragraph, and of any text outside a heading or a link | `p-plain`, `p-long`, `quote-text`, `pre` | The paragraph has a role. Its words are in a text run below it | The paragraph, as a group with no name. No words |
| 2 | Lines, words and characters of text, and where they are on screen | `p-long`, `br` | Nothing: a text run has its text and no more. No text node has a position | Nothing |
| 3 | Lists and their items, bullets and numbers | `ul`, `ol`, `ul-li-1`, `ol-li-1` | Generic containers. The bullets and numbers are not in the tree | Nothing. A description list (`dl`) and its parts are there, without words |
| 4 | Buttons | `button`, `button-disabled`, `input-button`, `input-submit` | Generic containers | Nothing |
| 5 | Text fields: that they are fields, what is in them, typing | `input-text`, `input-email`, `textarea`, `editable` | Generic containers. The value is there as a text run inside the field's inner parts | Nothing |
| 6 | Checkboxes, radio buttons and sliders, and their state | `checkbox`, `radio-1`, `input-range` | Generic containers, with nothing that says ticked or not | Nothing |
| 7 | Drop-downs and list boxes, and their options | `select`, `select-multiple`, `option-1` | Generic containers with the chosen option's text. The options are not in the tree | Nothing |
| 8 | The name of a field: from a `label`, from another element, from a placeholder | `label-text`, `label-wrap`, `input-labelledby`, `input-placeholder` | The label's words are a text run of their own, tied to nothing | Nothing |
| 9 | Images and their descriptions; figures; drawings | `img-alt`, `img-in-link`, `figure`, `svg`, `canvas` | Generic containers. `alt` is not read | Nothing. A link around an image has an empty name |
| 10 | Tables: rows, cells, headers, caption | `table`, `tr-head`, `th-1`, `td` | Generic containers | Nothing |
| 11 | The content of a frame | `iframe` | A generic container with nothing below it | Nothing |
| 12 | Text that CSS generates | `generated` | Not in the tree. The paragraph's own words are | Nothing |
| 13 | Content hidden from everyone, or from assistive tools only | `invisible` (`visibility: hidden`), `hidden-aria` (`aria-hidden`) | **Present, with their words, as if visible** at `71d2d19`. Since issues #2479 and #2510 the words and `aria-label` names of hidden content are left out | Both paragraphs, as groups. Their words would follow the moment text does |
| 14 | Controls made with ARIA, and ARIA states | `div-button`, `aria-checkbox`, `aria-textbox`, `aria-listitem`, `button-pressed`, `button-expanded` | Generic containers. No state is read | Nothing. `aria-list` is a list with no items |
| 15 | Which element has the keyboard | — | The tree records it, when the element is not a generic container | The window, whatever is done ([5.3](#53-requests-from-outside)) |
| 16 | Requests from outside: press, type, select | — | Press, take the keyboard and scroll are carried out. The rest are dropped | Offered on links only |
| 17 | Disclosures, dialogs, live regions, progress and meters | `details`, `summary`, `dialog`, `live`, `progress`, `meter`, `output` | Generic containers. A closed `details` hides its content, correctly | Nothing. `role="alert"` is there, without words |
| 18 | The controls of a video or audio player | `video`, `audio` | Their inner parts, as generic containers with Servo's own `id`s | Nothing |
| 19 | The language of a passage | `p-lang` | Not read | Nothing |
| 20 | Tooltips and descriptions | `p-title`, `img-title`, `input-described` | Not read | Nothing |
| 21 | The role of some elements that depends on where they are | `banner`, `footer`, `text` | `header`, `footer` and `section` get one role wherever they stand | As in the tree |

Row 13 was the one fault in this table that is not an absence. It did no harm while no words reached the platform, and would have turned into words read aloud that the page's author hid, on the day text is exposed. It is mended (#2479, #2510).

## 4. Where each missing kind would come from

"Whose" says who would have to write it: Servo upstream, AccessKit, or us. The upstream column gives the issue that covers the kind; [#46241](https://github.com/servo/servo/issues/46241), "More sophisticated accessibility role and attribute mapping from DOM nodes", is the general issue that everything without one of its own falls under. Its last comment is from 28 September.

| # | Kind | Where in Servo it would come from | Upstream, on 10 December 2026 | Whose |
| --- | --- | --- | --- | --- |
| 1 | Words of text | They are in the tree already (`accessibility_node.rs:482`, from `components/layout/dom.rs:454`). What is missing is a form the platform library will show: [4.1](#41-text-is-the-hard-one) | [#47164](https://github.com/servo/servo/issues/47164), "Figure out how to handle text nodes/fragments", open since 11 August, nobody assigned. [#50447](https://github.com/servo/servo/issues/50447), on the role of the page's root, open, nobody assigned | Servo and AccessKit |
| 2 | Lines, words, characters, positions | Layout has all of it. It cuts a text node into text fragments as it places the text on lines, and each fragment knows which characters of the node it holds (`components/layout/fragment_tree/fragment.rs:124` and `:136`). Word boundaries are found for selection with the same library a tree would use (`components/layout/selection.rs:109`). None of it is asked for by the accessibility code: the note at `accessibility_node.rs:516` says that a text node gets no position | The same #47164. Text selection is [#50640](https://github.com/servo/servo/issues/50640), [#50641](https://github.com/servo/servo/issues/50641) and [#50642](https://github.com/servo/servo/issues/50642), all opened 8 December, the first two assigned | Servo |
| 3 | Lists | Three entries in the table of roles. Bullets and numbers are made by layout from the `::marker` pseudo-element (`components/layout/lists.rs:18`); the tree does not walk pseudo-elements, which layout reaches through `with_pseudo` (`components/shared/layout/layout_element.rs:46`) | [#50407](https://github.com/servo/servo/issues/50407), "Add support for `<ul>`, `<ol>` and `<li>`", opened 1 December, nobody assigned. It names the markers | Servo |
| 4 | Buttons | A role, a name from the content (the list at `accessibility_node.rs:1149` has only headings and links), the press and keyboard requests, and "disabled" from the element's state, which style already reads (`components/script/layout_dom/servo_dangerous_style_element.rs:204`) | No issue of its own. The requests are [#50372](https://github.com/servo/servo/issues/50372), [#50373](https://github.com/servo/servo/issues/50373) and [#50374](https://github.com/servo/servo/issues/50374), opened 30 November, nobody assigned | Servo |
| 5 | Text fields | A role from the `type`. The value is already in the tree, as the text run inside the field's inner parts, and a password arrives already masked. Typing needs the request to set a value, which `window.rs:4157` drops, and the caret and selection of row 2 | No issue for the role or the value. #50642 for selection in fields, nobody assigned | Servo |
| 6 | Checkboxes, radio buttons, sliders | A role from the `type`, and the live state. The state is in the script side of the engine and mirrored in the element's state bits; the `checked` attribute is only the starting state | No issue | Servo |
| 7 | Drop-downs and their options | The options would have to come from the DOM, not from the flat tree, where the field's inner parts stand in their place. The opened list is drawn by the application, not by the page | No issue | Servo, and the embedder for the opened list |
| 8 | Names of fields | The steps of the accessible-name computation that follow `aria-label`: `aria-labelledby`, `label`, `alt`, `title`, placeholder | [#50418](https://github.com/servo/servo/issues/50418), "Accessible name computation", opened 1 December, nobody assigned. [#50514](https://github.com/servo/servo/issues/50514) for `aria-labelledby`, opened 4 December, assigned | Servo |
| 9 | Images | A role, and `alt` read as `aria-label` is read today. An empty `alt` has to make the image disappear, not appear without a name. `role="img"` is not among the 37 ARIA roles honoured | No issue of its own; #50418 for the name | Servo |
| 10 | Tables | Roles from the element names; positions and spans from the attributes or from layout's own model of the table (`components/layout/table/`) | No issue | Servo |
| 11 | Frames | Each frame's document would need a tree of its own, hung into its parent's at the frame's node as the web view's tree is hung into the window's. Layout knows the frame's document (`components/shared/layout/layout_node.rs:233`); the switch is sent to the top document only (`constellation.rs:3577`) | No issue. Servo's description: "We currently don't support accessibility trees in IFrames"[2] | Servo |
| 12 | Generated text | The same walk of pseudo-elements as row 3 | #50407 names it for markers only | Servo |
| 13 | Hidden content | `visibility` from the element's style, beside the test for `display` at `accessibility_node.rs:469`; `aria-hidden` from the attribute | No open issue. [#46809](https://github.com/servo/servo/issues/46809), closed 29 September, covered what is not rendered | Servo |
| 14 | ARIA controls and states | The roles left out of the list of 37 because they need states, and the states themselves | [#46242](https://github.com/servo/servo/issues/46242), "ARIA role support", assigned, last changed 28 July; [#48459](https://github.com/servo/servo/issues/48459) | Servo |
| 15 | Keyboard focus | Servo's half is done (`components/layout/accessibility/accessibility_tree.rs:377`). The other half is the application's: its own tree has to point into the page when the page has the keyboard ([5.3](#53-requests-from-outside)) | [#46744](https://github.com/servo/servo/issues/46744), assigned, open | Servo's half: Servo. **The embedder's half: us** |
| 16 | Requests from outside | More arms in one `match` (`window.rs:4112`), and each node saying which requests it takes | [#46240](https://github.com/servo/servo/issues/46240), assigned; the last pull request for it merged 8 December | Servo |
| 17 | Disclosures, dialogs, live regions, progress | Roles and states, as rows 4 and 14 | No issue of their own | Servo |
| 18 | Media controls | The inner parts need names, or the player needs one role and its inner parts hidden | No issue | Servo |
| 19 | Language | The `lang` attribute, inherited | No issue | Servo |
| 20 | Tooltips and descriptions | `title` and `aria-describedby` | Under #50418 | Servo |
| 21 | Roles that depend on place | The element's ancestors and its name | [#50403](https://github.com/servo/servo/issues/50403), assigned; [#50408](https://github.com/servo/servo/issues/50408) | Servo |

AccessKit has a property or a role for every row: roles for lists, list markers, buttons, each kind of field, images, tables and their parts; and properties for a value, ticked or not, a numeric range, disabled, read-only, required, a description, a tooltip, a placeholder, a language, a position in a table and in a set (`accesskit` 0.25.2, `src/lib.rs`). Nothing in rows 3 to 21 waits on AccessKit. Rows 1 and 2 do.

### 4.1 Text is the hard one

Every other row is a matter of reading something Servo already knows and writing it into a node. Text is not, for three reasons that are not Servo's alone.

**The library passes over text runs.** In AccessKit a text run is a piece of text inside something that offers text. It is never an element of its own (`accesskit_consumer` 0.39.2, `src/filters.rs:32`). Its text is offered through the platform's interface for text, which on Windows is the Text pattern, the interface Microsoft's guidance asks of text fields and documents.[4] AccessKit offers that only on text fields and on nodes whose role is `Label`, `Document` or `Terminal`, and only when the runs below say how long each character is (`src/text.rs:1483`). A Servo page's root has the role `RootWebArea`. Windows is told it is a document (`accesskit_windows` 0.35.2, `src/node.rs:173`), and it offers no text.

**So there are two ways to give a paragraph its words, and the probe tried both** ([5.4](#54-text-two-ways)). Each text node can be a `Label`, which is what AccessKit calls static text: an element with a name. Or the root can be a `Document` whose runs carry character lengths, and the platform reads the page as one text. The first works with AccessKit as it is and gives no reading by line or by word. The second is the form AccessKit intends, and AccessKit's own description says where it stands: its adapters "don't yet support rich text or hypertext".[5]

**The detail the second way needs is the open question upstream.** A run for each line, the length of each character, where each word starts, and where each character is on screen: this is what #47164 asks about, in three questions, since August. AccessKit records the start of a word as a number up to 255 (`accesskit` 0.25.2, `src/lib.rs:866` and `:2388`), so a run cannot be a whole paragraph; it has to be a line, and lines are known only after layout.

## 5. The probe: what a platform is given once the tree holds more

Reading code says what is missing. It does not say what a platform does with it once it is there, or what else turns up. For that, a throwaway change was made to Servo and the census repeated.

### 5.1 What it changed

[`probe/servo-probe.patch`](accessibility-page-content/probe/servo-probe.patch) is the whole of it: 253 lines added and 9 removed in `accessibility_node.rs`, and nothing anywhere else. It is switched by an environment variable and does nothing when the variable is not set. **It is a record. It was never merged, and it must not be: it reads attributes where the live state is needed, and [5.5](#55-what-the-probe-turned-up) lists what it exposes that it should not.**

| Word in the variable | What it does |
| --- | --- |
| `roles` | Gives lists, buttons, images, each kind of `input`, `textarea`, `select`, tables and figures a role from the element's name and attributes alone. Reads `alt`, `value`, `checked`, `disabled`, `min` and `max`. Names a button from its content. Says that controls can be pressed and can take the keyboard |
| `label` | Makes each text node a `Label` |
| `runs` | Keeps each text node a text run, adds the length of each character and the start of each word, and makes the page's root a `Document` |

It was run as `roles,label` and as `roles,runs`, on Linux ([`results/census-probe-roles-label.txt`](accessibility-page-content/results/census-probe-roles-label.txt), [`results/census-probe-roles-runs.txt`](accessibility-page-content/results/census-probe-roles-runs.txt)) and on the Windows runner ([`results/uia-probe.txt`](accessibility-page-content/results/uia-probe.txt), which holds four runs of servoshell one after another).

### 5.2 What UI Automation found

Of the 135 elements, 98 reached UI Automation and 43 had a name, against 48 and 18. Some of what Windows was given, from the `roles,label` run:

```text
List "" said-as="list" id="ul" aria-role="list"
  ListItem "" said-as="list item" id="ul-li-1" aria-role="listitem"
    Text "First bullet" said-as="text"
Button "A button" said-as="button" id="button" aria-role="button" focusable patterns=[Invoke]
Button "A disabled button" said-as="button" id="button-disabled" aria-role="button" disabled focusable patterns=[Invoke]
Edit "" said-as="edit" id="input-text" aria-role="textbox" focusable patterns=[Value="text field value"]
CheckBox "A ticked checkbox" said-as="check box" id="checkbox" aria-role="checkbox" focusable patterns=[Toggle=on]
ControlType50015 "Range field" said-as="slider" id="input-range" aria-role="slider" focusable patterns=[Invoke, RangeValue=30 in 0..100]
Image "An image with a description" said-as="image" id="img-alt" aria-role="img"
Hyperlink "" said-as="link" id="link-image" aria-role="link" focusable patterns=[Invoke, Value="https://example.org/image"]
  Image "An image inside a link" said-as="image" id="img-in-link" aria-role="img"
```

So the platform's side is ready for all of these: a role and a property in Servo's node become a type, a name and a pattern in UI Automation with nothing in between to write. What the probe did not do shows as plainly:

- **The field `input-text` has no name.** Its `label` is a text beside it. Nor has `input-labelledby`. Names are row 8, and the probe did not attempt them.
- **A list item has no bullet and no number**, and nothing says "1 of 2".
- **The link around an image still has an empty name,** though the image inside now has one: a link is named from text runs below it, and an image is not one.
- **The drop-down is a combo box that cannot be opened and has no options;** the list box is a list with no items.
- **The 37 elements that still do not arrive** are the `label`s and the `fieldset`; the controls made with ARIA; `details`, `dialog`, `form`, `progress`, `meter` and `output`; the preformatted text; the drawing and the canvas; the frame and the two players; the four options; and a few that should not arrive, such as the decorative image and the line break.

### 5.3 Requests from outside

The client then acted on the page as a screen reader would on its user's behalf.

| Request | UI Automation said | What happened |
| --- | --- | --- |
| Press the button `button` | done | **It was pressed.** The page's script changed the button's words, and the next reading found `Button "A button that was pressed"`. In both runs |
| Give the keyboard to the field `input-placeholder` | done | UI Automation still named the window as the holder of the keyboard. In both runs |
| Type "typed from outside" into that field | refused in `roles,label`, where the field offered no way to; done in `roles,runs` | **Nothing.** The field's content was unchanged in the reading that followed. Servo drops the request (`window.rs:4157`) |

The first row is the good news of the probe. Servo's path for a press, complete since servoshell began passing requests on (merged upstream on 30 November), works on Windows for a kind of element that upstream has not mapped yet.

The second row is ours to understand before we build our own interface. Servo's tree does record which element has the keyboard (`accessibility_tree.rs:377`), and it carries out the request (`window.rs:4124`). What the platform reports is decided one level up: the window's own tree has to say that the keyboard is inside the page, and servoshell says so only while its own web-view widget has the keyboard (`ports/servoshell/desktop/gui.rs:667`), which a request from outside does not change. That reading is the likely one and was not separated further. **In our interface this half is ours** ([proposed issue 3](#12-proposed-issues)).

The third row is why a form cannot be filled in from a screen reader's own commands however the roles are mapped. Typing on the keyboard is a different path, and was not part of this trial; what a screen reader says while a person types is rows 2 and 5.

### 5.4 Text, two ways

**As static text (`roles,label`).** Every piece of text became an element with the text as its name: 154 of them. The words of every paragraph, list item, cell and caption were there. Against that:

- 66 of the 154 are a single space, the white space between elements.
- All 154 are reported at position (0,0) with no size, because Servo gives no text node a position ([row 2](#33-the-table-of-missing-content)). Whether a screen reader treats such an element as on screen is not known.
- The sentence of `p-inline`, with a link, some code and stressed words in it, is ten pieces of text in and around four other elements, not one sentence.
- There is no line, no word and no caret, so nothing to read by line with.
- The hidden paragraphs' words are among them ([5.5](#55-what-the-probe-turned-up)).

**As one document (`roles,runs`).** The root offered the Text pattern, with the page's text in one piece of about 1,800 characters, and each text field offered its own. Against that:

- The pieces are joined with nothing between them: `Census heading oneTextA plain paragraph of the census.A paragraph with …`. Nothing says where a paragraph ends.
- The paragraphs themselves stay groups with no words. The text is reachable only through the root.
- The starts of words after the 255th character could not be recorded ([4.1](#41-text-is-the-hard-one)): `p-long` is 375 characters long, and the last word start in its run is at 251.
- AccessKit stops the program if a text run without text sits under a node that offers text (`accesskit_consumer` 0.39.2, `src/text.rs:732`). The probe had to hold back every text node that layout had not rendered yet.
- The hidden paragraphs' words are in it too.

Neither is something to ship. The first is small and crude; the second is the right shape and needs the detail of row 2 from Servo and more from AccessKit. Which of them a screen reader's user can read with is the first thing the test by a person would tell.

### 5.5 What the probe turned up

Five things turned up that are in no upstream issue that was found. Each becomes a fault the moment the missing roles or the text arrive. They are the reason to keep the census as a check ([proposed issue 1](#12-proposed-issues)).

| # | Finding | Evidence |
| --- | --- | --- |
| 1 | **Text hidden with `visibility: hidden` or `aria-hidden="true"` is exposed** like any other. This is in Servo as it is ([row 13](#33-the-table-of-missing-content)); the probe only made it reach the platform | `invisible` and `hidden-aria`, in every result |
| 2 | **A password can leak through the value.** Servo masks the text inside a password field itself, and that is all it sends today. The probe also copied the `value` attribute onto the field, as a careless mapping would. With runs below the field, UI Automation's Value pattern then returned `secret`: AccessKit takes text runs that are already masked as a sign that the value is too (`accesskit_consumer` 0.39.2, `src/node.rs:873`). A field's value must come from the same masked text as the screen | `input-password` in the `roles,runs` run of `uia-probe.txt` |
| 3 | **A placeholder reads as the field's content.** The placeholder is a text run inside the field's inner parts, like a value | `input-placeholder`: `Value="A placeholder"` |
| 4 | **The inner parts of a video or audio player arrive as buttons and sliders with no names,** twice over on this page, and carrying `id`s that are Servo's and not the page's | `play-pause-button`, `scrubber`, `mute-button`, `volume-level` |
| 5 | **Options are not in the tree** ([row 7](#33-the-table-of-missing-content)), so a mapping that walks the tree cannot find them | `option-1` and the three others, in no result |

### 5.6 A page in a process of its own

The route document listed pages in separate processes as not tried. They were tried here, with Servo as it is: servoshell with `--multiprocess` gave UI Automation the same tree, element for element, as without it. The tree crosses the process boundary.

## 6. Upstream Servo: what is under way and how likely it is to land

**Who and how much.** Accessibility is an item on Servo's roadmap, with Igalia and two developers named on it ([#4344](https://github.com/servo/servo/issues/4344)). In 2026, up to 10 December, 67 pull requests whose title says accessibility, a11y or AccessKit were merged, not counting dependency updates: between six and nine in every month since April, and five in December so far. That is a lower bound; some of the work has no such word in its title, the pull request for `aria-label` among them. One person wrote 50 of them, a second seven, a third three. None is open: the work lands in small pieces and does not wait. The file that holds the roles and names, 1,172 lines long, was changed by nine commits in the 31 days to 10 December, 409 lines added and 103 removed.

**In what order.** The developer who writes most of it has said why controls come late: "I've been hesitant to expose roles we don't correctly support - for example, until we support actions like `click`, I think exposing a node with `link` role would be misleading" (comment of 28 September on #46241). The last ten days follow that order:

| Merged | What |
| --- | --- |
| 30 November | Links: the role only with an `href`, the address, and the press and keyboard requests ([#50274](https://github.com/servo/servo/pull/50274)); servoshell passes requests on to Servo ([#50276](https://github.com/servo/servo/pull/50276)) |
| 1 December | Heading levels ([#50381](https://github.com/servo/servo/pull/50381)) |
| 2 December | Sixteen more roles, "cases where the role can be straightforwardly determined from the HTML element alone, and the corresponding ARIA role has no required states or properties" ([#50411](https://github.com/servo/servo/pull/50411)); servoshell on AccessKit 0.25 ([#50446](https://github.com/servo/servo/pull/50446)) |
| 4 December | The `id` of each element in the tree ([#50507](https://github.com/servo/servo/pull/50507)), which is what lets the census cite by `id` |
| 7 December | `aria-label` ([#50512](https://github.com/servo/servo/pull/50512)) |
| 8 December | Two more requests: take the keyboard, and scroll into view ([#50587](https://github.com/servo/servo/pull/50587)) |

All of these are in our tree: they are older than our baseline. The eleven commits upstream has made since touch no accessibility file.

**What the tests say.** The Web Platform Tests for accessible roles and names were run on our tree: 102 files, 2,061 checks, 643 passed ([`results/wpt-summary.txt`](accessibility-page-content/results/wpt-summary.txt)). By directory: roles and names from HTML, 250 of 896; the name computation, 102 of 515; ARIA roles, 272 of 588. The files for buttons, form fields and tables pass almost nothing: 1 of 9 for the name of a button, 0 of 7 for table roles, 8 of 80 for fields with placeholders. These tests ask Servo for a role and a name through WebDriver. They do not test what reaches a platform, and they do not test reading text.

**What it was paid with.** Igalia announced in October 2025 that Germany's Sovereign Tech Fund had commissioned "Initial Accessibility Support" for Servo, among other work, for the following year.[6] The fund's page lists the investment as 545,400 euros for 2025 and 2026, with the status "Past".[7] Igalia's report of 11 November 2026 says that, thanks to the investment, "Igalia has added a functional accessibility system for Servo WebViews".[8] No statement was found about what pays for the work from 2027. The pull requests of December show that it has not stopped.

**How likely each part is to land.** This is a judgement, on the evidence above and no more.

| Part | Judgement | Grounds |
| --- | --- | --- |
| Lists, and the remaining roles that need nothing but the element (rows 3, 21) | Likely, within weeks to a few months | The issues were opened in the same days as the pull request that added sixteen roles, by its author. It is the same shape of work |
| Names from other elements (row 8, and `alt` for row 9) | Likely, in steps | `aria-labelledby` is assigned, and the WebDriver method that the tests of names need was merged on 3 December ([#50375](https://github.com/servo/servo/pull/50375)) |
| Buttons, and requests on every element that takes them (rows 4, 16) | Likely, after the above | The order upstream has stated: requests first, then the roles that need them. The requests are landing |
| Checkboxes, fields, drop-downs, tables, images as such, media (rows 5, 6, 7, 10, 18) | Open. No issue of their own, so no sign of when | They are under the general issue only |
| Hidden content, placeholders, passwords (row 13, [5.5](#55-what-the-probe-turned-up)) | Unknown. Nobody upstream has written them down | No issue found |
| Text that can be read (rows 1, 2) | Uncertain, and not soon | The question is open since August with nobody on it, and it needs AccessKit to move as well |
| Frames (row 11) | Not soon | Stated as unsupported, with no issue |

**What reaches us without our doing anything.** Each monthly merge of Servo brings whatever has landed. What we do not have is a way to see what a merge brought. That is the first proposed issue.

**The risk in all of it** is that it rests largely on one person, and on funding whose published term ends with this year. If the work stops, the page's half of accessibility stops with it, at whatever the tree holds on that day. That is a reason to measure at every merge, and a reason not to promise a date.

## 7. What is ours to write, and what is not

**Not ours: the roles, names and states inside Servo's tree** (rows 3 to 14 and 16 to 21). The probe shows the mapping is not large: 253 lines covered some twenty kinds of element. But what it wrote is the easy part. The rest is the live state and its updates, the requests, the names, and the tests, and upstream is doing exactly that, in order, in the same file, to which 409 lines were added in the last month. A patch of ours there would conflict at every monthly merge and would be thrown away as upstream reaches each kind. Upstream's caution about order is also right: a button that announces itself and cannot be pressed is worse than no button.

**Not ours: text** (rows 1 and 2). It needs decisions in Servo's layout and in AccessKit that are theirs. The crude way, static text, is small enough that we could carry it; whether to is [decision 1](#9-decisions-for-the-owner), and the recommendation is not yet.

**Ours:**

1. **The measurement, kept.** The census as a test in our checks, with its expected result in the tree, so that a merge of Servo that changes what a screen reader gets shows it as a difference a reviewer reads. It also guards [5.5](#55-what-the-probe-turned-up): a password or a hidden paragraph that starts to arrive fails the check.
2. **The same on Windows,** as part of the permanent UI Automation check that the route document already proposes (its follow-up 6).
3. **The embedder's half of focus and requests** in our own interface: our window's tree pointing into the page when the page has the keyboard, and requests from the platform passed on to Servo. This belongs to the join the route document proposes (its follow-up 5), and [5.3](#53-requests-from-outside) adds two criteria to it.
4. **The test by a person,** now with a page that has everything on it.
5. **The statement of what works,** kept true at every merge ([section 8](#8-how-honest-a-claim-can-be)).
6. **What we found, told to upstream** by whoever the owner chooses ([decision 2](#9-decisions-for-the-owner)).

## 8. How honest a claim can be

A claim about screen readers is four claims, and they stand very differently.

| Level | What a user can do | Today, on this evidence | What would have to be true to claim it |
| --- | --- | --- | --- |
| 1 | Work the browser's own interface | Shown on a prototype, not built ([route document](accessibility-route.md)) | Its follow-ups 1 to 6 |
| 2 | Move through a page by headings, links and regions | Offered to UI Automation in servoshell, with the preference on. Not heard by anyone | The join in our interface; the test by a person; the heading levels of the route document's limit 5 settled |
| 3 | Read a page: its text, lists, images, tables | **No** | Rows 1, 3, 9, 10, 12 and 13 closed in the census, and a person reading the census page from top to bottom |
| 4 | Use a page: buttons, forms | **No** | Rows 4 to 8 and 14 to 16 closed, typing and its echo working, and a person filling in the census page's form |

Until levels 3 and 4 hold, "screen-reader ready", "accessible" or "works with NVDA" would be untrue of pages, in our browser as in servoshell. What can be said today without overstating:

> With a preference switched on, the headings, links and named regions of a page are offered to assistive tools on Windows. The text of pages, lists, images, tables and forms are not yet. This comes from Servo's accessibility support, which is in development. Nobody has tested it with a screen reader.

**Where the statement is, and who revises it** (issue [#159](https://github.com/Preckster/project-sisu/issues/159)). This paragraph is the project's statement of what works, and it is the wording for the first public release: decision 3 below was taken in favour of option (a), as decided on issues #72 and #121. It is word for word in [`README.md`](../../README.md), in [`docs/shell.md`](../shell.md#what-a-screen-reader-is-given) and in [`accessibility-route.md`](accessibility-route.md), and `etc/ci/check_accessibility_claims.py` (a step of the `Style` check) fails if one of the three differs from this paragraph. The same script fails if any other document of the project says that pages are "screen-reader ready" or "accessible", or that they work with a named screen reader, unless the line is listed in `etc/ci/accessibility_claims_allowed.txt` with the reason it is not a claim about pages. At each monthly merge of Servo, whoever reads the changed lines of [the expected file of the page census](accessibility-page-content/census/expected-tree.txt) revises the statement against them, in all four places at once ([`docs/checks.md`](../checks/build/linux.md#the-page-census)).

## 9. Decisions for the owner

| # | Decision | Options | Recommendation |
| --- | --- | --- | --- |
| 1 | **Whether we change Servo's accessibility tree ourselves.** | (a) No: take what upstream lands, and measure it at every merge. (b) Carry one patch for text as static text, the `label` way of 5.4, made safe for hidden text. (c) Write it for upstream, from an account the owner chooses. | (a) now. (b) only if a person finds that static text is readable with NVDA and Narrator, and the first public release needs pages to be readable; it is small, but it is a change we would carry against a file that moves weekly, in a direction upstream has not chosen. (c) is the better form of (b) if there is someone to do it, and it is the owner's to start. |
| 2 | **Whether to tell upstream what was found.** The team told nobody, as instructed. | (a) Report, from an account the owner chooses. (b) Leave it. | (a), for four things, in this order of worth: hidden text exposed (5.5, finding 1); AccessKit's assumption about masked values (finding 2), to AccessKit; placeholders and media controls (findings 3 and 4); and that the tree works across processes on Windows (5.6), which is no fault and may be of use to them. Each is a paragraph and a few lines of the results. |
| 3 | **What the first public release says about screen readers and pages.** This is decision 3 of the route document, with its second half now measured. | (a) The wording of section 8. (b) Nothing. (c) Hold the release for level 3. | (a). (c) would tie the release to work that is not ours and has no date. |

## 10. Limits of this work

1. **Nobody listened.** As in the route document. The census page and the script for a person are [proposed issue 4](#12-proposed-issues).
2. **It was servoshell, not our interface.** Servoshell is built on egui and joins the page's tree itself. Our interface on Iced will join it through the layer the route document describes. What Servo puts in the tree is the same; focus is not ([5.3](#53-requests-from-outside)).
3. **One page, of our own making, with one of each.** It finds what is absent. It does not find what breaks on real pages: thousands of nodes, content that changes, scrolling.
4. **The probe read attributes.** `checked` and `value` are where a control starts, not where it is. Nothing here shows a tree following a checkbox as it is ticked.
5. **Linux was read before the platform,** not through AT-SPI, and no screen reader for Linux was involved.
6. **The Windows runner is Windows Server 2022.**
7. **Not tried:** a tree that updates while it is read, beyond one button; selection; a frame from another site; a second web view; the size and speed of the tree on a large page.
8. **The judgement of likelihood** in section 6 is ours, from public records. Nobody upstream was asked.
9. **One step of the second Windows run failed after the trial's own step,** for a reason that is the trial's and is explained in [section 11](#11-how-it-was-run).

## 11. How it was run

**The files.**

| Path under `docs/design/accessibility-page-content/` | What it is |
| --- | --- |
| `census/page.html` | The census page |
| `census/accessibility_census.rs` | The program that reads Servo's tree. It was run as an integration test of the `servo` crate, copied in for the run; its first lines say how |
| `probe/servo-probe.patch` | The throwaway change to Servo, as a record. It applies to `71d2d19` |
| `trial/census-step.yml` | The step that was added to the Windows build job on the trial branches, as a record. It is not under `.github/workflows/`, so it does not run |
| `results/` | The output of each run, and `environment.txt`, which says which commit, run and job each came from |

`uia-dump`, the client, is the one of the route's trial, in `docs/design/accessibility-route/probe/`. It gained the Toggle, SelectionItem, RangeValue and ExpandCollapse patterns and an element's position in a set.

**The runs.** Two branches, each behind a pull request titled "DO NOT MERGE" and closed without merging, so that Servo as it is and Servo with the probe were never in one build.

| Run | What | Result |
| --- | --- | --- |
| [48557066958](https://github.com/Preckster/project-sisu/actions/runs/48557066958) | Windows build and test, pull request #126: Servo as it is, the census page read once | As in section 3. The job passed |
| [48559353263](https://github.com/Preckster/project-sisu/actions/runs/48559353263) | Windows build and test, pull request #127: the probe; the census page read four times | As in section 5. The job failed at its next step |
| Linux, in the build container | The census, as it is and in the two arrangements of the probe, and the Web Platform Tests' accessibility directories | As in sections 3, 5 and 6 |

The failure in the second run was the trial's doing. Its step stops servoshell with `Stop-Process`, which ends one process. The `--multiprocess` run starts more, and the job's next step, which copies the engine's libraries beside the program, could not replace 47 of them. The first run, with no `--multiprocess`, passed the same step. That the left-over processes were the cause is the likely reading, and it was not run again to confirm. Any permanent step has to end the whole family of processes ([proposed issue 2](#12-proposed-issues)).

Logs of runs are kept by GitHub for a limited time, which is why the output is copied into `results/`.

**To run it again.** On Linux, in a checkout that builds. The census is a test of the tree now ([`docs/checks.md`](../checks.md), "The page census"), and with `CENSUS_OUT` it writes the whole census:

```text
CENSUS_OUT=/tmp/census.txt ./mach test-unit -p servo -- -E 'test(/^engine::accessibility_census::/)'
./mach test-wpt --log-wptreport report.json accname html-aam wai-aria core-aam svg-aam
```

Do not copy `census/accessibility_census.rs` over the test of the same name. It is the program of the runs above, for a checkout from before the test files became one program (issue #2318). With the probe: on `71d2d19`, `git apply docs/design/accessibility-page-content/probe/servo-probe.patch`, copy that program into `components/servo/tests/`, and run `CENSUS_OUT=/tmp/census.txt ./mach test-unit -p servo --nocapture --test accessibility_census` with `PRECK_A11Y_PROBE=roles,label` or `PRECK_A11Y_PROBE=roles,runs` in front. On a Windows runner: add the step of `trial/census-step.yml` to `.github/workflows/build-windows.yml` after the smoke test, on a branch that will not be merged.

The figures for how much upstream's file changed are from `git log --since=2026-11-09 --numstat --format= 71d2d19 -- components/layout/accessibility/accessibility_node.rs`. Those about upstream's issues and pull requests are in [`results/upstream-state.txt`](accessibility-page-content/results/upstream-state.txt), with the queries named in `environment.txt`.

## 12. Proposed issues

None has been filed. Each would be one pull request. The numbers of "rows" are those of [section 3.3](#33-the-table-of-missing-content).

1. **The page census as a check on Linux.** The census program becomes a test that runs in `Linux build and test`, against an expected file in the tree that holds the last part of its output: the tree a platform adapter walks, with roles, names and `id`s.
   - The test fails when the output differs from the expected file, and prints the difference.
   - Shown once in the pull request: changing one entry of Servo's table of roles makes it fail.
   - The expected file at the time of merging equals that part of `results/census-as-it-is.txt`, if the engine has not moved.
   - The test also fails, whatever the expected file says, if the characters of the password (`secret`) appear in any node, or if the words of `invisible` or `hidden-aria` appear in a node that is kept or under a node that offers text. The second is expected to hold today and to catch upstream's first step on text.
   - It adds no file to Servo's own directories beyond the test itself, and changes none of Servo's.
   - `docs/checks.md` says what the check is, and the note for the monthly merge says that its expected file is to be read and updated, not regenerated unread.
2. **The census page in the permanent UI Automation check on Windows.** An addition to follow-up 6 of the route document, not a second step.
   - On the census page, `uia-dump` finds by type and name: the first heading, the link `Skip to the text`, and the region `Form fields`. The step fails if one is missing.
   - It fails if any element's value or text contains `secret`.
   - It ends every process it started before the step ends, including those of a `--multiprocess` run, and the job's later steps pass.
   - No `continue-on-error`.
3. **Focus and requests across the join, in our interface.** Two criteria added to follow-up 5 of the route document.
   - With the page holding the keyboard, UI Automation's focused element is an element of the page, not the window. Checked on the census page's first link.
   - A press requested through UI Automation on that link reaches Servo: the address changes.
4. **The census page tried by a person, with NVDA and with Narrator.** An addition to section 8 of the route document, in servoshell, since our interface has no page yet. It needs follow-up 8 of that document, a Windows build to download.
   - Written down for each: what is said on arriving at the page; whether moving by heading, by link and by region works; what is said at a paragraph.
   - Which number is said for the first heading: 1 or 2.
   - If [decision 1](#9-decisions-for-the-owner) is still open: the same with the build of the probe in its `roles,label` arrangement, to learn whether static text can be read at all.
5. **The statement of what works, in the repository's own words.** The paragraph of [section 8](#8-how-honest-a-claim-can-be) in the place where the project describes itself, and a line in the note for the monthly merge to revise it against the expected file of issue 1.
   - No document of the project says "screen-reader ready" or "accessible" of pages while levels 3 and 4 of section 8 do not hold.
6. **Only if decision 1 is answered with (b): text as static text, carried in our tree.** Not recommended now.
   - In the census, every paragraph, list item and cell has its words below it, and no element is a single space.
   - The words of `invisible` and `hidden-aria` are absent.
   - Each text element has a position and a size on Windows.
   - The change is one commit that the note for the monthly merge names, with the upstream issue whose closing removes it.

## Sources

Read on 10 December 2026. Figures for pull requests and issues are GitHub's on that day and are in `results/upstream-state.txt`. Upstream's issues and pull requests are linked where they are named.

- [1] https://book.servo.org/design-documentation/accessibility/for-embedders.html — The Servo Book: Servo accessibility for embedders
- [2] https://book.servo.org/design-documentation/accessibility/webview-internals.html — The Servo Book: WebView accessibility internals
- [3] https://book.servo.org/design-documentation/accessibility/index.html — The Servo Book: Accessibility
- [4] https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-implementingtextandtextrange — Microsoft Learn: Text and TextRange Control Patterns
- [5] https://github.com/AccessKit/accesskit/blob/main/README.md — GitHub: AccessKit/accesskit, README
- [6] https://www.igalia.com/2025/10/09/Igalia,-Servo,-and-the-Sovereign-Tech-Fund.html — Igalia: "Igalia, Servo, and the Sovereign Tech Fund" (9 October 2025)
- [7] https://www.sovereign.tech/tech/servo — Sovereign Tech Agency: Servo
- [8] https://www.igalia.com/2026/11/11/Sovereign-Tech-Fund-and-Servo.html — Igalia: "Sovereign Tech Fund and Servo" (11 November 2026)
