// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How the page of ours for a load that failed, the two warnings, and the line under the toolbar
//! are drawn, in Iced (sections 4 to 7 of `docs/design/ux/broken-site.md`). What is on them, and
//! what each button does, is in `notice.rs`; the words are in `strings/broken.rs`.
//!
//! Nothing here fetches anything: a page of ours has text, buttons and icons of the window's own,
//! no picture of a site and no font but the one the window has. Iced's buttons cannot take the
//! keyboard (`docs/shell.md`), so the window keeps it itself (`app.rs`), and these functions only
//! draw a ring round the button that has it, as `start_view.rs` does. The line begins with an
//! information mark, which carries no meaning; it has no colour that carries meaning and no
//! animation: it appears and goes in one step (NM3).

use iced::advanced::widget;
use iced::widget::{Container, button, column, container, row, text, text_input};
use iced::{Element, Fill, Padding};

use crate::access::{Part, State};
use crate::animate::Running;
use crate::icons::{Icon, Picture};
use crate::notice::{Action, Row, Screen, Which};
use crate::paint::Paint;
use crate::{fonts, look};

const LINE_ID: &str = "line";
const OURS_ID: &str = "ours";

fn line_button_id(index: usize) -> widget::Id {
    widget::Id::from(format!("line-button-{index}"))
}

/// The field for the proxy's password, which is Iced's own.
pub fn password_id() -> widget::Id {
    widget::Id::new("proxy-password")
}

fn ours_button_id(index: usize) -> widget::Id {
    widget::Id::from(format!("ours-button-{index}"))
}

/// The parts of the line and of the page of ours whose place the accessibility tree reports,
/// each with the id it has in Iced.
pub fn wanted(state: &State) -> Vec<(widget::Id, Part)> {
    let mut parts = Vec::new();
    if let Some(row) = &state.line {
        parts.push((widget::Id::new(LINE_ID), Part::Line));
        for index in 0..row.buttons.len() {
            parts.push((line_button_id(index), Part::LineButton(index)));
        }
    }
    if let Some(screen) = &state.ours {
        parts.push((widget::Id::new(OURS_ID), Part::Ours));
        for index in 0..screen.buttons.len() {
            parts.push((ours_button_id(index), Part::OursButton(index)));
        }
    }
    parts
}

/// A control that can have the keyboard: the ring is always there, transparent when the control
/// does not have the keyboard, so that nothing moves when it does (as `app.rs` and `start_view.rs`
/// draw it).
fn ringed<'a, M: 'a>(
    paint: Paint,
    body: impl Into<Element<'a, M>>,
    focused: bool,
) -> Element<'a, M> {
    container(body)
        .padding(look::RING_WIDTH + look::RING_GAP)
        .style(paint.ring(focused))
        .into()
}

/// The picture above the heading: the trouble of a failed load, or the triangle of a warning.
/// It says nothing that the heading does not, so it has no name of its own.
fn heading_icon(which: Which) -> Icon {
    match which {
        Which::Failure(_) | Which::Proxy | Which::NoPrivateSession | Which::NoProcess => {
            Icon::Failed
        },
        Which::Certificate | Which::Ask | Which::NoLockdown => Icon::NotSecure,
    }
}

/// The picture in front of a button's words: only "Try again" has one, that of Reload.
fn action_icon(action: &Action) -> Option<Icon> {
    matches!(action, Action::TryAgain).then_some(Icon::Reload)
}

/// Whether a sentence is drawn in the quieter colour: "what to try" on a page for a failed
/// load (NP2). Every line of a warning is read in full strength.
fn is_quiet(which: Which, index: usize, count: usize) -> bool {
    matches!(which, Which::Failure(_)) && index > 0 && index + 1 == count
}

