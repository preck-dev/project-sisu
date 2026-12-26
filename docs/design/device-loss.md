<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# When the engine's graphics device is lost

A design note for issue #1416. **Parts 1 to 4 of section 6 are built**: a loss is noticed, the context and WebRender are made anew, the processor takes over from a card that cannot be had, and a lost WebGL context is told of the loss and restored if the page asks. What happens on the card is in [shell.md](../shell.md#the-engine-on-the-card).

With `--card-for-pages` the engine draws the pages on the graphics card. A driver update, sleep or a reset can take the card's device away, and WebRender stays on the device it was made with. The window has a device of its own and already replaces it.

## In short

The first process makes a new context and a new WebRender and gives it again everything that the old one held, from copies of its own. Content processes send nothing again, so the broker gets no new message from them. WebGL contexts are the exception: they are lost and restored as the WebGL specification says. On Windows WebGL does not use the card at all: it stays on the software renderer (WARP), and each of its pictures is copied to the card through the processor (about 2 ms for 1280x720, 13 ms for 3840x2160, measured where the card was WARP too; the copy is made in every frame that shows the canvas, also one that only scrolls), so a loss of the card leaves it as it was.

## 1. Noticing the loss

`RenderingContext` gets a question, "is the device lost?", asked before and after a frame is drawn and read back. There are three possible signs:

