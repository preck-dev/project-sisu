// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How the window's parts are drawn, in the colours of `palette.toml` and nothing else.
//!
//! Iced draws a button, a text field or a check box from its theme, and works out many of their
//! colours (the shade of a hovered button, the edge of a field) from a few. None of those would
//! have been measured by `etc/ci/check_palette.py`. So every widget of the window is given a style
//! from here, which takes each colour from a [`Role`], and Iced's theme is made from the same
//! colours only so that what has no style of its own (the background of the window, the colour
//! of plain text) is also one of them.

use iced::theme::Palette;
use iced::widget::{button, checkbox, container, radio, text_editor, text_input, toggler};
use iced::{Background, Border, Color, Shadow, Theme, Vector};

use crate::look::{self, Colours, Role};
use crate::tab::group::Colour;

#[cfg(test)]
thread_local! {
    /// How many lit rings this thread has styled, for `ring_tests.rs`.
    pub(crate) static LIT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The colours of the variant that is on. It is `Copy`, and each style is a closure that holds a
/// copy, so a window page and the toolbar are drawn from the same one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Paint {
    colours: Colours,
    /// Whether the ring of the keyboard is drawn (`focus::led_by_keyboard`).
    rings: bool,
    /// Whether the window's parts move (`docs/design/ux/motion.md`).
    motion: bool,
    /// Whether what is drawn stands on the row of tabs of a private window, whose ground is
    /// the text's colour (rule PM2 of `docs/design/ux/windows.md`).
    on_private_row: bool,
}

impl Paint {
    pub fn new(colours: Colours) -> Paint {
        Paint {
            colours,
            rings: true,
            motion: true,
            on_private_row: false,
        }
    }

    /// For what stands on the row of tabs of a private window. In high contrast nothing is
    /// turned round: the system names its pairs, and this is not one (rule PM3).
    #[must_use]
    pub fn private_row(self) -> Paint {
        Paint {
            on_private_row: !self.colours.high_contrast(),
            ..self
        }
    }

    /// For what stands on a ground of its own on that row: the shown tab, a group's band.
    #[must_use]
    pub fn own_ground(self) -> Paint {
        Paint {
            on_private_row: false,
            ..self
        }
    }

    /// Whether this is for the row of a private window that is turned round.
    pub fn is_turned(&self) -> bool {
        self.on_private_row
    }

    /// The colour of `role`, or the window's ground where it stands on the turned row.
    fn on_row(&self, role: Role) -> Color {
        self.colour(if self.on_private_row {
            Role::Background
        } else {
            role
        })
    }

    /// The same colours, with movement or with none (less motion).
    #[must_use]
    pub fn with_motion(self, motion: bool) -> Paint {
        Paint { motion, ..self }
    }

    /// Whether things slide.
    pub fn motion(&self) -> bool {
        self.motion
    }

    /// Whether colours fade under the pointer: not in high contrast, where the two colours of
    /// a change can be turned round and a mix of them hard to read.
    pub fn fades(&self) -> bool {
        self.motion && !self.colours.high_contrast()
    }

    /// The same colours, with the ring of the keyboard drawn or not.
    #[must_use]
    pub fn with_rings(self, rings: bool) -> Paint {
        Paint { rings, ..self }
    }

    /// Whether the ring of the keyboard is drawn.
    pub fn rings(&self) -> bool {
        self.rings
    }

    pub fn colour(&self, role: Role) -> Color {
        let [red, green, blue, opaque] = self.colours.get(role);
        Color::from_rgba8(red, green, blue, f32::from(opaque) / 255.0)
    }

