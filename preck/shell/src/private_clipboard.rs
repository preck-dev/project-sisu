// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What is copied in a private window goes on the system's clipboard with the marks that keep it
//! out of the clipboard's history and the cloud (rule PV2). It is pasted as anything else is.
//! A page's copy comes here from `engine.rs`, the window's Copy buttons from `app/private.rs`,
//! and the window's own fields through [`unrecorded`], which stands round the whole window.

use std::cell::RefCell;

use iced::advanced::clipboard::{Clipboard, Kind};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector};

/// How a copy is put on the clipboard.
pub type Write = fn(Kind, String);

thread_local! {
    /// Held for as long as the thread: on X11 the text is there only while its owner is.
    static SYSTEM: RefCell<Option<arboard::Clipboard>> = const { RefCell::new(None) };
}

/// Runs `copy` on the window's clipboard, if the system has one.
pub(crate) fn with_system(copy: impl FnOnce(&mut arboard::Clipboard)) {
    SYSTEM.with_borrow_mut(|system| {
        if system.is_none() {
            *system = arboard::Clipboard::new()
                .map_err(|error| note!("preck-shell: no clipboard: {error}"))
                .ok();
        }
        if let Some(system) = system {
            copy(system);
        }
    });
}

/// Puts `text` on the clipboard, marked as private. A failure is reported without the text, and
/// nothing is written the unmarked way instead.
pub fn write(kind: Kind, text: String) {
    with_system(|system| {
        if let Err(error) = set(system, kind, text) {
            note!("preck-shell: could not copy: {error}");
        }
    });
}

#[cfg(target_os = "windows")]
fn set(system: &mut arboard::Clipboard, _: Kind, text: String) -> Result<(), arboard::Error> {
    use arboard::SetExtWindows;

    system
        .set()
        .exclude_from_history()
        .exclude_from_cloud()
        .exclude_from_monitoring()
        .text(text)
}

#[cfg(target_os = "linux")]
fn set(system: &mut arboard::Clipboard, kind: Kind, text: String) -> Result<(), arboard::Error> {
    use arboard::{LinuxClipboardKind, SetExtLinux};

    let kind = match kind {
        Kind::Standard => LinuxClipboardKind::Clipboard,
        Kind::Primary => LinuxClipboardKind::Primary,
    };
    system
        .set()
        .clipboard(kind)
        .exclude_from_history()
        .text(text)
}

/// No mark is known for other systems.
#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn set(system: &mut arboard::Clipboard, _: Kind, text: String) -> Result<(), arboard::Error> {
    system.set().text(text)
}

/// `content`, where whatever a widget copies is written with [`write`]. Reading is as before.
pub fn unrecorded<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    Element::new(Unrecorded {
        content: content.into(),
        write,
    })
}

/// The clipboard that the widgets inside are given.
struct Private<'a> {
    system: &'a mut dyn Clipboard,
    write: Write,
}

impl Clipboard for Private<'_> {
    fn read(&self, kind: Kind) -> Option<String> {
        self.system.read(kind)
    }

    fn write(&mut self, kind: Kind, contents: String) {
        (self.write)(kind, contents);
    }
}

/// Everything but the clipboard is the content's own, its state too, so that the tree of widgets
/// is the same as without it.
struct Unrecorded<'a, Message> {
    content: Element<'a, Message>,
    write: Write,
}

impl<Message> Widget<Message, Theme, Renderer> for Unrecorded<'_, Message> {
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
        let mut private = Private {
            system: clipboard,
            write: self.write,
        };
        self.content.as_widget_mut().update(
            tree,
            event,
            layout,
            cursor,
            renderer,
            &mut private,
            shell,
            viewport,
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
        let write = self.write;
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
            .map(|inner| Over::wrap(inner, write))
    }
}

/// The same for what stands over the window, where menus have fields of their own.
struct Over<'a, Message> {
    inner: overlay::Element<'a, Message, Theme, Renderer>,
    write: Write,
}

