// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The widgets that move (`docs/design/ux/motion.md`, issue #1223): colours that fade under the
//! pointer, the knob of a switch, things that come and go, the row of tabs and the line that
//! shows a page is loading.
//!
//! Each keeps its own time, taken from the pictures that Iced makes (`RedrawRequested`), asks for
//! another picture only while something of it moves, and asks for none at all when it is at rest.
//! None of them moves a widget's place in the layout: what moves is what is drawn. So a click or a
//! key acts on the end state at once, and so does the look for the accessibility tree.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay};
use iced::widget::{button as pressable, toggler};
use iced::{
    Background, Color, Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector, border,
    mouse, touch, window,
};

use crate::drawing::{Drawer, Draws as _};
use crate::motion::{self, Tween};
use crate::paint::Paint;

/// The moment of the picture that is being made, if this event is that.
fn picture(event: &Event) -> Option<Instant> {
    match event {
        Event::Window(window::Event::RedrawRequested(now)) => Some(*now),
        _ => None,
    }
}

/// Draws nothing that can be seen, over `bounds`, and differs from the last picture when `stamp`
/// does. The software renderer paints again only what changed and does not round that out to
/// whole pixels (`repaint.rs`), so the whole area of a movement is painted again in each picture
/// of it, and once when it has ended.
fn whole_again(renderer: &mut Renderer, bounds: Rectangle, stamp: f32) {
    renderer.fill_quad(
        Quad {
            bounds,
            border: border::rounded(stamp),
            ..Quad::default()
        },
        Color::TRANSPARENT,
    );
}

/// How much of each of the three looks of a button is shown: at rest, under the pointer and
/// pressed. They add up to one. The widget sets it, and the style of what it holds reads it.
pub type Shares = Rc<Cell<[f32; 3]>>;

const REST: usize = 0;
const HOVER: usize = 1;
const PRESSED: usize = 2;

fn only(level: usize) -> [f32; 3] {
    let mut shares = [0.0; 3];
    shares[level] = 1.0;
    shares
}

/// The three colours in these shares. They are mixed by how much of them is there, so that a face
/// that comes out of nothing does not pass through black.
pub fn mix(shares: [f32; 3], colours: [Color; 3]) -> Color {
    let mut sum = [0.0; 3];
    let mut alpha = 0.0;
    for (share, colour) in shares.into_iter().zip(colours) {
        sum[0] += share * colour.r * colour.a;
        sum[1] += share * colour.g * colour.a;
        sum[2] += share * colour.b * colour.a;
        alpha += share * colour.a;
    }
    if alpha <= 0.0 {
        return Color::TRANSPARENT;
    }
    Color::from_rgba(
        sum[0] / alpha,
        sum[1] / alpha,
        sum[2] / alpha,
        alpha.min(1.0),
    )
}

fn mixed_background(shares: [f32; 3], looks: [Option<Background>; 3]) -> Option<Background> {
    if looks.iter().all(Option::is_none) {
        return None;
    }
    let colours = looks.map(|look| match look {
        Some(Background::Color(colour)) => colour,
        _ => Color::TRANSPARENT,
    });
    Some(Background::Color(mix(shares, colours)))
}

/// Where a [`Faded`] takes the look it goes to from.
#[derive(Clone, Copy)]
enum Pointer {
    /// From the pointer over it, as Iced's button reads it.
    Reads,
    /// The window says it: 0 at rest, 1 under the pointer.
    Told(usize),
}

struct FadeState {
    shares: Tween<3>,
    level: usize,
    pressed: bool,
    key: u64,
    now: Option<Instant>,
}

/// What it holds, with its colours faded from one look to the next.
pub struct Faded<'a, Message> {
    content: Element<'a, Message>,
    shares: Shares,
    pointer: Pointer,
    motion: bool,
    /// What it is the face of, for a place in the window that different things stand at: its
    /// colours do not fade from those of another.
    key: u64,
}

impl<'a, Message> Faded<'a, Message> {
    /// A face whose look the window says: `pointed` or not. `content` draws itself from
    /// `shares`.
    pub fn told(
        content: impl Into<Element<'a, Message>>,
        shares: Shares,
        pointed: bool,
        motion: bool,
        key: u64,
    ) -> Self {
        let level = if pointed { HOVER } else { REST };
        shares.set(only(level));
        Faded {
            content: content.into(),
            shares,
            pointer: Pointer::Told(level),
            motion,
            key,
        }
    }

    fn level(&self, pressed: bool, over: bool) -> usize {
        match self.pointer {
            Pointer::Told(level) => level,
            Pointer::Reads if over && pressed => PRESSED,
            Pointer::Reads if over => HOVER,
            Pointer::Reads => REST,
        }
    }
}

/// A button whose colours fade under the pointer and when it is pressed. `style` is the style it
/// has in each status, and `enabled` is whether it has something to do when pressed. In high
/// contrast and with less motion the colours change at once.
pub fn button<'a, Message: Clone + 'a>(
    paint: Paint,
    button: pressable::Button<'a, Message>,
    style: impl Fn(&Theme, pressable::Status) -> pressable::Style + 'a,
    enabled: bool,
) -> Element<'a, Message> {
    let pointer = if enabled {
        Pointer::Reads
    } else {
        Pointer::Told(REST)
    };
    faded(paint, button, style, pointer)
}

/// The same for a button that the system, and not Iced, may say the pointer is on: Windows does
/// for the window's own buttons.
pub fn button_pointed<'a, Message: Clone + 'a>(
    paint: Paint,
    button: pressable::Button<'a, Message>,
    style: impl Fn(&Theme, pressable::Status) -> pressable::Style + 'a,
    pointed: bool,
) -> Element<'a, Message> {
    let pointer = if pointed {
        Pointer::Told(HOVER)
    } else {
        Pointer::Reads
    };
    faded(paint, button, style, pointer)
}

fn faded<'a, Message: Clone + 'a>(
    paint: Paint,
    button: pressable::Button<'a, Message>,
    style: impl Fn(&Theme, pressable::Status) -> pressable::Style + 'a,
    pointer: Pointer,
) -> Element<'a, Message> {
    let level = match pointer {
        Pointer::Told(level) => level,
        Pointer::Reads => REST,
    };
    let shares: Shares = Rc::new(Cell::new(only(level)));
    let read = shares.clone();
    let content = button.style(move |theme, status| {
        let mut look = style(theme, status);
        if status != pressable::Status::Disabled {
            let looks = [
                pressable::Status::Active,
                pressable::Status::Hovered,
                pressable::Status::Pressed,
            ]
            .map(|status| style(theme, status));
            look.background = mixed_background(read.get(), looks.map(|look| look.background));
            look.text_color = mix(read.get(), looks.map(|look| look.text_color));
        }
        look
    });
    Element::new(Faded {
        content: content.into(),
        shares,
        pointer,
        motion: paint.fades(),
        key: 0,
    })
}

