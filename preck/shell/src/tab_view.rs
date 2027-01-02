// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How the row of tabs is drawn, in Iced (`docs/design/ux/tabs.md`, rules TB1 to TB3).
//!
//! The row is one line under the system's title bar: the tabs side by side, flat on the band,
//! each with its icon and its words, and after the last the button that opens a new tab. The tab
//! that is shown is raised and has its button that closes it; the others have theirs when the
//! pointer or the keyboard is on them. When the tabs do not fit, the tabs scroll and the button
//! stays at the end of the row. The sums are in
//! `tab_row.rs` (how wide a tab is) and in `group_row.rs` (where each thing is and which is under
//! the pointer); which tab is shown, which has the keyboard and what a press does are the
//! window's (`app.rs`). Iced's buttons cannot take the
//! keyboard (`docs/shell.md`), so the window keeps it itself and these functions only draw the
//! ring round the control that has it.

use iced::advanced::text::{self as core_text, Paragraph as _};
use iced::advanced::widget;
use iced::widget::{
    Space, button, center, column, container, image, mouse_area, row, scrollable, stack, text,
    tooltip,
};
use iced::{Element, Fill, Length, Point};

use crate::animate::{Faded, Place, Shares, Slots, mix};
use crate::commands::Command;
use crate::drawing::Drawer;
use crate::group_row::{Entry, Hit, Strip};
use crate::icons::{Icon, Picture};
use crate::look::Role;
use crate::paint::Paint;
use crate::raised::{OnProcessor, Raised, drawn_by};
use crate::site_icon::SiteIcon;
use crate::tab::TabId;
use crate::tab::group::GroupId;
use crate::tab_row::{has_close, line_before};
use crate::{ellipsis, fonts, group_view, look};

/// The part of the row that scrolls.
const SCROLL_ID: &str = "tabs";

/// The id of the tab with this number, which the window's survey finds the place of.
pub fn tab_id(index: usize) -> widget::Id {
    widget::Id::from(format!("tab-{index}"))
}

/// The id of the part of the row that scrolls.
pub fn scroll_id() -> widget::Id {
    widget::Id::new(SCROLL_ID)
}

/// The id of the button that opens a new tab: the name of its command, as every button's is.
pub fn new_tab_id() -> widget::Id {
    widget::Id::new(Command::NewTab.name())
}

/// What the pointer on the row sends.
pub struct Handlers<M> {
    /// The pointer moved over the tabs: how far from their left edge.
    pub moved: fn(Point) -> M,
    /// The left button was pressed on a tab (not on its button).
    pub pressed: M,
    /// The left button was let go over the row. It reaches the window in the order of the
    /// press, which the release that is heard anywhere does not (rule TB7).
    pub released: M,
    /// The middle button was let go over the tabs.
    pub middle: M,
    /// The button that closes the tab with this number was pressed.
    pub close: fn(usize) -> M,
    /// The tabs scrolled: how far.
    pub scrolled: fn(f32) -> M,
    /// The button that opens a new tab was pressed.
    pub open: M,
    /// The pointer left the tabs.
    pub left: M,
    /// The right button was pressed on a tab or on the button that opens one. It must be taken
    /// here: the row behind would take it for a press on the title bar. A menu of a tab can be
    /// opened from this.
    pub context: M,
    /// The right button was pressed on the tabs themselves: on a tab, its menu opens. The
    /// window knows where the pointer is.
    pub tab_context: M,
}

/// What stands on a tab beside its words.
pub struct Mark {
    /// The page's own icon, drawn where there is no site's icon.
    pub icon: Icon,
    pub site: Option<SiteIcon>,
    /// Whether its page uses the camera. The words of the tab say it as well (rule TB10).
    pub camera: bool,
}

/// What a thing of the row is, from one picture to the next.
#[derive(Clone, Copy, PartialEq)]
enum Key {
    /// The band of an open group.
    Band(GroupId),
    Label(GroupId),
    Tab(TabId),
    /// The row that scrolls, and after it the button that opens a tab.
    Row,
    NewTab,
}