impl<'a, Message: 'a> Over<'a, Message> {
    fn wrap(
        inner: overlay::Element<'a, Message, Theme, Renderer>,
        write: Write,
    ) -> overlay::Element<'a, Message, Theme, Renderer> {
        overlay::Element::new(Box::new(Over { inner, write }))
    }
}

impl<Message> overlay::Overlay<Message, Theme, Renderer> for Over<'_, Message> {
    fn layout(&mut self, renderer: &Renderer, bounds: Size) -> layout::Node {
        self.inner.as_overlay_mut().layout(renderer, bounds)
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        self.inner
            .as_overlay()
            .draw(renderer, theme, style, layout, cursor);
    }

    fn operate(&mut self, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        self.inner
            .as_overlay_mut()
            .operate(layout, renderer, operation);
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        let mut private = Private {
            system: clipboard,
            write: self.write,
        };
        self.inner
            .as_overlay_mut()
            .update(event, layout, cursor, renderer, &mut private, shell);
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.inner
            .as_overlay()
            .mouse_interaction(layout, cursor, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        layout: Layout<'b>,
        renderer: &Renderer,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let write = self.write;
        self.inner
            .as_overlay_mut()
            .overlay(layout, renderer)
            .map(|inner| Over::wrap(inner, write))
    }

    fn index(&self) -> f32 {
        self.inner.as_overlay().index()
    }
}

#[cfg(test)]
mod tests {
    use iced::Point;

    use super::*;

