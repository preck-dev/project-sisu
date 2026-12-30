// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The shadow of the shown tab, which only the graphics card draws (issue #2349).
//!
//! Iced's software renderer (`iced_tiny_skia` 0.14.1) draws a shadow without the clip of the
//! part it draws again, so that each new title of the tab laid the shadow over the whole tab
//! once more, until it was black. A style is not told which renderer draws it. So the face of
//! the tab stands in a [`Raised`], which is, and tells the style through a flag.

use std::cell::Cell;
use std::rc::Rc;

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, overlay, renderer};
use iced::widget::container;
use iced::{Element, Event, Length, Rectangle, Renderer, Shadow, Size, Theme, Vector};

use crate::drawing::{Drawer, Draws as _};

/// Whether the processor draws, as a [`Raised`] found when it was last drawn.
pub type OnProcessor = Rc<Cell<bool>>;

/// `style` as `drawer` can draw it: the processor draws no shadow.
pub fn drawn_by(mut style: container::Style, drawer: Drawer) -> container::Style {
    if drawer == Drawer::Processor {
        style.shadow = Shadow::default();
    }
    style
}

/// A widget that says which renderer draws it, before what is in it is drawn. It is otherwise
/// what is in it, with the same place in the tree of widgets.
pub struct Raised<'a, Message> {
    content: Element<'a, Message>,
    on_processor: OnProcessor,
}

impl<'a, Message> Raised<'a, Message> {
    pub fn new(content: impl Into<Element<'a, Message>>, on_processor: OnProcessor) -> Self {
        Raised {
            content: content.into(),
            on_processor,
        }
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Raised<'_, Message> {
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
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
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
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.on_processor
            .set(renderer.drawer() == Drawer::Processor);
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
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_processor_draws_no_shadow() {
        let raised = container::Style {
            shadow: Shadow {
                blur_radius: 3.0,
                ..Shadow::default()
            },
            ..container::Style::default()
        };
        assert_eq!(drawn_by(raised, Drawer::Card).shadow, raised.shadow);
        assert_eq!(
            drawn_by(raised, Drawer::Processor).shadow,
            Shadow::default()
        );
    }
}