/// What the row shows: the words of each tab, which is shown, and which has the keyboard.
pub struct Tabs<'a> {
    pub labels: &'a [String],
    /// Which tab each is.
    pub ids: &'a [TabId],
    /// How wide the row has room to be: when that changes, nothing slides.
    pub room: f32,
    pub shown: usize,
    /// The tab that has the keyboard, if one has.
    pub keyboard: Option<usize>,
    /// Whether the button that opens a tab has the keyboard.
    pub button_keyboard: bool,
    /// The window's physical pixels to one logical pixel, for the icons.
    pub scale: f32,
    /// One for each tab.
    pub marks: &'a [Mark],
    /// The tab that the pointer is on.
    pub pointed: Option<usize>,
    /// The labels of the groups.
    pub groups: &'a [group_view::Label],
    /// The label that has the keyboard, if one has.
    pub label_keyboard: Option<GroupId>,
    /// Whether a title that is cut shows its tooltip: not while the menu of a tab is open, as the
    /// tooltip would lie over its entries.
    pub hints: bool,
    /// The tab or the label that a dragged tab is held on, long enough to join it: it has the
    /// ring (rule GR5 of `tab-groups.md`).
    pub marked: Option<Hit>,
    /// What is dragged, and is drawn under the pointer above the rest (rule TB7).
    pub lifted: Option<Lifted>,
}

/// What a drag has taken hold of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Taken {
    Tab(TabId),
    /// A label, with the tabs of its group.
    Group(GroupId),
}

/// What is held, and how far from its place in the row it is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lifted {
    pub what: Taken,
    pub by: f32,
}

/// A ring round a control, drawn when it has the keyboard. The room for it is there all the
/// time: between two tabs it is the space that parts them.
fn ring<'a, M: 'a>(
    paint: Paint,
    control: impl Into<Element<'a, M>>,
    focused: bool,
) -> iced::widget::Container<'a, M> {
    container(control)
        .padding(look::RING_WIDTH)
        .style(paint.ring(focused))
}

/// How the button that closes a tab is drawn: not the same on the shown tab as on the others.
type CrossStyle = Box<dyn Fn(&iced::Theme, button::Status) -> button::Style>;

/// The icon at the left of a tab: the site's own, or the page's.
fn mark<'a, M: 'a>(mark: &Mark, scale: f32) -> Element<'a, M> {
    match &mark.site {
        Some(site) => {
            let pixels = &site.0;
            let handle = pixels.handle.get_or_init(|| {
                image::Handle::from_rgba(pixels.width, pixels.height, pixels.rgba.clone())
            });
            image(handle.clone())
                .width(look::ICON_TAB)
                .height(look::ICON_TAB)
                .into()
        },
        None => Picture::new(mark.icon, look::ICON_TAB, scale).into(),
    }
}

/// How wide some words of a tab are drawn.
pub(crate) fn width_of(words: &str, font: iced::Font) -> f32 {
    type Paragraph = <iced::Renderer as core_text::Renderer>::Paragraph;
    Paragraph::with_text(core_text::Text {
        content: words,
        bounds: iced::Size::INFINITE,
        size: look::SMALL_TEXT.into(),
        line_height: text::LineHeight::default(),
        font,
        align_x: text::Alignment::Default,
        align_y: iced::alignment::Vertical::Top,
        shaping: text::Shaping::default(),
        wrapping: text::Wrapping::None,
    })
    .min_width()
}

