// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The tests of the self-check script: what each step asks for and what it fails on.

use accesskit::{NodeId, TreeId};

use super::*;
use crate::broken::report::Facts;
use crate::page_tree::Link;
use crate::report_page::ReportPage;

const ONE: &str = "file:///tmp/one.html";
const TWO: &str = "file:///tmp/two.html";

fn page(url: &str, title: &str, loaded: bool, loads: u64, changes: u64) -> PageState {
    PageState {
        url: Some(url.to_string()),
        title: Some(title.to_string()),
        loaded,
        loads,
        changes,
        can_go_back: true,
        can_go_forward: true,
        crashed: None,
        no_lockdown: false,
        no_private_session: false,
        no_process: false,
        failure: None,
        reading_failure: false,
        failure_read: 0,
        icon: None,
        proxy_asks: None,
    }
}

fn script() -> Script {
    Script::check(
        ONE.to_string(),
        TWO.to_string(),
        Some(PathBuf::from("out/shot.png")),
        false,
    )
}

/// The script, asked with the keyboard on the page.
fn ask(script: &mut Script, page: &PageState, frames: u64, redraws: u64) -> Option<Action> {
    script.poll(page, frames, redraws, Focus::Page)
}

/// Runs a script to the start of the tour of the controls, and returns the number of times
/// the window has been drawn so far.
fn to_the_tour(script: &mut Script) -> u64 {
    let mut first = page(ONE, "Page one 0.1", true, 1, 3);
    first.can_go_back = false;
    first.can_go_forward = false;
    assert_eq!(
        ask(script, &first, 1, 1),
        Some(Action::TypeAddress(TWO.to_string()))
    );
    let second = page(TWO, "Page two 0.2", true, 2, 7);
    assert_eq!(ask(script, &second, 1, 2), Some(Action::Back));
    let back = page(ONE, "Page one 0.3", true, 3, 9);
    assert_eq!(ask(script, &back, 1, 3), Some(Action::Forward));
    let forward = page(TWO, "Page two 0.4", true, 4, 11);
    assert_eq!(ask(script, &forward, 1, 4), Some(Action::Reload));
    let reloaded = page(TWO, "Page two 0.5", true, 5, 14);
    assert_eq!(
        ask(script, &reloaded, 1, 5),
        Some(Action::TypeAddress(ONE.to_string()))
    );
    let again = page(ONE, "Page one 0.6", true, 6, 17);
    assert_eq!(ask(script, &again, 1, 6), Some(Action::Back));
    let both = page(TWO, "Page two 0.7", true, 7, 20);
    assert_eq!(ask(script, &both, 1, 7), None);
    7
}

/// Goes through the check of the ring of the keyboard, as a window that does it right would.
fn through_the_ring(script: &mut Script, page: &PageState, redraws: u64) -> (PageState, Focus) {
    let mut page = page.clone();
    let mut focus = Focus::Address;
    script.see_rings(true);
    for (index, (action, expect, drawn)) in ring_steps().into_iter().enumerate() {
        // The first poll after the tour only notices that the tour is over.
        let mut asked = script.poll(&page, 1, redraws, focus);
        if asked.is_none() {
            asked = script.poll(&page, 1, redraws, focus);
        }
        assert_eq!(asked, Some(action.clone()), "ring step {index}");
        focus = expect;
        script.see_rings(drawn);
        if action == Action::Reload {
            // The step is not done before the page has loaded again.
            assert_eq!(script.poll(&page, 1, redraws + 1, focus), None);
            page.loads += 1;
        }
        assert_eq!(
            script.poll(&page, 1, redraws + 2, focus),
            None,
            "ring step {index}"
        );
    }
    (page, focus)
}

#[test]
fn a_ring_that_stays_after_a_click_or_does_not_come_back_with_a_key_fails() {
    for (index, (_, expect, drawn)) in ring_steps().into_iter().enumerate() {
        let mut script = script();
        script.stage = Stage::Ring { index, asked: None };
        let both = page(TWO, "Page two 0.7", true, 7, 20);
        assert!(script.poll(&both, 1, 0, expect).is_some());
        let loaded = page(TWO, "Page two 0.8", true, 8, 24);
        script.see_rings(!drawn);
        assert_eq!(script.poll(&loaded, 1, 299, expect), None, "step {index}");
        match script.poll(&loaded, 1, 300, expect) {
            Some(Action::Finish(Err(message))) => {
                assert!(message.contains("ring"), "{message}")
            },
            other => panic!("step {index}: expected a failure, got {other:?}"),
        }
    }
}

