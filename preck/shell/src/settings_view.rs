// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How the settings page is drawn, in Iced, in the place of the engine's picture. What is on it
//! is `settings/describe.rs`'s list of items (the same list the accessibility tree is made
//! from), and what a key or a click does is `settings/page.rs`'s: this file draws, and sends the
//! act of the item that was pressed. Sizes and colours are the palette's (`look.rs`).

use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

use iced::widget::scrollable::{Direction, Scrollbar};
use iced::widget::text::LineHeight;
use iced::widget::{
    Id, Space, Text, button, column, container, mouse_area, radio, rich_text, row, scrollable,
    span, stack, text, toggler,
};
use iced::{Element, Fill, Padding};

use crate::animate::Switch;
use crate::check_box::check_box;
use crate::icons::{Icon, Picture};
use crate::look::{Colours, Role, Scheme, System, Variant};
use crate::paint::Paint;
use crate::repaint::repainted;
use crate::search_engine_row::{EngineRow, RowIds, engine_row};
use crate::settings::cards::{self, Block};
use crate::settings::describe::{Act, Item, Kind, Region, has_keyboard};
use crate::settings::page::{Page, ServerField, Stop};
use crate::settings::{place, proxy};
use crate::sidebar::{Entry, Sidebar};
use crate::strings::{location as location_words, settings as words, sidebar as sidebar_words};
use crate::{fonts, look, search_engines, sidebar_view, tap};

/// The id of the scrolling part, so that the window can bring the stop that has the keyboard
/// into view.
pub const MAIN_ID: &str = "settings-main";

/// A stop of the keyboard: a ring that is there, transparent, when the stop has no keyboard, so
/// that nothing moves when it does (the ring of `start_view.rs`, `app.rs`).
fn stop<'a, M: 'a>(paint: Paint, body: impl Into<Element<'a, M>>, focused: bool) -> Element<'a, M> {
    container(body)
        .padding(look::RING_WIDTH + look::RING_GAP)
        .style(paint.ring(focused))
        .into()
}

/// The id of the widget of an item, so that the window can ask where it is (`Part::Settings`):
/// a screen reader's focus rectangle and a magnifier's tracking need the place of the item.
pub fn item_id(index: usize) -> Id {
    Id::from(format!("settings-item-{index}"))
}

/// Whether an item is drawn as a widget of its own (the others are only in the tree), and so has
/// a place that the window can find.
pub fn drawn(item: &Item) -> bool {
    !matches!(
        item.kind,
        Kind::Document | Kind::Categories | Kind::Dialog | Kind::Group | Kind::Heading(1)
    )
}

fn indent(depth: u8) -> f32 {
    f32::from(depth.saturating_sub(1)) * look::GAP * 3.0
}

/// A line that holds the caret, the bar `|`, in a line box as high as a target. The bar stands
/// higher than a line box of the usual height, and the software renderer repaints only the box
/// when the text changes, so the top of each earlier bar stayed on the screen as a dot.
pub fn caret_line<'a>(words: String) -> Text<'a> {
    text(words)
        .size(look::TEXT)
        .line_height(LineHeight::Absolute(look::TARGET.into()))
}

/// The search field: one line that does not wrap, cut off at the edges of the field, with its
/// end, where the caret is, in view.
/// The area that takes the press lies over the field: round it, a finger's press would be taken
/// by the scrolling line first.
pub fn search_field<'a, M: Clone + 'static>(
    paint: Paint,
    words: String,
    scale: f32,
    press: M,
) -> Element<'a, M> {
    let line = scrollable(caret_line(words))
        .direction(Direction::Horizontal(Scrollbar::hidden()))
        .anchor_right()
        .width(Fill);
    let field = container(
        row![Picture::new(Icon::Search, look::ICON_FIELD, scale), line]
            .spacing(look::GAP)
            .align_y(iced::Center),
    )
    .padding([0.0, look::BUTTON_SIDE])
    .height(look::TARGET)
    .align_y(iced::Center)
    .width(Fill)
    .style(paint.panel());
    let area = mouse_area(Space::new().width(Fill).height(Fill)).on_press(press);
    stack![field, area].into()
}

