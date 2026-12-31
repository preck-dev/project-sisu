// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The pages above a page (`docs/design/process-broker.md`, checks 15 and 17): which pages a
//! content process may name by their pipeline, which list of the origins above a page is kept, and
//! what is told of a page. The judgements are apart from the constellation so that they can be
//! tested without one.

use rustc_hash::FxHashSet;
use servo_base::id::PipelineId;
use servo_url::{ImmutableOrigin, MutableOrigin, OriginSnapshot};

/// What a page's script thread says of its document: its origin and its internal ancestor origin
/// objects list, the nearest page first.
pub(crate) type OriginDetails = (OriginSnapshot, Vec<ImmutableOrigin>);

/// The pages above `page`, the nearest first. Each page is looked at once.
pub(crate) fn pages_above(
    page: PipelineId,
    parent_of: impl Fn(PipelineId) -> Option<PipelineId>,
) -> Vec<PipelineId> {
    let mut seen = FxHashSet::default();
    seen.insert(page);
    std::iter::successors(parent_of(page), |above| parent_of(*above))
        .take_while(|above| seen.insert(*above))
        .collect()
}

/// Whether a click or key press on the page `clicked` counts for the page `asker`: itself, a
/// page above the clicked one, or a page below it of the same origin. A frame of another site
/// gets nothing from a click on the page around it.
/// <https://html.spec.whatwg.org/multipage/#activation-notification>
pub(crate) fn click_reaches(
    clicked: PipelineId,
    asker: PipelineId,
    parent_of: impl Fn(PipelineId) -> Option<PipelineId>,
    same_origin: impl FnOnce() -> bool,
) -> bool {
    clicked == asker ||
        pages_above(clicked, &parent_of).contains(&asker) ||
        (pages_above(asker, &parent_of).contains(&clicked) && same_origin())
}

/// Whether the list of the origins above that a page says is one of the pages above it, whose
/// recorded origins `above` holds, the nearest first: no longer than those pages, and each entry
/// opaque or the origin of the page at its place. A shorter list, or an opaque entry, only hides.
pub(crate) fn list_fits(said: &[ImmutableOrigin], above: &[Option<ImmutableOrigin>]) -> bool {
    said.len() <= above.len() &&
        said.iter().zip(above).all(|(said, recorded)| {
            matches!(said, ImmutableOrigin::Opaque(_)) || recorded.as_ref() == Some(said)
        })
}

/// What is told of a page: `page` is `None` for a page that the constellation does not know, and
/// `Some(None)` for one that has said nothing. Such a page has an opaque origin: no answer would
/// read as "no page is above".
pub(crate) fn details_to_tell(page: Option<Option<&OriginDetails>>) -> Option<OriginDetails> {
    page.map(|said| {
        said.cloned().unwrap_or_else(|| {
            let unknown = MutableOrigin::new(ImmutableOrigin::new_opaque());
            (unknown.snapshot(), Vec::new())
        })
    })
}

