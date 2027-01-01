/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A step of a CSS animation or transition that only moves or fades boxes gives the display list
//! that there is new values, and builds no new one. See `docs/design/animated-properties.md`.

use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_units::Au;
use layout_api::LayoutDamage;
use malloc_size_of_derive::MallocSizeOf;
use paint_api::display_list::{PropertyUpdate, SpatialTreeNodeInfo, property_binding_key};
use rustc_hash::{FxHashMap, FxHashSet};
use servo_arc::Arc as ServoArc;
use servo_base::id::ScrollTreeNodeId;
use servo_geometry::au_rect_to_f32_rect;
use style::animation::{AnimationSetKey, DocumentAnimationSet, ElementAnimationSet};
use style::data::ElementStyles;
use style::dom::OpaqueNode;
use style::properties::ComputedValues;
use style::selector_parser::PseudoElement;
use webrender_api::units::{LayoutRect, LayoutTransform};
use webrender_api::{BuiltDisplayList, BuiltDisplayListDescriptor, DisplayListPayload};

use super::stacking_context::StackingContextTree;
use crate::fragment_tree::{BoxFragment, FragmentTree};
use crate::geom::{PhysicalPoint, PhysicalRect};

/// The longest that steps go before `Paint` is sent the list again. `Paint` can refuse a list, or
/// lose it under load, and then drops the values that follow it. It is the list that was built
/// last, with the values since: building one of a heavy page takes long enough to make a picture
/// late.
const LONGEST_WITHOUT_A_LIST: Duration = Duration::from_secs(5);

/// The most elements whose styles are kept to compare the next step with.
const MOST_ANIMATED_ELEMENTS: usize = 1024;

/// Which of the values that have a binding a step changes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct ChangedValues {
    transform: bool,
    opacity: bool,
}

/// What one restyle changed, as the damage traversal saw it.
#[derive(Default)]
pub(crate) struct StyleChanges {
    /// The styles of the animating elements, as they were last seen.
    styles: FxHashMap<OpaqueNode, ElementStyles>,
    /// The elements and pseudo-elements that changed in nothing but values that can have a
    /// binding.
    moved: Vec<(AnimationSetKey, ChangedValues)>,
    /// Whether anything else changed.
    other: bool,
}

/// The key under which the animations of `node`, or of a pseudo-element of it, are.
fn animation_key(node: OpaqueNode, pseudo_element: Option<PseudoElement>) -> AnimationSetKey {
    AnimationSetKey {
        node,
        pseudo_element,
    }
}

fn is_ticked(set: Option<&ElementAnimationSet>) -> bool {
    set.is_some_and(|set| set.needs_animation_ticks())
}

impl StyleChanges {
    /// Takes in the change of one element with damage.
    pub(crate) fn note(
        &mut self,
        node: OpaqueNode,
        damage: LayoutDamage,
        styles: &ElementStyles,
        animations: &DocumentAnimationSet,
    ) {
        let sets = animations.sets.read();
        // The element itself, then each of its eagerly styled pseudo-elements.
        let pseudo_elements = std::iter::once(None).chain(
            (0..styles.pseudos.as_array().len())
                .map(|index| Some(PseudoElement::from_eager_index(index))),
        );
        let animating = !damage.contains(LayoutDamage::Relayout) &&
            pseudo_elements
                .clone()
                .any(|pseudo| is_ticked(sets.get(&animation_key(node, pseudo))));
        if !animating {
            self.styles.remove(&node);
            self.other = true;
            return;
        }
        if self.styles.len() >= MOST_ANIMATED_ELEMENTS {
            self.styles.clear();
        }
        let new = ElementStyles {
            primary: styles.primary.clone(),
            pseudos: styles.pseudos.clone(),
        };
        let Some(old) = self.styles.insert(node, new) else {
            self.other = true;
            return;
        };
        let old = std::iter::once(&old.primary).chain(old.pseudos.as_array());
        let new = std::iter::once(&styles.primary).chain(styles.pseudos.as_array());
        for (pseudo, (old, new)) in pseudo_elements.zip(old.zip(new)) {
            let changed = match (old, new) {
                (None, None) => continue,
                (Some(old), Some(new)) => only_moving_values_differ(old, new),
                _ => None,
            };
            if changed == Some(ChangedValues::default()) {
                continue;
            }
            let key = animation_key(node, pseudo);
            match changed {
                // Only an animation's own changes go by value.
                Some(changed) if is_ticked(sets.get(&key)) => self.moved.push((key, changed)),
                _ => self.other = true,
            }
        }
    }
}

