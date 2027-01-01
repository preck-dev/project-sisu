// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A site's question in the lowest window, and the sign beside the site button, laid out with the
//! pieces that the window is made of (issue #1188).

use std::borrow::Cow;

use iced::advanced::graphics::text::font_system;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::operation::Outcome;
use iced::advanced::widget::{Id, Operation, Tree};
use iced::advanced::{Shell, clipboard};
use iced::widget::Space;
use iced::{Event, Padding, Pixels, Point, Vector, mouse};

use super::motion::Drawn;
use super::view::{address_box, icon_button, toolbar_box};
use super::*;
use crate::icons::{Icon, Picture};
use crate::look::{Colours, Scheme, System, Variant};
use crate::permission::world::GUARD_MS;
use crate::permission::{Answer, Feature, Kind, Question};
use crate::site::Connection;
use crate::site_button::Blocking;
use crate::toolbar::min_window;
use crate::{bookmarks_view, menu_view, question_view, site_view};

/// The text sizes of the settings.
const SIZES: [f32; 3] = [1.0, 1.5, 2.0];

/// The places of everything that has an id, and of the part that scrolls in the question.
#[derive(Default)]
struct Places {
    found: Vec<(Id, Rectangle)>,
    /// Its frame, how high its content is and how far it has scrolled.
    scroll: Option<(Rectangle, f32, f32)>,
}

impl Operation for Places {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if let Some(id) = id {
            self.found.push((id.clone(), bounds));
        }
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        content_bounds: Rectangle,
        translation: Vector,
        _state: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        if id == Some(&Id::new(question_view::SCROLL_ID)) {
            self.scroll = Some((bounds, content_bounds.height, translation.y));
        }
    }
}

impl Places {
    fn of(&self, id: impl Into<Id>) -> Rectangle {
        let id = id.into();
        self.found
            .iter()
            .find(|(at, _)| *at == id)
            .unwrap_or_else(|| panic!("no place for {id:?}"))
            .1
    }
}

/// An element that is laid out, to be asked and to be told things.
struct Laid<'a> {
    element: Element<'a, Message>,
    tree: Tree,
    node: layout::Node,
    renderer: iced::Renderer,
    room: Size,
}

