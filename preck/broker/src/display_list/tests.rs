// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Each rule with a list that breaks it, made with WebRender's own builder, and what layout makes
//! with a real WebRender that draws it.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use embedder_traits::ViewportDetails;
use paint_api::display_list::{
    AxesScrollSensitivity, MOST_PROPERTY_UPDATES, ScrollType, UNSET_BINDING_KEY,
    property_binding_key,
};
use paint_api::rendering_context::{RenderingContext, SoftwareRenderingContext};
use paint_api::scene_work::{MOST_SCENE_WORK, MOST_SHADOWS_TOGETHER};
use servo_base::Epoch as PageEpoch;
use servo_base::id::ScrollTreeNodeId;
use webrender::Transaction;
use webrender_api::units::{DeviceIntSize, LayoutPoint, LayoutTransform, LayoutVector2D};
use webrender_api::{
    AlphaType, BorderRadius, BorderSide, BorderStyle, BoxShadowClipMode, ClipMode, ColorF,
    ComplexClipRegion, DisplayListBuilder, DisplayListPayload, DocumentId, Epoch, ExtendMode,
    FillRule, FontInstanceKey, FramePublishId, FrameReadyParams, GlyphInstance, GradientStop,
    HasScrollLinkedEffect, IdNamespace, IframeDisplayItem, ImageData, ImageDescriptor,
    ImageDescriptorFlags, ImageFormat, ImageKey, ImageMask, ImageRendering, LineOrientation,
    LineStyle, NinePatchBorder, NormalBorder, RenderNotifier, RenderReasons, RepeatMode, Shadow,
    SnapshotInfo, SpaceAndClipInfo, StackingContextFlags, StickyOffsetBounds,
};

use super::*;

const PAGE: PipelineId = PipelineId(1, 1);
const OTHER_PAGE: PipelineId = PipelineId(1, 2);

/// The image that [`draw`] gives to WebRender.
const IMAGE: ImageKey = ImageKey(IdNamespace(1), 1);

fn bounds() -> LayoutRect {
    LayoutRect::from_size(LayoutSize::new(64.0, 64.0))
}

fn root() -> SpaceAndClipInfo {
    SpaceAndClipInfo::root_scroll(PAGE)
}

fn common() -> CommonItemProperties {
    CommonItemProperties::new(bounds(), root())
}

fn shadow() -> Shadow {
    Shadow {
        offset: LayoutVector2D::new(1.0, 1.0),
        color: ColorF::BLACK,
        blur_radius: 2.0,
    }
}

fn stops(count: usize) -> Vec<GradientStop> {
    (0..count)
        .map(|index| GradientStop {
            offset: index as f32 / (count.max(2) - 1) as f32,
            color: ColorF::new(index as f32 / count as f32, 0.0, 0.0, 1.0),
        })
        .collect()
}

fn list(build: impl FnOnce(&mut DisplayListBuilder)) -> BuiltDisplayList {
    let mut builder = DisplayListBuilder::new(PAGE);
    builder.begin();
    build(&mut builder);
    builder.end().1
}

fn check(build: impl FnOnce(&mut DisplayListBuilder)) -> Checked<Vec<(u32, u32)>> {
    embedded_pages(&list(build), PAGE)
}

/// The pages that the list embeds, by WebRender's two numbers.
fn embedded_pages(list: &BuiltDisplayList, page: PipelineId) -> Checked<Vec<(u32, u32)>> {
    let pages = read(list, page, &|key| key == IMAGE, |_| ())?
        .embedded
        .into_iter();
    Ok(pages.map(|(named, _)| (named.0, named.1)).collect())
}

/// What a list is made with.
type Build = Box<dyn FnOnce(&mut DisplayListBuilder)>;

/// One step of a list, which needs nothing from the test around it.
type Step = fn(&mut DisplayListBuilder);

/// Draws an item in tiles, with its bounds, the size of a tile and the space between two.
type Tiled<'a> = &'a dyn Fn(&mut DisplayListBuilder, LayoutRect, LayoutSize, LayoutSize);

/// Pushes an item with the space and the clip chain of these properties.
type Masked = fn(&mut DisplayListBuilder, &CommonItemProperties);

/// Changes one thing in a tree of scroll frames.
type Change = fn(&mut ScrollTree);

/// Each of the lists is refused, and for a reason that says `why`.
#[track_caller]
fn refused(why: &str, lists: Vec<(&str, Build)>) {
    for (what, build) in lists {
        let reason = check(build).expect_err(what);
        assert!(reason.contains(why), "{what}: {reason}");
    }
}

fn push_context(
    builder: &mut DisplayListBuilder,
    space: SpatialId,
    clip_chain: Option<ClipChainId>,
    filters: &[FilterOp],
) {
    builder.push_stacking_context(
        space,
        PrimitiveFlags::default(),
        clip_chain,
        TransformStyle::Flat,
        MixBlendMode::Normal,
        filters,
        &[],
        RasterSpace::Screen,
        StackingContextFlags::empty(),
        None,
    );
}

fn push_context_with(
    builder: &mut DisplayListBuilder,
    raster_space: RasterSpace,
    snapshot: Option<SnapshotInfo>,
) {
    builder.push_stacking_context(
        root().spatial_id,
        PrimitiveFlags::default(),
        None,
        TransformStyle::Flat,
        MixBlendMode::Normal,
        &[],
        &[],
        raster_space,
        StackingContextFlags::empty(),
        snapshot,
    );
    builder.pop_stacking_context();
}

fn push_scroll_frame(
    builder: &mut DisplayListBuilder,
    parent: SpatialId,
    external_id: ExternalScrollId,
) -> SpatialId {
    builder.define_scroll_frame(
        parent,
        external_id,
        LayoutRect::from_size(LayoutSize::new(64.0, 640.0)),
        bounds(),
        LayoutVector2D::zero(),
        0,
        HasScrollLinkedEffect::No,
    )
}

fn push_transform(
    builder: &mut DisplayListBuilder,
    parent: SpatialId,
    transform: PropertyBinding<LayoutTransform>,
    kind: ReferenceFrameKind,
) -> SpatialId {
    let id = builder.push_reference_frame(
        LayoutPoint::zero(),
        parent,
        TransformStyle::Flat,
        transform,
        kind,
    );
    builder.pop_reference_frame();
    id
}

fn push_sticky(
    builder: &mut DisplayListBuilder,
    parent: SpatialId,
    transform: Option<PropertyBinding<LayoutTransform>>,
) -> SpatialId {
    builder.define_sticky_frame(
        parent,
        bounds(),
        Default::default(),
        StickyOffsetBounds::new(0.0, 0.0),
        StickyOffsetBounds::new(0.0, 0.0),
        LayoutVector2D::zero(),
        transform,
    )
}

fn turn() -> PropertyBinding<LayoutTransform> {
    PropertyBinding::Value(LayoutTransform::rotation(
        0.0,
        0.0,
        1.0,
        webrender_api::euclid::Angle::degrees(5.0),
    ))
}

fn nine_patch(source: NinePatchBorderSource, width: i32) -> BorderDetails {
    BorderDetails::NinePatch(NinePatchBorder {
        source,
        width,
        height: 8,
        slice: webrender_api::units::DeviceIntSideOffsets::new(2, 2, 2, 2),
        fill: true,
        repeat_horizontal: RepeatMode::Stretch,
        repeat_vertical: RepeatMode::Stretch,
    })
}

