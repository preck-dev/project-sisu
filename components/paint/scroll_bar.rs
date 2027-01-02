// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The scroll bar of a page (issue #2854, `docs/design/ux/scroll-bars.md`). `Paint` draws it
//! over the page into its own display list, moves it with bound values, and takes the
//! pointer in its zone from the page. No content process is told anything of it.
//!
//! The system's wishes (SB10) change colours alone ([`ScrollBarStyle`]). Nothing here fades or
//! grows over time, thin becomes wide from one picture to the next, so there is nothing to stop
//! for a system that asks for no animations.
//!
//! All lengths are in device pixels of the `WebView`, scroll offsets in pixels of the page.
//!
//! Zoomed in with two fingers, a person first moves what of the page they look at and then
//! scrolls. The bar shows both as one way (see [`ZoomedView`]).

use std::time::{Duration, Instant};

use embedder_traits::{MouseButton, ScrollBarStyle};
use paint_api::display_list::{ScrollTree, ScrollType, ScrollbarWidth, SpatialTreeNodeInfo};
use paint_api::page_scroll_distance;
use servo_base::id::PipelineId;
use webrender_api::units::{
    DevicePoint, DeviceSize, LayoutPoint, LayoutRect, LayoutSize, LayoutTransform, LayoutVector2D,
};
use webrender_api::{
    BorderRadius, ClipChainId, ClipMode, ColorF, CommonItemProperties, ComplexClipRegion,
    DisplayListBuilder, ExternalScrollId, MixBlendMode, PrimitiveFlags, PropertyBinding,
    PropertyBindingKey, PropertyValue, RasterSpace, ReferenceFrameKind, SpaceAndClipInfo,
    SpatialId, StackingContextFlags, TransformStyle,
};

/// The grey of the thumb. It has 4.5 to 1 against white and 4.6 against black.
const THUMB: u8 = 0x76;
/// The grey of a thumb that is held.
const THUMB_HELD: u8 = 0x5e;
/// The grey of the track, which is shown with [`TRACK_ALPHA`].
const TRACK: u8 = 0x80;
const TRACK_ALPHA: f32 = 0.2;

/// How long a press on the track is held before it goes on (SB6).
const HELD_DELAY: Duration = Duration::from_millis(250);
/// How far apart the further steps of a held press are.
const HELD_INTERVAL: Duration = Duration::from_millis(100);

/// The sizes of a bar on a screen (rule table of the design).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BarSizes {
    /// The width of the zone that takes the press.
    pub zone: f32,
    pub thumb_rest: f32,
    /// The width of the thumb under the pointer and held.
    pub thumb_wide: f32,
    /// The same on a page that asks for a thin bar (`scrollbar-width: thin`). At rest and
    /// its zone are as on every page.
    pub thumb_wide_thin: f32,
    /// From the thumb to the edge of the `WebView`.
    pub edge: f32,
    pub shortest_thumb: f32,
    /// The light line round the thumb.
    pub line: f32,
    /// A dragged page is back where the drag began while the pointer is farther than this
    /// beside the bar. Only on Windows, where people are used to it (SB4).
    pub way_back: Option<f32>,
}

impl BarSizes {
    /// The sizes where `scale` device pixels are one logical pixel.
    pub(crate) fn at_scale(scale: f32) -> Self {
        let size = |logical: f32| (logical * scale).round().max(1.);
        Self {
            zone: size(14.),
            thumb_rest: size(4.),
            thumb_wide: size(8.),
            thumb_wide_thin: size(6.),
            edge: size(3.),
            shortest_thumb: size(32.),
            line: size(1.),
            way_back: cfg!(target_os = "windows").then(|| size(120.)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Axis {
    /// The bar at the right edge.
    Vertical,
    /// The bar at the lower edge.
    Horizontal,
}

impl Axis {
    const ALL: [Axis; 2] = [Axis::Vertical, Axis::Horizontal];

    fn along(self, point: DevicePoint) -> f32 {
        match self {
            Axis::Vertical => point.y,
            Axis::Horizontal => point.x,
        }
    }
}

/// What of one bar only changes with a new display list of the page or of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bar {
    /// The length of the bar, from its end of the window to the corner or the other end.
    pub track: f32,
    pub thumb: f32,
    /// The page asks for a thin bar.
    pub thin: bool,
}

/// The bars that the page of a `WebView` has. Two that are equal are drawn by the same list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PageBars {
    pub sizes: BarSizes,
    pub view: DeviceSize,
    pub vertical: Option<Bar>,
    pub horizontal: Option<Bar>,
}

/// What two fingers have made of the view, in pixels of the page as they are seen now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ZoomedView {
    /// How much the view is magnified: 1 where it is not.
    pub factor: f32,
    /// How far the view has been moved over the page's viewport, sideways and down.
    pub shift: (f32, f32),
    /// How far it can be moved.
    pub most: (f32, f32),
}

impl ZoomedView {
    pub(crate) const NONE: ZoomedView = ZoomedView {
        factor: 1.,
        shift: (0., 0.),
        most: (0., 0.),
    };
}

/// Where the view is along one axis, on the whole way that a person can go, in pixels of
/// the page: the page's scroll and the shift of the zoomed view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Position {
    pub offset: f32,
    pub max: f32,
    /// How much of the page is seen at once.
    visible: f32,
    /// The height, or the width, of the page's viewport, which two fingers do not change.
    viewport: f32,
    /// How wide the page wants the bar of this axis.
    width: ScrollbarWidth,
}

/// The root scroll node of a page, which is the page's own.
pub(crate) fn root_node(pipeline_id: PipelineId) -> ExternalScrollId {
    ExternalScrollId(0, pipeline_id.into())
}

/// Where the view is along `axis`, or `None` if a person has nowhere to go there.
pub(crate) fn position(
    tree: &ScrollTree,
    node: ExternalScrollId,
    zoomed: ZoomedView,
    axis: Axis,
) -> Option<Position> {
    let info = tree
        .nodes
        .iter()
        .find_map(|tree_node| match tree_node.info {
            SpatialTreeNodeInfo::Scroll(ref info) if info.external_id == node => Some(info),
            _ => None,
        })?;
    let (min, max) = info.scroll_range();
    let (width, sensitivity, min, max, offset, visible, shift, most) = match axis {
        Axis::Vertical => (
            info.scrollbar_widths.vertical,
            info.scroll_sensitivity.y,
            min.y,
            max.y,
            info.offset.y,
            info.clip_rect.height(),
            zoomed.shift.1,
            zoomed.most.1,
        ),
        Axis::Horizontal => (
            info.scrollbar_widths.horizontal,
            info.scroll_sensitivity.x,
            min.x,
            max.x,
            info.offset.x,
            info.clip_rect.width(),
            zoomed.shift.0,
            zoomed.most.0,
        ),
    };
    // A page that forbids the person to scroll has no bar (SB1), whatever script may do.
    // The zoomed view can be moved over it all the same.
    let (range, scrolled) = if sensitivity.contains(ScrollType::InputEvents) {
        (max - min, offset - min)
    } else {
        (0., 0.)
    };
    (range + most >= 0.5 && visible > 0.).then_some(Position {
        offset: scrolled + shift,
        max: range + most,
        visible: visible / zoomed.factor,
        viewport: visible,
        width,
    })
}