impl<Message> Widget<Message, Theme, Renderer> for Faded<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<FadeState>()
    }

    fn state(&self) -> tree::State {
        let level = match self.pointer {
            Pointer::Told(level) => level,
            Pointer::Reads => REST,
        };
        tree::State::new(FadeState {
            shares: Tween::at(only(level)),
            level,
            pressed: false,
            key: self.key,
            now: None,
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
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
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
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
            .operate(&mut tree.children[0], layout, renderer, operation);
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
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        let over = cursor.is_over(layout.bounds());
        let state = tree.state.downcast_mut::<FadeState>();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) |
            Event::Touch(touch::Event::FingerPressed { .. }) => state.pressed = over,
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) |
            Event::Touch(touch::Event::FingerLifted { .. } | touch::Event::FingerLost { .. }) => {
                state.pressed = false
            },
            _ => {},
        }
        let level = self.level(state.pressed, over);
        let Some(now) = picture(event) else {
            if level != state.level {
                shell.request_redraw();
            }
            return;
        };
        // The first picture, and a place that something else now stands at, show it as it is.
        if state.now.is_none() || state.key != self.key {
            state.shares = Tween::at(only(level));
        } else if level != state.level {
            let duration = match (state.level, level) {
                (_, PRESSED) => motion::PRESS,
                (_, HOVER) => motion::HOVER_IN,
                _ => motion::HOVER_OUT,
            };
            let duration = if self.motion {
                duration
            } else {
                Duration::ZERO
            };
            state.shares.go(only(level), duration, now);
        }
        state.level = level;
        state.key = self.key;
        state.now = Some(now);
        if state.shares.moving(now) {
            shell.request_redraw_at(now + motion::FRAME);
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
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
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
        let state = tree.state.downcast_ref::<FadeState>();
        if let Some(now) = state.now {
            self.shares.set(state.shares.value(now));
        }
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

struct KnobState {
    at: Tween<1>,
    key: u64,
    now: Option<Instant>,
}

/// A switch whose knob slides. Iced's toggler takes the press and has the place; this draws it.
pub struct Switch<'a, Message> {
    toggler: Element<'a, Message>,
    on: bool,
    paint: Paint,
    key: u64,
}

impl<'a, Message> Switch<'a, Message> {
    /// `toggler` is the switch of `key`, `on` or off.
    pub fn new(toggler: impl Into<Element<'a, Message>>, on: bool, paint: Paint, key: u64) -> Self {
        Switch {
            toggler: toggler.into(),
            on,
            paint,
            key,
        }
    }

    fn end(&self) -> [f32; 1] {
        [if self.on { 1.0 } else { 0.0 }]
    }

    /// How far the colours are on their way to those of "on", with the knob at `at`. Where
    /// colours do not fade they are those of the end at once (rule 4 of `motion.md`).
    fn shade(&self, at: f32) -> f32 {
        if self.paint.fades() {
            at
        } else {
            self.end()[0]
        }
    }
}

impl<'a, Message: 'a> From<Switch<'a, Message>> for Element<'a, Message> {
    fn from(switch: Switch<'a, Message>) -> Self {
        Element::new(switch)
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Switch<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<KnobState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(KnobState {
            at: Tween::at(self.end()),
            key: self.key,
            now: None,
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.toggler)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.toggler));
    }

    fn size(&self) -> Size<Length> {
        self.toggler.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.toggler
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.toggler
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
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
        self.toggler.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        let Some(now) = picture(event) else {
            return;
        };
        let state = tree.state.downcast_mut::<KnobState>();
        if state.now.is_none() || state.key != self.key {
            state.at = Tween::at(self.end());
        } else {
            let duration = if self.paint.motion() {
                motion::SWITCH
            } else {
                Duration::ZERO
            };
            state.at.go(self.end(), duration, now);
        }
        state.key = self.key;
        state.now = Some(now);
        if state.at.moving(now) {
            shell.request_redraw_at(now + motion::FRAME);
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
        self.toggler.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<KnobState>();
        let at = state.now.map_or(self.end(), |now| state.at.value(now))[0];
        let looks = [false, true]
            .map(|on| self.paint.switch()(theme, toggler::Status::Active { is_toggled: on }));
        let shade = self.shade(at);
        let blend =
            |off: Color, on: Color| mix([1.0 - shade, shade, 0.0], [off, on, Color::TRANSPARENT]);
        let flat = |background: Background| match background {
            Background::Color(colour) => colour,
            Background::Gradient(_) => Color::TRANSPARENT,
        };
        // Iced puts the toggler's own picture in the first part of its layout.
        let track = layout
            .children()
            .next()
            .map_or(layout.bounds(), |part| part.bounds());
        let round = border::Radius::new(track.height / 2.0);
        renderer.fill_quad(
            Quad {
                bounds: track,
                border: iced::Border {
                    radius: round,
                    width: looks[0].background_border_width,
                    color: blend(
                        looks[0].background_border_color,
                        looks[1].background_border_color,
                    ),
                },
                ..Quad::default()
            },
            blend(flat(looks[0].background), flat(looks[1].background)),
        );
        let room = (looks[0].padding_ratio * track.height).round();
        let side = track.height - 2.0 * room;
        renderer.fill_quad(
            Quad {
                bounds: Rectangle {
                    x: (track.x + room + at * (track.width - track.height)).round(),
                    y: track.y + room,
                    width: side,
                    height: side,
                },
                border: iced::Border {
                    radius: round,
                    ..iced::Border::default()
                },
                ..Quad::default()
            },
            blend(flat(looks[0].foreground), flat(looks[1].foreground)),
        );
    }
}

/// Where something comes from, and goes back to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Origin {
    /// Down from a little above, and unrolling: a menu, a panel, the suggestions.
    Above,
    /// Down, the whole of it, from behind what is above it: the find bar.
    Behind,
    /// In from the left, the whole of it: the sidebar.
    Left,
}

