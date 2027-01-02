// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How the new tab page is drawn (issue #2661): the drawn background, the row of tiles, the
//! search field, the cards and "Customise this page". A narrow window wraps the tiles and puts
//! the cards under one another; a low one scrolls. Nothing here fetches anything.

use iced::widget::{
    Id, Space, button, column, container, image, mouse_area, opaque, responsive, row, scrollable,
    stack, text, text_input,
};
use iced::{
    Background, Border, Center, Color, Element, Fill, Length, Radians, Theme, gradient, mouse,
};

use crate::access::{self, Part};
use crate::backdrop_view::BackdropPicture;
use crate::icons::{Icon, Picture};
use crate::paint::Paint;
use crate::settings_view::switch;
use crate::site_icon::SiteIcon;
use crate::sites::edit::{Control, Edit, Entry, Panel, Said};
use crate::sites::{MAX_PINNED, Refused, Tile};
use crate::start_page::{PanelItem, Shows, Stop};
use crate::tab_view::width_of;
use crate::{ellipsis, fonts, look, strings};

/// The width of a tile, the side of its square, and the height of both with the name.
const TILE: f32 = 84.0;
const SQUARE: f32 = 56.0;
const TILE_HEIGHT: f32 = 96.0;
/// A card's width beside the other, and its height with three closed pages.
const CARD: f32 = 360.0;
const CARD_HEIGHT: f32 = 156.0;
const CARD_RADIUS: f32 = 16.0;
const CARD_GAP: f32 = 16.0;
/// The room of a card left and right of the words, which stand [`INSET`] further in, as the
/// text of a row inside its ring does.
const CARD_SIDE: f32 = 14.0;
const INSET: f32 = 6.0;
/// A closed page's row, without the room of its ring: 32 high with it.
const ROW_HEIGHT: f32 = 28.0;
/// The search field, and the room above it.
const SEARCH_WIDTH: f32 = 560.0;
const SEARCH_HEIGHT: f32 = 52.0;
const SEARCH_ABOVE: f32 = 30.0;
/// "Customise this page": its button, its panel, and what the page must be high for the panel.
const GEAR: f32 = 38.0;
const GEAR_TOP: f32 = 18.0;
const PANEL_WIDTH: f32 = 290.0;
const PANEL_TOP: f32 = 64.0;
const PANEL_HEIGHT: f32 = 380.0;
/// Lies under what the pointer is on.
const WASH: Color = Color::from_rgba8(0, 0, 0, 0.25);
/// The dark blue of the cards, the field and the panel on the drawn background.
const SHEET: Color = Color::from_rgba8(0x0c, 0x14, 0x24, 0.85);
/// Under this width the cards stand under one another.
const NARROW: f32 = 2.0 * CARD + CARD_GAP + 2.0 * MARGIN;
const MARGIN: f32 = 24.0;
/// The least room between the tiles and the cards.
const BETWEEN: f32 = 40.0;

const PAGE_ID: &str = "new-tab-page";
/// The part of the page that scrolls in a low window.
pub const SCROLL_ID: &str = "new-tab-scroll";

/// What the page shows.
pub struct NewTab<'a> {
    pub paint: Paint,
    pub private: bool,
    /// What the person chose to have on the page.
    pub shows: Shows,
    /// Physical pixels to one logical pixel, which the icons are drawn for.
    pub scale: f32,
    pub tiles: &'a [Tile],
    /// The text of the search field, which is the tab's address as it is typed.
    pub typed: &'a str,
    /// The name of the chosen search engine.
    pub engine: &'static str,
    /// "Customise this page" is open.
    pub customising: bool,
    /// What was blocked in the last 7 days, if the card has something to say.
    pub blocked: Option<u64>,
    /// The names of the pages that were closed last, the last one first.
    pub closed: Vec<String>,
    /// The drawn background; `None` in high contrast and in a private window.
    pub backdrop: Option<BackdropPicture>,
    /// What is open under the tiles.
    pub edit: &'a Edit,
    /// The stops of the page in the order of Tab (`start_page::stops`).
    pub stops: Vec<Stop>,
    /// The stop that has the keyboard, by its place in them.
    pub focus: Option<usize>,
}

/// What the search field and "Customise this page" say.
#[derive(Clone, Debug)]
pub enum NewTabSaid {
    Typed(String),
    Submitted,
    Customise,
    Panel(PanelItem),
}