impl PageBars {
    pub(crate) fn of(
        tree: &ScrollTree,
        node: ExternalScrollId,
        zoomed: ZoomedView,
        view: DeviceSize,
        scale: f32,
    ) -> Option<Self> {
        let sizes = BarSizes::at_scale(scale);
        // A page that hides a bar has none there (`scrollbar-width`, `::-webkit-scrollbar`).
        // It scrolls as before.
        let wanted =
            |axis| position(tree, node, zoomed, axis).filter(|it| it.width != ScrollbarWidth::None);
        let vertical = wanted(Axis::Vertical);
        let horizontal = wanted(Axis::Horizontal);
        let bar = |position: Position, length: f32, other: bool| {
            // Two bars leave the corner free (SB8).
            let track = length - if other { sizes.zone } else { 0. };
            let seen = position.visible / (position.visible + position.max);
            let thumb = (track * seen)
                .round()
                .max(sizes.shortest_thumb)
                .min(track - 2. * sizes.line);
            let thin = position.width == ScrollbarWidth::Thin;
            (thumb > 0.).then_some(Bar { track, thumb, thin })
        };
        let bars = Self {
            sizes,
            view,
            vertical: vertical.and_then(|it| bar(it, view.height, horizontal.is_some())),
            horizontal: horizontal.and_then(|it| bar(it, view.width, vertical.is_some())),
        };
        (bars.vertical.is_some() || bars.horizontal.is_some()).then_some(bars)
    }

    pub(crate) fn bar(&self, axis: Axis) -> Option<Bar> {
        match axis {
            Axis::Vertical => self.vertical,
            Axis::Horizontal => self.horizontal,
        }
    }

    /// The bar whose zone holds this point of the `WebView`.
    pub(crate) fn zone_at(&self, point: DevicePoint) -> Option<Axis> {
        if point.x < 0. || point.y < 0. || point.x >= self.view.width || point.y >= self.view.height
        {
            return None;
        }
        if let Some(bar) = self.vertical &&
            point.x >= self.view.width - self.sizes.zone &&
            point.y < bar.track
        {
            return Some(Axis::Vertical);
        }
        if let Some(bar) = self.horizontal &&
            point.y >= self.view.height - self.sizes.zone &&
            point.x < bar.track
        {
            return Some(Axis::Horizontal);
        }
        None
    }

    /// Whether this point is so far beside the bar along `axis` that a drag goes back.
    fn far_beside(&self, axis: Axis, point: DevicePoint) -> bool {
        let (across, edge) = match axis {
            Axis::Vertical => (point.x, self.view.width),
            Axis::Horizontal => (point.y, self.view.height),
        };
        self.sizes
            .way_back
            .is_some_and(|far| across < edge - self.sizes.zone - far || across > edge + far)
    }

    /// How far the thumb can go.
    fn travel(&self, bar: Bar) -> f32 {
        (bar.track - bar.thumb - 2. * self.sizes.line).max(0.)
    }

    /// Where the thumb begins, from the top or the left, for a page that is here. It comes
    /// from the range of this moment, so the thumb ends exactly at the end of the track.
    pub(crate) fn thumb_start(&self, bar: Bar, position: Position) -> f32 {
        let part = (position.offset / position.max).clamp(0., 1.);
        (self.sizes.line + part * self.travel(bar)).round()
    }

    /// Whether the thumb of the bar along `axis` is at this point of its zone.
    fn on_thumb(&self, axis: Axis, position: Position, point: DevicePoint) -> bool {
        self.bar(axis).is_some_and(|bar| {
            let start = self.thumb_start(bar, position);
            (start..start + bar.thumb).contains(&axis.along(point))
        })
    }

    /// How many pixels of the page one pixel of the pointer stands for.
    fn ratio(&self, axis: Axis, position: Position) -> f32 {
        match self.bar(axis).map(|bar| self.travel(bar)) {
            Some(travel) if travel > 0. => position.max / travel,
            _ => 0.,
        }
    }
}

/// A thumb that is held.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Drag {
    pub axis: Axis,
    pub pipeline_id: PipelineId,
    /// Where the pointer is now, along the bar.
    pointer: f32,
    /// The pointer and the page from which the drag goes on.
    anchor_pointer: f32,
    anchor_offset: f32,
    /// What the last step found and left, to see that something else moved the page.
    applied_pointer: f32,
    applied_offset: f32,
    ratio: f32,
    /// Where the page was when the thumb was taken.
    origin: f32,
    /// The pointer is far beside the bar: the page is at `origin` meanwhile (SB4).
    away: bool,
    /// The last step put the page at `origin`.
    went_back: bool,
    /// The button is up. The last place of the pointer is still to be applied.
    released: bool,
}

impl Drag {
    /// The offset for where the pointer is. A page that something else moved, or that
    /// changed its length, does not jump: the drag goes on from where page and pointer
    /// were (SB5). Otherwise the thumb stays under the pointer, also beyond the ends (SB4).
    ///
    /// While the pointer is far beside the bar, the page is where the drag began; the drag
    /// itself is kept, and goes on from it when the pointer is near again.
    fn offset(&mut self, position: Position, ratio: f32) -> f32 {
        if self.away {
            self.went_back = true;
            return self.origin.clamp(0., position.max);
        }
        // The sum of the page's scroll and the view's shift is not exact to the last digit.
        // A page that went back was moved by the drag itself.
        let moved = !std::mem::take(&mut self.went_back) &&
            (position.offset - self.applied_offset).abs() > 0.05;
        if moved || ratio != self.ratio {
            self.anchor_pointer = self.applied_pointer;
            self.anchor_offset = if moved {
                position.offset
            } else {
                self.applied_offset
            };
            self.ratio = ratio;
        }
        let offset = (self.anchor_offset + (self.pointer - self.anchor_pointer) * self.ratio)
            .clamp(0., position.max);
        self.applied_pointer = self.pointer;
        self.applied_offset = offset;
        offset
    }
}