/// Text and pictures stand where the faces of the buttons do, inside the room for their ring.
fn aligned<'a, M: 'a>(body: impl Into<Element<'a, M>>) -> Container<'a, M> {
    container(body).padding(Padding::ZERO.horizontal(look::RING_WIDTH + look::RING_GAP))
}

/// The page of ours, in a column in the middle: a picture, the heading, the sentences, the
/// buttons, and what stands under them while "Details" or "More" is open (NP2, NP5, NC3).
/// `focus` is the button that has the keyboard, if one does; `press` makes the message of a
/// press of the button with that number.
pub fn page<M: Clone + 'static>(
    paint: Paint,
    screen: &Screen,
    focus: Option<usize>,
    scale: f32,
    press: fn(usize) -> M,
    password: &str,
    typed: fn(String) -> M,
) -> Element<'static, M> {
    let picture = container(Picture::new(
        heading_icon(screen.which),
        look::FAILED_ICON,
        scale,
    ))
    .style(paint.quiet(true));
    let heading = text(screen.heading.clone())
        .size(look::HEADING)
        .font(fonts::BOLD);
    let mut sentences = column![].spacing(look::FAILED_LINE_GAP);
    for (index, sentence) in screen.sentences.iter().enumerate() {
        let quiet = is_quiet(screen.which, index, screen.sentences.len());
        sentences = sentences
            .push(container(text(sentence.clone()).size(look::TEXT)).style(paint.quiet(quiet)));
    }
    let mut body = column![
        aligned(picture),
        aligned(heading).padding(
            Padding::ZERO
                .horizontal(look::RING_WIDTH + look::RING_GAP)
                .top(look::FAILED_HEADING_TOP)
                .bottom(look::FAILED_HEADING_BOTTOM)
        ),
        aligned(sentences),
    ];
    if !screen.buttons.is_empty() {
        let buttons = row(screen.buttons.iter().enumerate().map(|(index, action)| {
            if *action == Action::PasswordField {
                return ringed(
                    paint,
                    container(
                        text_input(&action.words(), password)
                            .id(password_id())
                            .secure(true)
                            .on_input(typed)
                            .size(look::TEXT)
                            .padding(look::GAP)
                            .width(look::FAILED_COLUMN / 2.0)
                            .style(paint.field()),
                    )
                    .id(ours_button_id(index)),
                    focus == Some(index),
                );
            }
            let mut face = row![].spacing(look::GAP).align_y(iced::Center);
            if let Some(icon) = action_icon(action) {
                face = face.push(Picture::new(icon, look::FAILED_BUTTON_ICON, scale));
            }
            face = face.push(text(action.words()).size(look::TEXT));
            ringed(
                paint,
                container(crate::animate::button(
                    paint,
                    button(face)
                        .height(look::TARGET)
                        .padding([look::BUTTON_PADDING, look::BUTTON_SIDE])
                        .on_press(press(index)),
                    paint.button(),
                    true,
                ))
                .id(ours_button_id(index)),
                focus == Some(index),
            )
        }))
        .wrap();
        // The ring's room is part of the space above the buttons.
        let above = look::FAILED_BEFORE_BUTTONS - look::RING_WIDTH - look::RING_GAP;
        body = body.push(container(buttons).padding(Padding::ZERO.top(above)));
    }
    if !screen.under.is_empty() {
        // What stands under the buttons is indented, and is plain text.
        let mut under = column![].spacing(look::GAP);
        for words in &screen.under {
            under = under.push(text(words.clone()).size(look::TEXT));
        }
        let inside = Padding::ZERO.top(look::GAP).horizontal(look::GAP * 2.0);
        body = body.push(container(under).padding(inside));
    }
    container(
        container(body)
            .max_width(look::FAILED_COLUMN + 2.0 * (look::RING_WIDTH + look::RING_GAP))
            .width(Fill)
            .id(widget::Id::new(OURS_ID)),
    )
    .padding(
        Padding::ZERO
            .horizontal(look::PAGE_PADDING)
            .top(look::FAILED_TOP),
    )
    .center_x(Fill)
    .height(Fill)
    .into()
}

/// The line that moves along the lower edge of the toolbar while a page loads (section 8.1, NG1
/// and NG2): a thin bar of one colour, as long as `loading::BAR` of the toolbar's width, that
/// shows that something is happening and not how much is left. With less motion it stands still.
/// It is drawn over the toolbar's lower edge and takes no room, so nothing moves when it comes
/// and goes.
pub fn loading_bar<'a, M: 'a>(paint: Paint) -> Element<'a, M> {
    Running::new(paint, look::RING_WIDTH).into()
}