fn only_moving_values_differ(
    old: &ServoArc<ComputedValues>,
    new: &ServoArc<ComputedValues>,
) -> Option<ChangedValues> {
    let mut changed = ChangedValues::default();
    if ServoArc::ptr_eq(old, new) {
        return Some(changed);
    }
    if old.writing_mode != new.writing_mode ||
        old.effective_zoom != new.effective_zoom ||
        old.visited_style().is_some() ||
        new.visited_style().is_some()
    {
        return None;
    }
    let (old_custom, new_custom) = (old.custom_properties(), new.custom_properties());
    if old_custom.inherited != new_custom.inherited ||
        old_custom.non_inherited != new_custom.non_inherited
    {
        return None;
    }

    macro_rules! same {
        ($($get:ident),*) => {
            $(std::ptr::eq(old.$get(), new.$get()) || old.$get() == new.$get())&&*
        };
    }
    if !(same!(
        get_background,
        get_border,
        get_column,
        get_counters,
        get_font,
        get_inherited_box,
        get_inherited_svg,
        get_inherited_table,
        get_inherited_text,
        get_inherited_ui,
        get_list,
        get_margin,
        get_outline,
        get_padding,
        get_position,
        get_svg,
        get_table,
        get_text,
        get_ui
    )) {
        return None;
    }

    let (old_box, new_box) = (old.get_box(), new.get_box());
    if old_box != new_box {
        let mut without_movement = new_box.clone();
        without_movement.copy_transform_from(old_box);
        without_movement.copy_translate_from(old_box);
        without_movement.copy_rotate_from(old_box);
        without_movement.copy_scale_from(old_box);
        if without_movement != *old_box {
            return None;
        }
        changed.transform = true;
    }

    let (old_effects, new_effects) = (old.get_effects(), new.get_effects());
    if old_effects != new_effects {
        let mut without_opacity = new_effects.clone();
        without_opacity.copy_opacity_from(old_effects);
        if without_opacity != *old_effects {
            return None;
        }
        // At 0 and at 1 the list itself differs: what is not seen yet counts as not painted,
        // and what is opaque has no stacking context for its opacity.
        let between = |opacity: f32| opacity > 0.0 && opacity < 1.0;
        if old_effects.opacity != new_effects.opacity {
            if !between(old_effects.opacity) || !between(new_effects.opacity) {
                return None;
            }
            changed.opacity = true;
        }
    }
    Some(changed)
}

/// The place of a box that has a binding in a [`StackingContextTree`].
#[derive(MallocSizeOf)]
struct MovingBox {
    #[conditional_malloc_size_of]
    fragment: Arc<BoxFragment>,
    /// Its reference frame, and the containing block that the frame's matrix is made for.
    frame: Option<(usize, PhysicalRect<Au>)>,
    /// The number of its opacity binding.
    opacity: Option<usize>,
    /// Whether the element has several boxes. Its changes then take the ordinary way.
    several: bool,
}

/// What a [`StackingContextTree`] records to change its values later.
#[derive(Default, MallocSizeOf)]
pub(crate) struct MovingBoxes {
    #[ignore_malloc_size_of = "A few nodes"]
    to_bind: FxHashSet<AnimationSetKey>,
    #[ignore_malloc_size_of = "A few boxes"]
    boxes: FxHashMap<AnimationSetKey, MovingBox>,
    transform_bindings: usize,
    opacity_bindings: usize,
    /// Each scroll node: the box that scrolls and the origin of its containing block.
    #[ignore_malloc_size_of = "Shared with the fragment tree"]
    pub scroll_containers: Vec<(Arc<BoxFragment>, usize, PhysicalPoint<Au>)>,
    /// The boxes that got no scroll node for want of anything to scroll and have a box with a
    /// transform binding inside. Not all without a node: a page can have as many as it is long.
    #[ignore_malloc_size_of = "Shared with the fragment tree"]
    boxes_without_scroll_node: Vec<Arc<BoxFragment>>,
}

/// The key of the animations that move `fragment`. None for a box of a pseudo-element of a
/// pseudo-element, which has none.
fn key_of(fragment: &BoxFragment) -> Option<AnimationSetKey> {
    let tag = fragment.base.tag?;
    if tag.pseudo_element_chain.secondary.is_some() {
        return None;
    }
    Some(animation_key(tag.node, tag.pseudo_element_chain.primary))
}