/// A press on the track that is held (SB6).
#[derive(Clone, Copy, Debug)]
struct Track {
    axis: Axis,
    pipeline_id: PipelineId,
    /// Where the pointer is now, along the bar.
    pointer: f32,
    /// Towards the end of the page: the side of the thumb that the press was on. The page
    /// never turns round.
    forward: bool,
    /// When the next step is due. `None` until the first.
    next: Option<Instant>,
    /// The button is up. The first step is still taken.
    released: bool,
}

/// What a press on the track asks for now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct TrackStep {
    /// Move the page along this axis as a Page Down or Page Up key does: by so much, and
    /// as a key that is held (`true`) or pressed.
    pub by: Option<(Axis, f32, bool)>,
    /// Ask again after this long.
    pub wait: Option<Duration>,
}

/// What the pointer does with the bars of one `WebView`.
#[derive(Default)]
pub(crate) struct BarPointer {
    /// The bar in whose zone the pointer is.
    hover: Option<Axis>,
    drag: Option<Drag>,
    track: Option<Track>,
    /// Whether Shift is held, as the keys that the `WebView` was given say.
    pub(crate) shift: bool,
    /// The buttons that were pressed in a zone: their release is not the page's either.
    taken: Vec<MouseButton>,
    /// Whether the picture of the bars is no longer right.
    changed: bool,
}

/// What an event of the pointer means for the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Taken {
    /// It is the page's.
    No,
    /// It is the bar's.
    Yes,
    /// It is the bar's, and with it the pointer leaves the page.
    YesAndLeaves,
}

impl BarPointer {
    fn set_hover(&mut self, hover: Option<Axis>) {
        if self.hover != hover {
            self.hover = hover;
            self.changed = true;
        }
    }

    /// Whether the pointer is the bar's and not the page's.
    pub(crate) fn has_the_pointer(&self) -> bool {
        self.hover.is_some() || self.is_held()
    }

    /// Whether a press on a thumb or on a track is held.
    fn is_held(&self) -> bool {
        self.drag.is_some_and(|drag| !drag.released) ||
            self.track.is_some_and(|track| !track.released)
    }

    /// Whether a thumb is held.
    pub(crate) fn is_dragging(&self) -> bool {
        self.drag.is_some_and(|drag| !drag.released)
    }

    fn entering(&mut self, axis: Axis) -> Taken {
        let was_the_pages = !self.has_the_pointer();
        self.set_hover(Some(axis));
        if was_the_pages {
            Taken::YesAndLeaves
        } else {
            Taken::Yes
        }
    }

    /// The pointer moved. `page_holds` says that a button that was pressed on the page is
    /// still down: the drag that began there goes on through the zone.
    pub(crate) fn moved(
        &mut self,
        bars: Option<PageBars>,
        point: DevicePoint,
        page_holds: bool,
    ) -> Taken {
        if let Some(drag) = self.drag.as_mut().filter(|drag| !drag.released) {
            drag.pointer = drag.axis.along(point);
            drag.away = bars.is_some_and(|bars| bars.far_beside(drag.axis, point));
            return Taken::Yes;
        }
        if let Some(track) = self.track.as_mut().filter(|track| !track.released) {
            track.pointer = track.axis.along(point);
            return Taken::Yes;
        }
        match bars.and_then(|bars| bars.zone_at(point)) {
            Some(axis) if !page_holds => self.entering(axis),
            _ => {
                self.set_hover(None);
                Taken::No
            },
        }
    }

    /// A button went down.
    #[expect(clippy::too_many_arguments)]
    pub(crate) fn pressed(
        &mut self,
        bars: Option<PageBars>,
        tree: Option<&ScrollTree>,
        zoomed: ZoomedView,
        pipeline_id: Option<PipelineId>,
        button: MouseButton,
        point: DevicePoint,
        page_holds: bool,
    ) -> Taken {
        // A button of which the release was never heard.
        self.taken.retain(|taken| *taken != button);
        if button == MouseButton::Primary {
            self.let_go();
        }
        // A second button during a drag, or while the track is held.
        if self.is_held() {
            self.taken.push(button);
            return Taken::Yes;
        }
        let zone = bars.and_then(|bars| bars.zone_at(point));
        let (Some(bars), Some(axis), false) = (bars, zone, page_holds) else {
            return Taken::No;
        };
        self.taken.push(button);
        let taken = self.entering(axis);
        if button == MouseButton::Primary &&
            let (Some(tree), Some(pipeline_id)) = (tree, pipeline_id) &&
            let Some(position) = position(tree, root_node(pipeline_id), zoomed, axis) &&
            let Some(bar) = bars.bar(axis)
        {
            let pointer = axis.along(point);
            let on_thumb = bars.on_thumb(axis, position, point);
            if on_thumb || self.shift {
                // With Shift the thumb comes to the pointer at once: it is taken as if by
                // its middle, and so its middle goes where the pointer is (SB6).
                let anchor = if on_thumb {
                    pointer
                } else {
                    bars.thumb_start(bar, position) + bar.thumb / 2.
                };
                self.drag = Some(Drag {
                    axis,
                    pipeline_id,
                    pointer,
                    anchor_pointer: anchor,
                    anchor_offset: position.offset,
                    applied_pointer: anchor,
                    applied_offset: position.offset,
                    ratio: bars.ratio(axis, position),
                    origin: position.offset,
                    away: false,
                    went_back: false,
                    released: false,
                });
            } else {
                self.track = Some(Track {
                    axis,
                    pipeline_id,
                    pointer,
                    forward: pointer >= bars.thumb_start(bar, position),
                    next: None,
                    released: false,
                });
            }
            self.changed = true;
        }
        taken
    }

    fn let_go(&mut self) {
        let drag = self.drag.take().is_some();
        let track = self.track.take().is_some();
        self.changed |= drag || track;
    }

    /// A button went up.
    pub(crate) fn released(
        &mut self,
        bars: Option<PageBars>,
        button: MouseButton,
        point: DevicePoint,
    ) -> Taken {
        let Some(index) = self.taken.iter().position(|taken| *taken == button) else {
            return Taken::No;
        };
        self.taken.remove(index);
        if button == MouseButton::Primary &&
            let Some(drag) = self.drag.as_mut()
        {
            drag.pointer = drag.axis.along(point);
            drag.away = bars.is_some_and(|bars| bars.far_beside(drag.axis, point));
            drag.released = true;
            self.changed = true;
        }
        if button == MouseButton::Primary &&
            let Some(track) = self.track.as_mut()
        {
            track.released = true;
        }
        if !self.is_held() {
            self.set_hover(bars.and_then(|bars| bars.zone_at(point)));
        }
        Taken::Yes
    }