impl<'a> Laid<'a> {
    fn new(mut element: Element<'a, Message>, room: Size) -> Laid<'a> {
        font_system()
            .write()
            .expect("the fonts")
            .load_font(Cow::Borrowed(crate::fonts::REGULAR_BYTES));
        font_system()
            .write()
            .expect("the fonts")
            .load_font(Cow::Borrowed(crate::fonts::BOLD_BYTES));
        let renderer =
            crate::drawing::processor_renderer(crate::fonts::REGULAR, Pixels(look::TEXT));
        let mut tree = Tree::new(&element);
        let limits = layout::Limits::new(Size::ZERO, room);
        let node = element
            .as_widget_mut()
            .layout(&mut tree, &renderer, &limits);
        Laid {
            element,
            tree,
            node,
            renderer,
            room,
        }
    }

    fn operate(&mut self, operation: &mut dyn Operation) {
        self.element.as_widget_mut().operate(
            &mut self.tree,
            Layout::new(&self.node),
            &self.renderer,
            operation,
        );
    }

    fn places(&mut self) -> Places {
        let mut places = Places::default();
        self.operate(&mut places);
        places
    }

    /// What the window is told when `event` happens with the pointer at `at`.
    fn told(&mut self, event: mouse::Event, at: Point) -> Vec<Message> {
        let mut said = Vec::new();
        let mut shell = Shell::new(&mut said);
        self.element.as_widget_mut().update(
            &mut self.tree,
            &Event::Mouse(event),
            Layout::new(&self.node),
            mouse::Cursor::Available(at),
            &self.renderer,
            &mut clipboard::Null,
            &mut shell,
            &Rectangle::with_size(self.room),
        );
        said
    }
}

fn paint() -> Paint {
    Paint::new(Colours::new(
        Scheme::Fjord,
        Variant::Light,
        &System::default(),
    ))
}

/// The room under the toolbar's line in a window of this size: what is above it is the row of
/// tabs, the toolbar, the line and the window's edge.
pub(super) fn under_toolbar(window: Size) -> Size {
    let ring = look::RING_WIDTH + look::RING_GAP;
    let tabs = 2.0 * look::STRIP_PADDING + look::TAB_HEIGHT + 2.0 * ring;
    let toolbar = 2.0 * look::TOOLBAR_PADDING + look::FIELD_HEIGHT + 2.0 * look::RING_WIDTH;
    Size::new(
        window.width - 2.0 * look::EDGE_WIDTH,
        window.height - tabs - toolbar - 3.0 * look::EDGE_WIDTH,
    )
}

/// The smallest window at a text size, in the window's own logical pixels.
pub(super) fn lowest(size: f32) -> Size {
    let (width, height) = min_window(size);
    Size::new(width / size, height / size)
}

/// Everything under the toolbar while a site asks for the location, as `view` puts it together.
/// `rows` stands for the line and the find bar.
fn asking<'a>(question: &Question, window: Size, rows: bool) -> Laid<'a> {
    let rows: Vec<Element<'a, Message>> = if rows {
        vec![
            Space::new().width(Fill).height(56).into(),
            Space::new().width(Fill).height(56).into(),
        ]
    } else {
        Vec::new()
    };
    let inset = page_area::inset();
    let page = page_area::page_area(
        paint(),
        Space::new().width(Fill).height(Fill).into(),
        Padding::ZERO,
        false,
    );
    let card = question_view::card(
        paint(),
        question,
        1.0,
        Focus::Page,
        Message::QuestionAnswer,
        crate::toolbar::rows_are_stacked(window.width),
        crate::toolbar::is_low(window.height),
        Message::QuestionScrolled,
        0,
        Message::QuestionSeen,
    );
    let low = crate::toolbar::is_low(window.height) && !rows.is_empty();
    let left = page_area::under_the_button(window.width, look::QUESTION_WIDTH);
    let card = page_area::hung(page_area::question(card, left), inset);
    let (page, over) = if low {
        (page, Some(card))
    } else {
        (page.push(card), None)
    };
    let below = page_area::below(rows, page.into());
    Laid::new(
        page_area::under_toolbar(below, over).into(),
        under_toolbar(window),
    )
}

fn question() -> Question {
    Question::new(
        &[Kind::Location],
        "a-rather-long-name.example",
        true,
        Some(8),
    )
}

fn stops() -> [(QuestionStop, Id); 4] {
    let [block, once, always] = Answer::ALL.map(|answer| {
        (
            QuestionStop::Answer(answer),
            question_view::answer_id(answer),
        )
    });
    [
        (QuestionStop::Sentence, Id::new(question_view::SENTENCE_ID)),
        block,
        once,
        always,
    ]
}

/// The keyboard: each place that it can have in the question is scrolled into view.
#[test]
fn every_answer_is_brought_into_view_in_the_lowest_window() {
    let question = question();
    for size in SIZES {
        for rows in [false, true] {
            let window = lowest(size);
            let mut laid = asking(&question, window, rows);
            let room = laid.room;
            let frame = laid.places().of(question_view::QUESTION_ID);
            assert!(
                frame.x >= 0.0 &&
                    frame.x + frame.width <= room.width &&
                    frame.y + frame.height <= room.height,
                "{size} {rows}: the question ends outside the window: {frame:?} in {room:?}"
            );
            // To the last and back to the first.
            let back = stops().into_iter().rev();
            for (stop, id) in stops().into_iter().chain(back) {
                let mut reveal = focus_keys::question_reveal(stop);
                laid.operate(&mut reveal);
                if let Outcome::Chain(mut scroll) = Operation::<()>::finish(&reveal) {
                    laid.operate(scroll.as_mut());
                }
                let places = laid.places();
                let (view, _, shown) = places.scroll.expect("the part that scrolls");
                let place = places.of(id);
                if stop == QuestionStop::Sentence && place.height > view.height {
                    continue;
                }
                assert!(
                    place.y - shown >= view.y - 0.5 &&
                        place.y + place.height - shown <= view.y + view.height + 0.5 &&
                        place.x >= view.x &&
                        place.x + place.width <= view.x + view.width + 0.5,
                    "{size} {rows} {stop:?}: {place:?} at {shown} is not whole in {view:?}"
                );
            }
        }
    }
}