/// A switch with its word, "On" or "Off", beside it, so that colour and the knob's place are
/// not the only sign (rule EE7). The press area of a switch is its whole row (`cards_of`).
pub fn switch<'a, M: Clone + 'static>(
    paint: Paint,
    on: bool,
    word: String,
    keyboard: bool,
    press: M,
    name: &str,
) -> Element<'a, M> {
    let drawn = toggler(on)
        .size(look::SWITCH_HEIGHT)
        .style(paint.switch())
        .on_toggle(move |_| press.clone());
    // Which switch it is: another one at the same place shows its state at once.
    let mut key = DefaultHasher::new();
    name.hash(&mut key);
    let drawn = Switch::new(drawn, on, paint, key.finish());
    row![text(word).size(look::TEXT), stop(paint, drawn, keyboard)]
        .spacing(look::GAP)
        .align_y(iced::Center)
        .into()
}

/// The name of the text field of "Add a site" or of the place, if it is open where the keyboard
/// is and the arrows are not on a town.
fn open_field(page: &Page) -> Option<&'static str> {
    match page.focus {
        Stop::Thing(id) if page.adding.as_ref().is_some_and(|field| field.list == id) => {
            Some(words::ADD_FIELD)
        },
        Stop::Field(ServerField::Host) => Some(words::SERVER_HOST),
        Stop::Field(ServerField::Port) => Some(words::SERVER_PORT),
        Stop::Field(ServerField::User) => Some(words::SERVER_USER),
        Stop::Thing(place::ID) => page
            .placing
            .as_ref()
            .filter(|field| field.chosen.is_none())
            .map(|_| location_words::PLACE_FIELD),
        _ => None,
    }
}

/// The small sample of a palette: its background, surface, raised and accent colours, in the
/// light or dark that the window would draw it in.
fn sample<'a, M: 'a>(scheme: Scheme, variant: Variant) -> Element<'a, M> {
    let paint = Paint::new(Colours::new(scheme, variant, &System::default()));
    row(
        [Role::Background, Role::Panel, Role::Strip, Role::Check].map(|role| {
            container(Space::new())
                .width(look::SWATCH)
                .height(look::SWATCH)
                .style(paint.swatch(role))
                .into()
        }),
    )
    .spacing(look::GAP)
    .into()
}

