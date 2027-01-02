// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The step of the search engine as it is laid out: all engines at once in the window that it
//! opens, each on one line.

use iced::advanced::layout::{Layout, Limits};
use iced::advanced::widget::{Id, Operation};
use iced::{Font, Pixels, Vector};

use super::*;
use crate::first_run::Due;

#[derive(Default)]
struct Places {
    /// The height of the part that scrolls, and that of what is in it.
    part: (f32, f32),
    engines: Vec<Rectangle>,
}

impl Operation for Places {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if (0..ENGINES.len()).any(|at| id == Some(&engine_id(at))) {
            self.engines.push(bounds);
        }
    }

    fn scrollable(
        &mut self,
        _id: Option<&Id>,
        bounds: Rectangle,
        content_bounds: Rectangle,
        _translation: Vector,
        _state: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        self.part = (bounds.height, content_bounds.height);
    }
}

fn laid_out(width: f32, height: f32) -> Places {
    let paint = Paint::new(look::Colours::new(
        look::Scheme::default(),
        look::Variant::Light,
        &look::System::default(),
    ));
    let screen = Screen::new(Due {
        legal: false,
        search: true,
    });
    let mut element = view(paint, &screen, false, width);
    let mut tree = Tree::new(&element);
    let renderer = crate::drawing::processor_renderer(Font::DEFAULT, Pixels(look::TEXT));
    let limits = Limits::new(Size::ZERO, Size::new(width, height));
    let node = element
        .as_widget_mut()
        .layout(&mut tree, &renderer, &limits);
    let mut places = Places::default();
    element
        .as_widget_mut()
        .operate(&mut tree, Layout::new(&node), &renderer, &mut places);
    places
}

#[test]
fn all_engines_are_seen_at_once_in_the_window_that_the_step_opens() {
    let places = laid_out(look::FIRST_RUN_SEARCH_WIDTH, look::FIRST_RUN_SEARCH_HEIGHT);
    assert_eq!(places.engines.len(), ENGINES.len());
    let (shown, all) = places.part;
    assert!(all <= shown, "it scrolls: {all} in {shown}");
}

#[test]
fn a_narrow_window_has_the_badge_under_the_sentence() {
    let wide = laid_out(look::PAGE_COLUMN, 2000.0).engines[0].height;
    let narrow = laid_out(look::PAGE_COLUMN - 1.0, 2000.0).engines[0].height;
    assert!(narrow > wide + look::SMALL_TARGET, "{narrow} {wide}");
}