#[test]
fn a_whole_run_passes() {
    let mut script = script();
    let nothing = PageState::default();
    assert_eq!(ask(&mut script, &nothing, 1, 0), None);

    // Still on the first page: nothing to do yet.
    let loading = page(ONE, "Page one", false, 0, 2);
    assert_eq!(ask(&mut script, &loading, 1, 0), None);

    let mut redraws = to_the_tour(&mut script);
    let both = page(TWO, "Page two 0.7", true, 7, 20);
    let steps = tour();
    let mut focus = Focus::Page;
    for (index, step) in steps.iter().enumerate() {
        // The script presses the key, and the window moves the keyboard.
        assert_eq!(
            script.poll(&both, 1, redraws, focus),
            Some(Action::Key(step.key)),
            "step {index}"
        );
        focus = step.expect;
        match step.shot {
            Some(word) => {
                // The window is drawn a few times with the keyboard in its new place first.
                assert_eq!(script.poll(&both, 1, redraws + 9, focus), None);
                redraws += 10;
                let path = PathBuf::from(format!("out/shot-{word}.png"));
                assert_eq!(
                    script.poll(&both, 1, redraws, focus),
                    Some(Action::Screenshot(path))
                );
                assert_eq!(script.screenshot_taken(Ok("saved".to_string())), None);
            },
            None => assert_eq!(script.poll(&both, 1, redraws, focus), None),
        }
    }

    // The tour is over: an assistive tool works on the address field, and then the keyboard
    // goes to the field and the panel is shown.
    assert_eq!(focus, Focus::Address);
    let (both, focus) = through_the_ring(&mut script, &both, redraws);
    let focus = through_the_edits(&mut script, &both, redraws, focus);
    assert_eq!(focus, Focus::Address);

    // The page's tree is joined on, and an assistive tool uses it. The window ends with the
    // keyboard in the address field and the panel shown.
    let focus = through_the_join(&mut script, redraws);
    assert_eq!(focus, Focus::Page);
    let ended_on = page(ONE, "Page one 0.8", true, 8, 24);
    assert_eq!(
        script.poll(&ended_on, 1, redraws, Focus::Address),
        Some(Action::FocusAddress)
    );
    let focus = Focus::Address;
    let both = ended_on;
    assert_eq!(script.poll(&both, 1, redraws, focus), None);
    assert_eq!(script.poll(&both, 1, redraws + 9, focus), None);
    assert_eq!(
        script.poll(&both, 1, redraws + 10, focus),
        Some(Action::Screenshot(PathBuf::from("out/shot.png")))
    );
    assert_eq!(
        script.screenshot_taken(Ok("saved".to_string())),
        Some(Action::Finish(Ok(())))
    );
    // Seven steps of the pages loading and going back and forth, twenty-four moves of the
    // keyboard (fifteen of them with a picture), seven looks at the ring, seven edits of the
    // address field, four of the page's tree, and the last picture.
    assert_eq!(script.report().len(), 7 + 24 + 15 + 7 + 7 + 4 + 1);
}

/// What the reader of the window's tree finds on the second test page.
fn found_on_page_two(focused_link: bool) -> PageFacts {
    let link = Link {
        name: JOIN_LINK.to_owned(),
        tree: TreeId::ROOT,
        node: NodeId(3),
    };
    PageFacts {
        headings: vec![
            JOIN_HEADING.to_owned(),
            "What stays out of reach".to_owned(),
        ],
        links: vec![link.clone()],
        kept: 12,
        focused: focused_link.then(|| format!("Link {JOIN_LINK:?}")),
        focused_link: focused_link.then_some(link),
        breaches: Vec::new(),
    }
}

fn observe_tree(script: &mut Script, updates: u64, asked: bool, tree: Option<&PageFacts>) {
    script.observe(Observed {
        requested: &[],
        shown: None,
        tree_updates: updates,
        tree_asked: asked,
        tree,
    });
}

/// Plays what the check does with the page's tree, from the end of the edits: the engine has
/// built nothing, an assistive tool asks, the reader finds the heading and the link, the
/// keyboard is put on the link, and the link is pressed. Returns where the window says the
/// keyboard is at the end of it.
fn through_the_join(script: &mut Script, redraws: u64) -> Focus {
    let on_two = page(TWO, "Page two 0.7", true, 7, 20);
    // The first poll after the edits only notices that they are over.
    assert_eq!(script.poll(&on_two, 1, redraws, Focus::Address), None);
    observe_tree(script, 0, false, None);
    assert_eq!(
        script.poll(&on_two, 1, redraws, Focus::Address),
        Some(Action::AssistiveToolAsks)
    );
    // The engine has not sent the tree yet: the script waits.
    assert_eq!(script.poll(&on_two, 1, redraws + 1, Focus::Address), None);
    let found = found_on_page_two(false);
    observe_tree(script, 3, true, Some(&found));
    assert_eq!(
        script.poll(&on_two, 1, redraws + 2, Focus::Address),
        Some(Action::AccessFocusLink(JOIN_LINK.to_owned()))
    );
    // The window has not moved the keyboard yet; then it has, and the reader agrees.
    assert_eq!(script.poll(&on_two, 1, redraws + 3, Focus::Address), None);
    let on_link = found_on_page_two(true);
    observe_tree(script, 4, true, Some(&on_link));
    assert_eq!(
        script.poll(&on_two, 1, redraws + 4, Focus::Page),
        Some(Action::AccessPressLink(JOIN_LINK.to_owned()))
    );
    // The page has not moved on yet.
    assert_eq!(script.poll(&on_two, 1, redraws + 5, Focus::Page), None);
    Focus::Page
}