/// One tab: its icon, its words, the camera's mark, and the button that closes it, if it has it
/// now. In high contrast the shown tab also has a bar along its top.
fn tab<'a, M: Clone + 'a>(
    paint: Paint,
    tabs: &Tabs<'_>,
    index: usize,
    width: f32,
    line: bool,
    close: &fn(usize) -> M,
) -> Element<'a, M> {
    let shown = index == tabs.shown;
    let keyboard = tabs.keyboard == Some(index);
    let pointed = tabs.pointed == Some(index);
    let closes = has_close(index, tabs.shown, tabs.pointed, tabs.keyboard);
    // The words are cut at the edge of their own room, so that a long title does not run under
    // what follows them (issue #472, W9). The text itself is not cut by Iced.
    let label = &tabs.labels[index];
    let font = if shown { fonts::BOLD } else { fonts::REGULAR };
    // The room that is left for the words beside what else stands on the tab.
    let mut room = width - look::TAB_PADDING - look::ICON_TAB - look::TAB_SPACING;
    if tabs.marks[index].camera {
        room -= look::ICON_TAB + look::TAB_SPACING;
    }
    room -= if closes {
        look::SMALL_TARGET + look::TAB_SPACING + look::TAB_CLOSE_PADDING
    } else {
        look::TAB_PADDING
    };
    let cut = ellipsis::cut_once(label, room, shown, |words| width_of(words, font));
    let is_cut = cut.is_some();
    let words = container(
        text(cut.unwrap_or_else(|| label.clone()))
            .size(look::SMALL_TEXT)
            .font(font)
            .wrapping(text::Wrapping::None)
            .width(Fill),
    )
    .width(Fill)
    .clip(true);
    let mut parts = row![mark(&tabs.marks[index], tabs.scale), words]
        .spacing(look::TAB_SPACING)
        .align_y(iced::Center)
        .width(Fill);
    if tabs.marks[index].camera {
        parts = parts.push(Picture::new(Icon::Camera, look::ICON_TAB, tabs.scale));
    }
    if closes {
        let cross = Picture::new(Icon::CloseTab, look::ICON_CLOSE, tabs.scale);
        let style: CrossStyle = if shown {
            Box::new(paint.tool_button(look::SMALL_RADIUS))
        } else if pointed {
            // The tab under the pointer has a ground of its own.
            Box::new(paint.own_ground().band_button(Role::Background))
        } else {
            Box::new(paint.band_button(Role::Background))
        };
        parts = parts.push(crate::animate::button(
            paint,
            button(center(cross))
                .width(look::SMALL_TARGET)
                .height(look::SMALL_TARGET)
                .padding(0)
                .on_press(close(index)),
            style,
            true,
        ));
    }
    let padding = iced::Padding {
        top: 0.0,
        bottom: 0.0,
        left: look::TAB_PADDING,
        right: if closes {
            look::TAB_CLOSE_PADDING
        } else {
            look::TAB_PADDING
        },
    };
    let shares: Shares = Shares::default();
    let read = shares.clone();
    let on_processor = OnProcessor::default();
    let told = on_processor.clone();
    let face = container(
        column![
            container(Space::new())
                .width(Fill)
                .height(look::TAB_BAR)
                .style(paint.tab_bar(shown)),
            container(parts).padding(padding).center_y(Fill),
            // As much room under the words as the bar takes over them: they stay in the middle.
            Space::new().height(look::TAB_BAR),
        ]
        .width(Fill)
        .height(Fill),
    )
    .id(tab_id(index))
    .width(width)
    .height(look::TAB_HEIGHT)
    .clip(true)
    .style(move |theme: &iced::Theme| {
        let drawer = if told.get() {
            Drawer::Processor
        } else {
            Drawer::Card
        };
        let mut style = drawn_by(paint.tab(shown, false)(theme), drawer);
        let under = paint.tab(shown, true)(theme);
        if style.background != under.background {
            let colour = |background| match background {
                Some(iced::Background::Color(colour)) => colour,
                _ => iced::Color::TRANSPARENT,
            };
            style.background = Some(iced::Background::Color(mix(
                read.get(),
                [
                    colour(style.background),
                    colour(under.background),
                    iced::Color::TRANSPARENT,
                ],
            )));
        }
        style
    });
    let face = Element::new(Raised::new(face, on_processor));
    // A title that is cut is whole in the tooltip.
    let face: Element<'a, M> = if is_cut && tabs.hints {
        tooltip(
            face,
            container(text(label.clone()).size(look::SMALL_TEXT))
                .padding(look::GAP)
                .style(paint.panel()),
            tooltip::Position::Bottom,
        )
        .into()
    } else {
        face
    };
    // The fade is outside the tooltip, which comes and goes as the room for the words changes,
    // and the line's place is there also without the line: a tab that is made of other widgets
    // than before starts its colours anew.
    let marked = tabs.marked == Some(Hit::Tab(index));
    // A drag is the pointer's, which takes the keyboard's ring away: the mark is drawn anyway.
    let cell = ring(
        paint.with_rings(paint.rings() || marked),
        Element::new(Faded::told(face, shares, pointed, paint.fades(), 0)),
        keyboard || marked,
    );
    // The line is laid over the space between this tab and the one before it.
    let line: Element<'a, M> = if line {
        container(
            container(Space::new())
                .width(look::EDGE_WIDTH)
                .height(look::TAB_LINE)
                .style(paint.tab_line()),
        )
        .center_y(look::TAB_HEIGHT + 2.0 * look::RING_WIDTH)
        .into()
    } else {
        Space::new().into()
    };
    stack![cell, line].into()
}

