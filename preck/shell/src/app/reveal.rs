// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Bringing a stretch of a page that scrolls into view (issue #472, W6). The numbers are worked
//! out in `scroll.rs`; this reads them out of Iced's widgets and does the scroll.

use iced::advanced::widget::operation::scrollable::{self, AbsoluteOffset};

use super::*;
use crate::scroll;

/// An operation that finds where the items `first` and `last` stand in the part `target`, and
/// where the part is and how far it has scrolled, and then scrolls the part so that the two, and
/// what is between them, are in view. It scrolls no further than that, and not at all if they
/// are in view already.
pub(crate) struct Reveal {
    first: widget::Id,
    last: widget::Id,
    target: widget::Id,
    part: Option<scroll::Part>,
    top: Option<f32>,
    bottom: Option<f32>,
}

impl Reveal {
    pub(crate) fn new(first: widget::Id, last: widget::Id, target: widget::Id) -> Reveal {
        Reveal {
            first,
            last,
            target,
            part: None,
            top: None,
            bottom: None,
        }
    }
}

impl Reveal {
    fn note(&mut self, id: Option<&widget::Id>, bounds: Rectangle) {
        if id == Some(&self.first) {
            self.top = Some(bounds.y);
        }
        if id == Some(&self.last) {
            self.bottom = Some(bounds.y + bounds.height);
        }
    }
}