/// The mouse: the wheel reaches the end of the question, and a click there gives the last answer.
#[test]
fn the_wheel_and_a_click_give_the_last_answer_in_the_lowest_window() {
    let question = question();
    let last = Answer::ALL[2];
    for size in SIZES {
        let window = lowest(size);
        let mut laid = asking(&question, window, true);
        let (view, content, _) = laid.places().scroll.expect("the part that scrolls");
        // At 100% the whole question may fit, as the system's fonts have it.
        assert!(
            size < 1.5 || content > view.height,
            "{size}: nothing to scroll"
        );
        let middle = Point::new(view.center_x(), view.center_y());
        let wheel = mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -5000.0 },
        };
        // The window is told, so that the tree has the new places.
        let said = laid.told(wheel, middle);
        assert!(
            content <= view.height || matches!(said.as_slice(), [Message::QuestionScrolled]),
            "{size}: {} messages",
            said.len()
        );
        let places = laid.places();
        let (_, content, shown) = places.scroll.expect("the part that scrolls");
        // The note under the answers is the end of the content.
        assert!(
            (shown - (content - view.height)).abs() < 0.5,
            "{size}: {shown} of {content}"
        );
        // Up again until the answer is whole.
        let place = places.of(question_view::answer_id(last));
        let up = view.y - (place.y - shown);
        if up > 0.0 {
            let wheel = mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Pixels { x: 0.0, y: up },
            };
            let _ = laid.told(wheel, middle);
        }
        let (_, _, shown) = laid.places().scroll.expect("the part that scrolls");
        let at = Point::new(place.center_x(), place.center_y() - shown);
        assert!(view.contains(at), "{size}: {at:?} is not in {view:?}");
        let _ = laid.told(mouse::Event::ButtonPressed(mouse::Button::Left), at);
        let mut said = laid.told(mouse::Event::ButtonReleased(mouse::Button::Left), at);
        said.retain(|message| !matches!(message, Message::QuestionScrolled));
        assert!(
            matches!(said.as_slice(), [Message::QuestionAnswer(given)] if *given == last),
            "{size}: {} messages",
            said.len()
        );
    }
}

/// Where there is room, the question stands under the rows and has nothing to scroll.
#[test]
fn in_a_high_window_the_question_is_under_the_rows_and_whole() {
    let question = question();
    let mut laid = asking(&question, Size::new(1000.0, 800.0), true);
    let places = laid.places();
    let (view, content, _) = places.scroll.expect("the part that scrolls");
    assert!((view.height - content).abs() < 0.5, "{view:?} {content}");
    let frame = places.of(question_view::QUESTION_ID);
    assert!(frame.y >= 112.0, "over the rows: {frame:?}");
    // In a low one it hangs from the toolbar, over them.
    let mut laid = asking(&question, lowest(1.0), true);
    let frame = laid.places().of(question_view::QUESTION_ID);
    assert!(frame.y < 56.0, "under the rows: {frame:?}");
}

/// The tree has the answers where they are drawn, not where they would be without the scroll.
#[test]
fn the_tree_has_the_places_as_they_have_scrolled() {
    let question = question();
    let mut laid = asking(&question, lowest(2.0), false);
    let last = Answer::ALL[2];
    let mut reveal = focus_keys::question_reveal(QuestionStop::Answer(last));
    laid.operate(&mut reveal);
    let Outcome::Chain(mut scroll) = Operation::<()>::finish(&reveal) else {
        panic!("the last answer is below what is shown");
    };
    laid.operate(scroll.as_mut());
    let places = laid.places();
    let (_, _, shown) = places.scroll.expect("the part that scrolls");
    assert!(shown > 0.0);
    let mut survey = Survey {
        wanted: vec![(question_view::answer_id(last), Part::QuestionAnswer(last))],
        found: Surveyed::default(),
        scrolled: Default::default(),
        scroll: 0.0,
        side_scroll: 0.0,
        side_items: Default::default(),
        narrow: false,
        tab_scroll: 0.0,
        question_scroll: 0.0,
        areas: Default::default(),
    };
    laid.element.as_widget_mut().operate(
        &mut laid.tree,
        Layout::new(&laid.node),
        &laid.renderer,
        &mut iced::advanced::widget::operation::black_box(&mut survey),
    );
    let told = survey.found.parts[&Part::QuestionAnswer(last)];
    let drawn = places.of(question_view::answer_id(last)).y - shown;
    assert!(
        (told.y0 - f64::from(drawn)).abs() < 0.5,
        "{told:?}, drawn at {drawn}"
    );
}