impl MovingBoxes {
    /// Whether the list of this tree binds a value.
    pub(crate) fn binds(&self) -> bool {
        self.transform_bindings > 0 || self.opacity_bindings > 0
    }

    pub(crate) fn new(to_bind: FxHashSet<AnimationSetKey>) -> Self {
        Self {
            to_bind,
            ..Default::default()
        }
    }

    /// How many boxes have been given a transform binding so far.
    pub(crate) fn transform_bindings(&self) -> usize {
        self.transform_bindings
    }

    /// `fragment` got no scroll node, and a box inside it moves.
    pub(crate) fn note_box_without_scroll_node(&mut self, fragment: &Arc<BoxFragment>) {
        self.boxes_without_scroll_node.push(fragment.clone());
    }

    /// Whether this box is to get a binding, whether or not the tree gave it one yet.
    pub(crate) fn wants_binding(&self, fragment: &BoxFragment) -> bool {
        key_of(fragment).is_some_and(|key| self.to_bind.contains(&key))
    }

    /// The number of the opacity binding of this box, if it has one.
    pub(crate) fn opacity_place(&self, fragment: &Arc<BoxFragment>) -> Option<usize> {
        let moving = self.boxes.get(&key_of(fragment)?)?;
        moving
            .opacity
            .filter(|_| Arc::ptr_eq(&moving.fragment, fragment))
    }

    fn entry(&mut self, fragment: &Arc<BoxFragment>) -> Option<&mut MovingBox> {
        let key = key_of(fragment)?;
        if !self.to_bind.contains(&key) {
            return None;
        }
        let moving = self.boxes.entry(key).or_insert_with(|| MovingBox {
            fragment: fragment.clone(),
            frame: None,
            opacity: None,
            several: false,
        });
        moving.several |= !Arc::ptr_eq(&moving.fragment, fragment);
        Some(moving)
    }
}

impl StackingContextTree {
    /// Binds the transform of the reference frame `frame` of `fragment`, if it is one to bind.
    pub(crate) fn bind_transform(
        &mut self,
        fragment: &Arc<BoxFragment>,
        frame: ScrollTreeNodeId,
        containing_block: &PhysicalRect<Au>,
    ) {
        let number = self.moving.transform_bindings;
        if property_binding_key::<LayoutTransform>(self.paint_info.pipeline_id, number).is_none() {
            return;
        }
        let Some(moving) = self.moving.entry(fragment) else {
            return;
        };
        moving.frame = Some((frame.index, *containing_block));
        if let SpatialTreeNodeInfo::ReferenceFrame(info) =
            &mut self.paint_info.scroll_tree.nodes[frame.index].info
        {
            info.binding = Some(number);
            self.moving.transform_bindings += 1;
        }
    }

    /// Binds the opacity of `fragment`, if it is one to bind.
    pub(crate) fn bind_opacity(&mut self, fragment: &Arc<BoxFragment>) {
        let next = self.moving.opacity_bindings;
        // A box without a key is drawn with a plain value, so no value can be sent for it.
        if property_binding_key::<f32>(self.paint_info.pipeline_id, next).is_none() {
            return;
        }
        let Some(moving) = self.moving.entry(fragment) else {
            return;
        };
        if moving.opacity.is_none() {
            moving.opacity = Some(next);
            self.moving.opacity_bindings += 1;
        }
    }

    /// The values that move the list of this tree to the styles that the moved boxes have now.
    /// `None` if a new list is needed.
    fn values_of(
        &self,
        moved: &[(AnimationSetKey, ChangedValues)],
        fragment_tree: &FragmentTree,
    ) -> Option<PropertyUpdate> {
        let mut update = PropertyUpdate::default();
        let mut any_transform = false;
        for (key, changed) in moved {
            let moving = self.moving.boxes.get(key)?;
            if moving.several {
                return None;
            }
            if changed.transform {
                let (place, containing_block) = moving.frame.as_ref()?;
                let border_rect = moving
                    .fragment
                    .border_rect()
                    .translate(containing_block.origin.to_vector());
                let transform = moving.fragment.calculate_transform_matrix(&border_rect)?;
                // A matrix that is no number counts as invertible, and `Paint` leaves it out.
                if !transform.to_array().iter().all(|value| value.is_finite()) ||
                    !transform.is_invertible()
                {
                    return None;
                }
                update.transforms.push((*place, transform));
                any_transform = true;
            }
            if changed.opacity {
                let opacity = moving.fragment.style().get_effects().opacity;
                update.opacities.push((moving.opacity?, opacity));
            }
        }
        if any_transform {
            self.changed_scrolling_areas(fragment_tree, &mut update)?;
        }
        Some(update)
    }

