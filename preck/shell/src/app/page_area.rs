// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Where things stand below the toolbar's line. A page of the web goes to the edges of the window
//! (issue #827), and so do the line under the toolbar and the find bar (issue #552). The window's
//! own pages and what hangs over the page keep their room from the edges. The ring of the page is
//! drawn over it.

use iced::widget::{Column, Container, Space, Stack, column, container};
use iced::{Element, Fill, Padding};

use crate::look;
use crate::paint::Paint;
use crate::start_page::StartPage;
use crate::tab::Content;

/// The room that the window's own pages, and what hangs over the page, keep from the edges of
/// the page area.
pub(super) const PAGE_INSET: f32 = look::GAP + look::RING_WIDTH + look::RING_GAP;

/// That room, on all four sides.
pub(super) fn inset() -> Padding {
    Padding::new(PAGE_INSET)
}

/// The room that what fills the page area keeps: none for a page of the web and for the new
/// tab page, whose background goes to the edges, and `inset` for the other pages of the
/// window's own, `ours` (a load that failed) among them.
pub(super) fn room(content: Content, ours: bool, inset: Padding) -> Padding {
    if content == Content::Start(StartPage::NewTab) || content == Content::Web && !ours {
        Padding::ZERO
    } else {
        inset
    }
}

/// How far in from the page area's inset what hangs from the site button begins, so that its
/// left edge is under the button (rules SP1 and PQ5): at the address field's left edge, and
/// further left where a panel of this `width` would not fit in the window.
pub(super) fn under_the_button(window_width: f32, width: f32) -> f32 {
    let edge = PAGE_INSET + look::GAP;
    look::ADDRESS_FIELD_LEFT
        .min(window_width - edge - width)
        .max(edge) -
        PAGE_INSET
}

/// What hangs over the page (a panel, a card, a message), in from the edges by `inset`.
pub(super) fn hung<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    inset: Padding,
) -> Element<'a, Message> {
    container(content)
        .padding(inset)
        .width(Fill)
        .height(Fill)
        .into()
}

/// The page area with what fills it and, over that, the ring that says the keyboard is on the
/// page. The ring takes no room, so the page does not move when it comes or goes. What hangs
/// over the page is pushed on what this returns.
pub(super) fn page_area<'a, Message: 'a>(
    paint: Paint,
    content: Element<'a, Message>,
    room: Padding,
    focused: bool,
) -> Stack<'a, Message> {
    let line =
        container(Space::new().width(Fill).height(Fill)).style(paint.page_ring_line(focused));
    let ring = container(line)
        .padding(look::RING_WIDTH)
        .style(paint.ring(focused));
    Stack::new()
        .push(container(content).padding(room).width(Fill).height(Fill))
        .push(ring)
        .width(Fill)
        .height(Fill)
}

/// Everything below the toolbar's line: the rows (the line under the toolbar and the find bar),
/// which cover nothing, and then the page area, down to the window's edges. The page area is at
/// the same place in the tree with rows and without, so that it keeps its state.
pub(super) fn below<'a, Message: 'a>(
    rows: Vec<impl Into<Element<'a, Message>>>,
    page: Element<'a, Message>,
) -> Column<'a, Message> {
    let rows = Column::with_children(rows.into_iter().map(Into::into)).width(Fill);
    column![rows, page].width(Fill).height(Fill)
}

/// A site's question in its place over the page area: its left edge `left` in from the inset.
/// In a window that is low it is put over everything below the toolbar ([`under_toolbar`]).
pub(super) fn question<'a, Message: 'a>(
    card: Element<'a, Message>,
    left: f32,
) -> Container<'a, Message> {
    container(card)
        .padding(Padding {
            left,
            ..Padding::new(look::GAP)
        })
        .align_left(Fill)
        .align_top(Fill)
}

/// What is below the toolbar's line, with `over` on top of the rows and the page: a site's
/// question in a low window. The stack is there with and without it, so that what is under it
/// keeps its state.
pub(super) fn under_toolbar<'a, Message: 'a>(
    below: impl Into<Element<'a, Message>>,
    over: Option<Element<'a, Message>>,
) -> Stack<'a, Message> {
    let under = Stack::new().push(below).width(Fill).height(Fill);
    match over {
        Some(over) => under.push(over),
        None => under,
    }
}

