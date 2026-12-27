<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Check 34: what a WebGL command needs before the graphics driver sees it (#910)

A content process sends WebGL commands to the WebGL thread of the first process, and the thread calls the graphics driver. Some of those calls hand the driver an address, an offset or a length, and the driver believes them. The page's script checks what it sends; a process that has been taken over does not. This page says which commands these are, and what checks each.

There are two places for a check:

* **The gate** (`check_command` in `preck/broker/src/webgl.rs`) refuses what is wrong by itself, and counts it as a refusal. It does not know the state of a context.
* **The WebGL thread** (`components/webgl/webgl_thread.rs`) knows the state of the context: which buffer is bound, and how long it is. For a draw it keeps that itself ([#1064](1064-what-a-webgl-draw-reads.md)); for the pixel buffers it asks the driver. It drops the command, or answers 0, and writes a line in the log. It makes the gate's checks as well, because with one process there is no gate. Both take them from the same functions (`components/shared/canvas/webgl.rs`).

## What is new

| Command | The rule |
| --- | --- |
| `ReadPixelsPP` (pixels into a buffer), `TexImage2DPBO` (a texture from a buffer) | A buffer is bound, and the bytes from the offset on lie inside of it. The pack state that the page set counts (alignment, row length, skipped rows and pixels). An offset that is negative or does not fit 32 bits is refused; it was cut down before |
| `ReadPixels`, `TexImage2D`, `TexImage3D`, `TexSubImage2D`, `CompressedTexImage2D`, `CompressedTexSubImage2D` (all from or into memory) | No pixel buffer is bound while the driver has the address, because it would take the address for an offset. The buffer is bound again afterwards |
| `GetUniform…` (all 24) | The room is always 16 values, those of a 4 by 4 matrix, the largest uniform there is. The answer is the first of them, as many as the command has. So it does not matter whether the command fits the uniform |
| `ClearBufferfv`, `ClearBufferiv`, `ClearBufferuiv` | The list has at least 4 values for a color, 1 for the depth or the stencil. Another buffer is refused |
| `GetSamplerParameterInt`, `GetSamplerParameterFloat` | Only the nine parameters that WebGL has. Each is one value, and there is room for one |
| `TexStorage2D`, `TexStorage3D` | A target of the right kind, sizes from 1 to the driver's own limits, and no more levels than the sizes have. If the driver makes no texture, none is filled with zeros |
| `BindBuffer` | Only the eight targets of WebGL. Desktop GL has more, and one of them (`QUERY_BUFFER`) changes what the driver does with the address for an answer |
| `DrawElements`, `DrawElementsInstanced` | The indices lie inside the index buffer. Before, a buffer only had to be bound |

An honest page sees no difference: the script already refuses all of this, with the same bounds. One case is not the script's: `texImage2D` from a buffer that is too short. The driver refused it before, and the thread does now.

## Every command that hands the driver an address, an offset or a length

Read in `webgl_thread.rs` and in `glow` 0.17, command by command. "The driver" means that the GL specification asks the driver to check, and that nothing of ours does.

| Commands | What the driver is given | What checks it |
| --- | --- | --- |
| `BufferData`, `BufferSubData` | The address of the message's data and its length; an offset in the buffer | Address and length come from one slice. The offset and the length of the buffer: the thread (#1064) |
| `GetBufferSubData` | An offset and a length; the driver answers with an address | Check 36: both must fit 32 bits, and no more is read than the driver mapped |
| `CopyBufferSubData` | Two offsets and a length | The thread: both ranges lie inside of their buffers (#1064) |
| `TexImage2D`, `TexImage3D`, `TexSubImage2D` | The address of the pixels, with no length | Check 34: the gate and the thread compare the length with what the size, the format, the type and the alignment ask for. New: no buffer is bound |
| `CompressedTexImage2D`, `CompressedTexSubImage2D` | The address of the data and its length | Address and length come from one slice. That the length fits the size of the image: the driver. New: no buffer is bound |
| `TexImage2DPBO` | An offset in a buffer | New: the thread |
| `ReadPixels` | The address of room for the pixels | Check 36: the thread makes the room for the size, the format and the type. New: no buffer is bound |
| `ReadPixelsPP` | An offset in a buffer | New: the thread |
| `PixelStorei` | A number that moves where pixels are read or written | Check 34: only the four pack names pass. The thread sets the layout to 0 before it gives an address, and counts it for `ReadPixelsPP` |
| `TexStorage2D`, `TexStorage3D` | Sizes and levels; the address of zeros, for each band of rows | New: the gate and the thread. The zeros are as long as the band |
| `VertexAttribPointer`, `VertexAttribPointer2f`, `VertexAttribIPointer` | An offset in a buffer, or an address if none is bound | Check 34: the thread requires a buffer for an offset other than 0, and a stride from 0 to 255 |
| `DrawElements`, `DrawElementsInstanced` | An offset in the index buffer | The thread holds the range against the buffer (#1064) |
| `DrawArrays`, `DrawArraysInstanced`, and the two above | Which vertices are read | The thread: every enabled array has a buffer, and the vertices lie inside of it (#1064) |
| `BindBufferRange` | An offset and a length, used by a later draw | The thread, at the draw: the uniform block lies inside of the range and of the buffer (#1064). For transform feedback: the driver, which stops at the end of the buffer |
| `BindBufferBase`, `BeginTransformFeedback` | A buffer that a later draw writes to | The driver, which stops at the end of the buffer |
| `Uniform…v`, `UniformMatrix…v` | An address and a number of values | `glow` takes the number from the length of the list. That the uniform takes so many: the driver |
| `GetUniform…` | The address of room, with no length | New: the room is that of the largest uniform |
| `ClearBufferfv`, `ClearBufferiv`, `ClearBufferuiv` | The address of a list, with no length | New: the gate and the thread |
| `GetSamplerParameter…` | The address of room for one value | New: the gate and the thread |
| `GetTexParameter…`, `GetParameter…` | The address of room for 1, 2 or 4 values | The name is an enum of ours, and each enum holds only names with that many values |
| `GetFramebufferAttachmentParameter`, `GetRenderbufferParameter`, `GetQueryState` | The address of room for one value; the name is the process's | GL has no name with more than one value here. New, for `GetQueryState`: no buffer can be bound to `QUERY_BUFFER` |
| `GetSyncParameter`, `GetInternalFormatIntVec` | The address of room, and its length | The length is that of the room |
| `GetCurrentVertexAttrib` | The address of room for four values | The name is the thread's own, and has four |
| `GetActiveUniforms`, `GetUniformIndices` | The address of a list and its length; the address of room | The room is as long as the list, and GL has one value for each entry |
| `GetActiveUniformBlockParameter` | The address of room, with no length | The one name with several values gets the room that the driver says it needs; GL has one value for the others |
| `GetActiveUniformBlockName`, `GetTransformFeedbackVarying`, `LinkProgram` | The address of room for a name or a log, and its length | The length is that of the room |
| `InvalidateFramebuffer`, `InvalidateSubFramebuffer`, `DrawBuffers`, `TransformFeedbackVaryings` | The address of a list and its length | Address and length come from one list |
| `GetShaderPrecisionFormat`, `GetProgramActiveUniforms`, `GetProgramValidateStatus`, `CreateBuffer`, `CreateTexture` and the other commands that make an object | The address of room of a fixed size | The name is the thread's own, or GL has no longer answer to it |
| `CompileShader` | The address of the source and its length | Address and length come from one string, which the thread translated from the page's source itself ([#1216](1216-shaders-translated-by-the-thread.md)) |
| `BindAttribLocation`, `GetFragDataLocation`, `GetUniformLocation`, `GetUniformBlockIndex` | The address of a name | `glow` ends the name with a zero |
| `IsSync`, `ClientWaitSync`, `WaitSync`, `GetSyncParameter`, `DeleteSync` | The address of a sync | [The page on the two waits of WebGL](858-two-waits-of-webgl.md): only an address that the driver itself made (#858) |

The other commands hand over numbers, names of objects and settings only.

## Tests

The gate's test sends each command as another process would, through a real gate: `check_34_a_command_that_says_too_little_about_memory_is_refused` (`preck/broker/tests/webgl.rs`, Linux and Windows). The thread's tests are in `components/webgl/webgl_thread.rs` and run the commands on Mesa's software renderer (Linux).

Mesa refuses some of this itself. Where it does, a test that only runs the command would pass without our rule, so the test also asks the rule for its answer.

**Mutants.** Each piece was taken out by itself, and the tests were run again (37 mutants, Linux):

| Taken out | Mutants | Caught |
| --- | --- | --- |
| The gate: the rule of each of the 8 commands (`BindBuffer`, the three `ClearBuffer…`, the two `GetSamplerParameter…`, the two `TexStorage…`) | 8 | 8 |
| The shared rules: values for a color, values for the depth, levels, sizes, a cube map with unequal sides | 5 | 5 |
| The thread: a buffer has to be bound, its length, the offset; row length, skipped rows and skipped pixels of the pack state | 6 | 6 |
| The thread: no buffer is bound during `ReadPixels` and each of the 5 uploads, and it is bound again | 7 | 7 |
| The thread: `BindBuffer`, the three `ClearBuffer…`, the two `GetSamplerParameter…`, the room for a uniform, the range of the indices | 8 | 8 |
| The thread, `TexStorage…`: the shared rule, GL's own limits, no zeros for a texture that GL refused | 3 | 3 |

One of them was not caught at first: it took the shared rule of `TexStorage…` out of the thread. Mesa refuses the sizes and levels of that test itself, so nothing changed. `check_34_a_texture_is_made_for_a_target_of_webgl_only` was written for it afterwards and catches it (run again by itself): it names two targets that desktop GL has and WebGL has not, and its control shows that GL alone makes the texture.

**Conformance tests.** 268 files of the WebGL conformance suite (buffers, reading, rendering, samplers, uniforms, textures/misc) ran with the change and without it. No result differs, except that a file that runs out of time in both runs came one subtest further with the change.

## What is left

* A command can still make the thread panic, for example with a name of an object that was never made (F34 (b)).
* The tests ran on Mesa's software renderer only.