/// One item as a widget, or nothing for the items that are only in the tree.
fn item<'a, M: Clone + 'static>(
    paint: Paint,
    page: &Page,
    index: usize,
    item: &'a Item,
    send: fn(Act) -> M,
    around: &Around<M>,
) -> Option<Element<'a, M>> {
    // While a text field is open it has the keyboard, and the button that opened it has no
    // ring (one ring for each stop); a town that the arrows are on has the ring instead.
    let open_field = open_field(page);
    let keyboard = around.active &&
        has_keyboard(page, item) &&
        !(open_field.is_some() &&
            item.kind == Kind::Button &&
            !matches!(item.act, Act::Town(_)));
    let field_keyboard = around.active && open_field == Some(item.name.as_str());
    let press = move |act: Act| send(act);
    let line =
        |words: &str, size: f32| -> Element<'a, M> { text(words.to_owned()).size(size).into() };
    let widget: Element<'a, M> = match item.kind {
        // The design has no heading "Settings"; it stays in the tree.
        Kind::Document | Kind::Categories | Kind::Dialog | Kind::Group | Kind::Heading(1) => {
            return None;
        },
        Kind::List => text(item.name.clone())
            .size(look::TEXT)
            .font(fonts::BOLD)
            .into(),
        Kind::Heading(2) => {
            let mut heading = column![
                text(item.name.clone())
                    .size(look::HEADING)
                    .font(fonts::BOLD)
            ]
            .spacing(look::GAP);
            for line in &item.description {
                heading = heading.push(said(paint, line.clone()));
            }
            heading.into()
        },
        Kind::Heading(_) => text(item.name.clone())
            .size(look::SUBHEADING)
            .font(fonts::BOLD)
            .into(),
        // A line that is a stop of the keyboard (the version) has the ring when it has it.
        Kind::Text | Kind::Status if item.stop.is_some() => {
            stop(paint, line(&item.name, look::SMALL_TEXT), keyboard)
        },
        // The mark of a changed setting is bold, so that it stands out from the sentence. That of
        // a command's keys in Keyboard is bold too; its stacked row keeps it quiet.
        Kind::Text if item.name == words::CHANGED_MARK => text(item.name.clone())
            .size(look::SMALL_TEXT)
            .font(fonts::BOLD)
            .into(),
        Kind::Text | Kind::Status => line(&item.name, look::SMALL_TEXT),
        Kind::Search => {
            // The name stands in the empty field until the keyboard is there.
            let shown = if item.value.is_empty() && !keyboard {
                words::SEARCH_LABEL.to_owned()
            } else {
                item.value.clone()
            };
            let caret = if keyboard { "|" } else { "" };
            let field = search_field(
                paint,
                format!("{shown}{caret}"),
                around.scale,
                press(item.act.clone()),
            );
            container(field)
                .padding(look::RING_WIDTH + look::RING_GAP)
                .style(paint.field_ring(keyboard))
                .into()
        },
        Kind::Row => line(&item.name, look::TEXT),
        // "Details" and the policy button are drawn with their engine's row.
        Kind::Disclosure { .. } => return None,
        Kind::Button if matches!(item.stop, Some(Stop::Policy(_))) => return None,
        // "Put back" beside the mark is a link: underlined words with no face (rule EE9).
        Kind::Button if matches!(item.act, Act::Press(Stop::PutBack(_))) => {
            let words = rich_text([span::<(), _>(item.label.clone()).underline(true)])
                .size(look::SMALL_TEXT);
            stop(
                paint,
                button(container(words).center_y(Fill))
                    .height(look::TARGET)
                    .padding([0.0, look::BUTTON_PADDING])
                    .style(paint.link())
                    .on_press(press(item.act.clone())),
                keyboard,
            )
        },
        Kind::Button => {
            let face: Element<'a, M> = if cards::opens(item) {
                Picture::new(Icon::Opens, look::ICON_FIELD, around.scale).into()
            } else if item.stop == Some(Stop::Filter) {
                row![
                    Picture::new(Icon::Filter, look::ICON_FIELD, around.scale),
                    text(item.label.clone()).size(look::TEXT)
                ]
                .spacing(look::GAP)
                .align_y(iced::Center)
                .into()
            } else {
                text(item.label.clone()).size(look::TEXT).into()
            };
            stop(
                paint,
                crate::animate::button(
                    paint,
                    button(face)
                        .height(look::TARGET)
                        .padding([look::BUTTON_PADDING, look::BUTTON_SIDE])
                        .on_press(press(item.act.clone())),
                    paint.button(),
                    true,
                ),
                keyboard,
            )
        },
        Kind::Category { selected } => {
            let Act::Category(cat) = item.act else {
                return None;
            };
            let entry = Entry::Category(cat);
            sidebar_view::ringed(
                paint,
                sidebar_view::face(
                    paint,
                    entry,
                    item.name.clone(),
                    around
                        .sidebar
                        .as_ref()
                        .and_then(|side| side.trailing(entry)),
                    selected,
                    around.narrow,
                    around.scale,
                    press(item.act.clone()),
                ),
                keyboard,
            )
        },
        Kind::Switch { on } => switch(
            paint,
            on,
            item.value.clone(),
            keyboard,
            press(item.act.clone()),
            &item.name,
        ),
        // While the list is open, the ring is on the value that the arrows are on.
        Kind::Choice { open } => stop(
            paint,
            crate::animate::button(
                paint,
                button(
                    row![
                        text(item.label.clone()).size(look::TEXT).width(Fill),
                        Picture::new(Icon::OpensDown, look::ICON_FIELD, around.scale)
                    ]
                    .spacing(look::GAP)
                    .align_y(iced::Center),
                )
                .width(look::CHOICE_WIDTH)
                .height(look::TARGET)
                .padding([look::BUTTON_PADDING, look::BUTTON_SIDE])
                .on_press_maybe((!item.disabled).then(|| press(item.act.clone()))),
                paint.button(),
                !item.disabled,
            ),
            keyboard && !open,
        ),
        Kind::Option { current, .. } => stop(
            paint,
            crate::animate::button(
                paint,
                button(text(item.name.clone()).size(look::TEXT).font(if current {
                    fonts::BOLD
                } else {
                    fonts::REGULAR
                }))
                .padding([look::BUTTON_PADDING, look::BUTTON_SIDE])
                .on_press(press(item.act.clone())),
                paint.button(),
                true,
            ),
            keyboard,
        ),
        Kind::ModeGroup => {
            let name = text(item.name.clone())
                .size(look::SUBHEADING)
                .font(fonts::BOLD);
            // Over the engines: whose words their sentences are.
            match item.description.last() {
                Some(line) if line == search_engines::SHORT_SOURCE => {
                    column![name, said(paint, line.clone())]
                        .spacing(look::LINE_GAP)
                        .into()
                },
                _ => name.into(),
            }
        },
        Kind::Mode { chosen, .. } if matches!(item.act, Act::Choose("search.engine", _)) => {
            let Act::Choose(_, ref id) = item.act else {
                return None;
            };
            let engine = search_engines::find(id)?;
            let on = |stop: Stop| around.active && page.focus == stop;
            // The id of each part is that of its item, which is where a screen reader looks.
            return Some(engine_row(
                paint,
                engine,
                EngineRow {
                    chosen,
                    open: page.details == Some(engine.id),
                    ring: keyboard,
                    ring_details: on(Stop::Details(engine.id)),
                    ring_policy: on(Stop::Policy(engine.id)),
                    stacked: around.narrow,
                    choose: press(item.act.clone()),
                    details: press(Act::Press(Stop::Details(engine.id))),
                    policy: Some(press(Act::Press(Stop::Policy(engine.id)))),
                    ids: Some(RowIds {
                        engine: item_id(index),
                        details: item_id(index + 1),
                        policy: item_id(index + 2),
                    }),
                },
            ));
        },
        Kind::Mode { chosen, .. } => {
            let act = item.act.clone();
            let circle = radio("", (), chosen.then_some(()), move |()| press(act.clone()))
                .size(look::RADIO_SIZE)
                .spacing(0.0)
                .style(paint.radio());
            let mut about = column![text(item.name.clone()).size(look::TEXT).font(fonts::BOLD)]
                .spacing(look::LINE_GAP)
                .width(Fill);
            // The first sentences are quiet; the warning after them is not.
            for (at, line) in item.description.iter().enumerate() {
                let drawn: Element<'a, M> = if at != 0 {
                    text(line.clone()).size(look::SMALL_TEXT).into()
                } else {
                    said(paint, line.clone())
                };
                about = about.push(drawn);
            }
            let mut both = row![circle, about].spacing(look::ROW_SIDE);
            if let Act::Choose("appearance.palette", id) = &item.act &&
                let Some(scheme) = Scheme::parse(id)
            {
                both = both.push(sample(scheme, around.sample));
            }
            stop(paint, both, keyboard)
        },
        Kind::CheckBox { ticked } => stop(
            paint,
            check_box(paint, around.scale, ticked, item.name.clone(), {
                let act = item.act.clone();
                move |_| press(act.clone())
            }),
            keyboard,
        ),
        Kind::Field => {
            // A field that is always on the page has a caret only while it has the keyboard.
            let at_rest = matches!(item.stop, Some(Stop::Field(_))) && !field_keyboard;
            let caret = if at_rest { "" } else { "|" };
            let body = container(caret_line(format!("{}{caret}", item.value)))
                .padding([0.0, look::PANEL_PADDING])
                .width(Fill)
                .style(paint.panel());
            let field = container(body)
                .padding(look::RING_WIDTH + look::RING_GAP)
                .style(paint.field_ring(field_keyboard));
            if item.act == Act::None {
                field.into()
            } else {
                // A click gives a field of the proxy server the keyboard.
                tap::area(field, Some(press(item.act.clone()))).into()
            }
        },
    };
    // The depth of an item is how far in it stands (a line under a setting, a button of a list).
    let widget: Element<'a, M> = if item.depth > 2 && item.region != Region::Side {
        row![Space::new().width(indent(item.depth - 1)), widget].into()
    } else {
        widget
    };
    Some(container(widget).id(item_id(index)).into())
}

