// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How the first-run screen is drawn (`docs/design/first-run.md`): one column that scrolls, and
//! the row of buttons under it, which stays. Every stop of the keyboard has the room of its ring
//! round it, which is taken from the spaces between them.

use iced::advanced::widget::{self, Tree};
use iced::advanced::{Layout, Widget, layout, mouse, renderer};
use iced::widget::{Space, Stack, button, column, container, row, scrollable, text};
use iced::{Background, Border, Center, Element, Fill, Length, Padding, Rectangle, Size, Theme};

pub use crate::first_run::Target as Press;
use crate::first_run::{self, Screen, Stop, View};
use crate::look::{self, Role};
use crate::paint::Paint;
use crate::search_engine_row::{EngineRow, engine_row};
use crate::search_engines::{self, ENGINES, Engine};
use crate::settings::tree::Mode;
use crate::strings::{first_run as words, legal};
use crate::{animate, fonts};

/// The room of a ring on each side of a stop.
const RING: f32 = look::RING_WIDTH + look::RING_GAP;

pub fn scroll_id() -> widget::Id {
    widget::Id::new("first-run")
}

/// The row of the engine at this place in the list, to be scrolled to.
pub fn engine_id(at: usize) -> widget::Id {
    widget::Id::from(format!("first-run-engine-{at}"))
}

/// "How we decide" and what it opens, to be scrolled to.
pub fn how_id() -> widget::Id {
    widget::Id::new("first-run-how")
}

fn words_of<'a>(words: impl text::IntoFragment<'a>, size: f32) -> text::Text<'a> {
    text(words)
        .size(size)
        .line_height(text::LineHeight::Relative(look::FIRST_RUN_LINE))
}

/// Something that is not a stop, in line with what is inside a ring.
fn plain<'a>(body: impl Into<Element<'a, Press>>) -> Element<'a, Press> {
    container(body)
        .padding(Padding::ZERO.left(RING).right(RING))
        .into()
}

fn ring<'a>(
    paint: Paint,
    focused: bool,
    body: impl Into<Element<'a, Press>>,
) -> Element<'a, Press> {
    container(body)
        .padding(RING)
        .style(paint.ring(focused))
        .into()
}

fn muted<'a>(paint: Paint, body: impl Into<Element<'a, Press>>) -> Element<'a, Press> {
    container(body).style(paint.quiet(true)).into()
}

/// A button. Every button of the screen is made here, so that those of a step are drawn alike
/// (rule FL3): none is the default.
fn action<'a>(
    paint: Paint,
    screen: &Screen,
    stop: Stop,
    label: &'static str,
    (height, side): (f32, f32),
) -> Element<'a, Press> {
    ring(
        paint,
        screen.focus == stop,
        animate::button(
            paint,
            button(words_of(label, look::TEXT).height(Fill).align_y(Center))
                .height(height)
                .padding([0.0, side])
                .on_press(Press::Stop(stop)),
            paint.button(),
            true,
        ),
    )
}

fn small<'a>(paint: Paint, screen: &Screen, stop: Stop, label: &'static str) -> Element<'a, Press> {
    let size = (look::FIRST_RUN_SMALL_BUTTON, look::FIRST_RUN_SMALL_SIDE);
    action(paint, screen, stop, label, size)
}

fn large<'a>(paint: Paint, screen: &Screen, stop: Stop, label: &'static str) -> Element<'a, Press> {
    let size = (look::FIRST_RUN_BUTTON, look::FIRST_RUN_BUTTON_SIDE);
    action(paint, screen, stop, label, size)
}

/// The dashed line round a place for words that are not written: the whole line, and then the
/// ground over every other piece of its straight parts.
struct Dashes {
    paint: Paint,
}

