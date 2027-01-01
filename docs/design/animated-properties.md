<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Animations of transform and opacity without a new display list (#2192)

While a CSS animation or transition runs, each of its steps used to build the display list of the
whole page. A step that changes only `transform`, `translate`, `rotate`, `scale` or `opacity` now
changes those values in the list that `Paint` already has.

## The way of a step

Script and style work as before: the clock advances, the element is restyled. Layout then sees that
nothing but these values changed, and instead of building:

1. writes the new matrix into the reference frame of its own scroll tree, so that
   `getBoundingClientRect` and every other query answers with the new place;
2. writes new scrollable areas into the scroll tree, if the moved box changes one;
3. sends `Paint` one small message, `UpdateProperties`: matrices, opacities and areas, each named by
   its place in the list that `Paint` has.

`Paint` changes its copy of the scroll tree and hands the values to WebRender as property bindings.
No list is built, hashed, sent or read, and the stacking context tree stays as it is.

## Which boxes have a binding

A box gets a binding in the list only when a running animation or transition has changed one of the
values once. The first such step is an ordinary one and builds the list with the binding; the steps
after it send values. A box without an animation has no binding, so WebRender draws it as before.

## What goes with a moved box

- **Hit tests** of input are WebRender's, which uses the values that it was given.
  `elementFromPoint` is answered by layout's own hit test, which reads layout's scroll tree.
- **`getBoundingClientRect`, `IntersectionObserver`** read layout's scroll tree, see above.
- **Clips** and **nested scrolling** hang on spatial nodes and move with them. Scroll offsets are
  kept.
- **Sticky places** are computed by WebRender and by the scroll tree from the same nodes.
- **Frames in a moved box** move with it; their size does not change.

## Back to the ordinary way

A step builds the list as before when any of these holds:

- anything else changed: another property of any element, layout, the top layer, an image;
- a list was owed already;
- the change is not made by a running animation or transition (scripts);
- a pseudo-element of a pseudo-element moved;
- `opacity` is or becomes 0 or 1, where the list itself differs;
- the matrix cannot be inverted (the box is then not drawn) or holds no number;
- the box has several fragments, or no binding yet;
- a scroll container could no longer reach the offset that it is at;
- a box with `overflow: hidden` that had nothing to scroll, and so has no scroll node, now has
  (#2357);
- the values that wait for one message, or all that the last list was given, are more than one
  message may carry.

An assistive tool makes no difference: such a step goes by value, and the accessibility tree is not
touched by it. The tree has no opacity, and its bounds are those without transforms. **Whoever puts
transforms into the bounds** must have these steps update the bounds of the boxes that moved, and
of what is in them, and not of the whole page (#2302).

An animation or transition can end or be paused without any style changing. So each reflow
asks the animations: a box that is not being ticked any more loses its binding, and a list is
built. That list also says the last values again. This matters because `Paint` may have refused or
lost the list that the values were for (#2183), and then dropped them.

## The list again, without building it

While the steps go on, the same loss is made good every five seconds (#2326). Layout keeps a copy
of the last list that it sent, if that list binds a value, and sends it again with its number,
followed by every value that it was given. A `Paint` that has the list takes only the values, and
builds nothing from the list. One that does not have it installs it and then has the values. A list
that `Paint` takes out of the scene itself, of a page in a frame that is left out, is taken again.

The list used to be built anew every five seconds, which took 17 to 35 ms on a page with 4,000
rows. The copy is written over the last one, in the same memory.

## What the first process does with the message

The message comes from a content process, which may be taken over.

- The broker lets a process name only its own page, and refuses more than 1,024 values of one
  kind.
- `Paint` takes values only for the list that it has, by the list's number.
- It keeps only values that have a place in that list: transforms of reference frames with a
  binding, opacities of binding numbers below 1,024, areas of scroll nodes. It leaves out what is
  no number and holds opacity between 0 and 1.
- Taking a message in costs what the message is long. The values are only kept; the next frame,
  or a new list, gives WebRender the last ones of the whole window, once for any number of
  messages. The scroll tree gets them with that frame too.
- The keys of the bindings are made from the page's own number, not taken from the message.
- A display list names the keys itself, so the check of lists takes a bound transform or opacity
  only with a key of the list's own page (`process-broker/1014-whole-display-lists.md`).
- A scroll node that is further than its new area goes is moved back, and script is told.

## Not done yet

- **Background colour** can be a binding of its rectangle, as the caret is. It is left out: the
  colour of the root and of the body is painted in other places, and gradients and images are not
  one rectangle. It is the next property to take if a site animates it.
- **`Paint` does not run the animation itself.** The script thread still ticks each step, so a busy
  script thread stops the animation as before.
- **The stacking context tree** is not built again for a step of these values. A step of another
  property builds it as before: one that needs layout replaces the fragment tree that it is made
  from, and one that only paints never built it.