    /// A square of one colour with the palette's line round it: a sample of a palette.
    pub fn swatch(self, role: Role) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            background: Some(self.colour(role).into()),
            border: Border {
                color: self.colour(Role::Edge),
                width: look::EDGE_WIDTH,
                radius: look::SMALL_RADIUS.into(),
            },
            ..container::Style::default()
        }
    }

    /// The circle round the letter of a search engine, which has no logo here.
    pub fn letter_circle(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            text_color: Some(self.colour(Role::Text)),
            background: Some(Background::Color(self.colour(Role::Panel))),
            border: self.edge(Role::Outline, look::LETTER_CIRCLE / 2.0),
            ..container::Style::default()
        }
    }

    /// The badge of a privacy level: its words and its line in the colour of the level.
    pub fn badge(self, colour: Role) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            text_color: Some(self.colour(colour)),
            border: self.edge(colour, look::SMALL_RADIUS),
            ..container::Style::default()
        }
    }

    /// One bar of the shape of a level: filled with the level's colour, or only its outline.
    pub fn level_bar(self, colour: Role, filled: bool) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            background: filled.then(|| self.colour(colour).into()),
            border: self.edge(if filled { colour } else { Role::Outline }, 1.0),
            ..container::Style::default()
        }
    }

    /// The mark "In use" of the search engine that is chosen.
    pub fn in_use(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            text_color: Some(self.colour(Role::CheckMark)),
            background: Some(Background::Color(self.colour(Role::Check))),
            border: Border {
                radius: look::SMALL_RADIUS.into(),
                ..Border::default()
            },
            ..container::Style::default()
        }
    }

    /// Iced's theme, made of the same colours.
    pub fn theme(&self) -> Theme {
        Theme::custom(
            "preck",
            Palette {
                background: self.colour(Role::Background),
                text: self.colour(Role::Text),
                primary: self.colour(Role::Check),
                success: self.colour(Role::Success),
                warning: self.colour(Role::Warning),
                danger: self.colour(Role::Danger),
            },
        )
    }

    fn edge(&self, colour: Role, radius: f32) -> Border {
        Border {
            color: self.colour(colour),
            width: look::EDGE_WIDTH,
            radius: radius.into(),
        }
    }

    /// A colour that a page's colour field is offered (`app/page_message.rs`): the colour
    /// itself, with the palette's line round it, which is wider where it is the chosen one, so
    /// that this does not rest on colour alone.
    pub fn offered(
        self,
        [red, green, blue]: [u8; 3],
        chosen: bool,
    ) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, _| {
            let mut border = self.edge(Role::Text, look::CARD_RADIUS);
            if chosen {
                border.width = look::RING_WIDTH * 2.0;
            }
            button::Style {
                background: Some(Background::Color(Color::from_rgb8(red, green, blue))),
                border,
                ..button::Style::default()
            }
        }
    }

    /// A panel: a tab, the status over the page, a tooltip.
    pub fn panel(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            text_color: Some(self.colour(Role::Text)),
            background: Some(Background::Color(self.colour(Role::Panel))),
            border: self.edge(Role::Edge, look::CARD_RADIUS),
            ..container::Style::default()
        }
    }

    /// The room inside a button that is a whole row of words, such as the switch of the site
    /// panel. In high contrast every button has a line round it, which the words must not
    /// touch; elsewhere the row has no face at rest and its words stand in line with the rest.
    pub fn row_button_padding(self) -> f32 {
        if self.colours.high_contrast() {
            look::GAP
        } else {
            0.0
        }
    }

    /// Whether a window with no title bar draws a border of its own: only in high contrast,
    /// where nothing else marks its edge.
    pub fn has_window_edge(self) -> bool {
        self.colours.high_contrast()
    }

    /// That border.
    pub fn window_edge(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            border: self.edge(Role::Edge, 0.0),
            ..container::Style::default()
        }
    }

    /// One of the three buttons of the window. It has no room round it, so the ring of the
    /// keyboard is its own edge.
    pub fn window_button(
        self,
        hovered: bool,
        keyboard: bool,
    ) -> impl Fn(&Theme, button::Status) -> button::Style {
        let band = self.band_button(Role::ButtonPressed);
        move |theme, status| {
            // Windows says where the pointer is; Iced never sees it there.
            let status = if hovered {
                button::Status::Hovered
            } else {
                status
            };
            let mut style = band(theme, status);
            if keyboard {
                style.border.color = self.on_row(Role::Ring);
                style.border.width = look::RING_WIDTH;
            }
            style
        }
    }

    /// The window's own ground, under what slides over the page.
    pub fn ground(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            text_color: Some(self.colour(Role::Text)),
            background: Some(Background::Color(self.colour(Role::Background))),
            ..container::Style::default()
        }
    }

    /// The band that the row of tabs stands in.
    pub fn strip(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            text_color: Some(self.on_row(Role::Text)),
            background: Some(Background::Color(self.colour(if self.on_private_row {
                Role::Text
            } else {
                Role::Strip
            }))),
            ..container::Style::default()
        }
    }

    /// The box with the words "Private" at the left of the row (rule PM1).
    pub fn private_mark(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            text_color: Some(self.on_row(Role::Text)),
            border: Border {
                color: self.on_row(Role::Edge),
                width: look::EDGE_WIDTH,
                radius: look::BUTTON_RADIUS.into(),
            },
            ..container::Style::default()
        }
    }

    /// The line under the row of a private window, in high contrast (rule PM3).
    pub fn private_line(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            background: Some(Background::Color(self.colour(Role::Text))),
            ..container::Style::default()
        }
    }

    /// A button on the band of the tabs, where the face of every other button under the pointer
    /// is the band's own colour: here it is `under`, which is told from what it lies on.
    pub fn band_button(self, under: Role) -> impl Fn(&Theme, button::Status) -> button::Style {
        let tool = self.tool_button(look::BUTTON_RADIUS);
        move |theme, status| {
            let mut style = tool(theme, status);
            if self.on_private_row && status == button::Status::Active {
                style.text_color = self.colour(Role::Background);
            }
            if !self.colours.high_contrast() && status == button::Status::Hovered {
                style.background = Some(Background::Color(self.colour(under)));
            }
            style
        }
    }

    /// The thin line between two tabs that are flat on the band. In high contrast each tab has
    /// its own edge, so there is none.
    pub fn tab_line(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            background: (!self.colours.high_contrast())
                .then(|| Background::Color(self.on_row(Role::Edge))),
            ..container::Style::default()
        }
    }

    /// The band of an open group of tabs, in the group's pale colour. In high contrast there is
    /// no colour: the group has an edge round it (rule GR12).
    pub fn group_band(self, colour: Colour) -> impl Fn(&Theme) -> container::Style {
        move |_| {
            let mut style = container::Style::default();
            if self.colours.high_contrast() {
                style.border = self.edge(Role::Edge, look::GROUP_RADIUS);
            } else {
                style.background = Some(Background::Color(self.group_colour(colour, 1)));
                style.border.radius = look::GROUP_RADIUS.into();
            }
            style
        }
    }

    /// The label of a group: its name in the strong colour. A folded one has the pale colour
    /// behind it, as it has no band. In high contrast the name is in the text's colour.
    pub fn group_label(self, colour: Colour, folded: bool) -> impl Fn(&Theme) -> container::Style {
        move |_| {
            let mut style = container::Style {
                text_color: Some(self.colour(Role::Text)),
                border: Border {
                    radius: look::BUTTON_RADIUS.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            };
            if !self.colours.high_contrast() {
                style.text_color = Some(self.group_colour(colour, 0));
                if folded {
                    style.background = Some(Background::Color(self.group_colour(colour, 1)));
                }
            } else if folded {
                style.border = self.edge(Role::Edge, look::BUTTON_RADIUS);
            }
            style
        }
    }

    /// The mark of a colour in the group's menu, beside its name. In high contrast there is no
    /// colour: the name alone tells it (rule GR12).
    pub fn group_swatch(self, colour: Colour) -> impl Fn(&Theme) -> container::Style {
        move |_| {
            let mut style = container::Style::default();
            if !self.colours.high_contrast() {
                style.background = Some(Background::Color(self.group_colour(colour, 0)));
                style.border.radius = look::BUTTON_RADIUS.into();
            }
            style
        }
    }

    fn group_colour(&self, colour: Colour, which: usize) -> Color {
        let [red, green, blue, opaque] = self.colours.group(colour as usize)[which];
        Color::from_rgba8(red, green, blue, f32::from(opaque) / 255.0)
    }

    /// A tab of the row. The one that is shown is raised out of the band, in the colour of the
    /// window with a soft shadow, and its name is bold, so that it is not told by a colour alone;
    /// the others are flat on the band. In high contrast every tab has its line and its face, and
    /// the one that is shown has the bar as well.
    pub fn tab(self, selected: bool, pointed: bool) -> impl Fn(&Theme) -> container::Style {
        move |_| {
            // A tab that is flat on the row has the row's ground; the others have their own.
            let flat = !selected && !pointed;
            let mut style = container::Style {
                text_color: Some(if flat {
                    self.on_row(Role::Text)
                } else {
                    self.colour(Role::Text)
                }),
                border: Border {
                    radius: look::BUTTON_RADIUS.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            };
            if self.colours.high_contrast() {
                style.background = Some(Background::Color(self.colour(if selected {
                    Role::Panel
                } else {
                    Role::Button
                })));
                style.border = self.edge(Role::Edge, look::BUTTON_RADIUS);
            } else if selected {
                style.background = Some(Background::Color(self.colour(Role::Background)));
                let [red, green, blue, opaque] = look::SHADOW;
                style.shadow = Shadow {
                    color: Color::from_rgba8(red, green, blue, f32::from(opaque) / 255.0),
                    offset: Vector::new(0.0, look::SHADOW_OFFSET),
                    blur_radius: look::SHADOW_BLUR,
                };
            } else if pointed {
                style.background = Some(Background::Color(self.colour(Role::ButtonPressed)));
            }
            style
        }
    }

    /// The bar along the top of the tab that is shown, in high contrast only: the colour of the
    /// text, which the palette measures against the panel it is on. Its space is there in every
    /// variant and on every tab, so that nothing moves.
    pub fn tab_bar(self, selected: bool) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            background: (selected && self.colours.high_contrast())
                .then(|| Background::Color(self.colour(Role::Text))),
            ..container::Style::default()
        }
    }

    /// The ring that shows which control has the keyboard. It is there, transparent, when the
    /// control does not have it, so that nothing moves when it does, and also when the pointer
    /// put the keyboard there (issue #730).
    pub fn ring(self, focused: bool) -> impl Fn(&Theme) -> container::Style {
        self.field_ring(focused && self.rings)
    }

    /// The line inside the ring round the page, in the colour of the window. The ring is drawn
    /// over the page, which may have any colour; this line keeps the two apart, as the clear
    /// space round a control does. It is there with the ring and only then.
    pub fn page_ring_line(self, focused: bool) -> impl Fn(&Theme) -> container::Style {
        let lit = focused && self.rings;
        move |_| container::Style {
            border: Border {
                color: if lit {
                    self.colour(Role::Background)
                } else {
                    Color::TRANSPARENT
                },
                width: look::RING_GAP,
                radius: (look::RING_RADIUS - look::RING_WIDTH).into(),
            },
            ..container::Style::default()
        }
    }

    /// The ring of what says that it is in use however the keyboard came there: a text field.
    pub fn field_ring(self, focused: bool) -> impl Fn(&Theme) -> container::Style {
        #[cfg(test)]
        if focused {
            LIT.set(LIT.get() + 1);
        }
        move |_| container::Style {
            border: Border {
                color: if focused {
                    self.on_row(Role::Ring)
                } else {
                    Color::TRANSPARENT
                },
                width: look::RING_WIDTH,
                radius: look::RING_RADIUS.into(),
            },
            ..container::Style::default()
        }
    }

    /// The square with a picture at the start of a row of a list.
    pub fn tile(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            text_color: Some(self.colour(Role::Text)),
            background: Some(Background::Color(self.colour(Role::Background))),
            border: self.edge(Role::Edge, look::BUTTON_RADIUS),
            ..container::Style::default()
        }
    }

    /// The bar at the bottom of a list: the text's colour as its ground, and the background's for
    /// its words. In high contrast it is a panel with its line.
    pub fn bar(self) -> impl Fn(&Theme) -> container::Style {
        move |_| {
            let (ground, words) = self.bar_colours();
            container::Style {
                text_color: Some(self.colour(words)),
                background: Some(Background::Color(self.colour(ground))),
                border: self.edge(Role::Edge, look::FIELD_RADIUS),
                ..container::Style::default()
            }
        }
    }

    fn bar_colours(self) -> (Role, Role) {
        if self.colours.high_contrast() {
            (Role::Panel, Role::Text)
        } else {
            (Role::Text, Role::Background)
        }
    }

    /// The button on that bar. Under the pointer it is turned round: the words' colour becomes
    /// its ground.
    pub fn bar_button(self) -> impl Fn(&Theme, button::Status) -> button::Style {
        let whole = self.button_of(look::BUTTON_RADIUS);
        move |theme, status| {
            if self.colours.high_contrast() {
                return whole(theme, status);
            }
            let (ground, words) = self.bar_colours();
            let (ground, words) = match status {
                button::Status::Hovered | button::Status::Pressed => (words, ground),
                button::Status::Active | button::Status::Disabled => (ground, words),
            };
            button::Style {
                background: Some(Background::Color(self.colour(ground))),
                text_color: self.colour(words),
                border: self.edge(Role::Edge, look::BUTTON_RADIUS),
                ..button::Style::default()
            }
        }
    }

    /// The ring of the button on that bar, in the colour of the bar's words, which is read
    /// against the bar's ground.
    pub fn bar_ring(self, focused: bool) -> impl Fn(&Theme) -> container::Style {
        let ring = self.ring(focused);
        move |theme| {
            let mut style = ring(theme);
            if focused && self.rings && !self.colours.high_contrast() {
                style.border.color = self.colour(self.bar_colours().1);
            }
            style
        }
    }

    pub fn button(self) -> impl Fn(&Theme, button::Status) -> button::Style {
        self.button_of(look::BUTTON_RADIUS)
    }

    /// A small button inside something else (the site button, the star, the zoom).
    pub fn small_button(self) -> impl Fn(&Theme, button::Status) -> button::Style {
        self.button_of(look::SMALL_RADIUS)
    }

    fn button_of(self, radius: f32) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, status| {
            let (face, text, edge) = match status {
                button::Status::Active => (Role::Button, Role::Text, Role::Edge),
                button::Status::Hovered => (Role::ButtonHover, Role::ButtonActiveText, Role::Edge),
                button::Status::Pressed => {
                    (Role::ButtonPressed, Role::ButtonActiveText, Role::Edge)
                },
                button::Status::Disabled => (
                    Role::Disabled,
                    Role::DisabledText,
                    if self.colours.high_contrast() {
                        Role::DisabledText
                    } else {
                        Role::Edge
                    },
                ),
            };
            button::Style {
                background: Some(Background::Color(self.colour(face))),
                text_color: self.colour(text),
                border: self.edge(edge, radius),
                ..button::Style::default()
            }
        }
    }

    /// A link among words: no face and no line, in the colour of the text.
    pub fn link(self) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, _| button::Style {
            background: None,
            text_color: self.colour(Role::Text),
            ..button::Style::default()
        }
    }

    /// A button of the toolbar or of the row of tabs, which carries its own words or mark: at
    /// rest it has no face and no line of its own. In high contrast it is as every button is.
    pub fn tool_button(self, radius: f32) -> impl Fn(&Theme, button::Status) -> button::Style {
        let whole = self.button_of(radius);
        move |theme, status| {
            let mut style = whole(theme, status);
            let at_rest = matches!(status, button::Status::Active | button::Status::Disabled);
            if !self.colours.high_contrast() {
                style.border.width = 0.0;
                if at_rest {
                    style.background = None;
                }
            }
            style
        }
    }

    /// The words and icons that are quieter than the text: the headings, counts and icons of the
    /// sidebar, and the icons of the menu's entries. `muted` is false for what is chosen or
    /// greyed, which keeps the colour its words have. In high contrast nothing is quieter.
    pub fn quiet(self, muted: bool) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            text_color: (muted && !self.colours.high_contrast())
                .then(|| self.colour(Role::Placeholder)),
            ..container::Style::default()
        }
    }

    /// The zoom row of the menu, which is no button: its word and icon are greyed as those of
    /// a greyed entry are, where the page cannot be zoomed (MN5).
    pub fn zoom_row(self, zoomable: bool) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            text_color: (!zoomable).then(|| self.colour(Role::DisabledText)),
            ..container::Style::default()
        }
    }

    /// A dividing line, of the sidebar or between two groups of the menu.
    pub fn rule(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            background: Some(Background::Color(self.colour(Role::Edge))),
            ..container::Style::default()
        }
    }

    /// The line under the toolbar: a band on the surface, with no edge of its own (sketch 12).
    pub fn line_band(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            text_color: Some(self.colour(Role::Text)),
            background: Some(Background::Color(self.colour(Role::Panel))),
            ..container::Style::default()
        }
    }

    /// A row of the sidebar: the chosen one has the face of the band.
    pub fn category(self, selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
        let tool = self.tool_button(look::BUTTON_RADIUS);
        move |theme, status| {
            let mut style = tool(theme, status);
            if selected && status == button::Status::Active && !self.colours.high_contrast() {
                style.background = Some(Background::Color(self.colour(Role::Strip)));
            }
            style
        }
    }

    /// The menu: a card on the window's colour. The design gives it a wide soft shadow, which is
    /// left out: the software renderer (`iced_tiny_skia` 0.14.1) draws a shadow without the clip
    /// of the part it draws again, so that each redraw of a part laid the shadow over the whole
    /// menu once more.
    pub fn menu(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            text_color: Some(self.colour(Role::Text)),
            background: Some(Background::Color(self.colour(Role::Background))),
            border: self.edge(Role::Edge, look::CARD_RADIUS),
            ..container::Style::default()
        }
    }

    /// A row of the menu: flat until the pointer is on it. The ring is its own line, so that the
    /// rows stand as close as the design draws them; in high contrast too it has no other line,
    /// which the ring could be taken for.
    pub fn menu_row(self, focused: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
        let focused = focused && self.rings;
        #[cfg(test)]
        if focused {
            LIT.set(LIT.get() + 1);
        }
        let tool = self.tool_button(look::BUTTON_RADIUS);
        move |theme, status| {
            // The key beside the words is in the quieter colour, which a pressed face is too
            // dark for (4.4 to 1 in Fjord light): a pressed row keeps the face of the pointer.
            let status = match status {
                button::Status::Pressed if self.muted().is_some() => button::Status::Hovered,
                status => status,
            };
            let mut style = tool(theme, status);
            style.border = Border {
                color: self.colour(Role::Ring),
                width: if focused { look::RING_WIDTH } else { 0.0 },
                radius: look::BUTTON_RADIUS.into(),
            };
            style
        }
    }

    /// A line of the panel under the address field. The line that Enter is about has the face
    /// of the band; the row that the arrow keys are on has the ring as well, so that it is not
    /// told by a colour alone (rule A8); the pointer marks a line by its face only. In high
    /// contrast no face changes, and the lines are told by their edges.
    pub fn suggestion_row(
        self,
        marked: bool,
        lit: bool,
    ) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, status| {
            let pointed = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let high = self.colours.high_contrast();
            let width = if lit {
                look::RING_WIDTH
            } else if high && (marked || pointed) {
                look::EDGE_WIDTH
            } else {
                0.0
            };
            button::Style {
                text_color: self.colour(Role::Text),
                background: (!high && (marked || pointed))
                    .then(|| Background::Color(self.colour(Role::Strip))),
                border: Border {
                    color: self.colour(Role::Ring),
                    width,
                    radius: look::BUTTON_RADIUS.into(),
                },
                ..button::Style::default()
            }
        }
    }

    /// The box inside the menu that holds the line about an update.
    pub fn inset(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            background: Some(Background::Color(self.colour(Role::Panel))),
            border: if self.colours.high_contrast() {
                self.edge(Role::Edge, look::BUTTON_RADIUS)
            } else {
                Border {
                    radius: look::BUTTON_RADIUS.into(),
                    ..Border::default()
                }
            },
            ..container::Style::default()
        }
    }

    /// The dot on the menu button: a shape, with a line of the window's colour round it.
    pub fn dot(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            background: Some(Background::Color(self.colour(Role::Text))),
            border: Border {
                color: self.colour(Role::Background),
                width: look::MENU_DOT_RING,
                radius: (look::MENU_DOT / 2.0 + look::MENU_DOT_RING).into(),
            },
            ..container::Style::default()
        }
    }

    /// The colour of the quieter words beside an entry, its key. In high contrast there is
    /// none: they are drawn as the entry's words are, also while the pointer is on the row.
    pub fn muted(self) -> Option<Color> {
        (!self.colours.high_contrast()).then(|| self.colour(Role::Placeholder))
    }

    pub fn field(self) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
        move |_, status| {
            let disabled = matches!(status, text_input::Status::Disabled);
            let text = if disabled {
                Role::DisabledText
            } else {
                Role::Text
            };
            text_input::Style {
                background: Background::Color(self.colour(Role::Field)),
                border: self.edge(
                    if disabled {
                        Role::DisabledText
                    } else {
                        Role::Edge
                    },
                    look::FIELD_RADIUS,
                ),
                icon: self.colour(text),
                placeholder: self.colour(Role::Placeholder),
                value: self.colour(text),
                selection: self.colour(Role::Selection),
            }
        }
    }

    /// The address field: the site button, the text and the star in one box. It is on the
    /// surface, and on the background while it has the keyboard.
    pub fn address_box(self, focused: bool) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            text_color: Some(self.colour(Role::Text)),
            background: Some(Background::Color(self.colour(if focused {
                Role::Background
            } else {
                Role::Field
            }))),
            border: self.edge(Role::Edge, look::FIELD_RADIUS),
            ..container::Style::default()
        }
    }

    /// The text field inside [`Paint::address_box`], with no face and no line of its own. At
    /// rest its text is not drawn: `resting_view.rs` draws the address over it.
    pub fn address_text(
        self,
        resting: bool,
    ) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
        let field = self.field();
        move |theme, status| {
            let mut style = field(theme, status);
            style.background = Background::Color(Color::TRANSPARENT);
            style.border.width = 0.0;
            if resting {
                style.value = Color::TRANSPARENT;
                style.selection = Color::TRANSPARENT;
            }
            style
        }
    }

    /// The line that moves along the lower edge of the toolbar while a page loads (rule NG1): one
    /// colour, of the palette, with no edge.
    pub fn loading(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            background: Some(Background::Color(self.colour(Role::Ring))),
            ..container::Style::default()
        }
    }

    /// What has arrived of a download, on its row's bar.
    pub fn arrived(self) -> impl Fn(&Theme) -> container::Style {
        move |_| self.bar_part(Some(Role::Ring))
    }

    /// The whole length of a row's bar, under what has arrived. In high contrast it is not
    /// drawn: the line that divides has there the colour of what has arrived.
    pub fn not_arrived(self) -> impl Fn(&Theme) -> container::Style {
        move |_| self.bar_part((!self.colours.high_contrast()).then_some(Role::Edge))
    }

    fn bar_part(self, colour: Option<Role>) -> container::Style {
        container::Style {
            background: colour.map(|colour| Background::Color(self.colour(colour))),
            border: Border {
                radius: look::DOWNLOADS_BAR_RADIUS.into(),
                ..Border::default()
            },
            ..container::Style::default()
        }
    }

    /// A choice of a group (the report page): a ring with a dot in it when it is the one chosen.
    pub fn radio(self) -> impl Fn(&Theme, radio::Status) -> radio::Style {
        move |_, status| {
            let (selected, hovered) = match status {
                radio::Status::Active { is_selected } => (is_selected, false),
                radio::Status::Hovered { is_selected } => (is_selected, true),
            };
            radio::Style {
                background: Background::Color(self.colour(if hovered {
                    Role::ButtonHover
                } else {
                    Role::Field
                })),
                dot_color: self.colour(if selected { Role::Check } else { Role::Field }),
                border_width: look::EDGE_WIDTH,
                border_color: self.colour(Role::Outline),
                text_color: Some(self.colour(Role::Text)),
            }
        }
    }

    /// The text that can be read and selected and not typed into (the report on the report page).
    pub fn editor(self) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
        move |_, status| {
            let edge = match status {
                text_editor::Status::Disabled => Role::DisabledText,
                _ => Role::Edge,
            };
            text_editor::Style {
                background: Background::Color(self.colour(Role::Field)),
                border: self.edge(edge, look::FIELD_RADIUS),
                placeholder: self.colour(Role::Placeholder),
                value: self.colour(Role::Text),
                selection: self.colour(Role::Selection),
            }
        }
    }

    /// A switch: the knob is at the right when it is on, so that it is not told by a colour
    /// alone. Off, it has the outline of a check box.
    pub fn switch(self) -> impl Fn(&Theme, toggler::Status) -> toggler::Style {
        move |_, status| {
            let on = match status {
                toggler::Status::Active { is_toggled } |
                toggler::Status::Hovered { is_toggled } |
                toggler::Status::Disabled { is_toggled } => is_toggled,
            };
            let (track, knob, edge) = if on {
                (Role::Check, Role::CheckMark, Role::Check)
            } else {
                (Role::Field, Role::Outline, Role::Outline)
            };
            toggler::Style {
                background: Background::Color(self.colour(track)),
                background_border_width: look::EDGE_WIDTH,
                background_border_color: self.colour(edge),
                foreground: Background::Color(self.colour(knob)),
                foreground_border_width: 0.0,
                foreground_border_color: Color::TRANSPARENT,
                text_color: Some(self.colour(Role::Text)),
                border_radius: None,
                padding_ratio: 0.1,
            }
        }
    }

    pub fn checkbox(self) -> impl Fn(&Theme, checkbox::Status) -> checkbox::Style {
        move |_, status| {
            let (checked, disabled) = match status {
                checkbox::Status::Active { is_checked } |
                checkbox::Status::Hovered { is_checked } => (is_checked, false),
                checkbox::Status::Disabled { is_checked } => (is_checked, true),
            };
            let edge = if disabled {
                Role::DisabledText
            } else {
                Role::Outline
            };
            checkbox::Style {
                background: Background::Color(self.colour(if checked {
                    Role::Check
                } else {
                    Role::Field
                })),
                icon_color: self.colour(Role::CheckMark),
                border: self.edge(edge, look::CHECK_RADIUS),
                text_color: Some(self.colour(if disabled {
                    Role::DisabledText
                } else {
                    Role::Text
                })),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use iced::widget::{button, checkbox, radio};

    use super::*;
    use crate::look::{Scheme, System, Variant};

    fn paint(variant: Variant) -> Paint {
        Paint::new(Colours::new(Scheme::Fjord, variant, &System::default()))
    }

    #[test]
    fn a_tool_button_at_rest_has_no_face_and_no_line_except_in_high_contrast() {
        for status in [button::Status::Active, button::Status::Disabled] {
            let light = paint(Variant::Light);
            let style = light.tool_button(look::BUTTON_RADIUS)(&light.theme(), status);
            assert_eq!(style.background, None);
            assert_eq!(style.border.width, 0.0);
            let high = paint(Variant::HighContrast);
            let style = high.tool_button(look::BUTTON_RADIUS)(&high.theme(), status);
            assert!(style.background.is_some());
            assert_eq!(style.border.width, look::EDGE_WIDTH);
        }
        let light = paint(Variant::Light);
        let hovered =
            light.tool_button(look::BUTTON_RADIUS)(&light.theme(), button::Status::Hovered);
        assert!(hovered.background.is_some());
    }

    #[test]
    fn what_has_arrived_of_a_download_can_be_told_from_the_rest_in_every_look() {
        for scheme in Scheme::ALL {
            for variant in Variant::ALL {
                let paint = Paint::new(Colours::new(scheme, variant, &System::default()));
                let theme = paint.theme();
                let under = Some(Background::Color(paint.colour(Role::Panel)));
                let arrived = paint.arrived()(&theme).background;
                // Where the rest is not drawn, what lies under it is seen.
                let rest = paint.not_arrived()(&theme).background.or(under);
                assert!(arrived.is_some(), "{scheme:?} {variant:?}");
                assert_ne!(arrived, rest, "{scheme:?} {variant:?}");
                assert_ne!(arrived, under, "{scheme:?} {variant:?}");
            }
        }
    }

    #[test]
    fn the_words_of_a_row_that_is_a_button_keep_off_its_line_in_high_contrast() {
        assert_eq!(paint(Variant::Light).row_button_padding(), 0.0);
        assert_eq!(paint(Variant::HighContrast).row_button_padding(), look::GAP);
    }

    #[test]
    fn the_open_category_of_settings_has_the_face_of_the_band() {
        let light = paint(Variant::Light);
        let theme = light.theme();
        let at_rest = button::Status::Active;
        assert_eq!(
            light.category(true)(&theme, at_rest).background,
            Some(Background::Color(light.colour(Role::Strip)))
        );
        assert_eq!(light.category(false)(&theme, at_rest).background, None);
        // In high contrast every button keeps its own face and line.
        let high = paint(Variant::HighContrast);
        assert_eq!(
            high.category(true)(&theme, at_rest).background,
            Some(Background::Color(high.colour(Role::Button)))
        );
    }

    #[test]
    fn without_the_keyboard_only_a_field_keeps_its_ring() {
        for variant in Variant::ALL {
            let clicked = paint(variant).with_rings(false);
            let typed = paint(variant).with_rings(true);
            let theme = typed.theme();
            let ring = typed.colour(Role::Ring);
            assert_eq!(clicked.ring(true)(&theme).border.color, Color::TRANSPARENT);
            assert_eq!(typed.ring(true)(&theme).border.color, ring);
            assert_eq!(clicked.field_ring(true)(&theme).border.color, ring);
            assert_eq!(
                clicked.field_ring(false)(&theme).border.color,
                Color::TRANSPARENT
            );
            // A row of the menu has a line of its own for its ring.
            let at_rest = button::Status::Active;
            assert_eq!(clicked.menu_row(true)(&theme, at_rest).border.width, 0.0);
            assert_eq!(
                typed.menu_row(true)(&theme, at_rest).border.width,
                look::RING_WIDTH
            );
        }
    }

    #[test]
    fn the_key_of_a_menu_row_can_be_read_on_every_face_of_the_row() {
        // Not a pair of palette.toml: in high contrast the key has no colour of its own.
        for scheme in Scheme::ALL {
            for variant in Variant::ALL {
                let paint = Paint::new(Colours::new(scheme, variant, &System::default()));
                let Some(key) = paint.muted() else {
                    continue;
                };
                let theme = paint.theme();
                for status in [button::Status::Hovered, button::Status::Pressed] {
                    let style = paint.menu_row(false)(&theme, status);
                    let Some(Background::Color(face)) = style.background else {
                        panic!("a row under the pointer has a face");
                    };
                    let found = key.relative_contrast(face);
                    assert!(found >= 4.5, "{scheme:?} {variant:?} {status:?}: {found}");
                }
            }
        }
    }

    #[test]
    fn a_row_of_the_menu_has_a_line_only_when_it_has_the_keyboard() {
        for variant in Variant::ALL {
            let paint = paint(variant);
            let theme = paint.theme();
            let at_rest = button::Status::Active;
            assert_eq!(paint.menu_row(false)(&theme, at_rest).border.width, 0.0);
            let ringed = paint.menu_row(true)(&theme, at_rest).border;
            assert_eq!(ringed.width, look::RING_WIDTH);
            assert_eq!(ringed.color, paint.colour(Role::Ring));
        }
        let high = paint(Variant::HighContrast);
        assert_eq!(high.muted(), None);
        let light = paint(Variant::Light);
        assert_eq!(light.muted(), Some(light.colour(Role::Placeholder)));
        // An entry's icon is as quiet as its key, and a greyed one is as grey as the words.
        let quiet = |paint: Paint, enabled| paint.quiet(enabled)(&paint.theme()).text_color;
        assert_eq!(quiet(light, true), light.muted());
        assert_eq!(quiet(light, false), None);
        assert_eq!(quiet(high, true), None);
        // The software renderer smears a shadow over the menu (see `Paint::menu`).
        assert_eq!(light.menu()(&light.theme()).shadow, Shadow::default());
    }

    #[test]
    fn the_zoom_row_is_greyed_where_the_page_cannot_be_zoomed() {
        for variant in [Variant::Light, Variant::HighContrast] {
            let paint = paint(variant);
            let colour = |zoomable| paint.zoom_row(zoomable)(&paint.theme()).text_color;
            assert_eq!(colour(false), Some(paint.colour(Role::DisabledText)));
            assert_eq!(colour(true), None);
        }
    }

    #[test]
    fn what_is_pointed_at_on_the_band_changes_in_every_palette() {
        for (scheme, variant) in Scheme::ALL
            .into_iter()
            .flat_map(|scheme| Variant::ALL.map(|variant| (scheme, variant)))
        {
            let paint = Paint::new(Colours::new(scheme, variant, &System::default()));
            let theme = paint.theme();
            let hovered = |style: button::Style| style.background;
            let band = Some(Background::Color(paint.colour(Role::Strip)));
            let tab = paint.tab(false, true)(&theme).background;
            let new_tab = hovered(paint.band_button(Role::ButtonPressed)(
                &theme,
                button::Status::Hovered,
            ));
            // The button that closes a tab which is flat on the band, on the pointed tab's face.
            let close = hovered(paint.band_button(Role::Background)(
                &theme,
                button::Status::Hovered,
            ));
            assert_ne!(new_tab, band, "{scheme:?} {variant:?}");
            assert_ne!(close, band, "{scheme:?} {variant:?}");
            assert_ne!(close, tab, "{scheme:?} {variant:?}");
            // And the one on the shown tab, on the window's own colour.
            let shown = paint.tab(true, false)(&theme).background;
            let on_shown = hovered(paint.tool_button(look::SMALL_RADIUS)(
                &theme,
                button::Status::Hovered,
            ));
            assert_ne!(on_shown, shown, "{scheme:?} {variant:?}");
        }
    }

    #[test]
    fn the_line_between_tabs_is_drawn_except_in_high_contrast() {
        let light = paint(Variant::Light);
        assert!(light.tab_line()(&light.theme()).background.is_some());
        assert!(!light.has_window_edge());
        let high = paint(Variant::HighContrast);
        assert!(high.tab_line()(&high.theme()).background.is_none());
        assert!(high.has_window_edge());
        assert_eq!(
            high.window_edge()(&high.theme()).border.width,
            look::EDGE_WIDTH
        );
    }

    #[test]
    fn a_window_button_shows_the_pointer_and_the_keyboard() {
        for variant in Variant::ALL {
            let paint = paint(variant);
            let theme = paint.theme();
            let face = |hovered, keyboard| {
                paint.window_button(hovered, keyboard)(&theme, button::Status::Active)
            };
            let resting = face(false, false);
            let pointed = face(true, false);
            assert!(
                pointed.background != resting.background || pointed.border != resting.border,
                "{variant:?}"
            );
            let ringed = face(false, true);
            assert_eq!(ringed.border.width, look::RING_WIDTH, "{variant:?}");
            assert_eq!(ringed.border.color, paint.colour(Role::Ring), "{variant:?}");
        }
    }

    #[test]
    fn the_shown_tab_is_raised_and_in_high_contrast_has_the_bar() {
        let light = paint(Variant::Light);
        let theme = light.theme();
        let shown = light.tab(true, false)(&theme);
        assert_eq!(
            shown.background,
            Some(Background::Color(light.colour(Role::Background)))
        );
        assert!(shown.shadow.blur_radius > 0.0);
        assert_eq!(light.tab(false, false)(&theme).background, None);
        // The tab under the pointer has a face, and no shadow: it is not the shown one.
        let pointed = light.tab(false, true)(&theme);
        assert_eq!(
            pointed.background,
            Some(Background::Color(light.colour(Role::ButtonPressed)))
        );
        assert_eq!(pointed.shadow, Shadow::default());
        assert_eq!(light.tab_bar(true)(&theme).background, None);
        let high = paint(Variant::HighContrast);
        assert!(high.tab_bar(true)(&theme).background.is_some());
        assert!(high.tab_bar(false)(&theme).background.is_none());
        for selected in [true, false] {
            let style = high.tab(selected, false)(&theme);
            assert_eq!(style.border.width, look::EDGE_WIDTH);
            assert_eq!(style.shadow, Shadow::default());
        }
    }

    #[test]
    fn what_is_known_by_its_outline_is_drawn_in_the_outlines_colour() {
        for variant in Variant::ALL {
            let paint = paint(variant);
            let theme = paint.theme();
            let outline = paint.colour(Role::Outline);
            let empty = radio::Status::Active { is_selected: false };
            assert_eq!(paint.radio()(&theme, empty).border_color, outline);
            let unticked = checkbox::Status::Active { is_checked: false };
            assert_eq!(paint.checkbox()(&theme, unticked).border.color, outline);
        }
    }

    #[test]
    fn the_corners_are_those_of_the_design() {
        let paint = paint(Variant::Light);
        let theme = paint.theme();
        let radius = |style: button::Style| style.border.radius.top_left;
        assert_eq!(radius(paint.button()(&theme, button::Status::Active)), 8.0);
        assert_eq!(
            radius(paint.small_button()(&theme, button::Status::Active)),
            6.0
        );
        assert_eq!(paint.panel()(&theme).border.radius.top_left, 12.0);
        assert_eq!(paint.tab(true, false)(&theme).border.radius.top_left, 8.0);
        let field = paint.field()(&theme, iced::widget::text_input::Status::Active);
        assert_eq!(field.border.radius.top_left, 10.0);
    }
}