    /// The pointer left the `WebView`. A drag goes on (SB4).
    pub(crate) fn left_view(&mut self) -> Taken {
        if self.is_held() {
            return Taken::Yes;
        }
        self.set_hover(None);
        Taken::No
    }

    /// The release of a press will not come: a drag ends where it is.
    pub(crate) fn cancel(&mut self) {
        if self.is_held() {
            self.let_go();
        }
        self.set_hover(None);
    }

    /// Forget all: the `WebView` is hidden.
    pub(crate) fn reset(&mut self) {
        *self = Self {
            shift: self.shift,
            ..Self::default()
        };
    }

    /// What a press on the track asks for at `now`. The first step is due at once, the next
    /// after [`HELD_DELAY`]; none where the thumb is under the pointer or the page has ended.
    /// `on_the_way` is how far the page still glides: the thumb is taken as it will be then.
    pub(crate) fn track_step(
        &mut self,
        bars: Option<PageBars>,
        tree: Option<&ScrollTree>,
        zoomed: ZoomedView,
        pipeline_id: Option<PipelineId>,
        on_the_way: LayoutVector2D,
        now: Instant,
    ) -> TrackStep {
        let Some(mut track) = self.track else {
            return TrackStep::default();
        };
        let first = track.next.is_none();
        if !first && track.released {
            self.track = None;
            return TrackStep::default();
        }
        if track.next.is_some_and(|next| now < next) {
            return TrackStep::default();
        }
        let found = bars
            .zip(tree)
            .filter(|_| pipeline_id == Some(track.pipeline_id))
            .and_then(|(bars, tree)| {
                let position = position(tree, root_node(track.pipeline_id), zoomed, track.axis)?;
                Some((bars, bars.bar(track.axis)?, position))
            });
        let Some((bars, bar, mut position)) = found else {
            self.let_go();
            return TrackStep::default();
        };
        position.offset = (position.offset +
            match track.axis {
                Axis::Vertical => on_the_way.y,
                Axis::Horizontal => on_the_way.x,
            })
        .clamp(0., position.max);
        let start = bars.thumb_start(bar, position);
        let more = if track.forward {
            track.pointer >= start + bar.thumb && position.offset < position.max - 0.5
        } else {
            track.pointer < start && position.offset > 0.5
        };
        let step = page_scroll_distance(position.viewport);
        let by = (first || more).then_some((
            track.axis,
            if track.forward { step } else { -step },
            !first,
        ));
        if track.released {
            self.track = None;
            return TrackStep { by, wait: None };
        }
        let wait = if first { HELD_DELAY } else { HELD_INTERVAL };
        track.next = Some(now + wait);
        self.track = Some(track);
        TrackStep {
            by,
            wait: Some(wait),
        }
    }

    /// How far the drag moves the view now, along the drag's axis and in pixels of the
    /// page. Ends a drag that was let go or whose bar is gone.
    pub(crate) fn drag_step(
        &mut self,
        bars: Option<PageBars>,
        tree: Option<&ScrollTree>,
        zoomed: ZoomedView,
        pipeline_id: Option<PipelineId>,
    ) -> Option<(Axis, f32)> {
        let mut drag = self.drag?;
        let (Some(bars), Some(tree)) = (bars, tree) else {
            self.let_go();
            return None;
        };
        let Some(position) = position(tree, root_node(drag.pipeline_id), zoomed, drag.axis)
            .filter(|_| pipeline_id == Some(drag.pipeline_id))
        else {
            self.let_go();
            return None;
        };
        let offset = drag.offset(position, bars.ratio(drag.axis, position));
        if drag.released {
            self.let_go();
        } else {
            self.drag = Some(drag);
        }
        (offset != position.offset).then_some((drag.axis, offset - position.offset))
    }

    /// Whether the picture of the bars has to be made again, since this was last asked.
    pub(crate) fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// Whether the thumb along `axis` is shown wide, and whether it is held.
    pub(crate) fn look(&self, axis: Axis) -> (bool, bool) {
        let held = self
            .drag
            .is_some_and(|drag| !drag.released && drag.axis == axis);
        (held || self.hover == Some(axis), held)
    }
}

/// The numbers of the bindings of the bars of one `WebView`: a block that its painter keeps
/// free for it.
#[derive(Clone, Copy)]
pub(crate) struct BarKeys(pub u64);

/// How many numbers [`BarKeys`] takes.
pub(crate) const BAR_KEYS: u64 = 12;

/// The colours of a bar that have a binding each.
#[derive(Clone, Copy)]
enum Part {
    Track = 1,
    RestLine,
    RestThumb,
    WideLine,
    WideThumb,
}

impl BarKeys {
    fn number(self, axis: Axis, part: u64) -> u64 {
        self.0 + axis as u64 * (BAR_KEYS / 2) + part
    }

    fn transform(self, axis: Axis) -> PropertyBindingKey<LayoutTransform> {
        PropertyBindingKey::new(self.number(axis, 0))
    }

    fn colour(self, axis: Axis, part: Part) -> PropertyBindingKey<ColorF> {
        PropertyBindingKey::new(self.number(axis, part as u64))
    }
}

fn grey(value: u8, alpha: f32) -> ColorF {
    let value = f32::from(value) / 255.;
    ColorF::new(value, value, value, alpha)
}

/// The colour of a part of the bar along `axis` now.
fn colour(pointer: &BarPointer, style: ScrollBarStyle, axis: Axis, part: Part) -> ColorF {
    let (pointed_at, held) = pointer.look(axis);
    let wide = pointed_at || style.wide;
    let shown = |yes: bool| if yes { 1. } else { 0. };
    // A contrast theme: its two colours, always wide, and no line round the thumb.
    if let Some(theme) = style.contrast {
        let opaque = |[red, green, blue]: [u8; 3]| {
            let part = |value: u8| f32::from(value) / 255.;
            ColorF::new(part(red), part(green), part(blue), 1.)
        };
        return match part {
            Part::Track => opaque(theme.track),
            Part::WideThumb => opaque(theme.thumb),
            Part::RestLine | Part::RestThumb | Part::WideLine => ColorF::TRANSPARENT,
        };
    }
    match part {
        Part::Track => grey(TRACK, TRACK_ALPHA * shown(pointed_at)),
        Part::RestLine => grey(0xff, shown(!wide)),
        Part::RestThumb => grey(THUMB, shown(!wide)),
        Part::WideLine => grey(0xff, shown(wide)),
        Part::WideThumb => grey(if held { THUMB_HELD } else { THUMB }, shown(wide)),
    }
}