/// Whether `asked` is one of `held`, the pages of a process, or a page above one of them.
/// `parent_of` gives the page that a page is a frame of, whether that page is shown or was left.
///
/// Each page is looked at once. A process numbers the frames that it makes, so what it says of
/// them must not be able to lead this round in a circle.
#[cfg(any(feature = "multiprocess", test))]
pub(crate) fn is_held_or_above(
    asked: PipelineId,
    held: impl IntoIterator<Item = PipelineId>,
    parent_of: impl Fn(PipelineId) -> Option<PipelineId>,
) -> bool {
    let mut seen = FxHashSet::default();
    for page in held {
        let mut next = Some(page);
        while let Some(page) = next {
            if page == asked {
                return true;
            }
            if !seen.insert(page) {
                break;
            }
            next = parent_of(page);
        }
    }
    false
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

    /// Page 1 is at the top, with the frames 2 and 3. Page 4 is a frame of 2, and 5 of 4. Page 6
    /// is a window of its own, which page 1 opened.
    fn parent_of(asked: PipelineId) -> Option<PipelineId> {
        [(2, 1), (3, 1), (4, 2), (5, 4)]
            .into_iter()
            .find(|(frame, _)| page(*frame) == asked)
            .map(|(_, parent)| page(parent))
    }

    fn may_ask(held: &[u32]) -> Vec<u32> {
        (1..=6)
            .filter(|asked| {
                is_held_or_above(page(*asked), held.iter().copied().map(page), parent_of)
            })
            .collect()
    }

    #[test]
    fn check_17_a_process_asks_the_origin_of_its_pages_and_of_every_page_above_them() {
        // The deepest frame: its parent, and the pages above that one; not the frame beside them.
        assert_eq!(may_ask(&[5]), [1, 2, 4, 5]);
        // Not the frames below its page.
        assert_eq!(may_ask(&[2]), [1, 2]);
        assert_eq!(may_ask(&[3]), [1, 3]);
        // The top page: neither its frames nor the window that it opened.
        assert_eq!(may_ask(&[1]), [1]);
        assert_eq!(may_ask(&[6]), [6]);
    }

    #[test]
    fn check_17_each_page_of_the_process_counts() {
        assert_eq!(may_ask(&[6, 3, 4]), [1, 2, 3, 4, 6]);
        assert_eq!(may_ask(&[4, 6, 3]), [1, 2, 3, 4, 6]);
        assert_eq!(may_ask(&[]), [0; 0]);
    }

    #[test]
    fn check_17_pages_that_lead_round_in_a_circle_end() {
        let round = |asked: PipelineId| Some(if asked == page(1) { page(2) } else { page(1) });
        assert!(is_held_or_above(page(2), [page(1)], round));
        assert!(!is_held_or_above(page(3), [page(1)], round));
    }

    #[test]
    fn check_15_the_pages_above_a_page_are_the_nearest_first() {
        assert_eq!(pages_above(page(5), parent_of), [page(4), page(2), page(1)]);
        assert!(pages_above(page(1), parent_of).is_empty());
        let round = |asked: PipelineId| Some(if asked == page(1) { page(2) } else { page(1) });
        assert_eq!(pages_above(page(1), round), [page(2)]);
    }

    fn origin(host: &str) -> ImmutableOrigin {
        servo_url::ServoUrl::parse(&format!("https://{host}.example/"))
            .expect("an address")
            .origin()
    }

    #[test]
    fn check_15_a_list_of_the_origins_above_is_kept_as_far_as_it_is_of_the_pages_above() {
        let [a, b, c] = ["a", "b", "c"].map(origin);
        let opaque = ImmutableOrigin::new_opaque;
        // The page above is of `a`, the one above that has said nothing, and the top one of `b`.
        let above = [Some(a.clone()), None, Some(b.clone())];
        let fits = |said: &[&ImmutableOrigin]| {
            list_fits(&said.iter().copied().cloned().collect::<Vec<_>>(), &above)
        };

        assert!(fits(&[&a, &opaque(), &b]));
        assert!(fits(&[&opaque(), &opaque(), &opaque()]));
        assert!(fits(&[&a]));
        assert!(fits(&[]));
        // Longer than the pages above.
        assert!(!fits(&[&a, &opaque(), &b, &opaque()]));
        assert!(!list_fits(std::slice::from_ref(&a), &[]));
        // Not the origin of the page at that place, also when another page above has it.
        assert!(!fits(&[&c]));
        assert!(!fits(&[&b]));
        assert!(!fits(&[&a, &b]));
    }

    #[test]
    fn check_15_a_page_that_has_said_nothing_is_told_of_as_one_of_an_opaque_origin() {
        let said = (
            MutableOrigin::new(origin("a")).snapshot(),
            vec![origin("b")],
        );
        let told = details_to_tell(Some(Some(&said))).expect("a page");
        assert_eq!(told.0.immutable(), &origin("a"));
        assert_eq!(told.1, [origin("b")]);

        let told = details_to_tell(Some(None)).expect("a known page");
        assert!(matches!(told.0.immutable(), ImmutableOrigin::Opaque(_)));
        assert!(told.1.is_empty());

        assert!(details_to_tell(None).is_none());
    }

    #[test]
    fn a_click_counts_for_the_page_those_above_and_those_below_of_its_origin() {
        let reaches =
            |clicked, asker, same| click_reaches(page(clicked), page(asker), parent_of, || same);
        assert!(reaches(2, 2, false));
        assert!(reaches(4, 2, false));
        assert!(reaches(4, 1, false));
        assert!(reaches(1, 4, true));
        assert!(!reaches(1, 2, false));
        assert!(!reaches(2, 3, true));
    }
}
