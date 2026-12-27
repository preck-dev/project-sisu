// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A stack with places that may be empty, and an empty place costs the software renderer
//! nothing (issue #1569).
//!
//! What a widget knows is kept by its place, so what comes and goes over the page has a place
//! also while nothing stands in it. Iced's `Stack` gives every child a layer of its own, as large
//! as the stack, and Iced's software renderer (0.14) makes a new clip mask of the whole window
//! for each layer and each changed area, with nothing to draw in it or not. Twelve empty places
//! cost a third of the time of a picture. Here an empty place has a layer of no size: the
//! renderer passes over it, and the layers after it keep their numbers, by which the renderer
//! compares two pictures.
//!
//! Everything else is as in Iced's `Stack`.

use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay};
use iced::widget::Space;
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector};

/// `under`, and over it what stands in each place, from the lowest.
pub(super) struct Places<'a, M> {
    children: Vec<Element<'a, M>>,
    /// Whether something stands in the place of each child.
    taken: Vec<bool>,
}

impl<'a, M: 'a> Places<'a, M> {
    pub(super) fn new(
        under: impl Into<Element<'a, M>>,
        places: impl IntoIterator<Item = Option<Element<'a, M>>>,
    ) -> Self {
        let mut children = vec![under.into()];
        let mut taken = vec![true];
        for place in places {
            taken.push(place.is_some());
            children.push(place.unwrap_or_else(|| Space::new().into()));
        }
        Places { children, taken }
    }
}

impl<M> Widget<M, Theme, Renderer> for Places<'_, M> {
    fn children(&self) -> Vec<Tree> {
        self.children.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.children);
    }

    fn size(&self) -> Size<Length> {
        let under = self.children[0].as_widget().size_hint();
        Size::new(
            Length::Shrink.enclose(under.width),
            Length::Shrink.enclose(under.height),
        )
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let Size { width, height } = self.size();
        let limits = limits.width(width).height(height);
        let under =
            self.children[0]
                .as_widget_mut()
                .layout(&mut tree.children[0], renderer, &limits);
        let size = limits.resolve(width, height, under.size());
        let limits = layout::Limits::new(Size::ZERO, size);
        let mut nodes = vec![under];
        for (child, tree) in self.children.iter_mut().zip(&mut tree.children).skip(1) {
            nodes.push(child.as_widget_mut().layout(tree, renderer, &limits));
        }
        layout::Node::with_children(size, nodes)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            for ((child, tree), layout) in self
                .children
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
            {
                child
                    .as_widget_mut()
                    .operate(tree, layout, renderer, operation);
            }
        });
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        mut cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        let is_over = cursor.is_over(layout.bounds());
        let end = self.children.len() - 1;
        for (i, ((child, tree), layout)) in self
            .children
            .iter_mut()
            .rev()
            .zip(tree.children.iter_mut().rev())
            .zip(layout.children().rev())
            .enumerate()
        {
            child.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
            if shell.is_event_captured() {
                return;
            }
            if i < end &&
                is_over &&
                !cursor.is_levitating() &&
                child
                    .as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer) !=
                    mouse::Interaction::None
            {
                cursor = cursor.levitate();
            }
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.children
            .iter()
            .rev()
            .zip(tree.children.iter().rev())
            .zip(layout.children().rev())
            .map(|((child, tree), layout)| {
                child
                    .as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer)
            })
            .find(|&interaction| interaction != mouse::Interaction::None)
            .unwrap_or_default()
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
        if layout.bounds().intersection(viewport).is_none() {
            return;
        }
        // What is below the highest child under the pointer does not have the pointer.
        let under_the_pointer = if cursor.is_over(layout.bounds()) {
            self.children
                .iter()
                .zip(&tree.children)
                .zip(layout.children())
                .rposition(|((child, tree), layout)| {
                    child
                        .as_widget()
                        .mouse_interaction(tree, layout, cursor, viewport, renderer) !=
                        mouse::Interaction::None
                })
                .unwrap_or_default()
        } else {
            0
        };
        for (i, ((child, tree), layout)) in self
            .children
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .enumerate()
        {
            let cursor = if i < under_the_pointer {
                mouse::Cursor::Unavailable
            } else {
                cursor
            };
            let draw = |renderer: &mut Renderer| {
                child
                    .as_widget()
                    .draw(tree, renderer, theme, style, layout, cursor, viewport);
            };
            if i == 0 {
                draw(renderer);
            } else if self.taken[i] {
                renderer.with_layer(*viewport, draw);
            } else {
                renderer.with_layer(Rectangle::new(viewport.position(), Size::ZERO), |_| {});
            }
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, Renderer>> {
        overlay::from_children(
            &mut self.children,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, M: 'a> From<Places<'a, M>> for Element<'a, M> {
    fn from(places: Places<'a, M>) -> Self {
        Element::new(places)
    }
}