/// The panel of suggestions under the search field.
pub struct Suggested<'a, M> {
    /// How high it is (`suggest_view::height`).
    pub height: f32,
    /// Makes it, when the page is drawn.
    pub panel: Box<dyn Fn() -> Element<'a, M> + 'a>,
}

pub fn search_id() -> Id {
    Id::new("new-tab-search")
}

pub fn stop_id(index: usize) -> Id {
    Id::from(format!("new-tab-stop-{index}"))
}

/// The parts of the page whose place the accessibility tree reports. A stop is an `OursButton`,
/// as the stops of the report page are.
pub fn wanted(state: &access::State) -> Vec<(Id, Part)> {
    let mut parts = Vec::new();
    if let Some(page) = &state.start {
        parts.push((Id::new(PAGE_ID), Part::Ours));
        for index in 0..page.count() {
            parts.push((stop_id(index), Part::OursButton(index)));
        }
    }
    parts
}

/// How many tiles stand side by side in a page of this width.
fn per_row(width: f32) -> usize {
    // A tile takes the room of its keyboard ring too.
    let slot = TILE + 2.0 * (look::RING_WIDTH + look::RING_GAP);
    (((width - 2.0 * MARGIN + look::GAP) / (slot + look::GAP)).floor() as usize).max(1)
}

/// The height that one row of tiles takes, with its ring and the room after it.
pub const TILE_ROW: f32 = TILE_HEIGHT + 2.0 * (look::RING_WIDTH + look::RING_GAP) + look::GAP;

/// How many places the row of tiles has: the tiles, and \"Add a site\" while one more can be
/// pinned.
fn places(tiles: &[Tile]) -> usize {
    let can_add = tiles.iter().filter(|tile| tile.pinned).count() < MAX_PINNED;
    tiles.len() + usize::from(can_add)
}

/// How many rows these tiles take in a page of this width.
pub fn tile_rows(width: f32, tiles: &[Tile]) -> usize {
    places(tiles).div_ceil(per_row(width))
}

/// The ring of the keyboard round a stop, there also without the focus so that nothing moves.
fn stop<'a, M: 'a>(
    paint: Paint,
    index: usize,
    body: impl Into<Element<'a, M>>,
    focus: Option<usize>,
) -> Element<'a, M> {
    container(
        container(body)
            .padding(look::RING_WIDTH + look::RING_GAP)
            .style(paint.ring(focus == Some(index))),
    )
    .id(stop_id(index))
    .into()
}

