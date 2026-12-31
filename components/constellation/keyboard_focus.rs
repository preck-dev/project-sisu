// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Who may move the keyboard into a frame (`docs/design/third-party.md`). The constellation asks
//! this of what it knows itself: its tree of pages, their origins and the person's input.
//! <https://html.spec.whatwg.org/multipage/#allow-focus-steps>

use servo_base::id::PipelineId;

use crate::ancestors::pages_above;

/// Whether the page `sender` may move the keyboard to the page `target`, which may be itself.
/// `holder` is the page that has the keyboard in `target`'s web view.
///
/// A frame of another site than the page of its tab gets it only after the person has used that
/// frame, or when it is handed over: by the page (or a frame of its site with nothing of another
/// site above it), or by the frame that has the keyboard, to a frame around or inside it. A site
/// that has the keyboard already keeps it among its own frames, and a frame takes it back from a
/// frame inside it.
pub(crate) fn may_move_keyboard<Site: PartialEq>(
    sender: PipelineId,
    target: PipelineId,
    holder: Option<PipelineId>,
    parent_of: impl Fn(PipelineId) -> Option<PipelineId>,
    site_of: impl Fn(PipelineId) -> Option<Site>,
    used_by_person: impl Fn(PipelineId) -> bool,
) -> bool {
    let above_target = pages_above(target, &parent_of);
    let page = above_target.last().copied().unwrap_or(target);
    let same_site = |first: PipelineId, second: PipelineId| {
        first == second || site_of(first).is_some_and(|site| Some(site) == site_of(second))
    };
    let of_the_page = |asked: PipelineId| same_site(asked, page);

    // Not a frame of another site, or one that the person has used.
    if of_the_page(target) || used_by_person(target) {
        return true;
    }
    // Its site has the keyboard already.
    if holder.is_some_and(|holder| same_site(target, holder)) {
        return true;
    }
    // It takes it back from a frame inside it.
    if sender == target &&
        holder.is_some_and(|holder| pages_above(holder, &parent_of).contains(&target))
    {
        return true;
    }
    // The page hands it over. Not a frame of its site inside a frame of another: whoever made
    // that one chose what it holds.
    let above_sender = pages_above(sender, &parent_of);
    if of_the_page(sender) && above_sender.iter().copied().all(of_the_page) {
        return true;
    }
    // The frame that has the keyboard hands it on, or back.
    holder == Some(sender) && (above_target.contains(&sender) || above_sender.contains(&target))
}

/// [`may_move_keyboard`] for a message in which `sender` names another page. With `moves_on`
/// (the Tab key) `target` then moves the keyboard further in its own name, so `sender` must be
/// one that can have it itself.
pub(crate) fn may_ask_for_a_move(
    sender: PipelineId,
    target: PipelineId,
    moves_on: bool,
    may: impl Fn(PipelineId, PipelineId) -> bool,
) -> bool {
    may(sender, target) && (!moves_on || may(sender, sender))
}

#[cfg(test)]
mod tests {
    use servo_base::id::{Index, PipelineNamespaceId};

    use super::*;

    fn page(index: u32) -> PipelineId {
        PipelineId {
            namespace_id: PipelineNamespaceId(1),
            index: Index::new(index).expect("an index"),
        }
    }

    /// Page 1 of site `a` has the frames 2 (`b`), 3 (`c`), 4 (`a`) and 8 (`b`). Frame 2 has the
    /// frames 5 (`d`) and 6 (`a`), and 5 has 7 (`b`).
    fn parent_of(asked: PipelineId) -> Option<PipelineId> {
        [(2, 1), (3, 1), (4, 1), (8, 1), (5, 2), (6, 2), (7, 5)]
            .into_iter()
            .find(|(frame, _)| page(*frame) == asked)
            .map(|(_, parent)| page(parent))
    }

