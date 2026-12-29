<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Size container queries (issue #2176)

State: the inline size is built and the pref is on by default. Section 7 lists what is open.

## 1. What is missing

`@container` with a size query, and the units `cqw` and the others, need the size of an ancestor, the query container, while styles are computed. That size comes from layout. Without it a page that puts its columns into `@container` rules shows its narrowest form, or a broken one.

## 2. Style and layout by turns

The model is Firefox's (`nsPresContext`, the update of the container query styles): whole passes, not style from inside layout.

1. Style, build boxes and lay out as now. A container that has no size yet answers "unknown": its queries do not match.
2. Walk the flat tree from the root, outer before inner. For each size container, take the content box of its box. If it differs from the size stored on the element, store the new one and mark what it can change under the container (section 4). If anything was marked, mark its ancestors as having dirty descendants, and do not go below it in this walk.
3. If something was marked, run another pass of style, boxes and layout, then walk again.

Stylo is made for this. Our fork needed one change: `@container` and the `container` shorthand were parsed for Gecko only, and are now parsed here behind the same pref. `TElement::query_container_size` is the hook, its cascade already flags what uses container units (our fork also what a size query was asked about), it does not share styles between containers, and it restyles a subtree itself when an element stops being a size container.

**What is kept:** the box and fragment trees, their caches, and the styles outside the marked subtrees; the usual restyle damage says what is built again. **The stored size** is one field in `StyleData` (in `layout_api`, so that `script` can read it). Only layout writes it, between two traversals.

**How it ends:** a container gets a new size at most four times for each reflow. Once is not enough: a later sibling can change the size of a container that was done before it. Containers that size each other would go on for ever, so there is a limit; at it, the container keeps the styles of its last answer until the next layout. Nested containers take one pass for each level, so a reflow is also limited to 16 passes. At that limit it stops before the walk marks anything, tells script, and the next reflow goes on from there.

**Why not at each container, in the middle of layout:** our layout runs over a box tree, in parallel, and caches by constraints. Styling a subtree from inside it would need the style system, the box builder and the caches to be entered again there. That is a rewrite of how the three meet, for a saving on nested containers only.

## 3. Size containment

A container's size must not depend on its contents, or the passes could flip for ever.

- **`inline-size`:** the box's min-content and max-content inline sizes are zero, in one place, `LayoutBoxBase::inline_content_sizes`. Padding and border are added outside as before. Size containment has no effect on tables and their internal boxes: they keep their width, and a query to them answers "unknown", as in Chromium.
- **`size` (second step):** the block size must also be that of an empty box, in block, flex, grid, table and replaced layout. Until then such a container answers "unknown".
- **What else `container-type` brings** ([css-conditional-5](https://drafts.csswg.org/css-conditional-5/#container-type), read on 28 December 2026): an independent formatting context, which is built, and style containment. Layout containment is no longer part of it, so a container is no containing block for positioned boxes. Style containment keeps counters and quotes inside; our layout has no values of counters yet, so there is nothing to keep in.
- Inline boxes, `display: contents` and elements without a box answer "unknown". The `contain` property is a separate matter and is not implemented by this.

## 4. When a container changes its size

Every layout ends with the walk, whatever caused it: a resized window, a changed style, new content, a script. So there is no invalidation of its own to keep up to date: the comparison with the stored size is the invalidation.

Not the whole subtree is styled again, only what the size can change:

- **An element that a size query was asked about**, also when the answer was no, and also for a pseudo-element that the answer keeps away. Our Stylo fork notes it in the style (`DEPENDS_ON_CONTAINER_SIZE_QUERY`). The element is matched and cascaded again by itself. Which limit of a query was crossed is not looked at: where no answer changed, the new style is the old one and nothing below follows.
- **An element with container units** (`cqw` and the others).
- **An element with animations that was first styled in this reflow**: its keyframes may have been computed before the container had its size, so the animation starts anew. A running animation keeps the values of its keyframes, also where they are in container units.
- **An element first styled in this reflow that can have a `::marker` or a `::backdrop` box**: a list item (also as `::before` or `::after`), or an element in the top layer. The styles of these boxes are computed when the box is built and leave no flag on the element, so the first pass would stay. A later new size does not rebuild these boxes.

**`font-size` and `font`** take the container units only with the pref on (issue #2292). The container is the nearest one above the element, never the element itself. Such an element is marked by the rule for container units above, and what inherits from it, or counts in `em` or `lh` of it, follows as after any change of a font size. Until `container-type: size` is built (section 9, step 3), a font size that needs an axis of such a container is inherited: layout has no size for it, and one from further out or from the window could be many times too large. Other properties do take that one.

What inherits from these follows in the style traversal, as after any change. A container under which nothing is marked passes the walk on at once to the containers inside it.

**The first style.** An element that a reflow styles for the first time may get its final style only in a later pass. When a container gets a new size, each element that is marked, and each one under a marked one, loses that style if it got it in this reflow (or in the reflows that go on with it after the limit of passes), and the next pass styles it as new. So no transition starts from a style that was never shown. Each element keeps the number of the reflow that first styled it.

**Time of nesting** (release build on a GitHub Linux runner, headless, 28 December 2026). A page of nested `inline-size` containers, one paragraph in each, timed by forcing layout from script. The first time is measured until the innermost query has its
answer. After the body got narrower only the first reflow is timed (the innermost answer does not
change then, so the script stops there); passes that may follow it are not in that number. In brackets the same page without containers. Two runs each, rounded:

| Levels | First time: all reflows, the longest one | After the body got narrower: first reflow only |
| --- | --- | --- |
| 10 | 2 ms in 1 reflow (0.3 ms) | 1 ms (0.2 ms) |
| 100 | 31 ms in 4 reflows, longest 14 ms (1 ms) | 10 ms (0.4 ms) |
| 500 | 645 ms in 16 reflows, longest 68 ms (5 ms) | 47 ms (1.5 ms) |

No single reflow holds the page noticeably, so the limit stays at 16 passes.

## 5. Script

`getComputedStyle`, `offsetWidth`, `getBoundingClientRect` and the others go through the same reflow, so the passes are finished before script gets an answer. An element without a box (in `display: none`) is styled on demand with the stored size of its container.

## 6. Cost for pages without containers

With the pref off `container-type` is not parsed: nothing runs. With the pref on, the walk must not run for a document that never had a size container: the style traversal sets a flag of the document when it meets one, and the walk runs only with that flag. The flag is atomic, because the traversal writes it from several threads.

## 7. Open points

1. **Loads from the first pass.** A resource that only the first style of an element names can be asked for. Transitions do not start from that style (section 4).
2. **Vertical writing modes** are stored by the container's writing mode but not tested.
3. **A changed `container-name`** alone, with the size unchanged, does not style the descendants again: a script that takes a name away leaves the answers of the name until something else restyles them (one subtest of `query-container-name-dynamic.html`).

## 8. Upstream (read only)

Servo has an open request to implement size queries and an open, unmerged pull request for `@container`. The latter lets style read the box of the previous layout and, as far as its diff shows, adds no further pass and no containment. We do not take it.

## 9. Order

1. Pull request: `inline-size`, the passes, the flag, tests, behind the pref.
2. The pref on: an independent formatting context, tables, transitions, the web platform tests of `css/css-conditional/container-queries`.
3. `container-type: size`. With it goes the rule in Stylo that a `font-size` under such a container of unknown size is inherited (section 4).
