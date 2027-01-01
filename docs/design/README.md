<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Design documents

The main documents of this folder. A document says what is proposed or specified; what is built is in [docs/shell.md](../shell.md), [docs/headless.md](../headless.md) and the [README](../../README.md#what-works-today).

- [device-loss.md](device-loss.md): how the engine would go on when the graphics device that draws the pages is lost, in parts. Nothing of it is built.
- [wheel-without-script.md](wheel-without-script.md): when a wheel or a finger scrolls a page without waiting for its script, and the time limit where it waits.
- [boa-swap.md](boa-swap.md): the plan for replacing SpiderMonkey with Boa. Milestones 2 to 5 have a page each, with their issues: [milestone 2](boa-swap/milestone-2.md) (wrappers and memory; [its check](boa-swap/milestone-2-check.md)), [milestone 3](boa-swap/milestone-3.md) (the generator's glue; [its check](boa-swap/milestone-3-check.md)), [milestone 4](boa-swap/milestone-4.md) (the scripting crates build on Boa; [its check](boa-swap/milestone-4-check.md)) and [milestone 5](boa-swap/milestone-5.md) (scripts run; [its check](boa-swap/milestone-5-check.md)). [Milestones 6 to 10](boa-swap/milestone-6.md) are broken into issues on one page, and [distance.md](boa-swap/distance.md) says how far it is to the switch. [collector-slices.md](boa-swap/collector-slices.md) has the trials to shorten the collector's pauses; long full collections run in slices since the pin to `263aa912`. [boa-speed.md](boa-speed.md) has the work on Boa's speed and its measurements, [first-usable.md](boa-swap/first-usable.md) what holds two sites up until they can be used, [call-steps.md](boa-swap/call-steps.md) what a call costs step by step, [beside-calls.md](boa-swap/beside-calls.md) where the time goes at three sites beside calls, and [boa-machine-code.md](boa-machine-code.md) the design of a compiler to machine code in a process of its own.
- [boa-j8.md](boa-j8.md): what Boa's interpreter can learn from that of j8, a young engine in Rust, measured on seven loops.
- [v8-blood.md](v8-blood.md): whether a switch from Boa to v8-blood would be worth it, measured. The answer is no.
- [v8-without-compiler.md](v8-without-compiler.md): why V8 without its compiler loads the sites' scripts faster than Boa, taken apart, and three proposals.
- [process-split.md](process-split.md): what Servo's several-process mode did when it was first measured, and what a sandbox needs. It is the starting point; the pages below say what was built since.
- [process-split/](process-split/README.md): what is still missing before the split, and then the lockdown, are on by default, in order, with a trial on Windows (31 December 2026).
- [process-launch.md](process-launch.md): the crate through which every child process is started, and where a lockdown is applied.
- [process-broker.md](process-broker.md): the checks that the first process makes of everything a content process asks for, how each was shown to work, and what is left. The design for a media process is in [454-media-process.md](process-broker/454-media-process.md).
- [process-lockdown-linux.md](process-lockdown-linux.md) and [process-lockdown-windows.md](process-lockdown-windows.md): the test lockdown on Linux, and the pieces of a lockdown on Windows that were tried on a runner, with what is in the way of turning them all on. [process-fonts.md](process-fonts.md) and [process-other-files.md](process-other-files.md) say how fonts reach a content process through the first process, and what else a content process no longer opens.
- [shaping-harfrust.md](shaping-harfrust.md) and [fonts-skrifa.md](fonts-skrifa.md): text shaping and fonts in Rust.
- [rust-swaps.md](rust-swaps.md): what is left in a published build that is not Rust, what could replace it, and in which order.
- [ux-direction.md](ux-direction.md): how the major browsers work, the direction for our interface, and the owner's decisions on it.
- [research-plan.md](research-plan.md): the plan for finding out who the first users are: interviews with eight to ten people who chose a browser for privacy and a first usability test with five of them, with the guide, the script, the task cards, the notes form and the consent sheet ready to print. Nothing of it has been done with people yet.
- [ux/address-field.md](ux/address-field.md) and [ux/site-button.md](ux/site-button.md): the specifications of the address field, and of the site button and its panel.
- [ux/main-window.md](ux/main-window.md), [ux/menu.md](ux/menu.md) and [ux/title-bar.md](ux/title-bar.md): the new design of the main window with its pictures, the one menu, and the tab row as the title bar. Parts of the design are not built yet.
- [first-run.md](first-run.md): the specification of the screen before first use: the privacy notice and the terms, and the choice between the two protection modes.
- [own-requests.md](own-requests.md): the specification of the requests the browser makes on its own, the check for updates and the updating of the blocker's lists: what each contains, when it is made, and how a test shows that it carries no identifier.
- [blocker-lists.md](blocker-lists.md): the specification of the blocker's lists: which lists, what each publisher says about passing its list on, the form of the lists file, what the browser checks before it uses one, the job that builds it, and what the blocker is asked about the requests the engine adds to a page.
- [updater.md](updater.md): the specification of the updater: the threats, the three kinds of key and how each is kept and replaced, the signed index and what the browser checks before it uses one, how it can be found out that somebody was given another index, the package and how a version is put in place, and what the host must serve.
- [relay.md](relay.md): a research note on a relay between the browser and its makers' host, so that the makers would not see internet addresses: five options, who could run a relay, what it costs, and a recommendation. Nothing of it is built.
- [user-agent.md](user-agent.md): what the engine says about itself to sites, the five strings tried on the 200 target sites, and where the string is set.
- [broken-answers.md](broken-answers.md): what an answer that breaks off gives a page, here and in Chromium and Firefox.
- [ux/settings.md](ux/settings.md): the specification of Settings: the seven categories, what each setting says, its usual value in each protection mode and what leaves the computer because of it, how the search finds a setting, and how everything is put back.
- [ux/permission-prompts.md](ux/permission-prompts.md) and [location.md](location.md): the question a site's request gets, its three answers and what each remembers; and where a site's position comes from, what finding it sends, and what it recommends (a place the person picks, with the system's service as a choice).
- [ux/broken-site.md](ux/broken-site.md) and [ux/crash-reports.md](ux/crash-reports.md): the messages and pages for a site that does not work, and the report about it; and crash reports, with their own consent (not built).
- [ux/tabs.md](ux/tabs.md), [bookmarks.md](ux/bookmarks.md), [history.md](ux/history.md), [downloads.md](ux/downloads.md) and [find-and-zoom.md](ux/find-and-zoom.md): what the browsers do and what ours does, with rules that a test can check, for each part of the window that is built.
- [ux/motion.md](ux/motion.md): what moves in the window, for how long, and the rules it keeps to.
- [ux/commands.md](ux/commands.md) and [ux/palette.md](ux/palette.md): the one table of the window's commands and keys, and its colours and sizes in one file with a script that checks their contrast.
- [accessibility-route.md](accessibility-route.md) and [accessibility-page-content.md](accessibility-page-content.md): how a screen reader reaches the interface and the page on Windows, and what a page gives it today.
- [decisions/](../decisions): the decision records, among them how the fork is laid out and how `dev` and `main` are used.