/// One of each thing that layout puts into a list, as `components/layout/display_list` does.
fn everything(builder: &mut DisplayListBuilder) {
    let image = IMAGE;
    let widths = webrender_api::units::LayoutSideOffsets::new(2.0, 2.0, 2.0, 2.0);
    let size = bounds().size();
    let tile = LayoutSize::new(16.0, 16.0);
    let middle = LayoutPoint::new(32.0, 32.0);

    let scrolled = push_scroll_frame(builder, root().spatial_id, ExternalScrollId(7, PAGE));
    let sticky = push_sticky(builder, scrolled, None);
    let perspective = push_transform(
        builder,
        sticky,
        PropertyBinding::Value(LayoutTransform::perspective(100.0)),
        ReferenceFrameKind::Perspective {
            scrolling_relative_to: Some(ExternalScrollId(7, PAGE)),
        },
    );
    let turned = push_transform(builder, perspective, turn(), ReferenceFrameKind::default());

    let rectangle = builder.define_clip_rect(scrolled, bounds());
    let outer = builder.define_clip_chain(None, [rectangle]);
    // The clips outside a transform are those of a stacking context around it.
    let turned_rectangle = builder.define_clip_rect(turned, bounds());
    let parent = builder.define_clip_chain(None, [turned_rectangle]);
    let region = ComplexClipRegion::new(bounds(), BorderRadius::uniform(4.0), ClipMode::Clip);
    let rounded = builder.define_clip_rounded_rect(turned, region);
    let mask = ImageMask {
        image: IMAGE,
        rect: bounds(),
    };
    let mask = builder.define_clip_image_mask(turned, mask, &[], FillRule::Nonzero);
    let masked = builder.define_clip_chain(Some(parent), [mask, turned_rectangle, rounded]);
    let inner = builder.define_clip_chain(Some(parent), [turned_rectangle, rounded]);
    let place = SpaceAndClipInfo {
        spatial_id: turned,
        clip_chain_id: ClipChainId::INVALID,
    };
    let common = || CommonItemProperties::new(bounds(), place);
    let clipped = CommonItemProperties::new(
        bounds(),
        SpaceAndClipInfo {
            spatial_id: turned,
            clip_chain_id: inner,
        },
    );
    let flags = PrimitiveFlags::empty();
    builder.push_hit_test(
        bounds(),
        ClipChainId::INVALID,
        SpatialId::root_reference_frame(PAGE),
        flags,
        (0, 0),
    );

    let filters = [
        FilterOp::Blur(2.0, 2.0),
        FilterOp::DropShadow(shadow()),
        FilterOp::Opacity(PropertyBinding::Value(0.5), 0.5),
    ];
    push_context(builder, scrolled, Some(outer), &filters);
    push_context(builder, turned, Some(masked), &[]);
    builder.push_rect(&clipped, bounds(), ColorF::BLACK);
    let key = PropertyBindingKey::new((1 << 32) + 1);
    builder.push_rect_with_animation(
        &common(),
        bounds(),
        PropertyBinding::Binding(key, ColorF::BLACK),
    );

    let font = FontInstanceKey(IdNamespace(1), 1);
    let glyphs = vec![GlyphInstance::default(); MAX_TEXT_RUN_LENGTH + 1];
    builder.push_shadow(&place, shadow(), true);
    builder.push_shadow(&place, shadow(), true);
    let line = LineStyle::Wavy;
    builder.push_line(
        &common(),
        &bounds(),
        1.0,
        LineOrientation::Horizontal,
        &ColorF::BLACK,
        line,
    );
    builder.push_text(&common(), bounds(), &glyphs, font, ColorF::BLACK, None);
    builder.pop_all_shadows();

    let side = BorderSide {
        color: ColorF::BLACK,
        style: BorderStyle::Dotted,
    };
    let border = BorderDetails::Normal(NormalBorder {
        left: side,
        right: side,
        top: side,
        bottom: side,
        radius: BorderRadius::uniform(4.0),
        do_aa: true,
    });
    builder.push_border(&common(), bounds(), widths, border);
    let source = NinePatchBorderSource::Image(image, ImageRendering::Auto);
    builder.push_border(&common(), bounds(), widths, nine_patch(source, 8));
    let gradient =
        builder.create_gradient(LayoutPoint::zero(), middle, stops(3), ExtendMode::Clamp);
    let source = NinePatchBorderSource::Gradient(gradient);
    builder.push_border(&common(), bounds(), widths, nine_patch(source, 8));
    builder.push_box_shadow(
        &common(),
        bounds(),
        LayoutVector2D::zero(),
        ColorF::BLACK,
        2.0,
        1.0,
        BorderRadius::uniform(4.0),
        BorderRadius::uniform(4.0),
        BoxShadowClipMode::Outset,
    );

    let gradient =
        builder.create_gradient(LayoutPoint::zero(), middle, stops(2), ExtendMode::Repeat);
    builder.push_gradient(&common(), bounds(), gradient, tile, LayoutSize::zero());
    let gradient = builder.create_radial_gradient(middle, tile, stops(2), ExtendMode::Clamp);
    builder.push_radial_gradient(&common(), bounds(), gradient, size, LayoutSize::zero());
    let gradient = builder.create_conic_gradient(middle, 1.0, stops(2), ExtendMode::Clamp);
    builder.push_conic_gradient(&common(), bounds(), gradient, tile, tile);
    // A gradient that ends up in no item: layout does this for a border without a size.
    builder.push_stops(&stops(2));

    let premultiplied = AlphaType::PremultipliedAlpha;
    let white = ColorF::WHITE;
    let auto = ImageRendering::Auto;
    builder.push_image(&common(), bounds(), auto, premultiplied, image, white);
    builder.push_repeating_image(
        &common(),
        bounds(),
        tile,
        LayoutSize::zero(),
        auto,
        premultiplied,
        image,
        white,
    );
    builder.push_backdrop_filter(&common(), &[FilterOp::Blur(1.0, 1.0)], &[]);
    builder.push_iframe(bounds(), bounds(), &place, OTHER_PAGE, true);
    builder.pop_stacking_context();
    builder.pop_stacking_context();
}

struct FrameReady(Sender<()>);

impl RenderNotifier for FrameReady {
    fn clone(&self) -> Box<dyn RenderNotifier> {
        Box::new(FrameReady(self.0.clone()))
    }

    fn wake_up(&self, _composite_needed: bool) {}

    fn new_frame_ready(&self, _: DocumentId, _: FramePublishId, _: &FrameReadyParams) {
        let _ = self.0.send(());
    }
}

/// Have WebRender build a scene of the list and draw a frame of it, on threads as in the browser.
/// Not on Windows: a build of this crate alone has no ANGLE there, and a machine without a
/// graphics card has no other context that WebRender can draw in. The rules do not depend on the
/// system.
fn draw(list: BuiltDisplayList) {
    if cfg!(windows) {
        return;
    }
    let context = SoftwareRenderingContext::new(PhysicalSize::new(64, 64))
        .expect("no software rendering context");
    context
        .make_current()
        .expect("cannot make the context current");
    let (frame_sender, frames) = channel();
    let (mut renderer, sender) = webrender::create_webrender_instance(
        context.gleam_gl_api(),
        Box::new(FrameReady(frame_sender)),
        webrender::WebRenderOptions::default(),
        None,
    )
    .expect("Unable to initialize WebRender.");
    let mut api = sender.create_api();
    let document = api.add_document(DeviceIntSize::new(64, 64));
    let mut transaction = Transaction::new();
    transaction.add_image(
        IMAGE,
        ImageDescriptor::new(16, 16, ImageFormat::BGRA8, ImageDescriptorFlags::empty()),
        ImageData::new(vec![128; 16 * 16 * 4]),
        None,
    );
    transaction.set_root_pipeline(PAGE);
    transaction.set_display_list(Epoch(0), (PAGE, list));
    transaction.generate_frame(0, true, false, RenderReasons::empty());
    api.send_transaction(document, transaction);
    frames
        .recv_timeout(Duration::from_secs(15))
        .expect("no frame was reported ready");
    renderer.update();
    renderer
        .render(DeviceIntSize::new(64, 64), 0)
        .expect("the frame was not drawn");
    api.shut_down(true);
    renderer.deinit();
}

#[test]
fn check_18_a_list_with_everything_that_layout_makes_is_drawn() {
    assert_eq!(check(everything), Ok(vec![(1, 2)]));
    draw(list(everything));
}

/// A clip chain with the image of a mask.
fn mask_chain(builder: &mut DisplayListBuilder) -> ClipChainId {
    let mask = ImageMask {
        image: IMAGE,
        rect: bounds(),
    };
    let mask = builder.define_clip_image_mask(root().spatial_id, mask, &[], FillRule::Nonzero);
    builder.define_clip_chain(None, [mask])
}

/// A stacking context that has nothing but these.
fn push_styled(
    builder: &mut DisplayListBuilder,
    clip_chain: Option<ClipChainId>,
    transform_style: TransformStyle,
    mix_blend_mode: MixBlendMode,
) {
    builder.push_stacking_context(
        root().spatial_id,
        PrimitiveFlags::default(),
        clip_chain,
        transform_style,
        mix_blend_mode,
        &[],
        &[],
        RasterSpace::Screen,
        StackingContextFlags::empty(),
        None,
    );
}

/// Spaces for the two tests below: a scroll frame, two transforms in it, a scroll frame in the
/// first of those, and a transform in that.
struct Spaces {
    scrolled: SpatialId,
    turned: SpatialId,
    sibling: SpatialId,
    scrolled_in_turned: SpatialId,
    turned_twice: SpatialId,
}

impl Spaces {
    fn define(builder: &mut DisplayListBuilder) -> Self {
        let plain = ReferenceFrameKind::default;
        let scrolled = push_scroll_frame(builder, root().spatial_id, ExternalScrollId(7, PAGE));
        let turned = push_transform(builder, scrolled, turn(), plain());
        let sibling = push_transform(builder, scrolled, turn(), plain());
        let scrolled_in_turned = push_scroll_frame(builder, turned, ExternalScrollId(8, PAGE));
        let turned_twice = push_transform(builder, scrolled_in_turned, turn(), plain());
        Self {
            scrolled,
            turned,
            sibling,
            scrolled_in_turned,
            turned_twice,
        }
    }
}

fn in_space(spatial_id: SpatialId) -> SpaceAndClipInfo {
    SpaceAndClipInfo {
        spatial_id,
        clip_chain_id: ClipChainId::INVALID,
    }
}

/// Pushes something that is in this space.
type Placed = fn(&mut DisplayListBuilder, SpatialId);

/// Everything that has a place on a surface, each by itself.
const PLACED: [(&str, Placed); 5] = [
    ("an item", |builder, space| {
        let common = CommonItemProperties::new(bounds(), in_space(space));
        builder.push_rect(&common, bounds(), ColorF::BLACK)
    }),
    ("a filter of the backdrop", |builder, space| {
        let common = CommonItemProperties::new(bounds(), in_space(space));
        builder.push_backdrop_filter(&common, &[FilterOp::Blur(1.0, 1.0)], &[])
    }),
    ("a stacking context", |builder, space| {
        push_context(builder, space, None, &[FilterOp::Blur(1.0, 1.0)]);
        let common = CommonItemProperties::new(bounds(), in_space(space));
        builder.push_rect(&common, bounds(), ColorF::BLACK);
        builder.pop_stacking_context()
    }),
    ("a shadow", |builder, space| {
        builder.push_shadow(&in_space(space), shadow(), true);
        let common = CommonItemProperties::new(bounds(), in_space(space));
        builder.push_rect(&common, bounds(), ColorF::BLACK);
        builder.pop_all_shadows()
    }),
    ("an embedded page", |builder, space| {
        builder.push_iframe(bounds(), bounds(), &in_space(space), OTHER_PAGE, true)
    }),
];