/// The toolbar with a label beside the site button, as `view` puts it together.
fn toolbar(width: f32, words: &str, connection: Connection) -> Places {
    let paint = paint();
    let site = crate::site_button::button(connection, Some(Blocking::On), 3);
    let history = |command, icon| {
        icon_button(
            paint,
            command,
            Picture::new(icon, look::ICON_HISTORY, 1.0),
            true,
            false,
        )
    };
    let field = row![
        site_view::site_button(paint, &site, 1.0, false, Message::SiteButton),
        question_view::label(
            paint,
            words,
            false,
            question_view::QUESTION_LABEL_ID,
            Message::QuestionLabel,
            question_view::picture(words, width, 1.0),
        ),
        container(text_input("", "https://example.org/"))
            .id(Id::new(ADDRESS_ID))
            .width(Fill),
        bookmarks_view::star(paint, false, 1.0, true, false, Message::StarPressed),
    ]
    .height(Fill)
    .align_y(iced::Center);
    let row = row![
        history(Command::Back, Icon::Back),
        history(Command::Forward, Icon::Forward),
        history(Command::Reload, Icon::Reload),
        address_box(paint, field, false),
        menu_view::menu_button(paint, false, false, false, 1.0, Message::MenuButton),
    ]
    .align_y(iced::Center);
    Laid::new(
        toolbar_box(row),
        Size::new(width - 2.0 * look::EDGE_WIDTH, 200.0),
    )
    .places()
}

/// The sign beside the site button is whole at every width that the window can have, with its
/// words or as a picture, and it pushes nothing out of the field.
#[test]
fn the_sign_beside_the_site_button_is_never_cut() {
    let words = [
        "Use your location?",
        "Show notifications?",
        "Read your clipboard?",
        "Location blocked",
        "No place chosen",
    ];
    // The smallest window at 100%, and at 150% and 200% (400 both), a width of the issue, and the
    // widths where the sign changes.
    let widths = [
        lowest(1.5).width,
        lowest(2.0).width,
        480.0,
        lowest(1.0).width,
        639.0,
        640.0,
        1000.0,
    ];
    for words in words {
        // A page from this computer has the words "Not secure" in the site button as well.
        for connection in [Connection::Encrypted, Connection::ThisComputer] {
            let wide = toolbar(2000.0, words, connection);
            let whole = wide.of(question_view::QUESTION_LABEL_ID);
            let star = wide.of(bookmarks_view::STAR_ID);
            for width in widths {
                let places = toolbar(width, words, connection);
                let sign = places.of(question_view::QUESTION_LABEL_ID);
                let natural = if width >= 640.0 {
                    whole.width
                } else {
                    look::FIELD_BUTTON
                };
                assert!(
                    (sign.width - natural).abs() < 0.5 &&
                        (sign.height - look::FIELD_BUTTON).abs() < 0.5,
                    "{words} at {width}: {sign:?}, not {natural} wide"
                );
                let kept = places.of(bookmarks_view::STAR_ID);
                let menu = places.of(Command::Back.name());
                assert!(
                    (kept.width - star.width).abs() < 0.5 &&
                        sign.x + sign.width <= kept.x &&
                        sign.x >= menu.x + menu.width &&
                        kept.x + kept.width <= width,
                    "{words} at {width}: the sign {sign:?}, the star {kept:?}"
                );
                let address = places.of(ADDRESS_ID);
                // Some of the site's name is read even in the narrowest window.
                let least = if width >= 640.0 { 100.0 } else { 40.0 };
                assert!(address.width >= least, "{words} at {width}: {address:?}");
            }
        }
    }
}

#[test]
fn each_sign_has_its_picture() {
    for (words, icon) in [
        ("Use your location?", Icon::Location),
        ("Location blocked", Icon::Location),
        ("No place chosen", Icon::Location),
        ("Show notifications?", Icon::Notifications),
        ("Read your clipboard?", Icon::Clipboard),
        ("Use your camera?", Icon::Camera),
    ] {
        assert_eq!(question_view::sign(words), icon, "{words}");
    }
}

