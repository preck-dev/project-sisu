// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window listens for: the keys and the pointer, whichever widget gets them, the steps
//! of the loading mark and the wake-ups of the engine.

use super::windows::{Routed, Windows};
use super::*;

/// Everything the windows listen for, each message with the window it is for, or for all of
/// them.
pub(super) fn subscription(windows: &Windows) -> Subscription<Routed> {
    macro_rules! listen {
        ($read:ident) => {
            event::listen_with(|event, status, window| {
                $read(event, status, window).map(|message| Routed::One(window, message))
            })
        };
    }
    let mut subscriptions = vec![
        Subscription::run(wake_messages).map(Routed::Every),
        window::events().filter_map(|(window, event)| {
            window_message(event).map(|message| Routed::One(window, message))
        }),
        window::close_events().map(Routed::Closed),
        // Heard only for a window that does not close by itself (`exit_on_close_request`), as
        // a private one must not: it may have to ask first (rule PV5).
        window::close_requests().map(|window| Routed::One(window, Message::CloseRequested)),
    ];
    subscriptions.push(listen!(keyboard_of));
    subscriptions.push(listen!(settings_input_of));
    subscriptions.push(listen!(left_press));
    subscriptions.push(listen!(pointer_down));
    subscriptions.push(listen!(input_seen));
    subscriptions.push(listen!(page_ime_of));
    subscriptions.push(listen!(ctrl_of));
    // The button may be let go anywhere: the drag of a tab ends where it is. This is listened
    // for at all times, not only while a tab is held: a subscription that is added when the
    // press arrives comes too late for a release that follows within a few thousandths of a
    // second (a scripted pointer, a touchpad tap), the drag then never ends, and the next
    // move of the pointer carries the tab along (issue #471).
    subscriptions.push(listen!(left_release));
    // Listened for at all times too, for the same reason.
    subscriptions.push(listen!(press_over));
    // Where the pointer goes while a tab is held, also out of the row and out of the window.
    if windows.apps().any(|app| app.hand.is_down()) {
        subscriptions.push(listen!(pointer_at));
    }
    // A full row scrolls a step for each picture while a tab is held near an end of it.
    if windows.apps().any(|app| app.drag_scrolls()) {
        subscriptions.push(window::frames().map(|now| Routed::Every(Message::DragScroll(now))));
    }
    if windows.apps().any(|app| app.load != Load::Idle) {
        subscriptions.push(Subscription::run(load_steps).map(Routed::Every));
    }
    subscriptions.push(
        Subscription::run(bridge::events)
            .map(|(window, event)| Routed::One(window, Message::Platform(event))),
    );
    subscriptions
        .push(system::theme_changes().map(|mode| Routed::Every(Message::SystemMode(mode))));
    #[cfg(windows)]
    subscriptions.push(Subscription::run(frame::events).map(|(window, button)| {
        Routed::One(window, Message::Chrome(ChromeMessage::Hover(button)))
    }));
    #[cfg(windows)]
    subscriptions.push(Subscription::run(appearance::changes).map(
        |(contrast, cues, motion, scroll_bars)| {
            Routed::Every(Message::SystemContrast(contrast, cues, motion, scroll_bars))
        },
    ));
    // The runs that end by themselves are the first window's.
    if let Some((window, app)) = windows.first() {
        if let Some(run) = &app.smooth {
            let rate = app
                .engine
                .as_ref()
                .and_then(|engine| engine.clock().timing().rate);
            subscriptions.push(
                run.subscription(rate)
                    .with(window)
                    .map(|(window, message)| Routed::One(window, message)),
            );
        }
        if app.script.is_some() {
            // The script is looked at once for every picture the window draws, which also gives
            // the time-out something to count with.
            subscriptions.push(
                window::frames()
                    .with(window)
                    .map(|(window, _)| Routed::One(window, Message::Tick)),
            );
        }
    }
    if windows.checks() {
        subscriptions.push(Subscription::run(check_steps).map(|()| Routed::Check));
    }
    Subscription::batch(subscriptions)
}

/// Reads what the system says of the window itself.
fn window_message(event: window::Event) -> Option<Message> {
    match event {
        window::Event::Rescaled(scale) => Some(Message::Scale(scale)),
        window::Event::Resized(size) => Some(Message::Width(size.width, size.height)),
        window::Event::Focused => Some(Message::WindowFocused),
        window::Event::Unfocused => Some(Message::WindowUnfocused),
        _ => None,
    }
}

/// Reads every press and release of a key, whether a widget used it or not: Ctrl+L must work
/// while the cursor is in the field, and Escape is what ends editing it. One listener for all
/// that a key says to the window: each listener is a stream of its own, and with more than one
/// the release could be heard before what the press did.
fn keyboard_of(event: iced::Event, _status: event::Status, _window: window::Id) -> Option<Message> {
    match event {
        iced::Event::Keyboard(
            event @ (keyboard::Event::KeyPressed { .. } | keyboard::Event::KeyReleased { .. }),
        ) => Some(Message::Keyboard(event)),
        _ => None,
    }
}

