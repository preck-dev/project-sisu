/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::collections::VecDeque;

use script::test::gathering::{ask_once, gather, put_behind_older};

#[derive(Debug, PartialEq)]
enum Message {
    Task(u32),
    /// From the first process, as input is.
    Input(u32),
    /// Handled as it is taken, like a new pipeline.
    AtOnce,
}

use Message::{AtOnce, Input, Task};

fn from_first_process(message: &Message) -> bool {
    matches!(message, Input(_))
}

fn gather_all(messages: impl IntoIterator<Item = Message>) -> VecDeque<Message> {
    let mut messages = messages.into_iter();
    let first = messages.next().expect("at least one message");
    gather(
        first,
        || messages.next(),
        |message| (message != AtOnce).then_some(message),
        from_first_process,
    )
}

#[test]
fn input_that_arrives_while_tasks_are_gathered_goes_before_them() {
    let mut waiting = gather_all([Task(1), Task(2), Input(1), Task(3), Input(2), Task(4)]);
    assert_eq!(
        waiting,
        [Input(1), Input(2), Task(1), Task(2), Task(3), Task(4)]
    );

    // Newer input goes behind the older input, and so ahead of every task.
    put_behind_older(&mut waiting, Input(3), from_first_process);
    assert_eq!(
        waiting,
        [
            Input(1),
            Input(2),
            Input(3),
            Task(1),
            Task(2),
            Task(3),
            Task(4)
        ]
    );
}

#[test]
fn newer_input_goes_first_when_no_older_input_waits() {
    let mut waiting = gather_all([Task(1), AtOnce, Task(2)]);
    assert_eq!(waiting, [Task(1), Task(2)]);

    put_behind_older(&mut waiting, Input(1), from_first_process);
    assert_eq!(waiting, [Input(1), Task(1), Task(2)]);
}

#[test]
fn a_page_that_is_asked_again_is_answered_once() {
    let mut asked = Vec::new();
    for page in [1, 2, 1, 1, 2] {
        ask_once(&mut asked, page);
    }
    assert_eq!(asked, [1, 2]);
}