impl<M> Widget<M, Theme, iced::Renderer> for Dashes {
    fn size(&self) -> Size<Length> {
        Size::new(Fill, Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;

        let bounds = layout.bounds();
        renderer.fill_quad(
            renderer::Quad {
                bounds,
                border: Border {
                    color: self.paint.colour(Role::Outline),
                    width: look::EDGE_WIDTH,
                    radius: look::BUTTON_RADIUS.into(),
                },
                ..renderer::Quad::default()
            },
            Background::Color(iced::Color::TRANSPARENT),
        );
        let ground = Background::Color(self.paint.colour(Role::Panel));
        let mut gap = |x: f32, y: f32, width: f32, height: f32| {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: Rectangle {
                        x,
                        y,
                        width,
                        height,
                    },
                    ..renderer::Quad::default()
                },
                ground,
            );
        };
        let step = look::FIRST_RUN_DASH + look::FIRST_RUN_DASH_GAP;
        let line = look::EDGE_WIDTH;
        let mut x = bounds.x + look::BUTTON_RADIUS + look::FIRST_RUN_DASH;
        while x + look::FIRST_RUN_DASH_GAP < bounds.x + bounds.width - look::BUTTON_RADIUS {
            gap(x, bounds.y, look::FIRST_RUN_DASH_GAP, line);
            gap(
                x,
                bounds.y + bounds.height - line,
                look::FIRST_RUN_DASH_GAP,
                line,
            );
            x += step;
        }
        let mut y = bounds.y + look::BUTTON_RADIUS + look::FIRST_RUN_DASH;
        while y + look::FIRST_RUN_DASH_GAP < bounds.y + bounds.height - look::BUTTON_RADIUS {
            gap(bounds.x, y, line, look::FIRST_RUN_DASH_GAP);
            gap(
                bounds.x + bounds.width - line,
                y,
                line,
                look::FIRST_RUN_DASH_GAP,
            );
            y += step;
        }
    }
}

/// A place for legal words that are not written (rule FN9).
fn marked<'a>(paint: Paint, legal_words: &'static str) -> Element<'a, Press> {
    let ground = paint.colour(Role::Panel);
    let body = container(muted(paint, words_of(legal_words, look::TEXT)))
        .padding([look::FIRST_RUN_BOX_PAD, look::FIRST_RUN_BOX_SIDE])
        .width(Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(ground)),
            border: Border {
                radius: look::BUTTON_RADIUS.into(),
                ..Border::default()
            },
            ..container::Style::default()
        });
    plain(Stack::new().push(body).push(Element::new(Dashes { paint })))
}

fn heading<'a>(paint: Paint, screen: &Screen, step: Option<&'static str>) -> Element<'a, Press> {
    let mut body = column![].spacing(look::FIRST_RUN_HEADING_GAP);
    if let Some(step) = step {
        body = body.push(muted(paint, words_of(step, look::SMALL_TEXT)));
    }
    body = body.push(words_of(screen.heading(), look::HEADING).font(fonts::BOLD));
    ring(paint, screen.focus == Stop::Heading, body.width(Fill))
}

/// The heading of a part of step 1, the button to its full text, and the short text.
fn part<'a>(
    paint: Paint,
    screen: &Screen,
    name: &'static str,
    stop: Stop,
    short: &'static str,
) -> Element<'a, Press> {
    column![
        row![
            plain(words_of(name, look::SUBHEADING).font(fonts::BOLD)),
            Space::new().width(Fill),
            small(paint, screen, stop, words::SHOW_FULL),
        ]
        .align_y(Center),
        marked(paint, short),
    ]
    .spacing(look::FIRST_RUN_PART_GAP - RING)
    .into()
}

/// One of the search engines: the row of the settings, on one line, or, in a narrow window, with
/// the badge and "Details" under the sentence. Nothing may leave to a website from here, so the
/// details have no button to the policy.
fn engine<'a>(
    paint: Paint,
    screen: &Screen,
    at: usize,
    engine: &'static Engine,
    narrow: bool,
) -> Element<'a, Press> {
    let chosen = screen.engine == at;
    let row = engine_row(
        paint,
        engine,
        EngineRow {
            chosen,
            open: screen.open == Some(at),
            ring: screen.focus == Stop::Engines && chosen,
            ring_details: screen.focus == Stop::Details(at),
            ring_policy: false,
            stacked: narrow,
            choose: Press::Engine(at),
            details: Press::Stop(Stop::Details(at)),
            policy: None,
            ids: None,
        },
    );
    container(row)
        .id(engine_id(at))
        // On one line the room of the ring is enough, so that all engines are seen at once.
        .padding([
            if narrow {
                look::FIRST_RUN_BOX_PAD - RING
            } else {
                0.0
            },
            look::FIRST_RUN_BOX_SIDE - RING,
        ])
        .into()
}