#[test]
fn check_18_what_is_in_a_stacking_context_is_in_its_reference_frame() {
    type Pick = fn(&Spaces) -> SpatialId;
    let blur = [FilterOp::Blur(2.0, 2.0)];
    let with = |around: Pick, inside: Pick, push: Placed| {
        list(|builder| {
            let spaces = Spaces::define(builder);
            push_context(builder, around(&spaces), None, &blur);
            push(builder, inside(&spaces));
            builder.pop_stacking_context();
            // Outside of it the page's own space can be used again.
            push(builder, root().spatial_id);
        })
    };
    let allowed: [(&str, Pick, Pick); 5] = [
        ("the same", |s| s.turned, |s| s.turned),
        (
            "a scroll frame in it",
            |s| s.turned,
            |s| s.scrolled_in_turned,
        ),
        ("one transform further in", |s| s.turned, |s| s.turned_twice),
        ("two further in", |s| s.scrolled, |s| s.turned_twice),
        ("not scrolled", |s| s.scrolled, |_| root().spatial_id),
    ];
    let outside: [(&str, Pick, Pick); 4] = [
        ("the page's own", |s| s.turned, |_| root().spatial_id),
        (
            "one transform out",
            |s| s.turned_twice,
            |s| s.scrolled_in_turned,
        ),
        ("another transform", |s| s.turned, |s| s.sibling),
        ("another transform before", |s| s.sibling, |s| s.turned),
    ];
    for (what, push) in PLACED {
        for (which, around, inside) in allowed {
            let list = with(around, inside, push);
            assert!(embedded_pages(&list, PAGE).is_ok(), "{what}, {which}");
            draw(list);
        }
        for (which, around, inside) in outside {
            let checked = embedded_pages(&with(around, inside, push), PAGE);
            assert_eq!(checked, Err(OUTSIDE), "{what}, {which}");
        }
    }
    // The same for what is in a shadow.
    let shadowed = |around: Pick, inside: Pick| {
        check(|builder| {
            let spaces = Spaces::define(builder);
            builder.push_shadow(&in_space(around(&spaces)), shadow(), true);
            let common = CommonItemProperties::new(bounds(), in_space(inside(&spaces)));
            builder.push_rect(&common, bounds(), ColorF::BLACK);
            builder.pop_all_shadows();
            builder.push_rect(&self::common(), bounds(), ColorF::BLACK);
        })
    };
    assert_eq!(shadowed(|s| s.turned, |s| s.turned_twice), Ok(vec![]));
    assert_eq!(shadowed(|s| s.turned, |s| s.scrolled), Err(OUTSIDE));
}

#[test]
fn check_18_clips_are_in_the_reference_frame_of_what_they_clip() {
    let clipped: [(&str, Masked); 4] = [
        ("an item", |builder, common| {
            builder.push_rect(common, bounds(), ColorF::BLACK)
        }),
        ("a stacking context", |builder, common| {
            push_context(builder, common.spatial_id, Some(common.clip_chain_id), &[]);
            // Without the clips, so that only the context can be refused for them.
            let inside = CommonItemProperties::new(bounds(), in_space(common.spatial_id));
            builder.push_rect(&inside, bounds(), ColorF::BLACK);
            builder.pop_stacking_context()
        }),
        ("a shadow", |builder, common| {
            let place = SpaceAndClipInfo {
                spatial_id: common.spatial_id,
                clip_chain_id: common.clip_chain_id,
            };
            builder.push_shadow(&place, shadow(), true);
            builder.pop_all_shadows()
        }),
        ("an embedded page", |builder, common| {
            let place = SpaceAndClipInfo {
                spatial_id: common.spatial_id,
                clip_chain_id: common.clip_chain_id,
            };
            builder.push_iframe(bounds(), bounds(), &place, OTHER_PAGE, true)
        }),
    ];
    // Clips in these spaces, for something in a transform.
    type Clips = fn(&Spaces) -> [SpatialId; 2];
    let wrong: [Clips; 4] = [
        |s| [s.scrolled, s.scrolled],
        |s| [s.turned_twice, s.turned_twice],
        |s| [s.turned, s.scrolled],
        |s| [s.scrolled, s.turned],
    ];
    let with = |clips: Clips, as_parent: bool, push: Masked| {
        check(|builder| {
            let spaces = Spaces::define(builder);
            let [first, second] =
                clips(&spaces).map(|space| builder.define_clip_rect(space, bounds()));
            let chain = if as_parent {
                let parent = builder.define_clip_chain(None, [first]);
                builder.define_clip_chain(Some(parent), [second])
            } else {
                builder.define_clip_chain(None, [first, second])
            };
            let place = SpaceAndClipInfo {
                spatial_id: spaces.turned,
                clip_chain_id: chain,
            };
            push(builder, &CommonItemProperties::new(bounds(), place));
        })
    };
    for (what, push) in clipped {
        for as_parent in [false, true] {
            let scrolled = with(|s| [s.turned, s.scrolled_in_turned], as_parent, push);
            assert!(scrolled.is_ok(), "{what}: {scrolled:?}");
            for clips in wrong {
                assert_eq!(with(clips, as_parent, push), Err(CLIP_OUTSIDE), "{what}");
            }
        }
    }
}

#[test]
fn check_18_only_a_stacking_context_has_a_mask() {
    let masked = |builder: &mut DisplayListBuilder| {
        let chain = mask_chain(builder);
        push_context(builder, root().spatial_id, Some(chain), &[]);
        builder.push_rect(&common(), bounds(), ColorF::BLACK);
        builder.pop_stacking_context();
    };
    assert_eq!(check(masked), Ok(vec![]));
    draw(list(masked));

    let items: Vec<(&str, Masked)> = vec![
        ("a rectangle", |builder, common| {
            builder.push_rect(common, bounds(), ColorF::BLACK)
        }),
        ("a hit test", |builder, common| {
            let (chain, space) = (common.clip_chain_id, common.spatial_id);
            builder.push_hit_test(bounds(), chain, space, common.flags, (0, 0))
        }),
        ("a text", |builder, common| {
            let font = FontInstanceKey(IdNamespace(1), 1);
            let glyphs = [GlyphInstance::default()];
            builder.push_text(common, bounds(), &glyphs, font, ColorF::BLACK, None)
        }),
        ("a line", |builder, common| {
            let line = LineOrientation::Horizontal;
            let color = ColorF::BLACK;
            builder.push_line(common, &bounds(), 1.0, line, &color, LineStyle::Solid)
        }),
        ("a border", |builder, common| {
            let widths = webrender_api::units::LayoutSideOffsets::new(2.0, 2.0, 2.0, 2.0);
            let source = NinePatchBorderSource::Image(IMAGE, ImageRendering::Auto);
            builder.push_border(common, bounds(), widths, nine_patch(source, 8))
        }),
        ("a shadow of a box", |builder, common| {
            builder.push_box_shadow(
                common,
                bounds(),
                LayoutVector2D::zero(),
                ColorF::BLACK,
                2.0,
                1.0,
                BorderRadius::zero(),
                BorderRadius::zero(),
                BoxShadowClipMode::Outset,
            )
        }),
        ("a gradient", |builder, common| {
            builder.push_stops(&stops(2));
            let (gradient, size) = (Default::default(), bounds().size());
            builder.push_gradient(common, bounds(), gradient, size, LayoutSize::zero())
        }),
        ("a radial gradient", |builder, common| {
            builder.push_stops(&stops(2));
            let (gradient, size) = (Default::default(), bounds().size());
            builder.push_radial_gradient(common, bounds(), gradient, size, LayoutSize::zero())
        }),
        ("a conic gradient", |builder, common| {
            builder.push_stops(&stops(2));
            let (gradient, size) = (Default::default(), bounds().size());
            builder.push_conic_gradient(common, bounds(), gradient, size, LayoutSize::zero())
        }),
        ("an image", |builder, common| {
            let alpha = AlphaType::PremultipliedAlpha;
            let auto = ImageRendering::Auto;
            builder.push_image(common, bounds(), auto, alpha, IMAGE, ColorF::WHITE)
        }),
        ("an image in tiles", |builder, common| {
            builder.push_repeating_image(
                common,
                bounds(),
                bounds().size(),
                LayoutSize::zero(),
                ImageRendering::Auto,
                AlphaType::PremultipliedAlpha,
                IMAGE,
                ColorF::WHITE,
            )
        }),
        ("a filter of the backdrop", |builder, common| {
            builder.push_backdrop_filter(common, &[], &[])
        }),
        ("a shadow", |builder, common| {
            let place = SpaceAndClipInfo {
                spatial_id: common.spatial_id,
                clip_chain_id: common.clip_chain_id,
            };
            builder.push_shadow(&place, shadow(), true);
            builder.pop_all_shadows();
        }),
        ("an embedded page", |builder, common| {
            let place = SpaceAndClipInfo {
                spatial_id: common.spatial_id,
                clip_chain_id: common.clip_chain_id,
            };
            builder.push_iframe(bounds(), bounds(), &place, OTHER_PAGE, true)
        }),
        ("the parent of a chain", |builder, common| {
            builder.define_clip_chain(Some(common.clip_chain_id), []);
        }),
    ];
    for (what, push) in items {
        for has_mask in [false, true] {
            let checked = check(|builder| {
                let mask = mask_chain(builder);
                let plain = builder.define_clip_chain(None, []);
                let place = SpaceAndClipInfo {
                    spatial_id: root().spatial_id,
                    clip_chain_id: if has_mask { mask } else { plain },
                };
                push(builder, &CommonItemProperties::new(bounds(), place));
            });
            if has_mask {
                let reason = checked.expect_err(what);
                assert!(
                    reason.contains("not of a stacking context"),
                    "{what}: {reason}"
                );
            } else {
                assert!(checked.is_ok(), "{what}: {checked:?}");
            }
        }
    }
}