/// Plays what an assistive tool does to the address field, as the check asks for it: each
/// edit is asked for once, waited for while the field still shows the old text, and reported
/// when the field shows the new one. The keyboard starts on the address field; it ends where
/// the last edit leaves it, which is returned.
fn through_the_edits(
    script: &mut Script,
    page: &PageState,
    redraws: u64,
    mut focus: Focus,
) -> Focus {
    let restored = page.url.clone().unwrap_or_default();
    let mut before = ("an older text".to_owned(), None);
    for (index, edit) in edits(&restored).into_iter().enumerate() {
        // The first poll after the tour only notices that the tour is over.
        let mut asked = script.poll(page, 1, redraws, focus);
        if asked.is_none() {
            asked = script.poll(page, 1, redraws, focus);
        }
        assert_eq!(asked, Some(edit.ask.clone()), "edit {index}");
        // The field has not changed yet: the script waits.
        script.see_field(&before.0, before.1);
        assert_eq!(
            script.poll(page, 1, redraws + 1, focus),
            None,
            "edit {index}"
        );
        let caret = edit.caret.or(Some(Caret::at(5)));
        focus = edit.focus;
        script.see_field(&edit.address, caret);
        assert_eq!(
            script.poll(page, 1, redraws + 2, focus),
            None,
            "edit {index}"
        );
        before = (edit.address, caret);
    }
    focus
}

#[test]
fn the_edits_of_an_assistive_tool_cover_a_text_a_selection_both_ways_a_caret_and_an_accent() {
    let steps = edits("file:///page");
    assert_eq!(steps.len(), 7);
    // The keyboard is sent to the page first, so that an assistive tool has to bring it back.
    assert_eq!(steps[0].focus, Focus::Page);
    // A text put in from outside leaves the keyboard where it was, and the caret goes to
    // its end.
    assert_eq!(
        steps[1].ask,
        Action::AccessSetValue(SET_FROM_OUTSIDE.to_owned())
    );
    assert_eq!(steps[1].focus, Focus::Page);
    assert_eq!(steps[1].caret, Some(Caret::at(36)));
    // The selection is asked for both ways round, and then as a caret only.
    let asked: Vec<Caret> = steps
        .iter()
        .filter_map(|step| match step.ask {
            Action::AccessSelect(caret) => Some(caret),
            _ => None,
        })
        .collect();
    assert_eq!(
        asked,
        [
            Caret {
                anchor: 8,
                focus: 15
            },
            Caret {
                anchor: 15,
                focus: 8
            },
            Caret::at(20)
        ]
    );
    for step in &steps[2..5] {
        assert_eq!(
            step.caret,
            Some(match step.ask {
                Action::AccessSelect(caret) => caret,
                _ => unreachable!(),
            })
        );
        // Asking for a caret brings the keyboard to the field, from where it was.
        assert_eq!(step.focus, Focus::Address);
    }
    // A letter with its accent is one character: the caret at the end is after 11, and the
    // text has 12 code points.
    assert_eq!(steps[5].caret, Some(Caret::at(11)));
    assert_eq!(WITH_AN_ACCENT.chars().count(), 12);
    // Escape puts the page's own address back.
    assert_eq!(steps[6].address, "file:///page");
    // No step starts from a field that already shows what it wants, or the wait would end
    // before the window had done anything.
    for pair in steps.windows(2) {
        assert!(
            pair[0].address != pair[1].address ||
                pair[0].caret != pair[1].caret ||
                pair[0].focus != pair[1].focus,
            "{:?} and {:?} would look the same",
            pair[0].ask,
            pair[1].ask
        );
    }
}

