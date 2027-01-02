// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The shapes of boxes in the PDF: rectangles with round corners and borders.

use krilla::color::rgb;
use krilla::geom::{Path, PathBuilder};
use krilla::num::NormalizedF32;
use krilla::paint::{Fill, FillRule, LineCap, Stroke, StrokeDash};
use krilla::surface::Surface;
use style::values::computed::BorderStyle;
use webrender_api::units::{LayoutPoint, LayoutRect, LayoutSideOffsets, LayoutSize};
use webrender_api::{BorderRadius, ColorF};

use super::{offset_radii, rgba};
use crate::geom::PhysicalSides;
use crate::style_ext::BorderStyleColor;

/// As far from the origin as anything is drawn. A box that clips only one axis has no end in
/// the other.
const FAR: f32 = 1e6;

/// How far along a quarter of an ellipse the control points of its Bézier curve are.
const KAPPA: f32 = 0.552_284_8;

pub(super) fn paint_of(color: ColorF) -> (rgb::Color, NormalizedF32) {
    let byte = |channel: f32| (channel * 255.).round() as u8;
    (
        rgb::Color::new(byte(color.r), byte(color.g), byte(color.b)),
        NormalizedF32::new(color.a).unwrap_or(NormalizedF32::ONE),
    )
}

fn add_rounded_rect(path: &mut PathBuilder, rect: LayoutRect, radii: BorderRadius) {
    let clamp = |value: f32| value.clamp(-FAR, FAR);
    let (left, top) = (clamp(rect.min.x), clamp(rect.min.y));
    let (right, bottom) = (clamp(rect.max.x).max(left), clamp(rect.max.y).max(top));
    // A corner with no length in one direction is sharp.
    let corner = |radius: LayoutSize| {
        if radius.width > 0. && radius.height > 0. {
            (radius.width, radius.height)
        } else {
            (0., 0.)
        }
    };
    let (top_left_x, top_left_y) = corner(radii.top_left);
    let (top_right_x, top_right_y) = corner(radii.top_right);
    let (bottom_right_x, bottom_right_y) = corner(radii.bottom_right);
    let (bottom_left_x, bottom_left_y) = corner(radii.bottom_left);
    let rest = 1. - KAPPA;

    path.move_to(left + top_left_x, top);
    path.line_to(right - top_right_x, top);
    if top_right_x > 0. {
        path.cubic_to(
            right - top_right_x * rest,
            top,
            right,
            top + top_right_y * rest,
            right,
            top + top_right_y,
        );
    }
    path.line_to(right, bottom - bottom_right_y);
    if bottom_right_x > 0. {
        path.cubic_to(
            right,
            bottom - bottom_right_y * rest,
            right - bottom_right_x * rest,
            bottom,
            right - bottom_right_x,
            bottom,
        );
    }
    path.line_to(left + bottom_left_x, bottom);
    if bottom_left_x > 0. {
        path.cubic_to(
            left + bottom_left_x * rest,
            bottom,
            left,
            bottom - bottom_left_y * rest,
            left,
            bottom - bottom_left_y,
        );
    }
    path.line_to(left, top + top_left_y);
    if top_left_x > 0. {
        path.cubic_to(
            left,
            top + top_left_y * rest,
            left + top_left_x * rest,
            top,
            left + top_left_x,
            top,
        );
    }
    path.close();
}

/// `None` where nothing is left of it.
pub(super) fn rounded_rect(rect: LayoutRect, radii: BorderRadius) -> Option<Path> {
    let mut path = PathBuilder::new();
    add_rounded_rect(&mut path, rect, radii);
    path.finish()
}

fn fill(surface: &mut Surface, path: Option<Path>, color: ColorF, rule: FillRule) {
    let Some(path) = path else {
        return;
    };
    let (paint, opacity) = paint_of(color);
    surface.set_fill(Some(Fill {
        paint: paint.into(),
        opacity,
        rule,
    }));
    surface.draw_path(&path);
    surface.set_fill(None);
}

