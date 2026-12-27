<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# What the font service answers a process is its own (#1357)

**What was wrong.** The answers of the font service depended on what other processes of the window had asked for, so a page could learn something about other sites from them.

- One instance of a system font (a font, a size, its variations, a window) was shared, and its key with it.
- The keys of a window were one count, so the gaps between a process's keys counted what others had asked for.
- The service read and loaded any font that it had named to **any** process.

**The rules.**

| Rule | Where |
| --- | --- |
| Each font gate has a number that is never used again. It sends `GetFontTemplates`, `GetFontData` and `GetFontInstance` on inside `ForProcess(number, ...)`, which holds one of these three requests in a type of its own (`ProcessFontRequest`), so that a message cannot hold another message. A content process that sends `ForProcess` or `ProcessEnded` is refused. | `preck_broker::admit_font_service`, `fonts::note_given_key`, `fonts::check` |
| The service reads and loads for a process only a font that it named to that process. | `SystemFontService::known_local_fonts` |
| Each process has instances, and so keys, of its own. Painting loads the font once for the window, and WebRender keeps one shared instance, with one glyph cache, for equal instances. | `FontInstancesMapKey::process` |
| The numbers of font and instance keys, of web fonts too, are drawn at random. | `font_resources::new_font_keys` |
| When the process's channel closes, its names and its instances go. | `ProcessEnded`, `SystemFontService::forget_process` |

**Tests.** `what_one_process_asked_for_changes_no_answer_to_another` (`components/fonts/tests/system_font_service.rs`, the real service and two processes, Linux); `check_32_what_the_service_answers_by_the_process_is_sent_on_with_the_number_of_its_gate` (`preck/broker/tests/fonts.rs`); `the_keys_of_a_window_are_not_numbered_in_order` (`components/paint/font_resources.rs`).

**What this does not cover.**

- How long an answer takes: a font that another process had read is answered sooner.
- A font file that is changed or removed while the browser runs: the service keeps the bytes and the font that it loaded, so the answer depends on whether it was asked before.
- Image keys are still WebRender's count. Font keys no longer use it up; images of other processes still do.
- The service worker manager's font channel is a gate of the same kind since #1307, when the manager is a process.