#[test]
fn a_page_tree_that_was_built_for_nobody_fails_the_check() {
    let mut script = script();
    script.stage = Stage::NoTreeYet;
    observe_tree(&mut script, 5, false, None);
    let two = page(TWO, "Page two", true, 7, 20);
    match script.poll(&two, 1, 10, Focus::Address) {
        Some(Action::Finish(Err(message))) => {
            assert!(message.contains("built 5 tree updates"), "{message}")
        },
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[test]
fn a_tool_that_asked_before_the_check_leaves_nothing_to_show() {
    let mut script = script();
    script.stage = Stage::NoTreeYet;
    observe_tree(&mut script, 0, true, None);
    let two = page(TWO, "Page two", true, 7, 20);
    assert!(matches!(
        script.poll(&two, 1, 10, Focus::Address),
        Some(Action::Finish(Err(_)))
    ));
}

#[test]
fn a_forbidden_word_in_the_page_tree_fails_whatever_else_is_found() {
    let mut script = script();
    script.stage = Stage::TreeAsked { since: 0 };
    let mut found = found_on_page_two(false);
    found.breaches = vec!["\"secret\" is in the node Password".to_owned()];
    observe_tree(&mut script, 3, true, Some(&found));
    let two = page(TWO, "Page two", true, 7, 20);
    match script.poll(&two, 1, 1, Focus::Page) {
        Some(Action::Finish(Err(message))) => {
            assert!(message.contains("secret"), "{message}")
        },
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[test]
fn a_page_tree_without_the_heading_and_the_link_fails_after_a_wait() {
    let mut script = script();
    script.stage = Stage::TreeAsked { since: 0 };
    let mut found = found_on_page_two(false);
    found.links.clear();
    observe_tree(&mut script, 3, true, Some(&found));
    let two = page(TWO, "Page two", true, 7, 20);
    assert_eq!(script.poll(&two, 1, JOIN_PATIENCE - 1, Focus::Page), None);
    match script.poll(&two, 1, JOIN_PATIENCE, Focus::Page) {
        Some(Action::Finish(Err(message))) => {
            assert!(message.contains(JOIN_HEADING), "{message}")
        },
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[test]
fn a_keyboard_that_does_not_reach_the_link_or_a_press_that_leads_nowhere_fails() {
    let two = page(TWO, "Page two", true, 7, 20);
    // The window says the page has the keyboard, but the reader's focus is not the link.
    let mut script = script();
    script.stage = Stage::LinkFocused { since: 0 };
    let found = found_on_page_two(false);
    observe_tree(&mut script, 3, true, Some(&found));
    assert_eq!(script.poll(&two, 1, JOIN_PATIENCE - 1, Focus::Page), None);
    assert!(matches!(
        script.poll(&two, 1, JOIN_PATIENCE, Focus::Page),
        Some(Action::Finish(Err(_)))
    ));
    // The link is pressed, and the page stays where it was.
    let mut script = script_for_the_press();
    assert_eq!(script.poll(&two, 1, JOIN_PATIENCE - 1, Focus::Page), None);
    assert!(matches!(
        script.poll(&two, 1, JOIN_PATIENCE, Focus::Page),
        Some(Action::Finish(Err(_)))
    ));
}

fn script_for_the_press() -> Script {
    let mut script = script();
    script.stage = Stage::LinkPressed { since: 0 };
    script
}

#[test]
fn an_edit_that_never_shows_in_the_field_fails_and_says_what_was_found() {
    let mut script = script();
    let mut redraws = to_the_tour(&mut script);
    let both = page(TWO, "Page two 0.7", true, 7, 20);
    let mut focus = Focus::Page;
    for step in tour() {
        assert_eq!(
            script.poll(&both, 1, redraws, focus),
            Some(Action::Key(step.key))
        );
        focus = step.expect;
        if step.shot.is_some() {
            script.poll(&both, 1, redraws + 9, focus);
            redraws += 10;
            script.poll(&both, 1, redraws, focus);
            script.screenshot_taken(Ok("saved".to_string()));
        } else {
            script.poll(&both, 1, redraws, focus);
        }
    }
    let (both, focus) = through_the_ring(&mut script, &both, redraws);
    let first = edits(TWO).remove(0);
    let mut asked = script.poll(&both, 1, redraws, focus);
    if asked.is_none() {
        asked = script.poll(&both, 1, redraws, focus);
    }
    assert_eq!(asked, Some(first.ask));
    // The field still holds the old text, with the caret at its start, and keeps doing so.
    script.see_field("old text", Some(Caret::at(0)));
    assert_eq!(script.poll(&both, 1, redraws + 299, focus), None);
    match script.poll(&both, 1, redraws + 300, focus) {
        Some(Action::Finish(Err(message))) => {
            assert!(message.contains("address field"), "{message}");
            let expected = format!("expected {} characters", field::length(TWO));
            assert!(message.contains(&expected), "{message}");
            assert!(message.contains("found 8 characters"), "{message}");
            assert!(message.contains("the keyboard on the page"), "{message}");
        },
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[test]
fn the_caret_in_the_wrong_place_is_not_taken_for_the_right_one() {
    let mut script = script();
    // The third edit: characters 8 to 15 are to be selected.
    script.stage = Stage::Edit {
        index: 2,
        asked: None,
    };
    let both = page(TWO, "Page two 0.7", true, 7, 20);
    assert_eq!(
        script.poll(&both, 1, 0, Focus::Address),
        Some(Action::AccessSelect(Caret {
            anchor: 8,
            focus: 15
        }))
    );
    // Selected the other way round, which is another selection.
    script.see_field(
        SET_FROM_OUTSIDE,
        Some(Caret {
            anchor: 15,
            focus: 8,
        }),
    );
    assert_eq!(script.poll(&both, 1, 1, Focus::Address), None);
    assert_eq!(script.report().len(), 0);
    // The right selection, but the keyboard is somewhere else.
    script.see_field(
        SET_FROM_OUTSIDE,
        Some(Caret {
            anchor: 8,
            focus: 15,
        }),
    );
    assert_eq!(script.poll(&both, 1, 2, Focus::Page), None);
    assert_eq!(script.report().len(), 0);
    assert_eq!(script.poll(&both, 1, 3, Focus::Address), None);
    assert_eq!(script.report().len(), 1);
}

#[test]
fn the_tour_visits_every_control_and_the_pictures_are_named_for_them() {
    let steps = tour();
    let words: Vec<&str> = steps.iter().filter_map(|step| step.shot).collect();
    assert_eq!(
        words,
        [
            "tab",
            "new-tab",
            "minimize",
            "maximize",
            "close-window",
            "back",
            "forward",
            "reload",
            "site",
            "address",
            "star",
            "menu-button",
            "menu",
            "page",
            "panel"
        ]
    );
    // Every control that Tab stops at is in it once, before the keyboard comes round.
    let stops: Vec<Focus> = steps
        .iter()
        .filter(|step| {
            step.shot.is_some() && !matches!(step.expect, Focus::Heading | Focus::Menu(_))
        })
        .map(|step| step.expect)
        .collect();
    let state = crate::access::State {
        window_buttons: Some(false),
        tabs: vec!["Page".to_owned()],
        can_go_back: true,
        can_go_forward: true,
        can_reload: true,
        star: crate::access::Star {
            available: true,
            kept: false,
        },
        ..crate::access::State::default()
    };
    let mut order = Focus::order(&state);
    assert_eq!(stops, order);
    order.sort_by_key(|focus| format!("{focus:?}"));
    order.dedup();
    assert_eq!(order.len(), stops.len());
}

#[test]
fn a_key_that_does_not_move_the_keyboard_to_the_right_control_fails() {
    let mut script = script();
    let mut redraws = to_the_tour(&mut script);
    let both = page(TWO, "Page two 0.7", true, 7, 20);
    let first = tour()[0];
    assert_eq!(
        script.poll(&both, 1, redraws, Focus::Page),
        Some(Action::Key(first.key))
    );
    redraws += 1;
    // Tab was pressed, and the keyboard is still on the page.
    match script.poll(&both, 1, redraws, Focus::Page) {
        Some(Action::Finish(Err(message))) => {
            assert!(message.contains("Tab"), "{message}");
            assert!(message.contains("the tab"), "{message}");
            assert!(message.contains("the page"), "{message}");
        },
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[test]
fn without_a_screenshot_the_tour_still_checks_the_keys() {
    let mut script = Script::check(ONE.to_string(), TWO.to_string(), None, false);
    let mut redraws = to_the_tour(&mut script);
    let both = page(TWO, "Page two 0.7", true, 7, 20);
    let mut focus = Focus::Page;
    for step in tour() {
        assert_eq!(
            script.poll(&both, 1, redraws, focus),
            Some(Action::Key(step.key))
        );
        focus = step.expect;
        // No picture to wait for: the next step comes at once.
        assert_eq!(script.poll(&both, 1, redraws, focus), None);
        redraws += 1;
    }
    // The tour is over; the ring is looked at, and then the first thing an assistive tool does
    // to the address field is next.
    let (both, focus) = through_the_ring(&mut script, &both, redraws);
    let mut next = script.poll(&both, 1, redraws, focus);
    if next.is_none() {
        next = script.poll(&both, 1, redraws, focus);
    }
    assert_eq!(next, Some(edits(TWO).remove(0).ask));
}

#[test]
fn three_pages_in_the_history_are_needed_for_the_tour() {
    let mut script = script();
    let first = page(ONE, "Page one", true, 1, 3);
    assert!(ask(&mut script, &first, 1, 1).is_some());
    script.stage = Stage::BackAgain { changes: 3 };
    let mut only_back = page(TWO, "Page two", true, 5, 9);
    only_back.can_go_forward = false;
    match ask(&mut script, &only_back, 1, 2) {
        Some(Action::Finish(Err(message))) => {
            assert!(message.contains("Back and Forward"), "{message}")
        },
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[test]
fn a_page_that_is_still_loading_is_waited_for() {
    let mut script = script();
    let loading = page(ONE, "Page one", false, 0, 2);
    assert_eq!(ask(&mut script, &loading, 1, 0), None);
}

/// Issue #2119: on Boa the first page has to have compiled and run a module.
#[test]
fn a_first_page_that_compiled_no_module_fails() {
    let first_load = |title: &str| {
        let mut script = script();
        script.wasm = true;
        ask(&mut script, &page(ONE, title, true, 1, 3), 1, 1)
    };
    assert_eq!(first_load("Page one 0.1"), None);
    assert_eq!(
        first_load("Page one 0.1, WebAssembly ran"),
        Some(Action::TypeAddress(TWO.to_string()))
    );
    match first_load("Page one 0.1, no WebAssembly: RangeError: no compiler") {
        Some(Action::Finish(Err(message))) => assert!(message.contains("no compiler"), "{message}"),
        other => panic!("expected a failure, got {other:?}"),
    }
}

/// Only the build on Boa has a module to compile; SpiderMonkey's first page is the file as it is.
#[test]
fn only_the_first_page_on_boa_compiles_a_module() {
    assert_eq!(page_one(false), PAGE_ONE);
    let boa = page_one(true);
    assert!(boa.starts_with(PAGE_ONE));
    assert!(boa.contains("new WebAssembly.Module(bytes)"));
    assert!(boa.contains(WASM_RAN));
}

/// A release on Boa has `WebAssembly` only under the lockdown (issues #2119 and #2131).
#[test]
fn a_release_compiles_a_module_only_under_the_lockdown() {
    assert!(compiles_wasm(true, false, false));
    assert!(compiles_wasm(true, false, true));
    assert!(!compiles_wasm(true, true, false));
    assert!(compiles_wasm(true, true, true));
    assert!(!compiles_wasm(false, false, true));
}

#[test]
fn a_reload_that_changes_nothing_fails() {
    let mut script = script();
    script.stage = Stage::Reload {
        loads: 4,
        title: Some("Page two 0.4".to_string()),
    };
    let same = page(TWO, "Page two 0.4", true, 5, 14);
    match ask(&mut script, &same, 1, 5) {
        Some(Action::Finish(Err(message))) => assert!(message.contains("title did not change")),
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[test]
fn a_crash_ends_the_script() {
    let mut script = script();
    let mut crashed = page(ONE, "Page one", true, 1, 3);
    crashed.crashed = Some("out of memory".to_string());
    match ask(&mut script, &crashed, 1, 1) {
        Some(Action::Finish(Err(message))) => assert!(message.contains("out of memory")),
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[test]
fn the_picture_after_a_notification_waits_until_one_is_shown() {
    let mut script = Script::screenshot_only(PathBuf::from("a.png")).after_notification();
    let any = page(
        "http://127.0.0.1:8731/n.html",
        "Notification page",
        true,
        1,
        3,
    );
    // The page has loaded and has been drawn for long enough, but shows nothing yet.
    for redraws in [4, 14, 40] {
        assert_eq!(ask(&mut script, &any, 1, redraws), None);
        assert_eq!(script.waiting_for(), "a notification to be shown");
    }
    // The notification appears: the picture follows once the window has been drawn with it.
    script.see_notification(true);
    assert_eq!(ask(&mut script, &any, 1, 41), None);
    assert_eq!(ask(&mut script, &any, 1, 50), None);
    assert_eq!(
        ask(&mut script, &any, 1, 51),
        Some(Action::Screenshot(PathBuf::from("a.png")))
    );
    // A notification that was closed again in the meantime has been seen all the same.
    script.see_notification(false);
    assert!(script.notification_shown);
}

#[test]
fn screenshot_only_takes_the_first_page_as_it_is() {
    let mut script = Script::screenshot_only(PathBuf::from("a.png"));
    let any = page("https://example.org/", "Example", true, 1, 3);
    assert_eq!(ask(&mut script, &any, 1, 4), None);
    assert_eq!(ask(&mut script, &any, 1, 13), None);
    assert_eq!(
        ask(&mut script, &any, 1, 14),
        Some(Action::Screenshot(PathBuf::from("a.png")))
    );
    assert_eq!(
        script.screenshot_taken(Ok("saved".to_string())),
        Some(Action::Finish(Ok(())))
    );
}

const BLANK_PAGE: &str = "about:blank";

fn blank() -> PageState {
    page(BLANK_PAGE, "", true, 1, 3)
}

fn blank_request() -> Vec<String> {
    vec![BLANK_PAGE.to_string()]
}
fn observe_nothing_shown(script: &mut Script, requested: &[String]) {
    script.observe(Observed {
        requested,
        shown: None,
        tree_updates: 0,
        tree_asked: false,
        tree: None,
    });
}

fn observe(script: &mut Script, requested: &[String], shown: StartPage) {
    script.observe(Observed {
        requested,
        shown: Some(shown),
        tree_updates: 0,
        tree_asked: false,
        tree: None,
    });
}

#[test]
fn the_start_page_check_passes_when_the_engine_is_asked_for_nothing() {
    let mut script = Script::start_pages(Some(PathBuf::from("shot.png")));
    let asked = blank_request();

    // The window is still being drawn.
    observe(&mut script, &asked, StartPage::Welcome);
    assert_eq!(script.poll(&blank(), 1, 3, Focus::Page), None);

    // Tab, three times, each time to the next stop; the last of them is Continue.
    let tab = Some(Action::Key(press(Key::Tab)));
    observe(&mut script, &asked, StartPage::Welcome);
    assert_eq!(script.poll(&blank(), 1, SETTLE_REDRAWS, Focus::Page), tab);
    // The key has not moved the keyboard yet: the script waits.
    assert_eq!(script.poll(&blank(), 1, 11, Focus::Page), None);
    assert_eq!(script.poll(&blank(), 1, 11, Focus::Stop(0)), tab);
    assert_eq!(script.poll(&blank(), 1, 11, Focus::Stop(0)), None);
    assert_eq!(script.poll(&blank(), 1, 11, Focus::Stop(1)), tab);
    observe(&mut script, &asked, StartPage::Welcome);
    assert_eq!(
        script.poll(&blank(), 1, 11, Focus::Stop(2)),
        Some(Action::Key(press(Key::Space)))
    );

    // Continue has not shown the new tab page yet.
    observe(&mut script, &asked, StartPage::Welcome);
    assert_eq!(script.poll(&blank(), 1, 12, Focus::Address), None);

    observe(&mut script, &asked, StartPage::NewTab);
    assert_eq!(script.poll(&blank(), 1, 13, Focus::Address), None);
    observe(&mut script, &asked, StartPage::NewTab);
    assert_eq!(
        script.poll(&blank(), 1, 13 + SETTLE_REDRAWS, Focus::Address),
        Some(Action::TypeAddress("about:report".to_string()))
    );

    // The report page is not there yet, and then it is, with the keyboard on its first stop.
    let mut report = ReportPage::new(Facts::browser("1.4.2", "windows-x86_64"));
    script.see_report(None);
    observe_nothing_shown(&mut script, &asked);
    assert_eq!(script.poll(&blank(), 1, 30, Focus::Address), None);
    script.see_report(Some(report.screen()));
    assert_eq!(
        script.poll(&blank(), 1, 31, Focus::Stop(0)),
        Some(Action::Key(press(Key::Down)))
    );
    // Nothing is chosen yet: the script waits for the choice.
    assert_eq!(script.poll(&blank(), 1, 32, Focus::Stop(0)), None);
    report.step_problem(1);
    script.see_report(Some(report.screen()));
    assert_eq!(
        script.poll(&blank(), 1, 33, Focus::Stop(0)),
        Some(Action::Key(press(Key::Tab)))
    );
    assert_eq!(script.poll(&blank(), 1, 34, Focus::Stop(0)), None);
    assert_eq!(
        script.poll(&blank(), 1, 35, Focus::Stop(1)),
        Some(Action::ReportDescribe(REPORT_DESCRIPTION.to_string()))
    );
    assert_eq!(script.poll(&blank(), 1, 36, Focus::Stop(1)), None);
    report.describe(REPORT_DESCRIPTION);
    script.see_report(Some(report.screen()));
    assert_eq!(
        script.poll(&blank(), 1, 37, Focus::Stop(1)),
        Some(Action::Key(press(Key::Tab)))
    );
    // Tab, Tab: the report's text, then "Copy the report", which Space presses.
    assert_eq!(
        script.poll(&blank(), 1, 38, Focus::Stop(2)),
        Some(Action::Key(press(Key::Tab)))
    );
    assert_eq!(
        script.poll(&blank(), 1, 39, Focus::Stop(3)),
        Some(Action::Key(press(Key::Space)))
    );
    assert_eq!(script.poll(&blank(), 1, 40, Focus::Stop(3)), None);
    let copy = report
        .screen()
        .stops
        .iter()
        .position(|stop| *stop == ReportStop::Copy)
        .unwrap();
    report.press(copy);
    script.see_report(Some(report.screen()));
    assert_eq!(
        script.poll(&blank(), 1, 41, Focus::Stop(3)),
        Some(Action::Back)
    );

    // Back leaves it, and the new tab page is there with the keyboard in the address field.
    script.see_report(Some(report.screen()));
    assert_eq!(script.poll(&blank(), 1, 42, Focus::Stop(3)), None);
    script.see_report(None);
    observe(&mut script, &asked, StartPage::NewTab);
    assert_eq!(script.poll(&blank(), 1, 43, Focus::Address), None);
    observe(&mut script, &asked, StartPage::NewTab);
    assert_eq!(
        script.poll(&blank(), 1, 43 + SETTLE_REDRAWS, Focus::Address),
        Some(Action::Screenshot(PathBuf::from("shot.png")))
    );
    assert_eq!(
        script.screenshot_taken(Ok("saved".to_string())),
        Some(Action::Finish(Ok(())))
    );
    assert_eq!(script.report().len(), 5);
}

#[test]
fn the_start_page_check_fails_when_the_engine_is_asked_for_an_address() {
    // The opening of the welcome page loads an address (a request to the internet).
    let mut script = Script::start_pages(None);
    let asked = vec![
        BLANK_PAGE.to_string(),
        "http://127.0.0.1:18093/".to_string(),
    ];
    observe(&mut script, &asked, StartPage::Welcome);
    match script.poll(&blank(), 1, 0, Focus::Page) {
        Some(Action::Finish(Err(message))) => {
            assert!(message.contains("http://127.0.0.1:18093/"), "{message}")
        },
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[test]
fn the_start_page_check_fails_when_the_new_tab_page_asks_for_an_address() {
    // Continue passes, and then the new tab page is opened with a load.
    let mut script = Script::start_pages(None);
    let asked = blank_request();
    observe(&mut script, &asked, StartPage::Welcome);
    script.poll(&blank(), 1, SETTLE_REDRAWS, Focus::Page);
    for stop in 0..3 {
        script.poll(&blank(), 1, 11, Focus::Stop(stop));
    }
    let asked = vec![BLANK_PAGE.to_string(), "https://example.org/".to_string()];
    observe(&mut script, &asked, StartPage::NewTab);
    assert!(matches!(
        script.poll(&blank(), 1, 12, Focus::Address),
        Some(Action::Finish(Err(_)))
    ));
}

#[test]
fn the_start_page_check_fails_when_the_engine_reports_another_address() {
    let mut script = Script::start_pages(None);
    let asked = blank_request();
    observe(&mut script, &asked, StartPage::Welcome);
    let elsewhere = page("https://example.org/", "Example", true, 1, 3);
    match script.poll(&elsewhere, 1, 0, Focus::Page) {
        Some(Action::Finish(Err(message))) => {
            assert!(message.contains("https://example.org/"), "{message}")
        },
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[test]
fn the_start_page_check_keeps_watching_while_it_waits_for_the_screenshot() {
    let mut script = Script::start_pages(None);
    script.stage = Stage::Settle { redraws: 20 };
    let asked = vec!["http://example.org/".to_string()];
    observe(&mut script, &asked, StartPage::NewTab);
    assert!(matches!(
        script.poll(&blank(), 1, 21, Focus::Page),
        Some(Action::Finish(Err(_)))
    ));
}

#[test]
fn the_other_scripts_may_load_any_address() {
    let mut script = Script::screenshot_only(PathBuf::from("a.png"));
    let asked = vec!["https://example.org/".to_string()];
    script.observe(Observed {
        requested: &asked,
        shown: None,
        tree_updates: 0,
        tree_asked: false,
        tree: None,
    });
    let any = page("https://example.org/", "Example", true, 1, 3);
    assert_eq!(script.poll(&any, 1, 4, Focus::Page), None);
}

#[test]
fn the_screenshot_waits_for_a_first_picture_of_the_page() {
    let mut script = Script::screenshot_only(PathBuf::from("a.png"));
    let any = page("https://example.org/", "Example", true, 1, 3);
    assert_eq!(ask(&mut script, &any, 0, 0), None);
    assert_eq!(ask(&mut script, &any, 0, 99), None);
    assert_eq!(
        ask(&mut script, &any, 1, 99),
        Some(Action::Screenshot(PathBuf::from("a.png")))
    );
}

#[test]
fn the_screenshot_waits_for_the_window_to_read_the_engines_page_for_a_failed_load() {
    let mut script = Script::screenshot_only(PathBuf::from("a.png"));
    let mut failed = page("http://127.0.0.1:25/", "Error loading page", true, 1, 3);
    assert_eq!(ask(&mut script, &failed, 1, 4), None);
    assert_eq!(ask(&mut script, &failed, 1, 99), None);
    failed.failure = Some(crate::page::LoadFailure {
        kind: crate::page::LoadFailureKind::Error,
        reason: "Request attempted on bad port".to_owned(),
        address: "http://127.0.0.1:25/".to_owned(),
    });
    assert_eq!(ask(&mut script, &failed, 1, 100), None);
    assert_eq!(
        ask(&mut script, &failed, 1, 110),
        Some(Action::Screenshot(PathBuf::from("a.png")))
    );
}

#[test]
fn each_step_of_the_check_has_a_name_of_its_own_and_the_end_has_none() {
    let mut script = script();
    assert_eq!(
        script.step().as_deref(),
        Some("waiting for the first page to load")
    );
    let redraws = to_the_tour(&mut script);
    let first = "waiting for the keyboard to move through the controls (number 1)";
    assert_eq!(script.step().as_deref(), Some(first));
    // The first key of the tour is pressed, the keyboard moves, and its picture is taken.
    let both = page(TWO, "Page two 0.7", true, 7, 20);
    assert!(ask(&mut script, &both, 1, redraws).is_some());
    let expect = tour()[0].expect;
    assert!(matches!(
        script.poll(&both, 1, redraws + SETTLE_REDRAWS, expect),
        Some(Action::Screenshot(_))
    ));
    assert_eq!(
        script.step().as_deref(),
        Some("waiting for a screenshot (number 1)")
    );
    assert_eq!(script.screenshot_taken(Ok("taken".to_owned())), None);
    assert_eq!(
        script.step().as_deref(),
        Some("waiting for the keyboard to move through the controls (number 2)")
    );
    script.fail("stop");
    assert_eq!(script.step(), None);
}

#[test]
fn a_screenshot_that_could_not_be_saved_ends_the_script() {
    let mut script = Script::screenshot_only(PathBuf::from("a.png"));
    assert_eq!(
        script.screenshot_taken(Err("no room".to_string())),
        Some(Action::Finish(Err("no room".to_string())))
    );
}
