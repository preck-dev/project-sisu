// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the pages of a list share (issue #549; sketch 8 of `docs/design/ux/main-window.md`): the
//! search field, the head of the page, cards of rows, the buttons of a row and its menu, and the
//! bar at the bottom that offers "Undo". Sizes and colours are the palette's (`look.rs`).

use iced::advanced::text::{self as core_text, Paragraph as _, Renderer as _};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Layout, Widget, layout, mouse, renderer};
use iced::widget::{Space, button, center, column, container, row, scrollable, text};
use iced::{Element, Fill, Font, Length, Padding, Rectangle, Renderer, Size, Theme};

use crate::icons::{Icon, Picture};
use crate::paint::Paint;
use crate::repaint::repainted;
use crate::{ellipsis, fonts, look, settings_view, sidebar_view, tap};

/// What of the window a page of a list needs to draw itself.
pub struct Around<M> {
    /// Whether the window is too narrow for two columns.
    pub narrow: bool,
    /// Physical pixels to a logical one.
    pub scale: f32,
    /// What a press outside the open menu of a row sends.
    pub close: M,
}

/// One line of words that ends in "…" where there is no room for the whole of it. Iced 0.14
/// cannot do that itself: the words are measured and cut when the room is known.
pub fn line<'a, M: 'a>(words: String, size: f32, font: Font) -> Element<'a, M> {
    Element::new(Line { words, size, font })
}

/// How wide the whole of a [`line()`] is.
pub(crate) fn width_of(words: &str, size: f32, font: Font) -> f32 {
    Line {
        words: String::new(),
        size,
        font,
    }
    .width_of(words)
}

struct Line {
    words: String,
    size: f32,
    font: Font,
}

/// What is drawn, and for which words and room it was made.
#[derive(Default)]
struct Shown {
    words: String,
    room: f32,
    text: String,
}

impl Line {
    /// The words as they are measured and drawn, in `bounds`.
    fn text<C>(&self, content: C, bounds: Size) -> core_text::Text<C, Font> {
        core_text::Text {
            content,
            bounds,
            size: self.size.into(),
            line_height: core_text::LineHeight::default(),
            font: self.font,
            align_x: core_text::Alignment::Default,
            align_y: iced::alignment::Vertical::Top,
            shaping: core_text::Shaping::default(),
            wrapping: core_text::Wrapping::None,
        }
    }

    fn width_of(&self, words: &str) -> f32 {
        <Renderer as core_text::Renderer>::Paragraph::with_text(self.text(words, Size::INFINITE))
            .min_width()
    }
}

impl<M> Widget<M, Theme, Renderer> for Line {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Shown>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Shown::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let room = limits.max().width;
        let shown = tree.state.downcast_mut::<Shown>();
        // Measured again only when the words or the room are others.
        if shown.words != self.words || shown.room != room {
            shown.text = ellipsis::cut(&self.words, room, |words| self.width_of(words))
                .unwrap_or_else(|| self.words.clone());
            shown.words.clone_from(&self.words);
            shown.room = room;
        }
        let height = core_text::LineHeight::default().to_absolute(self.size.into());
        layout::Node::new(limits.resolve(Length::Fill, Length::Shrink, Size::new(0.0, height.0)))
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.text(
            None,
            layout.bounds(),
            &tree.state.downcast_ref::<Shown>().text,
        );
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        let words = tree.state.downcast_ref::<Shown>().text.clone();
        renderer.fill_text(
            self.text(words, bounds.size()),
            bounds.position(),
            style.text_color,
            clip,
        );
    }
}

/// The parts of a page of a list.
pub struct Parts<'a, M> {
    pub search: Option<Element<'a, M>>,
    pub title: Option<Element<'a, M>>,
    pub sentence: Option<Element<'a, M>>,
    /// The buttons of the head.
    pub buttons: Vec<Element<'a, M>>,
    /// What stands under the head.
    pub body: Vec<Element<'a, M>>,
    /// What was just done, and the button that takes it back.
    pub said: Option<Element<'a, M>>,
    pub undo: Option<Element<'a, M>>,
}

impl<M> Default for Parts<'_, M> {
    fn default() -> Self {
        Parts {
            search: None,
            title: None,
            sentence: None,
            buttons: Vec::new(),
            body: Vec::new(),
            said: None,
            undo: None,
        }
    }
}