/// How far the thumb is from where the display list has it.
fn thumb_transform(
    bars: &PageBars,
    bar: Bar,
    axis: Axis,
    tree: &ScrollTree,
    node: ExternalScrollId,
    zoomed: ZoomedView,
) -> LayoutTransform {
    let start = position(tree, node, zoomed, axis)
        .map_or(bars.sizes.line, |position| bars.thumb_start(bar, position));
    match axis {
        Axis::Vertical => LayoutTransform::translation(0., start, 0.),
        Axis::Horizontal => LayoutTransform::translation(start, 0., 0.),
    }
}

/// The values that the bindings of the bars have now. Every transaction that moves the page
/// has to carry them.
#[expect(clippy::too_many_arguments)]
pub(crate) fn values(
    bars: &PageBars,
    keys: BarKeys,
    pointer: &BarPointer,
    style: ScrollBarStyle,
    tree: &ScrollTree,
    node: ExternalScrollId,
    zoomed: ZoomedView,
    transforms: &mut Vec<PropertyValue<LayoutTransform>>,
    colours: &mut Vec<PropertyValue<ColorF>>,
) {
    for axis in Axis::ALL {
        let Some(bar) = bars.bar(axis) else {
            continue;
        };
        transforms.push(PropertyValue {
            key: keys.transform(axis),
            value: thumb_transform(bars, bar, axis, tree, node, zoomed),
        });
        for part in [
            Part::Track,
            Part::RestLine,
            Part::RestThumb,
            Part::WideLine,
            Part::WideThumb,
        ] {
            colours.push(PropertyValue {
                key: keys.colour(axis, part),
                value: colour(pointer, style, axis, part),
            });
        }
    }
}

/// Put the bars into `Paint`'s own display list, over the page that is at `origin`.
#[expect(clippy::too_many_arguments)]
pub(crate) fn build(
    builder: &mut DisplayListBuilder,
    root: SpatialId,
    clip_chain: ClipChainId,
    origin: LayoutPoint,
    bars: &PageBars,
    keys: BarKeys,
    pointer: &BarPointer,
    style: ScrollBarStyle,
    tree: &ScrollTree,
    node: ExternalScrollId,
    zoomed: ZoomedView,
) {
    // WebRender keeps this in tiles of its own, so the page's are not drawn again for it.
    builder.push_stacking_context(
        root,
        PrimitiveFlags::IS_SCROLLBAR_CONTAINER,
        None,
        TransformStyle::Flat,
        MixBlendMode::Normal,
        &[],
        &[],
        RasterSpace::Screen,
        StackingContextFlags::empty(),
        None,
    );
    let sizes = bars.sizes;
    let (right, bottom) = (origin.x + bars.view.width, origin.y + bars.view.height);
    for axis in Axis::ALL {
        let Some(bar) = bars.bar(axis) else {
            continue;
        };
        // A rectangle of the bar: from `start` along it, and `inwards` from the edge.
        let rect = |start: f32, length: f32, inwards: f32, width: f32| {
            let (corner, size) = match axis {
                Axis::Vertical => (
                    LayoutPoint::new(right - inwards - width, origin.y + start),
                    LayoutSize::new(width, length),
                ),
                Axis::Horizontal => (
                    LayoutPoint::new(origin.x + start, bottom - inwards - width),
                    LayoutSize::new(length, width),
                ),
            };
            LayoutRect::from_origin_and_size(corner, size)
        };
        let track = rect(0., bar.track, 0., sizes.zone);
        builder.push_rect_with_animation(
            &CommonItemProperties::new(
                track,
                SpaceAndClipInfo {
                    spatial_id: root,
                    clip_chain_id: clip_chain,
                },
            ),
            track,
            PropertyBinding::Binding(
                keys.colour(axis, Part::Track),
                colour(pointer, style, axis, Part::Track),
            ),
        );

        let thumb_frame = builder.push_reference_frame(
            LayoutPoint::zero(),
            root,
            TransformStyle::Flat,
            PropertyBinding::Binding(
                keys.transform(axis),
                thumb_transform(bars, bar, axis, tree, node, zoomed),
            ),
            ReferenceFrameKind::Transform {
                is_2d_scale_translation: true,
                should_snap: true,
                paired_with_perspective: false,
            },
        );
        let line = sizes.line;
        let wide = if bar.thin {
            sizes.thumb_wide_thin
        } else {
            sizes.thumb_wide
        };
        for (width, line_part, thumb_part) in [
            (sizes.thumb_rest, Part::RestLine, Part::RestThumb),
            (wide, Part::WideLine, Part::WideThumb),
        ] {
            // The line first, and the thumb on it.
            let shapes = [
                (
                    rect(
                        -line,
                        bar.thumb + 2. * line,
                        sizes.edge - line,
                        width + 2. * line,
                    ),
                    width / 2. + line,
                    line_part,
                ),
                (
                    rect(0., bar.thumb, sizes.edge, width),
                    width / 2.,
                    thumb_part,
                ),
            ];
            for (shape, radius, part) in shapes {
                let clip = builder.define_clip_rounded_rect(
                    thumb_frame,
                    ComplexClipRegion {
                        rect: shape,
                        radii: BorderRadius::uniform(radius),
                        mode: ClipMode::Clip,
                    },
                );
                let clip = builder.define_clip_chain(Some(clip_chain), [clip]);
                builder.push_rect_with_animation(
                    &CommonItemProperties::new(
                        shape,
                        SpaceAndClipInfo {
                            spatial_id: thumb_frame,
                            clip_chain_id: clip,
                        },
                    ),
                    shape,
                    PropertyBinding::Binding(
                        keys.colour(axis, part),
                        colour(pointer, style, axis, part),
                    ),
                );
            }
        }
        builder.pop_reference_frame();
    }
    builder.pop_stacking_context();
}

#[cfg(test)]
mod tests {
    use embedder_traits::ScrollBarColours;
    use paint_api::display_list::{
        AxesScrollSensitivity, ScrollableNodeInfo, ScrollbarWidths, TouchAction,
    };
    use servo_base::id::{PipelineNamespace, PipelineNamespaceId};
    use webrender_api::units::LayoutVector2D;

    use super::*;

    fn pipeline() -> PipelineId {
        PipelineNamespace::install(PipelineNamespaceId(1));
        PipelineId::new()
    }