    fn site_of(asked: PipelineId) -> Option<char> {
        [
            (1, 'a'),
            (2, 'b'),
            (3, 'c'),
            (4, 'a'),
            (5, 'd'),
            (6, 'a'),
            (7, 'b'),
            (8, 'b'),
        ]
        .into_iter()
        .find(|(index, _)| page(*index) == asked)
        .map(|(_, site)| site)
    }

    fn may(sender: u32, target: u32, holder: u32, used: &[u32]) -> bool {
        may_move_keyboard(
            page(sender),
            page(target),
            Some(page(holder)),
            parent_of,
            site_of,
            |asked| used.iter().any(|index| page(*index) == asked),
        )
    }

    #[test]
    fn a_frame_of_another_site_does_not_take_the_keyboard() {
        assert!(!may(2, 2, 1, &[]));
        assert!(!may(3, 3, 2, &[]));
        // Nor gives it to another, of its own site or inside it.
        assert!(!may(2, 8, 1, &[]));
        assert!(!may(2, 5, 1, &[]));
    }

    #[test]
    fn a_frame_of_the_pages_site_and_the_page_itself_get_it() {
        for target in [1, 4, 6] {
            assert!(may(target, target, 3, &[]));
            assert!(may(2, target, 3, &[]));
        }
    }

    #[test]
    fn a_frame_that_the_person_has_used_gets_it() {
        assert!(may(2, 2, 1, &[2]));
        assert!(!may(3, 3, 1, &[2]));
    }

    #[test]
    fn a_site_that_has_the_keyboard_keeps_it() {
        assert!(may(2, 2, 2, &[]));
        assert!(may(8, 8, 2, &[]));
        assert!(may(7, 7, 2, &[]));
        assert!(!may(3, 3, 2, &[]));
    }

    #[test]
    fn the_page_hands_it_over() {
        for target in [2, 3, 5, 7] {
            assert!(may(1, target, 1, &[]));
            assert!(may(4, target, 3, &[]));
        }
        // A frame of the page's site inside a frame of another is not the page.
        assert!(!may(6, 2, 1, &[]));
        assert!(!may(6, 3, 1, &[]));
    }

    #[test]
    fn the_frame_that_has_the_keyboard_hands_it_on_around_and_inside() {
        assert!(may(2, 5, 2, &[]));
        assert!(may(5, 2, 5, &[]));
        // Not beside it.
        assert!(!may(2, 3, 2, &[]));
        assert!(!may(5, 3, 5, &[]));
    }

    #[test]
    fn a_frame_takes_it_back_from_a_frame_inside_it() {
        assert!(may(2, 2, 5, &[]));
        assert!(may(2, 2, 7, &[]));
        // Only for itself, and not one beside the frame that has it.
        assert!(!may(3, 2, 5, &[]));
        assert!(!may(3, 3, 5, &[]));
    }

    #[test]
    fn a_frame_does_not_send_the_tab_key_on_from_the_page() {
        let ask = |sender, target, moves_on, holder| {
            may_ask_for_a_move(page(sender), page(target), moves_on, |sender, target| {
                may_move_keyboard(
                    sender,
                    target,
                    Some(page(holder)),
                    parent_of,
                    site_of,
                    |_| false,
                )
            })
        };
        // It may give the keyboard to the page, but not have the page pass it on.
        assert!(ask(3, 1, false, 2));
        assert!(!ask(3, 1, true, 2));
        // The frame that has it sends the Tab key to the page.
        assert!(ask(2, 1, true, 2));
        assert!(ask(1, 2, true, 1));
    }

    #[test]
    fn a_page_of_no_site_is_of_no_frames_site() {
        let none = |_| None::<char>;
        let may = |sender, target| {
            may_move_keyboard(
                page(sender),
                page(target),
                Some(page(3)),
                parent_of,
                none,
                |_| false,
            )
        };
        assert!(may(2, 1));
        assert!(may(1, 2));
        assert!(!may(2, 2));
        assert!(may(3, 3));
    }
}
