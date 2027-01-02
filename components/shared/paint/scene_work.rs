// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How much work a display list is when WebRender builds its scene, beyond one step for each item.
//! What the clips around an embedded page add to that is known only where the pages come together:
//! this counts how often they matter, and painting does the rest (`embedded_pages.rs` there).
//!
//! Layout and the first process's gate count with the same [`SceneWork`], before the scene is
//! built: layout leaves out what is over the bound, and the gate refuses a list that is over it all
//! the same.

/// The most work of each of the two kinds that [`SceneWork`] counts, for one display list. One is
/// about a glyph or a clip that is copied.
pub const MOST_SCENE_WORK: usize = 8_000_000;

/// The most work for all the pages of a window together, since WebRender builds them as one scene.
/// It is what the gate lets one list have (see [`SceneWork::is_too_much`]), so that a page never
/// goes over it alone.
pub const MOST_WINDOW_WORK: usize = 3 * MOST_SCENE_WORK;

/// The most shadows that one piece of text is drawn with.
pub const MOST_SHADOWS_TOGETHER: usize = 1024;

/// The most work of the masks of `background-clip: text` in one display list: one for each glyph
/// and each fragment that a mask goes through. Every box with such a background lists all the
/// text below it again, so boxes in each other multiply it.
pub const MOST_MASK_WORK: usize = 500_000;

/// What the copy of an item counts, beside its glyphs.
const ITEM: usize = 32;

/// The clips that hold for what is drawn next.
#[derive(Clone, Copy, Debug, Default)]
struct Clips {
    /// The innermost clip chain, if there is one whose clips need not be added again.
    chain: Option<usize>,
    /// How many clips there are, those of the stacking contexts outside with them.
    count: usize,
}

#[derive(Clone, Copy, Debug)]
struct Chain {
    parent: Option<usize>,
    /// How many clips it has, with those of its parents.
    clips: usize,
}

/// Counts the work of a display list, which is told to it item by item. A clip chain is named by
/// its number in the list.
#[derive(Debug, Default)]
pub struct SceneWork {
    chains: Vec<Chain>,
    clips: Clips,
    /// The clips outside each stacking context that is open.
    outside: Vec<Clips>,
    /// How many shadows are open, and the clips outside them.
    shadows: usize,
    outside_shadows: Clips,
    clip_work: usize,
    shadow_work: usize,
    mask_work: usize,
    walks: usize,
}

impl SceneWork {
    /// Counts `more` work of a text mask, if there is room for it. If not, no mask gets any more.
    pub fn take_mask_work(&mut self, more: usize) -> bool {
        if more > MOST_MASK_WORK - self.mask_work {
            self.mask_work = MOST_MASK_WORK;
            return false;
        }
        self.mask_work += more;
        true
    }

    /// Whether the text masks have had all that they may.
    pub fn mask_is_full(&self) -> bool {
        self.mask_work == MOST_MASK_WORK
    }

    /// The next clip chain, with so many clips of its own.
    pub fn define_clip_chain(&mut self, parent: Option<usize>, clips: usize) {
        let outer = parent.map_or(0, |parent| self.chains[parent].clips);
        self.chains.push(Chain {
            parent,
            clips: outer.saturating_add(clips),
        });
    }

    /// The clips inside something with this chain. What it shares with the chain around it is
    /// counted once.
    fn clips_with(&self, chain: Option<usize>) -> Clips {
        let Some(chain) = chain else {
            return self.clips;
        };
        // A chain has a higher number than its parent.
        let (mut one, mut other) = (Some(chain), self.clips.chain);
        while one != other {
            if one > other {
                one = one.and_then(|chain| self.chains[chain].parent);
            } else {
                other = other.and_then(|chain| self.chains[chain].parent);
            }
        }
        if one == Some(chain) {
            return self.clips;
        }
        let shared = one.map_or(0, |chain| self.chains[chain].clips);
        let more = self.chains[chain].clips - shared;
        Clips {
            chain: Some(chain),
            count: self.clips.count.saturating_add(more),
        }
    }

