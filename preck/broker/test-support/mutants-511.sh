#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# The mutants of issue #511 (F31, F37): each takes one fix out of the code, and the test that
# is named for it must then fail. Run from the root of the checkout, in a copy that may be
# changed (it puts each file back). Prints one line for each mutant: CAUGHT or MISSED.
#
#   bash preck/broker/test-support/mutants-511.sh

set -o errexit
set -o nounset
set -o pipefail

missed=0

# mutant NAME FILE SED-EXPRESSION TEST-COMMAND...
mutant() {
    local name="${1}"
    local file="${2}"
    local expression="${3}"
    shift 3
    cp "${file}" "${file}.orig"
    sed -i "${expression}" "${file}"
    if cmp -s "${file}" "${file}.orig"; then
        echo "MISSED ${name}: the change did not apply"
        missed=1
    elif timeout 900 "$@" >"mutant.log" 2>&1; then
        echo "MISSED ${name}: the tests passed without the fix"
        missed=1
    elif grep -q 'could not compile' mutant.log; then
        echo "MISSED ${name}: the mutant does not compile"
        tail -20 mutant.log
        missed=1
    else
        echo "CAUGHT ${name}"
    fi
    mv "${file}.orig" "${file}"
}

answers=(cargo test -p preck-broker --test answers)
bounds=(cargo test -p preck-broker --test answers_bounds)

mutant "no sender is replaced: the gate reads outside the process's scope" \
    components/shared/base/generic_channel/answers.rs \
    's/let Some(scope) = current() else {/let Some(scope) = None::<Arc<dyn AnswerScope>> else {/' \
    "${answers[@]}" check_f31_a_process_that_never_reads

mutant "no bound on the senders of a gate" \
    preck/broker/src/answers.rs \
    's/>= answers.bounds.per_channel/>= usize::MAX/' \
    "${bounds[@]}" check_f31_one_gate_cannot_take_all

mutant "no bound on the senders of a process" \
    preck/broker/src/answers.rs \
    's/>= answers.bounds.channels/>= usize::MAX/' \
    "${bounds[@]}" check_f31_one_gate_cannot_take_all

mutant "the queue of unsent answers has no bound in bytes" \
    preck/broker/src/answers.rs \
    's/held.saturating_add(bytes) > self.unsent_bytes_bound/false/' \
    "${bounds[@]}" check_f31_the_unsent_answers_are_bounded_in_bytes

mutant "a queued answer does not hold the count of its sender" \
    components/shared/base/generic_channel/answers.rs \
    's/let held = Arc::clone(&keep);/let held: Arc<dyn Any + Send + Sync> = Arc::new(());/' \
    "${bounds[@]}" check_f31_a_queued_answer_keeps_the_count

mutant "a message that is turned away is not read to its end" \
    components/shared/base/generic_channel/answers.rs \
    's/note_turned_away(reason);/return Err(reason);/' \
    "${bounds[@]}" check_f31_a_message_that_is_turned_away_is_read_whole

mutant "a dropped answer does not close its sender" \
    components/shared/base/generic_channel/answers.rs \
    's/target = None;/let _ = ();/' \
    "${bounds[@]}" check_f31_a_stream_that_is_dropped_ends

mutant "a fetch that is turned away is not answered" \
    preck/broker/src/resource.rs \
    's/^    refusal(message, &reason)/    { let _ = (\&message, \&reason); None }/' \
    "${bounds[@]}" check_f31_a_fetch_that_is_turned_away_is_answered

send=(cargo test -p preck-broker --test send_queue)

mutant "the constellation's sender keeps sending after a message was dropped" \
    preck/broker/src/answers.rs \
    's/self.stopped.store(true, Ordering::Relaxed);/let _ = ();/' \
    "${send[@]}" check_f31_a_port_that_is_dropped_from_never_resumes

mutant "the constellation's sender is not bounded in bytes" \
    preck/broker/src/answers.rs \
    's/held.saturating_add(bytes) > self.unsent_bytes_bound/false/' \
    "${send[@]}" check_f31_a_process_that_never_reads_its_port

mutant "the body stream of a request is used as written" \
    preck/broker/src/resource.rs \
    's/replace_body_stream(record, &message)/Ok::<(), String>(())/' \
    "${answers[@]}" check_f31_the_body_stream