/// Between a 3D context and a mask or an embedded page there is a flat one.
#[test]
fn check_18_a_mask_is_not_directly_in_a_3d_context() {
    use MixBlendMode::Normal;
    use TransformStyle::{Flat, Preserve3D};
    let masked = |builder: &mut DisplayListBuilder| {
        let chain = mask_chain(builder);
        push_styled(builder, Some(chain), Flat, Normal);
        builder.push_rect(&common(), bounds(), ColorF::BLACK);
        builder.pop_stacking_context();
    };
    let embedded = |builder: &mut DisplayListBuilder| {
        builder.push_iframe(bounds(), bounds(), &root(), OTHER_PAGE, true)
    };
    let inside: [&dyn Fn(&mut DisplayListBuilder); 2] = [&masked, &embedded];
    for (index, build) in inside.into_iter().enumerate() {
        let directly = check(|builder| {
            push_styled(builder, None, Preserve3D, Normal);
            build(builder);
            builder.pop_stacking_context();
        });
        assert_eq!(directly, Err(MASK_IN_3D), "{index}");
        let with_a_flat_one = |builder: &mut DisplayListBuilder| {
            push_styled(builder, None, Preserve3D, Normal);
            push_styled(builder, None, Flat, Normal);
            build(builder);
            builder.pop_stacking_context();
            builder.pop_stacking_context();
            // The 3D context has ended.
            build(builder);
        };
        assert!(check(with_a_flat_one).is_ok(), "{index}");
        draw(list(with_a_flat_one));
    }
    let itself = check(|builder| {
        let chain = mask_chain(builder);
        push_styled(builder, Some(chain), Preserve3D, Normal);
        builder.pop_stacking_context();
    });
    assert_eq!(itself, Err(MASK_IN_3D));
}

/// What the gate says of the depth of a list, for painting to add up.
#[test]
fn check_18_the_depth_of_a_list_is_that_of_its_layers() {
    use MixBlendMode::{Multiply, Normal};
    use TransformStyle::{Flat, Preserve3D};
    let depth = |build: Step| {
        let depth = read(&list(build), PAGE, &|_| true, |_| ()).expect("a whole list");
        (depth.deepest, depth.embedded)
    };
    let nested = |stacking_contexts, spatial_nodes| Nesting {
        stacking_contexts,
        spatial_nodes,
        clips: 0,
    };
    assert_eq!(depth(|_| {}), (nested(0, 2), vec![]));
    let layers: [(&str, usize, Step); 5] = [
        ("a plain one", 1, |builder| {
            push_styled(builder, None, Flat, Normal)
        }),
        ("with a blend mode", 2, |builder| {
            push_styled(builder, None, Flat, Multiply)
        }),
        ("a 3D context", 2, |builder| {
            push_styled(builder, None, Preserve3D, Normal)
        }),
        ("with two filters", 3, |builder| {
            let filters = [FilterOp::Invert(1.0), FilterOp::Sepia(1.0)];
            push_context(builder, root().spatial_id, None, &filters)
        }),
        ("with a filter of the backdrop in it", 3, |builder| {
            push_styled(builder, None, Flat, Normal);
            builder.push_backdrop_filter(&common(), &[FilterOp::Invert(1.0)], &[]);
        }),
    ];
    for (what, count, push) in layers {
        let whole = list(|builder| {
            push(builder);
            builder.pop_stacking_context();
        });
        let depth = read(&whole, PAGE, &|_| true, |_| ()).expect(what);
        assert_eq!(depth.deepest, nested(count, 2), "{what}");
    }
    // An embedded page is as deep as its place, not as the deepest that the list has.
    let places = depth(|builder| {
        let space = push_sticky(builder, root().spatial_id, None);
        push_sticky(builder, space, None);
        let place = SpaceAndClipInfo {
            spatial_id: space,
            clip_chain_id: ClipChainId::INVALID,
        };
        push_styled(builder, None, Flat, Normal);
        push_styled(builder, None, Flat, Normal);
        builder.pop_stacking_context();
        builder.push_iframe(bounds(), bounds(), &place, OTHER_PAGE, true);
        builder.pop_stacking_context();
    });
    let around = Nesting {
        clips: 1,
        ..nested(1, 3)
    };
    assert_eq!(places, (nested(2, 4), vec![(OTHER_PAGE, around)]));
}

/// The clips around an embedded page in two stacking contexts with the same two clips.
#[test]
fn check_18_a_filter_or_a_blend_mode_makes_clips_count_again() {
    use MixBlendMode::{Multiply, Normal};
    let around = |blend_mode, filters: &[FilterOp]| {
        let list = list(|builder| {
            let [chain, _] = deep_chains(builder, 2);
            for _ in 0..2 {
                builder.push_stacking_context(
                    root().spatial_id,
                    PrimitiveFlags::default(),
                    Some(chain),
                    TransformStyle::Flat,
                    blend_mode,
                    filters,
                    &[],
                    RasterSpace::Screen,
                    StackingContextFlags::empty(),
                    None,
                );
            }
            builder.push_iframe(bounds(), bounds(), &root(), OTHER_PAGE, true);
            builder.pop_stacking_context();
            builder.pop_stacking_context();
        });
        let depth = read(&list, PAGE, &|_| true, |_| ()).expect("a whole list");
        depth.embedded[0].1.clips
    };
    // One is the frame's own.
    assert_eq!(around(Normal, &[]), 2 + 1);
    assert_eq!(around(Multiply, &[]), 2 + 2 + 1);
    assert_eq!(around(Normal, &[FilterOp::Invert(1.0)]), 2 + 2 + 1);
}

/// What the gate says of the clips around an embedded page, and of all that they matter for.
#[test]
fn check_18_the_clips_around_an_embedded_page_are_counted() {
    let list = list(|builder| {
        let [outer, inner] = deep_chains(builder, 3);
        push_context(builder, root().spatial_id, Some(outer), &[]);
        let mut place = root();
        place.clip_chain_id = inner;
        builder.push_iframe(bounds(), bounds(), &place, OTHER_PAGE, true);
        builder.push_shadow(&root(), shadow(), true);
        builder.push_rect(&common(), bounds(), ColorF::BLACK);
        builder.pop_all_shadows();
        builder.pop_stacking_context();
    });
    let depth = read(&list, PAGE, &|_| true, |_| ()).expect("a whole list");
    // Three of each chain, and the frame's own.
    assert_eq!(depth.embedded[0].1.clips, 3 + 3 + 1);
    // The stacking context, the page, the shadow, the item and its copy.
    assert_eq!(depth.walks, 5);
    // The clips around the stacking context, the page and the item. Then those around the shadow,
    // and the copy in it.
    assert_eq!(depth.work, (3 + 7 + 3) + (3 + 32 + 3));
}

/// Nested spatial nodes, clip chains and stacking contexts, each as deep as may be, or deeper.
fn nested(builder: &mut DisplayListBuilder, deeper: [usize; 3]) {
    let [spaces, clips, contexts] = deeper.map(|more| MOST_NESTED + more);
    let mut space = root().spatial_id;
    for _ in ROOT_SPATIAL_NODES..spaces {
        space = push_transform(builder, space, turn(), ReferenceFrameKind::default());
    }
    let mut chain = None;
    for _ in 0..clips {
        let clip = builder.define_clip_rect(root().spatial_id, bounds());
        chain = Some(builder.define_clip_chain(chain, [clip]));
    }
    // One with a filter counts for two.
    let half = [FilterOp::Opacity(PropertyBinding::Value(0.9), 0.9)];
    for index in 0..contexts.div_ceil(2) {
        let has_filter = index > 0 || contexts.is_multiple_of(2);
        let filters = if has_filter { &half[..] } else { &[] };
        push_context(builder, root().spatial_id, None, filters);
    }
    // Clips are in the reference frame of what they clip, so these are two items.
    let place = SpaceAndClipInfo {
        spatial_id: root().spatial_id,
        clip_chain_id: chain.expect("a clip chain"),
    };
    for place in [place, in_space(space)] {
        let common = CommonItemProperties::new(bounds(), place);
        builder.push_rect(&common, bounds(), ColorF::BLACK);
    }
    for _ in 0..contexts.div_ceil(2) {
        builder.pop_stacking_context();
    }
}

/// The deepest list that the gate lets through is drawn.
#[test]
fn check_18_the_deepest_list_is_drawn_and_a_deeper_one_is_refused() {
    assert_eq!(check(|builder| nested(builder, [0; 3])), Ok(vec![]));
    draw(list(|builder| nested(builder, [0; 3])));
    for deeper in [[1, 0, 0], [0, 1, 0], [0, 0, 1]] {
        assert_eq!(
            check(|builder| nested(builder, deeper)),
            Err(TOO_DEEP),
            "{deeper:?}"
        );
    }
    refused(
        TOO_DEEP,
        vec![
            (
                "one chain with too many clips",
                Box::new(|builder| {
                    let clip = builder.define_clip_rect(root().spatial_id, bounds());
                    builder.define_clip_chain(None, vec![clip; MOST_NESTED + 1]);
                }),
            ),
            (
                "too many filters of the backdrop",
                Box::new(|builder| {
                    let filters = vec![FilterOp::Invert(1.0); MOST_NESTED];
                    builder.push_backdrop_filter(&common(), &filters, &[]);
                }),
            ),
        ],
    );
    // One after the other is not one in the other.
    let row = check(|builder| {
        for _ in 0..=MOST_NESTED {
            push_context(builder, root().spatial_id, None, &[]);
            builder.pop_stacking_context();
        }
    });
    assert_eq!(row, Ok(vec![]));
}

