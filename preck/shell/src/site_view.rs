// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Draws the site button and its panel (sections 3, 5 and 8 of `docs/design/ux/site-button.md`).
//!
//! What is drawn is made from the same data that the accessibility tree is made from
//! ([`crate::site_button::Button`] and [`crate::panel::Panel`]), so that the two cannot say
//! different things. The shape is one of the window's icons ([`crate::icons`]), in the colour of
//! the button's text. Iced's buttons cannot hold the keyboard, so a ring is drawn round the
//! control that has it, as for every other control of the window.

use iced::advanced::widget::Id;
use iced::widget::{
    Space, button, column, container, mouse_area, row, scrollable, text, toggler, tooltip,
};
use iced::{Element, Fill, Length};

use crate::animate::Switch;
use crate::focus::Focus;
use crate::icons::{Icon, Picture};
use crate::paint::Paint;
use crate::panel::{Control, Panel, Row, Section};
use crate::site_button::Button;
use crate::{fonts, look, strings};

/// The ids that the survey finds the places of the button and of the panel by.
pub const BUTTON_ID: &str = "site-button";
pub const PANEL_ID: &str = "site-panel";
pub const HEADING_ID: &str = "site-panel-heading";
/// The id of the part of the panel that scrolls, which is all of it.
pub const SCROLL_ID: &str = "site-panel-scroll";

/// The id of a control of the panel.
pub fn control_id(control: Control) -> Id {
    Id::from(control.id())
}

/// How wide the panel is, in logical pixels.
const PANEL_WIDTH: f32 = look::SITE_PANEL_WIDTH;

/// How tall the panel may be before it scrolls.
const PANEL_MAX_HEIGHT: f32 = look::SITE_PANEL_MAX_HEIGHT;

/// The room that the ring takes round a control. Words that are no control are set in by it,
/// so that they stand in line with the edges of the buttons.
const RING: f32 = look::RING_WIDTH + look::RING_GAP;

/// A ring round a control that has the keyboard, there and transparent when it does not.
fn ring<'a, M: 'a>(
    paint: Paint,
    control: impl Into<Element<'a, M>>,
    focused: bool,
) -> iced::widget::Container<'a, M> {
    container(control).padding(RING).style(paint.ring(focused))
}

/// The site button: its shape, then the number or the words "Not secure" (rules SB1 to SB6). The
/// tooltip says what the button says to a screen reader (rule SA1).
pub fn site_button<'a, M: Clone + 'a>(
    paint: Paint,
    site: &Button,
    scale: f32,
    focused: bool,
    press: M,
) -> Element<'a, M> {
    // The row fills the button's height, so that the shape and the words stand in its middle.
    let mut face = row![Picture::new(site.shape.into(), look::ICON_SITE, scale)]
        .spacing(look::SITE_GAP)
        .height(Fill)
        .align_y(iced::Center);
    if let Some(words) = site.words {
        face = face.push(text(words).size(look::SMALL_TEXT).font(fonts::BOLD));
    } else if let Some(number) = &site.number {
        face = face.push(
            text(number.clone())
                .size(look::SMALL_TEXT)
                .font(fonts::BOLD),
        );
    }
    ring(
        paint,
        container(tooltip(
            crate::animate::button(
                paint,
                button(face)
                    .height(look::FIELD_BUTTON)
                    .padding([0.0, look::SITE_PADDING])
                    .on_press(press),
                paint.small_button(),
                true,
            ),
            container(text(site.description.clone()).size(look::SMALL_TEXT))
                .padding(look::GAP)
                .max_width(PANEL_WIDTH)
                .style(paint.panel()),
            tooltip::Position::Bottom,
        ))
        .id(Id::new(BUTTON_ID)),
        focused,
    )
    .into()
}

/// Words of the panel that are no control: they wrap, and stand in line with the buttons.
fn words<'a, M: 'a>(words: String) -> iced::widget::Container<'a, M> {
    container(text(words).size(look::TEXT).width(Fill))
        .padding([0.0, RING])
        .width(Fill)
}