    /// A page of `content` seen through 500 by 500 pixels.
    fn tree(pipeline_id: PipelineId, content: (f32, f32), offset: f32) -> ScrollTree {
        let mut tree = ScrollTree::default();
        let all = ScrollType::InputEvents | ScrollType::Script;
        tree.add_scroll_tree_node(
            None,
            SpatialTreeNodeInfo::Scroll(ScrollableNodeInfo {
                external_id: root_node(pipeline_id),
                content_rect: LayoutRect::from_size(LayoutSize::new(content.0, content.1)),
                clip_rect: LayoutRect::from_size(LayoutSize::new(500., 500.)),
                scroll_sensitivity: AxesScrollSensitivity { x: all, y: all },
                touch_action: TouchAction::Auto,
                scrollbar_widths: Default::default(),
                offset: LayoutVector2D::new(0., offset),
                offset_changed: Default::default(),
            }),
        );
        tree
    }

    fn bars(tree: &ScrollTree, pipeline_id: PipelineId, scale: f32) -> Option<PageBars> {
        zoomed_bars(tree, pipeline_id, ZoomedView::NONE, scale)
    }

    fn zoomed_bars(
        tree: &ScrollTree,
        pipeline_id: PipelineId,
        zoomed: ZoomedView,
        scale: f32,
    ) -> Option<PageBars> {
        PageBars::of(
            tree,
            root_node(pipeline_id),
            zoomed,
            DeviceSize::new(500., 500.),
            scale,
        )
    }

    #[test]
    fn the_sizes_are_those_of_the_design() {
        let table = [
            (1., [14., 4., 8., 3., 32., 1.]),
            (1.25, [18., 5., 10., 4., 40., 1.]),
            (1.5, [21., 6., 12., 5., 48., 2.]),
            (1.75, [25., 7., 14., 5., 56., 2.]),
            (2., [28., 8., 16., 6., 64., 2.]),
        ];
        for (scale, expected) in table {
            let it = BarSizes::at_scale(scale);
            assert_eq!(
                [
                    it.zone,
                    it.thumb_rest,
                    it.thumb_wide,
                    it.edge,
                    it.shortest_thumb,
                    it.line
                ],
                expected,
                "at {scale}"
            );
        }
    }

    #[test]
    fn there_is_a_bar_only_where_the_person_has_something_to_scroll() {
        let page = pipeline();
        assert_eq!(bars(&tree(page, (500., 500.), 0.), page, 1.), None);

        let tall = bars(&tree(page, (500., 2000.), 0.), page, 1.).unwrap();
        assert_eq!(
            tall.vertical,
            Some(Bar {
                track: 500.,
                thumb: 125.,
                thin: false
            })
        );
        assert_eq!(tall.horizontal, None);

        let both = bars(&tree(page, (1000., 100_000.), 0.), page, 1.).unwrap();
        // The corner is free, and the thumb is not shorter than 32 pixels.
        assert_eq!(
            both.vertical,
            Some(Bar {
                track: 486.,
                thumb: 32.,
                thin: false
            })
        );
        assert_eq!(
            both.horizontal,
            Some(Bar {
                track: 486.,
                thumb: 243.,
                thin: false
            })
        );
        assert_eq!(
            both.zone_at(DevicePoint::new(486., 100.)),
            Some(Axis::Vertical)
        );
        assert_eq!(both.zone_at(DevicePoint::new(485., 100.)), None);
        assert_eq!(
            both.zone_at(DevicePoint::new(100., 486.)),
            Some(Axis::Horizontal)
        );
        assert_eq!(both.zone_at(DevicePoint::new(490., 490.)), None);
        assert_eq!(both.zone_at(DevicePoint::new(500., 100.)), None);

        let mut hidden = tree(page, (500., 2000.), 0.);
        let SpatialTreeNodeInfo::Scroll(ref mut info) = hidden.nodes[0].info else {
            unreachable!()
        };
        info.scroll_sensitivity.y = ScrollType::Script;
        assert_eq!(bars(&hidden, page, 1.), None);
    }

    /// A page of 1,000 by 2,000 pixels that says this about its two bars.
    fn wanting(
        page: PipelineId,
        vertical: ScrollbarWidth,
        horizontal: ScrollbarWidth,
    ) -> ScrollTree {
        let mut tree = tree(page, (1000., 2000.), 0.);
        let SpatialTreeNodeInfo::Scroll(ref mut info) = tree.nodes[0].info else {
            unreachable!()
        };
        info.scrollbar_widths = ScrollbarWidths {
            vertical,
            horizontal,
        };
        tree
    }

    #[test]
    fn a_page_can_ask_for_a_thin_bar_or_none() {
        use ScrollbarWidth::{Auto, None as Hidden, Thin};

        let page = pipeline();
        let of = |vertical, horizontal| bars(&wanting(page, vertical, horizontal), page, 1.);
        let seen = |bar: Option<Bar>| bar.map(|bar| (bar.track, bar.thin));

        let thin = of(Thin, Thin).unwrap();
        assert_eq!(seen(thin.vertical), Some((486., true)));
        assert_eq!(seen(thin.horizontal), Some((486., true)));
        // The zone is that of every page.
        assert_eq!(
            thin.zone_at(DevicePoint::new(486., 100.)),
            Some(Axis::Vertical)
        );
        assert_ne!(Some(thin), of(Auto, Auto));

        // Without one bar the other has its whole edge.
        let upright = of(Auto, Hidden).unwrap();
        assert_eq!(seen(upright.vertical), Some((500., false)));
        assert_eq!(upright.horizontal, None);
        assert_eq!(upright.zone_at(DevicePoint::new(100., 495.)), None);
        let lying = of(Hidden, Auto).unwrap();
        assert_eq!(lying.vertical, None);
        assert_eq!(seen(lying.horizontal), Some((500., false)));

        assert_eq!(of(Hidden, Hidden), None);
    }

    #[test]
    fn the_thumb_ends_at_the_end_of_the_track() {
        let page = pipeline();
        let at_end = tree(page, (500., 2000.), 1500.);
        let bars = bars(&at_end, page, 1.).unwrap();
        let bar = bars.vertical.unwrap();
        let position =
            position(&at_end, root_node(page), ZoomedView::NONE, Axis::Vertical).unwrap();
        assert_eq!(bars.thumb_start(bar, position) + bar.thumb, 499.);
    }