/// What stands in the row, each thing where `strip` says: the bands behind, the labels and the
/// tabs on them. Each slides to its new place when the row changes.
fn list<'a, M: Clone + 'a>(
    paint: Paint,
    tabs: &Tabs<'_>,
    strip: &Strip,
    close: &fn(usize) -> M,
) -> Element<'a, M> {
    let height = look::TAB_HEIGHT + 2.0 * look::RING_WIDTH;
    let label_of = |group| tabs.groups.iter().find(|label| label.group == group);
    let mut slots: Vec<(Place<Key>, Element<'a, M>)> = Vec::new();
    for band in &strip.bands {
        if let Some(label) = label_of(band.group) {
            let width = band.right - band.left;
            slots.push((
                Place {
                    key: Key::Band(band.group),
                    x: band.left,
                    y: look::RING_WIDTH - look::GROUP_PAD,
                    width,
                    height: look::TAB_HEIGHT + 2.0 * look::GROUP_PAD,
                    clips: true,
                },
                group_view::band(paint, label.colour, width),
            ));
        }
    }
    // The tab in no group that stands right before, which a thin line can part from the next.
    let mut before = None;
    for placed in &strip.items {
        let (key, cell): (Key, Element<'a, M>) = match placed.entry {
            Entry::Label { group, .. } => {
                before = None;
                let Some(label) = label_of(group) else {
                    continue;
                };
                let marked = tabs.marked == Some(Hit::Label(group));
                let ringed = tabs.label_keyboard == Some(group) || marked;
                let paint = paint.with_rings(paint.rings() || marked);
                // An open group's label stands on its band; a folded one's ring is on the row.
                let paint = if label.folded {
                    paint
                } else {
                    paint.own_ground()
                };
                (
                    Key::Label(group),
                    group_view::label(paint, label, ringed, tabs.hints),
                )
            },
            Entry::Tab { index, group } => {
                let flat = group.is_none().then_some(index);
                let line = flat.is_some() && line_before(before, index, tabs.shown, tabs.pointed);
                before = flat;
                (
                    Key::Tab(tabs.ids[index]),
                    tab(
                        // A tab of a group stands on the group's band.
                        if group.is_some() {
                            paint.own_ground()
                        } else {
                            paint
                        },
                        tabs,
                        index,
                        placed.width,
                        line,
                        close,
                    ),
                )
            },
        };
        let width = placed.width + 2.0 * look::RING_WIDTH;
        slots.push((
            Place {
                key,
                x: placed.x - look::RING_WIDTH,
                y: 0.0,
                width,
                height,
                clips: true,
            },
            cell,
        ));
    }
    let held: Vec<Key> = match tabs.lifted.map(|lifted| lifted.what) {
        Some(Taken::Tab(tab)) => vec![Key::Tab(tab)],
        Some(Taken::Group(group)) => {
            let of_group = strip.items.iter().filter_map(|placed| match placed.entry {
                Entry::Tab {
                    index,
                    group: Some(own),
                } if own == group => Some(Key::Tab(tabs.ids[index])),
                _ => None,
            });
            [Key::Band(group), Key::Label(group)]
                .into_iter()
                .chain(of_group)
                .collect()
        },
        None => Vec::new(),
    };
    let row = Slots::new(
        slots,
        Length::Fixed(strip.content_width()),
        height,
        tabs.room,
        paint.motion(),
    )
    // A tab leaves a face behind it; a label and a band do not.
    .ghost(
        paint.colour(Role::ButtonPressed),
        look::BUTTON_RADIUS,
        |key| matches!(key, Key::Tab(_)),
    )
    .reach(tabs.room);
    match tabs.lifted {
        // What is held has a ground of its own, so that nothing under it shows through, and a
        // shadow that parts it from the row.
        Some(lifted) => row.lift(
            held,
            lifted.by,
            paint.colour(Role::Background),
            look::BUTTON_RADIUS,
            // The band of an open group fills its place; a tab and a label have the room for
            // the ring round them.
            match lifted.what {
                Taken::Group(group) if strip.bands.iter().any(|band| band.group == group) => 0.0,
                _ => look::RING_WIDTH,
            },
        ),
        None => row,
    }
    .into()
}