    /// A moved box can change what its scroll containers, and the page, can scroll to. `None` if
    /// one of them could no longer be where it is, or a box without a scroll node now needs one.
    fn changed_scrolling_areas(
        &self,
        fragment_tree: &FragmentTree,
        update: &mut PropertyUpdate,
    ) -> Option<()> {
        // The boxes above the changed ones have been cleared by the damage traversal.
        fragment_tree.clear_scrollable_overflow();
        if self
            .moving
            .boxes_without_scroll_node
            .iter()
            .any(|fragment| fragment.with_style().overflows_padding_box())
        {
            return None;
        }
        let to_layout = |rect: PhysicalRect<Au>| -> LayoutRect {
            au_rect_to_f32_rect(rect).to_box2d().cast_unit()
        };
        let page = to_layout(
            fragment_tree
                .scrollable_overflow()
                .union(&fragment_tree.initial_containing_block),
        );
        let containers = self
            .moving
            .scroll_containers
            .iter()
            .map(|(fragment, place, origin)| {
                let area = fragment
                    .with_style()
                    .scrollable_overflow()
                    .translate(origin.to_vector());
                (*place, to_layout(area))
            });
        let root = (self.paint_info.root_scroll_node_id.index, page);
        for (place, area) in std::iter::once(root).chain(containers) {
            let SpatialTreeNodeInfo::Scroll(scroll) =
                &self.paint_info.scroll_tree.nodes.get(place)?.info
            else {
                return None;
            };
            if scroll.content_rect == area {
                continue;
            }
            let mut with_area = scroll.clone();
            with_area.content_rect = area;
            let (least, most) = with_area.scroll_range();
            if scroll.offset.x < least.x ||
                scroll.offset.y < least.y ||
                scroll.offset.x > most.x ||
                scroll.offset.y > most.y
            {
                return None;
            }
            update.scrolling_areas.push((place, area));
        }
        Some(())
    }
}

/// A copy of the last list that was sent, if it binds a value. Its memory is used again by the
/// next one.
#[derive(Default)]
struct KeptList {
    items_data: Vec<u8>,
    spatial_tree: Vec<u8>,
    /// `None` if nothing is kept.
    descriptor: Option<BuiltDisplayListDescriptor>,
}

/// A list that was sent to `Paint`.
pub(crate) struct SentList<'a> {
    pub number: u64,
    pub payload: &'a DisplayListPayload,
    pub descriptor: BuiltDisplayListDescriptor,
    /// Whether it binds a value, so that steps can change it.
    pub binds: bool,
}

/// What `Paint` is to get for the steps since the last time.
pub(crate) struct Steps {
    /// The number of the list that the values are for.
    pub list_number: u64,
    /// That list, if `Paint` is to get it again, before the values.
    pub list_again: Option<BuiltDisplayList>,
    pub values: PropertyUpdate,
}

/// What layout keeps between restyles to move boxes without new lists.
#[derive(Default)]
pub(crate) struct AnimatedBoxes {
    styles: RefCell<FxHashMap<OpaqueNode, ElementStyles>>,
    /// The elements that have moved while animating, which the next tree binds.
    to_bind: RefCell<FxHashSet<AnimationSetKey>>,
    /// Values that `Paint` has yet to get.
    pending: RefCell<PropertyUpdate>,
    built_lists: Cell<u64>,
    /// The number of the list that `Paint` was sent last, and when.
    sent_list: Cell<Option<(u64, Instant)>>,
    /// Every value that was given to that list.
    given: RefCell<PropertyUpdate>,
    kept: RefCell<KeptList>,
}

impl AnimatedBoxes {
    pub(crate) fn begin_restyle(&self) -> StyleChanges {
        StyleChanges {
            styles: std::mem::take(&mut self.styles.borrow_mut()),
            ..Default::default()
        }
    }