/// Another question starts at its beginning, although it stands where the last one was.
#[test]
fn the_next_question_is_shown_from_its_beginning() {
    let mut laid = asking(&question(), lowest(2.0), false);
    laid.operate(&mut question_view::scrolling(5000.0));
    let (_, _, shown) = laid.places().scroll.expect("the part that scrolls");
    assert!(shown > 0.0);
    laid.operate(&mut question_view::to_the_top());
    let (_, _, shown) = laid.places().scroll.expect("the part that scrolls");
    assert_eq!(shown, 0.0);
}

/// A window that has no engine.
fn an_app() -> App {
    let system = look::System {
        dark: false,
        contrast: appearance::contrast(),
    };
    App::without_engine(Options::default(), system).0
}

/// A question that has come is just there wherever it is put, as when a low window moves it.
#[test]
fn a_question_that_has_come_does_not_come_again_elsewhere() {
    let mut app = an_app();
    // It comes whatever the system says about movement.
    app.less_motion = false;
    app.restyle();
    // Only a tab that shows a site has its question in the window.
    app.tabs.active_mut().content = Content::Web;
    app.permissions.show(Some("https://example.org/"));
    app.permissions.click_on_page();
    // The window has seen this tab before the question is asked, so that it comes.
    let _ = app.update(Message::Input);
    let _ = app.permissions.request(Feature::Geolocation);
    let _ = app.update(Message::Input);
    let start = Instant::now();
    let mut drawn = Drawn::new();
    assert!(drawn.picture(&app, start).0, "it comes");
    let there = start + crate::motion::COME;
    for message in drawn.picture(&app, there).1 {
        let _ = app.update(message);
    }
    // That was the first picture that shows it, and the next one says so.
    let (asks, said) = drawn.picture(&app, there + Duration::from_millis(1));
    assert!(!asks);
    assert!(
        said.iter()
            .any(|message| matches!(message, Message::QuestionSeen(_)))
    );
    for message in said {
        let _ = app.update(message);
    }
    // Widgets that are new, as they are at another place. Their first picture is set aside: a
    // question that came again would still be on its way in the second.
    let later = start + Duration::from_secs(1);
    let mut moved = Drawn::new();
    let _ = moved.picture(&app, later);
    assert!(!moved.picture(&app, later + Duration::from_millis(1)).0);
}

/// The window notices that the question it shows is another one.
#[test]
fn a_question_that_waited_is_noticed() {
    let mut app = an_app();
    app.permissions.show(Some("https://example.org/"));
    for feature in [Feature::Geolocation, Feature::Notifications] {
        app.permissions.click_on_page();
        let _ = app.permissions.request(feature);
    }
    let _ = app.update(Message::Input);
    let first = app.question_shown.clone().expect("a question");
    let _ = app.permissions.dismiss();
    let _ = app.update(Message::Input);
    let second = app.question_shown.clone().expect("the one that waited");
    assert_ne!(first, second);
    // Nothing new, nothing to do.
    assert!(app.question_moved().is_none());
    app.question_shown = Some(first);
    assert!(app.question_moved().is_some());
}

/// A click on the sentence reaches nothing under the question.
#[test]
fn a_click_on_the_question_does_not_go_through_it() {
    let room = under_toolbar(lowest(1.0));
    let card = question_view::card(
        paint(),
        &question(),
        1.0,
        Focus::Page,
        Message::QuestionAnswer,
        false,
        true,
        Message::QuestionScrolled,
        0,
        Message::QuestionSeen,
    );
    // A button of a row under the question, such as "Close" of the find bar.
    let under = iced::widget::button(Space::new().width(Fill).height(Fill))
        .width(Fill)
        .height(Fill)
        .on_press(Message::OutsideQuestion);
    let mut laid = Laid::new(page_area::under_toolbar(under, Some(card)).into(), room);
    let click = |laid: &mut Laid<'_>, at| {
        let mut said = laid.told(mouse::Event::ButtonPressed(mouse::Button::Left), at);
        said.extend(laid.told(mouse::Event::ButtonReleased(mouse::Button::Left), at));
        said
    };
    let sentence = laid.places().of(question_view::SENTENCE_ID);
    let at = Point::new(sentence.center_x(), sentence.center_y());
    let said = click(&mut laid, at);
    assert!(said.is_empty(), "{} messages", said.len());
    // Beside the question the button is pressed.
    let said = click(&mut laid, Point::new(room.width - 4.0, room.height - 4.0));
    assert!(matches!(said.as_slice(), [Message::OutsideQuestion]));
}

