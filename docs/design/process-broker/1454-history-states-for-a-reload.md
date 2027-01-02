<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Check 21: the history state of a page that is loaded again (#1454)

Part of [The first process checks what a content process asks for](../process-broker.md), which has the rule itself in its table of checks.

A page that was let go is loaded again when history comes back to it, perhaps in another process. That process did not store the entry's state, and check 21 refuses to give it one that it did not store. So the constellation reads the state itself and sends the data with the new page (`NewPipelineInfo::history_state`), or with `UpdateHistoryState` for another entry of the page that was let go. No process is given a right to read another's state from storage.

A reload is sent the state of the entry shown in the same way, also the reload of a page whose process crashed (#1674). The constellation takes the number from the page that it reloads, not from the load that asks. The page shown for a crash is sent nothing: the constellation only keeps the number and the origin with it, for that reload. A parent's own load into its frame counts as a reload only if the page that the frame shows is in the parent's event loop: otherwise a parent of another site could have the frame's state sent to the process of an address that it names.

A state goes only to a document that can have its address rewritten to the entry's (`ServoUrl::can_be_rewritten_to`, the rule of #1570): a server can redirect the page that is loaded again to another origin. For another entry the constellation sends no `UpdateHistoryState`, and the script does not ask for the state. The data in `NewPipelineInfo` is sent before a redirect is known, to the process chosen for the entry's address; a redirected document is not given it.

The address is not enough: sandboxing, by the frame's attribute or a `Content-Security-Policy` header, gives a document at the same address another origin. A state goes only to a document of the same origin as the one that stored it. The constellation keeps that origin with each state (`kept_history_states.rs`), sends nothing that a sandboxed document stored and nothing to a sandboxed one, and the script compares the origin with its document's, which alone knows of the header. What is kept goes when no entry of the history leads to it and no page shows it, and the stored data of the state with it, also when the tab is closed (#1463). The constellation deletes the data: only it knows the entries, so a script thread is not asked to.

The constellation reads states that the history entries name, and a page names them with `PushHistoryState` and `ReplaceHistoryState`. Both are therefore held to the rule of `SetHistoryState`: the number is in the process's own namespace, and no other process has set it. Without this a process could name the number of another's state in an entry of its own and be sent its data.

The network thread hears of the data and the constellation of the number on two channels, which have no common order. So `SetHistoryState` is answered once the data is stored (also when it is refused), and the page names the number to the constellation only after that answer; without it a reload could be sent no state (#2923).

The new document cannot replace or remove a state that the one before it stored: `replaceState` there stores under a new number.

| Piece taken out | Caught by |
| --- | --- |
| `PushHistoryState` and `ReplaceHistoryState` may name any number | `check_21_a_history_entry_names_no_state_of_another_process` |
| A parent's own load says that it is a reload of a frame of another event loop | `check_21_a_parent_reloads_only_a_frame_of_its_event_loop` (the rule only: no test sends a forged message through the constellation) |