/// "How we decide", and once it is pressed the three questions and what follows from them, as in
/// Settings.
fn how_we_decide<'a>(paint: Paint, screen: &Screen) -> Element<'a, Press> {
    let mut body = column![small(paint, screen, Stop::How, search_engines::HOW_HEADING)]
        .spacing(look::FIRST_RUN_PART_GAP);
    if screen.how {
        for line in search_engines::QUESTIONS
            .into_iter()
            .chain([search_engines::HOW_LEVELS, search_engines::HOW_SOURCE])
        {
            body = body.push(plain(words_of(line, look::SMALL_TEXT)));
        }
    }
    container(body).id(how_id()).into()
}

/// One of the two modes: a circle, filled when chosen, the name and what it does.
fn choice<'a>(paint: Paint, screen: &Screen, mode: Mode, https_only: bool) -> Element<'a, Press> {
    let chosen = screen.mode == Some(mode);
    let dot = container(Space::new())
        .width(look::FIRST_RUN_DOT)
        .height(look::FIRST_RUN_DOT)
        .style(move |_| container::Style {
            background: chosen.then(|| Background::Color(paint.colour(Role::Check))),
            border: Border {
                radius: (look::FIRST_RUN_DOT / 2.0).into(),
                ..Border::default()
            },
            ..container::Style::default()
        });
    let circle = container(dot)
        .center_x(look::RADIO_SIZE)
        .center_y(look::RADIO_SIZE)
        .style(move |_| container::Style {
            background: Some(Background::Color(paint.colour(Role::Field))),
            border: Border {
                color: paint.colour(Role::Outline),
                width: look::FIRST_RUN_RADIO_EDGE,
                radius: (look::RADIO_SIZE / 2.0).into(),
            },
            ..container::Style::default()
        });
    let mut says = column![
        words_of(mode.name(), look::TEXT).font(fonts::BOLD),
        muted(
            paint,
            words_of(first_run::description(mode, https_only), look::SMALL_TEXT)
        ),
    ]
    .spacing(look::LINE_GAP)
    .width(Fill);
    // On a line of its own, in the ordinary colour (rule FM4).
    if mode == Mode::PrivacyFirst {
        says = says.push(words_of(words::PF_WARNING, look::SMALL_TEXT));
    }
    let on = screen.mode.unwrap_or(Mode::UserFriendly) == mode;
    ring(
        paint,
        screen.focus == Stop::Modes && on,
        button(row![circle, says].spacing(look::FIRST_RUN_MODE_GAP))
            .width(Fill)
            .padding([
                look::FIRST_RUN_BOX_PAD - RING,
                look::FIRST_RUN_BOX_SIDE - RING,
            ])
            .style(paint.link())
            .on_press(Press::Mode(mode)),
    )
}

fn line<'a>(paint: Paint) -> Element<'a, Press> {
    container(Space::new())
        .width(Fill)
        .height(look::EDGE_WIDTH)
        .style(paint.rule())
        .into()
}

fn table<'a>(paint: Paint, https_only: bool) -> Element<'a, Press> {
    let cells = |values: [&'static str; 3], bold: bool| {
        row(values.map(|value| {
            let cell = words_of(value, look::SMALL_TEXT).width(Fill);
            if bold {
                cell.font(fonts::BOLD).into()
            } else {
                cell.into()
            }
        }))
        .spacing(look::FIRST_RUN_MODE_GAP)
    };
    let header = [
        words::COMPARE_SETTING,
        Mode::UserFriendly.name(),
        Mode::PrivacyFirst.name(),
    ];
    let mut body = column![cells(header, true)].spacing(look::FIRST_RUN_PART_GAP);
    for values in first_run::comparison(https_only) {
        body = body.push(line(paint)).push(cells(values, false));
    }
    body.into()
}

