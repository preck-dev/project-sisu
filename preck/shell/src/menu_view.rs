// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Draws the menu button and the menu (`docs/design/ux/menu.md`, sketch 6 of the design), from
//! the data of [`crate::menu`].

use iced::advanced::widget::Id;
use iced::widget::{
    Space, Stack, button, center, column, container, mouse_area, row, scrollable, text, tooltip,
};
use iced::{Element, Fill, Length};

use crate::access::{Part, State};
use crate::icons::{Icon, Picture};
use crate::menu::{Entry, Item, Menu, Stop};
use crate::paint::Paint;
use crate::strings::menu as words;
use crate::{look, tap};

/// The ids that the survey finds the parts by.
pub const BUTTON_ID: &str = "menu-button";
pub const MENU_ID: &str = "menu";
pub const LINE_ID: &str = "menu-line";
pub const SCROLL_ID: &str = "menu-scroll";

/// The id of a control of the menu.
pub fn stop_id(stop: Stop) -> Id {
    Id::from(format!("menu-stop-{stop:?}"))
}

/// The icon of an entry. `None` for one whose command is not built, which the menu leaves out
/// (rule MN4).
fn entry_icon(entry: Entry) -> Option<Icon> {
    match entry {
        Entry::NewTab => Some(Icon::NewTab),
        Entry::NewWindow => Some(Icon::NewWindow),
        Entry::NewPrivateWindow => Some(Icon::Private),
        Entry::Bookmarks => Some(Icon::Bookmarks),
        Entry::History => Some(Icon::History),
        Entry::Downloads => Some(Icon::Downloads),
        Entry::Zoom => Some(Icon::Zoom),
        Entry::Find => Some(Icon::Find),
        Entry::Settings => Some(Icon::Settings),
        Entry::About => Some(Icon::About),
        Entry::Print => None,
    }
}

/// The icon before an entry's words, quieter than they are. A greyed entry's is as grey as
/// its words.
fn before_words<'a, M: 'a>(
    paint: Paint,
    entry: Entry,
    enabled: bool,
    scale: f32,
) -> Element<'a, M> {
    let picture: Element<'a, M> = match entry_icon(entry) {
        Some(icon) => Picture::new(icon, look::MENU_ICON, scale).into(),
        None => Space::new()
            .width(Length::Fixed(look::MENU_ICON))
            .height(Length::Fixed(look::MENU_ICON))
            .into(),
    };
    container(picture).style(paint.quiet(enabled)).into()
}

/// The menu button, the last of the toolbar (rule MN1), with its dot (rule MN9). It has no
/// tooltip while the menu is open, which the tip would lie over.
pub fn menu_button<'a, M: Clone + 'static>(
    paint: Paint,
    open: bool,
    dot: bool,
    focused: bool,
    scale: f32,
    press: M,
) -> Element<'a, M> {
    let face = crate::animate::button(
        paint,
        button(center(Picture::new(
            Icon::Menu,
            look::MENU_BUTTON_ICON,
            scale,
        )))
        .width(look::TARGET)
        .height(look::TARGET)
        .padding(0)
        .on_press(press),
        paint.tool_button(look::BUTTON_RADIUS),
        true,
    );
    let tip: Element<'a, M> = if open {
        Space::new().into()
    } else {
        container(text(words::MENU).size(look::SMALL_TEXT))
            .padding(look::GAP)
            .style(paint.panel())
            .into()
    };
    let mut stack = Stack::new().push(tooltip(face, tip, tooltip::Position::Bottom));
    if dot {
        let side = look::MENU_DOT + 2.0 * look::MENU_DOT_RING;
        stack = stack.push(
            container(
                container(Space::new())
                    .width(Length::Fixed(side))
                    .height(Length::Fixed(side))
                    .style(paint.dot()),
            )
            .width(Fill)
            .padding(look::MENU_DOT_INSET)
            .align_right(Fill),
        );
    }
    container(container(stack).id(Id::new(BUTTON_ID)))
        .padding(look::RING_WIDTH + look::RING_GAP)
        .style(paint.ring(focused))
        .into()
}

/// A ring round a control that has a line of its own, there and transparent when it does not
/// have the keyboard.
fn ringed<'a, M: 'a>(
    paint: Paint,
    stop: Stop,
    control: impl Into<Element<'a, M>>,
    focused: bool,
) -> Element<'a, M> {
    container(container(control).id(stop_id(stop)))
        .padding(look::RING_WIDTH + look::RING_GAP)
        .style(paint.ring(focused))
        .into()
}

