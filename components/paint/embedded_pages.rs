// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which page embeds which, in the display lists that WebRender holds for a window.
//!
//! Building a scene goes from a page's list to the lists of the pages that it embeds. It ends, and
//! builds each page at most once, if no page has two embedders and there is no circle. The first
//! process's gate lets a list embed only the frames of its page (`docs/design/process-broker.md`,
//! check 18), but it does not see which lists are still here. So this looks at those.
//!
//! For the same reason this adds up how deep the pages go that are embedded in each other. The gate
//! holds one list to [`MOST_NESTED`](paint_api::display_list::MOST_NESTED), and says how deep it
//! is; here the limit is for all of them together. The clips around a page add to the work of
//! building its part of the scene, and that has a bound here too
//! ([`MOST_SCENE_WORK`](paint_api::scene_work::MOST_SCENE_WORK)).
//!
//! WebRender builds all the pages that are in each other as one scene, and all of them again when
//! one of them has a new list. So their work together has a bound as well ([`MOST_WINDOW_WORK`]).
//! What does not fit is left out, but never the page that all the others are in.
//!
//! Who gives way does not depend on who came first. Each page hands out the room that it has among
//! its frames, and a frame counts with everything inside it. What a frame does not need goes to
//! the others, and only a frame that is over its share has to give something up ([`Window`]).

use log::debug;
use paint_api::display_list::{DisplayListDepth, Nesting};
use paint_api::scene_work::MOST_WINDOW_WORK;
use rustc_hash::FxHashMap;
use webrender_api::PipelineId;

#[derive(Default)]
pub(crate) struct EmbeddedPages {
    /// For each embedded page, the page whose list embeds it. There is one, and no circle:
    /// [`Self::install`] keeps it so.
    embedder: FxHashMap<PipelineId, PipelineId>,
    /// How deep the list of each page is that WebRender holds.
    depths: FxHashMap<PipelineId, DisplayListDepth>,
}

impl EmbeddedPages {
    /// A new list for `page`, in the place of its old one, embeds the pages that are the keys of
    /// `embedded`, and is as deep as `depth` says.
    ///
    /// An error, with nothing changed, if WebRender may not have the list: the list of another
    /// page embeds one of them, or one of them is `page` or a page that `page` is embedded in, or
    /// the list is too deep or too large for its place, or it is over its share of the window.
    ///
    /// Otherwise the pages that have to go: those in it, at any depth, whose lists are too deep or
    /// too large now, and those anywhere in the window that are over their share now. They are
    /// forgotten here, and WebRender may not keep their lists. So a page in a frame cannot keep
    /// the page around it from being painted, nor one beside it that keeps to its share.
    pub(crate) fn install<T>(
        &mut self,
        page: PipelineId,
        embedded: &FxHashMap<PipelineId, T>,
        depth: DisplayListDepth,
    ) -> Result<Vec<PipelineId>, &'static str> {
        if embedded.keys().any(|named| {
            self.embedder
                .get(named)
                .is_some_and(|embedder| *embedder != page)
        }) {
            return Err("embeds a page that another one embeds");
        }
        let mut around = Nesting::default();
        let mut outermost = page;
        let mut above = Some(page);
        while let Some(current) = above {
            outermost = current;
            if embedded.contains_key(&current) {
                return Err("embeds a page that it is in");
            }
            above = self.embedder.get(&current).copied();
            if let Some(embedder) = above {
                around = around.with(self.around(embedder, current));
            }
        }
        if around.with(depth.deepest).is_too_deep() {
            return Err("is too deep for the place that it is embedded in");
        }
        debug!(
            "Work for the clips around {page:?}: {}",
            depth.work_in(around)
        );
        if depth.is_too_large_in(around) {
            return Err("is too large for the place that it is embedded in");
        }
        let mut window = Window::new(outermost, |named| {
            if named == page {
                Some(&depth)
            } else {
                self.depths.get(&named)
            }
        });
        if !window.has_its_share(page) {
            return Err("is over its share of the window");
        }
        window.make_room();
        if let Some(all) = window.pages.first() {
            debug!("Work for the window of {outermost:?}: {}", all.whole);
        }
        self.remove(page);
        self.embedder
            .extend(embedded.keys().map(|named| (*named, page)));
        self.depths.insert(page, depth);
        let left_out = window.left_out();
        for page in &left_out {
            self.remove(*page);
        }
        Ok(left_out)
    }

    /// What is around the page `named` in the list of `embedder`.
    fn around(&self, embedder: PipelineId, named: PipelineId) -> Nesting {
        self.depths
            .get(&embedder)
            .and_then(|depth| depth.embedded.iter().find(|(page, _)| *page == named))
            .map(|(_, around)| *around)
            .unwrap_or_default()
    }

    /// Takes what is known of the list of `page` to `other`.
    pub(crate) fn move_page(&mut self, page: PipelineId, other: &mut Self) {
        other
            .embedder
            .extend(self.embedder.extract_if(|_, embedder| *embedder == page));
        if let Some(depth) = self.depths.remove(&page) {
            other.depths.insert(page, depth);
        }
    }

    /// WebRender holds no list for `page` any more, or an empty one.
    pub(crate) fn remove(&mut self, page: PipelineId) {
        self.embedder.retain(|_, embedder| *embedder != page);
        self.depths.remove(&page);
    }
}