/// The same, small and quieter: the second line of a pair.
fn quiet<'a, M: 'a>(paint: Paint, words: String) -> iced::widget::Container<'a, M> {
    container(
        text(words)
            .size(look::SMALL_TEXT)
            .color_maybe(paint.muted())
            .width(Fill),
    )
    .padding([0.0, RING])
    .width(Fill)
}

/// The words that head a section or the first of a pair.
fn strong<'a, M: 'a>(words: String) -> iced::widget::Container<'a, M> {
    container(text(words).size(look::TEXT).font(fonts::BOLD).width(Fill))
        .padding([0.0, RING])
        .width(Fill)
}

/// A control of the panel: a button with its words, and a ring when it has the keyboard.
fn control<'a, M: Clone + 'a>(
    paint: Paint,
    which: Control,
    face: Element<'a, M>,
    focus: Focus,
    press: fn(Control) -> M,
) -> Element<'a, M> {
    ring(
        paint,
        container(crate::animate::button(
            paint,
            button(face)
                .height(look::TARGET)
                .padding([look::BUTTON_PADDING, look::BUTTON_SIDE])
                .on_press(press(which)),
            paint.button(),
            true,
        ))
        .id(control_id(which)),
        focus == Focus::Panel(which),
    )
    .into()
}

/// The switch's row: its label and what turning it does, then the switch with its word. The
/// whole row is the press area. The state is a word, "On" or "Off", as well as the place of the
/// knob (rule SP5), so that colour is not the only sign of it.
fn switch<'a, M: Clone + 'a>(
    paint: Paint,
    label: &'static str,
    under: Option<&str>,
    on: bool,
    focus: Focus,
    press: fn(Control) -> M,
) -> Element<'a, M> {
    let mut names = column![text(label).size(look::TEXT).font(fonts::BOLD)]
        .spacing(look::LINE_GAP)
        .width(Fill);
    if let Some(under) = under {
        names = names.push(
            text(under.to_owned())
                .size(look::SMALL_TEXT)
                .color_maybe(paint.muted()),
        );
    }
    let state = if on {
        strings::SWITCH_ON
    } else {
        strings::SWITCH_OFF
    };
    let face = row![
        names,
        text(state).size(look::TEXT),
        // With no action of its own: the press is the row's. The panel has one switch.
        Switch::new(
            toggler(on).size(look::SWITCH_HEIGHT).style(paint.switch()),
            on,
            paint,
            0,
        ),
    ]
    .spacing(look::GAP)
    .align_y(iced::Center)
    .width(Fill);
    ring(
        paint,
        container(crate::animate::button(
            paint,
            button(face)
                .width(Fill)
                .padding(paint.row_button_padding())
                .on_press(press(Control::Switch)),
            paint.tool_button(look::BUTTON_RADIUS),
            true,
        ))
        .id(control_id(Control::Switch)),
        focus == Focus::Panel(Control::Switch),
    )
    .into()
}

