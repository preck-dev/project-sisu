<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Idle callbacks and touch points

Issue #2760.

## `requestIdleCallback`

By <https://w3c.github.io/requestidlecallback/>. The choices that the standard leaves open:

- **Idle** means: no task and no message waits, no timer is due, no picture or input is to be
  handled. Between two callbacks the event loop looks again, so a picture goes first.
- **The end of an idle period** is the earliest of: 50 ms from its start, the next timer of the
  event loop, and, while animations run, the next frame at 60 a second. A callback that asks for
  the next one gets it in the next period. A timer or an animation frame that a running callback
  asks for ends the period sooner, and `timeRemaining()` says so.
- **Scrolling:** no callback starts until 200 ms after the last sign of it (a wheel or touch
  event, or a scroll reported by the compositor, which is also how a scrolling key is seen). A
  callback that already runs is not stopped; the compositor goes on scrolling beside it. A
  callback whose `timeout` ends runs also during scrolling, as the standard asks.
- **A page that is not shown** gets one idle period in 10 s. A `timeout` is kept as given.
- **A page that is left** gets none, and its timeouts stand still until it is shown again.

Limit: a frame that runs in another process than the page around it hears only of the scrolling
of its own content.

## `navigator.maxTouchPoints`

**0 without a touch screen, 5 with one.** The number of fingers a screen can follow differs from
one model to the next (2, 5, 10, 40 and more), so the exact number would help to tell computers
apart. Pages use it to ask "can this be touched?" and some to ask for two or more fingers; one
fixed number answers both.

A touch screen is looked for once, when the browser starts (`components/servo/touch_screen.rs`):

| System | How |
| --- | --- |
| Windows | `GetSystemMetrics(SM_DIGITIZER)` |
| Linux | a device in `/proc/bus/input/devices` with `INPUT_PROP_DIRECT` and `ABS_MT_POSITION_X` |
| Android, OpenHarmony | always |
| macOS and others | never |

A screen that is plugged in later is seen after the next start. The result is the preference
`dom_touch_screen_present`, which can also be set by hand.