/// The page: the search field, the head, and what is under it. It scrolls as one, with the rows
/// of the sidebar over it in a narrow window (`rows`); the bar stands still under it.
pub fn frame<'a, M: Clone + 'static>(
    paint: Paint,
    id: &'static str,
    parts: Parts<'a, M>,
    rows: Option<Element<'a, M>>,
    narrow: bool,
) -> Element<'a, M> {
    let mut content = column![].width(Fill);
    if let Some(search) = parts.search {
        content = content.push(container(search).padding(Padding {
            bottom: look::LIST_SEARCH_BOTTOM,
            ..Padding::ZERO
        }));
    }
    let title = parts.title.unwrap_or_else(|| Space::new().into());
    let sentence = parts.sentence.unwrap_or_else(|| Space::new().into());
    content = content.push(
        container(head(title, sentence, parts.buttons, narrow)).padding(Padding {
            bottom: look::LIST_HEAD_BOTTOM,
            ..Padding::ZERO
        }),
    );
    content = content.extend(parts.body);
    let side = if narrow {
        look::SIDE_NARROW_EDGE
    } else {
        look::LIST_SIDE
    };
    let content = container(content)
        .padding([look::LIST_TOP, side])
        .max_width(look::PAGE_COLUMN * 1.5);
    let said = parts.said.map(|said| {
        container(bar(paint, said, parts.undo))
            .padding([look::GAP, side])
            .max_width(look::PAGE_COLUMN * 1.5)
    });
    let scrolling: Element<'a, M> = match rows {
        Some(rows) => sidebar_view::narrow_page(id, rows, content),
        None => repainted(
            scrollable(tap::area(content, None))
                .id(id)
                .width(Fill)
                .height(Fill),
        ),
    };
    let mut page = column![scrolling].width(Fill).height(Fill);
    page = page.extend(said.map(Element::from));
    page.into()
}

/// The search field over the head, with its ring. The words of its name stand in it while it is
/// empty and has not got the keyboard.
pub fn search<'a, M: Clone + 'static>(
    paint: Paint,
    name: &str,
    value: &str,
    keyboard: bool,
    scale: f32,
    press: M,
) -> Element<'a, M> {
    let shown = if value.is_empty() && !keyboard {
        name
    } else {
        value
    };
    let caret = if keyboard { "|" } else { "" };
    let field = settings_view::search_field(paint, format!("{shown}{caret}"), scale, press);
    // A text field keeps its ring after a press too (issue #730).
    container(field)
        .padding(look::RING_WIDTH)
        .style(paint.field_ring(keyboard))
        .into()
}

/// The title of the page and the sentence under it, with the page's buttons at the right, or
/// under them in a narrow window.
pub fn head<'a, M: 'a>(
    title: impl Into<Element<'a, M>>,
    sentence: impl Into<Element<'a, M>>,
    buttons: Vec<Element<'a, M>>,
    narrow: bool,
) -> Element<'a, M> {
    let words = column![title.into(), sentence.into()]
        .spacing(look::LINE_GAP)
        .width(Fill);
    let buttons = row(buttons).spacing(look::LINE_GAP).wrap();
    if narrow {
        column![words, buttons].spacing(look::GAP).into()
    } else {
        row![words, container(buttons)]
            .spacing(look::LIST_ROW_GAP)
            .align_y(iced::Bottom)
            .into()
    }
}

/// A button with a picture and words, as the head of a page has them.
pub fn button_with<'a, M: Clone + 'a>(
    paint: Paint,
    icon: Icon,
    words: String,
    scale: f32,
    keyboard: bool,
    press: M,
) -> Element<'a, M> {
    let face = row![
        Picture::new(icon, look::ICON_FIELD, scale),
        text(words).size(look::TEXT)
    ]
    .spacing(look::SIDE_NARROW_GAP)
    .align_y(iced::Center);
    let face = crate::animate::button(
        paint,
        button(container(face).center_y(Fill))
            .height(look::LIST_BUTTON)
            .padding([0.0, look::BUTTON_SIDE])
            .on_press(press),
        paint.button(),
        true,
    );
    sidebar_view::ringed(paint, face, keyboard)
}

/// A button of a row that is a picture alone. Its name is in the tree.
pub fn icon_button<'a, M: Clone + 'a>(
    paint: Paint,
    icon: Icon,
    scale: f32,
    keyboard: bool,
    press: M,
) -> Element<'a, M> {
    icon_button_sized(paint, icon, look::LIST_BUTTON_ICON, scale, keyboard, press)
}

/// The same with a picture of another size.
pub fn icon_button_sized<'a, M: Clone + 'a>(
    paint: Paint,
    icon: Icon,
    size: f32,
    scale: f32,
    keyboard: bool,
    press: M,
) -> Element<'a, M> {
    let picture = container(Picture::new(icon, size, scale)).style(paint.quiet(true));
    let face = crate::animate::button(
        paint,
        button(center(picture))
            .width(look::LIST_BUTTON)
            .height(look::LIST_BUTTON)
            .padding(0)
            .on_press(press),
        paint.tool_button(look::BUTTON_RADIUS),
        true,
    );
    sidebar_view::ringed(paint, face, keyboard)
}

/// The square with a picture at the start of a row.
pub fn tile<'a, M: 'a>(paint: Paint, icon: Icon, scale: f32) -> Element<'a, M> {
    container(Picture::new(icon, look::LIST_TILE_ICON, scale))
        .center_x(look::LIST_TILE)
        .center_y(look::LIST_TILE)
        .style(paint.tile())
        .into()
}