impl<T: 'static> Operation<T> for Reveal {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&widget::Id>, bounds: Rectangle) {
        self.note(id, bounds);
    }

    /// Iced's text field reports its place here, not as a container.
    fn text_input(
        &mut self,
        id: Option<&widget::Id>,
        bounds: Rectangle,
        _state: &mut dyn TextInput,
    ) {
        self.note(id, bounds);
    }

    fn scrollable(
        &mut self,
        id: Option<&widget::Id>,
        bounds: Rectangle,
        content_bounds: Rectangle,
        translation: iced::Vector,
        _state: &mut dyn Scrollable,
    ) {
        if id == Some(&self.target) {
            self.part = Some(scroll::Part {
                origin: content_bounds.y,
                height: bounds.height,
                shown: translation.y,
            });
        }
    }

    fn finish(&self) -> Outcome<T> {
        let (Some(part), Some(top), Some(bottom)) = (self.part, self.top, self.bottom) else {
            return Outcome::None;
        };
        match scroll::offset_to_show(part, top, bottom) {
            Some(at) => Outcome::Chain(Box::new(scrollable::scroll_to(
                self.target.clone(),
                AbsoluteOffset {
                    x: None,
                    y: Some(at),
                },
            ))),
            None => Outcome::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use iced::advanced::layout::{Layout, Limits};
    use iced::advanced::widget::Tree;
    use iced::advanced::widget::operation::scrollable::scroll_to;
    use iced::{Element, Font, Pixels, Size, Vector};

    use super::*;
    use crate::history::describe::{Item, describe};
    use crate::history::model::History;
    use crate::history::page::{Page, Stop};
    use crate::start_page::{Shows, Stop as PageStop};
    use crate::tab::Tabs;
    use crate::{group_menu, group_menu_view, history_view, look, new_tab_view};

    const WINDOW: Size = Size::new(1000.0, 700.0);

    /// Every place reported for the widgets that are asked about.
    struct Places {
        wanted: Vec<widget::Id>,
        found: Vec<(usize, Rectangle)>,
    }

    impl Operation for Places {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }

        fn container(&mut self, id: Option<&widget::Id>, bounds: Rectangle) {
            if let Some(at) = self.wanted.iter().position(|wanted| Some(wanted) == id) {
                self.found.push((at, bounds));
            }
        }
    }

    /// Walks the page and then what hangs over it, in the order of Iced's `UserInterface`.
    fn walk<M>(element: &mut Element<'_, M>, tree: &mut Tree, operation: &mut dyn Operation) {
        walk_in(WINDOW, element, tree, operation);
    }

    /// [`walk`] in a window of the size `window`.
    fn walk_in<M>(
        window: Size,
        element: &mut Element<'_, M>,
        tree: &mut Tree,
        operation: &mut dyn Operation,
    ) {
        let renderer = crate::drawing::processor_renderer(Font::DEFAULT, Pixels(look::TEXT));
        let limits = Limits::new(Size::ZERO, window);
        let node = element.as_widget_mut().layout(tree, &renderer, &limits);
        element
            .as_widget_mut()
            .operate(tree, Layout::new(&node), &renderer, operation);
        let viewport = Rectangle::with_size(window);
        let overlay = element.as_widget_mut().overlay(
            tree,
            Layout::new(&node),
            &renderer,
            &viewport,
            Vector::ZERO,
        );
        if let Some(mut overlay) = overlay {
            let node = overlay.as_overlay_mut().layout(&renderer, window);
            overlay
                .as_overlay_mut()
                .operate(Layout::new(&node), &renderer, operation);
        }
    }

    fn view<'a>(page: &'a Page, items: &'a [Item]) -> Element<'a, Stop> {
        history_view::page(
            crate::paint::Paint::new(look::Colours::new(
                look::Scheme::Fjord,
                look::Variant::Light,
                &look::System::default(),
            )),
            page,
            items,
            |stop| stop,
            true,
            None,
            history_view::Around {
                narrow: false,
                scale: 1.0,
                close: Stop::Search,
            },
        )
    }

    /// Opens the menu of a row far down the page, which is scrolled so that the row's dots stand
    /// `from_top` under the top of the window. Gives where the dots and the menu's first entry
    /// are reported in the content, and fails if the window would scroll to show that entry.
    fn menu_far_down(from_top: f32) -> (Rectangle, Rectangle) {
        let mut page = Page::new(History::default(), None);
        page.now = 1_800_000_000;
        for number in 0..100 {
            page.visit(
                &format!("https://site{number}.example/"),
                Some("A page"),
                page.now - number * 60,
            );
        }
        let url = "https://site60.example/".to_owned();
        page.click(Stop::More(url.clone()));
        let items = describe(&page);
        let item = |stop: Stop| {
            let at = items
                .iter()
                .position(|item| item.stop.as_ref() == Some(&stop));
            history_view::item_id(at.expect("the item is on the page"))
        };
        let dots = item(Stop::More(url.clone()));
        let entry = item(Stop::NewTab(url));
        let mut element = view(&page, &items);
        let mut tree = Tree::new(&element);
        let mut places = Places {
            wanted: vec![dots, entry.clone()],
            found: Vec::new(),
        };
        walk(&mut element, &mut tree, &mut places);
        let row = places
            .found
            .iter()
            .find(|(at, _)| *at == 0)
            .expect("dots")
            .1;
        let main = widget::Id::new(history_view::MAIN_ID);
        let mut turn = scroll_to::<()>(
            main.clone(),
            AbsoluteOffset {
                x: None,
                y: Some(row.y - from_top),
            },
        );
        walk(&mut element, &mut tree, &mut turn);

        let mut reveal = Reveal::new(entry.clone(), entry, main);
        walk(&mut element, &mut tree, &mut reveal);
        assert!(
            matches!(Operation::<()>::finish(&reveal), Outcome::None),
            "the page would scroll away from the menu"
        );
        places.found.clear();
        walk(&mut element, &mut tree, &mut places);
        let of = |wanted: usize| {
            let found: Vec<_> = places
                .found
                .iter()
                .filter(|(at, _)| *at == wanted)
                .collect();
            assert_eq!(found.len(), 1, "one place for {wanted}: {found:?}");
            found[0].1
        };
        (of(0), of(1))
    }

    #[test]
    fn the_menu_of_a_row_far_down_is_reported_under_it_in_the_content() {
        let (dots, entry) = menu_far_down(200.0);
        let under = entry.y - (dots.y + dots.height);
        assert!((0.0..20.0).contains(&under), "{dots:?} {entry:?}");
    }

    #[test]
    fn a_menu_that_stands_over_its_row_is_reported_over_it() {
        let (dots, entry) = menu_far_down(WINDOW.height - look::LIST_BUTTON - 10.0);
        let over = dots.y - (entry.y + entry.height);
        assert!((0.0..60.0).contains(&over), "{dots:?} {entry:?}");
    }

    /// How far the part that scrolls has been scrolled.
    struct Shown(f32);

    impl Operation for Shown {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }

        fn scrollable(
            &mut self,
            _id: Option<&widget::Id>,
            _bounds: Rectangle,
            _content_bounds: Rectangle,
            translation: Vector,
            _state: &mut dyn Scrollable,
        ) {
            self.0 = translation.y;
        }
    }

    const ALL_SHOWN: Shows = Shows {
        sites: true,
        often: true,
        search: true,
        cards: true,
        background: crate::backdrop::Backdrop::Night,
    };

    /// The places of the containers with these ids.
    struct RowPlaces(Vec<widget::Id>, Vec<Rectangle>);

    impl Operation for RowPlaces {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }

        fn container(&mut self, id: Option<&widget::Id>, bounds: Rectangle) {
            if id.is_some_and(|id| self.0.contains(id)) {
                self.1.push(bounds);
            }
        }
    }

    /// Three closed pages fit into their card, each 32 high, and the card is as high as the one
    /// beside it.
    #[test]
    fn the_three_rows_of_recently_closed_are_as_high_as_each_other() {
        const WIDE: Size = Size::new(1200.0, 800.0);
        let edit = crate::sites::edit::Edit::default();
        let mut element = new_tab_view::view(
            new_tab_view::NewTab {
                paint: crate::paint::Paint::new(look::Colours::new(
                    look::Scheme::Fjord,
                    look::Variant::Dark,
                    &look::System::default(),
                )),
                private: false,
                shows: ALL_SHOWN,
                scale: 1.0,
                tiles: &[],
                typed: "",
                engine: "Qwant",
                customising: false,
                blocked: Some(3),
                closed: vec![
                    "One".to_owned(),
                    "Two".to_owned(),
                    "Shopping, Spring".to_owned(),
                ],
                backdrop: None,
                edit: &edit,
                stops: vec![
                    PageStop::Closed(0),
                    PageStop::Closed(1),
                    PageStop::Closed(2),
                ],
                focus: None,
            },
            |_| (),
            |_| (),
            |_| (),
            None,
        );
        let mut tree = Tree::new(&element);
        let mut places = RowPlaces((0..3).map(new_tab_view::stop_id).collect(), Vec::new());
        walk_in(WIDE, &mut element, &mut tree, &mut places);
        let rows = places.1;
        assert_eq!(rows.len(), 3, "{rows:?}");
        for row in &rows {
            assert_eq!(row.height, 32.0, "{rows:?}");
        }
        assert_eq!(rows[1].y, rows[0].y + 32.0);
        assert_eq!(rows[2].y, rows[1].y + 32.0);
    }

    /// How high the part that scrolls is, and what is in it.
    struct Heights(f32, f32);

    impl Operation for Heights {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }

        fn scrollable(
            &mut self,
            _id: Option<&widget::Id>,
            bounds: Rectangle,
            content_bounds: Rectangle,
            _translation: Vector,
            _state: &mut dyn Scrollable,
        ) {
            *self = Heights(bounds.height, content_bounds.height);
        }
    }

    /// The page of a window of 1280x800 has room for all of it: no bar to scroll it.
    #[test]
    fn the_new_tab_page_with_its_search_field_and_cards_does_not_scroll_where_it_fits() {
        for suggestions in [false, true] {
            fits(suggestions);
        }
    }

    fn fits(suggestions: bool) {
        const PAGE: Size = Size::new(1280.0, 709.0);
        let edit = crate::sites::edit::Edit::default();
        let paint = crate::paint::Paint::new(look::Colours::new(
            look::Scheme::Fjord,
            look::Variant::Dark,
            &look::System::default(),
        ));
        let row = crate::suggest::Row {
            kind: crate::suggest::Kind::History,
            path: None,
            tab: None,
            title: "A page".to_owned(),
            url: "https://w.example/".to_owned(),
            shown: "w.example".to_owned(),
            not_secure: false,
        };
        let panel = crate::suggest::Panel::new("w", vec![row]).expect("a panel");
        let suggested = suggestions.then(|| new_tab_view::Suggested {
            height: crate::suggest_view::height(&panel),
            panel: Box::new(|| {
                let place = crate::suggest_view::Place {
                    window_width: 0.0,
                    scale: 1.0,
                };
                crate::suggest_view::panel(paint, &panel, &[], place, |_| (), (), ())
            }),
        });
        let mut element = new_tab_view::view(
            new_tab_view::NewTab {
                paint,
                private: false,
                shows: ALL_SHOWN,
                scale: 1.0,
                tiles: &[],
                typed: "",
                engine: "Qwant",
                customising: false,
                blocked: Some(3),
                closed: vec!["One".to_owned()],
                // With a background the search field has its own, higher box.
                backdrop: Some(crate::backdrop_view::BackdropPicture::new(
                    1,
                    1,
                    || vec![0, 0, 0, 255],
                    [0, 0, 0],
                )),
                edit: &edit,
                stops: vec![PageStop::Closed(0)],
                focus: None,
            },
            |_| (),
            |_| (),
            |_| (),
            suggested,
        );
        let mut tree = Tree::new(&element);
        let mut heights = Heights(0.0, 0.0);
        walk_in(PAGE, &mut element, &mut tree, &mut heights);
        assert!(heights.0 > 0.0);
        assert!(heights.1 <= heights.0, "{} in {}", heights.1, heights.0);
    }

    #[test]
    fn a_stop_of_the_new_tab_page_in_a_low_window_is_scrolled_into_view() {
        const LOW: Size = Size::new(1000.0, 200.0);
        let edit = crate::sites::edit::Edit::default();
        let mut element = new_tab_view::view(
            new_tab_view::NewTab {
                paint: crate::paint::Paint::new(look::Colours::new(
                    look::Scheme::Fjord,
                    look::Variant::Dark,
                    &look::System::default(),
                )),
                private: false,
                shows: ALL_SHOWN,
                scale: 1.0,
                tiles: &[],
                typed: "",
                engine: "Qwant",
                customising: false,
                blocked: Some(3),
                closed: vec!["One".to_owned(), "Two".to_owned()],
                backdrop: None,
                edit: &edit,
                stops: vec![PageStop::Closed(0), PageStop::Closed(1)],
                focus: Some(1),
            },
            |_| (),
            |_| (),
            |_| (),
            None,
        );
        let mut tree = Tree::new(&element);
        let last = new_tab_view::stop_id(1);
        let page = widget::Id::new(new_tab_view::SCROLL_ID);
        let mut reveal = Reveal::new(last.clone(), last, page);
        walk_in(LOW, &mut element, &mut tree, &mut reveal);
        let Outcome::Chain(mut there) = Operation::<()>::finish(&reveal) else {
            panic!("the closed page is not scrolled to");
        };
        walk_in(LOW, &mut element, &mut tree, there.as_mut());
        let mut shown = Shown(0.0);
        walk_in(LOW, &mut element, &mut tree, &mut shown);
        assert!(shown.0 > 0.0);
    }

    #[test]
    fn gr4_the_name_of_a_group_menu_in_a_low_window_is_scrolled_back_into_view() {
        const LOW: Size = Size::new(1000.0, 300.0);
        let mut tabs = Tabs::default();
        let (group, _) = tabs.new_group(0).expect("a tab");
        let menu = group_menu::GroupMenu::new(&tabs, group).expect("the group");
        let mut element = group_menu_view::menu(
            crate::paint::Paint::new(look::Colours::new(
                look::Scheme::Fjord,
                look::Variant::Light,
                &look::System::default(),
            )),
            &menu,
            Some(group_menu::Stop::Name),
            240.0,
            1.0,
            group_menu_view::Handlers {
                press: |_| (),
                named: |_| (),
                inside: (),
            },
        );
        let mut tree = Tree::new(&element);
        let scroll = widget::Id::new(group_menu_view::SCROLL_ID);
        let mut to_the_end = scroll_to::<()>(
            scroll.clone(),
            AbsoluteOffset {
                x: None,
                y: Some(10_000.0),
            },
        );
        walk_in(LOW, &mut element, &mut tree, &mut to_the_end);
        let mut shown = Shown(0.0);
        walk_in(LOW, &mut element, &mut tree, &mut shown);
        assert!(shown.0 > 0.0, "the menu is taller than the window");

        let name = group_menu_view::stop_id(group_menu::Stop::Name);
        let mut reveal = Reveal::new(name.clone(), name, scroll);
        walk_in(LOW, &mut element, &mut tree, &mut reveal);
        let Outcome::Chain(mut back) = Operation::<()>::finish(&reveal) else {
            panic!("the name is not scrolled to");
        };
        walk_in(LOW, &mut element, &mut tree, back.as_mut());
        walk_in(LOW, &mut element, &mut tree, &mut shown);
        assert_eq!(shown.0, 0.0);
    }
}