/// How far a menu or a panel moves as it comes.
const DROP: f32 = 8.0;

/// Where `bounds` is drawn when this much of it is shown: how far it is moved, and the part of
/// the window it may be seen in.
pub fn shown_part(from: Origin, bounds: Rectangle, shown: f32) -> (Vector, Rectangle) {
    let gone = 1.0 - shown.clamp(0.0, 1.0);
    match from {
        Origin::Above => (
            Vector::new(0.0, -(gone * DROP).round()),
            Rectangle {
                height: (bounds.height * (1.0 - 0.5 * gone)).round(),
                ..bounds
            },
        ),
        Origin::Behind => (Vector::new(0.0, -(gone * bounds.height).round()), bounds),
        Origin::Left => (Vector::new(-(gone * bounds.width).round(), 0.0), bounds),
    }
}

struct SlideState {
    start: Option<Instant>,
    now: Option<Instant>,
    key: u64,
    said: bool,
}

/// What it holds, coming into the window or going out of it.
pub struct Slide<'a, Message> {
    content: Element<'a, Message>,
    from: Origin,
    /// Which thing it is: another one at the same place comes anew.
    key: u64,
    /// How long it takes. Nothing: it is just there, or just gone.
    duration: Duration,
    /// What to say once it has gone. `None` for what comes.
    gone: Option<Message>,
    /// What to say once it has come, if the window wants to know.
    came: Option<Message>,
}

/// `content` coming in, in `duration`, and `came` said when it has. With no duration it is there.
pub fn come<'a, Message: Clone + 'a>(
    content: impl Into<Element<'a, Message>>,
    from: Origin,
    key: u64,
    duration: Duration,
    came: Option<Message>,
) -> Element<'a, Message> {
    Element::new(Slide {
        content: content.into(),
        from,
        key,
        duration,
        gone: None,
        came,
    })
}

/// `content`, which has been closed, going out in `duration`, and `gone` said when it has. It
/// takes no press and no key, and it is not looked at for the accessibility tree: the window is
/// already without it.
pub fn go<'a, Message: Clone + 'a>(
    content: impl Into<Element<'a, Message>>,
    from: Origin,
    key: u64,
    duration: Duration,
    gone: Message,
) -> Element<'a, Message> {
    Element::new(Slide {
        content: content.into(),
        from,
        key,
        duration,
        gone: Some(gone),
        came: None,
    })
}