/// One of the three buttons of the zoom row.
fn zoom_button<'a, M: Clone + 'static>(
    paint: Paint,
    stop: Stop,
    face: Element<'a, M>,
    width: Length,
    usable: bool,
    focused: bool,
    press: impl Fn(Stop) -> M,
) -> Element<'a, M> {
    // A button with an icon alone has its width, and the icon stands in the middle of it.
    let side = match width {
        Length::Fixed(_) => 0.0,
        _ => look::MENU_ZOOM_SIDE,
    };
    ringed(
        paint,
        stop,
        crate::animate::button(
            paint,
            button(container(face).center_y(Fill))
                .width(width)
                .height(look::MENU_ZOOM_TARGET)
                .padding([0.0, side])
                .on_press_maybe(usable.then(|| press(stop))),
            paint.button(),
            usable,
        ),
        focused,
    )
}

/// An entry: its icon, its words, and its key at the right.
fn entry<'a, M: Clone + 'static>(
    paint: Paint,
    item: &Item,
    keyboard: Option<Stop>,
    scale: f32,
    press: impl Fn(Stop) -> M,
) -> Element<'a, M> {
    let stop = Stop::Entry(item.entry);
    let mut face = row![
        before_words(paint, item.entry, item.enabled, scale),
        text(item.entry.label()).size(look::TEXT).width(Fill),
    ]
    .spacing(look::MENU_ROW_GAP)
    .align_y(iced::Center);
    if let Some(keys) = &item.keys {
        let mut keys = text(keys.clone()).size(look::SMALL_TEXT);
        if let Some(colour) = paint.muted().filter(|_| item.enabled) {
            keys = keys.color(colour);
        }
        face = face.push(keys);
    }
    container(crate::animate::button(
        paint,
        button(container(face).center_y(Fill))
            .width(Fill)
            .height(look::MENU_ROW)
            .padding([0.0, look::MENU_ROW_SIDE])
            .on_press_maybe(item.enabled.then(|| press(stop))),
        paint.menu_row(keyboard == Some(stop)),
        item.enabled,
    ))
    .id(stop_id(stop))
    .into()
}

