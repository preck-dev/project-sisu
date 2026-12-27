<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Check 8: a redirect to another site (#941, F17)

Part of [The first process checks what a content process asks for](../process-broker.md). The numbers of sections and of rows F are those of that page.

**What it was.** A page that the constellation put into a process could be redirected once to any site, and the process then held that site: its cookies, its storage and its origin. A taken-over process with a server of its own could ask for that.

**What happens now.** The gate of the network reads the network's answer to a navigation. If it redirects to another site (another registrable domain):

1. The process is told nothing: not the answer, not what comes after it. It is not given the site and no redirect that it may follow.
2. The first process tells the constellation (`ProcessRecord::on_redirect_to_another_site`), with what the request that follows the redirect needs: the status, the two addresses, the address list, the referrer and its policy. Of the headers of the answer only `Location` and `Referrer-Policy` go on.
3. The constellation starts the pending page again in the process of the other site (`Constellation::handle_redirect_to_another_site`). The new page takes the old one's place in the pending change, so the history and the window are what they would have been. For a frame the parent's process makes the number of the new page, as for any load of a frame.
4. The new process follows the redirect as the engine follows any (`FetchRedirect`), so the network applies the rules of the Fetch Standard: method and body, `Origin`, `SameSite` cookies, `Sec-Fetch-Site` and the limit of 20 redirects. It is named that one redirect (`ProcessRecord::name_redirect`), and not the address.

**What the new process is given** is the load without what the redirect drops; the referrer in it is the one the load began with, not yet cut down by the referrer policy. A body that the redirect drops (301 and 302 after a `POST`, 303) is taken out of the load, with its headers, before the load is sent, and so is `Authorization`.

**A redirect within a site** is the process's to follow, as before. The gate tells the constellation its status (`on_redirect_within_the_site`), and the constellation changes the method, body and headers that it keeps for the page as the redirect does. So a `POST` that became a `GET` is not sent as a `POST` again, at another site or on a reload.

The gate reads the redirect that a process sends back as the network does.

**What this does not close.** A taken-over process can still have a page of any site started by its address (`LoadUrl`), as a link does. That page runs in the other site's process, so the sender reads nothing of it. The new process learns the address that redirected to it, as a process that follows a redirect always has.

**The tests.**

| What | Test |
| --- | --- |
| The process is told nothing and given nothing; a redirect within the site is followed as before | `check_8_a_redirect_to_another_site_is_told_to_the_constellation_and_not_to_the_process`, `check_8_a_named_page_that_redirects_is_not_a_way_to_read_another_site` (`preck/broker/tests/rules.rs`) |
| The other process follows the redirect once, and is given neither the address nor the site that redirected | `check_8_the_process_of_the_other_site_follows_the_redirect_once` |
| What a redirect takes out of the load, also after an earlier one | the tests of `components/constellation/redirect.rs` |
| The redirect that a process sends back | `check_8_the_gate_reads_a_redirect_as_the_network_does` |
| The constellation hears of a redirect within the site | `check_8_the_constellation_hears_the_status_of_a_redirect_within_the_site` |
| In the engine: another process; 307, 308, 302 and 303 with a body; there and back; history; a history entry that is loaded again; `window.open`; a frame, by its address and by a form | `components/servo/tests/multiprocess/redirect_to_another_site.rs` |