mutant "the embedder's callback is read by the router" \
    components/shared/base/generic_channel/callback.rs \
    's/if !use_ipc() {/if true {/' \
    "${answers[@]}" check_f31_a_process_that_does_not_read_does_not_stop_the_embedder

mutant "a child is not given a limit of descriptors" \
    preck/process/src/lifetime.rs \
    's/crate::descriptors::limit_for_children()/None::<u64>/' \
    cargo test -p preck-process --test descriptors

mutant "the first process does not raise its own limit on descriptors" \
    preck/process/src/descriptors.rs \
    's/if wanted > soft {/if false {/' \
    cargo test -p preck-process --test first_process_limit

mutant "a region of shared memory is counted at the size of its index" \
    components/shared/base/generic_channel/shared_memory.rs \
    's/answers::note_region(memory.len());/answers::note_region(0);/' \
    "${bounds[@]}" check_f31_an_answer_in_shared_memory_is_counted_by_its_length

mutant "measuring an answer takes the descriptor out of a receiver" \
    components/shared/base/generic_channel/mod.rs \
    's/if answers::measuring() {/if false {/' \
    "${bounds[@]}" check_f31_an_answered_receiver_arrives

mutant "a plain IpcReceiver in an answer is not turned away" \
    components/shared/base/generic_channel/answers.rs \
    's/std::any::type_name::<T>().contains("ipc_channel::ipc::IpcReceiver<")/false/' \
    "${bounds[@]}" check_f31_an_answered_receiver_arrives

mutant "a gate ignores that a message was turned away (the flood of a stopped thread is not read)" \
    preck/broker/src/gate.rs \
    's/match (received, scope.turned_away()) {/match (received, { let _ = \&scope; None::<String> }) {/' \
    cargo test -p preck-broker --test gpu_descriptors

mutant "the messages for a port and the answers are one queue and one writer" \
    preck/broker/src/answers.rs \
    '/^            outbox: Outbox::new(/,/^            ),/c\            outbox: { let _ = port; Arc::clone(\&answers.outbox) },' \
    "${send[@]}" check_f31_a_full_port_does_not_stand_in_front_of_the_answer

mutant "the constellation sends into a script port with a plain send" \
    components/constellation/event_loop.rs \
    's/if let Some(queued) = &self.queued_script_sender {/if let Some(queued) = \&None::<preck_broker::ProcessSender<ScriptThreadMessage>> {/' \
    cargo test -p servo-constellation --features multiprocess --lib an_event_loop_of_a_process

mutant "the constellation sends into a hang monitor's port with a plain send" \
    components/constellation/event_loop.rs \
    's/if let Some(queued) = &self.queued_hang_monitor_sender {/if let Some(queued) = \&None::<preck_broker::ProcessSender<BackgroundHangMonitorControlMsg>> {/' \
    cargo test -p servo-constellation --features multiprocess --lib an_event_loop_of_a_process

mutant "the body stream of a request is measured by serializing it (an Extract loses its receiver)" \
    components/shared/base/generic_channel/answers.rs \
    's/Ok(answer) => (answer, stream.bytes.saturating_add(ANSWER_OVERHEAD)),/Ok(answer) => { let measured = answer_size(\&answer); (answer, measured) },/' \
    "${answers[@]}" check_f31_a_redirected_request_gets_its_body_again

mutant "the stream that a redirected request gets is the one that the process reads, as the network wrote it" \
    preck/broker/src/resource.rs \
    's/follow: follow_body_stream,/follow: |_, request| Ok(request),/' \
    "${answers[@]}" check_f31_a_redirected_request_does_not_stop

mutant "a route of the router keeps the process's answers, and the router, alive" \
    preck/broker/src/answers.rs \
    's/let answers = Arc::downgrade(&self.answers);/let strong = Arc::clone(\&self.answers); let answers = Arc::downgrade(\&strong);/; s/answers: answers.upgrade()?,/answers: { let _ = (\&strong, \&answers); Arc::clone(\&strong) },/' \
    cargo test -p preck-broker --test router_thread

mutant "the router is ended by whichever thread lets go of the answers last" \
    preck/broker/src/answers.rs \
    's/let Some(router) = self.router.take() else {/let Some(router) = None::<RouterProxy> else {/' \
    cargo test -p preck-broker --test router_thread

exit "${missed}"