/// What a press or a release says, in the order the window takes it in:
///
/// - the shortcut, if the press is one the window knows;
/// - the press as the table of commands writes keys (`Ctrl+,`, `Alt+Left`, `F9`), whatever the
///   key is: the keys that a person gave a command, and the keys that the row of the settings
///   page that waits for new keys takes (rule EK2);
/// - the press or release for the page, which is given it when the keyboard is on it (issue
///   #331). Whether it is, and whether the key is the window's, is decided where the message is
///   taken (`keys.rs`).
pub(super) fn key_messages(event: keyboard::Event) -> impl Iterator<Item = Message> {
    let (shortcut, chord) = match &event {
        keyboard::Event::KeyPressed { key, modifiers, .. } => (
            keys::shortcut(key, *modifiers).map(Message::Key),
            keys::chord(key, *modifiers).map(Message::Chord),
        ),
        _ => (None, None),
    };
    shortcut
        .into_iter()
        .chain(chord)
        .chain([Message::PageKey(event)])
}

/// Reads what the system's input method says, which is for the page when the keyboard is on it
/// and a field of it takes text (issue #331).
fn page_ime_of(event: iced::Event, _status: event::Status, _window: window::Id) -> Option<Message> {
    match event {
        iced::Event::InputMethod(event) => Some(Message::PageIme(event)),
        _ => None,
    }
}

/// Reads Ctrl being pressed or let go, which turns the wheel over the page into zoom (rule PZ1 of
/// `docs/design/ux/find-and-zoom.md`).
fn ctrl_of(event: iced::Event, _status: event::Status, _window: window::Id) -> Option<Message> {
    match event {
        iced::Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
            Some(Message::ModifiersHeld {
                ctrl: modifiers.control(),
                shift: modifiers.shift(),
            })
        },
        _ => None,
    }
}

/// Reads the keys that only the settings page uses: Up and Down, Alt+Down, Ctrl+F, Backspace,
/// and the characters that are typed into its fields. The window sends them to the page when the
/// page has the keyboard, and drops them otherwise.
fn settings_input_of(
    event: iced::Event,
    _status: event::Status,
    _window: window::Id,
) -> Option<Message> {
    use keyboard::key::Named;
    let iced::Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        modifiers,
        text,
        ..
    }) = event
    else {
        return None;
    };
    let input = match key.as_ref() {
        keyboard::Key::Named(Named::ArrowUp) if !modifiers.alt() => {
            SettingsInput::Key(SettingsKey::Up)
        },
        keyboard::Key::Named(Named::ArrowDown) if modifiers.alt() => {
            SettingsInput::Key(SettingsKey::AltDown)
        },
        keyboard::Key::Named(Named::ArrowDown) => SettingsInput::Key(SettingsKey::Down),
        keyboard::Key::Named(Named::Backspace) => SettingsInput::Backspace,
        keyboard::Key::Character(letter)
            if modifiers.control() && !modifiers.alt() && letter.eq_ignore_ascii_case("f") =>
        {
            SettingsInput::Key(SettingsKey::CtrlF)
        },
        keyboard::Key::Character(_) if !modifiers.control() && !modifiers.alt() => {
            SettingsInput::Text(text?.to_string())
        },
        _ => return None,
    };
    Some(Message::SettingsInput(input))
}

/// Reads a press of the left mouse button, whatever it was pressed on, so that the window can ask
/// whether the address field has the keyboard now (it takes it from a click on itself, and gives
/// it up on a click anywhere else).
fn left_press(event: iced::Event, _status: event::Status, _window: window::Id) -> Option<Message> {
    matches!(
        event,
        iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
    )
    .then_some(Message::MousePressed)
}

/// Reads a press of any mouse button, or a finger on the screen.
fn pointer_down(
    event: iced::Event,
    _status: event::Status,
    _window: window::Id,
) -> Option<Message> {
    matches!(
        event,
        iced::Event::Mouse(mouse::Event::ButtonPressed(_)) |
            iced::Event::Touch(iced::touch::Event::FingerPressed { .. })
    )
    .then_some(Message::PointerDown)
}

/// Reads the left button being let go, wherever the pointer is: the drag of a tab ends.
fn left_release(
    event: iced::Event,
    _status: event::Status,
    _window: window::Id,
) -> Option<Message> {
    matches!(
        event,
        iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
    )
    .then_some(Message::PointerReleased)
}

/// Reads where the pointer is.
fn pointer_at(event: iced::Event, _status: event::Status, _window: window::Id) -> Option<Message> {
    match event {
        iced::Event::Mouse(mouse::Event::CursorMoved { position }) => {
            Some(Message::PointerAt(position))
        },
        _ => None,
    }
}

/// Reads the end of a press, by mouse or by finger, for the panel under the address field. It
/// comes after what the widgets said at the lift.
fn press_over(event: iced::Event, _status: event::Status, _window: window::Id) -> Option<Message> {
    matches!(
        event,
        iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) |
            iced::Event::Touch(
                touch::Event::FingerLifted { .. } | touch::Event::FingerLost { .. }
            )
    )
    .then_some(Message::SuggestionsLet)
}