/// `count` times one text of `glyphs` glyphs with `shadows` shadows.
fn shadowed(builder: &mut DisplayListBuilder, count: usize, shadows: usize, glyphs: usize) {
    let glyphs = vec![GlyphInstance::default(); glyphs];
    let font = FontInstanceKey(IdNamespace(1), 1);
    for _ in 0..count {
        for _ in 0..shadows {
            builder.push_shadow(&root(), shadow(), true);
        }
        builder.push_text(&common(), bounds(), &glyphs, font, ColorF::BLACK, None);
        builder.pop_all_shadows();
    }
}

/// Two clip chains of `clips` clips in each other, which share none.
fn deep_chains(builder: &mut DisplayListBuilder, clips: usize) -> [ClipChainId; 2] {
    [0.0, 1.0].map(|place| {
        let mut chain = None;
        for _ in 0..clips {
            let clip = builder.define_clip_rect(
                root().spatial_id,
                bounds().translate(LayoutVector2D::new(place, 0.0)),
            );
            chain = Some(builder.define_clip_chain(chain, [clip]));
        }
        chain.expect("a clip")
    })
}

/// `count` items that take turns between two chains of `MOST_NESTED` clips.
fn clipped_items(builder: &mut DisplayListBuilder, count: usize) {
    let chains = deep_chains(builder, MOST_NESTED);
    for index in 0..count {
        let mut place = root();
        place.clip_chain_id = chains[index % 2];
        let common = CommonItemProperties::new(bounds(), place);
        builder.push_rect(&common, bounds(), ColorF::BLACK);
    }
}

/// `count` stacking contexts, one after the other, inside of `MOST_NESTED` clips. In each is an
/// item, which counts as much.
fn clipped_contexts(builder: &mut DisplayListBuilder, count: usize) {
    let [chain, _] = deep_chains(builder, MOST_NESTED);
    for _ in 0..count {
        push_context(builder, root().spatial_id, Some(chain), &[]);
        builder.push_rect(&common(), bounds(), ColorF::BLACK);
        builder.pop_stacking_context();
    }
}

/// The largest scenes that the gate lets through, and those just above.
#[test]
fn check_18_a_list_whose_scene_is_too_large_is_refused() {
    let one = |shadows, glyphs| check(move |builder| shadowed(builder, 1, shadows, glyphs));
    assert_eq!(one(MOST_SHADOWS_TOGETHER, 1), Ok(vec![]));
    assert_eq!(one(MOST_SHADOWS_TOGETHER + 1, 1), Err(TOO_LARGE));

    // Each text counts 100 times its glyphs and what an item counts, 32.
    let texts = MOST_SCENE_WORK / (100 * (968 + 32));
    let many = |count| check(move |builder| shadowed(builder, count, 100, 968));
    assert_eq!(many(texts), Ok(vec![]));
    assert_eq!(many(texts + 1), Err(TOO_LARGE));
    // Without a shadow or a clip the scene is as large as the list.
    let plain = check(|builder| {
        let glyphs = [GlyphInstance::default(); 1000];
        let font = FontInstanceKey(IdNamespace(1), 1);
        for _ in 0..=MOST_SCENE_WORK / glyphs.len() {
            builder.push_text(&common(), bounds(), &glyphs, font, ColorF::BLACK, None);
        }
    });
    assert_eq!(plain, Ok(vec![]));

    let most = 2 * MOST_SCENE_WORK / MOST_NESTED;
    let contexts = |count| check(move |builder| clipped_contexts(builder, count));
    assert_eq!(contexts(most / 2), Ok(vec![]));
    assert_eq!(contexts(most / 2 + 1), Err(TOO_LARGE));
    let items = |count| check(move |builder| clipped_items(builder, count));
    assert_eq!(items(most), Ok(vec![]));
    assert_eq!(items(most + 1), Err(TOO_LARGE));
    let hit_tests = |count| {
        check(move |builder| {
            let [chain, _] = deep_chains(builder, MOST_NESTED);
            let flags = PrimitiveFlags::empty();
            for _ in 0..count {
                builder.push_hit_test(bounds(), chain, root().spatial_id, flags, (0, 0));
            }
        })
    };
    assert_eq!(hit_tests(most), Ok(vec![]));
    assert_eq!(hit_tests(most + 1), Err(TOO_LARGE));
}

/// The largest scenes that the gate lets through are drawn, and in what time. By hand, like
/// [`figures`].
#[test]
#[ignore = "prints figures"]
fn figures_of_the_largest_scenes() {
    let lists: [(&str, Step); 6] = [
        ("one item", |builder| {
            builder.push_rect(&common(), bounds(), ColorF::BLACK)
        }),
        ("many items", |builder| {
            shadowed(builder, MOST_SCENE_WORK / (100 * 33), 100, 1)
        }),
        ("many glyphs", |builder| {
            shadowed(builder, MOST_SCENE_WORK / (100 * 2032), 100, 2000)
        }),
        ("many clips, layout's bound", |builder| {
            clipped_contexts(builder, MOST_SCENE_WORK / MOST_NESTED / 2)
        }),
        ("many clips, the gate's bound", |builder| {
            clipped_contexts(builder, MOST_SCENE_WORK / MOST_NESTED)
        }),
        ("many items in clips, the gate's bound", |builder| {
            clipped_items(builder, 2 * MOST_SCENE_WORK / MOST_NESTED)
        }),
    ];
    for (what, build) in lists {
        let list = list(build);
        let bytes = list.items_data().len();
        assert_eq!(embedded_pages(&list, PAGE), Ok(vec![]));
        let start = Instant::now();
        draw(list);
        println!("{what}, {bytes} bytes: drawn in {:?}", start.elapsed());
    }
}

#[test]
fn check_18_a_list_names_only_spatial_nodes_that_it_defines() {
    let unknown = SpatialId::new(ROOT_SPATIAL_NODES, PAGE);
    let foreign = SpatialId::root_scroll_node(OTHER_PAGE);
    for (what, space) in [("unknown", unknown), ("of another page", foreign)] {
        let place = SpaceAndClipInfo {
            spatial_id: space,
            clip_chain_id: ClipChainId::INVALID,
        };
        let common = CommonItemProperties::new(bounds(), place);
        refused(
            "names a spatial node",
            vec![
                (
                    what,
                    Box::new(move |builder| builder.push_rect(&common, bounds(), ColorF::BLACK)),
                ),
                (
                    what,
                    Box::new(move |builder| {
                        builder.push_hit_test(
                            bounds(),
                            ClipChainId::INVALID,
                            space,
                            PrimitiveFlags::default(),
                            (0, 0),
                        )
                    }),
                ),
                (
                    what,
                    Box::new(move |builder| {
                        push_context(builder, space, None, &[]);
                        builder.pop_stacking_context();
                    }),
                ),
                (
                    what,
                    Box::new(move |builder| {
                        builder.push_shadow(&place, shadow(), true);
                        builder.pop_all_shadows();
                    }),
                ),
                (
                    what,
                    Box::new(move |builder| {
                        builder.push_iframe(bounds(), bounds(), &place, OTHER_PAGE, true)
                    }),
                ),
                (
                    what,
                    Box::new(move |builder| {
                        builder.define_clip_rect(space, bounds());
                    }),
                ),
                (
                    what,
                    Box::new(move |builder| {
                        push_scroll_frame(builder, space, ExternalScrollId(7, PAGE));
                    }),
                ),
                (
                    what,
                    Box::new(move |builder| {
                        push_transform(builder, space, turn(), ReferenceFrameKind::default());
                    }),
                ),
                (
                    what,
                    Box::new(move |builder| {
                        push_sticky(builder, space, None);
                    }),
                ),
            ],
        );
    }
}

/// The same node twice, one of the root's, one ahead of its turn, and one of another page.
#[test]
fn check_18_a_list_defines_each_spatial_node_once() {
    let mut nodes = Vec::new();
    list(|builder| {
        push_scroll_frame(builder, root().spatial_id, ExternalScrollId(7, PAGE));
    })
    .iter_spatial_tree(|node| nodes.push(*node));
    let [SpatialTreeItem::ScrollFrame(frame)] = nodes[..] else {
        panic!("{nodes:?}");
    };
    let with = |ids: &[SpatialId]| {
        check(|builder| {
            for id in ids {
                let mut frame = frame;
                frame.scroll_frame_id = *id;
                builder.push_spatial_tree_item(&SpatialTreeItem::ScrollFrame(frame));
            }
        })
    };
    let numbered = |index| SpatialId::new(index, PAGE);
    assert_eq!(with(&[numbered(2), numbered(3)]), Ok(vec![]));
    for ids in [
        &[numbered(2), numbered(2)][..],
        &[numbered(0)],
        &[numbered(1)],
        &[numbered(3)],
        &[SpatialId::new(2, OTHER_PAGE)],
    ] {
        assert_eq!(
            with(ids),
            Err("defines a spatial node out of turn"),
            "{ids:?}"
        );
    }
    let invalid = check(|builder| builder.push_spatial_tree_item(&SpatialTreeItem::Invalid));
    assert_eq!(invalid, Err(NOT_LAYOUTS));
}