fn filled(colour: Color, radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(colour)),
        border: Border {
            radius: radius.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

/// A button with no face of its own until it is pointed at.
fn bare(paint: Paint, radius: f32) -> impl Fn(&Theme, button::Status) -> button::Style {
    let text = paint.colour(look::Role::Text);
    move |_, status| button::Style {
        background: matches!(status, button::Status::Hovered | button::Status::Pressed)
            .then_some(Background::Color(WASH)),
        text_color: text,
        border: Border {
            radius: radius.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

fn icon<'a, M: 'a>(icon: &SiteIcon) -> Element<'a, M> {
    let pixels = &icon.0;
    let handle = pixels
        .handle
        .get_or_init(|| image::Handle::from_rgba(pixels.width, pixels.height, pixels.rgba.clone()));
    image(handle.clone())
        .width(SQUARE / 2.0)
        .height(SQUARE / 2.0)
        .into()
}

/// The name of a field of the form, for Iced's focus.
pub fn field_id(control: Control) -> Id {
    Id::new(if control == Control::Name {
        "new-tab-name"
    } else {
        "new-tab-address"
    })
}

/// The words of a control of the row, as it is drawn and as a screen reader says it.
pub fn label(control: Control, tiles: &[Tile]) -> &str {
    match control {
        Control::Tile(index) => tiles.get(index).map_or("", |tile| tile.name.as_str()),
        Control::Add => strings::ADD_SITE,
        Control::Entry(Entry::Pin) => strings::SITE_PIN,
        Control::Entry(Entry::Change) => strings::SITE_CHANGE,
        Control::Entry(Entry::MoveLeft) => strings::SITE_MOVE_LEFT,
        Control::Entry(Entry::MoveRight) => strings::SITE_MOVE_RIGHT,
        Control::Entry(Entry::Remove) => strings::SITE_REMOVE,
        Control::Entry(Entry::Close) => strings::SITE_CLOSE,
        Control::Name => strings::SITE_NAME,
        Control::Address => strings::SITE_ADDRESS,
        Control::Save => strings::SITE_SAVE,
        Control::Cancel => strings::SITE_CANCEL,
        Control::Undo => strings::SITE_UNDO,
    }
}

/// The line under the row: why the form was not saved, or what "Undo" would put back.
pub fn note(edit: &Edit) -> Option<String> {
    match (&edit.panel, &edit.removed) {
        (
            Some(Panel::Form {
                problem: Some(problem),
                ..
            }),
            _,
        ) => Some(
            match problem {
                Refused::Full => strings::SITES_FULL,
                Refused::Address => strings::SITE_BAD_ADDRESS,
                Refused::Twice => strings::SITE_TWICE,
            }
            .to_owned(),
        ),
        (None, Some((name, _))) => Some(format!("{name} {}", strings::SITE_REMOVED)),
        _ => None,
    }
}

/// A tile, or "Add a site": a square with the name under it.
fn square<'a, M: 'a>(face: Element<'a, M>, words: &str) -> iced::widget::Container<'a, M> {
    let square = container(face)
        .center_x(Length::Fixed(SQUARE))
        .center_y(Length::Fixed(SQUARE))
        .style(filled(Color::from_rgb8(0xe8, 0xe9, 0xeb), 14.0));
    let room = TILE - 2.0 * look::LINE_GAP;
    let short = ellipsis::cut_once(words, room, false, |words| width_of(words, fonts::REGULAR));
    let name = container(
        text(short.unwrap_or_else(|| words.to_owned()))
            .size(look::SMALL_TEXT)
            .wrapping(text::Wrapping::None),
    )
    .width(Fill)
    .align_x(Center)
    .clip(true);
    container(column![square, name].spacing(look::GAP).align_x(Center))
        .width(TILE)
        .height(TILE_HEIGHT)
        .padding(look::LINE_GAP)
}

/// A tile is pressed, dragged and asked for its menu with the pointer: no button, which would
/// keep the press to itself.
fn tile<'a, M: Clone + 'a>(
    tile: &'a Tile,
    index: usize,
    hovered: bool,
    send: fn(Said) -> M,
) -> Element<'a, M> {
    let face: Element<'a, M> = match &tile.icon {
        Some(picture) => icon(picture),
        None => {
            let [red, green, blue] = tile.colour();
            text(tile.letter().to_string())
                .size(look::HEADING)
                .font(fonts::BOLD)
                .color(Color::from_rgb8(red, green, blue))
                .into()
        },
    };
    let ground = if hovered { WASH } else { Color::TRANSPARENT };
    mouse_area(square(face, &tile.name).style(filled(ground, 12.0)))
        .on_press(send(Said::Down(index)))
        .on_release(send(Said::Up(index)))
        .on_enter(send(Said::Over(index)))
        .on_exit(send(Said::Left(index)))
        .on_right_press(send(Said::Menu(index)))
        .interaction(mouse::Interaction::Pointer)
        .into()
}

/// A button of what is open under the row.
fn choice<'a, M: Clone + 'a>(
    paint: Paint,
    control: Control,
    send: fn(Said) -> M,
) -> button::Button<'a, M> {
    button(text(label(control, &[])).size(look::TEXT))
        .padding([look::LINE_GAP, look::GAP])
        .style(paint.small_button())
        .on_press(send(Said::Press(control)))
}

/// The menu of a tile, the form, or the line with "Undo".
fn under_row<'a, M: Clone + 'a>(
    paint: Paint,
    plain: bool,
    edit: &'a Edit,
    tiles: &'a [Tile],
    controls: &[Control],
    focus: Option<usize>,
    send: fn(Said) -> M,
) -> Option<Element<'a, M>> {
    let at = |control: Control| {
        controls
            .iter()
            .position(|other| *other == control)
            .unwrap_or(usize::MAX)
    };
    let buttons = |wanted: &[Control]| {
        wanted
            .iter()
            .fold(row![].spacing(look::GAP), |line, control| {
                line.push(stop(
                    paint,
                    at(*control),
                    choice(paint, *control, send),
                    focus,
                ))
            })
            .wrap()
    };
    let said = note(edit).map(|words| text(words).size(look::SMALL_TEXT));
    let body = match &edit.panel {
        Some(Panel::Menu { address }) => {
            let name = tiles
                .iter()
                .find(|tile| tile.address == *address)
                .map_or("", |tile| tile.name.as_str());
            column![
                text(name).size(look::SMALL_TEXT).font(fonts::BOLD),
                buttons(controls),
            ]
        },
        Some(Panel::Form { name, address, .. }) => {
            let field = |control: Control, value: &'a str, said: fn(String) -> Said| {
                let field = text_input(label(control, &[]), value)
                    .id(field_id(control))
                    .on_input(move |typed| send(said(typed)))
                    .size(look::TEXT)
                    .padding(look::GAP)
                    .style(paint.field());
                column![
                    text(label(control, &[])).size(look::SMALL_TEXT),
                    stop(paint, at(control), field, focus),
                ]
            };
            column![
                field(Control::Name, name, Said::Name),
                field(Control::Address, address, Said::Address),
            ]
            .push(said)
            .push(buttons(&[Control::Save, Control::Cancel]))
        },
        None => column![
            row![
                said?,
                stop(
                    paint,
                    at(Control::Undo),
                    choice(paint, Control::Undo, send),
                    focus,
                ),
            ]
            .spacing(look::GAP)
            .align_y(Center)
        ],
    };
    let card = container(body.spacing(look::GAP))
        .padding([12.0, 16.0])
        .width(Fill);
    let card = if plain {
        card.style(paint.panel())
    } else {
        card.style(filled(SHEET, CARD_RADIUS))
    };
    Some(
        container(card.max_width(CARD))
            .padding([0.0, MARGIN])
            .center_x(Fill)
            .into(),
    )
}