/// The line under the toolbar: its sentence, and its buttons at the right, in a row of their
/// own (NM3). The sentence wraps rather than being cut. After "Copy the address" the line also
/// says "Copied." (NM9). With `stacked`, for a narrow window, the buttons stand under the
/// sentence, so that the sentence is not squeezed to nothing.
pub fn line<M: Clone + 'static>(
    paint: Paint,
    shown: &Row,
    focus: Option<usize>,
    press: fn(usize) -> M,
    stacked: bool,
    scale: f32,
) -> Element<'static, M> {
    // The information mark stands where the controls' faces begin, and says nothing of its own.
    let mark = container(Picture::new(Icon::About, look::ICON_LINE, scale))
        .padding(Padding::ZERO.left(look::RING_WIDTH + look::RING_GAP))
        .style(paint.quiet(true));
    let sentence = row![
        mark,
        text(shown.sentence.clone()).size(look::TEXT).width(Fill)
    ]
    .spacing(look::GAP + look::RING_WIDTH + look::RING_GAP)
    .align_y(iced::Center)
    .width(Fill);
    let mut items = row![].spacing(look::BAR_GAP).align_y(iced::Center);
    if let Some(copied) = shown.status() {
        items = items.push(text(copied).size(look::TEXT));
    }
    for (index, shown_button) in shown.buttons.iter().enumerate() {
        items = items.push(ringed(
            paint,
            container(crate::animate::button(
                paint,
                button(text(shown_button.words()).size(look::TEXT))
                    .height(look::TARGET)
                    .padding([look::BUTTON_PADDING, look::BUTTON_SIDE])
                    .on_press(press(index)),
                paint.button(),
                true,
            ))
            .id(line_button_id(index)),
            focus == Some(index),
        ));
    }
    let items: Element<'static, M> = if stacked {
        // The buttons go on to another line where they do not fit beside each other.
        column![sentence, items.wrap()].spacing(look::GAP).into()
    } else {
        row![sentence, items]
            .spacing(look::BAR_GAP)
            .align_y(iced::Center)
            .into()
    };
    container(items)
        .padding(Padding {
            top: look::BAR_BLOCK,
            right: look::BAR_RIGHT,
            bottom: look::BAR_BLOCK,
            left: look::BAR_LEFT,
        })
        .width(Fill)
        .style(paint.line_band())
        .id(widget::Id::new(LINE_ID))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broken::failure::Kind;

    #[test]
    fn a_failed_load_and_a_warning_have_their_own_pictures() {
        for kind in Kind::ALL {
            assert_eq!(heading_icon(Which::Failure(kind)), Icon::Failed);
        }
        assert_eq!(heading_icon(Which::Proxy), Icon::Failed);
        assert_eq!(heading_icon(Which::NoPrivateSession), Icon::Failed);
        assert_eq!(heading_icon(Which::Certificate), Icon::NotSecure);
        assert_eq!(heading_icon(Which::Ask), Icon::NotSecure);
        assert_eq!(heading_icon(Which::NoLockdown), Icon::NotSecure);
    }

    #[test]
    fn only_try_again_has_a_picture() {
        assert_eq!(action_icon(&Action::TryAgain), Some(Icon::Reload));
        for action in [
            Action::GoBack,
            Action::Details,
            Action::More,
            Action::Report,
        ] {
            assert_eq!(action_icon(&action), None);
        }
    }

    #[test]
    fn only_what_to_try_on_a_failed_load_is_quiet() {
        let page = Which::Failure(Kind::Unknown);
        assert!(!is_quiet(page, 0, 2));
        assert!(is_quiet(page, 1, 2));
        assert!(!is_quiet(page, 0, 1));
        assert!(!is_quiet(Which::Certificate, 1, 2));
        assert!(!is_quiet(Which::Ask, 1, 2));
    }
}
