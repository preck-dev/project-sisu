<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Checks 2, 15, 36 and 37, and the spelling of a scheme (#559, the merge of Servo at 8750753)

Part of [The first process checks what a content process asks for](../process-broker.md). The numbers of sections and of rows F are those of that page.

Each rule that the merge added was taken out alone and the tests of its crate run (a throwaway script, not kept in the repository). All 7 are caught. One survived the first run and its test was extended.

| Piece changed | Caught by |
| --- | --- |
| 2: `OpenCache` passes while `dom_serviceworker_enabled` is off | `check_2_no_handle_to_a_cache_is_given_while_the_cache_api_is_off` |
| 69: a connection is given for another process's origin (the refusal of the whole message is gone with #2268) | `check_69_a_connection_is_given_for_an_origin_of_the_process_only` |
| an origin whose scheme is `Other` and spells a known scheme is held; the spelling is compared without lowering its case (2 pieces) | `an_origin_whose_scheme_is_misspelt_is_not_held` (`preck/broker/src/record.rs`) |
| 36: the flip does not compare the length of the data with the size of the image | `check_36_the_flip_refuses_short_data_owned_and_borrowed` and `check_36_an_upload_that_the_preparation_does_not_have_is_refused` (`components/webgl/webgl_thread.rs`) |
| 36: the flip takes any alignment | `check_36_the_flip_refuses_short_data_owned_and_borrowed`. It survived the first run: the data of the test was so short that the rule on the length refused it first. The test now also gives data that is long enough |