    /// Where a drag that was given this pointer puts a page that is at `offset`.
    fn step(pointer: &mut BarPointer, page: PipelineId, content: f32, offset: f32, to: f32) -> f32 {
        let tree = tree(page, (500., content), offset);
        let bars = bars(&tree, page, 1.);
        pointer.moved(bars, DevicePoint::new(495., to), false);
        pointer
            .drag_step(bars, Some(&tree), ZoomedView::NONE, Some(page))
            .map_or(offset, |(_, by)| offset + by)
    }

    #[test]
    fn the_thumb_stays_under_the_pointer_and_a_page_that_grows_does_not_jump() {
        let page = pipeline();
        let start = tree(page, (500., 2000.), 0.);
        let mut pointer = BarPointer::default();
        let taken = pointer.pressed(
            bars(&start, page, 1.),
            Some(&start),
            ZoomedView::NONE,
            Some(page),
            MouseButton::Primary,
            DevicePoint::new(495., 10.),
            false,
        );
        assert_eq!(taken, Taken::YesAndLeaves);

        // The thumb of 125 pixels goes 373, for a range of 1500.
        let ratio = 1500. / 373.;
        let near = |a: f32, b: f32| assert!((a - b).abs() < 0.01, "{a} is not {b}");
        near(step(&mut pointer, page, 2000., 0., 110.), 100. * ratio);
        // Beyond the end and back: the thumb comes back when the pointer is there again.
        near(step(&mut pointer, page, 2000., 100. * ratio, 900.), 1500.);
        near(step(&mut pointer, page, 2000., 1500., 110.), 100. * ratio);
        // The page gets longer while the pointer stands.
        near(
            step(&mut pointer, page, 4000., 100. * ratio, 110.),
            100. * ratio,
        );
        // Something else moves the page, and the drag goes on from there.
        let moved = step(&mut pointer, page, 4000., 1000., 111.);
        assert!(moved > 1000. && moved < 1020., "{moved}");
    }

    #[test]
    fn zoomed_in_the_bar_shows_the_whole_way() {
        let page = pipeline();
        let tall = tree(page, (500., 2000.), 1500.);
        // Twice as large: half of the viewport is seen, and the view can be moved by half.
        let zoomed = ZoomedView {
            factor: 2.,
            shift: (0., 100.),
            most: (250., 250.),
        };
        let it = position(&tall, root_node(page), zoomed, Axis::Vertical).unwrap();
        assert_eq!((it.offset, it.max, it.visible), (1600., 1750., 250.));
        // A page that fits has two bars when it is zoomed, and one that forbids too.
        let mut fits = tree(page, (500., 500.), 0.);
        let SpatialTreeNodeInfo::Scroll(ref mut info) = fits.nodes[0].info else {
            unreachable!()
        };
        info.scroll_sensitivity.y = ScrollType::Script;
        let bars = zoomed_bars(&fits, page, zoomed, 1.).unwrap();
        assert!(bars.vertical.is_some() && bars.horizontal.is_some());
    }

    #[test]
    fn a_press_on_the_track_or_by_another_button_drags_nothing() {
        let page = pipeline();
        let tall = tree(page, (500., 2000.), 0.);
        for (button, y) in [(MouseButton::Primary, 400.), (MouseButton::Secondary, 10.)] {
            let mut pointer = BarPointer::default();
            let bars = bars(&tall, page, 1.);
            let point = DevicePoint::new(495., y);
            let taken = pointer.pressed(
                bars,
                Some(&tall),
                ZoomedView::NONE,
                Some(page),
                button,
                point,
                false,
            );
            assert_eq!(taken, Taken::YesAndLeaves);
            pointer.moved(bars, DevicePoint::new(495., y + 50.), false);
            assert_eq!(
                pointer.drag_step(bars, Some(&tall), ZoomedView::NONE, Some(page)),
                None
            );
            assert_eq!(pointer.released(bars, button, point), Taken::Yes);
        }
    }

    /// A press at this place along the bar of a page of 2,000 pixels that is at `offset`.
    fn press_at(pointer: &mut BarPointer, page: PipelineId, offset: f32, y: f32) {
        let tree = tree(page, (500., 2000.), offset);
        pointer.pressed(
            bars(&tree, page, 1.),
            Some(&tree),
            ZoomedView::NONE,
            Some(page),
            MouseButton::Primary,
            DevicePoint::new(495., y),
            false,
        );
    }

    /// What the held track asks for, with the page at `offset` and `ahead` still to glide.
    fn track(
        pointer: &mut BarPointer,
        page: PipelineId,
        offset: f32,
        ahead: f32,
        now: Instant,
    ) -> TrackStep {
        let tree = tree(page, (500., 2000.), offset);
        pointer.track_step(
            bars(&tree, page, 1.),
            Some(&tree),
            ZoomedView::NONE,
            Some(page),
            LayoutVector2D::new(0., ahead),
            now,
        )
    }

    #[test]
    fn a_held_track_goes_on_until_the_thumb_is_under_the_pointer() {
        let page = pipeline();
        let start = Instant::now();
        let at = |milliseconds| start + Duration::from_millis(milliseconds);
        let mut pointer = BarPointer::default();
        press_at(&mut pointer, page, 0., 300.);
        // The distance of Page Down in a viewport of 500 pixels, at once.
        let first = track(&mut pointer, page, 0., 0., at(0));
        assert_eq!(first.by, Some((Axis::Vertical, 348., false)));
        assert_eq!(first.wait, Some(HELD_DELAY));
        assert_eq!(
            track(&mut pointer, page, 348., 0., at(249)),
            TrackStep::default()
        );
        let second = track(&mut pointer, page, 348., 0., at(250));
        assert_eq!(second.by, Some((Axis::Vertical, 348., true)));
        assert_eq!(second.wait, Some(HELD_INTERVAL));
        // At 696 the thumb of 125 pixels begins at 174 and ends at 299.
        assert!(track(&mut pointer, page, 696., 0., at(350)).by.is_some());
        // With what is still to glide the thumb is under the pointer.
        assert_eq!(track(&mut pointer, page, 500., 544., at(450)).by, None);
        assert_eq!(track(&mut pointer, page, 1044., 0., at(550)).by, None);
        // The page does not turn round for a pointer on the other side of the thumb.
        pointer.moved(None, DevicePoint::new(495., 5.), false);
        assert_eq!(track(&mut pointer, page, 1044., 0., at(650)).by, None);
        // A pointer that goes on is followed, up to the end of the page.
        pointer.moved(None, DevicePoint::new(495., 499.), false);
        assert!(track(&mut pointer, page, 1044., 0., at(750)).by.is_some());
        assert_eq!(track(&mut pointer, page, 1500., 0., at(850)).by, None);
        // Let go: no further step and nothing more to wait for.
        pointer.released(None, MouseButton::Primary, DevicePoint::new(495., 499.));
        assert_eq!(
            track(&mut pointer, page, 1044., 0., at(950)),
            TrackStep::default()
        );
    }