fn card<'a, M: 'a>(
    paint: Paint,
    plain: bool,
    title: &'static str,
    body: impl Into<Element<'a, M>>,
) -> Element<'a, M> {
    let words = column![
        container(text(title).size(look::SMALL_TEXT).font(fonts::BOLD)).padding([0.0, INSET]),
        body.into()
    ]
    .spacing(look::GAP);
    let card = container(words)
        .padding([16.0, CARD_SIDE])
        .width(Fill)
        .height(CARD_HEIGHT);
    if plain {
        card.style(paint.panel()).into()
    } else {
        card.style(filled(SHEET, CARD_RADIUS)).into()
    }
}

/// A closed page: a row that says as much of the name as fits.
fn closed_row<'a, M: Clone + 'a>(
    paint: Paint,
    name: &str,
    room: f32,
    press: M,
) -> button::Button<'a, M> {
    // The words are measured at the small size; the row writes them at the ordinary one.
    let short = ellipsis::cut_once(name, room * look::SMALL_TEXT / look::TEXT, false, |words| {
        width_of(words, fonts::REGULAR)
    });
    button(
        text(short.unwrap_or_else(|| name.to_owned()))
            .size(look::TEXT)
            .wrapping(text::Wrapping::None),
    )
    .width(Fill)
    .height(ROW_HEIGHT)
    .padding([4.0, INSET - look::RING_WIDTH])
    .clip(true)
    .style(bare(paint, 4.0))
    .on_press(press)
}

/// The search field. What is typed goes the way of the address field (`app/new_tab.rs`).
fn search_field<'a, M: Clone + 'a>(
    paint: Paint,
    plain: bool,
    scale: f32,
    typed: &str,
    engine: &str,
    own: fn(NewTabSaid) -> M,
) -> Element<'a, M> {
    let words = strings::search_placeholder(engine);
    let field = text_input(&words, typed)
        .id(search_id())
        .on_input(move |typed| own(NewTabSaid::Typed(typed)))
        .on_submit(own(NewTabSaid::Submitted))
        .size(look::TEXT)
        .padding(iced::Padding {
            top: 0.0,
            bottom: 0.0,
            left: 0.0,
            right: 0.0,
        });
    let edge = paint.colour(look::Role::Edge);
    let text_colour = paint.colour(look::Role::Text);
    let placeholder = paint.colour(look::Role::Placeholder);
    let selection = paint.colour(look::Role::Selection);
    let field = if plain {
        field.style(paint.field()).padding(look::GAP)
    } else {
        field.style(move |_, _| text_input::Style {
            background: Background::Color(Color::TRANSPARENT),
            border: Border::default(),
            icon: text_colour,
            placeholder,
            value: text_colour,
            selection,
        })
    };
    if plain {
        return field.into();
    }
    container(
        row![Picture::new(Icon::Search, look::MENU_ICON, scale), field]
            .spacing(12.0)
            .align_y(Center),
    )
    .padding([0.0, 18.0])
    .center_y(Length::Fixed(SEARCH_HEIGHT))
    .width(Fill)
    .style(move |_| container::Style {
        text_color: Some(text_colour),
        background: Some(Background::Color(SHEET)),
        border: Border {
            color: edge,
            width: 1.0,
            radius: 14.0.into(),
        },
        ..container::Style::default()
    })
    .into()
}