#[test]
fn check_18_a_list_names_and_defines_clips_in_turn() {
    for (what, chain) in [
        ("unknown", ClipChainId(0, PAGE)),
        ("of another page", ClipChainId(0, OTHER_PAGE)),
    ] {
        let place = SpaceAndClipInfo {
            spatial_id: root().spatial_id,
            clip_chain_id: chain,
        };
        let common = CommonItemProperties::new(bounds(), place);
        refused(
            "names a clip chain",
            vec![
                (
                    what,
                    Box::new(move |builder| builder.push_rect(&common, bounds(), ColorF::BLACK)),
                ),
                (
                    what,
                    Box::new(move |builder| {
                        let flags = PrimitiveFlags::default();
                        builder.push_hit_test(bounds(), chain, root().spatial_id, flags, (0, 0))
                    }),
                ),
                (
                    what,
                    Box::new(move |builder| {
                        push_context(builder, root().spatial_id, Some(chain), &[]);
                        builder.pop_stacking_context();
                    }),
                ),
                (
                    what,
                    Box::new(move |builder| {
                        builder.push_shadow(&place, shadow(), true);
                        builder.pop_all_shadows();
                    }),
                ),
                (
                    what,
                    Box::new(move |builder| {
                        builder.push_iframe(bounds(), bounds(), &place, OTHER_PAGE, true)
                    }),
                ),
                (
                    what,
                    Box::new(move |builder| {
                        builder.define_clip_chain(Some(chain), []);
                    }),
                ),
            ],
        );
    }
    // The list defines a chain with this number, but for its own page.
    let named = check(|builder| {
        builder.define_clip_chain(None, []);
        let place = SpaceAndClipInfo {
            spatial_id: root().spatial_id,
            clip_chain_id: ClipChainId(0, OTHER_PAGE),
        };
        let common = CommonItemProperties::new(bounds(), place);
        builder.push_rect(&common, bounds(), ColorF::BLACK);
    });
    assert_eq!(named, Err("names a clip chain that it has not defined"));

    // The number of no chain, where a list says `None` for it.
    let none = Some(ClipChainId::INVALID);
    refused(
        "names a clip chain",
        vec![
            (
                "a stacking context",
                Box::new(move |builder| {
                    push_context(builder, root().spatial_id, none, &[]);
                    builder.pop_stacking_context();
                }),
            ),
            (
                "a parent",
                Box::new(move |builder| {
                    builder.define_clip_chain(none, []);
                }),
            ),
        ],
    );

    let own_clip = |index| ClipId(index, PAGE);
    for clip in [own_clip(0), own_clip(2), ClipId(1, OTHER_PAGE)] {
        let named = check(|builder| {
            builder.define_clip_rect(root().spatial_id, bounds());
            builder.define_clip_chain(None, [clip]);
        });
        assert_eq!(
            named,
            Err("names a clip that it has not defined"),
            "{clip:?}"
        );
        let defined = check(|builder| {
            builder.push_item(&DisplayItem::RectClip(webrender_api::RectClipDisplayItem {
                id: clip,
                spatial_id: root().spatial_id,
                clip_rect: bounds(),
            }));
        });
        assert_eq!(defined, Err("defines a clip out of turn"), "{clip:?}");
    }
    for chain in [ClipChainId(1, PAGE), ClipChainId(0, OTHER_PAGE)] {
        let defined = check(|builder| {
            let item = webrender_api::ClipChainItem {
                id: chain,
                parent: None,
            };
            builder.push_item(&DisplayItem::ClipChain(item));
            builder.push_iter(Vec::<ClipId>::new());
        });
        assert_eq!(
            defined,
            Err("defines a clip chain out of turn"),
            "{chain:?}"
        );
    }
}

/// Each kind of item that names an image (issue #1421), with the image that `check` gives the
/// process and with another.
#[test]
fn check_18_a_list_names_only_the_images_of_its_process() {
    fn image(builder: &mut DisplayListBuilder, key: ImageKey) {
        let alpha = AlphaType::PremultipliedAlpha;
        let auto = ImageRendering::Auto;
        builder.push_image(&common(), bounds(), auto, alpha, key, ColorF::WHITE);
    }
    fn repeating_image(builder: &mut DisplayListBuilder, key: ImageKey) {
        builder.push_repeating_image(
            &common(),
            bounds(),
            bounds().size(),
            LayoutSize::zero(),
            ImageRendering::Auto,
            AlphaType::PremultipliedAlpha,
            key,
            ColorF::WHITE,
        );
    }
    fn border(builder: &mut DisplayListBuilder, key: ImageKey) {
        let widths = webrender_api::units::LayoutSideOffsets::new(2.0, 2.0, 2.0, 2.0);
        let source = NinePatchBorderSource::Image(key, ImageRendering::Auto);
        builder.push_border(&common(), bounds(), widths, nine_patch(source, 8));
    }
    fn mask(builder: &mut DisplayListBuilder, key: ImageKey) {
        let mask = ImageMask {
            image: key,
            rect: bounds(),
        };
        builder.define_clip_image_mask(root().spatial_id, mask, &[], FillRule::Nonzero);
    }
    type Push = fn(&mut DisplayListBuilder, ImageKey);
    let kinds: [(&str, Push); 4] = [
        ("an image", image),
        ("a repeating image", repeating_image),
        ("a border of an image", border),
        ("a mask", mask),
    ];
    let other = ImageKey(IdNamespace(1), 2);
    for (what, push) in kinds {
        assert_eq!(check(|builder| push(builder, IMAGE)), Ok(vec![]), "{what}");
        assert_eq!(
            check(|builder| push(builder, other)),
            Err(NOT_ITS_IMAGE),
            "{what}"
        );
    }
}

#[test]
fn check_18_what_a_list_pushes_it_pops() {
    let push = |builder: &mut DisplayListBuilder| {
        push_context(builder, root().spatial_id, None, &[]);
    };
    let push_frame = |builder: &mut DisplayListBuilder| {
        builder.push_item(&DisplayItem::PushReferenceFrame(Default::default()));
    };
    refused(
        "pop",
        vec![
            (
                "a context",
                Box::new(|builder| builder.pop_stacking_context()),
            ),
            ("a frame", Box::new(|builder| builder.pop_reference_frame())),
            ("shadows", Box::new(|builder| builder.pop_all_shadows())),
            ("a context that stays", Box::new(push)),
            ("a frame that stays", Box::new(push_frame)),
            (
                "a context as a frame",
                Box::new(move |builder| {
                    push(builder);
                    builder.pop_reference_frame();
                }),
            ),
            (
                "a frame as a context",
                Box::new(move |builder| {
                    push_frame(builder);
                    builder.pop_stacking_context();
                }),
            ),
            (
                "shadows twice",
                Box::new(|builder| {
                    builder.push_shadow(&root(), shadow(), true);
                    builder.pop_all_shadows();
                    builder.pop_all_shadows();
                }),
            ),
        ],
    );
}

/// The spatial tree says how reference frames are nested. Their items stand one after the other.
#[test]
fn check_18_a_reference_frame_is_popped_before_the_next_is_pushed() {
    let frames = |nested: usize, times: usize| {
        check(|builder| {
            for _ in 0..times {
                for _ in 0..nested {
                    builder.push_item(&DisplayItem::PushReferenceFrame(Default::default()));
                }
                for _ in 0..nested {
                    builder.pop_reference_frame();
                }
            }
        })
    };
    assert_eq!(frames(1, 1), Ok(vec![]));
    assert_eq!(frames(1, MOST_NESTED + 1), Ok(vec![]));
    assert_eq!(frames(2, 1), Err(NOT_LAYOUTS));
    assert_eq!(frames(MOST_NESTED + 1, 1), Err(NOT_LAYOUTS));
}

#[test]
fn check_18_a_shadow_ends_where_it_began() {
    let inside: Vec<(&str, Step)> = vec![
        ("the end of the list", |_| {}),
        ("a context", |builder| {
            push_context(builder, root().spatial_id, None, &[])
        }),
        ("the end of a context", |builder| {
            builder.pop_stacking_context()
        }),
        ("a frame", |builder| {
            builder.push_item(&DisplayItem::PushReferenceFrame(Default::default()))
        }),
        ("the end of a frame", |builder| {
            builder.pop_reference_frame()
        }),
        ("an embedded page", |builder| {
            builder.push_iframe(bounds(), bounds(), &root(), OTHER_PAGE, true)
        }),
        ("a filter of the backdrop", |builder| {
            builder.push_backdrop_filter(&common(), &[], &[])
        }),
    ];
    for (what, build) in inside {
        let reason = check(|builder| {
            builder.push_shadow(&root(), shadow(), true);
            build(builder);
        });
        assert_eq!(
            reason,
            Err("has a shadow that does not end where it began"),
            "{what}"
        );
    }
}

/// An array says how many entries it has and how many bytes; the two must agree.
#[test]
fn check_18_an_array_has_as_many_entries_as_it_says() {
    let font = FontInstanceKey(IdNamespace(1), 1);
    let whole = list(|builder| {
        let glyphs = [GlyphInstance::default(); 3];
        builder.push_text(&common(), bounds(), &glyphs, font, ColorF::BLACK, None);
    });
    assert_eq!(embedded_pages(&whole, PAGE), Ok(vec![]));
    let (payload, descriptor) = whole.into_data();
    // The only 3 of this width in the list is the number of glyphs.
    let count = 3usize.to_ne_bytes();
    let place = payload
        .items_data
        .windows(count.len())
        .position(|bytes| bytes == count)
        .expect("the number of glyphs");
    for more in [4usize, 1_000_000] {
        let mut items_data = payload.items_data.clone();
        items_data[place..place + count.len()].copy_from_slice(&more.to_ne_bytes());
        let changed = BuiltDisplayList::from_data(
            DisplayListPayload {
                items_data,
                spatial_tree: payload.spatial_tree.clone(),
            },
            descriptor,
        );
        let read = catch_unwind(AssertUnwindSafe(|| embedded_pages(&changed, PAGE)));
        assert!(read.is_err(), "{more}: {read:?}");
    }
}