    /// Changes the values of `tree` for what a restyle changed, and returns true if that is all
    /// that the change needs. `owed` says that a new list is needed whatever changed.
    pub(crate) fn end_restyle(
        &self,
        changes: StyleChanges,
        owed: bool,
        fragment_tree: Option<&FragmentTree>,
        tree: Option<&mut StackingContextTree>,
        need_new_tree: &Cell<bool>,
        need_new_list: &Cell<bool>,
    ) -> bool {
        let StyleChanges {
            styles,
            mut moved,
            other,
        } = changes;
        moved.retain(|(_, changed)| *changed != ChangedValues::default());
        // A tree is only built again together with a list.
        let need_both = || {
            need_new_tree.set(true);
            need_new_list.set(true);
        };
        let mut to_bind = self.to_bind.borrow_mut();
        *self.styles.borrow_mut() = styles;

        let mut new_binding = false;
        for (key, _) in &moved {
            new_binding |= to_bind.insert(key.clone());
        }
        if new_binding {
            // The tree has to be built again to bind the new ones.
            need_both();
        }

        if owed ||
            other ||
            moved.is_empty() ||
            need_new_tree.get() ||
            self.sent_list.get().is_none()
        {
            return false;
        }
        let (Some(fragment_tree), Some(tree)) = (fragment_tree, tree) else {
            return false;
        };
        let Some(update) = tree.values_of(&moved, fragment_tree) else {
            return false;
        };
        tree.paint_info.scroll_tree.apply_property_update(&update);
        if !self.add_values(update) {
            need_both();
            return false;
        }
        true
    }

    /// Takes in the values of one step. False if a new list has to take their place.
    fn add_values(&self, update: PropertyUpdate) -> bool {
        let mut pending = self.pending.borrow_mut();
        let mut given = self.given.borrow_mut();
        given.merge(update.clone());
        pending.merge(update);
        // Several steps can wait in one message, which `Paint` must still be able to take.
        if pending.is_too_large() || given.is_too_large() {
            *pending = Default::default();
            return false;
        }
        true
    }

    /// A box whose animation is over, paused or gone goes back to a list without a binding.
    /// That list also says the last values again, which `Paint` may have dropped: no later
    /// step would. Returns true if such a list is owed now.
    pub(crate) fn settle(&self, animations: &DocumentAnimationSet) -> bool {
        let mut to_bind = self.to_bind.borrow_mut();
        if to_bind.is_empty() {
            return false;
        }
        let sets = animations.sets.read();
        let bound = to_bind.len();
        to_bind.retain(|key| is_ticked(sets.get(key)));
        to_bind.len() != bound
    }

    /// Whether there are values that `Paint` has yet to get.
    pub(crate) fn has_update(&self) -> bool {
        !self.pending.borrow().is_empty()
    }

    pub(crate) fn boxes_to_bind(&self) -> FxHashSet<AnimationSetKey> {
        self.to_bind.borrow().clone()
    }

    pub(crate) fn next_list_number(&self) -> u64 {
        self.built_lists.set(self.built_lists.get() + 1);
        self.built_lists.get()
    }

    /// A list was built, which says every value. `sent` is it, if it was sent. If not, `Paint`
    /// keeps the one that it has, which says the same.
    pub(crate) fn list_built(&self, sent: Option<SentList>) {
        self.pending.take();
        // Also without a list to send. Once values have gone to `Paint`, the next list is
        // always sent, so what is left here never reached it, and this list takes its place.
        self.given.take();
        let Some(list) = sent else {
            return;
        };
        self.sent_list.set(Some((list.number, Instant::now())));
        let mut kept = self.kept.borrow_mut();
        if !list.binds {
            *kept = Default::default();
            return;
        }
        kept.items_data.clone_from(&list.payload.items_data);
        kept.spatial_tree.clone_from(&list.payload.spatial_tree);
        kept.descriptor = Some(list.descriptor);
    }

    /// `Paint` is sent a list that is not one of the tree's.
    pub(crate) fn list_dropped(&self) {
        self.pending.take();
        self.given.take();
        self.sent_list.set(None);
        *self.kept.borrow_mut() = Default::default();
    }

