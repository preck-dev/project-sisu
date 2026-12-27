// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Round the whole window in a run of `--check-smooth` (issue #1220): it notes when the window
//! draws something that it has not drawn before.
//!
//! Iced draws the widgets, tells the subscriptions of the redraw and then puts the picture on
//! the screen. So the message that the window makes of that redraw comes after the picture is
//! there, and the time between is the time of the window's drawing. Such a message makes Iced
//! draw once more, so only one picture in four is timed (`SAMPLE`).

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use iced::advanced::renderer::Style;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Layout, Shell, Widget, clipboard, layout, mouse, overlay};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector};

/// Set while a timed picture is being drawn: the redraw's event is then made a message.
pub static SAMPLE: AtomicBool = AtomicBool::new(false);

/// What the window has drawn and the run has not yet taken.
#[derive(Debug, Default)]
pub struct Drawn {
    /// The window's content has changed this many times.
    pub changes: u64,
    /// The number of changes in the last picture.
    last: u64,
    count: u64,
    /// When each new picture was drawn.
    pub pictures: Vec<Instant>,
    /// When the picture that is being timed began to be drawn.
    pub timed: Option<Instant>,
}

impl Drawn {
    fn draw(&mut self, now: Instant) {
        if self.changes == self.last || crate::pace::would_leave_out() {
            return;
        }
        self.last = self.changes;
        self.pictures.push(now);
        if self.count.is_multiple_of(4) {
            self.timed = Some(now);
            SAMPLE.store(true, Ordering::SeqCst);
        }
        self.count += 1;
    }
}

/// `content`, with what it draws noted in `drawn`.
pub fn probed<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    drawn: &'a RefCell<Drawn>,
) -> Element<'a, M> {
    Element::new(Probed {
        content: content.into(),
        drawn,
    })
}

/// Everything but the note is the content's own, as in `repaint.rs`.
struct Probed<'a, M> {
    content: Element<'a, M>,
    drawn: &'a RefCell<Drawn>,
}

impl<M> Widget<M, Theme, Renderer> for Probed<'_, M> {
    fn tag(&self) -> tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn clipboard::Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.drawn.borrow_mut().draw(Instant::now());
        self.content
            .as_widget()
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_changed_window_is_a_picture_and_one_in_four_is_timed() {
        let mut drawn = Drawn::default();
        let mut timed = Vec::new();
        for picture in 0..9 {
            drawn.changes += 1;
            drawn.draw(Instant::now());
            timed.extend(drawn.timed.take().map(|_| picture));
            // Drawn again as it was.
            drawn.draw(Instant::now());
        }
        assert_eq!(drawn.pictures.len(), 9);
        assert_eq!(timed, [0, 4, 8]);
        assert!(drawn.timed.is_none());
    }
}