#[test]
fn check_18_the_arrays_of_a_list_are_of_a_length_that_painting_has_room_for() {
    let glyphs = |count| {
        check(|builder| {
            let text = webrender_api::TextDisplayItem {
                common: common(),
                ..Default::default()
            };
            builder.push_item(&DisplayItem::Text(text));
            builder.push_iter(vec![GlyphInstance::default(); count]);
        })
    };
    assert_eq!(glyphs(MAX_TEXT_RUN_LENGTH), Ok(vec![]));
    assert!(glyphs(MAX_TEXT_RUN_LENGTH + 1).is_err());

    let size = bounds().size();
    let gradient = webrender_api::Gradient {
        end_point: LayoutPoint::new(64.0, 64.0),
        ..Default::default()
    };
    let radial = webrender_api::RadialGradient {
        radius: size,
        end_offset: 1.0,
        ..Default::default()
    };
    let conic = webrender_api::ConicGradient {
        end_offset: 1.0,
        ..Default::default()
    };
    let widths = webrender_api::units::LayoutSideOffsets::new(2.0, 2.0, 2.0, 2.0);
    let border = move |builder: &mut DisplayListBuilder, source| {
        builder.push_border(&common(), bounds(), widths, nine_patch(source, 8))
    };
    let none = LayoutSize::zero();
    let draws: [&dyn Fn(&mut DisplayListBuilder); 6] = [
        &|builder| builder.push_gradient(&common(), bounds(), gradient, size, none),
        &|builder| builder.push_radial_gradient(&common(), bounds(), radial, size, none),
        &|builder| builder.push_conic_gradient(&common(), bounds(), conic, size, none),
        &|builder| border(builder, NinePatchBorderSource::Gradient(gradient)),
        &|builder| border(builder, NinePatchBorderSource::RadialGradient(radial)),
        &|builder| border(builder, NinePatchBorderSource::ConicGradient(conic)),
    ];
    for (index, item) in draws.iter().enumerate() {
        let with = |count| {
            move |builder: &mut DisplayListBuilder| {
                builder.push_stops(&stops(count));
                item(builder);
            }
        };
        assert_eq!(check(with(MOST_GRADIENT_STOPS)), Ok(vec![]), "{index}");
        for count in [0, 1, MOST_GRADIENT_STOPS + 1] {
            assert!(check(with(count)).is_err(), "{index} with {count}");
        }
        // The colours before belong to the item before.
        let second = check(|builder| {
            with(2)(builder);
            item(builder);
        });
        assert!(second.is_err(), "{index}");
    }
    draw(list(|builder| {
        for item in draws {
            builder.push_stops(&stops(MOST_GRADIENT_STOPS));
            item(builder);
        }
    }));
}

#[test]
fn check_18_a_tile_has_a_size() {
    let image = ImageKey(IdNamespace(1), 1);
    let gradient = webrender_api::Gradient::default();
    let radial = webrender_api::RadialGradient::default();
    let conic = webrender_api::ConicGradient::default();
    let tiled: [Tiled<'_>; 4] = [
        &|builder, bounds, tile, spacing| {
            builder.push_repeating_image(
                &common(),
                bounds,
                tile,
                spacing,
                ImageRendering::Auto,
                AlphaType::PremultipliedAlpha,
                image,
                ColorF::WHITE,
            )
        },
        &|builder, bounds, tile, spacing| {
            builder.push_stops(&stops(2));
            builder.push_gradient(&common(), bounds, gradient, tile, spacing)
        },
        &|builder, bounds, tile, spacing| {
            builder.push_stops(&stops(2));
            builder.push_radial_gradient(&common(), bounds, radial, tile, spacing)
        },
        &|builder, bounds, tile, spacing| {
            builder.push_stops(&stops(2));
            builder.push_conic_gradient(&common(), bounds, conic, tile, spacing)
        },
    ];
    let none = LayoutSize::zero();
    let tile = LayoutSize::new(8.0, 8.0);
    for item in tiled {
        for (tile, spacing) in [
            (none, none),
            (LayoutSize::new(8.0, 0.0), none),
            (LayoutSize::new(0.0, 8.0), none),
            (LayoutSize::new(f32::NAN, 8.0), none),
            (LayoutSize::new(1e-40, 8.0), none),
            (LayoutSize::new(8.0, 1e-40), tile),
            (tile, LayoutSize::new(-8.0, 0.0)),
        ] {
            let refused = check(|builder| item(builder, bounds(), tile, spacing));
            assert!(refused.is_err(), "{tile:?} {spacing:?}");
            let nothing = check(|builder| item(builder, LayoutRect::zero(), tile, spacing));
            assert_eq!(nothing, Ok(vec![]), "{tile:?} {spacing:?}");
        }
    }
    let widths = webrender_api::units::LayoutSideOffsets::zero();
    let source = NinePatchBorderSource::Image(image, ImageRendering::Auto);
    let border =
        check(|builder| builder.push_border(&common(), bounds(), widths, nine_patch(source, 0)));
    assert!(border.is_err());
}

#[test]
fn check_18_a_list_asks_for_nothing_that_layout_never_makes() {
    let moving = PropertyBinding::Binding(PropertyBindingKey::new(1), LayoutTransform::identity());
    let promise = ReferenceFrameKind::Transform {
        is_2d_scale_translation: true,
        should_snap: false,
        paired_with_perspective: false,
    };
    let flagged = CommonItemProperties {
        flags: PrimitiveFlags::CHECKERBOARD_BACKGROUND,
        ..common()
    };
    let with_filter = |filter| {
        move |builder: &mut DisplayListBuilder| {
            push_context(builder, root().spatial_id, None, &[filter]);
            builder.pop_stacking_context();
        }
    };
    refused(
        NOT_LAYOUTS,
        vec![
            (
                "a snapshot",
                Box::new(|builder| {
                    push_context_with(builder, RasterSpace::Screen, Some(Default::default()))
                }),
            ),
            (
                "a raster space",
                Box::new(|builder| push_context_with(builder, RasterSpace::Local(1.0), None)),
            ),
            (
                "a flag",
                Box::new(move |builder| builder.push_rect(&flagged, bounds(), ColorF::BLACK)),
            ),
            (
                "a sticky frame that moves",
                Box::new(move |builder| {
                    push_sticky(builder, root().spatial_id, Some(moving));
                }),
            ),
            (
                "a computed transform",
                Box::new(|builder| {
                    let space = root().spatial_id;
                    let turn = webrender_api::Rotation::Degree90;
                    builder.push_computed_frame(LayoutPoint::zero(), space, None, true, turn);
                    builder.pop_reference_frame();
                }),
            ),
            (
                "a promise about a transform",
                Box::new(move |builder| {
                    push_transform(builder, root().spatial_id, turn(), promise);
                }),
            ),
            (
                "an embedded page that must be there",
                Box::new(|builder| {
                    builder.push_item(&DisplayItem::Iframe(IframeDisplayItem {
                        space_and_clip: root(),
                        pipeline_id: OTHER_PAGE,
                        ..Default::default()
                    }))
                }),
            ),
            (
                "a filter with data",
                Box::new(with_filter(FilterOp::ComponentTransfer)),
            ),
            (
                "a filter of a graph",
                Box::new(with_filter(FilterOp::SVGFEIdentity {
                    node: Default::default(),
                })),
            ),
            (
                "the data of a filter",
                Box::new(|builder| builder.push_item(&DisplayItem::SetFilterData)),
            ),
            (
                "a polygon",
                Box::new(|builder| builder.push_item(&DisplayItem::SetPoints)),
            ),
            (
                "a video in parts",
                Box::new(|builder| builder.push_item(&DisplayItem::YuvImage(Default::default()))),
            ),
            ("a marker", Box::new(|builder| builder.push_debug(1))),
        ],
    );
}

/// The numbers of scroll frames and animations hold the page that they are of.
#[test]
fn check_18_a_list_scrolls_and_animates_only_its_own_page() {
    let other = ExternalScrollId(7, OTHER_PAGE);
    let relative = ReferenceFrameKind::Perspective {
        scrolling_relative_to: Some(other),
    };
    refused(
        "of another page",
        vec![
            (
                "a scroll frame",
                Box::new(move |builder| {
                    push_scroll_frame(builder, root().spatial_id, other);
                }),
            ),
            (
                "a perspective",
                Box::new(move |builder| {
                    push_transform(builder, root().spatial_id, turn(), relative);
                }),
            ),
            (
                "a caret",
                Box::new(|builder| {
                    let key = PropertyBindingKey::new((1 << 32) + 2);
                    let color = PropertyBinding::Binding(key, ColorF::BLACK);
                    builder.push_rect_with_animation(&common(), bounds(), color);
                }),
            ),
            (
                "a transform that is bound",
                Box::new(|builder| bound_transform(builder, layout_key(OTHER_PAGE, 0))),
            ),
            (
                "an opacity that is bound",
                Box::new(|builder| bound_opacity(builder, layout_key(OTHER_PAGE, 0))),
            ),
            // The caret's key is for a colour, not for what an animation moves.
            (
                "a transform with the caret's key",
                Box::new(|builder| {
                    bound_transform(builder, PropertyBindingKey::new((1 << 32) + 1));
                }),
            ),
            (
                "an opacity with the caret's key",
                Box::new(|builder| bound_opacity(builder, PropertyBindingKey::new((1 << 32) + 1))),
            ),
        ],
    );
}

/// The key that layout makes for binding `number` of `page`.
fn layout_key<T: Copy>(page: PipelineId, number: usize) -> PropertyBindingKey<T> {
    property_binding_key(page, number).expect("a key")
}