- making the context current fails with "context lost" (EGL's `EGL_CONTEXT_LOST`);
- `glGetError` answers `GL_CONTEXT_LOST`;
- `glGetGraphicsResetStatus` names a reset. It needs a context that was asked to report resets. The published surfman does not ask; our copy can (`third_party/surfman/PRECK.md`). The engine asks for it on Windows with ANGLE and on Linux with Mesa (or another driver there), and reads the status each time it makes the context current. A driver that cannot give such a context gives one without, and a line in the log says so.

On Linux the GL contexts of WebGL ask for it too. Their thread is in the first process, and Mesa's AMD driver calls `abort()` when a context that did not ask meets a reset, so one page with WebGL would end the whole browser. This is known from Mesa's source only (25.0, `amdgpu_cs.cpp`), not tried on a card. The WebGL thread reads the status itself (#1901): when it makes a context current, and of one that stays current again after 100 ms. A reset may hit one context of WebGL alone, of which the engine sees nothing. Such a context is lost: its page is told and may restore it. A page that sends no command meanwhile is told at its next one. A call that creates an object and gets none (a query, a sampler, a fence) loses the context too, and a surface that cannot be made is an error. The thread counts the resets itself, as the painter's count does not see them. A reset that the driver blames on a context counts each time; of the others, contexts that were there at the last one counted met that one. More than 3 in 2 minutes and no WebGL context is restored or made for the rest of the run.

**What ANGLE gives** (a probe on a Windows runner, on WARP, with the context lost by `GL_CHROMIUM_lose_context`): without reset notification no sign at all, neither of the first two; with it, the reset status, and nothing else (GL calls go on as before). So on Windows the third sign is the one that counts. Mesa's software renderer takes the request too (seen by a test), but cannot be made to lose a device. **Not known yet:** what a real driver's loss gives, on either system.

The question comes before the `debug_assert` on `glGetError` (`assert_no_gl_error`, `assert_gl_framebuffer_complete` in `painter.rs`): reading an error clears it, and in a debug build the assert panics on it. Both asserts take a lost context as the loss, not as a fault.

**Panics.** `renderer.update()` and `renderer.render()` are not inside `DrawingWatch::guard` today, so a panic there ends the process. Part 1 puts them inside. After a caught panic the painter asks whether the device is lost: if so it is the loss, if not drawing has ended (`drawing.rs`). The calls that take the old WebRender down (`deinit` and the rest) may panic on a lost device too, and are caught. A `DrawingWatch` that has ended stays so: the new WebRender gets a new one, which the old one's threads cannot set.

## 2. A new context

The embedder holds the `RenderingContext`, so it renews itself inside: a new method drops the surfman device, context and surface and makes new ones, as at the start. Only the context that the window uses (`SoftwareRenderingContext`) is in scope.

- **Windows:** the card again; if that fails, the processor (WARP).
- **Linux:** the card again. The processor cannot be had in the same run, because Mesa's choice stays with the display ([shell.md](../shell.md#software-on-linux)).
- **Neither:** try again at the next frame, a limited number of times. Then say that the browser has to be started again, as when a thread of WebRender has ended.

The new device has its own GL functions (`webrender_gl`), and the painter's entry in `PainterSurfmanDetailsMap` (connection and adapter) is replaced, or WebGL would open the old adapter again.

**Losses that come back.** A page can bring about a loss with its WebGL, and do so again each time the renewal succeeds. So the first process counts losses, for all windows together, as they share a driver (starting values, to be adjusted in the trials):

- **more than 3 in 2 minutes:** for the rest of the run no WebGL context is restored and no new one is made (`getContext` answers `null`), where WebGL is on the device that is lost (not on Windows, where WebGL stays on WARP and cannot have brought the loss about). Pages go on being drawn;
- **more than 6 in 2 minutes:** the loss is not WebGL's doing, or the above did not help. Windows goes on with WARP; Linux says that the browser has to be started again.

## 3. A new WebRender, and what it is given again

The painter keeps a record of what its WebRender holds. The new instance gets the same id namespace, so the keys that content processes hold go on naming the same things and no content process has to know.

**New keys must not repeat old ones.** Font keys are counted by the painter (`KnownFonts`). Image keys are not: `paint.rs` takes them from `RenderApi::generate_image_key`, whose counter starts again in a new WebRender, so a page could get the key of another page's image. Part 2 makes the painter count image keys itself and keep the count over the renewal, with a test that a key made after it is none of those made before.

| What | Kept | Cost in memory |
| --- | --- | --- |
| Fonts | the `AddFont` of each, until it is removed | none expected: the bytes are shared (`Arc`) with WebRender |
| Font instances | their parameters | small |
| Images | descriptor and data as last updated; for an animated one, the frame that shows | none expected, shared as above |
| External images (WebGL, WebGPU, video) | descriptor and id | small |
| Display lists | the last one of each pipeline, until it is removed or the pipeline ends | **a second copy**; to be measured before and after |
| Scroll offsets, zoom, animated properties | already held by `WebViewRenderer` | none |

**As built so far.** For each loss the painter asks three times, a second apart, for a device of the same kind, then once for one that draws on the processor (`renew_in_software`, which only Windows can give, and only in place of a card). After more than 6 losses in 2 minutes it asks for the processor at once. A loss of a device that is older than a loss already counted is the same loss: each window notices a reset in turn. The window is told once that the processor draws now (`ServoError::PagesDrawnByProcessor`). On Windows a window with WebGL is renewed like any other, and follows the window to another adapter: the WebGL contexts, those that no canvas shows too, keep their devices on the software adapter, and the new WebRender shows their pictures. Elsewhere WebGL is on the device that is lost: its contexts go, those that no canvas shows too, and their pages are told (section 4); their canvases show nothing. A window that shows video drawn with GL is on no system renewed. A window whose adapter has changed, with nothing lost, does not take away a context that a canvas shows: it stays where it is. The old WebRender is taken down with its own context current, or with none, never with another one.

Order: fonts, instances, images, the embedded pages' display lists, the root display list, scroll offsets and properties, one frame. Then waiting screenshots are asked for again. Frames of the old WebRender that had not been reported never will be, so the count of frames that wait starts at zero with the new one. A report of the old one may still be queued, and taking it off the new count would take 1 from 0: `NewWebRenderFrameReady` carries the number of the painter's WebRender (one higher at each renewal), and the painter ignores a report with another number. Paint timings that were reported are not reported twice.

**Not chosen:** asking script and layout to send everything again. It needs a new request through every process, with each cache of keys emptied on the way, and a page that is busy in a script would stay blank.

## 4. WebGL, canvas, WebGPU, video

- **WebGL.** `isContextLost()` answers `false` today. See below.
- **Canvas 2D** is drawn by the processor. Its pictures are images in the record above.
- **WebGPU** has a device of its own, with `GPUDevice.lost`. Not changed here; the test shows that such a page does not end the browser.
- **Video drawn with GL** (`media_glvideo_enabled`, off by default) and **WebXR:** not covered.

### WebGL lost and restored

**Loss** (built). The WebGL thread drops the device, GL contexts and swap chains of that painter, and keeps the ids of the lost contexts. After the thread has done so, the constellation is told, and tells each script thread with a page of the window (a new `ScriptThreadMessage`, from the first process only). Each context of those pages then answers `isContextLost()` with `true`, gives `CONTEXT_LOST_WEBGL` from `getError` once, sends no more commands, has invalid objects and fires `webglcontextlost`.

**Calls that wait.** Script may wait for an answer before it has heard of the loss. Today the thread drops a command for a context it does not have, reply sender included, and script unwraps the answer (54 `recv().unwrap()` in `script/dom/webgl`), so the script thread would panic. All waits for the WebGL thread there go through one function that takes "no answer" as the loss, and each call then returns what the specification gives for a lost context (`null`, `false`, 0). In the thread, what looks a context up with `expect` (resize, swap buffers, remove, WebXR) does nothing for a lost id; `RemoveContext` forgets it.

A script thread passes the message on to its dedicated workers, and they to theirs. Not covered: a context in a shared or service worker, or in a worker that one of those started, is not told, and learns of the loss from its first call that waits.

**Restore** (built). Only if the page called `preventDefault()` on `webglcontextlost`, its script sends a new `WebGLMsg::RestoreContext(context id, reply)`. The check in the broker (`webgl.rs`) is that the process holds the context, as for `ResizeContext`. That it is lost is checked by the WebGL thread, the only one that knows: for any other context it does nothing and answers with an error. It also refuses past the limit of section 2. A restored context has the same attributes and id, and the size that it had or was last resized to, so the same image key, and the process's record of contexts and pixels does not change. Its viewport covers that size, as a new context's does. Then `webglcontextrestored` is fired. The script asks only once it has also been told of the loss by the first process: news of this loss that came after the restore would take the context as lost again. So a context in a worker that is not told asks at once. The objects made before the loss are of no use afterwards: each remembers how often its context had been restored, and their `delete` calls send nothing, as GL may give the same names again.

## 5. Taking the device away in a test

The test page has pictures, text in a web font, a scrolled box, an embedded page and a WebGL canvas. Its picture before the loss and after it must be the same.

- **On both systems:** the software context gets a call for testing that throws its context away and reports it lost. This tries all of sections 2 to 4, but it is not a driver's loss.
- **Windows:** ANGLE's `GL_CHROMIUM_lose_context` loses the context itself, and the tests take it (`lose_by_driver_for_testing`).
- **Linux:** we know of no way to make Mesa's software renderer lose a device.
- **The window:** `--check --lose-card` takes the pages' device away as well.
- **On real computers:** a forced driver reset, a driver update and sleep, on both systems.

## 6. Parts

Each is a pull request of its own. Sizes are rough, in changed lines with tests.

| Part | Content | Size |
| --- | --- | --- |
| 1 | Noticing the loss, the renewed context, the call for testing; what ANGLE and Mesa report | 300 |
| 2 | The record, the new WebRender, the test without WebGL | 700 |
| 3 | WebGL lost and restored, the test with WebGL | 800 |
| 4 | The window: retries, the message, `--lose-card`, shell.md | 200 |
| 5 | The card as the default for pages | 50, and the trials |

Part 3 needs parts 1 and 2. Part 5 needs all of them and what section 7 says.

## 7. The card as the default for pages

**The first four parts do not make the card the default.** With the card, [its driver runs in the first process](../shell.md#the-engine-on-the-card), which holds the profile: that is a new way in for a website, and recovering from a lost device does not change it. The default waits until both of these hold:

- the card has been tried on real computers, on both systems;
- **either** the drawing of pages is in a process of its own, **or** the project's senior developer has written down what risk is left and why it is acceptable.
