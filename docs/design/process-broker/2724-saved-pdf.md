<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# A page saved as a PDF (check 71)

Part of [the process broker](../process-broker.md). Issue [#2724](https://github.com/preck-dev/project-sisu/issues/2724), of [the printing plan](../printing.md).

The process of a page writes the PDF (`ScriptToConstellationMessage::FinishSaveAsPdf`), in shared memory. The bytes are a stranger's.

- **One question, one answer.** The constellation notes which page it asked with which number. An answer from another page, with another number, or a second one is refused and counted. An answer of a page that has since closed is dropped and not counted. A page that closes, or whose process ends, before it has answered is answered for.
- **Size.** 256 MiB at most (`MOST_PDF_BYTES`). The page's process sends no larger one. One that arrives is refused and counted, and the message goes on with an error in place of the bytes, so that what asked does not wait for ever.
- **Contents.** The first process copies the bytes out of the shared memory, which the other process can still write to, and then checks that they begin with `%PDF-`. It does not read them further, and whatever saves the file must not either.

In one process there is no gate; the constellation still takes only the answer of the page it asked.