fn bound_transform(builder: &mut DisplayListBuilder, key: PropertyBindingKey<LayoutTransform>) {
    let binding = PropertyBinding::Binding(key, LayoutTransform::identity());
    let space = root().spatial_id;
    push_transform(builder, space, binding, ReferenceFrameKind::default());
}

fn bound_opacity(builder: &mut DisplayListBuilder, key: PropertyBindingKey<f32>) {
    let filter = FilterOp::Opacity(PropertyBinding::Binding(key, 0.5), 0.5);
    push_context(builder, root().spatial_id, None, &[filter]);
    builder.pop_stacking_context();
}

/// What layout binds for an animation is taken, and drawn.
#[test]
fn check_18_a_list_may_bind_what_its_own_page_animates() {
    for number in [0, MOST_PROPERTY_UPDATES - 1] {
        let build = move |builder: &mut DisplayListBuilder| {
            bound_transform(builder, layout_key(PAGE, number));
            bound_opacity(builder, layout_key(PAGE, number));
        };
        assert_eq!(check(build), Ok(Vec::new()));
        draw(list(build));
    }
}

/// The one key that is no page's own: layout binds a transparent rectangle to it, which nothing
/// ever colours. With any other colour, or on anything else, it is refused.
#[test]
fn check_18_a_list_may_bind_the_unset_key_to_a_transparent_rectangle_only() {
    fn rect(builder: &mut DisplayListBuilder, color: ColorF) {
        let key = PropertyBindingKey::new(UNSET_BINDING_KEY);
        let color = PropertyBinding::Binding(key, color);
        builder.push_rect_with_animation(&common(), bounds(), color);
    }
    let transparent = |builder: &mut DisplayListBuilder| rect(builder, ColorF::TRANSPARENT);
    assert_eq!(check(transparent), Ok(Vec::new()));
    draw(list(transparent));
    refused(
        "of another page",
        vec![
            (
                "a colour that shows",
                Box::new(|builder| rect(builder, ColorF::BLACK)),
            ),
            (
                "a transform",
                Box::new(|builder| {
                    bound_transform(builder, PropertyBindingKey::new(UNSET_BINDING_KEY));
                }),
            ),
            (
                "an opacity",
                Box::new(|builder| {
                    bound_opacity(builder, PropertyBindingKey::new(UNSET_BINDING_KEY));
                }),
            ),
        ],
    );
    let mut info = an_information();
    let key = PropertyBindingKey::new(UNSET_BINDING_KEY);
    info.caret_property_binding = Some((key, ColorF::TRANSPARENT));
    assert!(information(&info).is_err());
}

/// The key of another page is refused: also one of another process, whose pipeline has the
/// same index, and no key is made for a namespace that does not fit into one.
#[test]
fn check_18_a_list_may_not_bind_what_a_page_of_another_namespace_animates() {
    for other in [PipelineId(2, 1), PipelineId(1 << 21, 1)] {
        // For the second there is no key, so its bits are put together as for the first.
        let number = property_binding_key::<f32>(other, 0).map_or_else(
            || u64::from(0x8000_0000 | (other.0 << 10)) << 32 | u64::from(other.1),
            Into::into,
        );
        let transform = move |builder: &mut DisplayListBuilder| {
            bound_transform(builder, PropertyBindingKey::new(number));
        };
        let opacity = move |builder: &mut DisplayListBuilder| {
            bound_opacity(builder, PropertyBindingKey::new(number));
        };
        assert!(check(transform).is_err(), "{other:?}");
        assert!(check(opacity).is_err(), "{other:?}");
    }
}

fn an_information() -> PaintDisplayListInfo {
    let input = ScrollType::InputEvents;
    PaintDisplayListInfo::new(
        ViewportDetails::default(),
        LayoutRect::zero(),
        PAGE,
        PageEpoch(1),
        AxesScrollSensitivity { x: input, y: input },
        false,
    )
}

/// The information of a list with `more` scroll frames, one in the other.
fn with_scroll_frames(more: usize) -> PaintDisplayListInfo {
    let mut info = an_information();
    let mut parent = info.root_scroll_node_id;
    for index in 0..more {
        let mut node = info.scroll_tree.get_node(parent).info.clone();
        if let SpatialTreeNodeInfo::Scroll(scroll) = &mut node {
            scroll.external_id = ExternalScrollId(index as u64 + 1, PAGE);
        }
        parent = info.scroll_tree.add_scroll_tree_node(Some(parent), node);
    }
    info
}

fn node(index: usize) -> ScrollTreeNodeId {
    ScrollTreeNodeId { index }
}

#[test]
fn check_18_the_scroll_frames_of_the_information_are_a_tree() {
    assert_eq!(information(&with_scroll_frames(3)), Ok(()));
    let deepest = MOST_NESTED - ROOT_SPATIAL_NODES;
    assert_eq!(information(&with_scroll_frames(deepest)), Ok(()));
    assert_eq!(information(&with_scroll_frames(deepest + 1)), Err(TOO_DEEP));

    let changes: Vec<(&str, Change)> = vec![
        ("no node", |tree| tree.nodes.clear()),
        ("a first node with a parent", |tree| {
            tree.nodes[0].parent = Some(node(1))
        }),
        ("a second first node", |tree| tree.nodes[2].parent = None),
        ("a parent that is not there", |tree| {
            tree.nodes[2].parent = Some(node(9))
        }),
        ("a node that is its own parent", |tree| {
            tree.nodes[2].parent = Some(node(2))
        }),
        ("a child that is not there", |tree| {
            tree.nodes[4].children.push(node(9))
        }),
        ("a child of another", |tree| {
            tree.nodes[0].children.push(node(4))
        }),
        ("a child above its parent", |tree| {
            tree.nodes[4].children.push(node(0))
        }),
        ("a child twice", |tree| tree.nodes[3].children.push(node(4))),
        ("a child that is left out", |tree| {
            tree.nodes[3].children.clear()
        }),
        // As many children as there should be, but not each where it belongs.
        ("a child of another and not of its parent", |tree| {
            tree.nodes[3].children.clear();
            tree.nodes[0].children.push(node(4));
        }),
        ("a child twice and another left out", |tree| {
            tree.nodes[2].children.clear();
            tree.nodes[3].children.push(node(4));
        }),
    ];
    for (what, change) in changes {
        let mut info = with_scroll_frames(3);
        change(&mut info.scroll_tree);
        assert_eq!(
            information(&info),
            Err("has scroll frames that are no tree"),
            "{what}"
        );
    }
}

#[test]
fn check_18_the_information_names_only_what_is_the_pages_own() {
    let mut own = an_information();
    own.iframes
        .insert(OTHER_PAGE, (own.root_scroll_node_id, bounds()));
    own.caret_property_binding = Some((PropertyBindingKey::new((1 << 32) + 1), ColorF::BLACK));
    assert_eq!(information(&own), Ok(()));

    let mut info = own.clone();
    info.iframes.insert(OTHER_PAGE, (node(2), bounds()));
    assert!(information(&info).is_err());

    let mut info = own.clone();
    info.caret_property_binding = Some((PropertyBindingKey::new((1 << 32) + 2), ColorF::BLACK));
    assert!(information(&info).is_err());

    let mut info = own.clone();
    if let SpatialTreeNodeInfo::Scroll(scroll) = &mut info.scroll_tree.nodes[1].info {
        scroll.external_id = ExternalScrollId(0, OTHER_PAGE);
    }
    assert!(information(&info).is_err());

    let mut info = own;
    if let SpatialTreeNodeInfo::ReferenceFrame(frame) = &mut info.scroll_tree.nodes[0].info {
        frame.kind = ReferenceFrameKind::Perspective {
            scrolling_relative_to: Some(ExternalScrollId(0, OTHER_PAGE)),
        };
    }
    assert!(information(&info).is_err());
}

/// How long the gate goes through a list, once it has its bytes: one with nothing but rectangles,
/// and one of a long page, in which each paragraph has a clip of its own, a background, a hit test
/// and 80 letters. Run by hand, with `--release`:
/// `cargo test --release -p preck-broker --lib figures -- --ignored --nocapture`
#[test]
#[ignore = "prints figures"]
fn figures() {
    let glyphs = [GlyphInstance::default(); 80];
    let font = FontInstanceKey(IdNamespace(1), 1);
    for count in [250usize, 6_000, 60_000] {
        let rectangles = list(|builder| {
            for _ in 0..count {
                builder.push_rect(&common(), bounds(), ColorF::BLACK);
            }
        });
        // Five items, and the clip chain that a paragraph has.
        let page = list(|builder| {
            for _ in 0..count / 5 {
                let clip = builder.define_clip_rect(root().spatial_id, bounds());
                let place = SpaceAndClipInfo {
                    spatial_id: root().spatial_id,
                    clip_chain_id: builder.define_clip_chain(None, [clip]),
                };
                let common = CommonItemProperties::new(bounds(), place);
                builder.push_rect(&common, bounds(), ColorF::BLACK);
                let (chain, space) = (common.clip_chain_id, common.spatial_id);
                builder.push_hit_test(bounds(), chain, space, common.flags, (0, 0));
                builder.push_text(&common, bounds(), &glyphs, font, ColorF::BLACK, None);
            }
        });
        for (what, list) in [("rectangles", rectangles), ("a page", page)] {
            let mut taken: Vec<_> = (0..300)
                .map(|_| {
                    let start = Instant::now();
                    assert_eq!(embedded_pages(&list, PAGE), Ok(vec![]));
                    start.elapsed()
                })
                .collect();
            taken.sort();
            println!(
                "{what}, {count} items, {} bytes: {:?} median, {:?} 95th",
                list.items_data().len(),
                taken[150],
                taken[285],
            );
        }
    }
}