/// The category as the design has it: headings, and cards of rows. A row has the name and what
/// is said of it at the left and its control at the right; a row that holds a list or a field has
/// them under one another.
pub fn cards_of<'a, M: Clone + 'static>(
    paint: Paint,
    items: &'a [Item],
    mut widgets: Vec<Option<Element<'a, M>>>,
    send: fn(Act) -> M,
    ringed_row: Option<usize>,
) -> Vec<Element<'a, M>> {
    // The room of a row's ring, taken from the row's own, so that nothing moves. What is a
    // stop of the keyboard has that room round it; the rest outside the rows is given the same,
    // so that all of it begins at one line.
    let ring = look::RING_WIDTH + look::RING_GAP;
    let mut parts: Vec<Element<'a, M>> = Vec::new();
    for block in cards::blocks(items) {
        match block {
            Block::Alone(index) => {
                let Some(widget) = widgets[index].take() else {
                    continue;
                };
                parts.push(match items[index].kind {
                    Kind::Heading(_) | Kind::ModeGroup => container(widget)
                        .padding(Padding {
                            top: look::GROUP_TOP,
                            bottom: look::GROUP_BOTTOM,
                            left: ring,
                            right: ring,
                        })
                        .into(),
                    _ if items[index].stop.is_none() => {
                        container(widget).padding([0.0, ring]).into()
                    },
                    _ => widget,
                });
            },
            Block::Card(rows) => {
                let mut card = column![];
                for (number, range) in rows.into_iter().enumerate() {
                    if number > 0 {
                        card = card.push(
                            container(Space::new())
                                .width(Fill)
                                .height(look::EDGE_WIDTH)
                                .style(paint.rule()),
                        );
                    }
                    let taps = cards::taps(&items[range.clone()]);
                    // The row of an engine has rings of its own, and nine of them are to fit
                    // into a window 800 high.
                    let engine = cards::of_engine(&items[range.clone()]);
                    let keyboard = !engine && ringed_row == Some(range.start);
                    let (above, side) = if engine {
                        (look::LINE_GAP, look::ROW_SIDE)
                    } else {
                        (look::ROW_PAD - ring, look::ROW_SIDE - ring)
                    };
                    let body = container(row_of(paint, items, range, &mut widgets))
                        .padding([above, side])
                        .width(Fill);
                    let line = if engine {
                        body.into()
                    } else {
                        stop(paint, body, keyboard)
                    };
                    card = card.push(match taps {
                        Some(item) => Element::from(tap::area(line, Some(send(item.act.clone())))),
                        None => line,
                    });
                }
                // The room of the line, so that the rules of the rows do not cover it.
                let card = container(card)
                    .padding(look::EDGE_WIDTH)
                    .width(Fill)
                    .style(paint.panel());
                parts.push(container(card).padding([0.0, ring]).into());
            },
        }
    }
    parts
}

