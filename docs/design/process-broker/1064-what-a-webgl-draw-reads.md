<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Check 34: what a WebGL draw reads (#1064)

A draw reads vertices, indices and uniform blocks from buffers. WebGL says when that is an error: the draw then gives `INVALID_OPERATION` and draws nothing. This page says who checks what.

## The rules

| What a draw reads | The rule | The script | The WebGL thread |
| --- | --- | --- | --- |
| A uniform block (WebGL 2) | A buffer is bound where the block reads (`uniformBlockBinding`), and the range that is bound holds the whole block. The length of the buffer at the time of the draw counts | Checks it and gives the error | Checks it |
| Vertices of `drawArrays` and `drawArraysInstanced` | Every attribute that the program reads has them, each column of a matrix and each step of the instances too | Checks it and gives the error | Checks it |
| Indices | They lie in the index buffer, on a multiple of their size | Checks it and gives the error | Checks it |
| Vertices of an indexed draw | The highest index is a vertex of every such attribute, and not above `MAX_ELEMENT_INDEX` | Checks the instances only | Checks it. `getError` asks the thread |
| The program | It is linked. After a link that failed, the program in use draws nothing | Checks it and gives the error | Checks it |
| What transform feedback writes (WebGL 2, #1580) | While it is active and not paused: only `drawArrays` and `drawArraysInstanced`, with the primitives and the program that it was begun with, and the vertices of all draws since then fit into every buffer that is written to | Asks the thread in `getError` | Checks it |

The restart index (255, 65,535 or 4,294,967,295, by the type of the indices) names no vertex in WebGL 2, where it always starts a new primitive. In WebGL 1 it is an index like the others. Where a desktop GL older than 4.3 has no switch for that, the thread sets the number itself ([the shader languages and three faults of draws](1158-shader-languages.md)).

`bindBufferBase` and `bindBufferRange` give the errors of OpenGL ES 3.0: a target without indexed buffers, an index that is too high, a size of 0 or less, a negative offset, an offset that is not aligned, and, for transform feedback, an offset or a size that is no multiple of 4 and any binding while it is active. A range that goes beyond the buffer is **no** error there. The buffer may get another length before the draw, so the draw is where it is checked.

## How the thread knows

`DrawState` (`components/webgl/draws.rs`) keeps for each context how long every buffer is, what is bound where, the attributes of every vertex array, and what each program reads. Three things keep it true:

* **A buffer has a number of the thread's own**, which is not used twice. GL uses the name of a deleted buffer again.
* **A buffer holds indices or other data, never both**, as WebGL has it. So indices change only through `BufferData`, `BufferSubData` and `CopyBufferSubData`, and the thread's copy of them is what GL has.
* **A command that GL refuses changes nothing here.** It is not passed on, or GL is asked whether it took it. After a link that GL refused, the program counts as it was linked before. After a `BufferData` that GL refused, the buffer counts as empty; after a `BindBufferBase` or `BindBufferRange` that it refused, nothing counts as bound there (a desktop GL older than 4.2 refuses a range that goes beyond the buffer).

**Transform feedback.** The thread keeps for each transform feedback object, also the default one, what is bound to its indexed bindings, and while it is active the primitives, the program, the bytes that the program writes for one vertex to each buffer, and the vertices written. Whether a call has bound, begun, paused or ended is asked of GL, so that its error stays the page's. A desktop GL older than 4.0 may not answer that; transform feedback is not begun there. After a link or the creation of a program with the name of the program that it was begun with, an active transform feedback allows no draw that writes until it is begun again. A draw has to fit into the buffers as they are at the draw and as they were at the begin, because a driver may have taken their sizes then.

Two more rules follow from what GL is given:

* **A buffer holds at most 2,147,483,647 bytes, and no offset is higher**, because the offsets of a draw go to GL as signed 32-bit numbers. Longer data is refused, and the buffer counts as empty.
* **When the vertex array that is bound is deleted, the first one is bound again**, in GL and here. GL's own vertex array 0 cannot be used in every context.

This replaces the questions that the thread asked GL before each draw ([the page on what a WebGL draw reads](400-webgl-draws.md)).

## Why a check of the indices and not a context for robust access

The issue left the choice open. A context for robust access lets the driver deal with a vertex that is not in the buffer.

* **The result is the same everywhere.** With robust access a driver may leave the draw out, or read zeros, or read another place of the same buffer. A page sees `INVALID_OPERATION` with the check, whatever the driver.
* **It can be tested.** The rule is asked in a test with the software renderer, and holds for the drivers that we do not have.
* **It is needed for the uniform blocks in any case**, where WebGL asks for the error.

What it costs is a copy of every index buffer in the memory of the first process, and a pass over the indices of a draw. The highest index of a range is remembered until the buffer changes, for at most 16,384 ranges of each buffer.

An error of the thread is not known to the script at once. `getError` asks for it, only after an indexed draw. If the script has an error of its own as well, that one is told first and the thread's next.

## The cost

Milliseconds for 10,000 draws in one frame, until a read of a pixel says that all is drawn: the median of 7 rounds, with the lowest and the highest. Release builds without the change and with it took turns, with Mesa's software renderer and triangles that cover no pixel, so that the time is that of the calls. Other work ran on the machine, so the numbers are only for comparing.

| Case | Without the change | With it |
| --- | --- | --- |
| `drawArrays`, 3 vertices | 14.1 (10.6 to 17.7) | 11.3 (9.5 to 13.8) |
| `drawElements`, the same 3 indices | 8.4 (5.9 to 13.0) | 6.3 (4.7 to 7.6) |
| `drawElements`, 3 other indices each time | 7.0 (5.9 to 9.1) | 6.5 (4.5 to 7.8) |
| `drawElements`, two uniform blocks | 8.7 (6.3 to 32.6) | 5.8 (4.8 to 8.6) |
| `useProgram`, `vertexAttribPointer` and `drawElements` | 10.8 (7.2 to 12.6) | 12.5 (10.5 to 13.9) |
| Only 1,000 draws: an index changed, then 60,000 indices | 359 (333 to 475) | 657 (592 to 825) |

* **Ordinary draws:** the ranges of the two builds overlap in the first five cases. Only the one with `useProgram` and `vertexAttribPointer` has a higher median with the change, by 1.7 ms for 10,000 draws; that may be a small cost or the other work on the machine.
* **The worst case costs time:** when the index buffer changes before every draw, all indices of the draw are read again. That is about 0.3 ms for 60,000 indices, and the draw takes 1.8 times as long. Without a change of the buffer the highest index is remembered, until a page draws more than 16,384 different ranges of it.
* **The case with uniform blocks** gave `INVALID_OPERATION` without the change, wrongly, because a range whose offset is not below its size was refused. It was drawn all the same, so its time can be compared.

## Tests

The rules of the thread are tested in `components/webgl/webgl_thread.rs` (on Mesa's software renderer, Linux) and `components/webgl/draws.rs`; what a page sees, in `components/servo/tests/webgl.rs`.

The page test of the matrix found an older fault, mended here: in WebGL 2 the check of the attributes' types knew no matrix, so every draw with one gave `INVALID_OPERATION`, although it was drawn.

Each of these was taken out or changed once, and a test failed:

* **In the script (16):** a uniform buffer that is missing or too short, the size and the offset of its range, `uniformBlockBinding`, the question before `drawArrays` and before `drawArraysInstanced`; a range of size 0, a negative offset, the multiple of 4 and the binding while transform feedback is active; the columns of a matrix and the instances; the question to the thread for its error, and which error is told first; a program whose link failed.
* **In the thread, uniform blocks and programs:** a block without a buffer or with too short a one, the size and the offset of a range, what GL refuses (alignment, size, a negative offset, a binding that it does not have), an offset or a size longer than 32 bits, `UniformBlockBinding`, a link that failed, a link of a program that is not in use, a program that GL does not take.
* **In the thread, vertices and indices:** too few vertices, the last vertex of a buffer, packed types, the columns of a matrix, a type of attribute that WebGL does not have, the instances of a divisor, an attribute that the program does not read, one without a buffer, `BindVertexArray`; the restart index in WebGL 2 and in WebGL 1, an index that is not on a multiple of its size, `MAX_ELEMENT_INDEX`, and each of the four places in the thread that ask before a draw.
* **In the thread, what it remembers:** the ranges after `BufferData` and `BufferSubData`, how many there are, `CopyBufferSubData`, a write outside of the buffer, a `BufferData` and a `BufferSubData` that GL refused, a buffer or an offset that is too long, a uniform buffer that GL did not take, the vertex array after the bound one is deleted, indices and other data in one buffer (bound or copied), a target that WebGL does not have, the number of a buffer, and that a refusal is told once.

## Conformance tests

Compared with the change and without it: 14 folders of the conformance tests, for WebGL 1 (`attribs`, `buffers`, `extensions`, `misc`, `programs`, `rendering`) and WebGL 2 (the same without `extensions`, and `transform_feedback`, `uniforms`, `vertex_arrays`). They hold 255 pages with 28,529 results; 5 of the pages are skipped, before and after.

**Nothing is lost, and 11 results that failed pass now:**

* `angle-instanced-arrays-out-of-bounds.html`: 7, a draw with instances that are not in the buffer
* `large-uniform-buffers.html`: 1
* `switching-objects.html` (transform feedback): 1
* `program-handling.html` and `program-test.html`: 1 each