/// Reads any press or release of a key or of a mouse button, whatever it was for, so that the
/// window can look at the address field's caret again: arrow keys, Home, End, Shift with them
/// and a click all move it, and Iced does not say when. The wheel and the lift of a finger too:
/// they scroll, which moves the places a screen reader is told, and most parts say nothing of it.
pub(super) fn input_seen(
    event: iced::Event,
    _status: event::Status,
    _window: window::Id,
) -> Option<Message> {
    matches!(
        event,
        iced::Event::Keyboard(
            keyboard::Event::KeyPressed { .. } | keyboard::Event::KeyReleased { .. }
        ) | iced::Event::Mouse(
            mouse::Event::ButtonPressed(_) |
                mouse::Event::ButtonReleased(_) |
                mouse::Event::WheelScrolled { .. }
        ) | iced::Event::Touch(touch::Event::FingerLifted { .. })
    )
    .then_some(Message::Input)
}

/// Has the page test of a second window look ten times a second.
fn check_steps() -> impl Stream<Item = ()> {
    iced::stream::channel(1, async |mut output| {
        let (sender, mut receiver) = mpsc::unbounded::<()>();
        std::thread::spawn(move || {
            while sender.unbounded_send(()).is_ok() {
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        while receiver.next().await.is_some() {
            if output.send(()).await.is_err() {
                break;
            }
        }
    })
}

/// A step of the moving line, a little more than fifteen times a second, for as long as this
/// stream is held, which is while a page loads and for a moment after (rule NG1). Iced has no
/// timer with its thread pool, so a thread of its own sleeps between the steps; it ends when the
/// stream is dropped and a step cannot be sent.
fn load_steps() -> impl Stream<Item = Message> {
    iced::stream::channel(1, async |mut output| {
        let (sender, mut receiver) = mpsc::unbounded::<()>();
        std::thread::spawn(move || {
            while sender.unbounded_send(()).is_ok() {
                std::thread::sleep(Duration::from_millis(loading::STEP_MILLIS));
            }
        });
        while receiver.next().await.is_some() {
            if output.send(Message::LoadStep).await.is_err() {
                break;
            }
        }
    })
}

fn wake_messages() -> impl Stream<Item = Message> {
    iced::stream::channel(8, async |mut output| {
        let receiver = WAKE_RECEIVER.lock().ok().and_then(|mut slot| slot.take());
        if let Some(mut receiver) = receiver {
            while receiver.next().await.is_some() {
                if output.send(Message::Wake).await.is_err() {
                    break;
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_that_gains_or_loses_the_keyboard_is_looked_at() {
        assert!(matches!(
            window_message(window::Event::Focused),
            Some(Message::WindowFocused)
        ));
        assert!(matches!(
            window_message(window::Event::Unfocused),
            Some(Message::WindowUnfocused)
        ));
        let none = iced::Size::new(0.0, 0.0);
        assert!(matches!(
            window_message(window::Event::Resized(none)),
            Some(Message::Width(0.0, 0.0))
        ));
    }

    #[test]
    fn a_key_is_heard_once_and_taken_as_a_shortcut_as_keys_and_by_the_page_in_turn() {
        use keyboard::key::{Code, Named, Physical};
        let key = keyboard::Key::Named(Named::Escape);
        let physical_key = Physical::Code(Code::Escape);
        let pressed = keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key.clone(),
            physical_key,
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::empty(),
            text: None,
            repeat: false,
        };
        let released = keyboard::Event::KeyReleased {
            key: key.clone(),
            modified_key: key,
            physical_key,
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::empty(),
        };
        for event in [&pressed, &released] {
            let heard = keyboard_of(
                iced::Event::Keyboard(event.clone()),
                event::Status::Captured,
                window::Id::unique(),
            );
            assert!(matches!(heard, Some(Message::Keyboard(_))));
        }
        let taken: Vec<_> = key_messages(pressed).collect();
        assert!(matches!(
            taken.as_slice(),
            [Message::Key(_), Message::Chord(_), Message::PageKey(_)]
        ));
        let taken: Vec<_> = key_messages(released).collect();
        assert!(matches!(taken.as_slice(), [Message::PageKey(_)]));
    }

    #[test]
    fn any_mouse_button_and_a_finger_are_a_pointer_and_a_key_is_not() {
        let read = |event| pointer_down(event, event::Status::Ignored, window::Id::unique());
        for button in [
            mouse::Button::Left,
            mouse::Button::Middle,
            mouse::Button::Right,
        ] {
            let pressed = iced::Event::Mouse(mouse::Event::ButtonPressed(button));
            assert!(matches!(read(pressed), Some(Message::PointerDown)));
        }
        let finger = iced::Event::Touch(iced::touch::Event::FingerPressed {
            id: iced::touch::Finger(1),
            position: Point::ORIGIN,
        });
        assert!(matches!(read(finger), Some(Message::PointerDown)));
        let released = iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
        assert!(read(released).is_none());
        let modifiers = iced::Event::Keyboard(keyboard::Event::ModifiersChanged(
            keyboard::Modifiers::default(),
        ));
        assert!(read(modifiers).is_none());
    }
}