/// A card of rows, with a line between two rows.
pub fn card<'a, M: 'a>(paint: Paint, rows: Vec<Element<'a, M>>) -> Element<'a, M> {
    let mut card = column![];
    for (number, line) in rows.into_iter().enumerate() {
        if number > 0 {
            card = card.push(
                container(Space::new())
                    .width(Fill)
                    .height(look::EDGE_WIDTH)
                    .style(paint.rule()),
            );
        }
        card = card.push(line);
    }
    // The room of the line, so that the lines between the rows do not cover it.
    container(card)
        .padding(look::EDGE_WIDTH)
        .width(Fill)
        .style(paint.panel())
        .into()
}

/// One entry of the menu of a row, with a picture before its words or without one.
pub fn menu_entry<'a, M: Clone + 'a>(
    paint: Paint,
    icon: Option<Icon>,
    words: String,
    scale: f32,
    keyboard: bool,
    press: M,
) -> Element<'a, M> {
    let mut face = row![].spacing(look::LIST_MENU_GAP).align_y(iced::Center);
    if let Some(icon) = icon {
        let picture = Picture::new(icon, look::MENU_ICON, scale);
        face = face.push(container(picture).style(paint.quiet(true)));
    }
    let face = face.push(text(words).size(look::TEXT));
    crate::animate::button(
        paint,
        button(container(face).center_y(Fill))
            .width(Fill)
            .height(look::MENU_ROW)
            .padding([0.0, look::MENU_ROW_SIDE])
            .on_press(press),
        paint.menu_row(keyboard),
        true,
    )
}

/// The menu of a row, round its entries.
pub fn menu<'a, M: 'a>(paint: Paint, entries: Vec<Element<'a, M>>) -> Element<'a, M> {
    container(column(entries))
        .padding(look::MENU_PADDING)
        .width(look::LIST_MENU_WIDTH)
        .style(paint.menu())
        .into()
}

/// The bar at the bottom of a page that says what was just done, with "Undo" where it can be
/// taken back.
pub fn bar<'a, M: 'a>(
    paint: Paint,
    words: impl Into<Element<'a, M>>,
    undo: Option<Element<'a, M>>,
) -> Element<'a, M> {
    let mut line = row![container(words).width(Fill)]
        .spacing(look::LIST_ROW_GAP)
        .align_y(iced::Center);
    line = line.extend(undo);
    container(line)
        .padding([look::LIST_BAR_PAD, look::LIST_ROW_GAP])
        .width(Fill)
        .style(paint.bar())
        .into()
}

/// "Undo" on that bar.
pub fn undo<'a, M: Clone + 'a>(
    paint: Paint,
    words: String,
    keyboard: bool,
    press: M,
) -> Element<'a, M> {
    let face = crate::animate::button(
        paint,
        button(container(text(words).size(look::TEXT).font(fonts::BOLD)).center_y(Fill))
            .height(look::LIST_BUTTON)
            .padding([0.0, look::BUTTON_SIDE])
            .on_press(press),
        paint.bar_button(),
        true,
    );
    container(face)
        .padding(look::RING_WIDTH)
        .style(paint.bar_ring(keyboard))
        .into()
}

#[cfg(test)]
mod tests {
    use iced::Pixels;
    use iced::advanced::layout::Limits;
    use iced::advanced::widget::Id;

    use super::*;

    struct Words(String);

    impl Operation for Words {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }

        fn text(&mut self, _id: Option<&Id>, _bounds: Rectangle, text: &str) {
            self.0.push_str(text);
        }
    }

    #[test]
    fn a_line_ends_in_the_mark_where_there_is_no_room_and_is_whole_again_with_it() {
        let whole = "A title that is far too long for a narrow window to hold on one line";
        let mut element: Element<'_, ()> = line(whole.to_owned(), look::TEXT, fonts::BOLD);
        let mut tree = Tree::new(&element);
        let renderer = crate::drawing::processor_renderer(Font::DEFAULT, Pixels(look::TEXT));
        let mut shown = |room: f32| {
            let limits = Limits::new(Size::ZERO, Size::new(room, 100.0));
            let node = element
                .as_widget_mut()
                .layout(&mut tree, &renderer, &limits);
            assert!(node.size().width <= room);
            let mut words = Words(String::new());
            element
                .as_widget_mut()
                .operate(&mut tree, Layout::new(&node), &renderer, &mut words);
            words.0
        };
        assert_eq!(shown(2000.0), whole);
        let cut = shown(120.0);
        assert!(cut.ends_with('…') && cut.len() < whole.len(), "{cut}");
        assert!(whole.starts_with(cut.trim_end_matches('…')), "{cut}");
        assert_eq!(shown(2000.0), whole);
    }
}