pub(super) fn fill_rounded_rect(
    surface: &mut Surface,
    rect: LayoutRect,
    radii: BorderRadius,
    color: ColorF,
) {
    if color.a > 0. && !rect.is_empty() {
        fill(surface, rounded_rect(rect, radii), color, FillRule::NonZero);
    }
}

/// `rect` without `widths` on its sides, with the corners that go with it.
fn inset(
    rect: LayoutRect,
    radii: BorderRadius,
    widths: LayoutSideOffsets,
) -> (LayoutRect, BorderRadius) {
    let min = LayoutPoint::new(rect.min.x + widths.left, rect.min.y + widths.top);
    let max = LayoutPoint::new(
        (rect.max.x - widths.right).max(min.x),
        (rect.max.y - widths.bottom).max(min.y),
    );
    (LayoutRect::new(min, max), offset_radii(radii, -widths))
}

/// What is between two parts of the border's width, each a fraction of it from its outer edge.
fn ring(
    rect: LayoutRect,
    radii: BorderRadius,
    widths: LayoutSideOffsets,
    from: f32,
    to: f32,
) -> Option<Path> {
    let mut path = PathBuilder::new();
    for fraction in [from, to] {
        let (rect, radii) = inset(rect, radii, widths * fraction);
        add_rounded_rect(&mut path, rect, radii);
    }
    path.finish()
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

/// The part of `rect` that is the side's: the four are cut apart along the lines from the
/// outer corners to the inner ones, and on to the middle.
fn part_of_side(rect: LayoutRect, widths: LayoutSideOffsets, side: Side) -> Option<Path> {
    let middle = rect.center();
    let mitre = |corner: LayoutPoint, across: f32, down: f32| {
        let along = (rect.width() / 2. / across).min(rect.height() / 2. / down);
        if !along.is_finite() {
            return corner;
        }
        let x = if corner.x < middle.x { across } else { -across };
        let y = if corner.y < middle.y { down } else { -down };
        LayoutPoint::new(corner.x + x * along, corner.y + y * along)
    };
    let top_left = rect.min;
    let top_right = LayoutPoint::new(rect.max.x, rect.min.y);
    let bottom_right = rect.max;
    let bottom_left = LayoutPoint::new(rect.min.x, rect.max.y);
    let ((first, first_widths), (second, second_widths)) = match side {
        Side::Top => (
            (top_left, (widths.left, widths.top)),
            (top_right, (widths.right, widths.top)),
        ),
        Side::Right => (
            (top_right, (widths.right, widths.top)),
            (bottom_right, (widths.right, widths.bottom)),
        ),
        Side::Bottom => (
            (bottom_right, (widths.right, widths.bottom)),
            (bottom_left, (widths.left, widths.bottom)),
        ),
        Side::Left => (
            (bottom_left, (widths.left, widths.bottom)),
            (top_left, (widths.left, widths.top)),
        ),
    };
    let mut path = PathBuilder::new();
    path.move_to(first.x, first.y);
    path.line_to(second.x, second.y);
    for point in [
        mitre(second, second_widths.0, second_widths.1),
        middle,
        mitre(first, first_widths.0, first_widths.1),
    ] {
        path.line_to(point.x, point.y);
    }
    path.close();
    path.finish()
}

/// The darker colour of the two that `inset`, `outset`, `groove` and `ridge` are made of, and
/// the lighter one. Black has no darker one, so there the lighter one is grey.
fn shades(color: ColorF) -> (ColorF, ColorF) {
    if color.r.max(color.g).max(color.b) < 0.1 {
        return (color, ColorF::new(0.3, 0.3, 0.3, color.a));
    }
    let dark = ColorF::new(
        color.r * 2. / 3.,
        color.g * 2. / 3.,
        color.b * 2. / 3.,
        color.a,
    );
    (dark, color)
}

/// One side of a border, clipped to its part of the box by the caller.
fn draw_side(
    surface: &mut Surface,
    rect: LayoutRect,
    radii: BorderRadius,
    widths: LayoutSideOffsets,
    side: Side,
    style_color: &BorderStyleColor,
) {
    let color = rgba(style_color.color);
    let width = match side {
        Side::Top => widths.top,
        Side::Right => widths.right,
        Side::Bottom => widths.bottom,
        Side::Left => widths.left,
    };
    let (dark, light) = shades(color);
    // Light comes from the top left, so what is sunk in is dark there.
    let (sunk, raised) = match side {
        Side::Top | Side::Left => (dark, light),
        Side::Right | Side::Bottom => (light, dark),
    };
    let mut band = |surface: &mut Surface, from, to, color| {
        fill(
            surface,
            ring(rect, radii, widths, from, to),
            color,
            FillRule::EvenOdd,
        );
    };
    match style_color.style {
        BorderStyle::None | BorderStyle::Hidden => {},
        BorderStyle::Solid => band(surface, 0., 1., color),
        BorderStyle::Double => {
            band(surface, 0., 1. / 3., color);
            band(surface, 2. / 3., 1., color);
        },
        BorderStyle::Inset => band(surface, 0., 1., sunk),
        BorderStyle::Outset => band(surface, 0., 1., raised),
        BorderStyle::Groove => {
            band(surface, 0., 0.5, sunk);
            band(surface, 0.5, 1., raised);
        },
        BorderStyle::Ridge => {
            band(surface, 0., 0.5, raised);
            band(surface, 0.5, 1., sunk);
        },
        BorderStyle::Dashed | BorderStyle::Dotted => {
            let (middle, middle_radii) = inset(rect, radii, widths * 0.5);
            let Some(path) = rounded_rect(middle, middle_radii) else {
                return;
            };
            let (paint, opacity) = paint_of(color);
            let dotted = style_color.style == BorderStyle::Dotted;
            surface.set_stroke(Some(Stroke {
                paint: paint.into(),
                width,
                opacity,
                line_cap: if dotted {
                    LineCap::Round
                } else {
                    LineCap::default()
                },
                dash: Some(StrokeDash {
                    array: if dotted {
                        vec![0., 2. * width]
                    } else {
                        vec![3. * width, 3. * width]
                    },
                    offset: 0.,
                }),
                ..Default::default()
            }));
            surface.draw_path(&path);
            surface.set_stroke(None);
        },
    }
}

/// A border of `widths` along the inside of `rect`, whose outer corners are `radii`.
pub(super) fn draw_border(
    surface: &mut Surface,
    rect: LayoutRect,
    radii: BorderRadius,
    widths: LayoutSideOffsets,
    sides: &PhysicalSides<BorderStyleColor>,
) {
    if rect.is_empty() {
        return;
    }
    let all = [
        (Side::Top, widths.top, &sides.top),
        (Side::Right, widths.right, &sides.right),
        (Side::Bottom, widths.bottom, &sides.bottom),
        (Side::Left, widths.left, &sides.left),
    ];
    // One shape where the sides cannot be told apart, so that no seam shows between them.
    if sides.top.style == BorderStyle::Solid && all.iter().all(|(_, _, side)| **side == sides.top) {
        fill(
            surface,
            ring(rect, radii, widths, 0., 1.),
            rgba(sides.top.color),
            FillRule::EvenOdd,
        );
        return;
    }
    for (side, width, style_color) in all {
        if width <= 0. || rgba(style_color.color).a <= 0. {
            continue;
        }
        let Some(part) = part_of_side(rect, widths, side) else {
            continue;
        };
        surface.push_clip_path(&part, &FillRule::NonZero);
        draw_side(surface, rect, radii, widths, side, style_color);
        surface.pop();
    }
}
