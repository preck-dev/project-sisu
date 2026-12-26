# The first process does not wait when it uses a channel end (#1804, Windows)

The threads of the first process serve every content process. None of them may wait for one.
The work is in the ipc-channel fork, topic `channel-ends`; its `PRECK.md` has the details.

- **Taken in.** A handle that a content process hands over is looked at on the thread that serves
  that process. A file must be a channel end of the kind that the library makes, or it is refused.
- **Reading.** `try_recv` and `try_recv_timeout` keep what has arrived of a message and return.
- **Writing.** A `send` to a content process is queued and written by a thread of the channel,
  bounded for each content process. A thread that serves one process only calls
  `let_sends_of_this_thread_wait` and waits for each write, as the writer of the answers does
  (`preck/broker/src/answers.rs`).
- **Closing** needs no thread of its own any more.

Limits: a queued `send` returns before the message is written, so its error reaches nobody, and
what is still queued when the first process ends is lost. `recv` waits, as before.