    /// How many clips the chain itself has. WebRender goes through them all, also through those
    /// that hold already.
    fn clips_of(&self, chain: Option<usize>) -> usize {
        chain.map_or(0, |chain| self.chains[chain].clips)
    }

    /// If the stacking context has filters or blends (`has_effect`), WebRender adds the clips around
    /// it once more to what is in it, wherever a chain has them.
    pub fn push_stacking_context(&mut self, chain: Option<usize>, has_effect: bool) {
        self.outside.push(self.clips);
        self.clips = self.clips_with(chain);
        if has_effect {
            self.clips.chain = None;
        }
        self.clip_work = self.clip_work.saturating_add(self.clips.count);
        self.walks = self.walks.saturating_add(1);
    }

    pub fn pop_stacking_context(&mut self) {
        self.clips = self.outside.pop().unwrap_or_default();
    }

    /// A page is embedded. Returns how many clips are around it, its frame's own with them.
    pub fn embed_page(&mut self, chain: Option<usize>) -> usize {
        let around = self.clips_with(chain).count.saturating_add(1);
        self.clip_work = self.clip_work.saturating_add(around);
        self.walks = self.walks.saturating_add(1);
        around
    }

    pub fn push_shadow(&mut self, chain: Option<usize>) {
        if self.shadows == 0 {
            self.outside_shadows = self.clips;
        }
        self.shadows += 1;
        self.clips = self.clips_with(chain);
        self.shadow_work = self.shadow_work.saturating_add(self.clips.count);
        self.walks = self.walks.saturating_add(1);
    }

    /// An item with this chain is drawn. Its glyphs cost nothing more outside a shadow.
    pub fn draw_item(&mut self, chain: Option<usize>) {
        let own = self.clips_of(chain);
        // The clips of the shadows count with the copies.
        let around = match self.shadows {
            0 => self.clips.count,
            _ => self.outside_shadows.count,
        };
        self.clip_work = self.clip_work.saturating_add(around).saturating_add(own);
        let copy = ITEM.saturating_add(self.clips.count).saturating_add(own);
        self.draw_glyphs(copy);
        self.walks = self.walks.saturating_add(1).saturating_add(self.shadows);
    }

    /// An area for hit tests is not drawn, and nothing goes through the clips around it.
    pub fn add_hit_test(&mut self, chain: Option<usize>) {
        self.clip_work = self.clip_work.saturating_add(self.clips_of(chain));
    }

    /// The item that was just drawn has so many glyphs.
    pub fn draw_glyphs(&mut self, glyphs: usize) {
        let copies = self.shadows.saturating_mul(glyphs);
        self.shadow_work = self.shadow_work.saturating_add(copies);
    }

    pub fn pop_all_shadows(&mut self) {
        if self.shadows > 0 {
            self.shadows = 0;
            self.clips = self.outside_shadows;
        }
    }

    /// How many of the `wanted` shadows there is room for, on `items` that have `glyphs` together.
    /// They and their copies are counted here, and by nothing else.
    pub fn take_shadows(
        &mut self,
        wanted: usize,
        chain: Option<usize>,
        items: usize,
        glyphs: usize,
    ) -> usize {
        let left = MOST_SCENE_WORK.saturating_sub(self.shadow_work);
        // Most texts have no shadow, and the clips are not looked at for them.
        if wanted == 0 || left == 0 {
            return 0;
        }
        let items = items.max(1);
        let inside = self.clips_with(chain).count;
        let copy = ITEM
            .saturating_add(inside)
            .saturating_add(self.clips_of(chain));
        let each = inside
            .saturating_add(items.saturating_mul(copy))
            .saturating_add(glyphs);
        let taken = wanted.min(left / each).min(MOST_SHADOWS_TOGETHER);
        self.shadow_work += taken * each;
        self.walks = self.walks.saturating_add(taken * (1 + items));
        taken
    }

    /// Whether layout has to stop here. It sees this only after an item, so the gate gives it more
    /// room: see [`Self::is_too_much`].
    pub fn is_full(&self) -> bool {
        self.clip_work > MOST_SCENE_WORK
    }