/// The page that all the others are in, in [`Window::pages`].
const OUTERMOST: usize = 0;

/// A page of a [`Window`]. It names the others by their places in [`Window::pages`].
struct Page {
    id: PipelineId,
    embedder: Option<usize>,
    /// The work of its own list, with what the clips around it add.
    work: usize,
    /// That, and the work of everything inside it.
    whole: usize,
    /// The pages in its frames that are not left out, those with the least work first. Of two with
    /// the same work, the one that is painted first is first.
    frames: Vec<usize>,
    left_out: bool,
}

/// The pages that WebRender builds as one scene, to find out which of them have room in it.
///
/// The room of a page is for its own list first. What is left is handed out among its frames, to
/// each with everything inside it, so that a frame gains nothing by spreading its work over frames
/// of its own. Frames that need less than an equal part get what they need, and the others get
/// equal parts of the rest.
struct Window {
    /// In the order in which they are painted, so each page is behind the one that it is in.
    pages: Vec<Page>,
}

impl Window {
    /// `outermost` and all the pages in it whose lists `depth_of` knows. A page that is too deep or
    /// too large for its place is left out at once.
    fn new<'a>(
        outermost: PipelineId,
        depth_of: impl Fn(PipelineId) -> Option<&'a DisplayListDepth>,
    ) -> Self {
        let mut pages: Vec<Page> = Vec::new();
        let mut to_do = vec![(outermost, None, Nesting::default())];
        while let Some((id, embedder, around)) = to_do.pop() {
            let Some(depth) = depth_of(id) else {
                continue;
            };
            let index = pages.len();
            let left_out = embedder.is_some() &&
                (around.with(depth.deepest).is_too_deep() || depth.is_too_large_in(around));
            pages.push(Page {
                id,
                embedder,
                work: depth.whole_work_in(around),
                whole: 0,
                frames: Vec::new(),
                left_out,
            });
            if left_out {
                continue;
            }
            if let Some(embedder) = embedder {
                pages[embedder].frames.push(index);
            }
            // The last one is looked at next.
            for (named, within) in depth.embedded.iter().rev() {
                to_do.push((*named, Some(index), around.with(*within)));
            }
        }
        let mut window = Self { pages };
        for page in (0..window.pages.len()).rev() {
            window.add_up(page);
        }
        window
    }

    /// Add up the work inside `page`, when that of its frames is known.
    fn add_up(&mut self, page: usize) {
        let mut frames = std::mem::take(&mut self.pages[page].frames);
        frames.sort_by_key(|frame| (self.pages[*frame].whole, *frame));
        self.pages[page].whole = frames
            .iter()
            .map(|frame| self.pages[*frame].whole)
            .fold(self.pages[page].work, usize::saturating_add);
        self.pages[page].frames = frames;
    }

    /// The share of each frame of `page`, if that may have `room` with everything inside it. There
    /// is no limit if all of them have room.
    fn share(&self, page: usize, room: usize) -> usize {
        let page = &self.pages[page];
        let mut left = room.saturating_sub(page.work);
        for (index, frame) in page.frames.iter().enumerate() {
            let share = left / (page.frames.len() - index);
            let needed = self.pages[*frame].whole;
            if needed > share {
                return share;
            }
            left -= needed;
        }
        usize::MAX
    }

    /// Whether the list of the page `id` itself fits into its share. Then [`Self::make_room`] does
    /// not leave it out, because no share gets smaller when a page is left out.
    fn has_its_share(&self, id: PipelineId) -> bool {
        let page = self.pages.iter().position(|page| page.id == id);
        let mut path: Vec<usize> =
            std::iter::successors(page, |page| self.pages[*page].embedder).collect();
        path.reverse();
        let mut room = MOST_WINDOW_WORK;
        path.windows(2).all(|pair| {
            room = self.share(pair[0], room);
            self.pages[pair[1]].work <= room
        })
    }

    /// Leave out pages until all the others have room.
    fn make_room(&mut self) {
        while let Some(page) = self.next_to_give_way() {
            self.pages[page].left_out = true;
            let mut above = self.pages[page].embedder;
            if let Some(embedder) = above {
                self.pages[embedder].frames.retain(|frame| *frame != page);
            }
            while let Some(page) = above {
                self.add_up(page);
                above = self.pages[page].embedder;
            }
        }
    }

    /// The page to leave out next, if not all have room. On the way in, always through the frame
    /// with the most work, it is the first page whose own list is over its share.
    fn next_to_give_way(&self) -> Option<usize> {
        let mut page = OUTERMOST;
        let mut room = MOST_WINDOW_WORK;
        loop {
            let most = *self.pages.get(page)?.frames.last()?;
            room = self.share(page, room);
            if self.pages[most].whole <= room {
                return None;
            }
            if self.pages[most].work > room {
                return Some(most);
            }
            page = most;
        }
    }

    /// The pages that are left out, in the order in which they are painted.
    fn left_out(&self) -> Vec<PipelineId> {
        self.pages
            .iter()
            .filter(|page| page.left_out)
            .map(|page| page.id)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use paint_api::display_list::MOST_NESTED;
    use paint_api::scene_work::MOST_SCENE_WORK;

    use super::*;

    fn page(index: u32) -> PipelineId {
        PipelineId(1, index)
    }

    fn install(pages: &mut EmbeddedPages, of: u32, embedded: &[u32]) -> bool {
        let embedded = embedded.iter().map(|index| (page(*index), ())).collect();
        pages
            .install(page(of), &embedded, DisplayListDepth::default())
            .is_ok()
    }

    /// A list with `deepest` in each other, which embeds the page `named` with `around` around it.
    fn install_deep(
        pages: &mut EmbeddedPages,
        of: u32,
        deepest: Nesting,
        named: u32,
        around: Nesting,
    ) -> Result<Vec<PipelineId>, &'static str> {
        let embedded = [(page(named), ())].into_iter().collect();
        let depth = DisplayListDepth {
            deepest,
            embedded: vec![(page(named), around)],
            ..Default::default()
        };
        pages.install(page(of), &embedded, depth)
    }

    /// A list with so many `walks`, which embeds the page `named` in so many `clips`.
    fn install_large(
        pages: &mut EmbeddedPages,
        of: u32,
        walks: usize,
        named: u32,
        clips: usize,
    ) -> Result<Vec<PipelineId>, &'static str> {
        let embedded = [(page(named), ())].into_iter().collect();
        let around = Nesting {
            clips,
            ..Default::default()
        };
        let depth = DisplayListDepth {
            embedded: vec![(page(named), around)],
            walks,
            ..Default::default()
        };
        pages.install(page(of), &embedded, depth)
    }

    /// The two kinds of nesting: so many of the one and none of the other.
    fn kinds() -> [fn(usize) -> Nesting; 2] {
        [
            |count| Nesting {
                stacking_contexts: count,
                ..Default::default()
            },
            |count| Nesting {
                spatial_nodes: count,
                ..Default::default()
            },
        ]
    }

    #[test]
    fn a_circle_of_embedded_pages_is_refused() {
        let mut pages = EmbeddedPages::default();
        assert!(!install(&mut pages, 1, &[1]));
        assert!(install(&mut pages, 1, &[2]));
        assert!(!install(&mut pages, 2, &[1]));
        assert!(install(&mut pages, 2, &[3]));
        assert!(!install(&mut pages, 3, &[4, 1]));
        // Nothing of a refused list is kept.
        assert!(install(&mut pages, 5, &[4]));
    }

    #[test]
    fn a_page_is_embedded_by_the_list_of_one_page() {
        let mut pages = EmbeddedPages::default();
        assert!(install(&mut pages, 1, &[3]));
        assert!(!install(&mut pages, 2, &[3]));
        // The next list of the same page may.
        assert!(install(&mut pages, 1, &[3, 4]));
    }

    #[test]
    fn a_list_that_is_replaced_or_removed_embeds_nothing() {
        let mut pages = EmbeddedPages::default();
        assert!(install(&mut pages, 1, &[2]));
        assert!(install(&mut pages, 1, &[]));
        assert!(install(&mut pages, 2, &[1]));
        pages.remove(page(2));
        assert!(install(&mut pages, 1, &[2]));
    }

    /// Three pages in each other. The lists of the outer ones are there first.
    #[test]
    fn a_list_that_is_too_deep_for_its_place_is_refused() {
        for kind in kinds() {
            let mut pages = EmbeddedPages::default();
            // The lists go deeper than the place of the page in them. Only the place counts for it.
            let (quarter, half) = (kind(MOST_NESTED / 4), kind(MOST_NESTED / 2));
            assert_eq!(install_deep(&mut pages, 1, half, 2, quarter), Ok(vec![]));
            assert_eq!(install_deep(&mut pages, 2, half, 3, quarter), Ok(vec![]));
            let more = kind(MOST_NESTED / 2 + 1);
            assert!(install_deep(&mut pages, 3, more, 4, kind(0)).is_err());
            assert_eq!(install_deep(&mut pages, 3, half, 4, kind(0)), Ok(vec![]));
            // A page that is gone is around nothing.
            pages.remove(page(1));
            assert_eq!(install_deep(&mut pages, 3, more, 4, kind(0)), Ok(vec![]));
        }
    }

    /// The list of the innermost page is there first. The pages around it are painted without it.
    #[test]
    fn a_page_that_is_too_deep_does_not_keep_the_pages_around_it_from_being_painted() {
        for kind in kinds() {
            let mut pages = EmbeddedPages::default();
            let (none, one) = (kind(0), kind(1));
            let most = kind(MOST_NESTED);
            assert_eq!(install_deep(&mut pages, 3, most, 4, none), Ok(vec![]));
            assert_eq!(install_deep(&mut pages, 2, one, 3, none), Ok(vec![]));
            assert_eq!(install_deep(&mut pages, 1, one, 2, one), Ok(vec![page(3)]));
            // It is forgotten, with what it embeds.
            assert_eq!(install_deep(&mut pages, 1, one, 2, one), Ok(vec![]));
            assert!(install(&mut pages, 5, &[4]));
            // It is painted again once its list is less deep.
            let less = kind(MOST_NESTED - 1);
            assert_eq!(install_deep(&mut pages, 3, less, 6, none), Ok(vec![]));
        }
    }

    /// How often a list may go through 1000 clips.
    const MOST_WALKS: usize = MOST_SCENE_WORK / 1000;

    /// Three pages in each other, with 400 and 600 clips around the inner two. The outer ones are
    /// there first.
    #[test]
    fn a_list_that_is_too_large_for_its_place_is_refused() {
        let mut pages = EmbeddedPages::default();
        // Nothing is around the outermost page, so it may be as large as it likes.
        assert_eq!(install_large(&mut pages, 1, usize::MAX, 2, 400), Ok(vec![]));
        assert_eq!(install_large(&mut pages, 2, 1, 3, 600), Ok(vec![]));
        assert!(install_large(&mut pages, 3, MOST_WALKS + 1, 4, 0).is_err());
        assert_eq!(install_large(&mut pages, 3, MOST_WALKS, 4, 0), Ok(vec![]));
        // The clips of a page that is gone are around nothing.
        pages.remove(page(1));
        let more = MOST_SCENE_WORK / 600;
        assert_eq!(install_large(&mut pages, 3, more, 4, 0), Ok(vec![]));
        assert!(install_large(&mut pages, 3, more + 1, 4, 0).is_err());
    }

    /// The same with the innermost page there first. The pages around it are painted without it.
    #[test]
    fn a_page_that_is_too_large_does_not_keep_the_pages_around_it_from_being_painted() {
        for (walks, left_out) in [(MOST_WALKS, vec![]), (MOST_WALKS + 1, vec![page(3)])] {
            let mut pages = EmbeddedPages::default();
            assert_eq!(install_large(&mut pages, 3, walks, 4, 0), Ok(vec![]));
            assert_eq!(install_large(&mut pages, 2, 1, 3, 600), Ok(vec![]));
            assert_eq!(install_large(&mut pages, 1, 1, 2, 400), Ok(left_out));
        }
    }

    /// A list with so much `work`, which embeds these pages in this order.
    fn install_work(
        pages: &mut EmbeddedPages,
        of: u32,
        work: usize,
        embedded: &[u32],
    ) -> Result<Vec<PipelineId>, &'static str> {
        let named = embedded.iter().map(|index| (page(*index), ())).collect();
        let depth = DisplayListDepth {
            embedded: embedded
                .iter()
                .map(|index| (page(*index), Nesting::default()))
                .collect(),
            work,
            ..Default::default()
        };
        pages.install(page(of), &named, depth)
    }

    const HALF: usize = MOST_WINDOW_WORK / 2;

    /// Two frames side by side, in a page that is there first and needs 1 itself.
    #[test]
    fn a_list_without_room_in_the_window_is_refused() {
        for (first, second) in [(2, 3), (3, 2)] {
            let mut pages = EmbeddedPages::default();
            assert_eq!(install_work(&mut pages, 1, 1, &[2, 3]), Ok(vec![]));
            assert_eq!(install_work(&mut pages, first, HALF, &[]), Ok(vec![]));
            assert!(install_work(&mut pages, second, HALF, &[]).is_err());
            assert_eq!(install_work(&mut pages, second, HALF - 1, &[]), Ok(vec![]));
            // The old list of a page takes no room from its new one.
            assert_eq!(install_work(&mut pages, first, HALF, &[]), Ok(vec![]));
            // A page that is gone needs none, whether it was closed or its frame was.
            pages.remove(page(first));
            assert_eq!(
                install_work(&mut pages, second, 2 * HALF - 1, &[]),
                Ok(vec![])
            );
            assert_eq!(install_work(&mut pages, 1, 1, &[first]), Ok(vec![]));
            assert_eq!(
                install_work(&mut pages, first, 2 * HALF - 1, &[]),
                Ok(vec![])
            );
        }
    }

    /// Two frames side by side again. One of them fills the window until the other needs its share.
    #[test]
    fn a_frame_over_its_share_gives_way_to_one_that_comes_later() {
        for (first, second) in [(2, 3), (3, 2)] {
            for work in [1, HALF - 1] {
                let mut pages = EmbeddedPages::default();
                assert_eq!(install_work(&mut pages, 1, 1, &[2, 3]), Ok(vec![]));
                assert_eq!(
                    install_work(&mut pages, first, 2 * HALF - 1, &[]),
                    Ok(vec![])
                );
                assert_eq!(
                    install_work(&mut pages, second, work, &[]),
                    Ok(vec![page(first)])
                );
                // It does not come back the same way, but with what it may have.
                assert!(install_work(&mut pages, first, 2 * HALF - 1, &[]).is_err());
                assert_eq!(
                    install_work(&mut pages, first, 2 * HALF - 1 - work, &[]),
                    Ok(vec![])
                );
            }
        }
    }

    /// Page 2 needs almost nothing, so pages 3 and 4 have half of the window each.
    #[test]
    fn what_a_frame_does_not_need_goes_to_the_others() {
        let mut pages = EmbeddedPages::default();
        assert_eq!(install_work(&mut pages, 1, 0, &[2, 3, 4]), Ok(vec![]));
        assert_eq!(install_work(&mut pages, 2, 2, &[]), Ok(vec![]));
        assert_eq!(install_work(&mut pages, 4, 2 * HALF - 2, &[]), Ok(vec![]));
        assert!(install_work(&mut pages, 3, HALF, &[]).is_err());
        assert_eq!(
            install_work(&mut pages, 3, HALF - 1, &[]),
            Ok(vec![page(4)])
        );
        assert_eq!(install_work(&mut pages, 4, HALF - 1, &[]), Ok(vec![]));
    }

    /// Whether WebRender holds a list for the page.
    fn is_held(pages: &EmbeddedPages, index: u32) -> bool {
        pages.depths.contains_key(&page(index))
    }

    /// Page 2 has its work in 50 frames of its own, each with less than page 3 beside it. The two
    /// are painted in either order, and their lists are there before, between or after each other.
    #[test]
    fn a_frame_gains_nothing_by_spreading_its_work() {
        const EACH: usize = MOST_WINDOW_WORK / 60;
        let inner: Vec<u32> = (100..150).collect();
        for frames in [[2, 3], [3, 2]] {
            for order in [
                [1, 2, 3],
                [1, 3, 2],
                [2, 1, 3],
                [3, 1, 2],
                [2, 3, 1],
                [3, 2, 1],
            ] {
                let mut pages = EmbeddedPages::default();
                for index in order {
                    match index {
                        1 => assert!(install_work(&mut pages, 1, 0, &frames).is_ok()),
                        2 => {
                            assert!(install_work(&mut pages, 2, EACH, &inner).is_ok());
                            for index in &inner {
                                let _ = install_work(&mut pages, *index, EACH, &[]);
                            }
                        },
                        _ => assert!(install_work(&mut pages, 3, 20 * EACH, &[]).is_ok()),
                    }
                }
                // Page 3 needs a third of the window, so two thirds are left for page 2.
                let held = |pages: &EmbeddedPages| -> Vec<u32> {
                    let all = [2, 3].into_iter().chain(inner.iter().copied());
                    all.filter(|index| is_held(pages, *index)).collect()
                };
                let expected =
                    |count| -> Vec<u32> { [2, 3].into_iter().chain(100..count).collect() };
                assert_eq!(held(&pages), expected(139), "{frames:?} {order:?}");
                // It may have half of the window, but no more.
                assert!(install_work(&mut pages, 3, HALF + 1, &[]).is_err());
                assert_eq!(held(&pages), expected(139));
                assert!(install_work(&mut pages, 3, HALF, &[]).is_ok());
                assert_eq!(held(&pages), expected(129));
            }
        }
    }

    /// Page 2 is over its share with pages 4 and 5 in it, and page 4 is the reason.
    #[test]
    fn a_page_hands_out_its_share_by_the_same_rule() {
        for frames in [[4, 5], [5, 4]] {
            let mut pages = EmbeddedPages::default();
            assert_eq!(install_work(&mut pages, 1, 0, &[2, 3]), Ok(vec![]));
            assert_eq!(install_work(&mut pages, 2, 1, &frames), Ok(vec![]));
            assert_eq!(install_work(&mut pages, 4, HALF, &[]), Ok(vec![]));
            assert_eq!(install_work(&mut pages, 5, HALF / 3, &[]), Ok(vec![]));
            assert_eq!(install_work(&mut pages, 3, HALF, &[]), Ok(vec![page(4)]));
            // What is left of the share of page 2 is all that page 4 may have.
            let left = HALF - 1 - HALF / 3;
            assert!(install_work(&mut pages, 4, left + 1, &[]).is_err());
            assert_eq!(install_work(&mut pages, 4, left, &[]), Ok(vec![]));
        }
    }

    /// Both frames are over their shares. One gives way after the other, also from further inside.
    #[test]
    fn frames_give_way_until_the_others_have_room() {
        for (frames, left_out) in [([2, 3], [4, 3]), ([3, 2], [3, 4])] {
            let mut pages = EmbeddedPages::default();
            assert_eq!(install_work(&mut pages, 1, 0, &frames), Ok(vec![]));
            assert_eq!(install_work(&mut pages, 2, 1, &[4]), Ok(vec![]));
            assert_eq!(install_work(&mut pages, 4, HALF - 1, &[]), Ok(vec![]));
            assert_eq!(install_work(&mut pages, 3, HALF - 1, &[]), Ok(vec![]));
            let left_out = left_out.map(page).to_vec();
            assert_eq!(
                install_work(&mut pages, 1, HALF + HALF / 2, &frames),
                Ok(left_out)
            );
        }
    }

    /// Frames in frames in frames, five in each and each as large as the largest list that was
    /// measured on a site, beside one that takes all the rest of the window and then more.
    #[test]
    fn a_deep_tree_of_frames_is_painted_beside_a_frame_over_its_share() {
        const EACH: usize = 38_650;
        // The frames of page n are 5n to 5n + 4. Page 1 is the tree, in page 0.
        let tree: Vec<u32> = [1..2, 5..10, 25..50, 125..250]
            .into_iter()
            .flatten()
            .collect();
        let install_tree = |pages: &mut EmbeddedPages| {
            let mut left_out = Vec::new();
            for index in &tree {
                let frames: Vec<u32> = match index {
                    125.. => Vec::new(),
                    _ => (5 * index..5 * index + 5).collect(),
                };
                left_out.extend(install_work(pages, *index, EACH, &frames).unwrap());
            }
            left_out
        };
        let rest = MOST_WINDOW_WORK - tree.len() * EACH;
        for (work, has_room) in [(rest, true), (rest + 1, false)] {
            let mut pages = EmbeddedPages::default();
            assert_eq!(install_work(&mut pages, 0, 0, &[1, 1000]), Ok(vec![]));
            assert_eq!(install_tree(&mut pages), vec![]);
            assert_eq!(install_work(&mut pages, 1000, work, &[]).is_ok(), has_room);
            assert!(tree.iter().all(|index| is_held(&pages, *index)));

            let mut pages = EmbeddedPages::default();
            assert_eq!(install_work(&mut pages, 0, 0, &[1, 1000]), Ok(vec![]));
            assert_eq!(install_work(&mut pages, 1000, work, &[]), Ok(vec![]));
            let left_out = if has_room { vec![] } else { vec![page(1000)] };
            assert_eq!(install_tree(&mut pages), left_out);
            assert!(tree.iter().all(|index| is_held(&pages, *index)));
        }
    }

    /// The same with the page around them there last. The frame that is painted first stays.
    #[test]
    fn a_page_without_room_in_the_window_is_left_out() {
        for (frames, last) in [([2, 3], 3), ([3, 2], 2)] {
            for (work, left_out) in [(HALF - 1, vec![]), (HALF, vec![page(last)])] {
                let mut pages = EmbeddedPages::default();
                assert_eq!(install_work(&mut pages, 2, HALF, &[]), Ok(vec![]));
                assert_eq!(install_work(&mut pages, 3, HALF, &[]), Ok(vec![]));
                assert_eq!(install_work(&mut pages, last, work, &[]), Ok(vec![]));
                assert_eq!(install_work(&mut pages, 1, 1, &frames), Ok(left_out));
                // Then all that is left has room.
                assert_eq!(install_work(&mut pages, 1, 1, &frames), Ok(vec![]));
            }
        }
    }

    #[test]
    fn the_outermost_page_is_never_left_out() {
        let mut pages = EmbeddedPages::default();
        assert_eq!(install_work(&mut pages, 1, 1, &[2]), Ok(vec![]));
        assert_eq!(install_work(&mut pages, 2, 1, &[]), Ok(vec![]));
        let more = MOST_WINDOW_WORK + 1;
        assert_eq!(install_work(&mut pages, 1, more, &[2]), Ok(vec![page(2)]));
        assert!(install_work(&mut pages, 2, 1, &[]).is_err());
        assert_eq!(install_work(&mut pages, 1, 1, &[2]), Ok(vec![]));
        assert_eq!(install_work(&mut pages, 2, 1, &[]), Ok(vec![]));
    }

    /// Page 3 is in page 2, which is in page 1 with page 4 beside it.
    #[test]
    fn a_page_in_a_frame_takes_room_from_the_whole_window() {
        let mut pages = EmbeddedPages::default();
        assert_eq!(install_work(&mut pages, 1, 0, &[2, 4]), Ok(vec![]));
        assert_eq!(install_work(&mut pages, 2, 1, &[3]), Ok(vec![]));
        assert_eq!(install_work(&mut pages, 4, HALF, &[]), Ok(vec![]));
        assert!(install_work(&mut pages, 3, HALF, &[]).is_err());
        assert_eq!(install_work(&mut pages, 3, HALF - 1, &[]), Ok(vec![]));
        // The frame may grow, but not with all that is in it.
        assert_eq!(install_work(&mut pages, 2, 2, &[3]), Ok(vec![page(3)]));
        assert_eq!(install_work(&mut pages, 3, HALF - 2, &[]), Ok(vec![]));
        // What was in a page that is left out needs no room.
        assert_eq!(
            install_work(&mut pages, 1, 2 * HALF - 1, &[2, 4]),
            Ok(vec![page(2), page(4)])
        );
        assert_eq!(install_work(&mut pages, 4, 1, &[]), Ok(vec![]));
    }

    /// The clips around a page make it larger for the window too.
    #[test]
    fn the_place_of_a_page_takes_room_in_the_window() {
        let mut pages = EmbeddedPages::default();
        let around = Nesting {
            clips: 1000,
            ..Default::default()
        };
        let outer = |work| DisplayListDepth {
            embedded: vec![(page(2), around)],
            work,
            ..Default::default()
        };
        let named = [(page(2), ())].into_iter().collect();
        let left = MOST_WINDOW_WORK - 1000 * MOST_WALKS;
        assert_eq!(pages.install(page(1), &named, outer(left)), Ok(vec![]));
        assert_eq!(install_large(&mut pages, 2, MOST_WALKS, 3, 0), Ok(vec![]));
        assert_eq!(
            pages.install(page(1), &named, outer(left + 1)),
            Ok(vec![page(2)])
        );
        assert!(install_large(&mut pages, 2, MOST_WALKS, 3, 0).is_err());
    }
}