    thread_local! {
        static MARKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    fn marked(_: Kind, text: String) {
        MARKED.with_borrow_mut(|kept| kept.push(text));
    }

    /// The system's clipboard, which only keeps what is written to it.
    #[derive(Default)]
    struct System(Vec<String>);

    impl Clipboard for System {
        fn read(&self, _: Kind) -> Option<String> {
            Some("from the system".to_owned())
        }

        fn write(&mut self, _: Kind, contents: String) {
            self.0.push(contents);
        }
    }

    /// Copies what it reads at every event, as itself and as a menu over itself.
    struct Copier(&'static str);

    fn copy(clipboard: &mut dyn Clipboard, from: &str) {
        let read = clipboard.read(Kind::Standard).unwrap_or_default();
        clipboard.write(Kind::Standard, format!("{from}, {read}"));
    }

    impl Widget<(), Theme, Renderer> for Copier {
        fn size(&self) -> Size<Length> {
            Size::new(Length::Fill, Length::Fill)
        }

        fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
            layout::Node::new(limits.max())
        }

        fn draw(
            &self,
            _: &Tree,
            _: &mut Renderer,
            _: &Theme,
            _: &renderer::Style,
            _: Layout<'_>,
            _: mouse::Cursor,
            _: &Rectangle,
        ) {
        }

        fn update(
            &mut self,
            _: &mut Tree,
            _: &Event,
            _: Layout<'_>,
            _: mouse::Cursor,
            _: &Renderer,
            clipboard: &mut dyn Clipboard,
            _: &mut Shell<'_, ()>,
            _: &Rectangle,
        ) {
            copy(clipboard, self.0);
        }

        fn overlay<'b>(
            &'b mut self,
            _: &'b mut Tree,
            _: Layout<'b>,
            _: &Renderer,
            _: &Rectangle,
            _: Vector,
        ) -> Option<overlay::Element<'b, (), Theme, Renderer>> {
            Some(overlay::Element::new(Box::new(Menu)))
        }
    }

    struct Menu;

    impl overlay::Overlay<(), Theme, Renderer> for Menu {
        fn layout(&mut self, _: &Renderer, bounds: Size) -> layout::Node {
            layout::Node::new(bounds)
        }

        fn draw(
            &self,
            _: &mut Renderer,
            _: &Theme,
            _: &renderer::Style,
            _: Layout<'_>,
            _: mouse::Cursor,
        ) {
        }

        fn update(
            &mut self,
            _: &Event,
            _: Layout<'_>,
            _: mouse::Cursor,
            _: &Renderer,
            clipboard: &mut dyn Clipboard,
            _: &mut Shell<'_, ()>,
        ) {
            copy(clipboard, "menu");
        }
    }

    #[cfg(target_os = "linux")]
    const MARK_TEST: &str =
        "private_clipboard::tests::a_private_copy_carries_the_mark_for_clipboard_managers";
    #[cfg(target_os = "linux")]
    const MARK_RUN: &str = "PRECK_CLIPBOARD_MARK_RUN";

    /// The formats that whoever holds `selection` offers, by name, as a clipboard manager
    /// asks for them.
    #[cfg(target_os = "linux")]
    fn targets(selection: &str) -> Vec<String> {
        use x11rb::connection::Connection as _;
        use x11rb::protocol::Event as X11Event;
        use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, CreateWindowAux, WindowClass};

        let (connection, screen) = x11rb::connect(None).expect("the display");
        let window = connection.generate_id().expect("a number");
        connection
            .create_window(
                0,
                window,
                connection.setup().roots[screen].root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                0,
                &CreateWindowAux::new(),
            )
            .expect("a window");
        let atom = |name: &str| {
            connection
                .intern_atom(false, name.as_bytes())
                .expect("asked")
                .reply()
                .expect("an atom")
                .atom
        };
        let property = atom("ANSWER");
        connection
            .convert_selection(
                window,
                atom(selection),
                atom("TARGETS"),
                property,
                x11rb::CURRENT_TIME,
            )
            .expect("asked");
        connection.flush().expect("sent");
        let start = std::time::Instant::now();
        loop {
            match connection.poll_for_event().expect("the display") {
                Some(X11Event::SelectionNotify(answer)) => {
                    assert_eq!(answer.property, property, "nothing holds {selection}");
                    break;
                },
                _ => {
                    assert!(start.elapsed().as_secs() < 30, "no answer for {selection}");
                    std::thread::sleep(std::time::Duration::from_millis(10));
                },
            }
        }
        let offered = connection
            .get_property(false, window, property, AtomEnum::ATOM, 0, 256)
            .expect("asked")
            .reply()
            .expect("the answer");
        offered
            .value32()
            .expect("atoms")
            .map(|atom| {
                let name = connection
                    .get_atom_name(atom)
                    .expect("asked")
                    .reply()
                    .expect("a name")
                    .name;
                String::from_utf8_lossy(&name).into_owned()
            })
            .collect()
    }

    /// A private copy says to a clipboard manager that it is not to be kept, and an ordinary
    /// copy does not (rule PV2). It needs a display of its own, so this test program is run
    /// again under `xvfb-run`.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_private_copy_carries_the_mark_for_clipboard_managers() {
        const MARK: &str = "x-kde-passwordManagerHint";
        if std::env::var_os(MARK_RUN).is_none() {
            let status = std::process::Command::new("xvfb-run")
                .arg("-a")
                .arg(std::env::current_exe().expect("this program"))
                .args(["--exact", MARK_TEST, "--nocapture"])
                .env(MARK_RUN, "1")
                .env_remove("WAYLAND_DISPLAY")
                .status()
                .expect("xvfb-run, which this test needs, started");
            assert!(status.success(), "the run failed");
            return;
        }
        let marked = |selection: &str| targets(selection).iter().any(|name| name == MARK);
        // Made before the pictures: they end with every connection of theirs closed, and a
        // display without any connection starts anew, which refuses one made just then.
        let mut ordinary = arboard::Clipboard::new().expect("the clipboard");
        pictures_keep_their_pixels_and_private_ones_are_marked(marked);
        ordinary.set_text("ordinary").expect("copied");
        assert!(!marked("CLIPBOARD"), "an ordinary copy is marked");
        for (kind, selection) in [(Kind::Standard, "CLIPBOARD"), (Kind::Primary, "PRIMARY")] {
            write(kind, "private".to_owned());
            assert!(marked(selection), "{selection}");
        }
    }

    /// "Copy picture" (issue #2575), on the display of the test above: the picture is read back
    /// with its size, colours and transparency, a private one carries the mark and an ordinary
    /// one does not, and sizes that are not those of the pixels put nothing there.
    #[cfg(target_os = "linux")]
    fn pictures_keep_their_pixels_and_private_ones_are_marked(marked: impl Fn(&str) -> bool) {
        use servo::ClipboardImage;

        // Opaque, half and wholly transparent.
        const PIXELS: [u8; 12] = [255, 0, 0, 255, 0, 200, 0, 128, 0, 0, 0, 0];
        let picture = |width, height| ClipboardImage::new(width, height, &PIXELS);
        for private in [false, true] {
            crate::picture_clipboard::write(private, picture(3, 1));
            crate::picture_clipboard::wait();
            assert_eq!(marked("CLIPBOARD"), private);
            assert!(targets("CLIPBOARD").iter().any(|name| name == "image/png"));
            let read = arboard::Clipboard::new()
                .expect("the clipboard")
                .get_image()
                .expect("a picture");
            assert_eq!((read.width, read.height), (3, 1));
            assert_eq!(*read.bytes, PIXELS);
        }
        let mut ordinary = arboard::Clipboard::new().expect("the clipboard");
        ordinary.set_text("before").expect("copied");
        crate::picture_clipboard::write(false, picture(2, 2));
        crate::picture_clipboard::wait();
        assert_eq!(ordinary.get_text().expect("the text"), "before");

        // The caller does not wait for the picture to be packed (issue #2619): with the thread
        // for that held back, the clipboard is as it was.
        let held = crate::picture_clipboard::hold();
        crate::picture_clipboard::write(false, picture(3, 1));
        assert_eq!(ordinary.get_text().expect("the text"), "before");
        drop(held);
        // What was given is on the clipboard when the window has ended the thread.
        crate::picture_clipboard::finish();
        assert!(ordinary.get_image().is_ok(), "the picture is not there");
    }

    /// A field of the window, and one in a menu over it, copy the marked way and paste from the
    /// system as before (rule PV2).
    #[test]
    fn what_a_widget_copies_is_written_the_marked_way() {
        let mut window: Element<'_, ()> = Element::new(Unrecorded {
            content: Element::new(Copier("window")),
            write: marked,
        });
        let renderer = crate::drawing::processor_renderer(iced::Font::DEFAULT, iced::Pixels(16.0));
        let size = Size::new(100.0, 100.0);
        let mut tree = Tree::new(&window);
        let limits = layout::Limits::new(Size::ZERO, size);
        let node = window.as_widget_mut().layout(&mut tree, &renderer, &limits);
        let event = Event::Mouse(mouse::Event::CursorMoved {
            position: Point::ORIGIN,
        });
        let mut system = System::default();
        let mut said = Vec::new();
        let mut shell = Shell::new(&mut said);
        window.as_widget_mut().update(
            &mut tree,
            &event,
            Layout::new(&node),
            mouse::Cursor::Unavailable,
            &renderer,
            &mut system,
            &mut shell,
            &Rectangle::with_size(size),
        );
        let mut menu = window
            .as_widget_mut()
            .overlay(
                &mut tree,
                Layout::new(&node),
                &renderer,
                &Rectangle::with_size(size),
                Vector::ZERO,
            )
            .expect("a menu");
        let node = menu.as_overlay_mut().layout(&renderer, size);
        menu.as_overlay_mut().update(
            &event,
            Layout::new(&node),
            mouse::Cursor::Unavailable,
            &renderer,
            &mut system,
            &mut shell,
        );
        assert!(system.0.is_empty(), "{:?}", system.0);
        assert_eq!(
            MARKED.take(),
            ["window, from the system", "menu, from the system"]
        );
    }
}