/// A picture about which the window says nothing.
const NOTHING: [u64; 0] = [];

/// What the window says when it makes a picture at `now`, and the picture it makes then.
fn picture(laid: &mut Laid<'_>, now: Instant) -> Vec<u64> {
    let mut said = Vec::new();
    let mut shell = Shell::new(&mut said);
    laid.element.as_widget_mut().update(
        &mut laid.tree,
        &Event::Window(iced::window::Event::RedrawRequested(now)),
        Layout::new(&laid.node),
        mouse::Cursor::Unavailable,
        &laid.renderer,
        &mut clipboard::Null,
        &mut shell,
        &Rectangle::with_size(laid.room),
    );
    laid.element.as_widget().draw(
        &laid.tree,
        &mut laid.renderer,
        &iced::Theme::Light,
        &iced::advanced::renderer::Style {
            text_color: iced::Color::BLACK,
        },
        Layout::new(&laid.node),
        mouse::Cursor::Unavailable,
        &Rectangle::with_size(laid.room),
    );
    said.into_iter()
        .filter_map(|message| match message {
            Message::QuestionSeen(showing) => Some(showing),
            _ => None,
        })
        .collect()
}

/// A window in front of a web page, with a question that no picture has shown yet, and the rules'
/// clock held.
fn an_app_that_asks(less_motion: bool) -> App {
    let mut app = an_app();
    // Not the system's choice: a machine may have its animations off.
    app.less_motion = less_motion;
    app.restyle();
    // A site's question is drawn over a page of the web only.
    app.tabs.active_mut().content = Content::Web;
    app.permissions.show(Some("https://example.org/"));
    app.permissions.hold_clock();
    app.permissions.click_on_page();
    // The window has seen the tab before the question comes.
    let _ = app.update(Message::Input);
    let _ = app.permissions.request(Feature::Notifications);
    let _ = app.update(Message::Input);
    app
}

/// Rule PQ10 and issue #1557: the half second starts with the first picture that shows the
/// question. A window that stalls before that picture does not shorten it.
#[test]
fn the_half_second_counts_from_the_picture_that_shows_the_question() {
    let mut app = an_app_that_asks(false);
    // The picture is held for a long time.
    app.permissions.release_clock(4 * GUARD_MS);
    app.permissions.hold_clock();
    let _ = app.answer_question(Answer::Once);
    assert!(app.permissions.question().is_some(), "nobody has seen it");

    let mut laid = Laid::new(app.view(), Size::new(1000.0, 800.0));
    // It is in the window: this panics if it is not.
    laid.places().of(question_view::QUESTION_ID);
    let start = Instant::now();
    // The question comes into view over some pictures: in the first nothing of it is drawn.
    assert_eq!(picture(&mut laid, start), NOTHING);
    assert_eq!(
        picture(&mut laid, start),
        NOTHING,
        "nothing of it was shown"
    );
    let later = start + Duration::from_secs(1);
    assert_eq!(
        picture(&mut laid, later),
        NOTHING,
        "this picture is the first"
    );
    let showing = app.permissions.showing();
    assert_eq!(picture(&mut laid, later), [showing]);
    assert_eq!(picture(&mut laid, later), NOTHING, "it is said once");
    drop(laid);
    let _ = app.update(Message::QuestionSeen(showing));

    app.permissions.release_clock(GUARD_MS / 2);
    app.permissions.hold_clock();
    let _ = app.answer_question(Answer::Once);
    assert!(app.permissions.question().is_some(), "too soon after it");
    // The half second started again from that press.
    app.permissions.release_clock(GUARD_MS);
    let _ = app.answer_question(Answer::Once);
    assert!(app.permissions.question().is_none());
}