/// A quiet line under the name of a row.
fn said<'a, M: 'a>(paint: Paint, words: String) -> Element<'a, M> {
    container(text(words).size(look::SMALL_TEXT))
        .style(paint.quiet(true))
        .into()
}

fn row_of<'a, M: Clone + 'static>(
    paint: Paint,
    items: &'a [Item],
    range: Range<usize>,
    widgets: &mut [Option<Element<'a, M>>],
) -> Element<'a, M> {
    let head = range.start;
    // A row that begins with a line of text begins with the name of a setting: it is drawn as
    // the other names are, and what the line holds besides stands quiet under it.
    if cards::named_by_text(&items[range.clone()]) {
        let (name, rest) = cards::name_and_rest(&items[head].name);
        let mut drawn = column![text(name.to_owned()).size(look::TEXT).font(fonts::BOLD)]
            .spacing(look::LINE_GAP);
        if let Some(rest) = rest {
            drawn = drawn.push(said(paint, rest.to_owned()));
        }
        widgets[head] = Some(container(drawn).id(item_id(head)).into());
    }
    // "Changed by you" and "Put back" stand on the line of the setting's sentence, and go
    // onto a line of their own where there is no room.
    let joined = cards::put_back_line(&items[range.clone()]).map(|line| {
        let mark = head + line.mark;
        let marks: Vec<Element<'a, M>> = [mark, mark + 1]
            .into_iter()
            .filter_map(|at| widgets[at].take())
            .collect();
        let marks = row(marks).spacing(look::GAP).align_y(iced::Center);
        let at = match line.sentence {
            Some(sentence) => head + sentence,
            None => mark,
        };
        let line: Element<'a, M> = match line.sentence.and_then(|_| widgets[at].take()) {
            Some(sentence) => row![container(sentence).style(paint.quiet(true)), marks]
                .spacing(look::GAP)
                .align_y(iced::Center)
                .wrap()
                .into(),
            None => marks.into(),
        };
        widgets[at] = Some(line);
        at
    });
    if cards::stacked(&items[range.clone()]) {
        let mut under: Vec<Element<'a, M>> = range
            .filter_map(|at| {
                let widget = widgets[at].take()?;
                Some(
                    if at > head &&
                        Some(at) != joined &&
                        matches!(items[at].kind, Kind::Text | Kind::Status)
                    {
                        container(widget).style(paint.quiet(true)).into()
                    } else {
                        widget
                    },
                )
            })
            .collect();
        // The list of the proxy's kinds says only its value, and no name stands at its left
        // here: the setting's name and the list's label stand above it (rule EG6).
        if items[head].stop == Some(Stop::Thing(proxy::SERVER)) {
            let name = text(items[head].name.clone())
                .size(look::TEXT)
                .font(fonts::BOLD);
            under.splice(
                0..0,
                [
                    Element::from(name),
                    said(paint, words::SERVER_KIND.to_owned()),
                ],
            );
        }
        return column(under).spacing(look::GAP).width(Fill).into();
    }
    let mut left = column![].spacing(look::LINE_GAP).width(Fill);
    let mut right = column![].spacing(look::GAP).align_x(iced::Right);
    let mut has_right = false;
    match items[head].kind {
        // The control says its value; the name stands at the left.
        Kind::Switch { .. } | Kind::Choice { .. } | Kind::Button => {
            left = left.push(
                text(items[head].name.clone())
                    .size(look::TEXT)
                    .font(fonts::BOLD),
            );
            has_right |= widgets[head].is_some();
            right = right.extend(widgets[head].take());
        },
        // The line with the mark has its colours already.
        _ if joined == Some(head) => left = left.extend(widgets[head].take()),
        // What is said of a group of choices, below them: quiet, as other sentences are.
        Kind::Text | Kind::Status if items[head].depth > 1 => {
            if let Some(widget) = widgets[head].take() {
                left = left.push(container(widget).style(paint.quiet(true)));
            }
        },
        // The widget of a mode holds its circle, its name and its sentences.
        _ => left = left.extend(widgets[head].take()),
    }
    for at in head + 1..range.end {
        let Some(widget) = widgets[at].take() else {
            continue;
        };
        match items[at].kind {
            _ if joined == Some(at) => left = left.push(widget),
            Kind::Text | Kind::Status => {
                left = left.push(container(widget).style(paint.quiet(true)))
            },
            _ => {
                has_right = true;
                right = right.push(widget);
            },
        }
    }
    // A row with nothing at its right has all of its width for what is at the left.
    let beside = row![left].spacing(look::ROW_SIDE).align_y(iced::Center);
    if has_right {
        beside.push(right).into()
    } else {
        beside.into()
    }
}