#[cfg(test)]
mod tests {
    use iced::advanced::image::{self, Handle};
    use iced::advanced::widget::Tree;
    use iced::advanced::{Layout, Shell, Widget, clipboard, layout, renderer};
    use iced::time::Instant;
    use iced::{
        Background, Event, Font, Pixels, Point, Rectangle, Size, Transformation, mouse, window,
    };

    use super::*;
    use crate::look::{Colours, Scheme, System, Variant};
    use crate::page_view::{PageEvent, PageView};
    use crate::paint::LIT;

    fn paint() -> Paint {
        Paint::new(Colours::new(
            Scheme::Fjord,
            Variant::Light,
            &System::default(),
        ))
    }

    /// The window below the toolbar, as `view` puts it together for a page of the web.
    fn web<'a>(rows: bool, focused: bool) -> Element<'a, PageEvent> {
        let rows: Vec<Element<'a, PageEvent>> = if rows {
            vec![Space::new().width(Fill).height(30).into()]
        } else {
            Vec::new()
        };
        let view = PageView::new(None, 1.0, |event| event);
        let page = page_area(paint(), view.into(), Padding::ZERO, focused);
        below(rows, page.into()).into()
    }

    /// What the page is told when the pointer moves to `at`, in a window of this size.
    fn moved(mut window: Element<'_, PageEvent>, size: Size, at: Point) -> Option<PageEvent> {
        let renderer = crate::drawing::processor_renderer(Font::DEFAULT, Pixels(16.0));
        let mut tree = Tree::new(&window);
        let limits = layout::Limits::new(Size::ZERO, size);
        let node = window.as_widget_mut().layout(&mut tree, &renderer, &limits);
        let mut said = Vec::new();
        let mut shell = Shell::new(&mut said);
        window.as_widget_mut().update(
            &mut tree,
            &Event::Mouse(mouse::Event::CursorMoved { position: at }),
            Layout::new(&node),
            mouse::Cursor::Available(at),
            &renderer,
            &mut clipboard::Null,
            &mut shell,
            &Rectangle::with_size(size),
        );
        said.pop()
    }

    /// The pointer hits the page at each of its edges, and what it is told is the place in the
    /// page, with and without the ring (issue #827).
    #[test]
    fn a_page_of_the_web_goes_to_every_edge() {
        for width in [1000.0, 600.0] {
            let size = Size::new(width, 500.0);
            for focused in [false, true] {
                let (right, bottom) = (width - 0.5, 499.5);
                for (x, y) in [
                    (0.0, 0.0),
                    (right, 0.0),
                    (0.0, bottom),
                    (right, bottom),
                    (0.0, 250.0),
                    (right, 250.0),
                    (300.0, 0.0),
                    (300.0, bottom),
                ] {
                    let at = Point::new(x, y);
                    assert_eq!(
                        moved(web(false, focused), size, at),
                        Some(PageEvent::Moved(at)),
                        "{width} {focused}"
                    );
                }
            }
        }
    }

    /// Remembers where the page was drawn.
    #[derive(Default)]
    struct Drawn {
        quads: Vec<Rectangle>,
        pictures: Vec<Rectangle>,
        /// The pictures that were asked to be copied to the card, and how many were drawn
        /// by then.
        copied: std::cell::RefCell<Vec<(image::Id, usize)>>,
    }

    impl renderer::Renderer for Drawn {
        fn start_layer(&mut self, _bounds: Rectangle) {}
        fn end_layer(&mut self) {}
        fn start_transformation(&mut self, _transformation: Transformation) {}
        fn end_transformation(&mut self) {}
        fn fill_quad(&mut self, quad: renderer::Quad, _background: impl Into<Background>) {
            self.quads.push(quad.bounds);
        }
        fn reset(&mut self, _new_bounds: Rectangle) {}
        fn allocate_image(
            &mut self,
            _handle: &Handle,
            _callback: impl FnOnce(Result<image::Allocation, image::Error>) + Send + 'static,
        ) {
        }
    }

    impl crate::drawing::Draws for Drawn {
        fn drawer(&self) -> crate::drawing::Drawer {
            crate::drawing::Drawer::Card
        }

        #[cfg(windows)]
        fn draw_shared(
            &mut self,
            _bounds: Rectangle,
            _picture: std::sync::Arc<crate::shared_picture::Picture>,
        ) {
        }
    }

    impl image::Renderer for Drawn {
        type Handle = Handle;

        fn load_image(&self, handle: &Handle) -> Result<image::Allocation, image::Error> {
            self.copied
                .borrow_mut()
                .push((handle.id(), self.pictures.len()));
            Err(image::Error::Unsupported)
        }
        fn measure_image(&self, _handle: &Handle) -> Option<Size<u32>> {
            None
        }
        fn draw_image(
            &mut self,
            _image: image::Image<Handle>,
            bounds: Rectangle,
            _clip_bounds: Rectangle,
        ) {
            self.pictures.push(bounds);
        }
    }

    /// At a scale where the page begins between two physical pixels, it is still drawn on
    /// whole ones, down to the window's last row, and the engine is told exactly that size.
    #[test]
    fn a_page_of_the_web_is_on_whole_physical_pixels() {
        for scale in [1.0_f32, 1.25, 1.5, 1.75, 2.0, 3.0] {
            for (width, height) in [(1500.0_f32, 900.0_f32), (1001.0, 701.0)] {
                for rows in [false, true] {
                    for above in [91.0, 117.0] {
                        let case = format!("{scale} {width} {height} {rows} {above}");
                        let size = Size::new(width / scale, height / scale);
                        // What is above the rows: the toolbar (91), and what makes the page begin
                        // where it does under the find bar.
                        let mut window = web(rows, false);
                        let renderer =
                            crate::drawing::processor_renderer(Font::DEFAULT, Pixels(16.0));
                        let mut tree = Tree::new(&window);
                        let room = Size::new(size.width, size.height - above);
                        let limits = layout::Limits::new(Size::ZERO, room);
                        let node = window
                            .as_widget_mut()
                            .layout(&mut tree, &renderer, &limits)
                            .move_to(Point::new(0.0, above));
                        let place = Layout::new(&node).child(1).child(0).child(0).bounds();
                        let node = layout::Node::new(place.size()).move_to(place.position());
                        let top = (place.y * scale).round();
                        // The engine's picture has the size that the engine is told.
                        let rows_high = (height - top) as u32;
                        let pixels = vec![0; width as usize * rows_high as usize * 4];
                        let frame = Handle::from_rgba(width as u32, rows_high, pixels);

                        let mut view = PageView::new(Some(&frame), scale, |event| event);
                        let view: &mut dyn Widget<PageEvent, (), Drawn> = &mut view;
                        let mut tree = Tree::new(&*view);
                        let viewport = Rectangle::with_size(size);
                        let mut said = Vec::new();
                        view.update(
                            &mut tree,
                            &Event::Window(window::Event::RedrawRequested(Instant::now())),
                            Layout::new(&node),
                            mouse::Cursor::Unavailable,
                            &Drawn::default(),
                            &mut clipboard::Null,
                            &mut Shell::new(&mut said),
                            &viewport,
                        );
                        let mut drawn = Drawn::default();
                        view.draw(
                            &tree,
                            &mut drawn,
                            &(),
                            &renderer::Style::default(),
                            Layout::new(&node),
                            mouse::Cursor::Unavailable,
                            &viewport,
                        );

                        let whole = |value: f32| {
                            let physical = value * scale;
                            assert!(
                                (physical - physical.round()).abs() < 0.1,
                                "{case} {physical}"
                            );
                            physical.round()
                        };

                        let [PageEvent::Resized(told)] = said[..] else {
                            panic!("{case} {said:?}");
                        };
                        assert_eq!(whole(told.width), width, "{case}");
                        assert_eq!(whole(told.height), height - top, "{case}");
                        assert_eq!((drawn.quads.len(), drawn.pictures.len()), (1, 1), "{case}");
                        // The picture is on the card before it is drawn, or the GPU renderer
                        // would show white first.
                        assert_eq!(*drawn.copied.borrow(), [(frame.id(), 0)], "{case}");
                        for bounds in drawn.quads.iter().chain(&drawn.pictures) {
                            assert_eq!(whole(bounds.x), 0.0, "{case}");
                            assert_eq!(whole(bounds.y), top, "{case}");
                            assert_eq!(whole(bounds.width), width, "{case}");
                            assert_eq!(whole(bounds.height), height - top, "{case}");
                        }
                        // The software renderer cuts the picture's place down to a whole pixel,
                        // worked out like this.
                        let picture = drawn.pictures[0];
                        let cut = (picture.y / (picture.height / rows_high as f32)) as i32;
                        assert_eq!(cut, top as i32, "{case}");
                        // Where nothing falls short, the picture has exactly its place, so
                        // that the renderer copies it and does not filter it.
                        if scale == 1.0 || scale == 2.0 {
                            assert_eq!(picture, drawn.quads[0], "{case}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn under_a_row_the_page_begins_right_after_it() {
        let size = Size::new(1000.0, 500.0);
        let top = 30.0;
        assert_eq!(
            moved(web(true, false), size, Point::new(0.0, top - 0.5)),
            None
        );
        assert_eq!(
            moved(web(true, false), size, Point::new(0.0, top)),
            Some(PageEvent::Moved(Point::ORIGIN))
        );
    }

    /// The window's own pages and the panels are 10 from the edges, below the toolbar and below
    /// a row.
    #[test]
    fn the_windows_own_things_keep_their_room() {
        assert_eq!(inset(), Padding::new(10.0));
        let mut own: Element<'_, ()> = hung(Space::new().width(Fill).height(Fill), inset());
        let renderer = crate::drawing::processor_renderer(Font::DEFAULT, Pixels(16.0));
        let mut tree = Tree::new(&own);
        let limits = layout::Limits::new(Size::ZERO, Size::new(600.0, 500.0));
        let node = own.as_widget_mut().layout(&mut tree, &renderer, &limits);
        assert_eq!(
            node.children()[0].bounds(),
            Rectangle::new(Point::new(10.0, 10.0), Size::new(580.0, 480.0))
        );
    }

    /// The site panel and the question begin at the address field, and further left only where
    /// their right edge would leave the window.
    #[test]
    fn what_hangs_from_the_site_button_is_under_it() {
        for width in [look::SITE_PANEL_WIDTH, look::QUESTION_WIDTH] {
            let left = |window| PAGE_INSET + under_the_button(window, width);
            assert_eq!(left(1000.0), 126.0);
            assert_eq!(left(600.0), 126.0);
            assert_eq!(left(400.0), 16.0);
        }
        // Between the two, the right edge stays where the window ends.
        assert_eq!(PAGE_INSET + under_the_button(560.0, 440.0), 104.0);
    }

    #[test]
    fn only_a_page_of_the_web_has_no_room_round_it() {
        let inset = inset();
        assert_eq!(room(Content::Web, false, inset), Padding::ZERO);
        assert_eq!(room(Content::Web, true, inset), inset);
        assert_eq!(room(Content::Settings, false, inset), inset);
        let new_tab = Content::Start(StartPage::NewTab);
        assert_eq!(room(new_tab, false, inset), Padding::ZERO);
        let welcome = Content::Start(StartPage::Welcome);
        assert_eq!(room(welcome, false, inset), inset);
    }

    #[test]
    fn the_ring_of_the_page_is_for_the_keyboard() {
        for (rings, focused, lit) in [(true, true, 1), (false, true, 0), (true, false, 0)] {
            LIT.set(0);
            let paint = paint().with_rings(rings);
            drop(page_area::<()>(
                paint,
                Space::new().into(),
                Padding::ZERO,
                focused,
            ));
            assert_eq!(LIT.get(), lit, "{rings} {focused}");
            let line = paint.page_ring_line(focused)(&paint.theme()).border.color;
            assert_eq!(line.a > 0.0, lit == 1, "{rings} {focused}");
        }
    }
}