/// The rows of one section.
fn rows<'a, M: Clone + 'a>(
    paint: Paint,
    section: &Section,
    scale: f32,
    focus: Focus,
    press: fn(Control) -> M,
) -> Element<'a, M> {
    let connection = section.name == strings::SECTION_CONNECTION;
    let mut rows = column![].spacing(look::LINE_GAP).width(Fill);
    // The sentence under the switch's label is drawn in the switch's row.
    let mut drawn = None;
    // "Cancel" of the question about the site's data, until "Clear" comes to stand beside it.
    let mut cancel = None;
    for (index, row_of) in section.rows.iter().enumerate() {
        let element: Element<'a, M> = match row_of {
            Row::Text(line) if drawn == Some(line.as_str()) => continue,
            // The connection is two lines: what it is, and what that means.
            Row::Text(line) if connection && index == 0 => strong(line.clone()).into(),
            Row::Text(line) if connection => quiet(paint, line.clone()).into(),
            Row::Text(line) => words(line.clone()).into(),
            Row::Title(line) => strong(line.clone()).into(),
            Row::Switch {
                label,
                on,
                description,
            } => {
                let under = section
                    .rows
                    .iter()
                    .any(|row| matches!(row, Row::Text(line) if line == description))
                    .then_some(description.as_str());
                drawn = under;
                switch(paint, label, under, *on, focus, press)
            },
            Row::Button {
                control: which,
                beside,
                label,
                ..
            } => {
                let mut face = row![].spacing(look::GAP).align_y(iced::Center);
                let icon = match which {
                    Control::ClearData => Some(Icon::Delete),
                    Control::Settings => Some(Icon::Settings),
                    _ => None,
                };
                if let Some(icon) = icon {
                    face = face.push(Picture::new(icon, look::ICON_FIELD, scale));
                }
                // The two steps of "Site not working?" carry their number on the button.
                let numbered = matches!(which, Control::StepOne | Control::StepTwo);
                let label = match beside {
                    Some(number) if numbered => format!("{number} {label}"),
                    _ => label.clone(),
                };
                let button = control(
                    paint,
                    *which,
                    face.push(text(label).size(look::TEXT)).into(),
                    focus,
                    press,
                );
                match beside {
                    Some(line) if !numbered => {
                        // A permission is what it is, and under it its state.
                        let permission = matches!(which, Control::Remove(_) | Control::Ask(_));
                        let left: Element<'a, M> = match line.split_once(": ") {
                            Some((what, state)) if permission => {
                                column![words(what.to_owned()), quiet(paint, state.to_owned())]
                                    .spacing(look::LINE_GAP)
                                    .width(Fill)
                                    .into()
                            },
                            _ => words(line.clone()).into(),
                        };
                        row![left, button]
                            .spacing(look::GAP)
                            .align_y(iced::Center)
                            .into()
                    },
                    _ if *which == Control::ClearCancel => {
                        cancel = Some(button);
                        continue;
                    },
                    _ if *which == Control::ClearConfirm => {
                        let mut both = row![Space::new().width(Fill)].spacing(look::GAP);
                        if let Some(cancel) = cancel.take() {
                            both = both.push(cancel);
                        }
                        both.push(button).into()
                    },
                    _ => button,
                }
            },
            Row::Address {
                kind,
                address,
                times,
            } => {
                let mut line = format!("{kind}  {address}");
                if let Some(times) = times {
                    line.push_str(&format!("  {times}"));
                }
                words(line).into()
            },
        };
        rows = rows.push(element);
    }
    rows.into()
}

/// A part of the panel, with the room round it.
fn block<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    container(content)
        .padding([look::PANEL_BLOCK_PADDING, look::PANEL_BLOCK_SIDE - RING])
        .width(Fill)
        .into()
}

/// The panel, drawn from what [`Panel::new`] made.
pub fn panel<'a, M: Clone + 'a>(
    paint: Paint,
    panel: &Panel,
    scale: f32,
    focus: Focus,
    press: fn(Control) -> M,
) -> Element<'a, M> {
    let mut head = column![ring(
        paint,
        container(
            text(panel.heading.clone())
                .size(look::PANEL_HEADING)
                .font(fonts::BOLD)
        )
        .id(Id::new(HEADING_ID)),
        focus == Focus::Heading,
    )]
    .width(Fill);
    for line in &panel.under_heading {
        head = head.push(quiet(paint, line.clone()));
    }
    let mut body = column![block(head)].width(Fill);
    for section in &panel.sections {
        // A line stands over each part.
        body = body.push(
            container(Space::new())
                .width(Fill)
                .height(look::EDGE_WIDTH)
                .style(paint.rule()),
        );
        body = body.push(block(rows(paint, section, scale, focus, press)));
    }
    // A click inside the panel is the panel's: it reaches nothing under it.
    mouse_area(
        container(
            scrollable(body)
                .id(Id::new(SCROLL_ID))
                .height(Length::Shrink),
        )
        .id(Id::new(PANEL_ID))
        // The panel's own edge stays in view round the lines.
        .padding(look::EDGE_WIDTH)
        .width(Length::Fixed(PANEL_WIDTH))
        .max_height(PANEL_MAX_HEIGHT)
        .style(paint.panel()),
    )
    .into()
}