/// With less motion the question does not come into view over time: its first picture shows it.
#[test]
fn with_less_motion_the_first_picture_shows_the_question() {
    let app = an_app_that_asks(true);
    let mut laid = Laid::new(app.view(), Size::new(1000.0, 800.0));
    laid.places().of(question_view::QUESTION_ID);
    let now = Instant::now();
    assert_eq!(picture(&mut laid, now), NOTHING);
    assert_eq!(picture(&mut laid, now), [app.permissions.showing()]);
}

/// Up and Down scroll the question while the keyboard is in it, and only then.
#[test]
fn up_and_down_scroll_the_question() {
    let press = |ctrl, alt, key| Shortcut {
        ctrl,
        alt,
        shift: false,
        key,
    };
    let inside = Focus::Question(QuestionStop::Sentence);
    let mut laid = asking(&question(), lowest(2.0), false);
    let mut shown = |key| {
        let by = focus_keys::question_step(inside, press(false, false, key)).expect("a step");
        laid.operate(&mut question_view::scrolling(by));
        laid.places().scroll.expect("the part that scrolls").2
    };
    let down = shown(Key::Down);
    assert!(down > 0.0);
    assert!(shown(Key::Up) < down);
    for key in [Key::Up, Key::Down] {
        for other in [press(true, false, key), press(false, true, key)] {
            assert_eq!(focus_keys::question_step(inside, other), None);
        }
        assert_eq!(
            focus_keys::question_step(Focus::Page, press(false, false, key)),
            None
        );
    }
    // The window does it: the key asks for work.
    let mut app = an_app();
    app.focus = inside;
    assert_eq!(app.key(press(false, false, Key::Down)).units(), 1);
}

/// Where there is no room below an answer, no tooltip is put over the question.
#[test]
fn an_answer_has_no_tooltip_in_a_low_window() {
    for (window, tips) in [(Size::new(1000.0, 800.0), true), (lowest(1.0), false)] {
        let mut laid = asking(&question(), window, false);
        let places = laid.places();
        let (view, _, _) = places.scroll.expect("the part that scrolls");
        let place = places.of(question_view::answer_id(Answer::ALL[0]));
        let at = Point::new(place.center_x(), place.center_y());
        assert!(view.contains(at), "{at:?} is not in {view:?}");
        let _ = laid.told(mouse::Event::CursorMoved { position: at }, at);
        let shown = laid
            .element
            .as_widget_mut()
            .overlay(
                &mut laid.tree,
                Layout::new(&laid.node),
                &laid.renderer,
                &Rectangle::with_size(laid.room),
                Vector::ZERO,
            )
            .is_some();
        assert_eq!(shown, tips, "{window:?}");
    }
}

/// The question before the last private window closes has places for a screen reader: the card
/// in the middle of the window and the two answers in it (issue #2371).
#[test]
fn the_question_before_closing_is_where_it_is_drawn() {
    let room = lowest(1.0);
    let mut laid = Laid::new(
        private::close_question_layer(paint(), crate::close_question::Stop::Keep),
        room,
    );
    let mut survey = Survey {
        wanted: private::close_question_wanted(true),
        found: Surveyed::default(),
        scrolled: Default::default(),
        scroll: 0.0,
        side_scroll: 0.0,
        side_items: Default::default(),
        narrow: false,
        tab_scroll: 0.0,
        question_scroll: 0.0,
        areas: Default::default(),
    };
    laid.element.as_widget_mut().operate(
        &mut laid.tree,
        Layout::new(&laid.node),
        &laid.renderer,
        &mut iced::advanced::widget::operation::black_box(&mut survey),
    );
    let place = |part| survey.found.parts[&part];
    let card = place(Part::CloseQuestion);
    assert!(card.x0 > 0.0 && card.x1 < f64::from(room.width), "{card:?}");
    assert!(
        card.y0 > 0.0 && card.y1 < f64::from(room.height),
        "{card:?}"
    );
    for stop in [
        crate::close_question::Stop::Keep,
        crate::close_question::Stop::Cancel,
    ] {
        let answer = place(Part::CloseAnswer(stop));
        assert!(answer.width() > 0.0 && answer.height() > 0.0, "{answer:?}");
        assert_eq!(card.union(answer), card, "{answer:?} is not in the card");
    }
    assert!(private::close_question_wanted(false).is_empty());
}