/// The sidebar round the page (`sidebar.rs`): the Library rows, and what draws the rows.
pub struct Around<M> {
    pub sidebar: Option<Sidebar>,
    /// The entry of the Library that has the keyboard.
    pub focused: Option<Entry>,
    /// Whether the window is too narrow for two columns.
    pub narrow: bool,
    /// Physical pixels to a logical one.
    pub scale: f32,
    /// Whether the keyboard is on the page, so that its stop has the ring.
    pub active: bool,
    /// Light or dark: what the samples of the palettes are drawn in.
    pub sample: Variant,
    pub press: fn(Entry) -> M,
}

/// The page: the sidebar (the Library and the list of categories), the
/// search field and the filter at the top, and the category (or the results
/// of a search, or a question). The category scrolls. In a narrow window the sidebar is rows
/// under the search field and over the category, and all of it scrolls as one.
pub fn page<'a, M: Clone + 'static>(
    paint: Paint,
    state: &'a Page,
    items: &'a [Item],
    send: fn(Act) -> M,
    around: Around<M>,
) -> Element<'a, M> {
    let narrow = around.narrow;
    let mut top = column![].spacing(look::GAP);
    let mut field: Option<Element<'a, M>> = None;
    let mut categories: Vec<Element<'a, M>> = Vec::new();
    let mut main: Vec<Option<Element<'a, M>>> = items.iter().map(|_| None).collect();
    for (index, entry) in items.iter().enumerate() {
        let Some(widget) = item(paint, state, index, entry, send, &around) else {
            continue;
        };
        match entry.region {
            // The search field and the filter stand in one row.
            Region::Top if entry.kind == Kind::Search => field = Some(widget),
            Region::Top if entry.stop == Some(Stop::Filter) => {
                let mut search = row![].spacing(look::GAP).align_y(iced::Center);
                search = search.extend(field.take());
                top = top.push(search.push(widget));
            },
            // A line that is no stop keeps the edge of those that are.
            Region::Top => {
                let ring = look::RING_WIDTH + look::RING_GAP;
                top = top.push(container(widget).padding([0.0, ring]));
            },
            Region::Side => categories.push(widget),
            Region::Main => main[index] = Some(widget),
        }
    }
    // A list with no button has nothing of its own to ring: the ring is round its row, with
    // the sentence that says it is empty.
    let empty_list = items.iter().position(|item| {
        item.kind == Kind::List &&
            around.active &&
            has_keyboard(state, item) &&
            matches!(item.stop, Some(Stop::Thing(id)) if state.buttons_of(id).is_empty())
    });
    let main = column(cards_of(paint, items, main, send, empty_list))
        .spacing(look::GAP)
        .width(Fill);
    // The room of the page is half round the column and half round what is
    // in it. A stop of the keyboard has the room of its ring besides.
    let half = look::PAGE_PADDING / 2.0;
    let ring = look::RING_WIDTH + look::RING_GAP;
    let main = container(tap::area(main, None))
        .padding([half, half - ring])
        .max_width(look::PAGE_COLUMN * 1.5);
    let library = match &around.sidebar {
        Some(side) => sidebar_view::library(
            paint,
            side,
            around.focused,
            narrow,
            around.scale,
            around.press,
        ),
        None => Vec::new(),
    };
    if narrow {
        let mut body = column![top].spacing(look::LINE_GAP);
        body = body.extend(library);
        if !categories.is_empty() {
            body = body.push(row(categories).spacing(look::LINE_GAP).wrap());
        }
        let body = container(body)
            .padding([look::SIDE_NARROW_TOP, look::SIDE_NARROW_EDGE])
            .width(Fill);
        return sidebar_view::narrow_page(
            MAIN_ID,
            column![body, sidebar_view::divider(paint)].into(),
            container(main).padding([0.0, look::SIDE_NARROW_EDGE]),
        );
    }
    let main = repainted(scrollable(main).id(MAIN_ID).width(Fill).height(Fill));
    let top = container(top)
        .padding([0.0, half - ring])
        .max_width(look::PAGE_COLUMN * 1.5);
    let content = container(column![top, main])
        .padding([look::PAGE_PADDING, half])
        .width(Fill)
        .height(Fill);
    if categories.is_empty() && library.is_empty() {
        return content.into();
    }
    let mut side = library;
    if !categories.is_empty() {
        side.push(sidebar_view::heading(paint, sidebar_words::SETTINGS, false));
    }
    side.extend(categories);
    row![sidebar_view::column_of(paint, side), content]
        .width(Fill)
        .height(Fill)
        .into()
}

#[cfg(test)]
mod tests;