    /// What to send `Paint` for the steps since the last time, if there was one.
    pub(crate) fn take_steps(&self, now: Instant) -> Option<Steps> {
        let (list_number, sent) = self.sent_list.get()?;
        let values = self.pending.take();
        if values.is_empty() {
            return None;
        }
        let kept = self.kept.borrow();
        let again = kept
            .descriptor
            .filter(|_| now.saturating_duration_since(sent) >= LONGEST_WITHOUT_A_LIST);
        let Some(descriptor) = again else {
            return Some(Steps {
                list_number,
                list_again: None,
                values,
            });
        };
        self.sent_list.set(Some((list_number, now)));
        let payload = DisplayListPayload {
            items_data: kept.items_data.clone(),
            spatial_tree: kept.spatial_tree.clone(),
        };
        Some(Steps {
            list_number,
            list_again: Some(BuiltDisplayList::from_data(payload, descriptor)),
            // A `Paint` that did not have the list has none of the values that it was given.
            values: self.given.borrow().clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opacity(place: usize, value: f32) -> PropertyUpdate {
        PropertyUpdate {
            opacities: vec![(place, value)],
            ..Default::default()
        }
    }

    fn send(boxes: &AnimatedBoxes, number: u64, binds: bool) {
        let payload = DisplayListPayload {
            items_data: vec![number as u8; 100],
            spatial_tree: vec![2; 10],
        };
        boxes.list_built(Some(SentList {
            number,
            payload: &payload,
            descriptor: Default::default(),
            binds,
        }));
    }

    #[test]
    fn the_list_goes_again_after_a_while_with_every_value_since_it_was_sent() {
        let boxes = AnimatedBoxes::default();
        send(&boxes, 3, true);
        let sent = Instant::now();

        assert!(boxes.add_values(opacity(0, 0.1)));
        let steps = boxes.take_steps(sent).expect("A step waits");
        assert!(steps.list_again.is_none());
        assert_eq!(steps.values.opacities, [(0, 0.1)]);

        assert!(boxes.add_values(opacity(1, 0.2)));
        let later = sent + LONGEST_WITHOUT_A_LIST;
        let steps = boxes.take_steps(later).expect("A step waits");
        assert_eq!(steps.list_number, 3);
        let list = steps.list_again.expect("The list is due");
        assert_eq!(list.items_data(), [3; 100]);
        assert_eq!(steps.values.opacities, [(0, 0.1), (1, 0.2)]);

        // Then not again for as long.
        assert!(boxes.add_values(opacity(0, 0.3)));
        let steps = boxes.take_steps(later).expect("A step waits");
        assert!(steps.list_again.is_none());
        assert_eq!(steps.values.opacities, [(0, 0.3)]);
    }

    #[test]
    fn a_new_list_takes_the_place_of_the_kept_one_and_of_its_values() {
        let boxes = AnimatedBoxes::default();
        send(&boxes, 1, true);
        assert!(boxes.add_values(opacity(0, 0.1)));
        send(&boxes, 2, true);
        assert!(boxes.take_steps(Instant::now()).is_none());

        assert!(boxes.add_values(opacity(1, 0.2)));
        let later = Instant::now() + LONGEST_WITHOUT_A_LIST;
        let steps = boxes.take_steps(later).expect("A step waits");
        assert_eq!(steps.list_number, 2);
        assert_eq!(steps.list_again.expect("Due").items_data(), [2; 100]);
        assert_eq!(steps.values.opacities, [(1, 0.2)]);
    }

    #[test]
    fn a_list_that_is_not_sent_takes_the_place_of_the_values_that_wait() {
        let boxes = AnimatedBoxes::default();
        send(&boxes, 1, true);
        assert!(boxes.add_values(opacity(0, 0.6)));
        boxes.list_built(None);
        assert!(boxes.add_values(opacity(1, 0.2)));

        let later = Instant::now() + LONGEST_WITHOUT_A_LIST;
        let steps = boxes.take_steps(later).expect("A step waits");
        assert_eq!(steps.values.opacities, [(1, 0.2)]);
    }

    #[test]
    fn a_list_that_binds_nothing_or_was_dropped_is_not_kept() {
        let boxes = AnimatedBoxes::default();
        send(&boxes, 1, true);
        send(&boxes, 2, false);
        assert!(boxes.kept.borrow().descriptor.is_none());
        assert!(boxes.kept.borrow().items_data.is_empty());

        send(&boxes, 3, true);
        boxes.list_dropped();
        assert!(boxes.kept.borrow().descriptor.is_none());
        assert!(boxes.add_values(opacity(0, 0.1)));
        assert!(boxes.take_steps(Instant::now()).is_none());
    }

    #[test]
    fn the_kept_list_uses_its_memory_again() {
        let boxes = AnimatedBoxes::default();
        send(&boxes, 1, true);
        let at = boxes.kept.borrow().items_data.as_ptr();
        send(&boxes, 2, true);
        assert_eq!(boxes.kept.borrow().items_data.as_ptr(), at);
    }
}