    #[test]
    fn a_press_that_is_let_go_at_once_takes_its_one_step() {
        let page = pipeline();
        let now = Instant::now();
        let mut pointer = BarPointer::default();
        press_at(&mut pointer, page, 1500., 10.);
        pointer.released(None, MouseButton::Primary, DevicePoint::new(495., 10.));
        let step = track(&mut pointer, page, 1500., 0., now);
        assert_eq!(step.by, Some((Axis::Vertical, -348., false)));
        assert_eq!(step.wait, None);
        assert_eq!(
            track(&mut pointer, page, 1152., 0., now + HELD_DELAY),
            TrackStep::default()
        );
    }

    /// Where the drag of a thumb that was taken at (495, `from`) of a page at `offset` puts
    /// it for each of these places of the pointer. The page of 2,000 pixels becomes
    /// `content` long after the first.
    fn drags(
        page: PipelineId,
        way_back: Option<f32>,
        offset: f32,
        from: f32,
        content: f32,
        places: &[(f32, f32)],
    ) -> Vec<f32> {
        let mut pointer = BarPointer::default();
        press_at(&mut pointer, page, offset, from);
        let mut offset = offset;
        places
            .iter()
            .enumerate()
            .map(|(index, &(x, y))| {
                let tree = tree(
                    page,
                    (500., if index == 0 { 2000. } else { content }),
                    offset,
                );
                let mut bars = bars(&tree, page, 1.).unwrap();
                bars.sizes.way_back = way_back;
                pointer.moved(Some(bars), DevicePoint::new(x, y), false);
                if let Some((_, by)) =
                    pointer.drag_step(Some(bars), Some(&tree), ZoomedView::NONE, Some(page))
                {
                    offset += by;
                }
                offset
            })
            .collect()
    }

    fn near(seen: &[f32], expected: &[f32]) {
        assert!(
            seen.len() == expected.len() &&
                seen.iter().zip(expected).all(|(a, b)| (a - b).abs() < 0.1),
            "{seen:?} is not {expected:?}"
        );
    }

    #[test]
    fn far_beside_the_bar_the_page_is_back_where_the_drag_began() {
        let page = pipeline();
        let ratio = 1500. / 373.;
        let page_at = 100. + 100. * ratio;
        // 120 pixels beside the zone, which begins at 486, and beside the window.
        let places = [
            (495., 140.),
            (365., 140.),
            (366., 140.),
            (621., 140.),
            (620., 140.),
        ];
        near(
            &drags(page, Some(120.), 100., 40., 2000., &places),
            &[page_at, 100., page_at, 100., page_at],
        );
        near(&drags(page, None, 100., 40., 2000., &places), &[page_at; 5]);
    }

    #[test]
    fn a_page_that_grows_while_it_is_back_goes_on_from_where_the_drag_was() {
        let page = pipeline();
        let ratio = 1500. / 373.;
        let page_at = 100. + 100. * ratio;
        near(
            &drags(
                page,
                Some(120.),
                100.,
                40.,
                4000.,
                &[(495., 140.), (100., 140.), (495., 140.)],
            ),
            &[page_at, 100., page_at],
        );
    }

    #[test]
    fn with_shift_the_thumb_comes_to_the_pointer() {
        let page = pipeline();
        let tall = tree(page, (500., 2000.), 0.);
        let bars = bars(&tall, page, 1.);
        let mut pointer = BarPointer {
            shift: true,
            ..Default::default()
        };
        press_at(&mut pointer, page, 0., 300.);
        assert!(pointer.is_dragging());
        let (_, by) = pointer
            .drag_step(bars, Some(&tall), ZoomedView::NONE, Some(page))
            .unwrap();
        // The middle of the thumb of 125 pixels is at 300, so it begins 236.5 down.
        near(&[by], &[236.5 * 1500. / 373.]);
        pointer.reset();
        assert!(pointer.shift);
    }

    #[test]
    fn the_wishes_of_the_system_change_the_colours() {
        let mut pointer = BarPointer::default();
        let seen = |pointer: &BarPointer, style| {
            [
                Part::Track,
                Part::RestLine,
                Part::RestThumb,
                Part::WideLine,
                Part::WideThumb,
            ]
            .map(|part| colour(pointer, style, Axis::Vertical, part))
        };
        let clear = ColorF::TRANSPARENT;
        let (white, thumb) = (grey(0xff, 1.), grey(THUMB, 1.));
        let [track, rest_line, rest, wide_line, wide] = seen(&pointer, ScrollBarStyle::default());
        assert_eq!((track.a, rest_line, rest), (0., white, thumb));
        assert_eq!((wide_line.a, wide.a), (0., 0.));

        // "Always show scrollbars": wide, and the track still only under the pointer.
        let always = ScrollBarStyle {
            wide: true,
            contrast: None,
        };
        let [track, rest_line, rest, wide_line, wide] = seen(&pointer, always);
        assert_eq!((track.a, rest_line.a, rest.a), (0., 0., 0.));
        assert_eq!((wide_line, wide), (white, thumb));

        let contrast = ScrollBarStyle {
            wide: false,
            contrast: Some(ScrollBarColours {
                thumb: [255, 255, 0],
                track: [0, 0, 128],
            }),
        };
        let expected = [
            ColorF::new(0., 0., 128. / 255., 1.),
            clear,
            clear,
            clear,
            ColorF::new(1., 1., 0., 1.),
        ];
        assert_eq!(seen(&pointer, contrast), expected);
        // Under the pointer and held it is the same.
        pointer.set_hover(Some(Axis::Vertical));
        assert_eq!(seen(&pointer, contrast), expected);
        assert_eq!(seen(&pointer, always)[0].a, TRACK_ALPHA);
    }

    #[test]
    fn a_button_held_on_the_page_goes_through_the_zone() {
        let page = pipeline();
        let tall = tree(page, (500., 2000.), 0.);
        let bars = bars(&tall, page, 1.);
        let point = DevicePoint::new(495., 10.);
        let mut pointer = BarPointer::default();
        assert_eq!(pointer.moved(bars, point, true), Taken::No);
        assert_eq!(
            pointer.released(bars, MouseButton::Primary, point),
            Taken::No
        );
        assert_eq!(pointer.moved(bars, point, false), Taken::YesAndLeaves);
        assert_eq!(pointer.moved(bars, point, false), Taken::Yes);
    }
}