/// The screen in a window `width` wide.
pub fn view<'a>(paint: Paint, screen: &Screen, https_only: bool, width: f32) -> Element<'a, Press> {
    // Below the width of the column the row of an engine does not fit on one line.
    let narrow = width < look::PAGE_COLUMN;
    let mut body =
        column![heading(paint, screen, screen.step())].spacing(look::FIRST_RUN_GAP - RING);
    let buttons = match screen.view {
        View::Terms1 => {
            body = body
                .push(part(
                    paint,
                    screen,
                    words::PRIVACY_HEADING,
                    Stop::ShowPrivacy,
                    legal::PRIVACY_SHORT,
                ))
                .push(part(
                    paint,
                    screen,
                    words::TERMS_HEADING,
                    Stop::ShowTerms,
                    legal::TERMS_SHORT,
                ))
                // No ring stands over the third box, so its room is added here.
                .push(
                    container(marked(paint, legal::ACCEPT_MEANING))
                        .padding(Padding::ZERO.top(RING)),
                );
            row![
                large(paint, screen, Stop::Quit, words::QUIT),
                large(paint, screen, Stop::Accept, words::ACCEPT),
            ]
        },
        View::FullPrivacy | View::FullTerms => {
            let (id, full) = if screen.view == View::FullPrivacy {
                (legal::PRIVACY_ID, legal::PRIVACY_FULL)
            } else {
                (legal::TERMS_ID, legal::TERMS_FULL)
            };
            body = body
                .push(plain(muted(
                    paint,
                    words_of(format!("{}{id}", words::VERSION), look::SMALL_TEXT),
                )))
                .push(ring(
                    paint,
                    screen.focus == Stop::Region,
                    words_of(full, look::TEXT).width(Fill),
                ));
            row![large(paint, screen, Stop::Back, words::BACK)]
        },
        View::Protection => {
            let card = container(column![
                choice(paint, screen, Mode::UserFriendly, https_only),
                line(paint),
                choice(paint, screen, Mode::PrivacyFirst, https_only),
            ])
            .width(Fill)
            .style(paint.panel());
            body = body
                .push(plain(card))
                .push(small(paint, screen, Stop::Compare, words::COMPARE));
            row![
                large(paint, screen, Stop::Quit, words::QUIT),
                large(paint, screen, Stop::Back, words::BACK),
                large(paint, screen, Stop::Start, screen.start_words()),
            ]
        },
        View::Search => {
            let mut list = column![];
            for (at, one) in ENGINES.iter().enumerate() {
                if at > 0 {
                    list = list.push(line(paint));
                }
                list = list.push(engine(paint, screen, at, one, narrow));
            }
            body = body
                .push(plain(words_of(
                    format!("{} {}", first_run::default_note(), words::SEARCH_NOTE),
                    look::TEXT,
                )))
                .push(plain(words_of(
                    search_engines::SHORT_SOURCE,
                    look::SMALL_TEXT,
                )))
                .push(plain(container(list).width(Fill).style(paint.panel())))
                .push(how_we_decide(paint, screen));
            let start = large(paint, screen, Stop::Start, screen.start_words());
            if screen.due.legal {
                row![
                    large(paint, screen, Stop::Quit, words::QUIT),
                    large(paint, screen, Stop::Back, words::BACK),
                    start,
                ]
            } else {
                row![start]
            }
        },
        View::Comparison => {
            body = body.push(ring(
                paint,
                screen.focus == Stop::Region,
                table(paint, https_only),
            ));
            row![large(paint, screen, Stop::Back, words::BACK)]
        },
    };

    // The column is no wider than a page of the window's own (rule FL2), and in the middle.
    let column_width = look::PAGE_COLUMN + 2.0 * look::FIRST_RUN_SIDE;
    let side = look::FIRST_RUN_SIDE - RING;
    let content = container(
        container(body)
            .padding(Padding {
                top: look::FIRST_RUN_TOP - RING,
                right: side,
                bottom: look::FIRST_RUN_GAP - RING,
                left: side,
            })
            .max_width(column_width),
    )
    .center_x(Fill);
    let mut foot = column![].spacing(look::FIRST_RUN_PART_GAP - RING);
    if let Some(said) = &screen.line {
        foot = foot.push(plain(words_of(said.clone(), look::TEXT)));
    }
    foot = foot
        .push(container(buttons.spacing(look::FIRST_RUN_PART_GAP - 2.0 * RING)).align_right(Fill));
    let foot = container(
        container(foot)
            .padding(Padding {
                top: 0.0,
                right: side,
                bottom: look::FIRST_RUN_BOTTOM - RING,
                left: side,
            })
            .max_width(column_width),
    )
    .center_x(Fill);

    container(column![
        scrollable(content).id(scroll_id()).height(Fill).width(Fill),
        foot,
    ])
    .width(Fill)
    .height(Fill)
    .style(paint.ground())
    .into()
}

#[cfg(test)]
mod tests;
