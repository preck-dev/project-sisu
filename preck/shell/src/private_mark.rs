// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The mark of a private window at the left end of the row of tabs (rule PM1 of
//! `docs/design/ux/windows.md`): an icon and a word in a box with an edge. It is no control.

use iced::widget::{container, row, text};
use iced::{Center, Element};

use crate::icons::{Icon, Picture};
use crate::paint::Paint;
use crate::strings::private as words;
use crate::{fonts, look, tab_view};

/// The id of the box, which the window's survey finds its place by.
pub const ID: &str = "private-mark";

/// How wide the box is. It never gives way to the tabs.
pub fn width() -> f32 {
    (2.0 * look::TAB_PADDING +
        look::ICON_TAB +
        look::TAB_SPACING +
        tab_view::width_of(words::MARK, fonts::BOLD))
    .ceil()
}

/// `paint` is the paint of the row, and `scale` the window's pixels to a logical one.
pub fn mark<'a, M: 'a>(paint: Paint, scale: f32) -> Element<'a, M> {
    container(
        row![
            Picture::new(Icon::Private, look::ICON_TAB, scale),
            text(words::MARK)
                .size(look::SMALL_TEXT)
                .font(fonts::BOLD)
                .wrapping(text::Wrapping::None),
        ]
        .spacing(look::TAB_SPACING)
        .align_y(Center),
    )
    .id(ID)
    .center_x(width())
    .center_y(look::TAB_HEIGHT)
    .style(paint.private_mark())
    .into()
}