    /// Whether WebRender may not have the list. Nothing that layout made is too much: it counts its
    /// shadows before it draws them, and stops soon after [`Self::is_full`].
    pub fn is_too_much(&self) -> bool {
        self.shadow_work > MOST_SCENE_WORK ||
            self.shadows > MOST_SHADOWS_TOGETHER ||
            self.clip_work > 2 * MOST_SCENE_WORK
    }

    /// The work for the clips, and that for the shadows.
    pub fn figures(&self) -> (usize, usize) {
        (self.clip_work, self.shadow_work)
    }

    /// All the work of the list, wherever its page is.
    pub fn total(&self) -> usize {
        self.clip_work.saturating_add(self.shadow_work)
    }

    /// How often WebRender goes through the clips around the whole page, if it is embedded.
    pub fn walks(&self) -> usize {
        self.walks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Chains 0 to 4: three in each other, one beside the innermost, and one of their own.
    fn with_chains() -> SceneWork {
        let mut work = SceneWork::default();
        work.define_clip_chain(None, 1);
        work.define_clip_chain(Some(0), 1);
        work.define_clip_chain(Some(1), 3);
        work.define_clip_chain(Some(1), 1);
        work.define_clip_chain(None, 2);
        work
    }

    fn draw(work: &mut SceneWork, chain: Option<usize>, glyphs: usize) {
        work.draw_item(chain);
        work.draw_glyphs(glyphs);
    }

    #[test]
    fn a_clip_is_counted_once_for_each_stacking_context_in_it() {
        let mut work = with_chains();
        let mut counted = 0;
        // The chain, and how many clips there are in it then.
        for (chain, clips) in [
            (None, 0),
            (Some(1), 2),
            (Some(1), 2),
            (Some(0), 2),
            (None, 2),
            (Some(2), 5),
            (Some(3), 6),
            (Some(4), 8),
        ] {
            work.push_stacking_context(chain, false);
            counted += clips;
            assert_eq!(work.figures(), (counted, 0), "{chain:?}");
        }
        for _ in 0..8 {
            work.pop_stacking_context();
        }
        assert_eq!(work.walks(), 8);
        // The frame is a clip too.
        assert_eq!(work.embed_page(Some(2)), 6);
        assert_eq!(work.figures(), (counted + 6, 0));
        work.push_stacking_context(None, false);
        assert_eq!(work.figures(), (counted + 6, 0));
        assert_eq!(work.walks(), 10);
    }

    #[test]
    fn an_item_counts_the_clips_around_it_and_those_of_its_chain() {
        let mut work = with_chains();
        let mut counted = 0;
        let mut draw_all = |work: &mut SceneWork, around: usize| {
            for (chain, own) in [(None, 0), (Some(2), 5), (Some(3), 3), (Some(2), 5)] {
                work.draw_item(chain);
                counted += around + own;
                assert_eq!(work.figures(), (counted, 0), "{chain:?} in {around}");
            }
            counted
        };
        draw_all(&mut work, 0);
        work.push_stacking_context(None, false);
        draw_all(&mut work, 0);
        work.pop_stacking_context();
        let counted = draw_all(&mut work, 0);
        assert_eq!(work.walks(), 13);
        work.push_stacking_context(Some(4), false);
        work.draw_item(Some(2));
        assert_eq!(work.figures(), (counted + 2 + 2 + 5, 0));
        work.add_hit_test(Some(2));
        assert_eq!(work.figures(), (counted + 2 + 2 + 5 + 5, 0));
        assert_eq!(work.walks(), 15);
    }

    #[test]
    fn an_effect_makes_the_clips_around_it_count_again() {
        let mut work = with_chains();
        let mut counted = 0;
        for clips in [5, 10, 15] {
            work.push_stacking_context(Some(2), true);
            counted += clips;
            assert_eq!(work.figures(), (counted, 0));
        }
        work.push_stacking_context(None, false);
        counted += 15;
        work.push_stacking_context(Some(2), false);
        counted += 20;
        work.push_stacking_context(Some(2), false);
        counted += 20;
        assert_eq!(work.figures(), (counted, 0));
    }

    #[test]
    fn what_is_drawn_counts_for_each_shadow_that_is_open() {
        let mut work = with_chains();
        draw(&mut work, None, 100);
        assert_eq!(work.figures(), (0, 0));
        work.push_shadow(Some(1));
        work.push_shadow(Some(1));
        draw(&mut work, None, 100);
        work.push_shadow(None);
        draw(&mut work, None, 0);
        // The three shadows are in 2 clips, and so is each copy.
        let counted = 3 * 2 + 2 * (ITEM + 2 + 100) + 3 * (ITEM + 2);
        assert_eq!(work.figures(), (0, counted));
        // The items, the shadows, the copies.
        assert_eq!(work.walks(), 3 + 3 + 2 + 3);
        work.pop_all_shadows();
        draw(&mut work, None, 100);
        work.push_stacking_context(None, false);
        assert_eq!(work.figures(), (0, counted));
    }

    /// Layout counts shadows before it draws them, and the gate as it reads them.
    #[test]
    fn both_ways_to_count_shadows_agree() {
        let mut layout = with_chains();
        layout.push_stacking_context(Some(4), false);
        assert_eq!(layout.take_shadows(3, Some(2), 2, 70), 3);
        draw(&mut layout, Some(2), 0);
        draw(&mut layout, Some(2), 70);

        let mut gate = with_chains();
        gate.push_stacking_context(Some(4), false);
        for _ in 0..3 {
            gate.push_shadow(Some(2));
        }
        draw(&mut gate, Some(2), 0);
        draw(&mut gate, Some(2), 70);
        assert_eq!(layout.figures(), gate.figures());
        assert_eq!(layout.walks(), gate.walks());
    }

    #[test]
    fn shadows_are_left_out_when_there_is_no_room() {
        let mut work = SceneWork::default();
        let each = MOST_SCENE_WORK / 4;
        assert_eq!(work.take_shadows(3, None, 1, each - ITEM), 3);
        // Just enough for one more.
        assert_eq!(work.take_shadows(5, None, 1, each - ITEM), 1);
        assert_eq!(work.take_shadows(1, None, 1, 0), 0);
        assert_eq!(work.figures(), (0, MOST_SCENE_WORK));
        assert_eq!(work.walks(), 4 * 2);
        assert!(!work.is_too_much());
        // The page is drawn on without them.
        assert!(!work.is_full());

        let mut work = SceneWork::default();
        let most = MOST_SHADOWS_TOGETHER;
        assert_eq!(work.take_shadows(most, None, 1, 1), most);
        assert_eq!(work.take_shadows(most + 1, None, 1, 1), most);
    }

    #[test]
    fn the_text_masks_of_a_list_are_bounded() {
        let mut work = SceneWork::default();
        assert!(work.take_mask_work(MOST_MASK_WORK - 10));
        assert!(!work.mask_is_full());
        // Too much for what is left: nothing more is taken, also nothing small.
        assert!(!work.take_mask_work(11));
        assert!(work.mask_is_full());
        assert!(!work.take_mask_work(1));
        // The rest of the page is painted all the same.
        assert!(!work.is_full() && !work.is_too_much());
    }

    #[test]
    fn a_list_just_over_the_bound_is_too_much() {
        let mut work = SceneWork::default();
        work.push_shadow(None);
        draw(&mut work, None, MOST_SCENE_WORK - ITEM);
        assert!(!work.is_too_much());
        work.pop_all_shadows();
        work.push_shadow(None);
        draw(&mut work, None, 0);
        assert!(work.is_too_much());

        let mut work = SceneWork::default();
        for _ in 0..MOST_SHADOWS_TOGETHER {
            work.push_shadow(None);
        }
        assert!(!work.is_too_much());
        work.push_shadow(None);
        assert!(work.is_too_much());

        let mut work = SceneWork::default();
        work.define_clip_chain(None, MOST_SCENE_WORK);
        work.push_stacking_context(Some(0), false);
        assert!(!work.is_full());
        work.push_stacking_context(None, false);
        assert!(work.is_full() && !work.is_too_much());
        work.push_stacking_context(None, false);
        assert!(work.is_too_much());
    }
}