/// The button at the top right that opens and closes the panel.
fn gear<'a, M: Clone + 'a>(paint: Paint, scale: f32, press: M) -> button::Button<'a, M> {
    let face = container(Picture::new(Icon::General, 20.0, scale))
        .center_x(Fill)
        .center_y(Fill);
    button(face)
        .width(GEAR)
        .height(GEAR)
        .padding(0.0)
        .style(bare(paint, 10.0))
        .on_press(press)
}

/// A background's colours in a box, and its name: the chosen one has a ring.
fn background<'a, M: Clone + 'a>(
    paint: Paint,
    item: PanelItem,
    chosen: bool,
    press: M,
) -> button::Button<'a, M> {
    let PanelItem::Background(backdrop) = item else {
        unreachable!("only a background is drawn so");
    };
    let colours = backdrop.swatch();
    let blend = colours.iter().enumerate().fold(
        gradient::Linear::new(Radians(2.0)),
        |blend, (place, [red, green, blue])| {
            blend.add_stop(place as f32 / 3.0, Color::from_rgb8(*red, *green, *blue))
        },
    );
    let edge = paint.colour(if chosen {
        look::Role::Ring
    } else {
        look::Role::Edge
    });
    let swatch = container(Space::new())
        .width(Fill)
        .height(40.0)
        .style(move |_| container::Style {
            background: Some(Background::Gradient(blend.into())),
            border: Border {
                color: edge,
                width: if chosen { 3.0 } else { 1.0 },
                radius: 9.0.into(),
            },
            ..container::Style::default()
        });
    let name = text(item.words()).size(look::SMALL_TEXT);
    let name = if chosen { name.font(fonts::BOLD) } else { name };
    button(
        column![swatch, name]
            .spacing(look::LINE_GAP)
            .align_x(Center),
    )
    .width(Fill)
    .padding(0.0)
    .style(bare(paint, 9.0))
    .on_press(press)
}

/// "Customise this page", open.
fn panel<'a, M: Clone + 'static>(
    paint: Paint,
    plain: bool,
    shows: Shows,
    stops: &[Stop],
    focus: Option<usize>,
    own: fn(NewTabSaid) -> M,
) -> Element<'a, M> {
    let place = |item: PanelItem| {
        stops
            .iter()
            .position(|stop| *stop == Stop::Panel(item))
            .unwrap_or(usize::MAX)
    };
    let mut body =
        column![text(strings::CUSTOMISE).size(look::TEXT).font(fonts::BOLD)].spacing(look::GAP);
    let mut backgrounds = row![].spacing(look::GAP);
    for item in PanelItem::ALL {
        let on = item.is_on(shows);
        let press = own(NewTabSaid::Panel(item));
        let keyboard = focus == Some(place(item));
        if let PanelItem::Background(_) = item {
            let choice = background(paint, item, on, press);
            let choice = stop(paint, place(item), choice, focus);
            backgrounds = backgrounds.push(container(choice).width(Fill));
            continue;
        }
        let word = if on {
            strings::SWITCH_ON
        } else {
            strings::SWITCH_OFF
        };
        let control = switch(paint, on, word.to_owned(), keyboard, press, item.words());
        let line = row![
            text(item.words()).size(look::TEXT).width(Fill),
            container(control).id(stop_id(place(item))),
        ]
        .spacing(look::GAP)
        .align_y(Center);
        body = body.push(line);
    }
    let body = body
        .push(text(strings::BACKGROUND).size(look::SMALL_TEXT))
        .push(backgrounds);
    let card = container(body).padding(16.0).width(PANEL_WIDTH);
    let card = if plain {
        card.style(paint.panel())
    } else {
        card.style(filled(Color::from_rgb8(0x13, 0x1c, 0x30), 14.0))
    };
    opaque(card)
}

