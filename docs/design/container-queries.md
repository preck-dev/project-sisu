<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Size container queries (issue #2176)

State: the inline size is built, behind the pref. Section 7 lists what is open before the pref goes on.

## 1. What is missing

`@container` with a size query, and the units `cqw` and the others, need the size of an ancestor, the query container, while styles are computed. That size comes from layout. The pref `layout_css_container_queries_enabled` is off, and `query_container_size` always answers "unknown". A page that puts its columns into `@container` rules therefore shows its narrowest form, or a broken one.

## 2. Style and layout by turns

The model is Firefox's (`nsPresContext`, the update of the container query styles): whole passes, not style from inside layout.

1. Style, build boxes and lay out as now. A container that has no size yet answers "unknown": its queries do not match.
2. Walk the flat tree from the root, outer before inner. For each size container, take the content box of its box. If it differs from the size stored on the element, store the new one, mark the element's whole subtree to be styled again, mark its ancestors as having dirty descendants, and do not go below it in this walk.
3. If something was marked, run another pass of style, boxes and layout, then walk again.

Stylo is made for this. Our fork needed one change: `@container` and the `container` shorthand were parsed for Gecko only, and are now parsed here behind the same pref. `TElement::query_container_size` is the hook, its cascade already flags what depends on a size container, it does not share styles between containers, and it restyles a subtree itself when an element stops being a size container.

**What is kept:** the box and fragment trees, their caches, and the styles outside the marked subtrees; the usual restyle damage says what is built again. **The stored size** is one field in `StyleData` (in `layout_api`, so that `script` can read it). Only layout writes it, between two traversals.

**How it ends:** an element gets a new size at most once for each reflow (a set of the elements done, as in Firefox). Nested containers take one pass for each level, so a reflow is also limited to 16 passes. At the limit it stops before the walk marks anything, tells script, and the next reflow goes on from there. If a later pass changes the size of a container that is already done, it keeps the styles of the first answer until the next layout.

**Why not at each container, in the middle of layout:** our layout runs over a box tree, in parallel, and caches by constraints. Styling a subtree from inside it would need the style system, the box builder and the caches to be entered again there. That is a rewrite of how the three meet, for a saving on nested containers only.

## 3. Size containment

A container's size must not depend on its contents, or the passes could flip for ever.

- **`inline-size` (first pull request):** the box's min-content and max-content inline sizes are zero, in one place, `LayoutBoxBase::inline_content_sizes`. Padding and border are added outside as before.
- **`size` (second step):** the block size must also be that of an empty box, in block, flex, grid, table and replaced layout. Until then such a container answers "unknown".
- **Layout and style containment** (an independent formatting context, a containing block for positioned boxes, counters that stay inside): not in the first version. It is needed before the pref goes on; without it a margin of a child can leave the container.
- Inline boxes, `display: contents` and elements without a box answer "unknown". The `contain` property is a separate matter and is not implemented by this.

## 4. When a container changes its size

Every layout ends with the walk, whatever caused it: a resized window, a changed style, new content, a script. So there is no invalidation of its own to keep up to date: the comparison with the stored size is the invalidation. The whole subtree is styled again, also where no query changes its answer. For a container near the root that is nearly the whole document, on each step of a window resize. Firefox does the same and notes it as something to refine; we measure before we refine.

## 5. Script

`getComputedStyle`, `offsetWidth`, `getBoundingClientRect` and the others go through the same reflow, so the passes are finished before script gets an answer. An element without a box (in `display: none`) is styled on demand with the stored size of its container.

## 6. Cost for pages without containers

With the pref off `container-type` is not parsed: nothing runs. With the pref on, the walk must not run for a document that never had a size container: the style traversal sets a flag of the document when it meets one, and the walk runs only with that flag. The flag is atomic, because the traversal writes it from several threads.

## 7. Open points

1. **Transitions and loads from the first pass.** An element is first styled with "unknown" and then again. A `transition` does run from the first value to the second on a new page (the test is there and is ignored), and a resource that only the first style names can be asked for. To do: the second style of a container that never had a size counts as the first.
2. **A later sibling.** A container whose size changes because of a sibling that was done after it keeps the styles of the first answer until the next layout.
3. **Vertical writing modes** are stored by the container's writing mode but not tested.

## 8. Upstream (read only)

Servo has an open request to implement size queries and an open, unmerged pull request for `@container`. The latter lets style read the box of the previous layout and, as far as its diff shows, adds no further pass and no containment. We do not take it.

## 9. Order

1. Pull request: `inline-size`, the passes, the flag, tests, behind the pref.
2. Layout and style containment; the results page of the issue compared with other browsers; the web platform tests of `css/css-conditional/container-queries`, before and after.
3. The pref on, when the page is right and the tests hold.
4. `container-type: size`.