/// The row of tabs, and at its end the button that opens one. `strip` is where everything in the
/// row is (`group_row.rs`), from the room the window gives the tabs.
pub fn tab_row<'a, M: Clone + 'a>(
    paint: Paint,
    tabs: &Tabs<'_>,
    strip: &Strip,
    handlers: &Handlers<M>,
) -> Element<'a, M> {
    let list = list(paint, tabs, strip, &handlers.close);
    let moved = handlers.moved;
    let scrolled = handlers.scrolled;
    let scrolling = scrollable(list)
        .id(scroll_id())
        .direction(scrollable::Direction::Horizontal(
            // No bar is drawn: the wheel and the keyboard move the row, and the tab that has the
            // keyboard or is shown is brought into view (`app.rs`).
            scrollable::Scrollbar::new()
                .width(0.0)
                .scroller_width(0.0)
                .margin(0.0),
        ))
        .on_scroll(move |viewport| scrolled(viewport.absolute_offset().x))
        .width(Fill);
    let scrolling = mouse_area(scrolling)
        .on_move(moved)
        .on_exit(handlers.left.clone())
        .on_press(handlers.pressed.clone())
        .on_release(handlers.released.clone())
        .on_middle_release(handlers.middle.clone())
        .on_right_press(handlers.tab_context.clone());
    let open = ring(
        paint,
        container(tooltip(
            crate::animate::button(
                paint,
                button(center(Picture::new(
                    Icon::NewTab,
                    look::ICON_NEW_TAB,
                    tabs.scale,
                )))
                .width(look::NEW_TAB_TARGET)
                .height(look::NEW_TAB_TARGET)
                .padding(0)
                .on_press(handlers.open.clone()),
                paint.band_button(Role::ButtonPressed),
                true,
            ),
            // None while something is dragged: the tip would lie on what is held. The button
            // keeps its place in the tree of widgets, and so its colours.
            if tabs.lifted.is_some() {
                Element::from(Space::new())
            } else {
                container(text(Command::NewTab.hint()).size(look::SMALL_TEXT))
                    .padding(look::GAP)
                    .style(paint.panel())
                    .into()
            },
            // To the left, over the row of tabs: below it the tip would cover the buttons at the
            // right end of the toolbar (issue #472, W9).
            tooltip::Position::Left,
        ))
        .id(new_tab_id()),
        tabs.button_keyboard,
    );
    let open = mouse_area(open).on_right_press(handlers.context.clone());
    // The button follows the last tab until the tabs fill the row (rule TB1). It slides there.
    let height = look::TAB_HEIGHT + 2.0 * look::RING_WIDTH;
    let button = look::NEW_TAB_TARGET + 2.0 * look::RING_WIDTH;
    let button_height = button.max(height);
    Slots::new(
        vec![
            (
                Place {
                    key: Key::Row,
                    x: 0.0,
                    y: (button_height - height) / 2.0,
                    width: strip.seen_width(),
                    height,
                    clips: false,
                },
                scrolling.into(),
            ),
            (
                Place {
                    key: Key::NewTab,
                    x: strip.seen_width(),
                    y: 0.0,
                    width: button,
                    height: button_height,
                    clips: false,
                },
                open.into(),
            ),
        ],
        Length::Fill,
        button_height,
        tabs.room,
        paint.motion(),
    )
    .into()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use iced::Rectangle;
    use iced::advanced::graphics::Viewport;
    use iced::advanced::widget::{Tree, tree};
    use iced::advanced::{Layout, Renderer as _, mouse, renderer};

    use super::*;
    use crate::animate::tests::{Held, shares_of};
    use crate::look::{Colours, Scheme, System, Variant};

    /// What kind of widget the one tab of a row is, with this title.
    fn kind(title: &str, hints: bool) -> tree::Tag {
        let paint = Paint::new(Colours::new(
            Scheme::Fjord,
            Variant::Light,
            &System::default(),
        ));
        let labels = [title.to_owned()];
        let ids = [1];
        let marks = [Mark {
            icon: Icon::NewTab,
            site: None,
            camera: false,
        }];
        let tabs = Tabs {
            labels: &labels,
            ids: &ids,
            room: 500.0,
            shown: 0,
            keyboard: None,
            button_keyboard: false,
            scale: 1.0,
            marks: &marks,
            pointed: Some(0),
            groups: &[],
            label_keyboard: None,
            hints,
            marked: None,
            lifted: None,
        };
        let close: fn(usize) = |_| ();
        let element: Element<'_, ()> = tab(paint, &tabs, 0, look::TAB_MIN_WIDTH, false, &close);
        // The stack, in it the ring and the fade, and in that the face or its tooltip.
        Tree::new(&element).children[0].children[0].tag
    }

    fn light() -> Paint {
        Paint::new(Colours::new(
            Scheme::Fjord,
            Variant::Light,
            &System::default(),
        ))
    }

    fn mark_of_a_page() -> Mark {
        Mark {
            icon: Icon::NewTab,
            site: None,
            camera: false,
        }
    }

    /// A row of one shown tab with this title.
    fn titled_row(paint: Paint, title: &str) -> Element<'static, u32> {
        row_with(paint, title, &[1], 0, None, true, None)
    }

    /// A row of tabs with these numbers, in no group, the one at `shown` shown.
    fn row_of(
        ids: &[TabId],
        shown: usize,
        pointed: Option<usize>,
        whole: bool,
    ) -> Element<'static, u32> {
        row_with(light(), "a", ids, shown, pointed, whole, None)
    }

    /// The held tab is drawn where the hand has it, at once, and with as many layers as at
    /// rest; let go, it slides from there to its place.
    #[test]
    fn a_held_tab_is_drawn_under_the_hand_and_slides_home() {
        let start = Instant::now();
        let millis = Duration::from_millis;
        let bounds = Rectangle::with_size(iced::Size::new(600.0, 60.0));
        let row = |by| row_with(light(), "a", &[1, 2, 3], 0, None, true, by);
        let mut held = Held::new(row(None));
        held.picture(start, None);
        let rest = face_of_the_shown_tab(&mut held);
        let layers = draw(&mut held, bounds).layers().len();
        for (by, from) in [(40.0, 10), (150.0, 20)] {
            held = held.view(row(Some(by)));
            // Before any further picture of the clock.
            let face = face_of_the_shown_tab(&mut held);
            assert_eq!(face.first(), Some(&(rest[0] + by as u32)), "{by}");
            held.picture(start + millis(from), None);
            assert_eq!(draw(&mut held, bounds).layers().len(), layers);
        }
        held = held.view(row(None));
        held.picture(start + millis(30), None);
        let leaving = face_of_the_shown_tab(&mut held);
        assert!(leaving[0] > rest[0] + 100, "{leaving:?}");
        held.picture(start + millis(100), None);
        let between = face_of_the_shown_tab(&mut held);
        assert!(
            between[0] > rest[0] && between[0] < leaving[0],
            "{between:?}"
        );
        held.picture(start + millis(400), None);
        assert_eq!(face_of_the_shown_tab(&mut held), rest);
    }

    /// The processor would leave a shadow behind the held tab, as it did under the shown one
    /// (`raised.rs`).
    #[test]
    fn the_processor_draws_no_shadow_under_a_held_tab() {
        let bounds = Rectangle::with_size(iced::Size::new(600.0, 60.0));
        let mut held = Held::new(row_with(light(), "a", &[1, 2], 0, None, true, Some(40.0)));
        held.picture(Instant::now(), None);
        let shadows = draw(&mut held, bounds)
            .layers()
            .iter()
            .flat_map(|layer| &layer.quads)
            .filter(|(quad, _)| quad.shadow.color.a > 0.0)
            .count();
        assert_eq!(shadows, 0);
    }

    /// The tip of the button after the row opens to its left, over the row.
    #[test]
    fn the_new_tab_button_says_nothing_while_a_tab_is_held() {
        let bounds = Rectangle::with_size(iced::Size::new(600.0, 100.0));
        let drawn = |by| {
            let mut held = Held::new(row_with(light(), "a", &[1, 2], 0, None, true, by));
            let node = held.layout();
            let at = node.children().last().unwrap().bounds().center();
            held.tell(
                iced::Event::Mouse(mouse::Event::CursorMoved { position: at }),
                Some(at),
            );
            let mut overlay = held
                .element
                .as_widget_mut()
                .overlay(
                    &mut held.tree,
                    Layout::new(&node),
                    &held.renderer,
                    &bounds,
                    iced::Vector::ZERO,
                )
                .expect("the pointer is on the button");
            let tip = overlay
                .as_overlay_mut()
                .layout(&held.renderer, bounds.size());
            held.renderer.reset(bounds);
            overlay.as_overlay().draw(
                &mut held.renderer,
                &iced::Theme::Light,
                &renderer::Style {
                    text_color: iced::Color::BLACK,
                },
                Layout::new(&tip),
                mouse::Cursor::Available(at),
            );
            let iced_renderer::fallback::Renderer::Secondary(software) = &mut held.renderer else {
                panic!("not the software renderer");
            };
            let layers = software.layers().iter();
            layers.map(|layer| layer.quads.len()).sum::<usize>()
        };
        assert!(drawn(None) > 0, "the tip");
        assert_eq!(drawn(Some(40.0)), 0);
    }

    /// A row of tabs with these numbers, the one at `shown` shown and held `by` pixels from its
    /// place, if anything is held.
    fn row_with(
        paint: Paint,
        title: &str,
        ids: &[TabId],
        shown: usize,
        pointed: Option<usize>,
        whole: bool,
        by: Option<f32>,
    ) -> Element<'static, u32> {
        let labels = vec![title.to_owned(); ids.len()];
        let marks: Vec<_> = ids.iter().map(|_| mark_of_a_page()).collect();
        let strip = Strip::new(
            &crate::group_row::entries(ids.iter().map(|_| None), |_| None),
            crate::group_row::Sizes {
                room: 500.0,
                pad: look::RING_WIDTH,
                inside: look::GROUP_PAD,
                least: 40.0,
                most: 100.0,
            },
        );
        let tabs = Tabs {
            labels: &labels,
            ids,
            room: strip.room(),
            shown,
            keyboard: None,
            button_keyboard: false,
            scale: 1.0,
            marks: &marks,
            pointed,
            groups: &[],
            label_keyboard: None,
            hints: true,
            marked: None,
            lifted: by.map(|by| Lifted {
                what: Taken::Tab(ids[shown]),
                by,
            }),
        };
        let close: fn(usize) -> u32 = |_| 0;
        if !whole {
            return list(paint, &tabs, &strip, &close);
        }
        tab_row(
            paint,
            &tabs,
            &strip,
            &Handlers {
                moved: |_| 0,
                pressed: 0,
                released: 0,
                middle: 0,
                close,
                scrolled: |_| 0,
                open: 0,
                left: 0,
                context: 0,
                tab_context: 0,
            },
        )
    }

    /// A tab with a thin line before it loses the line when the pointer comes onto it, and
    /// its colour still fades.
    #[test]
    fn a_tab_with_a_line_before_it_fades_under_the_pointer() {
        let start = Instant::now();
        let millis = Duration::from_millis;
        let mut held = Held::new(row_of(&[1, 2, 3], 0, None, false));
        held.picture(start, None);
        // The third tab: its stack, the ring and the fade in it.
        let shares = |held: &Held<'_>, now| shares_of(&held.tree.children[2].children[0], now);
        for (pointed, from) in [(Some(2), 0), (None, 200)] {
            held = held.view(row_of(&[1, 2, 3], 0, pointed, false));
            held.picture(start + millis(from + 1), None);
            let half = shares(&held, start + millis(from + 30));
            assert!(half[1] > 0.0 && half[1] < 1.0, "{pointed:?}: {half:?}");
            held.picture(start + millis(from + 199), None);
        }
    }

    /// The row as the software renderer is given it: drawn anew, in layers.
    fn draw<'a>(held: &'a mut Held<'_>, bounds: Rectangle) -> &'a mut iced_tiny_skia::Renderer {
        let node = held.layout();
        held.renderer.reset(bounds);
        held.element.as_widget().draw(
            &held.tree,
            &mut held.renderer,
            &iced::Theme::Light,
            &renderer::Style {
                text_color: iced::Color::BLACK,
            },
            Layout::new(&node),
            mouse::Cursor::Unavailable,
            &bounds,
        );
        let iced_renderer::fallback::Renderer::Secondary(software) = &mut held.renderer else {
            panic!("not the software renderer");
        };
        software
    }

    const WIDE: u32 = 600;
    const HIGH: u32 = 60;

    /// Draws the row with the software renderer into `pixels`, only inside `part`, as the
    /// window does with what has changed since the picture before.
    fn paint_into(held: &mut Held<'_>, pixels: &mut tiny_skia::Pixmap, part: Rectangle) {
        let bounds = Rectangle::with_size(iced::Size::new(WIDE as f32, HIGH as f32));
        let software = draw(held, bounds);
        let mut mask = tiny_skia::Mask::new(WIDE, HIGH).unwrap();
        software.draw(
            &mut pixels.as_mut(),
            &mut mask,
            &Viewport::with_physical_size(iced::Size::new(WIDE, HIGH), 1.0),
            &[part],
            iced::Color::BLACK,
        );
    }

    /// The pixels of the row that have the colour of the shown tab's face, in a line of pixels
    /// near its top, as their left edges.
    fn face_of_the_shown_tab(held: &mut Held<'_>) -> Vec<u32> {
        let bounds = Rectangle::with_size(iced::Size::new(WIDE as f32, HIGH as f32));
        let mut pixels = tiny_skia::Pixmap::new(WIDE, HIGH).unwrap();
        paint_into(held, &mut pixels, bounds);
        // The software renderer writes blue where `tiny_skia` has red.
        let [red, green, blue, _] = light().colour(Role::Background).into_rgba8();
        let line = (2.0 * look::RING_WIDTH + 3.0) as u32;
        (0..WIDE)
            .filter(|&x| {
                let pixel = pixels.pixel(x, line).unwrap();
                [pixel.blue(), pixel.green(), pixel.red()] == [red, green, blue]
            })
            .collect()
    }

    /// The software renderer paints the whole window again when a picture has one layer more
    /// or fewer than the one before (issue #1746): a row that moves has the layers that it
    /// has at rest, from the first picture of the movement on.
    #[test]
    fn a_tab_that_opens_or_closes_adds_no_layers_while_the_row_moves() {
        let start = Instant::now();
        let millis = Duration::from_millis;
        let bounds = Rectangle::with_size(iced::Size::new(600.0, 60.0));
        let mut held = Held::new(row_of(&[1, 2], 1, None, true));
        held.picture(start, None);
        for (ids, shown, from) in [(&[1, 2, 3][..], 2, 1000), (&[1, 3][..], 1, 2000)] {
            held = held.view(row_of(ids, shown, None, true));
            let layers = [1, 40, 500, 600].map(|after| {
                held.picture(start + millis(from + after), None);
                draw(&mut held, bounds).layers().len()
            });
            assert_eq!(layers, [layers[3]; 4], "{ids:?}");
        }
    }

    /// The software renderer pays for a layer by its size: the row and the button after it,
    /// which are not cut, have layers no higher than the row, in a room much higher than that.
    #[test]
    fn the_layers_of_the_row_are_no_higher_than_the_row() {
        let room = Rectangle::with_size(iced::Size::new(600.0, 400.0));
        let mut held = Held::new(row_of(&[1, 2], 1, None, true));
        held.picture(Instant::now(), None);
        let high = held.layout().size().height;
        assert!(high < 100.0, "{high}");
        let layers = draw(&mut held, room).layers();
        assert!(layers.len() > 1);
        for layer in &layers[1..] {
            assert!(layer.bounds.height <= high, "{:?}, {high}", layer.bounds);
        }
    }

    /// The row as a whole, with the part that scrolls, which is as wide as the tabs that are
    /// left: the tab after one that closed is seen whole while it comes from further right.
    #[test]
    fn a_tab_is_whole_while_it_slides_into_the_place_of_a_closed_one() {
        let start = Instant::now();
        let millis = Duration::from_millis;
        let mut held = Held::new(row_of(&[1, 2, 3], 2, None, true));
        held.picture(start, None);
        let before = face_of_the_shown_tab(&mut held);
        assert!(before.len() > 80, "{before:?}");
        held = held.view(row_of(&[1, 3], 1, None, true));
        held.picture(start + millis(1), None);
        let just_after = face_of_the_shown_tab(&mut held);
        assert!(just_after.len() + 8 > before.len(), "{just_after:?}");
        held.picture(start + millis(400), None);
        let after = face_of_the_shown_tab(&mut held);
        assert!(after.len() + 8 > before.len(), "{after:?}");
        assert!(after[0] < before[0], "it has moved left");
    }

    /// Issue #2349: a tab whose title changes is painted again only where the words are.
    #[test]
    fn the_shown_tab_painted_again_in_parts_is_as_when_painted_whole() {
        let start = Instant::now();
        let millis = Duration::from_millis;
        let whole = Rectangle::with_size(iced::Size::new(WIDE as f32, HIGH as f32));
        // Where the words of the one tab are, after its icon, and not its sides.
        let words = Rectangle::new(iced::Point::new(30.0, 4.0), iced::Size::new(46.0, 26.0));
        for variant in [Variant::Light, Variant::Dark] {
            let paint = Paint::new(Colours::new(Scheme::Fjord, variant, &System::default()));
            let mut held = Held::new(titled_row(paint, "0"));
            held.picture(start, None);
            let mut kept = tiny_skia::Pixmap::new(WIDE, HIGH).unwrap();
            paint_into(&mut held, &mut kept, whole);
            for change in 1..=100 {
                held = held.view(titled_row(paint, &change.to_string()));
                held.picture(start + millis(change), None);
                paint_into(&mut held, &mut kept, words);
            }
            let mut anew = tiny_skia::Pixmap::new(WIDE, HIGH).unwrap();
            paint_into(&mut held, &mut anew, whole);
            let differ = kept
                .pixels()
                .iter()
                .zip(anew.pixels())
                .filter(|(kept, anew)| kept != anew)
                .count();
            assert_eq!(differ, 0, "{variant:?}: pixels that differ");
        }
    }

    #[test]
    fn a_cut_title_has_no_tooltip_over_an_open_menu() {
        let long = "A title that is far too long for a narrow tab ".repeat(4);
        assert_ne!(kind(&long, true), kind("a", true), "a tooltip");
        assert_eq!(kind(&long, false), kind("a", false), "none");
    }
}