/// The menu, `width` wide. `keyboard` is the control that has the keyboard. `inside` is what a
/// click on the menu that is on no control sends, so that it reaches nothing under the menu.
pub fn menu<'a, M: Clone + 'static>(
    paint: Paint,
    menu: &Menu,
    keyboard: Option<Stop>,
    width: f32,
    scale: f32,
    press: impl Fn(Stop) -> M + Copy,
    inside: M,
) -> Element<'a, M> {
    let mut body = column![].width(Fill);
    if let Some((line, its_button)) = &menu.line {
        // The button has the room of the ring round it: the words are moved in by the same, so
        // that the two begin on one line.
        let room = look::RING_WIDTH + look::RING_GAP;
        let mut said = column![
            container(text(line.clone()).size(look::TEXT)).padding(iced::Padding::ZERO.left(room))
        ]
        .spacing(look::GAP);
        if let Some(kind) = its_button {
            said = said.push(ringed(
                paint,
                Stop::Update,
                crate::animate::button(
                    paint,
                    button(container(text(kind.label()).size(look::TEXT)).center_y(Fill))
                        .height(look::MENU_LINE_BUTTON)
                        .padding([0.0, look::BUTTON_SIDE])
                        .on_press(press(Stop::Update)),
                    paint.button(),
                    true,
                ),
                keyboard == Some(Stop::Update),
            ));
        }
        body = body.push(
            container(
                container(said)
                    .id(Id::new(LINE_ID))
                    .width(Fill)
                    .padding([look::MENU_LINE_PADDING, look::MENU_ROW_SIDE - room])
                    .style(paint.inset()),
            )
            .padding(iced::Padding::ZERO.bottom(look::MENU_PADDING)),
        );
    }
    for (index, group) in menu.groups.iter().enumerate() {
        if index > 0 {
            body = body.push(
                container(
                    container(Space::new())
                        .width(Fill)
                        .height(look::EDGE_WIDTH)
                        .style(paint.rule()),
                )
                .padding([look::MENU_PADDING, look::MENU_ROW_SIDE]),
            );
        }
        for item in group {
            if item.entry != Entry::Zoom {
                body = body.push(entry(paint, item, keyboard, scale, press));
                continue;
            }
            let three = [
                (
                    Stop::ZoomOut,
                    center(Picture::new(Icon::ZoomOut, look::MENU_ZOOM_ICON, scale)).into(),
                    Length::Fixed(look::MENU_ZOOM_TARGET),
                ),
                (
                    Stop::ZoomReset,
                    text(menu.zoom_words()).size(look::TEXT).into(),
                    Length::Shrink,
                ),
                (
                    Stop::ZoomIn,
                    center(Picture::new(Icon::NewTab, look::MENU_ZOOM_ICON, scale)).into(),
                    Length::Fixed(look::MENU_ZOOM_TARGET),
                ),
            ];
            let mut line = row![
                before_words(paint, Entry::Zoom, menu.zoomable, scale),
                text(item.entry.label()).size(look::TEXT).width(Fill),
            ]
            .spacing(look::MENU_ROW_GAP)
            .align_y(iced::Center);
            let mut buttons = row![].align_y(iced::Center);
            for (stop, face, button_width) in three {
                buttons = buttons.push(zoom_button(
                    paint,
                    stop,
                    face,
                    button_width,
                    menu.zoomable,
                    keyboard == Some(stop),
                    press,
                ));
            }
            line = line.push(buttons);
            body = body.push(
                container(line)
                    .height(look::MENU_ZOOM_ROW)
                    .center_y(look::MENU_ZOOM_ROW)
                    .style(paint.zoom_row(menu.zoomable))
                    .padding(iced::Padding {
                        left: look::MENU_ROW_SIDE,
                        right: look::MENU_ROW_SIDE - look::RING_WIDTH - look::RING_GAP,
                        ..iced::Padding::ZERO
                    }),
            );
        }
    }
    // The bar of a menu that scrolls stands in the menu's padding at the right, which is given
    // to the body for that, so that it lies over no key and no ring.
    let bar = scrollable::Scrollbar::new()
        .width(look::MENU_PADDING - 2.0 * look::EDGE_WIDTH)
        .scroller_width(look::MENU_PADDING - 2.0 * look::EDGE_WIDTH)
        .margin(look::EDGE_WIDTH);
    mouse_area(
        container(
            scrollable(tap::area(
                body.padding(iced::Padding::ZERO.right(look::MENU_PADDING)),
                None,
            ))
            .direction(scrollable::Direction::Vertical(bar))
            .id(Id::new(SCROLL_ID))
            .height(Length::Shrink),
        )
        .id(Id::new(MENU_ID))
        .padding(iced::Padding::new(look::MENU_PADDING).right(0.0))
        .width(Length::Fixed(width))
        .style(paint.menu()),
    )
    .on_press(inside)
    .into()
}

/// The parts whose place is asked for, each with the id it has in Iced.
pub fn wanted(state: &State) -> Vec<(Id, Part)> {
    let mut parts = vec![(Id::new(BUTTON_ID), Part::MenuButton)];
    if let Some(menu) = &state.menu {
        parts.push((Id::new(MENU_ID), Part::Menu));
        parts.push((Id::new(LINE_ID), Part::MenuLine));
        // The controls that are greyed have a place too.
        let mut stops = menu.stops();
        for item in menu.items().filter(|item| !item.enabled) {
            match item.entry {
                Entry::Zoom => stops.extend([Stop::ZoomOut, Stop::ZoomReset, Stop::ZoomIn]),
                entry => stops.push(Stop::Entry(entry)),
            }
        }
        for stop in stops {
            parts.push((stop_id(stop), Part::MenuStop(stop)));
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names of the icons are those of the design; an entry whose command is not built has
    /// none, because it is not shown (rule MN4).
    #[test]
    fn each_entry_that_is_shown_has_its_icon() {
        for entry in Entry::ALL {
            let name = match entry {
                Entry::NewTab => Some("plus"),
                Entry::NewWindow => Some("app-window"),
                Entry::NewPrivateWindow => Some("eye-off"),
                Entry::Bookmarks => Some("bookmark"),
                Entry::History => Some("rotate-ccw-clock"),
                Entry::Downloads => Some("download"),
                Entry::Zoom => Some("zoom-in"),
                Entry::Find => Some("search"),
                Entry::Settings => Some("settings"),
                Entry::About => Some("info"),
                Entry::Print => None,
            };
            assert_eq!(entry_icon(entry).map(Icon::name), name, "{entry:?}");
        }
    }
}