impl<Message> Slide<'_, Message> {
    /// How much of it is shown now.
    fn shown(&self, state: &SlideState) -> f32 {
        let part = match (state.start, state.now) {
            (Some(start), Some(now)) if state.key == self.key => {
                motion::progress(start, self.duration, now)
            },
            _ if self.duration.is_zero() => 1.0,
            _ => 0.0,
        };
        if self.gone.is_some() {
            1.0 - part
        } else {
            part
        }
    }
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Slide<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<SlideState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(SlideState {
            start: None,
            now: None,
            key: self.key,
            said: false,
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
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
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if self.gone.is_none() {
            self.content.as_widget_mut().operate(
                &mut tree.children[0],
                layout,
                renderer,
                operation,
            );
        }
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
        if self.gone.is_none() {
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
        let Some(now) = picture(event) else {
            return;
        };
        let state = tree.state.downcast_mut::<SlideState>();
        if state.start.is_none() || state.key != self.key {
            state.start = Some(now);
            state.key = self.key;
            state.said = false;
        }
        state.now = Some(now);
        let start = state.start.unwrap_or(now);
        if motion::progress(start, self.duration, now) < 1.0 {
            shell.request_redraw_at(now + motion::FRAME);
        } else if let Some(done) = self.gone.as_ref().or(self.came.as_ref()) &&
            !state.said
        {
            state.said = true;
            shell.publish(done.clone());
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
        // What goes does not stand in the pointer's way.
        if self.gone.is_some() {
            return mouse::Interaction::None;
        }
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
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
        let shown = self.shown(tree.state.downcast_ref::<SlideState>());
        let bounds = layout.bounds();
        whole_again(renderer, bounds, shown);
        if shown <= 0.0 {
            return;
        }
        let content = |renderer: &mut Renderer, viewport: &Rectangle| {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                layout,
                cursor,
                viewport,
            );
        };
        if shown >= 1.0 {
            content(renderer, viewport);
            return;
        }
        let (moved, part) = shown_part(self.from, bounds, shown);
        let Some(part) = part.intersection(viewport) else {
            return;
        };
        renderer.with_layer(part, |renderer| {
            renderer.with_translation(moved, |renderer| content(renderer, &(part - moved)));
        });
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        if self.gone.is_some() {
            return None;
        }
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

/// Where one thing of a [`Slots`] stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place<K> {
    /// What it is: the same thing has the same key in every picture.
    pub key: K,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Whether it is cut to its width while that changes.
    pub clips: bool,
}

struct SlotState<K> {
    key: K,
    /// Its left edge and its width, as drawn.
    drawn: Tween<2>,
    /// Whether it has not yet been in a picture.
    fresh: bool,
    /// Whether it was held and has not yet come to its place: it stays above the others.
    landing: bool,
}

struct SlotsState<K> {
    /// One for each thing, in the order of the children.
    slots: Vec<SlotState<K>>,
    /// The places of what has gone, shrinking to nothing: what each was, and its top and height.
    gone: Vec<(Tween<2>, f32, f32)>,
    now: Option<Instant>,
    stamp: f32,
    pictures: u32,
    /// Whether something was on its way in the last picture.
    moving: bool,
}

/// A face left where something was: its colour, its corner, and which things leave one.
type Ghost<K> = (Color, f32, fn(&K) -> bool);

/// Things that stand beside each other and slide to their new places: the row of tabs. Each is
/// laid out where it ends, so that presses and the accessibility tree find it there at once, and
/// drawn where it has come to.
pub struct Slots<'a, K, Message> {
    places: Vec<Place<K>>,
    contents: Vec<Element<'a, Message>>,
    width: Length,
    height: f32,
    /// Another one means that the room has changed (the window was resized): nothing slides.
    stamp: f32,
    motion: bool,
    /// The face that is left where something was, while the others close over it, its corner,
    /// and which things leave one.
    ghost: Option<Ghost<K>>,
    /// How far from the left edge of what is seen a thing on its way is still drawn.
    reach: f32,
    held: Option<Lift<K>>,
}

/// What is held by the pointer: which things, how far from their places they are drawn, and
/// the colour and corner of the ground under them.
struct Lift<K> {
    keys: Vec<K>,
    by: f32,
    colour: Color,
    corner: f32,
    inset: f32,
}

/// How far the shadow of what is held reaches.
const LIFT_SHADOW: f32 = 6.0;

impl<'a, K: Copy + PartialEq + 'static, Message: 'a> Slots<'a, K, Message> {
    pub fn new(
        items: Vec<(Place<K>, Element<'a, Message>)>,
        width: Length,
        height: f32,
        stamp: f32,
        motion: bool,
    ) -> Self {
        let (places, contents) = items.into_iter().unzip();
        Slots {
            places,
            contents,
            width,
            height,
            stamp,
            motion,
            ghost: None,
            reach: 0.0,
            held: None,
        }
    }

    /// Draws the things of `keys` `by` pixels from their places, above all the others and with
    /// one ground and shadow under them: the first of `keys` in the row, `inset` from the edges
    /// of its place. They go there at once; let go, they slide from there to their places.
    pub fn lift(mut self, keys: Vec<K>, by: f32, colour: Color, corner: f32, inset: f32) -> Self {
        self.held = Some(Lift {
            keys,
            by,
            colour,
            corner,
            inset,
        });
        self
    }

    /// How far from its place the thing of `key` is held, if it is.
    fn held_by(&self, key: K) -> Option<f32> {
        self.held
            .as_ref()
            .filter(|held| held.keys.contains(&key))
            .map(|held| held.by)
    }

    /// Leaves a face of this colour and corner where something of `which` has gone, shrinking.
    pub fn ghost(mut self, colour: Color, corner: f32, which: fn(&K) -> bool) -> Self {
        self.ghost = Some((colour, corner, which));
        self
    }

    /// While things slide, draws them up to `reach` from the left edge of what is seen, also
    /// where that is past the end the row has now: what stood after a tab that closed comes
    /// from there.
    pub fn reach(mut self, reach: f32) -> Self {
        self.reach = reach;
        self
    }
}

impl<'a, K: Copy + PartialEq + 'static, Message: 'a> std::convert::From<Slots<'a, K, Message>>
    for Element<'a, Message>
{
    fn from(slots: Slots<'a, K, Message>) -> Self {
        Element::new(slots)
    }
}

impl<K: Copy + PartialEq + 'static, Message> Widget<Message, Theme, Renderer>
    for Slots<'_, K, Message>
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<SlotsState<K>>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(SlotsState {
            slots: self
                .places
                .iter()
                .map(|place| SlotState {
                    key: place.key,
                    drawn: Tween::at([place.x, place.width]),
                    fresh: false,
                    landing: false,
                })
                .collect(),
            gone: Vec::new(),
            now: None,
            stamp: self.stamp,
            pictures: 0,
            moving: false,
        })
    }

    fn children(&self) -> Vec<Tree> {
        self.contents.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        // What each child keeps goes with its key, not with its place in the list.
        let state = tree.state.downcast_mut::<SlotsState<K>>();
        let mut before: Vec<Option<(SlotState<K>, Tree)>> = std::mem::take(&mut state.slots)
            .into_iter()
            .zip(std::mem::take(&mut tree.children))
            .map(Some)
            .collect();
        for (place, content) in self.places.iter().zip(&self.contents) {
            let found = before
                .iter_mut()
                .find(|slot| slot.as_ref().is_some_and(|(slot, _)| slot.key == place.key))
                .and_then(Option::take);
            let (slot, child) = match found {
                Some((slot, mut child)) => {
                    child.diff(content);
                    (slot, child)
                },
                None => (
                    SlotState {
                        key: place.key,
                        drawn: Tween::at([place.x, place.width]),
                        fresh: true,
                        landing: false,
                    },
                    Tree::new(content),
                ),
            };
            let mut slot = slot;
            // Also when no picture is made before it is let go.
            if let Some(by) = self.held_by(place.key) {
                slot.drawn = Tween::at([place.x + by, place.width]);
                slot.fresh = false;
                slot.landing = true;
            }
            state.slots.push(slot);
            tree.children.push(child);
        }
        for (slot, _) in before.into_iter().flatten() {
            if !self.ghost.is_some_and(|(_, _, which)| which(&slot.key)) {
                continue;
            }
            // Its top and height are not kept: what leaves a face is as high as the row.
            let [x, width] = state
                .now
                .map_or(slot.drawn.target(), |now| slot.drawn.value(now));
            state.gone.push((Tween::at([x, width]), 0.0, self.height));
        }
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, Length::Fixed(self.height))
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let children = self
            .contents
            .iter_mut()
            .zip(&mut tree.children)
            .zip(&self.places)
            .map(|((content, tree), place)| {
                let size = Size::new(place.width, place.height);
                content
                    .as_widget_mut()
                    .layout(tree, renderer, &layout::Limits::new(Size::ZERO, size))
                    .move_to((place.x, place.y))
            })
            .collect();
        layout::Node::with_children(
            limits.resolve(self.width, self.height, Size::ZERO),
            children,
        )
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
            for ((content, tree), layout) in self
                .contents
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
            {
                content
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
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        for ((content, tree), layout) in self
            .contents
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            content.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }
        let Some(now) = picture(event) else {
            return;
        };
        let state = tree.state.downcast_mut::<SlotsState<K>>();
        let snap = !self.motion || state.now.is_none() || state.stamp != self.stamp;
        let mut moving = false;
        for (slot, place) in state.slots.iter_mut().zip(&self.places) {
            if let Some(by) = self.held_by(place.key) {
                slot.drawn = Tween::at([place.x + by, place.width]);
                slot.fresh = false;
                slot.landing = true;
                continue;
            }
            let end = [place.x, place.width];
            if snap {
                slot.drawn = Tween::at(end);
            } else {
                if slot.fresh {
                    // It opens: from nothing, where it will stand.
                    slot.drawn = Tween::at([place.x, 0.0]);
                }
                slot.drawn.go(end, motion::TABS, now);
            }
            slot.fresh = false;
            let slides = slot.drawn.moving(now);
            slot.landing &= slides;
            moving |= slides;
        }
        if snap {
            state.gone.clear();
        }
        for (gone, _, _) in &mut state.gone {
            let [x, width] = gone.target();
            if width > 0.0 {
                gone.go([x, 0.0], motion::TABS, now);
            }
        }
        state.gone.retain(|(gone, _, _)| gone.moving(now));
        moving |= !state.gone.is_empty();
        state.now = Some(now);
        state.stamp = self.stamp;
        // The picture in which the movement ends is painted again as a whole too.
        if moving || state.moving {
            state.pictures = state.pictures.wrapping_add(1);
        }
        state.moving = moving;
        if moving {
            shell.request_redraw_at(now + motion::FRAME);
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
        self.contents
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|((content, tree), layout)| {
                content
                    .as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer)
            })
            .max()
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
        let state = tree.state.downcast_ref::<SlotsState<K>>();
        let origin = layout.bounds();
        // The right edge of what may be drawn on: further than what is seen while something
        // comes from there.
        let mut right = viewport.x + viewport.width;
        if let Some(now) = state.now.filter(|_| state.moving) {
            let extent = state
                .slots
                .iter()
                .map(|slot| {
                    let [x, width] = slot.drawn.value(now);
                    origin.x + x + width
                })
                .fold(right, f32::max);
            right = extent.min(viewport.x + self.reach).max(right);
        }
        let viewport = &Rectangle {
            width: right - viewport.x,
            ..*viewport
        };
        let painted = Rectangle {
            width: origin.width.max(right - origin.x),
            ..origin
        };
        whole_again(renderer, painted, (state.pictures % 16) as f32);
        if let (Some(now), Some((colour, corner, _))) = (state.now, self.ghost) {
            for (gone, y, height) in &state.gone {
                let [x, width] = gone.value(now);
                if width >= 1.0 {
                    renderer.fill_quad(
                        Quad {
                            bounds: Rectangle {
                                x: (origin.x + x).round(),
                                y: origin.y + y + 2.0,
                                width: width.round(),
                                height: height - 4.0,
                            },
                            border: border::rounded(corner),
                            ..Quad::default()
                        },
                        colour,
                    );
                }
            }
        }
        // What is held, or on its way home from there, is drawn last, over the rest. It has no
        // layer more than at rest: its ground is in the layer of the first of it.
        let layouts: Vec<Layout<'_>> = layout.children().collect();
        let mut order: Vec<usize> = (0..self.places.len()).collect();
        order.sort_by_key(|&at| {
            self.held_by(self.places[at].key).is_some() || state.slots[at].landing
        });
        let mut ground = self.held.as_ref();
        for at in order {
            let (content, tree, layout) = (&self.contents[at], &tree.children[at], layouts[at]);
            let (slot, place) = (&state.slots[at], &self.places[at]);
            let held = self.held_by(place.key);
            let [x, width] = match (held, state.now) {
                (Some(by), _) => [place.x + by, place.width],
                (None, Some(now)) => slot.drawn.value(now),
                (None, None) => [place.x, place.width],
            };
            let held = held.is_some();
            let width = if slot.fresh && self.motion && state.now.is_some() {
                0.0
            } else {
                width
            };
            let moved = Vector::new((x - place.x).round(), 0.0);
            let cut = place.clips && width < place.width - 0.5;
            // Each thing has its layer in every picture, at rest too, and one that opens from
            // nothing is a pixel wide, so that what it holds pushes its own layers. The software
            // renderer compares the layers of two pictures by their place in the list: one more
            // or one fewer and it paints the whole window again (issue #1746).
            let seen = if !place.clips {
                // A thing that is not cut is seen wherever it has come to, along the row. Its
                // layer is no higher than it is: the software renderer pays for a layer by its
                // size in every picture.
                Rectangle {
                    y: layout.bounds().y,
                    height: layout.bounds().height,
                    ..*viewport
                }
                .intersection(viewport)
            } else if moved.x == 0.0 && !cut && !held {
                layout.bounds().intersection(viewport)
            } else {
                // The layer of what is held has room for the shadow at its sides.
                let shadow = if held { LIFT_SHADOW } else { 0.0 };
                Rectangle {
                    x: (origin.x + x).round() - shadow,
                    width: width.round().max(1.0) + 2.0 * shadow,
                    ..layout.bounds()
                }
                .intersection(viewport)
            };
            let Some(seen) = seen.filter(|seen| seen.width >= 1.0) else {
                continue;
            };
            // The processor draws no shadow (`raised.rs`): it would stay behind the held tab.
            let shadow = match renderer.drawer() {
                Drawer::Card => iced::Shadow {
                    color: Color::from_rgba(0.0, 0.0, 0.0, 0.35),
                    offset: Vector::new(0.0, 1.0),
                    blur_radius: LIFT_SHADOW,
                },
                Drawer::Processor => iced::Shadow::default(),
            };
            renderer.with_layer(seen, |renderer| {
                // One ground under all that is held: the first of it is a tab, the band of an
                // open group, or the label of a folded one, and each is as wide as the whole.
                if held && let Some(lift) = ground.take() {
                    let face = Rectangle {
                        x: (origin.x + x).round(),
                        width: width.round(),
                        ..layout.bounds()
                    };
                    renderer.fill_quad(
                        Quad {
                            bounds: face.shrink(lift.inset),
                            border: border::rounded(lift.corner),
                            shadow,
                            ..Quad::default()
                        },
                        lift.colour,
                    );
                }
                renderer.with_translation(moved, |renderer| {
                    content.as_widget().draw(
                        tree,
                        renderer,
                        theme,
                        style,
                        layout,
                        cursor,
                        &(seen - moved),
                    );
                });
            });
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        overlay::from_children(
            &mut self.contents,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

struct RunningState {
    start: Option<Instant>,
    now: Option<Instant>,
}

/// The line that shows a page is loading, along the lower edge of what it is laid over (rules NG1
/// and NG2). It moves evenly, by the clock. With less motion it stands still.
pub struct Running {
    paint: Paint,
    thickness: f32,
}

impl Running {
    pub fn new(paint: Paint, thickness: f32) -> Self {
        Running { paint, thickness }
    }

    /// The line's left edge and width in a place this wide, `phase` of the way.
    pub fn line(width: f32, phase: f32, motion: bool) -> (f32, f32) {
        let [before, line, _] = crate::loading::portions(phase, !motion);
        let part = |share: u16| (f32::from(share) / 1000.0 * width).round();
        (part(before), part(line))
    }

    fn phase(state: &RunningState) -> f32 {
        match (state.start, state.now) {
            (Some(start), Some(now)) => motion::loading_phase(now.saturating_duration_since(start)),
            _ => 0.0,
        }
    }
}

impl<'a, Message: 'a> std::convert::From<Running> for Element<'a, Message> {
    fn from(running: Running) -> Self {
        Element::new(running)
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Running {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<RunningState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(RunningState {
            start: None,
            now: None,
        })
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let Some(now) = picture(event) else {
            return;
        };
        let state = tree.state.downcast_mut::<RunningState>();
        state.start.get_or_insert(now);
        state.now = Some(now);
        if self.paint.motion() {
            shell.request_redraw_at(now + motion::LOADING_FRAME);
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let phase = Running::phase(tree.state.downcast_ref::<RunningState>());
        let bounds = layout.bounds();
        let (before, width) = Running::line(bounds.width, phase, self.paint.motion());
        let strip = Rectangle {
            y: bounds.y + bounds.height - self.thickness,
            height: self.thickness,
            ..bounds
        };
        whole_again(renderer, strip, phase);
        let look = self.paint.loading()(theme);
        renderer.fill_quad(
            Quad {
                bounds: Rectangle {
                    x: strip.x + before,
                    width,
                    ..strip
                },
                ..Quad::default()
            },
            look.background
                .unwrap_or(Background::Color(Color::TRANSPARENT)),
        );
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use iced::widget::Space;
    use iced::window::RedrawRequest;
    use iced::{Font, Pixels, Point};

    use super::*;
    use crate::look::{Colours, Scheme, System, Variant};

    const MS: Duration = Duration::from_millis(1);

    fn paint() -> Paint {
        Paint::new(Colours::new(
            Scheme::Fjord,
            Variant::Light,
            &System::default(),
        ))
    }

    /// The shares of the three looks of the [`Faded`] whose tree this is.
    pub(crate) fn shares_of(tree: &Tree, now: Instant) -> [f32; 3] {
        tree.state.downcast_ref::<FadeState>().shares.value(now)
    }

    /// When the [`Slide`] whose tree this is started.
    pub(crate) fn started(tree: &Tree) -> Option<Instant> {
        tree.state.downcast_ref::<SlideState>().start
    }

    /// A widget as Iced holds it from one picture to the next.
    pub(crate) struct Held<'a> {
        pub(crate) element: Element<'a, u32>,
        pub(crate) tree: Tree,
        pub(crate) renderer: Renderer,
        pub(crate) said: Vec<u32>,
    }

    impl<'a> Held<'a> {
        pub(crate) fn new(element: impl Into<Element<'a, u32>>) -> Self {
            let element = element.into();
            let tree = Tree::new(&element);
            Held {
                element,
                tree,
                renderer: crate::drawing::processor_renderer(Font::DEFAULT, Pixels(16.0)),
                said: Vec::new(),
            }
        }

        /// Another view of the window.
        pub(crate) fn view(mut self, element: impl Into<Element<'a, u32>>) -> Self {
            self.element = element.into();
            self.tree.diff(&self.element);
            self
        }

        pub(crate) fn layout(&mut self) -> layout::Node {
            let limits = layout::Limits::new(Size::ZERO, Size::new(600.0, 100.0));
            self.element
                .as_widget_mut()
                .layout(&mut self.tree, &self.renderer, &limits)
        }

        /// What is asked for after `event`, with the pointer at `at`.
        pub(crate) fn tell(&mut self, event: Event, at: Option<Point>) -> RedrawRequest {
            let node = self.layout();
            let mut shell = Shell::new(&mut self.said);
            self.element.as_widget_mut().update(
                &mut self.tree,
                &event,
                Layout::new(&node),
                at.map_or(mouse::Cursor::Unavailable, mouse::Cursor::Available),
                &self.renderer,
                &mut iced::advanced::clipboard::Null,
                &mut shell,
                &Rectangle::with_size(Size::new(600.0, 100.0)),
            );
            shell.redraw_request()
        }

        /// A picture at `now`: whether another one is asked for.
        pub(crate) fn picture(&mut self, now: Instant, at: Option<Point>) -> bool {
            let event = Event::Window(window::Event::RedrawRequested(now));
            self.tell(event, at) != RedrawRequest::Wait
        }
    }

    fn pressed() -> Event {
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
    }

    fn released() -> Event {
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
    }

    fn faded(paint: Paint) -> Element<'static, u32> {
        let face = iced::widget::button(Space::new().width(40).height(20))
            .padding(0)
            .on_press(1);
        button(paint, face, paint.button(), true)
    }

    fn shares(held: &Held<'_>, now: Instant) -> [f32; 3] {
        held.tree
            .state
            .downcast_ref::<FadeState>()
            .shares
            .value(now)
    }

    #[test]
    fn a_colour_fades_under_the_pointer_and_when_pressed_and_then_rests() {
        let start = Instant::now();
        let over = Some(Point::new(5.0, 5.0));
        let mut held = Held::new(faded(paint()));
        assert!(!held.picture(start, None), "at rest");
        assert!(held.picture(start + MS, over), "it fades in");
        let part = shares(&held, start + 30 * MS);
        assert!(part[HOVER] > 0.0 && part[HOVER] < 1.0, "{part:?}");
        assert!(
            !held.picture(start + 200 * MS, over),
            "and then it is there"
        );
        assert_eq!(shares(&held, start + 200 * MS), only(HOVER));

        held.tell(pressed(), over);
        assert!(held.picture(start + 210 * MS, over));
        assert!(!held.picture(start + 270 * MS, over));
        assert_eq!(shares(&held, start + 270 * MS), only(PRESSED));
        held.tell(released(), over);
        // The press acted at the lift, whatever the colour was doing.
        assert_eq!(held.said, [1]);

        assert!(held.picture(start + 300 * MS, None), "it fades out");
        assert!(!held.picture(start + 500 * MS, None));
        assert_eq!(shares(&held, start + 500 * MS), only(REST));
    }

    #[test]
    fn with_less_motion_a_colour_changes_at_once() {
        let start = Instant::now();
        let over = Some(Point::new(5.0, 5.0));
        let mut held = Held::new(faded(paint().with_motion(false)));
        assert!(!held.picture(start, None));
        assert!(!held.picture(start + MS, over));
        assert_eq!(shares(&held, start + MS), only(HOVER));
    }

    #[test]
    fn colours_are_mixed_without_passing_through_black() {
        let white = Color::WHITE;
        let none = Color::TRANSPARENT;
        let half = mix([0.5, 0.5, 0.0], [none, white, none]);
        assert_eq!((half.r, half.g, half.b, half.a), (1.0, 1.0, 1.0, 0.5));
        assert_eq!(mix(only(HOVER), [none, white, none]), white);
    }

    fn switch(on: bool, paint: Paint) -> Element<'static, u32> {
        let drawn = iced::widget::toggler(on).on_toggle(|_| 1);
        Switch::new(drawn, on, paint, 7).into()
    }

    #[test]
    fn the_knob_of_a_switch_slides() {
        let start = Instant::now();
        let at = |held: &Held<'_>, now| held.tree.state.downcast_ref::<KnobState>().at.value(now);
        let mut held = Held::new(switch(false, paint()));
        assert!(!held.picture(start, None));
        held = held.view(switch(true, paint()));
        assert!(held.picture(start + MS, None));
        let middle = at(&held, start + 40 * MS)[0];
        assert!(middle > 0.0 && middle < 1.0, "{middle}");
        assert!(!held.picture(start + 200 * MS, None));
        assert_eq!(at(&held, start + 200 * MS), [1.0]);

        let still = paint().with_motion(false);
        held = held.view(switch(false, still));
        assert!(!held.picture(start + 300 * MS, None));
        assert_eq!(at(&held, start + 300 * MS), [0.0]);
    }

    #[test]
    fn in_high_contrast_a_switch_changes_its_colours_at_once() {
        let contrast = Paint::new(Colours::new(
            Scheme::Fjord,
            Variant::HighContrast,
            &System::default(),
        ));
        let drawn = |paint| Switch::<u32>::new(Space::new(), true, paint, 7).shade(0.25);
        assert_eq!(drawn(contrast), 1.0);
        assert_eq!(drawn(paint()), 0.25);
    }

    fn block() -> Element<'static, u32> {
        iced::widget::button(Space::new().width(40).height(20))
            .padding(0)
            .on_press(1)
            .into()
    }

    #[test]
    fn what_comes_takes_a_press_at_once_and_stops_asking_for_pictures() {
        let start = Instant::now();
        let mut held = Held::new(come(block(), Origin::Above, 3, 100 * MS, None));
        assert!(held.picture(start, None));
        let at = Some(Point::new(5.0, 5.0));
        held.tell(pressed(), at);
        held.tell(released(), at);
        assert_eq!(held.said, [1], "in the middle of the movement");
        assert!(held.picture(start + 50 * MS, None));
        assert!(!held.picture(start + 100 * MS, None));
    }

    #[test]
    fn what_goes_takes_no_press_and_says_once_that_it_has_gone() {
        let start = Instant::now();
        let mut held = Held::new(go(block(), Origin::Above, 3, 80 * MS, 9));
        assert!(held.picture(start, None));
        let at = Some(Point::new(5.0, 5.0));
        held.tell(pressed(), at);
        held.tell(released(), at);
        assert!(held.said.is_empty(), "a press goes past it");
        assert!(!held.picture(start + 80 * MS, None));
        assert!(!held.picture(start + 90 * MS, None));
        assert_eq!(held.said, [9]);
    }

    #[test]
    fn what_comes_says_once_that_it_has_come() {
        let start = Instant::now();
        let mut held = Held::new(come(block(), Origin::Left, 3, 100 * MS, Some(8)));
        assert!(held.picture(start, None));
        assert!(held.picture(start + 50 * MS, None));
        assert!(held.said.is_empty());
        held.picture(start + 100 * MS, None);
        held.picture(start + 110 * MS, None);
        assert_eq!(held.said, [8]);
    }

    #[test]
    fn with_no_length_a_thing_is_there_or_gone_at_once() {
        let start = Instant::now();
        let mut held = Held::new(come(block(), Origin::Left, 3, Duration::ZERO, None));
        assert!(!held.picture(start, None));
        let mut held = Held::new(go(block(), Origin::Left, 3, Duration::ZERO, 9));
        assert!(!held.picture(start, None));
        assert_eq!(held.said, [9]);
    }

    #[test]
    fn a_thing_slides_from_above_from_behind_or_from_the_left() {
        let bounds = Rectangle {
            x: 10.0,
            y: 20.0,
            width: 100.0,
            height: 40.0,
        };
        for from in [Origin::Above, Origin::Behind, Origin::Left] {
            assert_eq!(shown_part(from, bounds, 1.0), (Vector::ZERO, bounds));
        }
        let (moved, part) = shown_part(Origin::Above, bounds, 0.0);
        assert_eq!((moved.y, part.height), (-DROP, 20.0));
        assert_eq!(shown_part(Origin::Behind, bounds, 0.5).0.y, -20.0);
        assert_eq!(shown_part(Origin::Left, bounds, 0.25).0.x, -75.0);
    }

    /// A row of tabs with these keys, each 100 wide, one after the other.
    fn row(keys: &[u32], stamp: f32, motion: bool) -> Element<'static, u32> {
        let items = keys
            .iter()
            .enumerate()
            .map(|(at, &key)| {
                let place = Place {
                    key,
                    x: 100.0 * at as f32,
                    y: 0.0,
                    width: 100.0,
                    height: 30.0,
                    clips: true,
                };
                let face = iced::widget::button(Space::new().width(Length::Fill))
                    .width(100)
                    .height(30)
                    .padding(0)
                    .on_press(key);
                (place, face.into())
            })
            .collect();
        Slots::new(items, Length::Fill, 30.0, stamp, motion).into()
    }

    /// Where the thing with this key is drawn at `now`: its left edge and width.
    fn drawn(held: &Held<'_>, key: u32, now: Instant) -> [f32; 2] {
        let state = held.tree.state.downcast_ref::<SlotsState<u32>>();
        let slot = state.slots.iter().find(|slot| slot.key == key);
        slot.expect("in the row").drawn.value(now)
    }

    #[test]
    fn tabs_slide_when_one_opens_closes_or_changes_places() {
        let start = Instant::now();
        let mut held = Held::new(row(&[1, 2], 0.0, true));
        assert!(!held.picture(start, None), "the first picture is at rest");

        // One opens: it grows from nothing where it will stand.
        held = held.view(row(&[1, 2, 3], 0.0, true));
        assert!(held.picture(start + MS, None));
        assert_eq!(drawn(&held, 3, start + MS), [200.0, 0.0]);
        assert!(!held.picture(start + 200 * MS, None));
        assert_eq!(drawn(&held, 3, start + 200 * MS), [200.0, 100.0]);

        // Two change places: each goes the other's way.
        held = held.view(row(&[2, 1, 3], 0.0, true));
        assert!(held.picture(start + 300 * MS, None));
        let middle = drawn(&held, 1, start + 340 * MS)[0];
        assert!(middle > 0.0 && middle < 100.0, "{middle}");
        assert!(!held.picture(start + 500 * MS, None));
        assert_eq!(drawn(&held, 1, start + 500 * MS), [100.0, 100.0]);

        // One closes: what stands after it slides into its place.
        held = held.view(row(&[2, 3], 0.0, true));
        assert!(held.picture(start + 600 * MS, None));
        assert_eq!(drawn(&held, 3, start + 600 * MS), [200.0, 100.0]);
        assert!(
            !held.picture(start + 800 * MS, None),
            "and then all is still"
        );
        assert_eq!(drawn(&held, 3, start + 800 * MS), [100.0, 100.0]);
    }

    #[test]
    fn the_picture_in_which_a_slide_ends_is_painted_as_a_whole() {
        let start = Instant::now();
        let stamp = |held: &Held<'_>| held.tree.state.downcast_ref::<SlotsState<u32>>().pictures;
        let mut held = Held::new(row(&[1, 2], 0.0, true));
        held.picture(start, None);
        held = held.view(row(&[2, 1], 0.0, true));
        held.picture(start + MS, None);
        let on_the_way = stamp(&held);
        held.picture(start + 200 * MS, None);
        let at_the_end = stamp(&held);
        assert_ne!(at_the_end, on_the_way);
        held.picture(start + 210 * MS, None);
        assert_eq!(stamp(&held), at_the_end, "then nothing is painted again");
    }

    #[test]
    fn only_what_is_asked_to_leaves_a_face_behind() {
        let start = Instant::now();
        let faces = |keys: &[u32]| -> Element<'static, u32> {
            let items = keys
                .iter()
                .enumerate()
                .map(|(at, &key)| {
                    let place = Place {
                        key,
                        x: 100.0 * at as f32,
                        y: 0.0,
                        width: 100.0,
                        height: 30.0,
                        clips: true,
                    };
                    (place, Space::new().into())
                })
                .collect();
            Slots::new(items, Length::Fill, 30.0, 0.0, true)
                .ghost(Color::BLACK, 0.0, |key| *key != 1)
                .into()
        };
        let mut held = Held::new(faces(&[1, 2, 3]));
        held.picture(start, None);
        held = held.view(faces(&[3]));
        held.picture(start + MS, None);
        assert_eq!(
            held.tree.state.downcast_ref::<SlotsState<u32>>().gone.len(),
            1
        );
    }

    #[test]
    fn what_was_held_stays_above_the_others_until_it_is_home() {
        let start = Instant::now();
        let lifted = |by: Option<f32>| -> Element<'static, u32> {
            let items = [1_u32, 2]
                .iter()
                .enumerate()
                .map(|(at, &key)| {
                    let place = Place {
                        key,
                        x: 100.0 * at as f32,
                        y: 0.0,
                        width: 100.0,
                        height: 30.0,
                        clips: true,
                    };
                    (place, Space::new().into())
                })
                .collect();
            let slots = Slots::new(items, Length::Fill, 30.0, 0.0, true);
            match by {
                Some(by) => slots.lift(vec![1], by, Color::WHITE, 0.0, 0.0),
                None => slots,
            }
            .into()
        };
        let landing = |held: &Held<'_>| -> Vec<bool> {
            let state = held.tree.state.downcast_ref::<SlotsState<u32>>();
            state.slots.iter().map(|slot| slot.landing).collect()
        };
        let mut held = Held::new(lifted(None));
        held.picture(start, None);
        held = held.view(lifted(Some(60.0)));
        held.picture(start + MS, None);
        held = held.view(lifted(None));
        assert!(held.picture(start + 10 * MS, None), "it slides home");
        assert_eq!(landing(&held), [true, false]);
        held.picture(start + 400 * MS, None);
        assert_eq!(landing(&held), [false, false]);
    }

    #[test]
    fn a_press_in_the_middle_of_a_slide_finds_the_end() {
        let start = Instant::now();
        let mut held = Held::new(row(&[1, 2], 0.0, true));
        held.picture(start, None);
        held = held.view(row(&[2], 0.0, true));
        held.picture(start + MS, None);
        // Drawn from the second place still, and already pressed in the first.
        assert_eq!(drawn(&held, 2, start + MS), [100.0, 100.0]);
        let at = Some(Point::new(5.0, 5.0));
        held.tell(pressed(), at);
        held.tell(released(), at);
        assert_eq!(held.said, [2]);
        let node = held.layout();
        assert_eq!(node.children()[0].bounds().x, 0.0);
    }

    #[test]
    fn a_resized_window_and_less_motion_slide_nothing() {
        let start = Instant::now();
        for (stamp, motion) in [(1.0, true), (0.0, false)] {
            let mut held = Held::new(row(&[1, 2], 0.0, motion));
            held.picture(start, None);
            held = held.view(row(&[2, 1, 3], stamp, motion));
            assert!(!held.picture(start + MS, None), "{stamp} {motion}");
            assert_eq!(drawn(&held, 1, start + MS), [100.0, 100.0]);
            assert_eq!(drawn(&held, 3, start + MS), [200.0, 100.0]);
        }
    }

    #[test]
    fn the_loading_line_moves_unless_there_is_less_motion() {
        let start = Instant::now();
        let mut held = Held::new(Running::new(paint(), 2.0));
        assert!(held.picture(start, None));
        assert!(held.picture(start + 500 * MS, None), "it goes on");
        let (early, _) = Running::line(1000.0, motion::loading_phase(500 * MS), true);
        let (later, width) = Running::line(1000.0, motion::loading_phase(1000 * MS), true);
        assert!(later > early);
        assert_eq!(width, 250.0);
        let mut held = Held::new(Running::new(paint().with_motion(false), 2.0));
        assert!(!held.picture(start, None));
        assert_eq!(
            Running::line(1000.0, 0.1, false),
            Running::line(1000.0, 0.7, false)
        );
    }
}