/// The new tab page. A private window's has one plain ground and says what the window keeps.
pub fn view<'a, M: Clone + 'static>(
    page: NewTab<'a>,
    send: fn(Said) -> M,
    reopen: fn(usize) -> M,
    own: fn(NewTabSaid) -> M,
    suggested: Option<Suggested<'a, M>>,
) -> Element<'a, M> {
    let paint = page.paint;
    let NewTab {
        private,
        shows,
        scale,
        tiles,
        typed,
        engine,
        customising,
        blocked,
        closed,
        backdrop,
        edit,
        stops,
        focus,
        ..
    } = page;
    let plain = backdrop.is_none();
    let content = responsive(move |size| {
        if private {
            return private_page(size.width);
        }
        let per_row = per_row(size.width);
        let mut rows = column![].spacing(look::GAP).align_x(Center).width(Fill);
        let find = |wanted: Stop| {
            stops
                .iter()
                .position(|stop| *stop == wanted)
                .unwrap_or(usize::MAX)
        };
        let at = |control: Control| find(Stop::Tiles(control));
        let controls: Vec<Control> = stops
            .iter()
            .filter_map(|stop| match stop {
                Stop::Tiles(control) => Some(*control),
                _ => None,
            })
            .collect();
        let places = if shows.sites { places(tiles) } else { 0 };
        for first in (0..places).step_by(per_row) {
            let mut line = row![].spacing(look::GAP);
            for index in first..places.min(first + per_row) {
                let (control, body) = match tiles.get(index) {
                    Some(site) => {
                        let hovered = edit.hovered == Some(index);
                        (Control::Tile(index), tile(site, index, hovered, send))
                    },
                    None => {
                        let plus = text("+").size(look::HEADING).color(Color::BLACK).into();
                        let add = button(square(plus, strings::ADD_SITE))
                            .padding(0.0)
                            .style(bare(paint, 12.0))
                            .on_press(send(Said::Press(Control::Add)));
                        (Control::Add, add.into())
                    },
                };
                line = line.push(stop(paint, at(control), body, focus));
            }
            rows = rows.push(line);
        }
        let under = under_row(paint, plain, edit, tiles, &controls, focus, send);
        // About what it takes, so that the cards stay at the bottom where there is room.
        let under_height = match &edit.panel {
            Some(Panel::Form { .. }) => 230.0,
            Some(Panel::Menu { .. }) => 100.0,
            None if under.is_some() => 60.0,
            None => 0.0,
        };
        let search = shows.search.then(|| {
            let field = search_field(paint, plain, scale, typed, engine, own);
            let mut below = column![stop(paint, find(Stop::Search), field, focus)];
            if let Some(suggested) = &suggested {
                below = below.push((suggested.panel)());
            }
            container(container(below).max_width(SEARCH_WIDTH))
                .padding(iced::Padding {
                    top: SEARCH_ABOVE,
                    bottom: 0.0,
                    left: MARGIN,
                    right: MARGIN,
                })
                .center_x(Fill)
        });
        let ring = 2.0 * (look::RING_WIDTH + look::RING_GAP);
        let search_height = if search.is_some() {
            SEARCH_ABOVE + SEARCH_HEIGHT + ring
        } else {
            0.0
        };
        let suggested_height = match &suggested {
            Some(suggested) if shows.search => suggested.height,
            _ => 0.0,
        };
        let narrow = size.width < NARROW;
        let number = usize::from(blocked.is_some()) + usize::from(!closed.is_empty());
        let card_width = if narrow {
            size.width - 2.0 * MARGIN
        } else {
            CARD
        };
        let mut cards: Vec<Element<'a, M>> = Vec::new();
        if let Some(count) = blocked {
            cards.push(card(
                paint,
                plain,
                strings::BLOCKED_CARD,
                container(column![
                    text(count).size(look::HEADING).font(fonts::BOLD),
                    text(strings::BLOCKED_CARD_NOTE).size(look::SMALL_TEXT),
                ])
                .padding([0.0, INSET]),
            ));
        }
        if !closed.is_empty() {
            let room = card_width - 2.0 * (CARD_SIDE + INSET);
            let mut pages = column![];
            for (number, name) in closed.iter().enumerate() {
                let index = find(Stop::Closed(number));
                let line = closed_row(paint, name, room, reopen(number));
                // The ring has no room of its own here, so that the rows stand close.
                pages = pages.push(
                    container(
                        container(line)
                            .padding(look::RING_WIDTH)
                            .style(paint.ring(focus == Some(index))),
                    )
                    .id(stop_id(index)),
                );
            }
            cards.push(card(paint, plain, strings::RECENTLY_CLOSED, pages));
        }
        let count = number as f32;
        let cards_height = if narrow {
            count * CARD_HEIGHT + (count - 1.0).max(0.0) * CARD_GAP
        } else {
            CARD_HEIGHT * count.min(1.0)
        };
        let cards: Element<'a, M> = if narrow {
            column(cards).spacing(CARD_GAP).into()
        } else {
            let width = count * CARD + (count - 1.0).max(0.0) * CARD_GAP;
            container(row(cards).spacing(CARD_GAP))
                .max_width(width)
                .into()
        };
        // The cards stand at the bottom where there is room, and after the tiles, scrolled to,
        // where there is not: nothing overlaps.
        let lines = places.div_ceil(per_row) as f32;
        let gear_row = GEAR_TOP + GEAR + ring;
        let above = (size.height * 0.06).clamp(gear_row, 72.0);
        let used = above +
            lines * (TILE_HEIGHT + ring + look::GAP) +
            under_height +
            search_height +
            suggested_height +
            cards_height +
            MARGIN;
        let mut between = (size.height - used).max(BETWEEN);
        if customising {
            between = between.max(PANEL_TOP + PANEL_HEIGHT - used);
        }
        let open = find(Stop::Customise);
        let button = gear(paint, scale, own(NewTabSaid::Customise));
        let top = container(stop(paint, open, button, focus))
            .padding(iced::Padding {
                top: GEAR_TOP,
                bottom: 0.0,
                left: 0.0,
                right: 20.0,
            })
            .align_right(Fill)
            .height(above);
        let column = column![top, rows]
            .push(under)
            .push(search)
            .extend([
                Space::new().height(between).into(),
                container(cards)
                    .padding([0.0, MARGIN])
                    .center_x(Fill)
                    .into(),
                Space::new().height(MARGIN).into(),
            ])
            .width(Fill);
        // The panel lies over the page and scrolls with it.
        let over = customising.then(|| {
            container(panel(paint, plain, shows, &stops, focus, own))
                .padding(iced::Padding {
                    top: PANEL_TOP,
                    bottom: 0.0,
                    left: 0.0,
                    right: 20.0,
                })
                .align_right(Fill)
        });
        let mut whole = stack![column];
        if let Some(over) = over {
            whole = whole.push(over);
        }
        scrollable(whole)
            .id(Id::new(SCROLL_ID))
            .width(Fill)
            .height(Fill)
            .into()
    });
    let ground: Element<'a, M> = match backdrop {
        Some(picture) => picture.view(),
        None => container(Space::new())
            .width(Fill)
            .height(Fill)
            .style(paint.ground())
            .into(),
    };
    let words = paint.colour(look::Role::Text);
    let whole = container(stack![ground, content])
        .id(Id::new(PAGE_ID))
        .width(Fill)
        .height(Fill)
        .style(move |_| container::Style {
            text_color: Some(words),
            ..container::Style::default()
        });
    // A drag that ends anywhere but on a tile moves nothing, also one that leaves the page.
    mouse_area(whole)
        .on_release(send(Said::Dropped))
        .on_exit(send(Said::Dropped))
        .into()
}

/// All the words can be reached in a low window.
fn private_page<'a, M: 'a>(width: f32) -> Element<'a, M> {
    let mut body = column![
        text(strings::private::WINDOW)
            .size(look::HEADING)
            .font(fonts::BOLD)
    ]
    .spacing(look::NEW_TAB_GAP);
    for (lead, rest) in strings::private::PAGE {
        body = body.push(
            column![
                text(lead).size(look::TEXT).font(fonts::BOLD),
                text(rest).size(look::TEXT),
            ]
            .spacing(look::LINE_GAP),
        );
    }
    scrollable(
        container(
            container(body)
                .max_width(look::NEW_TAB_COLUMN.min(width))
                .padding([look::NEW_TAB_TOP, look::PAGE_PADDING]),
        )
        .center_x(Fill),
    )
    .width(Fill)
    .height(Fill)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tiles_wrap_in_a_narrow_page() {
        assert_eq!(per_row(1600.0), 15);
        assert_eq!(per_row(640.0), 6);
        assert_eq!(per_row(10.0), 1);
    }
}
