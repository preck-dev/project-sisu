// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The engine, as the window uses it.
//!
//! This is the one place that talks to Servo's embedding API (`servo::Servo`, `WebView`). The
//! rest of the program asks it to load, go back, go forward, reload, resize and pass on input, and
//! asks it for the page's address, title and the next picture of the page.
//!
//! Servo draws with OpenGL, through its own rendering context. This program gives it a software
//! rendering context that has no window of its own (`SoftwareRenderingContext`), and reads the
//! finished picture back as RGBA pixels. Why that way, and what it costs, is in `docs/shell.md`.
//!
//! Everything here runs on the thread that made the [`Engine`]. The only thing that may be called
//! from another thread is the wake-up function that is given to [`Engine::new`].

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use accesskit::{ActionRequest, TreeId, TreeUpdate};
use dpi::PhysicalSize;
use euclid::Scale;
use iced::advanced::clipboard::Kind as ClipboardKind;
use preck_blocker::hook::Hook;
pub use servo::PrivateSession;
use servo::{
    AuthenticationRequest, ClipboardDelegate, ClipboardImage, ClipboardReader,
    CreateNewWebViewRequest, DefaultClipboardDelegate, DeviceIntRect, DeviceIntSize, DevicePoint,
    DeviceVector2D, Download, DownloadEvent, DownloadFetch, EmbedderControl, EmbedderControlId,
    EventLoopWaker, Image, ImeEvent, InputEvent, InputEventId, InputEventResult, InputMethodType,
    JSValue, KeyboardEvent, LinkLoad, LoadStatus, Modifiers, MouseButton, MouseButtonAction,
    MouseButtonEvent, MouseMoveEvent, NO_PRIVATE_SESSION, NavigationRequest, Notification, Opts,
    PermissionFeature, PermissionRequest, PermissionSource, PipelineId, PixelFormat, PrefValue,
    Preferences, RefreshDriver, RenderingContext, ScrollBarColours, ScrollBarStyle, Servo,
    ServoBuilder, ServoDelegate, ServoError, SoftwareRenderingContext, StringRequest, TraversalId,
    WebResourceLoad, WebResourceRequest, WebView, WebViewBuilder, WebViewDelegate, WebViewId,
    WheelDelta, WheelEvent, WheelMode,
};
use url::Url;

use crate::closed_tabs::ClosedTabs;
use crate::counter::Document;
use crate::download::Head;
use crate::download_transfer::{Incoming as FileEvent, Poll};
use crate::look::{SystemColour, SystemColours};
use crate::new_tab::{self, Leave, Unasked};
use crate::notification::Incoming;
use crate::pace::{Clock, Gather, Input};
use crate::page::{
    LoadFailure, LoadFailureKind, PageState, ProxyAsk, ProxyQuestion, Secret, load_error_line,
};
use crate::permission::waiting::Waiting;
use crate::permission::world::named_host;
use crate::permission::{Answer, Closed, Feature, Kind, Outcome, Permissions, Route};
use crate::settings::proxy;
use crate::settings::window::Embedded;
#[cfg(windows)]
use crate::shared_picture::{Picture, Sender, Way};
use crate::site::of_another_site;
use crate::site_icon::SiteIcon;
use crate::site_state::Seen;
use crate::stats::FrameTiming;
use crate::window_kind::WindowKind;
use crate::{keep_awake, limit, picture_clipboard, private_clipboard};

mod clear;
mod find;
mod select;
pub use select::SelectAsk;

mod file_picker;

mod color_picker;

mod page_menu;
pub use page_menu::{MenuAsk, PICTURE_WAIT};
mod location;
mod page_message;
mod page_size;
mod stop;
mod websites;

pub use websites::forget_websites;
#[cfg(windows)]
mod windows_location;
mod zoom;

pub(crate) use self::location::WATCH_EVERY;
use self::page_size::Drawn;

/// Opens the system's own settings at the page of the location, which the person is sent to when
/// the system does not let this program use it (the button of rule LS4 of
/// `docs/design/location.md`). Only Windows has such a page and such a button; elsewhere it does
/// nothing.
pub fn open_system_location_settings() {
    #[cfg(windows)]
    windows_location::open_settings();
}

/// Asks the system's real location service once and says what it answered, for the check that
/// runs on Windows' runner (`preck-shell --check-system-location`); `None` on a system that has
/// no such service to call.
pub fn ask_the_real_service_once() -> Option<Result<crate::permission::location::Found, String>> {
    #[cfg(windows)]
    {
        // From a thread of its own, as the engine asks it, and with a limit: a call that is
        // never answered must fail this check and not hang the run.
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let found = match windows_location::ask(false) {
                Ok(found) => found,
                Err(error) => {
                    note!("preck-shell: the system's real service failed: {error}");
                    windows_location::found(Err(error))
                },
            };
            let _ = sender.send(found);
        });
        Some(
            receiver
                .recv_timeout(std::time::Duration::from_secs(90))
                .map_err(|_| "the system's real service gave no answer in 90 seconds".to_owned()),
        )
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// A mouse button on the page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageButton {
    Left,
    Middle,
    Right,
    Back,
    Forward,
}

impl From<PageButton> for MouseButton {
    fn from(button: PageButton) -> Self {
        match button {
            PageButton::Left => MouseButton::Primary,
            PageButton::Middle => MouseButton::Auxiliary,
            PageButton::Right => MouseButton::Secondary,
            PageButton::Back => MouseButton::Back,
            PageButton::Forward => MouseButton::Forward,
        }
    }
}

/// How far the wheel turned, and in what unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PageWheel {
    /// Whole lines, as a mouse wheel reports.
    Lines { x: f32, y: f32 },
    /// Pixels, as a touchpad reports.
    Pixels { x: f32, y: f32 },
}

impl PageWheel {
    /// Whether this is a step of a mouse wheel, which the page glides to. A touchpad sends
    /// pixels or, on Windows, parts of a line, and the page follows those at once.
    fn is_a_step(self) -> bool {
        matches!(self, PageWheel::Lines { x, y } if x.fract() == 0.0 && y.fract() == 0.0)
    }
}

/// One picture of the page, ready to be shown.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes, RGBA, top row first. None where the window has the picture
    /// as a shared texture.
    pub rgba: Option<Vec<u8>>,
    pub timing: FrameTiming,
    /// From the start of the clock's last picture to the start of the engine's drawing.
    pub after_the_clock: Option<Duration>,
}

/// The window's clock as the engine's: the engine's next picture starts when the clock says.
struct Paced(Clock);

impl RefreshDriver for Paced {
    fn observe_next_frame(&self, start_frame_callback: Box<dyn Fn() + Send + 'static>) {
        self.0.next_picture(start_frame_callback);
    }
}

/// A proxy, with the password that was typed for it.
type ProxyPassword = Rc<RefCell<Option<(Url, Secret)>>>;

/// What the engine's delegate learns, shared with the [`Engine`].
#[derive(Default)]
struct Shared {
    /// The picture that "Copy picture" asked the page for and that has not come.
    awaited_picture: page_menu::AwaitedPicture,
    /// Whether the page is a private one: what it copies is kept out of the clipboard's
    /// history.
    private: bool,
    /// The password that the person typed, and the proxy and user that asked for it, until the
    /// engine asks for that one. It is the window's: every tab holds the same one, and a tab
    /// that moves takes the one of its new window.
    proxy_password: RefCell<ProxyPassword>,
    /// The proxy wanted a password and the window had none.
    proxy_question: RefCell<ProxyQuestion>,
    /// The proxy that a typed password was given to for this tab: a further question of the
    /// same one means that it refused it.
    proxy_password_given: RefCell<Option<Url>>,
    url: RefCell<Option<Url>>,
    title: RefCell<Option<String>>,
    status: Cell<Option<LoadStatus>>,
    changes: Cell<u64>,
    loads: Cell<u64>,
    frame_ready: Cell<bool>,
    crashed: RefCell<Option<Crash>>,
    /// Whether the window has asked for a page since the crash. The crash is shown until a
    /// document of what was asked for is there.
    asked_after_crash: Cell<bool>,
    /// Whether a title was not taken because the page had crashed: the title is read from the
    /// engine again when the next document has loaded.
    title_held: Cell<bool>,
    /// What the engine's own page for a load that failed says (`LoadFailure`), from the
    /// delegate's reading of the page until the next page has something to show.
    failure: RefCell<Option<LoadFailure>>,
    /// Whether the address has changed in the turn of the engine's work that is going on.
    moved: Cell<bool>,
    /// The engine has said that nothing is pending any more, since this was last looked at.
    load_over: Cell<bool>,
    /// The address of the page that is waited for (`WebView::pending_load_url`).
    pending: RefCell<Option<String>>,
    /// An address that the person sent from the address field has no document yet
    /// ([`Engine::load_typed`]).
    arriving: Cell<bool>,
    /// The press of Escape that the page was given while it loaded and has not answered, and
    /// whether it has answered one without using it (`engine/stop.rs`).
    escape: Cell<Option<InputEventId>>,
    escape_unused: Cell<bool>,
    /// The count of finished loads (`loads`) at the time the page was last read for a failure, so
    /// that one page is read once.
    failure_read_at: Cell<Option<u64>>,
    /// The count of finished loads at the time a reading of the page for a failure came back
    /// (whatever it found), so that the window can tell a reading that is still open (rule HI1).
    failure_read_done: Cell<Option<u64>>,
    /// Counts the readings that set `failure`, over all documents (`PageState::failure_read`).
    failure_read: Cell<u64>,
    /// The press of the middle button that the page last left to the window.
    middle_press: Cell<Option<u64>>,
    /// The links that were clicked with the middle button and that the window has not opened,
    /// each with the address of the document that holds it.
    middle_links: RefCell<Vec<(Url, Url, LinkLoad)>>,
    /// Counts the documents that have started to load. A reading of the page that was asked for
    /// in an earlier document is thrown away when it comes back.
    document: Cell<u64>,
    /// The addresses that a page sent the tab to and that the browser cannot open (NM8), which
    /// the delegate refused, in order, until the window takes them.
    refused: RefCell<Vec<String>>,
    /// Every address the window asked the engine to load, the first one included.
    requested: RefCell<Vec<String>>,
    /// The trees of the page that the engine has sent and the window has not taken yet. The
    /// engine sends none until [`Engine::start_page_tree`] has been called.
    tree_updates: RefCell<Vec<TreeUpdate>>,
    /// How many tree updates the engine has sent in all, taken or not.
    tree_updates_sent: Cell<u64>,
    /// What the window has to know for the site button, in the order it happened: a new document
    /// starts, and the blocker answers a request (`site_state.rs`).
    seen: RefCell<Vec<Seen>>,
    /// The site's icon, and the site of the document that it was read for.
    icon: RefCell<Option<(SiteIcon, Site)>>,
    /// The requests of the page for a permission that the window has not taken yet, in order
    /// (`PermissionAsk`).
    permissions: RefCell<Waiting<PipelineId, PermissionAsk>>,
    /// Where the person is typing in the page, if a field of the page has the keyboard (the
    /// engine's request for an input method), so that the system's input method can be put
    /// beside it.
    input_method: RefCell<Option<(EmbedderControlId, InputArea)>>,
    /// The `<select>` whose list the page waits for (`engine/select.rs`).
    select: select::Selects,
    /// The menu of the right mouse button that the page waits with (`engine/page_menu.rs`).
    menu: page_menu::Menus,
    /// The file field whose dialog the page waits for (`engine/file_picker.rs`).
    files: file_picker::FilePickers,
    /// The colour field whose dialog the page waits for (`engine/color_picker.rs`).
    colours: color_picker::ColorPickers,
    /// When the person last pressed a button or a key on the page, and the number of that
    /// input: only then does the page get a file dialog or a menu, so that its own process
    /// cannot bring them up (`Shared::press_reaches`).
    pressed: Cell<Option<(Instant, u64)>>,
    /// The `alert`, `confirm` or `prompt` that the page waits for (`engine/page_message.rs`).
    message: page_message::PageMessages,
    /// The notifications that pages were allowed to show and that the window has not taken yet,
    /// in order (`Engine::take_notifications`).
    notifications: RefCell<Vec<Incoming>>,
    /// The answers of the page to the questions of the find bar that the window has not taken
    /// yet, in order (`engine/find.rs`).
    found: RefCell<Vec<(u64, Option<crate::find::Answer>)>>,
    /// What a search does next, after an answer of the page (`engine/find.rs`).
    find_steps: RefCell<Vec<find::Step>>,
    /// What scripts that the page tests asked the page to run answered (`Engine::read`).
    read: RefCell<Vec<String>>,
    /// The files that the page's navigations led to and that the window has not taken yet, in
    /// order (`Engine::take_downloads`).
    downloads: RefCell<Vec<Download>>,
    /// The watches of the page's document for its position, and whether the window shows
    /// something in front of the page (`engine/location.rs`).
    location: location::Tab,
    /// What the person last did to the page, for the next tab that it asks for (rule NT5).
    leave: Cell<Leave>,
    /// The window that the page is in: what a tab that it asks for is made from.
    home: RefCell<Option<Rc<Home>>>,
    /// The tabs that the page asked for and that the window has not taken yet.
    opened: RefCell<Vec<NewTab>>,
    /// The page closed itself, or its opener closed it, and the window has not taken note.
    closed_by_page: Cell<bool>,
}

/// What a window makes its pages from. Every page holds the one of the window that it is in.
struct Home {
    core: Rc<Core>,
    context: Rc<SoftwareRenderingContext>,
    scale: Rc<Cell<f32>>,
    zoom: Rc<Cell<f32>>,
    proxy_password: Rc<RefCell<Option<(Url, Secret)>>>,
    /// The times of the tabs that pages opened without a leave (rule NT8).
    unasked: RefCell<Unasked>,
    /// One more holder for each open tab that was opened without a leave.
    unasked_open: Rc<()>,
}

/// A tab that a page asked for: its page is made, and the window has yet to give it a place
/// ([`Engine::adopt_tab`]).
pub struct NewTab {
    view: View,
    /// Whether it is shown at once (rules NT1, NT2 and NT7).
    pub front: bool,
}

/// The field of the page that has the keyboard, as the engine says where it is, in physical
/// pixels from the page's top left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputArea {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// A field that takes a password: the input method must not remember what is typed in it.
    pub secret: bool,
}

/// A page's request for something that needs the person's leave (issue #322). The page is not
/// stopped while the window decides: the engine goes on with the page and hears the answer when
/// it comes. It says which kind (`feature`), and which document asks: the origin that the
/// document runs in, and whether it is a frame of the page or the page itself (rule PQ7 of
/// `docs/design/ux/permission-prompts.md`). A request that is dropped without an answer is
/// refused, and the page's document remembers that.
pub struct PermissionAsk {
    /// What the page asked for, or none for a read of the clipboard, which is not on the engine's
    /// list.
    feature: Option<Feature>,
    origin: String,
    is_frame: bool,
    reply: Reply,
}

/// The document that a request of the page itself waits for (`permission/waiting.rs`).
fn waits_for(source: &PermissionSource) -> Option<PipelineId> {
    (!source.is_frame).then_some(source.pipeline_id)
}

/// The engine's number of a document, as `site_state.rs` keeps it.
fn document_of(id: PipelineId) -> Document {
    (id.namespace_id.0, id.index.0.get())
}

/// How a request is answered: a permission of the engine's list, or a page's read of the
/// clipboard (issue #334), which the engine hands over with the document that reads.
enum Reply {
    Permission(PermissionRequest),
    Clipboard(WebView, StringRequest),
    /// A page's read of the clipboard that the engine has refused already
    /// ([`ClipboardDelegate::read_refused`]): there is nothing to answer, whatever the window
    /// decides.
    Refused,
}

impl PermissionAsk {
    /// What the page asked for, as the component names it: none for the clipboard.
    pub fn feature(&self) -> Option<Feature> {
        self.feature
    }

    /// What the component does with it: a question for a kind, or an answer without one.
    pub fn route(&self) -> Route {
        self.feature
            .map_or(Route::Ask(Kind::Clipboard), Feature::route)
    }

    /// The origin of the document that asks, as the web writes it (scheme, host and port, or
    /// `null` for a document that has no origin of its own).
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// Whether a frame of the page asks, and not the page itself.
    pub fn is_frame(&self) -> bool {
        self.is_frame
    }

    /// The page is given what it asked for: for the clipboard, its text.
    pub fn allow(self) {
        match self.reply {
            Reply::Permission(request) => request.allow(),
            Reply::Clipboard(webview, request) => {
                DefaultClipboardDelegate.get_text(webview, request);
            },
            Reply::Refused => {},
        }
    }

    /// The page is told that it was refused, and its document remembers it: a later request for
    /// the kind is refused by the engine, without the window being asked, until the window
    /// takes the answer back ([`Engine::reset_permission`]). A read of the clipboard is
    /// refused each time, and the page's document remembers nothing.
    pub fn deny(self) {
        match self.reply {
            Reply::Permission(request) => request.deny(),
            Reply::Clipboard(_, request) => request.failure(CLIPBOARD_REFUSED.to_owned()),
            Reply::Refused => {},
        }
    }

    /// The page is told that this request was refused, and nothing is remembered: the page may
    /// ask again (rules PG3 and PA7).
    pub fn not_now(self) {
        match self.reply {
            Reply::Permission(request) => request.not_now(),
            Reply::Clipboard(_, request) => request.failure(CLIPBOARD_REFUSED.to_owned()),
            Reply::Refused => {},
        }
    }
}

/// What a page's read of the clipboard is told when it is refused: the page's promise is
/// rejected with `NotAllowedError`, and is given no text.
const CLIPBOARD_REFUSED: &str = "The window did not allow the page to read the clipboard.";

/// The clipboard, for a window that decides for pages (issue #334). The person's own paste is
/// answered at once, from the system's clipboard; a page's read is put in the queue that the
/// window takes (`Engine::take_permission_asks`) with the document that reads, and is answered
/// when the window has decided. Writing and clearing are the system's; a private page's text is
/// written with the marks of [`private_clipboard`].
struct ClipboardGate(Rc<Shared>);

impl ClipboardDelegate for ClipboardGate {
    fn clear(&self, webview: WebView) {
        DefaultClipboardDelegate.clear(webview);
    }

    fn get_text(&self, webview: WebView, request: StringRequest) {
        match request.reader().clone() {
            ClipboardReader::Person => DefaultClipboardDelegate.get_text(webview, request),
            ClipboardReader::Page(source) => {
                let document = waits_for(&source);
                let ask = PermissionAsk {
                    feature: None,
                    origin: source.origin,
                    is_frame: source.is_frame,
                    reply: Reply::Clipboard(webview, request),
                };
                self.0.permissions.borrow_mut().push(document, ask);
                self.0.changed();
            },
        }
    }

    fn read_refused(&self, _webview: WebView, source: PermissionSource) {
        let document = waits_for(&source);
        let ask = PermissionAsk {
            feature: None,
            origin: source.origin,
            is_frame: source.is_frame,
            reply: Reply::Refused,
        };
        self.0.permissions.borrow_mut().push(document, ask);
        self.0.changed();
    }

    fn set_text(&self, webview: WebView, new_contents: String) {
        if self.0.private {
            private_clipboard::write(ClipboardKind::Standard, new_contents);
        } else {
            DefaultClipboardDelegate.set_text(webview, new_contents);
        }
    }

    fn set_image(&self, _webview: WebView, image: ClipboardImage) {
        // One that comes after the window has said that it did not is not copied after all.
        if self.0.awaited_picture.arrived(Instant::now()) {
            picture_clipboard::write(self.0.private, image);
        }
    }
}

/// The engine's name of a kind, as the component names it.
fn feature_of(feature: PermissionFeature) -> Feature {
    match feature {
        PermissionFeature::Geolocation => Feature::Geolocation,
        PermissionFeature::Notifications => Feature::Notifications,
        PermissionFeature::Push => Feature::Push,
        PermissionFeature::Midi => Feature::Midi,
        PermissionFeature::Camera => Feature::Camera,
        PermissionFeature::Microphone => Feature::Microphone,
        PermissionFeature::Speaker => Feature::Speaker,
        PermissionFeature::DeviceInfo => Feature::DeviceInfo,
        PermissionFeature::BackgroundSync => Feature::BackgroundSync,
        PermissionFeature::Bluetooth => Feature::Bluetooth,
        PermissionFeature::PersistentStorage => Feature::PersistentStorage,
        PermissionFeature::ScreenWakeLock(_) => Feature::ScreenWakeLock,
        PermissionFeature::Gamepad => Feature::Gamepad,
    }
}

/// The engine's name of a kind that the window asks the person about, if the engine has one: the
/// clipboard is not on its list.
fn engine_feature(kind: Kind) -> Option<PermissionFeature> {
    match kind {
        Kind::Location => Some(PermissionFeature::Geolocation),
        Kind::Camera => Some(PermissionFeature::Camera),
        Kind::Microphone => Some(PermissionFeature::Microphone),
        Kind::Notifications => Some(PermissionFeature::Notifications),
        Kind::Clipboard => None,
    }
}

impl Shared {
    /// Forgets the failure when the document at hand has something to show and is not one of
    /// the engine's pages for a failure. Not on `Started`: a reload says that at once, with the
    /// old page still there, and a new document says it before it has a body.
    fn settle_failure(&self) {
        let shows = matches!(
            self.status.get(),
            Some(LoadStatus::HeadParsed | LoadStatus::Complete | LoadStatus::Stopped)
        );
        if shows && !self.titled_as_failure() {
            *self.failure.borrow_mut() = None;
        }
    }

    /// Whether the title is that of one of the engine's pages for a failure.
    fn titled_as_failure(&self) -> bool {
        self.title
            .borrow()
            .as_deref()
            .is_some_and(|title| title == ERROR_TITLE || title == CERTIFICATE_TITLE)
    }

    fn changed(&self) {
        self.changes.set(self.changes.get() + 1);
    }

    /// Whether a page may have the file dialog or the menu that it asks for: only if the
    /// person's press reaches it, as for a new tab (rule NT5). `reached` is the input that the
    /// engine says does, and it must be the very press that the window recorded (issues #2582,
    /// #2613). The caller uses the press up, one for each (issue #2492). A request that it does
    /// not reach leaves the press to the page that was pressed.
    fn press_reaches(&self, reached: Option<InputEventId>) -> bool {
        let reached = reached.map(u64::from);
        self.pressed.get().is_some_and(|(at, input)| {
            at.elapsed() < new_tab::LEAVE_LASTS && reached == Some(input)
        })
    }
}

/// The engine's delegate: what it learns goes to `Shared`, and every request that a page causes
/// goes to the blocker, if there is one (issue #248, BQ1).
struct Delegate(Rc<Shared>, Option<Hook>);

/// The requests that no open tab is there for: a page whose tab has been closed can still have a
/// beacon, a report or a request of a shared worker on the way. The blocker is asked about them
/// too (issue #787). There is no page on screen for which a stop would be counted. The page of
/// the closed tab is remembered for them (`crate::closed_tabs`): a frame of another site does
/// not know it. Those of a private tab are asked about with what was chosen in private windows.
struct NoTab {
    blocker: Option<Hook>,
    private_blocker: Option<Hook>,
    closed: Rc<RefCell<ClosedTabs<WebViewId>>>,
    /// Set when the engine says that it draws no more.
    drawing_stopped: Rc<Cell<bool>>,
    /// Set when the engine says that the processor draws the pages from now on.
    pages_on_processor: Rc<Cell<bool>>,
}

impl ServoDelegate for NoTab {
    fn notify_error(&self, error: ServoError) {
        match error {
            ServoError::DrawingStopped => self.drawing_stopped.set(true),
            ServoError::PagesDrawnByProcessor => self.pages_on_processor.set(true),
            _ => {},
        }
    }

    fn load_web_resource(&self, load: WebResourceLoad) {
        let id = load.request().webview_id;
        let hook = if id.is_some_and(|id| self.closed.borrow().was_private(&id)) {
            &self.private_blocker
        } else {
            &self.blocker
        };
        if let Some(hook) = hook {
            let tab = id.and_then(|id| {
                self.closed
                    .borrow_mut()
                    .page_of(&id, Instant::now())
                    .map(str::to_owned)
            });
            hook.intercept(load, tab.as_deref());
        }
    }
}

/// What says which site an address is of, for its icon: the scheme, the host and the port.
type Site = (String, Option<String>, Option<u16>);

fn site_of(url: &Url) -> Option<Site> {
    Some((
        url.scheme().to_owned(),
        url.host_str().map(str::to_owned),
        url.port_or_known_default(),
    ))
}

/// The kept icon, if the page is still on the site that it was given for.
fn icon_on(kept: Option<&(SiteIcon, Site)>, url: Option<&Url>) -> Option<SiteIcon> {
    let site = url.and_then(site_of)?;
    kept.filter(|(_, of)| *of == site)
        .map(|(icon, _)| icon.clone())
}

impl Shared {
    /// Keeps the icon that the engine has now, for the site of the document that it was read
    /// for. That is not always the site of the address that was said last: the engine says the
    /// address and the icon on two channels and reads them in no fixed order (issue #1627).
    fn keep_icon(&self, icon: Option<(SiteIcon, Url)>) {
        *self.icon.borrow_mut() =
            icon.and_then(|(icon, document)| Some((icon, site_of(&document)?)));
    }
}

/// The engine's picture as the window keeps it.
fn site_icon(image: &Image) -> Option<SiteIcon> {
    let rgba: Vec<u8> = match image.format {
        PixelFormat::RGBA8 => image.unmultiply_data(),
        PixelFormat::BGRA8 => {
            let mut pixels = image.unmultiply_data();
            pixels
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .for_each(|pixel| pixel.swap(0, 2));
            pixels
        },
        PixelFormat::RGB8 => image
            .data()
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
            .collect(),
        PixelFormat::K8 => image
            .data()
            .iter()
            .flat_map(|&grey| [grey, grey, grey, 255])
            .collect(),
        PixelFormat::KA8 => image
            .data()
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|pixel| [pixel[0], pixel[0], pixel[0], pixel[1]])
            .collect(),
    };
    SiteIcon::new(image.width, image.height, &rgba)
}

impl WebViewDelegate for Delegate {
    fn notify_accessibility_tree_update(&self, _webview: WebView, update: TreeUpdate) {
        self.0.tree_updates.borrow_mut().push(update);
        self.0
            .tree_updates_sent
            .set(self.0.tree_updates_sent.get() + 1);
    }

    fn notify_url_changed(&self, _webview: WebView, url: Url) {
        // The page shown for a crash has the address of the page that was lost. Another address
        // is another page, which something other than the window asked for.
        if self.0.url.borrow().as_ref() != Some(&url) {
            *self.0.crashed.borrow_mut() = None;
            // The failure is settled after the engine's other words have been read.
            self.0.moved.set(true);
        }
        *self.0.url.borrow_mut() = Some(url);
        self.0.changed();
    }

    fn notify_page_title_changed(&self, webview: WebView, title: Option<String>) {
        // The engine's page for a crash must not rename the tab.
        if self.0.crashed.borrow().is_some() {
            self.0.title_held.set(true);
            return;
        }
        *self.0.title.borrow_mut() = title;
        // A title comes straight from its document, maybe before the word that this document
        // has started: a load that is over then is still the old page's.
        if self.0.status.get() == Some(LoadStatus::HeadParsed) {
            self.0.settle_failure();
        }
        self.0.changed();
        read_failure(&self.0, &webview);
    }

    /// The engine has the icon of the tab's own page (never a frame's). It asks the page's own
    /// site for it, with or without this window.
    fn notify_favicon_changed(&self, webview: WebView) {
        let icon = webview.favicon().and_then(|image| site_icon(&image));
        self.0.keep_icon(icon.zip(webview.favicon_document()));
        self.0.changed();
    }

    /// Told for every document, also for one after which the load status does not change.
    fn notify_new_document(&self, webview: WebView, document: PipelineId) {
        self.0.document.set(self.0.document.get() + 1);
        // The field of the old document has gone with it, and so has its list, its menu and
        // its request for a file, whose dialog may still be open.
        *self.0.input_method.borrow_mut() = None;
        self.0.select.drop_all();
        self.0.menu.drop_all();
        self.0.files.drop_all();
        self.0.colours.drop_all();
        // A press on the page before was not for this one.
        self.0.pressed.set(None);
        self.0.message.new_document(document);
        // A new document replaces the one on screen (the site button's rule SN3).
        self.0
            .seen
            .borrow_mut()
            .push(Seen::NewDocument(document_of(document)));
        // What it asked for before this call is handed to the window now.
        self.0.permissions.borrow_mut().announce(document);
        // What the old document was told of the place goes with it (rule LQ3).
        self.0.location.new_document(&webview, document);
        // The status and the readings were the old document's too. A reload says nothing of
        // its start, and a kept page that is shown again may say nothing at all: take the
        // engine's status now, and read the page again if it is an engine's page (rule HI1).
        self.0.status.set(Some(webview.load_status()));
        self.0.failure_read_at.set(None);
        self.0.failure_read_done.set(None);
        self.0.changed();
        read_failure(&self.0, &webview);
    }

    fn notify_load_status_changed(&self, webview: WebView, status: LoadStatus) {
        // What was asked for after a crash has a document now. Not `Stopped`: nothing came.
        if matches!(
            status,
            LoadStatus::Started | LoadStatus::HeadParsed | LoadStatus::Complete
        ) && self.0.asked_after_crash.take()
        {
            *self.0.crashed.borrow_mut() = None;
        }
        // A page that was stopped has loaded all that it is going to.
        if matches!(status, LoadStatus::Complete | LoadStatus::Stopped) {
            self.0.loads.set(self.0.loads.get() + 1);
        }
        // The engine says nothing of a title that is the same as the one before, which may be
        // one that was not taken.
        if status == LoadStatus::Complete &&
            self.0.crashed.borrow().is_none() &&
            self.0.title_held.take()
        {
            *self.0.title.borrow_mut() = webview.page_title();
        }
        self.0.status.set(Some(status));
        self.0.settle_failure();
        self.0.changed();
        read_failure(&self.0, &webview);
    }

    /// A page of the tab sends it to an address. One that the browser cannot open (NM8: `mailto:`,
    /// `ftp:` and the like) is refused, so that the tab stays where it is; every other is let go.
    /// The window is told (`Engine::take_refused`) only if it was the tab's own page that asked: a
    /// part of a page, a frame, that asks for such an address is the page's matter and shows
    /// nothing (NM8).
    fn request_navigation(&self, _webview: WebView, request: NavigationRequest) {
        let address = request.url.as_str().to_owned();
        let top_level = request.is_top_level;
        if crate::broken::line::cannot_open(&address).is_some() {
            request.deny();
            if top_level {
                self.0.message.no_document();
                self.0.refused.borrow_mut().push(address);
                self.0.changed();
            }
        } else {
            request.allow();
        }
    }

    /// The proxy wants a password (rule XP9). It is given the one that the person has typed;
    /// without one the request fails, and the page shown for that asks. A site that asks for a
    /// sign-in is not answered: dropping the request says so.
    fn request_authentication(&self, _webview: WebView, request: AuthenticationRequest) {
        if !request.for_proxy() {
            return;
        }
        let user = proxy::decode_user(request.url().username());
        // The question names who the password is for, so without a name there is none.
        if user.is_empty() {
            return;
        }
        // Only to the one that asked before: with the system's settings, `http:` and `https:`
        // can have a proxy each.
        let proxy = request.url().clone();
        let typed = self
            .0
            .proxy_password
            .borrow()
            .borrow_mut()
            .take_if(|(asked, _)| *asked == proxy);
        if let Some((_, password)) = typed {
            *self.0.proxy_password_given.borrow_mut() = Some(proxy);
            self.0.proxy_question.borrow_mut().password_given();
            request.authenticate(user, password.0);
            return;
        }
        // The question waits for the engine's page for the failed load, which comes after it.
        let refused = self
            .0
            .proxy_password_given
            .borrow_mut()
            .take_if(|given| *given == proxy)
            .is_some();
        self.0.proxy_question.borrow_mut().ask(ProxyAsk {
            proxy,
            user,
            refused,
        });
        self.0.changed();
    }

    /// A page asks for something that needs the person's leave. It is put in the queue that the
    /// window takes (`Engine::take_permission_asks`); the page goes on while it waits.
    fn request_permission(&self, _webview: WebView, request: PermissionRequest) {
        let feature = feature_of(request.feature());
        let source = request.source().clone();
        let document = waits_for(&source);
        let ask = PermissionAsk {
            feature: Some(feature),
            origin: source.origin,
            is_frame: source.is_frame,
            reply: Reply::Permission(request),
        };
        self.0.permissions.borrow_mut().push(document, ask);
        self.0.changed();
    }

    /// A page that was allowed to show notifications shows one (the engine does not send one
    /// for a page that was refused). It goes in the queue that the window takes
    /// (`Engine::take_notifications`); nothing is fetched or sent to show it, and the pictures
    /// that the page named are not used (`docs/design/ux/permission-prompts.md`, section 15.1).
    fn show_notification(&self, _webview: WebView, notification: Notification) {
        self.0.notifications.borrow_mut().push(Incoming {
            origin: notification.origin,
            title: notification.title,
            body: notification.body,
            tag: notification.tag,
        });
        self.0.changed();
    }

    fn notify_pending_load_changed(&self, _webview: WebView, url: Option<Url>) {
        if url.is_none() {
            self.0.load_over.set(true);
            // The document has taken the place of the one shown, or none will.
            self.0.arriving.set(false);
        }
        *self.0.pending.borrow_mut() = url.map(String::from);
        self.0.changed();
    }

    fn notify_input_event_handled(
        &self,
        _webview: WebView,
        id: InputEventId,
        result: InputEventResult,
    ) {
        if self.0.escape.get() != Some(id) {
            return;
        }
        self.0.escape.set(None);
        if !result.intersects(InputEventResult::DefaultPrevented | InputEventResult::Consumed) {
            self.0.escape_unused.set(true);
            self.0.changed();
        }
    }

    fn notify_history_changed(&self, _webview: WebView, _entries: Vec<Url>, _current: usize) {
        self.0.changed();
    }

    /// The answer to a navigation was a file, not a page (`docs/design/ux/downloads.md`, rule
    /// DL1). The page stays; the file goes in the queue that the window takes
    /// (`Engine::take_downloads`). Nothing is read until the window does.
    fn request_download(&self, _webview: WebView, download: Download) {
        self.0.message.no_document();
        self.0.downloads.borrow_mut().push(download);
        self.0.changed();
    }

    /// A field of the page took the keyboard and wants the system's input method beside it, or a
    /// `<select>` wants its list (`engine/select.rs`), a file field its dialog
    /// (`engine/file_picker.rs`), a colour field its dialog (`engine/color_picker.rs`), the
    /// right mouse button a menu (`engine/page_menu.rs`), or the page has a message to show
    /// (`engine/page_message.rs`). The other kind of control (a tooltip) is not drawn by the
    /// window yet and is left unanswered, which the engine takes as no answer
    /// (`docs/shell.md`).
    fn show_embedder_control(&self, _webview: WebView, control: EmbedderControl) {
        // A request that is not kept is answered by the engine's own `Drop` as dismissed.
        if let EmbedderControl::SelectElement(select) = control {
            self.0.select.show(select);
            self.0.changed();
        } else if let EmbedderControl::FilePicker(picker) = control {
            // One dialog for each press (issue #2492), and only for a page that the press
            // reaches (issue #2582). The press is one dialog or one tab, not both (rule FF1).
            let reached = picker.activation_reaching_asker();
            let mut leave = self.0.leave.get();
            if self.0.press_reaches(reached) &&
                new_tab::take_for_dialog(&mut leave, reached.map(u64::from))
            {
                self.0.leave.set(leave);
                self.0.pressed.set(None);
                self.0.files.show(picker);
                self.0.changed();
            }
        } else if let EmbedderControl::ColorPicker(picker) = control {
            // The same rule as for a file.
            let reached = picker.activation_reaching_asker();
            let mut leave = self.0.leave.get();
            if self.0.press_reaches(reached) &&
                new_tab::take_for_dialog(&mut leave, reached.map(u64::from))
            {
                self.0.leave.set(leave);
                self.0.pressed.set(None);
                self.0.colours.show(picker);
                self.0.changed();
            }
        } else if let EmbedderControl::ContextMenu(menu) = control {
            if self.0.press_reaches(menu.activation_reaching_asker()) &&
                let Some(press) = self.0.pressed.take()
            {
                self.0.menu.show(menu, press);
                self.0.changed();
            }
        } else if let EmbedderControl::SimpleDialog(dialog) = control {
            self.0.message.show(dialog);
            self.0.changed();
        } else if let EmbedderControl::InputMethod(method) = control {
            let area = method.position();
            let area = InputArea {
                x: area.min.x as f32,
                y: area.min.y as f32,
                width: area.width() as f32,
                height: area.height() as f32,
                secret: method.input_method_type() == InputMethodType::Password,
            };
            *self.0.input_method.borrow_mut() = Some((method.id(), area));
            self.0.changed();
        }
    }

    fn hide_embedder_control(&self, _webview: WebView, control: EmbedderControlId) {
        self.0.select.hide(control);
        if self.0.colours.hide(control) {
            self.0.changed();
        }
        // A page that gets a second press before it has handled the first takes the first
        // menu away for the second one, which then needs the press (issue #2613).
        if let Some(press) = self.0.menu.hide(control) &&
            self.0.pressed.get().is_none()
        {
            self.0.pressed.set(Some(press));
        }
        let mut shown = self.0.input_method.borrow_mut();
        if shown.is_some_and(|(id, _)| id == control) {
            *shown = None;
            self.0.changed();
        }
    }

    fn notify_traversal_complete(&self, _webview: WebView, _traversal_id: TraversalId) {
        self.0.changed();
    }

    fn notify_unused_middle_press(&self, _webview: WebView, press: InputEventId) {
        self.0.middle_press.set(Some(press.into()));
        self.0.changed();
    }

    fn notify_middle_clicked_link(
        &self,
        _webview: WebView,
        url: Url,
        document_url: Url,
        link: LinkLoad,
    ) {
        self.0
            .middle_links
            .borrow_mut()
            .push((url, document_url, link));
        self.0.changed();
    }

    fn notify_new_frame_ready(&self, _webview: WebView) {
        self.0.frame_ready.set(true);
    }

    /// A link with a target, a form or `window.open` asks for a tab (issue #2490). The page's
    /// process has no say in whether it gets one: the window knows what the person did
    /// (`new_tab.rs`). A request that is not answered opens nothing, and `window.open` returns
    /// `null`.
    fn request_create_new(&self, parent: WebView, request: CreateNewWebViewRequest) {
        let Some(home) = self.0.home.borrow().clone() else {
            return;
        };
        let private = self.0.private;
        // A private window keeps no answer for a site (rule NT7).
        // The answer is for the site that the question named, the page's: a frame of another
        // site in that page does not have it.
        let asker = request.asker_origin();
        let allowed = !private &&
            parent.url().zip(asker).is_some_and(|(page, asker)| {
                !crate::site::of_another_site(asker.as_str(), page.as_str()) &&
                    crate::site::site_key(page.as_str())
                        .is_some_and(|site| home.core.popup_sites.borrow().contains(&site))
            });
        let mut leave = self.0.leave.get();
        let answer = new_tab::answer(
            &mut leave,
            request.activation_reaching_asker().map(u64::from),
            Instant::now(),
            allowed,
            &mut home.unasked.borrow_mut(),
            Rc::strong_count(&home.unasked_open) - 1,
        );
        self.0.leave.set(leave);
        match answer {
            new_tab::Answer::Ignored => {},
            new_tab::Answer::Blocked => {
                self.0.seen.borrow_mut().push(Seen::TabBlocked);
                self.0.changed();
            },
            new_tab::Answer::Open { front, unasked } => {
                let shared = home.shared(private);
                // Built from the request, which keeps the opener where there is one.
                let builder = request.builder(home.context.clone());
                let mut view = home.view(builder, shared, private);
                view.unasked = unasked.then(|| home.unasked_open.clone());
                self.0.opened.borrow_mut().push(NewTab { view, front });
                self.0.changed();
            },
        }
    }

    /// The engine holds what a script may close (rule NT9).
    fn notify_closed(&self, _webview: WebView) {
        self.0.closed_by_page.set(true);
        self.0.changed();
    }

    fn notify_crashed(&self, _webview: WebView, reason: String, backtrace: Option<String>) {
        self.0.select.drop_all();
        self.0.menu.drop_all();
        self.0.files.drop_all();
        self.0.colours.drop_all();
        self.0.message.drop_all();
        *self.0.crashed.borrow_mut() = Some(Crash::new(reason, backtrace.as_deref()));
        *self.0.failure.borrow_mut() = None;
        self.0.asked_after_crash.set(false);
        self.0.changed();
    }

    /// Called for every request a page of this view causes, before anything is sent. The
    /// blocker either lets the engine go on (the load is dropped untouched) or cancels the load.
    fn load_web_resource(&self, webview: WebView, load: WebResourceLoad) {
        // Said for the panel of the site button (issue #2390): the engine refuses cookies to
        // what goes to another site than the page's.
        let request = load.request();
        let document = request.pipeline_id.map(document_of);
        // The tab's address is the page of a request that does not say its own.
        let tab = webview.url().map(String::from);
        let another_site = goes_to_another_site(request, tab.as_deref());
        let mut stopped = false;
        if let Some(hook) = &self.1 &&
            let Some(asked) = hook.intercept_asked(load, tab.as_deref())
        {
            stopped = asked.answer == preck_blocker::Answer::Stop;
            self.0.seen.borrow_mut().push(Seen::Answered {
                document,
                cause: asked.cause,
                answer: asked.answer,
                kind: asked.question.kind,
                address: asked.question.address,
            });
        }
        // A request that the blocker stopped was not sent, so no cookie was refused to it.
        if another_site && !stopped {
            self.0.seen.borrow_mut().push(Seen::AnotherSite(document));
        }
    }
}

/// Whether `request` goes to another site than its page's, where the engine refuses it cookies
/// (issue #2390). The page's own document does not, and neither does what nothing is sent or
/// kept for: a request the engine has refused already, and the window's own download. `tab` is
/// the tab's address.
fn goes_to_another_site(request: &WebResourceRequest, tab: Option<&str>) -> bool {
    if request.is_for_main_frame || request.is_already_refused || request.is_own_download {
        return false;
    }
    // A request that follows a redirect keeps its first address in `url`, and the engine judges
    // cookies at each address.
    let address = match (&request.redirect_url, request.is_redirect) {
        (Some(target), true) => target,
        _ => &request.url,
    };
    request
        .page_url
        .as_ref()
        .map(|page| page.as_str())
        // The first process knows no page for it (check 45): that says nothing of the site.
        .filter(|page| *page != preck_blocker::request::UNKNOWN_PAGE)
        .or(tab)
        .is_some_and(|page| of_another_site(address.as_str(), page))
}

/// A crash that the engine reported.
struct Crash {
    reason: String,
    /// [`PageState::no_lockdown`].
    no_lockdown: bool,
    /// [`PageState::no_private_session`].
    no_private_session: bool,
    /// [`PageState::no_process`].
    no_process: bool,
}

impl Crash {
    /// A system that cannot lock a content process down has a page of its own, which advises
    /// starting without `--sandbox`, so a content process must not be able to call it up. It
    /// writes the reason of its own panic itself, and such a report always comes with a
    /// backtrace; a process that could not be started is reported by the first process, without
    /// one. So is a private view that was refused.
    fn new(reason: String, backtrace: Option<&str>) -> Self {
        let no_lockdown = backtrace.is_none() && reason.contains(preck_process::NO_PATH_RULE);
        let no_private_session = backtrace.is_none() && reason == NO_PRIVATE_SESSION;
        // The engine's words for a process that it could not start, for whatever other reason.
        let no_process = !no_lockdown &&
            backtrace.is_none() &&
            reason.starts_with("Could not start a content process");
        Self {
            reason,
            no_lockdown,
            no_private_session,
            no_process,
        }
    }
}

/// The title of the engine's page for a load that failed (`neterror.html`).
const ERROR_TITLE: &str = "Error loading page";
/// The title of the engine's page for a certificate that was not accepted (`badcert.html`).
const CERTIFICATE_TITLE: &str = "Certificate error";

/// Set in the environment, the window says on standard error why a page could not be loaded. It
/// is for the checks of the window (docs/checks.md, issue #833) and is off otherwise, because the
/// engine's reason may name what the person tried to open.
const PRINT_LOAD_ERRORS: &str = "PRECK_PRINT_LOAD_ERRORS";

/// Reads the engine's own page for a load that failed, as `preck-headless` does
/// (`LOAD_ERROR_SCRIPT`), because the engine does not say that a load failed: it shows a page and
/// reports that the load completed. Nothing is run unless the load is complete and the title is
/// one of the two titles, and the page must also have the shape of the engine's page, so that an
/// ordinary page is not taken for one. A page that is made to look exactly like one cannot be
/// told apart from the inside.
///
/// The answer comes back on a later turn of the event loop. It is thrown away if a new document
/// has started by then.
fn read_failure(shared: &Rc<Shared>, webview: &WebView) {
    if shared.status.get() != Some(LoadStatus::Complete) {
        return;
    }
    let titled = shared.titled_as_failure();
    // One reading for each finished load, however many times the title changed.
    let loads = Some(shared.loads.get());
    if !titled || shared.failure_read_at.replace(loads) == loads {
        return;
    }
    let document = shared.document.get();
    let loads = shared.loads.get();
    let shared: Weak<Shared> = Rc::downgrade(shared);
    webview.evaluate_javascript(FAILURE_SCRIPT, move |result| {
        let Some(shared) = shared.upgrade() else {
            return;
        };
        if shared.document.get() != document {
            return;
        }
        // The answer takes the place of what was read of the page before, also when it is
        // that this is no page of the engine's.
        if let Ok(JSValue::String(text)) = result {
            let failure = interpret_failure(&text, shared.url.borrow().as_ref());
            let wanted = std::env::var_os(PRINT_LOAD_ERRORS).is_some();
            if let Some(line) = failure
                .as_ref()
                .and_then(|failure| load_error_line(failure, wanted))
            {
                note!("{line}");
            }
            if failure.is_some() {
                shared.proxy_question.borrow_mut().failure_read(document);
            }
            *shared.failure.borrow_mut() = failure;
            shared.failure_read.set(shared.failure_read.get() + 1);
            // It is of the page on screen, so a change of address before it says nothing of it.
            shared.moved.set(false);
        }
        // The reading is closed, whatever it found: a page with the engine's title that is not
        // the engine's page is a page again (rule HI1).
        shared.failure_read_done.set(Some(loads));
        shared.changed();
    });
}

/// Answers `error`, `certificate` or nothing, then a line break, then the reason. The shape of
/// `neterror.html` is one paragraph that starts with "Could not load the requested page: "; that
/// of `badcert.html` is a paragraph, the buttons "Go back (recommended)" (`leave`) and "Allow
/// certificate temporarily" (`allow`), the bytes of the certificate and a script.
const FAILURE_SCRIPT: &str = r#"(function () {
    var body = document.body;
    if (!body) { return ''; }
    var first = body.children[0];
    if (!first || first.tagName !== 'P') { return ''; }
    var text = (first.textContent || '').trim();
    if (document.title === 'Error loading page') {
        var prefix = 'Could not load the requested page: ';
        if (body.children.length !== 1 || text.indexOf(prefix) !== 0) { return ''; }
        return 'error\n' + (text.slice(prefix.length).trim() || '(no reason given)');
    }
    if (document.title === 'Certificate error') {
        var tags = Array.prototype.map.call(body.children, function (c) { return c.tagName; });
        var leave = document.getElementById('leave');
        var allow = document.getElementById('allow');
        if (tags.join(' ') !== 'P BUTTON BUTTON DIV SCRIPT' || !leave || !allow) { return ''; }
        if (leave.textContent.trim() !== 'Go back (recommended)') { return ''; }
        if (allow.textContent.trim() !== 'Allow certificate temporarily') { return ''; }
        return 'certificate\n' + (text || '(no reason given)');
    }
    return '';
})()"#;

/// What [`FAILURE_SCRIPT`] answered, with the address that the engine reports for the tab.
fn interpret_failure(answer: &str, address: Option<&Url>) -> Option<LoadFailure> {
    let (kind, reason) = answer.split_once('\n')?;
    let kind = match kind {
        "error" => LoadFailureKind::Error,
        "certificate" => LoadFailureKind::Certificate,
        _ => return None,
    };
    Some(LoadFailure {
        kind,
        reason: reason.to_owned(),
        address: address.map(Url::to_string).unwrap_or_default(),
    })
}

/// The proxy that the environment names, read as the engine itself reads it.
pub fn system_proxy() -> Option<proxy::Named> {
    servo::system_proxy(|name| std::env::var_os(name)).map(|named| proxy::Named {
        servers: named.servers,
        unusable: named.unusable,
        star: named.star,
        only: named.only,
    })
}

/// Servo calls this from any thread when it wants the embedder to call `spin_event_loop`.
#[derive(Clone)]
struct Waker(Arc<dyn Fn() + Send + Sync>);

impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        (self.0)();
    }
}

/// Why the engine could not be started.
#[derive(Debug)]
pub struct EngineError(pub String);

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the engine could not be started: {}", self.0)
    }
}

impl std::error::Error for EngineError {}

/// Where the bytes of a file are read from, a little at a time (`download_transfer.rs`).
pub type Source = Box<dyn FnMut(Duration) -> Poll + Send>;

/// What the engine says of a file, as the engine's `Download` carries it, turned into the
/// window's own words for it.
fn head_of(head: &servo::DownloadHead) -> Head {
    Head {
        url: head.url.clone(),
        requested_url: head.requested_url.clone(),
        disposition: head.content_disposition.clone(),
        length: head.length,
        accepts_ranges: head.accepts_ranges,
        validator: head.etag.clone().or_else(|| head.last_modified.clone()),
        referrer: head.referrer.clone(),
        repeatable: head.method.eq_ignore_ascii_case("GET"),
    }
}

/// Reads what the engine sends of a file. The engine's failure is a debug text; the window says
/// that the connection was cut (rule DL6) and leaves the words to `download_transfer.rs`.
fn source_of(
    mut next: impl FnMut(Duration) -> Result<DownloadEvent, RecvTimeoutError> + Send + 'static,
) -> impl FnMut(Duration) -> Poll + Send + 'static {
    move |wait| match next(wait) {
        Ok(DownloadEvent::Answer(head, status)) => Poll::Event(FileEvent::Answer {
            status,
            length: head.length,
        }),
        Ok(DownloadEvent::Chunk(bytes)) => Poll::Event(FileEvent::Data(bytes.to_vec())),
        Ok(DownloadEvent::Done) => Poll::Event(FileEvent::Done),
        Ok(DownloadEvent::Failed(_)) => Poll::Event(FileEvent::Failed(String::new())),
        Err(RecvTimeoutError::Timeout) => Poll::Idle,
        Err(RecvTimeoutError::Disconnected) => Poll::Closed,
    }
}

/// A file that the answer to a navigation turned out to be (rule DL1). Nothing has been read.
/// Dropping it stops the transfer.
pub struct Offered {
    pub head: Head,
    /// The place of the tab whose navigation it was (the places of the views and of the tabs
    /// are the same).
    pub view: usize,
    /// The private session of the page, if it is a private one.
    pub private: Option<PrivateSession>,
    download: Download,
}

impl Offered {
    fn from_engine(view: usize, download: Download, private: Option<PrivateSession>) -> Offered {
        Offered {
            head: head_of(&download.head),
            private,
            view,
            download,
        }
    }

    /// The source to read the bytes from.
    pub fn into_source(self) -> Source {
        let download = self.download;
        Box::new(source_of(move |wait| {
            // The whole `Download` is held: dropping it stops the transfer.
            let download = &download;
            download.events.recv_timeout(wait)
        }))
    }
}

/// One page of the engine: its view and what its delegate has learnt of it.
struct View {
    webview: WebView,
    shared: Rc<Shared>,
    /// A page of the private session.
    private: bool,
    /// Held by a tab that a page opened without a leave, to be counted (rule NT8).
    unasked: Option<Rc<()>>,
}

impl Home {
    /// What a new page starts with.
    fn shared(self: &Rc<Self>, private: bool) -> Rc<Shared> {
        Rc::new(Shared {
            proxy_password: RefCell::new(self.proxy_password.clone()),
            private,
            home: RefCell::new(Some(self.clone())),
            ..Shared::default()
        })
    }

    /// Makes a page of this window from `builder`, hidden.
    fn view(&self, builder: WebViewBuilder, shared: Rc<Shared>, private: bool) -> View {
        let core = &self.core;
        let webview = builder
            .hidpi_scale_factor(Scale::new(self.scale.get()))
            .private(private)
            .delegate(Rc::new(Delegate(
                shared.clone(),
                if private {
                    core.private_blocker.borrow().clone()
                } else {
                    core.blocker.clone()
                },
            )))
            .clipboard_delegate(Rc::new(ClipboardGate(shared.clone())))
            // Positions come from the window's own place and from nowhere else (issue #372,
            // LO3): the engine's own source is never reached.
            .geolocation_delegate(Rc::new(location::LocationGate::new(
                shared.clone(),
                core.place.clone(),
                core.source.clone(),
                core.backend.clone(),
                core.wake.clone(),
            )))
            .build();
        if (self.zoom.get() - 1.0).abs() > f32::EPSILON {
            webview.set_page_zoom(self.zoom.get());
        }
        // A page that is not shown is not in what the engine paints.
        webview.hide();
        // Nor has it the focus until it is shown: `document.hasFocus()` answers `false` in a tab
        // that was never in front too.
        webview.set_focused(false);
        View {
            webview,
            shared,
            private,
            unasked: None,
        }
    }
}

impl View {
    /// Forgets the failure when another page has come to the tab's address. A page kept in the
    /// history comes with no word of its load. A new document says `Started`, and has nothing to
    /// show yet; that word and the address come by two ways, in either order, so this is asked
    /// only when the engine has handed over all that it had. The `WebView` is asked, which also
    /// knows of a reload that it did not report.
    fn settle_move(&self) {
        // A load is over. One that brought a document has been told of it by now, whichever
        // way the two words came; any other (204, 205) leaves the counts of the page's message
        // boxes as they are (rule PM6).
        if self.shared.load_over.take() {
            self.shared.message.no_document();
        }
        if self.shared.moved.take() && self.webview.load_status() != LoadStatus::Started {
            *self.shared.failure.borrow_mut() = None;
            self.shared.changed();
        }
    }

    /// What the engine knows about the page now.
    fn page(&self) -> PageState {
        PageState {
            url: self.shared.url.borrow().as_ref().map(Url::to_string),
            title: self.shared.title.borrow().clone(),
            loaded: matches!(
                self.shared.status.get(),
                Some(LoadStatus::Complete | LoadStatus::Stopped)
            ),
            can_go_back: self.webview.can_go_back(),
            can_go_forward: self.webview.can_go_forward(),
            changes: self.shared.changes.get(),
            loads: self.shared.loads.get(),
            crashed: self
                .shared
                .crashed
                .borrow()
                .as_ref()
                .map(|crash| crash.reason.clone()),
            no_lockdown: self
                .shared
                .crashed
                .borrow()
                .as_ref()
                .is_some_and(|crash| crash.no_lockdown),
            no_private_session: self
                .shared
                .crashed
                .borrow()
                .as_ref()
                .is_some_and(|crash| crash.no_private_session),
            no_process: self
                .shared
                .crashed
                .borrow()
                .as_ref()
                .is_some_and(|crash| crash.no_process),
            failure: self.shared.failure.borrow().clone(),
            reading_failure: self.reading_failure(),
            failure_read: self.shared.failure_read.get(),
            icon: self.icon(),
            proxy_asks: self
                .shared
                .failure
                .borrow()
                .as_ref()
                .and_then(|_| self.shared.proxy_question.borrow().of_failure().cloned()),
        }
    }

    /// The icon, while the tab is on the site that it was given for: a move through the
    /// history can change the site without a new document being announced.
    fn icon(&self) -> Option<SiteIcon> {
        icon_on(
            self.shared.icon.borrow().as_ref(),
            self.shared.url.borrow().as_ref(),
        )
    }

    /// Whether the page that finished loading has the title of one of the engine's pages for a
    /// failure and has not been read yet to see whether it is one. The window holds the page
    /// back from the history until then (rule HI1).
    fn reading_failure(&self) -> bool {
        let shared = &self.shared;
        let loads = Some(shared.loads.get());
        shared.status.get() == Some(LoadStatus::Complete) &&
            shared.failure.borrow().is_none() &&
            shared.failure_read_done.get() != loads &&
            shared.titled_as_failure()
    }

    /// Whether the page has loaded some content that is still being fetched or run.
    fn is_loading(&self) -> bool {
        self.shared.pending.borrow().is_some() ||
            matches!(
                self.shared.status.get(),
                Some(LoadStatus::Started | LoadStatus::HeadParsed)
            )
    }
}

/// What the engines of all windows share: Servo itself, of which a process has one, and with it
/// cookies, storage, the cache and the preferences (rule WN2 of `docs/design/ux/windows.md`).
pub struct Core {
    servo: Servo,
    /// Set until a window has taken note that the processor draws the pages now.
    pages_on_processor: Rc<Cell<bool>>,
    blocker: Option<Hook>,
    /// The blocker as private pages have it: with what was chosen in private windows.
    private_blocker: RefCell<Option<Hook>>,
    /// The pages of the tabs that have been closed, for the blocker.
    closed: Rc<RefCell<ClosedTabs<WebViewId>>>,
    /// Whether the engine draws no more: the window says that it has to be started again.
    drawing_stopped: Rc<Cell<bool>>,
    /// The place that pages that are allowed to know the location are told, for every page
    /// (`engine/location.rs`).
    place: location::SharedPlace,
    /// Where the position comes from (rule LO1), how the system's service is reached (rule LS3),
    /// and what a thread calls to have the window look (`engine/location.rs`).
    source: location::SharedSource,
    backend: location::SharedBackend,
    wake: location::Wake,
    /// The sites that the person allows to open tabs without a click (rule NT7).
    popup_sites: RefCell<Vec<String>>,
    /// The folder of what websites keep, where the window keeps it. The last field, so that it
    /// is dropped after the engine has written its files.
    websites: Option<websites::Websites>,
}

/// The pages of one window in Servo: one for each tab, all drawn into the window's rendering
/// context, of which one is shown. Every call that does not name a tab is about the shown one.
/// What every window shares is reached through [`Core`].
pub struct Engine {
    /// See [`Shared::proxy_password`].
    proxy_password: Rc<RefCell<Option<(Url, Secret)>>>,
    // The pages go before the engine and the context, so that they are dropped first.
    views: Vec<View>,
    /// The number of the page that is shown.
    active: usize,
    core: Rc<Core>,
    context: Rc<SoftwareRenderingContext>,
    /// Pixels of the page's picture to one of the window: 1, or less where the page is too
    /// large to be drawn as it is (`engine/page_size.rs`).
    shrink: Cell<f32>,
    /// The longest side of a picture that `context` can draw.
    largest: u32,
    /// Where the card draws: what hands this window's picture to it as a shared texture.
    #[cfg(windows)]
    shared: Option<SharedPicture>,
    /// What every page is given when it is made: the scale (the window's, made smaller by
    /// `shrink`), the zoom, and whether the page of the window has the keyboard.
    scale: Rc<Cell<f32>>,
    zoom: Rc<Cell<f32>>,
    /// What the pages of this window are made from.
    home: Rc<Home>,
    keyboard: Cell<bool>,
    /// Whether the window has the system's focus (issue #2581). The shown page has the focus only
    /// while this and `keyboard` are both set.
    window_focused: Cell<bool>,
    /// Whether the window is minimised: no page is shown then ([`Engine::set_minimised`]).
    minimised: Cell<bool>,
    /// The kind of the pages that are made from now on.
    kind: WindowKind,
    /// Set when the last private window goes: what is kept of closed private pages goes with
    /// it (rule PV4).
    forget_private: Cell<bool>,
    /// What times the pictures (issue #1224).
    clock: Clock,
    /// The pointer and the wheel, taken together for each picture.
    gather: RefCell<Gather>,
    /// The clock's picture in which the last call for `gather` was made.
    gather_asked: Cell<Option<u64>>,
    /// A picture that was not drawn because the window is hidden is waited for.
    held: Arc<AtomicBool>,
    /// The window's graphics adapter and the pages', as they were last said (issue #1763).
    adapters: Cell<Option<Adapters>>,
    /// The pictures taken of this window, counted for [`lose_pages_card`].
    frames_taken: Cell<u32>,
}

/// The LUIDs of the window's adapter and of the pages'.
type Adapters = (Option<(u32, i32)>, Option<(u32, i32)>);

impl std::ops::Deref for Engine {
    type Target = Core;

    fn deref(&self) -> &Core {
        &self.core
    }
}

/// A window that closes takes its pages with it. What they sent may still be on the way, so the
/// blocker is told of each, as for a tab that is closed.
impl Drop for Engine {
    fn drop(&mut self) {
        for view in &self.views {
            self.remember_closed(view);
        }
        if self.forget_private.get() {
            self.closed.borrow_mut().forget_private();
        }
    }
}

/// The program that runs the pages, if they are to run in content processes. Unset: they run in
/// this process.
static CONTENT_PROCESSES: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Has the engine run pages in content processes (`--multiprocess`), each of them `program`
/// started again, or with `None` the program that is running now. The program must call
/// [`crate::content_process::run_if_asked`] first in its `main`; the tests name `preck-shell`.
/// Call it before the engine is started: afterwards it changes nothing.
pub fn run_pages_in_content_processes(program: Option<PathBuf>) {
    let _ = CONTENT_PROCESSES.set(program);
}

/// Set if the pages are to be drawn on the system's graphics adapter; the value says whether
/// the fast card is wanted.
static CARD_FOR_PAGES: OnceLock<bool> = OnceLock::new();

/// Has the engine draw the pages on the system's graphics adapter (`--card-for-pages`,
/// issue #1221): the card that saves power, or with `high_performance` the fast one. Where
/// that cannot start, the processor draws them. Call it before the engine is started.
pub fn draw_pages_on_the_card(high_performance: bool) {
    let _ = CARD_FOR_PAGES.set(high_performance);
}

/// Set if the card draws the pages because its driver is on the list (`card_list.rs`).
static ONLY_LISTED: OnceLock<()> = OnceLock::new();

/// Has the engine draw only on an adapter whose driver is on the list too: when it follows the
/// window, and when it gets a new device after a loss. For a card that was taken from the list, and not asked for. Call it before the
/// engine is started.
pub fn follow_only_listed_adapters() {
    let _ = ONLY_LISTED.set(());
    SoftwareRenderingContext::draw_only_on(Some(is_listed));
}

/// Whether the pages may go to the adapter `luid`.
fn may_follow(luid: (u32, i32)) -> bool {
    ONLY_LISTED.get().is_none() || is_listed(luid)
}

/// Whether the driver of the adapter `luid` is on the list.
fn is_listed(luid: (u32, i32)) -> bool {
    SoftwareRenderingContext::driver_of_adapter(luid).is_some_and(|(vendor_id, version)| {
        let driver = crate::card_list::Driver::of_windows(vendor_id, version, "");
        crate::card_list::compare(
            crate::card_list::TRIED,
            crate::card_list::System::this(),
            &driver,
        )
        .is_ok()
    })
}

/// Set if the picture is to be handed to the window as a shared texture.
static SHARE_PICTURE: OnceLock<()> = OnceLock::new();

/// Has the engine hand its picture to the window as a shared texture and not as a copy through
/// memory (issue #1225; Windows only). Where that cannot be done, the
/// picture is copied. Call it before the engine is started.
pub fn share_the_picture() {
    let _ = SHARE_PICTURE.set(());
}

#[cfg(windows)]
struct SharedPicture {
    sender: RefCell<Sender>,
    picture: Arc<Picture>,
}

/// Where `--lose-card` is with the pages' device.
static PAGES_CARD: AtomicU8 = AtomicU8::new(PAGES_CARD_LEFT_ALONE);
const PAGES_CARD_LEFT_ALONE: u8 = 0;
const PAGES_CARD_TO_LOSE: u8 = 1;
const PAGES_CARD_LOST: u8 = 2;
const PAGES_CARD_REPLACED: u8 = 3;

/// Has the engine's graphics device taken away once two pictures have been taken
/// (`--lose-card` with `--card-for-pages`, issue #1416). The device itself is left as it is:
/// the engine is only told that it is lost. Call it before the engine is started.
pub fn lose_pages_card() {
    PAGES_CARD.store(PAGES_CARD_TO_LOSE, Ordering::SeqCst);
}

/// Whether a picture has been taken from a device that replaced the one taken away.
pub fn pages_card_replaced() -> bool {
    PAGES_CARD.load(Ordering::SeqCst) == PAGES_CARD_REPLACED
}

/// What the engine draws the pages into: in software, unless the card was asked for. Either way
/// `driver` times the pictures.
fn page_context(
    room: PhysicalSize<u32>,
    driver: Rc<dyn RefreshDriver>,
) -> Result<PageContext, EngineError> {
    // What it can draw is known only once it is there.
    let size = Drawn::within(room, page_size::ALWAYS).size;
    let processor = || SoftwareRenderingContext::new_with_refresh_driver(size, driver.clone());
    let (context, on_card) = match CARD_FOR_PAGES.get() {
        Some(&fast) => crate::drawing::card_or_processor(
            || SoftwareRenderingContext::new_on_system_adapter(size, fast, driver.clone()),
            processor,
        ),
        None => processor().map(|context| (context, false)),
    }
    .map_err(|error| EngineError(format!("no rendering context: {error:?}")))?;
    context
        .make_current()
        .map_err(|error| EngineError(format!("the rendering context is not usable: {error:?}")))?;
    if on_card {
        note!(
            "preck-shell: pages are drawn on the system's graphics adapter: {}",
            context.gleam_gl_api().get_string(GL_RENDERER)
        );
        if !cfg!(windows) {
            note!(
                "preck-shell: the pages' graphics adapter: {}",
                crate::drawing::adapters_note(None, None, false)
            );
        }
    }
    let largest = page_size::largest_of(&context);
    let drawn = Drawn::within(room, largest);
    context.resize(drawn.size);
    Ok(PageContext {
        context: Rc::new(context),
        largest,
        shrink: drawn.shrink,
    })
}

/// The three are fields of [`Engine`].
struct PageContext {
    context: Rc<SoftwareRenderingContext>,
    largest: u32,
    shrink: f32,
}

const GL_RENDERER: u32 = 0x1F01;

/// Set if content processes are to run under the system's lockdown.
static LOCKDOWN: OnceLock<()> = OnceLock::new();

/// Has the content processes run under the system's lockdown, as servoshell's `--sandbox` does:
/// the window's `--sandbox`, which its page tests ask for too. Call it before the engine is
/// started.
pub fn lock_down_content_processes() {
    let _ = LOCKDOWN.set(());
}

/// Whether pages may have `WebAssembly` on Boa (issue #2131,
/// `docs/design/boa-swap/download.md`). A release has it only with content processes and the
/// lockdown (`--sandbox`): without content processes the compiled code runs in the one process
/// that holds every site, and without the lockdown a content process can do what the user can.
/// A release is a build with `PRECK_RELEASE_TAG` set, which only the release workflow does.
fn webassembly_on_boa(release: bool, content_processes: bool, lockdown: bool) -> bool {
    !release || (content_processes && lockdown)
}

/// The engine's options.
fn options() -> Opts {
    // No line of the engine's log unless it is asked for: the log is for developers, and
    // private windows need this above all (issue #2023).
    let quiet_log = std::env::var_os("RUST_LOG").is_none();
    let Some(program) = CONTENT_PROCESSES.get() else {
        return Opts {
            quiet_log,
            ..Opts::default()
        };
    };
    Opts {
        quiet_log,
        multiprocess: true,
        content_process_program: program.clone(),
        // The default ends the whole program when the process of a page is lost. Without it the
        // tab shows the page for a crashed tab, and the other tabs go on.
        hard_fail: false,
        sandbox: LOCKDOWN.get().is_some(),
        ..Opts::default()
    }
}

impl Engine {
    /// The part of `--lose-card` for the pages' device, after a picture has been taken.
    fn lose_or_find_pages_card(&self) {
        match PAGES_CARD.load(Ordering::SeqCst) {
            PAGES_CARD_TO_LOSE if self.frames_taken.get() >= 2 => {
                note!("preck-shell: the pages' graphics device is taken away");
                PAGES_CARD.store(PAGES_CARD_LOST, Ordering::SeqCst);
                self.context.lose_for_testing();
                // The engine notices a loss when it next draws.
                self.view().webview.paint();
            },
            PAGES_CARD_LOST if !self.context.is_device_lost() => {
                note!("preck-shell: a new graphics device draws the pages");
                PAGES_CARD.store(PAGES_CARD_REPLACED, Ordering::SeqCst);
            },
            _ => {},
        }
    }

    /// Starts the engine with one page, at `size` physical pixels, showing `url`.
    ///
    /// `wake` is called, on any thread, whenever the engine wants [`Engine::spin`] to be called.
    /// It should be quick and must not call into the engine.
    pub fn new(
        wake: impl Fn() + Send + Sync + 'static,
        size: PhysicalSize<u32>,
        scale: f32,
        url: Url,
    ) -> Result<Self, EngineError> {
        Engine::with_blocker(wake, size, scale, url, None, None, false)
    }

    /// Like [`Engine::new`], with the content blocker: every request that a page causes, and
    /// every request the engine makes for it, is put to `blocker` before anything is sent
    /// (BQ1, BQ2 of `docs/design/blocker-lists.md`). The blocker is made before the engine and
    /// holds the requests of the first page until it can answer, so a page that the window
    /// opens at its start is not a way round it.
    ///
    /// `proxy` is what the window's settings say of the proxy; without it the engine reads the
    /// environment, as `preck-headless` does. `less_motion` is what [`Engine::set_less_motion`]
    /// takes, given here so that the first page is told from its start.
    pub fn with_blocker(
        wake: impl Fn() + Send + Sync + 'static,
        size: PhysicalSize<u32>,
        scale: f32,
        url: Url,
        blocker: Option<Hook>,
        proxy: Option<&proxy::Preferences>,
        less_motion: bool,
    ) -> Result<Self, EngineError> {
        Engine::with_storage(wake, size, scale, url, blocker, proxy, less_motion, None)
    }

    /// Like [`Engine::with_blocker`]. What websites keep (cookies, `localStorage`) is written to
    /// the folder `storage`; with none it is gone when the engine is (`engine/websites.rs`).
    #[allow(clippy::too_many_arguments)]
    pub fn with_storage(
        wake: impl Fn() + Send + Sync + 'static,
        size: PhysicalSize<u32>,
        scale: f32,
        url: Url,
        blocker: Option<Hook>,
        proxy: Option<&proxy::Preferences>,
        less_motion: bool,
        storage: Option<PathBuf>,
    ) -> Result<Self, EngineError> {
        Engine::with_storage_of(
            WindowKind::Ordinary,
            blocker.clone(),
            wake,
            size,
            scale,
            url,
            blocker,
            proxy,
            less_motion,
            storage,
            None,
        )
    }

    /// [`Engine::with_storage`] for a window of this `kind`: the first page is of it from its
    /// first request. `private_blocker` is the blocker as private pages have it, which lets go
    /// what was turned off in a private window.
    #[allow(clippy::too_many_arguments)]
    pub fn with_storage_of(
        kind: WindowKind,
        private_blocker: Option<Hook>,
        wake: impl Fn() + Send + Sync + 'static,
        size: PhysicalSize<u32>,
        scale: f32,
        url: Url,
        blocker: Option<Hook>,
        proxy: Option<&proxy::Preferences>,
        less_motion: bool,
        storage: Option<PathBuf>,
        embedded: Option<&Embedded>,
    ) -> Result<Self, EngineError> {
        let keeper = keep_awake::of_this_system();
        Engine::build(
            kind,
            private_blocker,
            wake,
            size,
            scale,
            url,
            blocker,
            proxy,
            less_motion,
            storage,
            keeper,
            embedded,
        )
    }

    /// Like [`Engine::with_blocker`], with what keeps the screen on while a page holds a screen
    /// wake lock given by the caller. Without one, every request for a lock is refused.
    pub fn with_keeper(
        wake: impl Fn() + Send + Sync + 'static,
        size: PhysicalSize<u32>,
        scale: f32,
        url: Url,
        blocker: Option<Hook>,
        less_motion: bool,
        keeper: Option<Box<dyn servo::WakeLockDelegate>>,
    ) -> Result<Self, EngineError> {
        Engine::build(
            WindowKind::Ordinary,
            blocker.clone(),
            wake,
            size,
            scale,
            url,
            blocker,
            None,
            less_motion,
            None,
            keeper,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        kind: WindowKind,
        private_blocker: Option<Hook>,
        wake: impl Fn() + Send + Sync + 'static,
        size: PhysicalSize<u32>,
        scale: f32,
        url: Url,
        blocker: Option<Hook>,
        proxy: Option<&proxy::Preferences>,
        less_motion: bool,
        storage: Option<PathBuf>,
        keeper: Option<Box<dyn servo::WakeLockDelegate>>,
        embedded: Option<&Embedded>,
    ) -> Result<Self, EngineError> {
        // Servo does not choose a cryptography provider for the secure connections. An error
        // here only says that one was installed already.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

        limit::step("making the rendering context");
        let clock = Clock::default();
        let driver = Rc::new(Paced(clock.clone()));
        let context = page_context(size, driver)?;

        limit::step("building the engine");
        let wake: location::Wake = Arc::new(wake);
        let mut preferences = Preferences::default();
        if let Some(proxy) = proxy {
            preferences.network_proxy_mode = proxy.mode.to_owned();
            preferences.network_proxy_url.clone_from(&proxy.url);
            preferences.network_proxy_bypass.clone_from(&proxy.bypass);
        }
        // Here and not later, so that the first page already has the person's choice.
        if let Some(embedded) = embedded {
            preferences.network_cookies_third_party_blocked = embedded.refused;
            preferences
                .network_cookies_third_party_allowed_sites
                .clone_from(&embedded.allowed_sites);
        }
        // Only ever takes away: where the engine's default is off, it stays off.
        preferences.dom_webassembly_boa_enabled &= webassembly_on_boa(
            option_env!("PRECK_RELEASE_TAG").is_some(),
            CONTENT_PROCESSES.get().is_some(),
            LOCKDOWN.get().is_some(),
        );
        let websites = storage.map(websites::Websites::open);
        let mut builder = ServoBuilder::default()
            .preferences(preferences)
            .opts(Opts {
                storage_directory: websites
                    .as_ref()
                    .map(|websites| websites.folder().to_owned()),
                ..options()
            })
            .event_loop_waker(Box::new(Waker(wake.clone())));
        if let Some(keeper) = keeper {
            builder = builder.wake_lock_delegate(keeper);
        }
        let servo = builder.build();
        servo.setup_logging();
        let closed: Rc<RefCell<ClosedTabs<WebViewId>>> = Rc::default();
        let drawing_stopped: Rc<Cell<bool>> = Rc::default();
        let pages_on_processor: Rc<Cell<bool>> = Rc::default();
        servo.set_delegate(Rc::new(NoTab {
            blocker: blocker.clone(),
            private_blocker: private_blocker.clone(),
            closed: closed.clone(),
            drawing_stopped: drawing_stopped.clone(),
            pages_on_processor: pages_on_processor.clone(),
        }));
        // The engine hands the window no request for a permission unless these are on (issue
        // #322): the window takes each request (`PermissionAsk`) and asks the person.
        for name in [
            "dom_permissions_enabled",
            "dom_notification_enabled",
            "dom_geolocation_enabled",
            // A page reads the clipboard only through the window (issue #334): `ClipboardGate`.
            "dom_async_clipboard_enabled",
            // Sites stay empty without it (issue #656). `preck-headless` switches it on too.
            "dom_intersection_observer_enabled",
            // `Element.animate` and `getAnimations`: sites do not show dialogues and menus
            // without them (issue #663). `preck-headless` switches it on too.
            "dom_web_animations_enabled",
            // A page may keep the screen on while it is shown (issue #1152): `keep_awake`.
            "dom_wakelock_enabled",
            // `FontFace` and `document.fonts.load`: a site's application stops while it builds
            // its page and leaves it empty (issue #2078). `preck-headless` switches it on too.
            "dom_fontface_enabled",
            // The page's scroll bar, which can be dragged (issue #2854).
            "gfx_scroll_bars_enabled",
        ] {
            servo.set_preference(name, PrefValue::Bool(true));
        }
        // Bars and dialogues blur what is behind them (issue #2758), where the card draws the
        // pages: on the processor, scrolling under a blurred bar is much slower.
        servo.set_preference(
            "layout_css_backdrop_filter_enabled",
            PrefValue::Bool(context.context.draws_on_card()),
        );

        let core = Rc::new(Core {
            servo,
            private_blocker: RefCell::new(private_blocker),
            blocker,
            closed,
            drawing_stopped,
            pages_on_processor,
            place: Rc::default(),
            source: Rc::default(),
            backend: Rc::new(RefCell::new(location::Backend::of_this_system())),
            wake,
            popup_sites: RefCell::default(),
            websites,
        });
        let mut engine = Engine::over(core, context, clock, scale, 1.0);
        engine.kind = kind;
        engine.set_less_motion(less_motion);
        limit::step("making the first page");
        Ok(engine.with_first_page(url))
    }

    /// A window's part of the engine, with no page yet.
    fn over(
        core: Rc<Core>,
        PageContext {
            context,
            largest,
            shrink,
        }: PageContext,
        clock: Clock,
        scale: f32,
        zoom: f32,
    ) -> Engine {
        #[cfg(windows)]
        let shared = SHARE_PICTURE.get().map(|()| {
            let wake = core.wake.clone();
            SharedPicture {
                sender: RefCell::default(),
                picture: Picture::new(move || wake()),
            }
        });
        let home = Rc::new(Home {
            core: core.clone(),
            context: context.clone(),
            scale: Rc::new(Cell::new(scale * shrink)),
            zoom: Rc::new(Cell::new(zoom)),
            proxy_password: Rc::default(),
            unasked: RefCell::default(),
            unasked_open: Rc::default(),
        });
        Engine {
            #[cfg(windows)]
            shared,
            proxy_password: home.proxy_password.clone(),
            views: Vec::new(),
            active: 0,
            core,
            context,
            shrink: Cell::new(shrink),
            largest,
            scale: home.scale.clone(),
            zoom: home.zoom.clone(),
            home,
            keyboard: Cell::new(true),
            window_focused: Cell::new(true),
            minimised: Cell::new(false),
            kind: WindowKind::Ordinary,
            forget_private: Cell::new(false),
            clock,
            gather: RefCell::default(),
            adapters: Cell::default(),
            gather_asked: Cell::new(None),
            held: Arc::default(),
            frames_taken: Cell::new(0),
        }
    }

    /// Makes the first page of a window, which is the one that is shown.
    fn with_first_page(mut self, url: Url) -> Engine {
        let first = self.make_view(url, None);
        first.webview.show();
        self.views.push(first);
        self.tell_focus();
        self
    }

    /// The engine of one more window: the same Servo, and so the same cookies, storage and
    /// cache (rule WN2), with pages, a rendering context and a clock of its own. It starts with
    /// one page, at `size` physical pixels, showing `url`.
    pub fn another_window(
        &self,
        size: PhysicalSize<u32>,
        scale: f32,
        url: Url,
        kind: WindowKind,
    ) -> Result<Engine, EngineError> {
        let clock = Clock::default();
        let driver = Rc::new(Paced(clock.clone()));
        let context = page_context(size, driver)?;
        let mut engine = Engine::over(self.core.clone(), context, clock, scale, self.zoom.get());
        // Before the first page: it is of its window's kind from its first request.
        engine.kind = kind;
        Ok(engine.with_first_page(url))
    }

    /// Whether pages are told that the person wants less motion (the setting
    /// `accessibility.motion_pages`): `prefers-reduced-motion` then answers `reduce` in every
    /// page and frame, also in the pages that are open. Off, they are told nothing.
    pub fn set_less_motion(&self, on: bool) {
        self.servo
            .set_preference("layout_prefers_reduced_motion", PrefValue::Bool(on));
    }

    /// Whether the system asks for less motion: then nothing glides, and the steps of the
    /// wheel and of keys jump. Pages are not told of this; see [`Engine::set_less_motion`].
    pub fn set_system_less_motion(&self, on: bool) {
        self.servo
            .set_preference("layout_scroll_glide_enabled", PrefValue::Bool(!on));
    }

    /// What the system wishes of the pages' scroll bars, for all windows: the colours of a
    /// contrast theme that is on, and whether bars are always to be shown. Pages are not told.
    pub fn set_system_scroll_bars(&self, contrast: Option<SystemColours>, always_shown: bool) {
        self.servo
            .set_scroll_bar_style(scroll_bar_style(contrast, always_shown));
    }

    /// A page of the engine that loads `url`, hidden: [`Engine::select_tab`] shows it.
    fn make_view(&self, url: Url, link: Option<LinkLoad>) -> View {
        let private = self.kind.is_private();
        let shared = self.home.shared(private);
        shared.requested.borrow_mut().push(url.to_string());
        let mut builder = WebViewBuilder::new(&self.servo, self.context.clone());
        if let Some(link) = link {
            builder = builder.opened_by_link(link);
        }
        self.home.view(builder.url(url), shared, private)
    }

    // ---------- the tabs that pages ask for and close (issue #2490) ----------

    /// The person pressed a button or a key on the shown page, which was the input `input`: it
    /// may open one tab, `behind` this one if Ctrl was held (rules NT2 and NT5).
    pub fn give_leave(&self, input: u64, behind: bool) {
        self.view()
            .shared
            .pressed
            .set(Some((Instant::now(), input)));
        self.view().shared.leave.set(Leave::Given {
            at: Instant::now(),
            behind,
            input,
        });
    }

    /// Whether the tab with this number is a private page.
    pub fn is_private_tab(&self, index: usize) -> bool {
        self.views.get(index).is_some_and(|view| view.private)
    }

    /// The sites that may open tabs without a leave, in every window (rule NT7).
    pub fn set_popup_sites(&self, sites: &[String]) {
        *self.popup_sites.borrow_mut() = sites.to_vec();
    }

    /// What [`Engine::set_popup_sites`] was last told.
    #[cfg(test)]
    pub(crate) fn popup_sites(&self) -> Vec<String> {
        self.core.popup_sites.borrow().clone()
    }

    /// The tabs that pages asked for, each with the number of the tab that asked.
    pub fn take_new_tabs(&self) -> Vec<(usize, NewTab)> {
        let mut taken = Vec::new();
        for (index, view) in self.views.iter().enumerate() {
            let asked = view.shared.opened.take();
            taken.extend(asked.into_iter().map(|tab| (index, tab)));
        }
        taken
    }

    /// Gives a tab of [`Engine::take_new_tabs`] the number `at`. It is not shown.
    pub fn adopt_tab(&mut self, at: usize, tab: NewTab) {
        let at = at.min(self.views.len());
        if at <= self.active {
            self.active += 1;
        }
        self.views.insert(at, tab.view);
    }

    /// The numbers of the tabs that have been closed by a script.
    pub fn take_closed_by_page(&self) -> Vec<usize> {
        self.views
            .iter()
            .enumerate()
            .filter(|(_, view)| view.shared.closed_by_page.take())
            .map(|(index, _)| index)
            .collect()
    }

    /// What is kept of closed pages, which outlives the window.
    #[cfg(test)]
    pub(crate) fn closed_pages(&self) -> Rc<RefCell<ClosedTabs<WebViewId>>> {
        self.closed.clone()
    }

    /// The last private window is going: what closed private pages left is
    /// forgotten as this window's engine goes.
    pub fn forget_private_at_close(&self) {
        self.forget_private.set(true);
    }

    /// The kind of the pages that are opened from now on: a private page has the cookies,
    /// storage and cache of the private session (`docs/design/ux/windows.md`, PV2).
    pub fn set_window_kind(&mut self, kind: WindowKind) {
        self.kind = kind;
    }

    /// The page that is shown.
    fn view(&self) -> &View {
        &self.views[self.active]
    }

    // ---------- the tabs ----------

    /// How many pages the engine has: one for each tab.
    pub fn tab_count(&self) -> usize {
        self.views.len()
    }

    /// Opens a page that loads `url`, after the last, and returns its number. It is not shown
    /// (see [`Engine::select_tab`]). Every page is made by the same engine, so whatever the
    /// engine does to keep sites apart (one process for each site, where it does so) is what it
    /// does for a tab; nothing here chooses.
    pub fn open_tab(&mut self, url: Url) -> usize {
        self.add_view(url, None)
    }

    /// [`Engine::open_tab`] for a link of a page, with what [`Engine::take_middle_links`] gave.
    pub fn open_link_tab(&mut self, url: Url, link: LinkLoad) -> usize {
        self.add_view(url, Some(link))
    }

    fn add_view(&mut self, url: Url, link: Option<LinkLoad>) -> usize {
        let view = self.make_view(url, link);
        self.views.push(view);
        self.views.len() - 1
    }

    /// Closes the page with this number. The page that is shown stays shown; if it was this one,
    /// the page that has the number `coming` once this one is gone is shown. That page is shown
    /// before this one is closed, and no other: a page in a folded group may not be shown, not
    /// even for a moment (rule GR9 of `docs/design/ux/tab-groups.md`). The last page cannot be
    /// closed (the window closes instead): that answers `false`.
    pub fn close_tab(&mut self, index: usize, coming: usize) -> bool {
        if self.views.len() < 2 || index >= self.views.len() {
            return false;
        }
        if index == self.active {
            // The number it has while the closed page is still in the list.
            self.select_tab(coming + usize::from(coming >= index));
        }
        let was_shown = index == self.active;
        // The page is dropped, which closes it: what it asked and nobody answered is refused.
        let view = self.views.remove(index);
        self.remember_closed(&view);
        drop(view);
        if index < self.active {
            self.active -= 1;
        }
        self.active = self.active.min(self.views.len() - 1);
        if was_shown {
            self.show_active();
        }
        true
    }

    /// Moves the page with this number to the window of `to`, after its last page, without
    /// loading it again (rule WN5). The page that has the number `coming` once this one is gone
    /// is shown here if the moved one was; the last page may go, and then this engine has none
    /// and its window closes. The page comes hidden: [`Engine::select_tab`] shows it. Says
    /// whether it moved; it does not while a graphics device is lost and not yet replaced.
    pub fn move_tab_to(&mut self, index: usize, coming: usize, to: &mut Engine) -> bool {
        if index >= self.views.len() {
            return false;
        }
        // What waits was for the page as it is here.
        self.give_all();
        let was_shown = index == self.active;
        let webview = &self.views[index].webview;
        webview.stop_autoscroll();
        webview.hide();
        if !webview.move_to_rendering_context(to.context.clone()) {
            if was_shown {
                self.show_active();
            }
            return false;
        }
        if was_shown && self.views.len() > 1 {
            self.select_tab(coming + usize::from(coming >= index));
        }
        let view = self.views.remove(index);
        // A dialog that is open belongs to this window, which can no longer answer the page.
        view.shared.files.drop_all();
        view.shared.colours.drop_all();
        if index < self.active {
            self.active -= 1;
        }
        self.active = self.active.min(self.views.len().saturating_sub(1));
        view.webview.set_focused(false);
        view.webview.set_accessibility_active(false);
        view.shared.tree_updates.take();
        // What it opens from now on is a page of its new window.
        *view.shared.home.borrow_mut() = Some(to.home.clone());
        // The password that was typed for a proxy is the window's.
        *view.shared.proxy_password.borrow_mut() = to.proxy_password.clone();
        view.webview
            .set_hidpi_scale_factor(Scale::new(to.scale.get()));
        view.webview.set_page_zoom(to.zoom.get());
        to.views.push(view);
        true
    }

    /// Keeps what the blocker needs of a page that is going: what it sent may still be on the
    /// way.
    fn remember_closed(&self, view: &View) {
        if view.private {
            self.closed.borrow_mut().closed_private(view.webview.id());
        }
        if let Some(url) = view.webview.url() {
            self.closed.borrow_mut().remember(
                view.webview.id(),
                url.to_string(),
                if view.private {
                    WindowKind::Private
                } else {
                    WindowKind::Ordinary
                },
                Instant::now(),
            );
        }
    }

    /// Shows the page with this number, and hides the one that was shown. The page that is shown
    /// has the keyboard if the page of the window has it, and is drawn again.
    pub fn select_tab(&mut self, index: usize) {
        if index >= self.views.len() || index == self.active {
            return;
        }
        // What waits was for the page that is left.
        self.give_all();
        let left = self.view();
        left.webview.set_focused(false);
        left.webview.hide();
        // What nobody reads is not built, and what it sent is not kept.
        left.webview.set_accessibility_active(false);
        left.shared.tree_updates.take();
        // A list is only ever that of the page on screen: a page in the back has none.
        left.shared.select.drop_all();
        left.shared.menu.drop_all();
        left.shared.files.drop_untaken();
        left.shared.colours.drop_untaken();
        self.active = index;
        self.view().shared.select.drop_all();
        self.view().shared.menu.drop_all();
        // One that came while the page was behind is not opened now.
        self.view().shared.files.drop_untaken();
        self.view().shared.colours.drop_untaken();
        self.show_active();
    }

    fn show_active(&self) {
        let view = self.view();
        // In a minimised window no page is shown, whichever tab comes to the front.
        if !self.minimised.get() {
            view.webview.show();
        }
        self.tell_focus();
        view.shared.frame_ready.set(true);
        view.shared.changed();
        // A page that watches and was told nothing while it was behind is told now (LP3).
        self.follow_location();
    }

    /// Says whether the window is minimised (issue #990). The page that is shown is hidden
    /// while it is, and is shown again when the window comes back. It keeps its size, and its
    /// sound goes on.
    pub fn set_minimised(&self, minimised: bool) {
        if self.minimised.replace(minimised) == minimised {
            return;
        }
        if minimised {
            self.view().webview.hide();
        } else {
            self.show_active();
        }
    }

    /// Moves the page with this number to another place in the list. The one that is shown stays
    /// shown.
    pub fn move_tab(&mut self, from: usize, to: usize) {
        if from >= self.views.len() || to >= self.views.len() || from == to {
            return;
        }
        let shown = self.active;
        let view = self.views.remove(from);
        self.views.insert(to, view);
        self.active = if shown == from {
            to
        } else if from < shown && shown <= to {
            shown - 1
        } else if to <= shown && shown < from {
            shown + 1
        } else {
            shown
        };
    }

    /// What the engine knows about the page with this number.
    pub fn page_of(&self, index: usize) -> Option<PageState> {
        self.views.get(index).map(View::page)
    }

    /// Whether the page with this number is loading something.
    pub fn is_loading_of(&self, index: usize) -> bool {
        self.views.get(index).is_some_and(View::is_loading)
    }

    /// Like [`Engine::take_seen`], for the page with this number.
    pub fn take_seen_of(&self, index: usize) -> Vec<Seen> {
        self.views
            .get(index)
            .map(|view| view.shared.seen.take())
            .unwrap_or_default()
    }

    /// Like [`Engine::take_refused`], for the page with this number.
    pub fn take_refused_of(&self, index: usize) -> Vec<String> {
        self.views
            .get(index)
            .map(|view| view.shared.refused.take())
            .unwrap_or_default()
    }

    /// Like [`Engine::take_permission_asks`], for the page with this number.
    pub fn take_permission_asks_of(&self, index: usize) -> Vec<PermissionAsk> {
        self.views
            .get(index)
            .map(|view| view.shared.permissions.borrow_mut().take_ready())
            .unwrap_or_default()
    }

    /// The content blocker this engine puts every request to, if it has one.
    pub fn blocker(&self) -> Option<&Hook> {
        self.blocker.as_ref()
    }

    /// What happened since the last call that the site button counts, in order: new documents,
    /// and the blocker's answers to the page's requests.
    pub fn take_seen(&self) -> Vec<Seen> {
        self.view().shared.seen.take()
    }

    /// The requests of the page for a permission since the last call, in order. Each has to be
    /// answered (`PermissionAsk::allow`, `deny`, `not_now`): the page goes on meanwhile, and a
    /// request that is dropped is refused.
    pub fn take_permission_asks(&self) -> Vec<PermissionAsk> {
        self.view().shared.permissions.borrow_mut().take_ready()
    }

    /// The files that the navigations of any tab led to since the last call, in order (rule DL1
    /// of `docs/design/ux/downloads.md`). The tab stayed on its page. Dropping an [`Offered`]
    /// stops its transfer.
    pub fn take_downloads(&self) -> Vec<Offered> {
        self.views
            .iter()
            .enumerate()
            .flat_map(|(place, view)| {
                // Taken while the private page is there, so that it is this page's session.
                let private = view
                    .private
                    .then(|| self.servo.network_manager().private_session());
                view.shared
                    .downloads
                    .take()
                    .into_iter()
                    .map(move |download| Offered::from_engine(place, download, private))
            })
            .collect()
    }

    /// Asks for a file again, or for the rest of it (rules DL9 and DL3): with the cookies the
    /// site has for the address, and from `from_byte` on if the first answer gave `validator`.
    /// The answer is read from the returned source; dropping it stops the transfer.
    pub fn fetch_download(
        &self,
        url: &str,
        referrer: Option<&str>,
        from_byte: Option<u64>,
        validator: Option<&str>,
        private: Option<PrivateSession>,
    ) -> Result<Source, String> {
        let url = Url::parse(url).map_err(|error| error.to_string())?;
        let referrer = referrer.and_then(|referrer| Url::parse(referrer).ok());
        let file = self.servo.network_manager().fetch_download(DownloadFetch {
            url,
            private_session: private,
            referrer,
            from_byte,
            validator: validator.map(str::to_owned),
        })?;
        Ok(Box::new(source_of(move |wait| {
            let file = &file;
            file.events.recv_timeout(wait)
        })))
    }

    /// The notifications that pages were allowed to show since the last call, in order (issue
    /// #333). The window shows them (`notification.rs`). They are the window's and name their own
    /// origin, so they are taken from every tab, the ones behind the shown one as well.
    pub fn take_notifications(&self) -> Vec<Incoming> {
        self.views
            .iter()
            .flat_map(|view| view.shared.notifications.take())
            .collect()
    }

    /// Takes back what the open page and its frames were told about `kind` (rule PL3): the next
    /// request for it in the same document reaches the window again, whatever it was answered
    /// before. The page is not reloaded. The clipboard is not one of the engine's kinds, and
    /// nothing is done for it.
    pub fn reset_permission(&self, kind: Kind) {
        if let Some(feature) = engine_feature(kind) {
            self.view().webview.reset_permission(feature);
        }
    }

    /// The addresses that a page sent the tab to and that were refused since the last call, in
    /// order (`mailto:`, `ftp:` and every other kind that the browser cannot open, as
    /// `broken::line::cannot_open` says). The tab stayed on its page; the window shows the line
    /// of section 4 of `docs/design/ux/broken-site.md` for each.
    pub fn take_refused(&self) -> Vec<String> {
        self.view().shared.refused.take()
    }

    /// Lets the engine do the work that is waiting. Call it after every wake-up.
    pub fn spin(&self) {
        let due = self.gather.borrow_mut().due(self.clock.ticks());
        self.give(due);
        self.ask_for_the_gathered();
        self.servo.spin_event_loop();
        self.probe_memory();
        self.views.iter().for_each(View::settle_move);
        self.run_find_steps();
        self.follow_location();
    }

    /// Job only: when `PRECK_PROBE_DIR\ask` names a file, write the memory report there.
    fn probe_memory(&self) {
        let Some(dir) = std::env::var_os("PRECK_PROBE_DIR").map(std::path::PathBuf::from) else {
            return;
        };
        let Ok(name) = std::fs::read_to_string(dir.join("ask")) else {
            return;
        };
        let _ = std::fs::remove_file(dir.join("ask"));
        let out = dir.join(name.trim());
        let callback = servo_base::generic_channel::GenericCallback::new(
            move |result: Result<servo::profile_traits::mem::MemoryReportResult, _>| {
                let Ok(result) = result else { return };
                let mut text = String::new();
                for process in result.results {
                    for report in process.reports {
                        let path = report.path.join("/");
                        text += &format!("{}\t{}\t{path}\n", process.pid, report.size);
                    }
                }
                text += &servo_base::probe::lines(std::process::id());
                let _ = std::fs::write(&out, text);
            },
        );
        if let Ok(callback) = callback {
            self.servo.create_memory_report(callback);
        }
    }

    /// Whether the engine draws no more, so that the browser has to be started again
    /// (issue #968).
    pub fn drawing_stopped(&self) -> bool {
        self.drawing_stopped.get()
    }

    /// Whether the processor has just taken over the drawing of the pages from a graphics
    /// card that is lost (issue #1416). True once.
    pub fn take_pages_on_processor(&self) -> bool {
        self.pages_on_processor.take()
    }

    /// Makes the engine say that the processor draws the pages, for the test of the window.
    #[doc(hidden)]
    pub fn say_pages_on_processor_for_testing(&self) {
        self.pages_on_processor.set(true);
    }

    /// Ends the thread that draws the shown page, for the test of what follows.
    #[doc(hidden)]
    pub fn break_drawing_for_testing(&self) {
        // Says so in the log of a check: the panic that follows is not a fault (issue #1361).
        note!("preck-shell: ending drawing on purpose: WRSceneBuilder will panic");
        crate::panics::drawing_ends_on_purpose();
        self.servo
            .break_drawing_thread_for_testing(&self.view().webview);
    }

    /// What the engine knows about the page now.
    pub fn page(&self) -> PageState {
        self.view().page()
    }

    /// Whether the page in front asks for rendering updates, as for an animation that moves.
    pub fn animating(&self) -> bool {
        self.view().webview.animating()
    }

    /// Whether the page has loaded some content that is still being fetched or run.
    pub fn is_loading(&self) -> bool {
        self.view().is_loading()
    }

    /// What each page was asked to load, for the page with this number.
    pub fn requested_of(&self, index: usize) -> Vec<String> {
        self.views
            .get(index)
            .map(|view| view.shared.requested.borrow().clone())
            .unwrap_or_default()
    }

    /// Every address the window has asked the engine to load, in order, the first one included.
    pub fn requested(&self) -> Vec<String> {
        self.view().shared.requested.borrow().clone()
    }

    /// Changes the proxy while the engine runs. The three preferences change at once, so that no
    /// address is ever used with the exceptions of another.
    pub fn set_proxy(&self, proxy: &proxy::Preferences) {
        // What was asked and typed was for the proxy that was set.
        self.proxy_password.borrow_mut().take();
        for view in &self.views {
            view.shared.proxy_question.take();
            view.shared.proxy_password_given.borrow_mut().take();
            view.shared.changed();
        }
        self.servo.set_preferences(vec![
            ("network_proxy_mode", PrefValue::Str(proxy.mode.to_owned())),
            ("network_proxy_url", PrefValue::Str(proxy.url.clone())),
            ("network_proxy_bypass", PrefValue::Str(proxy.bypass.clone())),
        ]);
    }

    /// Changes what is refused to embedded sites while the engine runs: for every window, a
    /// private one too. Pages that are open follow it fully after a reload.
    pub fn set_embedded(&self, embedded: &Embedded) {
        self.servo.set_preferences(vec![
            (
                "network_cookies_third_party_allowed_sites",
                PrefValue::from(embedded.allowed_sites.clone()),
            ),
            (
                "network_cookies_third_party_blocked",
                PrefValue::Bool(embedded.refused),
            ),
        ]);
    }

    /// What to answer when `proxy` ([`ProxyAsk::proxy`]) next asks for the password.
    pub fn use_proxy_password(&self, proxy: Url, password: Secret) {
        *self.proxy_password.borrow_mut() = Some((proxy, password));
    }

    /// Asks the engine to build a tree of the page for an assistive tool, which it does not do
    /// until now (issue #119): this switches the engine's preference `accessibility_enabled` on,
    /// and then the page's tree. Returns the id that the window's own tree must hang the page's
    /// tree from, before it hands over anything the engine sends (`take_tree_updates`).
    ///
    /// The preference is read by the engine's threads as they need it, so switching it here
    /// works because the page runs in this process. If the page ever runs in a process of its
    /// own, the preference has to be passed to it.
    pub fn start_page_tree(&self) -> Option<TreeId> {
        self.servo
            .set_preference("accessibility_enabled", PrefValue::Bool(true));
        self.view().webview.set_accessibility_active(true)
    }

    /// Opens every page larger or smaller by this factor (the setting `accessibility.zoom`).
    pub fn set_zoom(&self, zoom: f32) {
        self.zoom.set(zoom);
        for view in &self.views {
            view.webview.set_page_zoom(zoom);
        }
    }

    /// The id of the page's tree, if it is being built.
    pub fn page_tree_id(&self) -> Option<TreeId> {
        self.view().webview.accesskit_tree_id()
    }

    /// The trees the engine has sent since the last call, in the order it sent them.
    pub fn take_tree_updates(&self) -> Vec<TreeUpdate> {
        self.view().shared.tree_updates.take()
    }

    /// How many tree updates the engine has sent in all. It is 0 for as long as no assistive
    /// tool has asked: the page's tree is not built for nobody.
    pub fn tree_updates_sent(&self) -> u64 {
        self.view().shared.tree_updates_sent.get()
    }

    /// Passes on to the page what an assistive tool asked of a node of its tree: press it, give
    /// it the keyboard.
    /// A press is the person's act, and gives the leave that a click gives (rule NT5).
    pub fn forward_page_action(&self, request: ActionRequest) {
        if let Some(input) = self.servo.forward_accessibility_action(request) {
            self.give_leave(input.into(), false);
        }
    }

    /// Loads `url`. It becomes a new entry in the history.
    pub fn load(&self, url: Url) {
        // A page that waits for an answer cannot be left.
        self.view().shared.message.person_leaves(true);
        self.view()
            .shared
            .requested
            .borrow_mut()
            .push(url.to_string());
        self.ask_after_crash();
        self.forget_escape();
        self.end_wait();
        self.view().webview.load(url);
    }

    /// Loads the address that the person sent from the address field. Until its document takes
    /// the place of the one shown, or the load ends without one, what the person types is not
    /// for the page that is still shown (issue #2607).
    pub fn load_typed(&self, url: Url) {
        // Also for a place within the page shown: a load makes a new document even then.
        self.load(url);
        self.view().shared.arriving.set(true);
    }

    /// Whether the shown tab still waits for the document of a typed address.
    pub fn awaits_document(&self) -> bool {
        self.views
            .get(self.active)
            .is_some_and(|view| view.shared.arriving.get())
    }

    /// The person has turned to the page that is shown, or has asked for something else.
    pub fn end_wait(&self) {
        if let Some(view) = self.views.get(self.active) {
            view.shared.arriving.set(false);
        }
    }

    pub fn go_back(&self) {
        if self.view().webview.can_go_back() {
            self.end_wait();
            self.view().shared.message.person_leaves(false);
            self.ask_after_crash();
            self.forget_escape();
            let _ = self.view().webview.go_back(1);
        }
    }

    pub fn go_forward(&self) {
        if self.view().webview.can_go_forward() {
            self.end_wait();
            self.view().shared.message.person_leaves(false);
            self.ask_after_crash();
            self.forget_escape();
            let _ = self.view().webview.go_forward(1);
        }
    }

    pub fn reload(&self) {
        self.view().shared.message.person_leaves(true);
        self.ask_after_crash();
        self.forget_escape();
        self.end_wait();
        self.view().webview.reload();
    }

    /// The window asks for a page. A tab that crashed stays one until another address or a new
    /// document is there, so that the engine's own page for a crash is not uncovered meanwhile.
    fn ask_after_crash(&self) {
        let shared = &self.view().shared;
        shared
            .asked_after_crash
            .set(shared.crashed.borrow().is_some());
    }

    /// Gives the page a room of `size` physical pixels, at `scale` physical pixels to a logical
    /// one. A page too large to be drawn like that is drawn smaller (`engine/page_size.rs`);
    /// the window sees it only in the size of the pictures.
    pub fn resize(&self, size: PhysicalSize<u32>, scale: f32) {
        let drawn = Drawn::within(size, self.largest);
        self.shrink.set(drawn.shrink);
        let scale = scale * drawn.shrink;
        self.scale.set(scale);
        for view in &self.views {
            view.webview.set_hidpi_scale_factor(Scale::new(scale));
        }
        // The pages share one rendering context, so one resize is the size of all of them.
        self.view().webview.resize(drawn.size);
    }

    /// The place `x`, `y` of the window's page area in the page's picture.
    fn in_picture(&self, x: f32, y: f32) -> DevicePoint {
        let shrink = self.shrink.get();
        DevicePoint::new(x * shrink, y * shrink)
    }

    /// The other way: a place that the engine named in the page's picture, in the window's page
    /// area.
    fn in_window(&self, area: InputArea) -> InputArea {
        let shrink = self.shrink.get();
        InputArea {
            x: area.x / shrink,
            y: area.y / shrink,
            width: area.width / shrink,
            height: area.height / shrink,
            secret: area.secret,
        }
    }

    /// What times the pictures: the window tells it which screen it is on.
    pub fn clock(&self) -> Clock {
        self.clock.clone()
    }

    /// An input that the page need not be given more often than once a picture.
    fn arrived(&self, input: Input) {
        let now = self.gather.borrow_mut().arrived(input, self.clock.ticks());
        let given = !now.is_empty();
        self.give(now);
        // The engine acts on what it was given when it next runs, and it may have no other
        // reason to run before the clock's next picture (issue #2540).
        if given {
            (self.wake)();
        }
        self.ask_for_the_gathered();
    }

    /// Has the clock wake the window while input may be waiting for the next picture.
    fn ask_for_the_gathered(&self) {
        let picture = self.clock.ticks();
        if self.gather.borrow().waiting() &&
            self.gather_asked.replace(Some(picture)) != Some(picture)
        {
            let wake = self.wake.clone();
            self.clock.next_picture(move || wake());
        }
    }

    /// Gives the page what waits, before something that must not overtake it.
    fn give_all(&self) {
        let all = self.gather.borrow_mut().all();
        self.give(all);
    }

    fn give(&self, inputs: Vec<Input>) {
        for input in inputs {
            match input {
                Input::Moved { x, y } => self.give_move(x, y),
                Input::Wheel {
                    lines,
                    dx,
                    dy,
                    x,
                    y,
                } => {
                    let wheel = if lines {
                        PageWheel::Lines { x: dx, y: dy }
                    } else {
                        PageWheel::Pixels { x: dx, y: dy }
                    };
                    self.give_wheel(wheel, x, y);
                },
            }
        }
    }

    /// The pointer moved to `x`, `y` (physical pixels from the page's top left corner).
    pub fn mouse_moved(&self, x: f32, y: f32) {
        self.arrived(Input::Moved { x, y });
    }

    /// The pointer left the page.
    pub fn mouse_left(&self) {
        self.give_all();
        let _ = self
            .view()
            .webview
            .notify_input_event(InputEvent::MouseLeftViewport(
                servo::MouseLeftViewportEvent::default(),
            ));
    }

    fn give_move(&self, x: f32, y: f32) {
        let event = MouseMoveEvent::new(self.in_picture(x, y).into());
        let _ = self
            .view()
            .webview
            .notify_input_event(InputEvent::MouseMove(event));
    }

    /// Whether Shift is held, wherever the keyboard is: a press on the track of the page's
    /// scroll bar with Shift brings the thumb to the pointer (issue #2855).
    pub fn shift_held(&self, held: bool) {
        self.view().webview.set_shift_held(held);
    }

    /// Passes a button on to the shown page. Returns the number of this event.
    pub fn mouse_button(&self, pressed: bool, button: PageButton, x: f32, y: f32) -> u64 {
        self.give_all();
        let action = if pressed {
            MouseButtonAction::Down
        } else {
            MouseButtonAction::Up
        };
        let event = MouseButtonEvent::new(action, button.into(), self.in_picture(x, y).into());
        let input: u64 = self
            .view()
            .webview
            .notify_input_event(InputEvent::MouseButton(event))
            .into();
        // The window opens a link clicked with this button by itself (rule NT2).
        if pressed && matches!(button, PageButton::Middle) {
            self.view().shared.leave.set(Leave::Middle {
                at: Instant::now(),
                input,
            });
        }
        input
    }

    /// The press of the middle button that the shown page has left to the window since this
    /// was last asked (issue #1227), as `mouse_button` numbered it.
    pub fn take_middle_press(&self) -> Option<u64> {
        let mut shown = None;
        for (index, view) in self.views.iter().enumerate() {
            let press = view.shared.middle_press.take();
            if index == self.active {
                shown = press;
            }
        }
        shown
    }

    /// The links that were clicked with the middle button in the shown tab, each with the
    /// address of the document that it was in. Those of the other tabs are dropped.
    pub fn take_middle_links(&self) -> Vec<(Url, Url, LinkLoad)> {
        let mut shown = Vec::new();
        for (index, view) in self.views.iter().enumerate() {
            let links = view.shared.middle_links.take();
            if index == self.active {
                shown = links;
            }
        }
        shown
    }

    /// Takes hold of the area at `x`, `y` of the shown page to scroll it (see
    /// `WebView::start_autoscroll`): whether it can go sideways, and up and down.
    pub fn start_autoscroll(&self, x: f32, y: f32) -> Option<(bool, bool)> {
        self.view()
            .webview
            .start_autoscroll(self.in_picture(x, y))
            .map(|axes| (axes.sideways, axes.up_and_down))
    }

    /// The speed of that scrolling, in physical pixels a second.
    pub fn set_autoscroll_speed(&self, x: f32, y: f32) {
        self.view()
            .webview
            .set_autoscroll_speed(DeviceVector2D::new(x, y) * self.shrink.get());
    }

    /// Ends it, in whichever tab it was.
    pub fn stop_autoscroll(&self) {
        for view in &self.views {
            view.webview.stop_autoscroll();
        }
    }

    /// The number of the shown page's document: it changes when another is loaded.
    pub fn document(&self) -> u64 {
        self.view().shared.document.get()
    }

    /// The wheel turned at `x`, `y`. A positive `y` scrolls the page up, as on every desktop.
    pub fn wheel(&self, wheel: PageWheel, x: f32, y: f32) {
        let (lines, dx, dy) = match wheel {
            PageWheel::Lines { x, y } => (true, x, y),
            PageWheel::Pixels { x, y } => (false, x, y),
        };
        self.arrived(Input::Wheel {
            lines,
            dx,
            dy,
            x,
            y,
        });
    }

    fn give_wheel(&self, wheel: PageWheel, x: f32, y: f32) {
        // The same size of a line as servoshell uses, in pixels.
        const LINE: f32 = 76.0;
        let (dx, dy) = match wheel {
            PageWheel::Lines { x, y } => (x * LINE, y * LINE),
            PageWheel::Pixels { x, y } => (x, y),
        };
        let delta = WheelDelta {
            x: f64::from(dx * self.shrink.get()),
            y: f64::from(dy * self.shrink.get()),
            z: 0.0,
            mode: WheelMode::DeltaPixel,
        };
        let mut event = WheelEvent::new(delta, self.in_picture(x, y).into(), Modifiers::default());
        event.glide = wheel.is_a_step();
        let _ = self
            .view()
            .webview
            .notify_input_event(InputEvent::Wheel(event));
    }

    /// A key was pressed or released with the keyboard on the page (`keys.rs` decides which keys
    /// come here). The page may use it, or not. Returns the number of this event.
    pub fn key(&self, event: KeyboardEvent) -> u64 {
        self.give_all();
        self.view()
            .webview
            .notify_input_event(InputEvent::Keyboard(event))
            .into()
    }

    /// Runs `script` in the shown page and hands `done` whether it answered `true`, once the
    /// page's script has come to it (`--check-smooth`).
    pub fn ask(&self, script: &str, done: impl FnOnce(bool) + 'static) {
        self.view()
            .webview
            .evaluate_javascript(script, move |result| {
                done(matches!(result, Ok(JSValue::Boolean(true))))
            });
    }

    /// The system's input method composed or committed some text for the field of the page that
    /// has the keyboard.
    pub fn ime(&self, event: ImeEvent) {
        self.give_all();
        let _ = self
            .view()
            .webview
            .notify_input_event(InputEvent::Ime(event));
    }

    /// Where the field of the page that has the keyboard is, if one does and it takes text.
    pub fn input_area(&self) -> Option<InputArea> {
        let (_, area) = (*self.view().shared.input_method.borrow())?;
        Some(self.in_window(area))
    }

    /// Whether the page has the keyboard: it is told when the keyboard goes into the window's own
    /// controls and when it comes back, so that a field of the page stops showing its caret while
    /// the person types an address. The engine starts with the keyboard on.
    pub fn set_has_keyboard(&self, has: bool) {
        self.keyboard.set(has);
        self.tell_focus();
    }

    /// Says whether the window has the system's focus: another window or program may be in
    /// front (issue #2581). The shown page, and no other, then gets `blur` or `focus`, and
    /// `document.hasFocus()` answers accordingly. A page that did not have the keyboard, because
    /// the address line had it, is told nothing when the window comes back.
    pub fn set_window_focused(&self, focused: bool) {
        self.window_focused.set(focused);
        self.tell_focus();
    }

    /// The shown page has the focus if its window has it and the page has the keyboard.
    fn tell_focus(&self) {
        if let Some(view) = self.views.get(self.active) {
            view.webview
                .set_focused(self.keyboard.get() && self.window_focused.get());
        }
    }

    /// The name that OpenGL gives of what the pages are drawn with, for `--check-smooth`.
    pub fn renderer_name(&self) -> Option<String> {
        self.context.make_current().ok()?;
        let name = self.context.gleam_gl_api().get_string(GL_RENDERER);
        (!name.is_empty()).then_some(name)
    }

    /// The picture that the window draws from the graphics card, where it is shared.
    #[cfg(windows)]
    pub fn shared_picture(&self) -> Option<Arc<Picture>> {
        let shared = self.shared.as_ref()?;
        (!matches!(shared.picture.way(), Way::Copy(_))).then(|| shared.picture.clone())
    }

    /// How the picture reaches the window, for `--check-smooth`.
    pub fn picture_way(&self) -> String {
        #[cfg(windows)]
        if let Some(shared) = &self.shared {
            match shared.picture.way() {
                Way::Shared => return "shared on the graphics card".to_string(),
                Way::Copy(why) => return format!("copied through memory ({why})"),
                Way::Untried => {},
            }
        }
        "copied through memory".to_string()
    }

    /// What is said of the pages' graphics adapter and the window's, for `--check-smooth`.
    /// `None` unless the pages are drawn on the card.
    pub fn adapters_note(&self) -> Option<String> {
        if !self.context.draws_on_card() {
            return None;
        }
        let processor = crate::drawing::said() == Some(crate::drawing::Drawer::Processor);
        let note = crate::drawing::adapters_note(
            iced_wgpu::adapter_luid(),
            self.context.adapter_luid(),
            processor,
        );
        Some(note.to_string())
    }

    /// Takes the pages to the adapter that the window draws on, also after the window has gone
    /// to another device (issue #1763), and says on standard error where the two stand.
    fn follow_window_adapter(&self) {
        let Some(pages) = self.context.adapter_luid() else {
            return;
        };
        let window = iced_wgpu::adapter_luid();
        let processor = crate::drawing::said() == Some(crate::drawing::Drawer::Processor);
        let has_device = iced_wgpu::adapter_info().is_some();
        if !crate::drawing::window_has_answered(window, has_device, processor) {
            return;
        }
        let now = (window, Some(pages));
        let before = self.adapters.replace(Some(now));
        if before == Some(now) {
            return;
        }
        if let Some(luid) = window &&
            may_follow(luid)
        {
            SoftwareRenderingContext::draw_beside(window);
        }
        note!(
            "preck-shell: the pages' graphics adapter: {}",
            crate::drawing::adapters_note(window, Some(pages), processor)
        );
        // Sharing that was given up between two adapters can work again.
        #[cfg(windows)]
        if before.is_some_and(|(_, old)| old != Some(pages)) &&
            let Some(shared) = &self.shared
        {
            shared.picture.try_again();
        }
        // The engine goes over when it next runs.
        if self.context.adapter_changed() {
            (self.wake)();
        }
    }

    /// Hands what was just drawn to the window as a shared texture. `true` if the window needs
    /// no copy of it.
    fn share(&self) -> bool {
        #[cfg(windows)]
        if let Some(shared) = &self.shared {
            match crate::drawing::said() {
                Some(crate::drawing::Drawer::Card) => {
                    let sent = shared
                        .sender
                        .borrow_mut()
                        .send(&*self.context, &shared.picture);
                    return sent && shared.picture.way() == Way::Shared;
                },
                Some(crate::drawing::Drawer::Processor) => shared
                    .picture
                    .give_up("the window is drawn by the processor".to_string()),
                // The window has not drawn the page yet.
                None => {},
            }
        }
        false
    }

    /// The pictures a second of the screen that the window is on, if the system says.
    pub fn screen_rate(&self) -> Option<f64> {
        self.clock.timing().rate
    }

    /// For `--stats`: what draws the window and the pages, and the card that the screen hangs
    /// on. Where the window's card is another, each picture crosses from one to the other.
    pub fn drawn_by(&self, window_handle: isize) -> Vec<String> {
        let window = match crate::drawing::said() {
            Some(crate::drawing::Drawer::Processor) => "the processor".to_string(),
            _ => crate::drawing::adapter().map_or("not known".to_string(), |adapter| adapter.name),
        };
        let pages = if self.context.draws_on_card() {
            format!(
                "the graphics card ({})",
                crate::drawing::adapters_note(
                    iced_wgpu::adapter_luid(),
                    self.context.adapter_luid(),
                    crate::drawing::said() == Some(crate::drawing::Drawer::Processor),
                )
            )
        } else {
            "the processor".to_string()
        };
        vec![
            format!("the window is drawn by: {window}"),
            format!("the pages are drawn by: {pages}"),
            format!(
                "the screen hangs on: {}",
                crate::screen::card_of_the_screen(window_handle)
                    .unwrap_or_else(|| "not known".to_string())
            ),
        ]
    }

    /// The next picture of the page, if the engine has drawn something new since the last call.
    pub fn take_frame(&self) -> Option<Frame> {
        self.follow_window_adapter();
        // The window lost the shared picture: it gets one by a copy, though nothing is new.
        #[cfg(windows)]
        if self
            .shared
            .as_ref()
            .is_some_and(|shared| shared.picture.take_wants_copy())
        {
            self.view().shared.frame_ready.set(true);
        }
        if !self.view().shared.frame_ready.get() {
            return None;
        }
        // A hidden or minimised window draws nothing. The clock holds the call back until the
        // window is shown, and the picture is taken then.
        if self.clock.hidden() {
            if !self.held.swap(true, Ordering::SeqCst) {
                let (held, wake) = (self.held.clone(), self.wake.clone());
                self.clock.next_picture(move || {
                    held.store(false, Ordering::SeqCst);
                    wake();
                });
            }
            return None;
        }
        self.view().shared.frame_ready.set(false);

        let after_the_clock = self.clock.since_last();
        let started = Instant::now();
        if let Err(error) = self.context.make_current() {
            note!("preck-shell: the rendering context is not usable: {error:?}");
            return None;
        }
        self.view().webview.paint();
        let painted = Instant::now();

        let size = self.context.size();
        let area =
            DeviceIntRect::from_size(DeviceIntSize::new(size.width as i32, size.height as i32));
        let image = if self.share() {
            None
        } else {
            Some(self.context.read_to_image(area))
        };
        // Servo wants the buffers swapped after every frame it draws.
        self.context.present();
        let (width, height, rgba) = match image {
            Some(image) => {
                let image = image?;
                (image.width(), image.height(), Some(image.into_raw()))
            },
            None => (size.width, size.height, None),
        };
        let read = Instant::now();
        self.frames_taken
            .set(self.frames_taken.get().saturating_add(1));
        self.lose_or_find_pages_card();
        crate::pace::page_picture_taken();

        Some(Frame {
            width,
            height,
            rgba,
            timing: FrameTiming {
                paint: painted - started,
                read_back: read - painted,
            },
            after_the_clock,
        })
    }
}

/// What the engine asked of the window and the window has not yet answered. The page is not
/// stopped meanwhile (rule PQ5). The window and its page test use the same code, so that what the
/// test shows is what the window does.
#[derive(Default)]
pub struct Held {
    asks: Vec<(Kind, PermissionAsk)>,
}

impl Held {
    /// A page asked: the rules say what happens to it. A request that has a question, or waits
    /// behind one, is held until the question is answered; every other is answered at once. One
    /// that is refused quietly is not remembered by the page's document (`PermissionAsk::not_now`),
    /// so that the page may ask again.
    pub fn ask(&mut self, permissions: &mut Permissions, ask: PermissionAsk) -> Outcome {
        // The question names the page on screen (rule PQ7), and an allowance is the page's.
        // * A request of the page itself from a document that is not the one on screen, one that
        //   a new page has replaced, is not the page's to ask: it must not be put to the person
        //   under the name of the page that came after it.
        // * A frame of the page's own origin asks in the page's name. A frame of another host may
        //   ask only if the page passed the kind on to it, and the engine does not say whether it
        //   did: it does not build the permissions policy, and lets every document use every
        //   feature (`Document::allowed_to_use_feature`). Such a frame is refused, so that the
        //   person is never asked in the page's name for what a stranger's frame wants.
        if let Some(host) = permissions.page_host().filter(|host| !host.is_empty()) &&
            named_host(ask.origin()) != host
        {
            return if ask.is_frame() {
                ask.deny();
                Outcome::FrameOfAnotherHost
            } else {
                ask.not_now();
                Outcome::NotThePage
            };
        }
        let route = ask.route();
        let outcome = match (ask.feature(), route) {
            (Some(feature), _) => permissions.request(feature),
            // The engine refused it for want of an act of the user: the rules are told so,
            // whatever click the window saw.
            (None, Route::Ask(Kind::Clipboard)) if matches!(ask.reply, Reply::Refused) => {
                permissions.refused_read()
            },
            (None, Route::Ask(kind)) => permissions.request_kind(kind),
            (None, _) => Outcome::NotOffered,
        };
        let Route::Ask(kind) = route else {
            if outcome.is_allowed() {
                ask.allow();
            } else {
                ask.deny();
            }
            return outcome;
        };
        match outcome {
            Outcome::Allowed => {
                permissions.used(&[kind]);
                ask.allow();
            },
            Outcome::Question(_) | Outcome::Joins | Outcome::Waits => {
                self.asks.push((kind, ask));
            },
            // Refused for good, because of what the person or the setting said, or what the page
            // is: the page's document remembers it.
            Outcome::Blocked { .. } |
            Outcome::NotOffered |
            Outcome::SettingBlocks |
            Outcome::NotSecure |
            Outcome::NotASite => ask.deny(),
            // Refused this once: nothing is remembered.
            _ => ask.not_now(),
        }
        outcome
    }

    /// A question was answered or closed: what the page asked for it is given or refused. `answer`
    /// is the button that was pressed, or none if the question closed without one (Escape, a
    /// click elsewhere): that refuses the request and is not remembered, by the page either
    /// (rule PA7).
    pub fn answered(
        &mut self,
        permissions: &mut Permissions,
        closed: &Closed,
        answer: Option<Answer>,
    ) {
        for (kind, ask) in std::mem::take(&mut self.asks) {
            if !closed.kinds.contains(&kind) {
                self.asks.push((kind, ask));
            } else {
                match answer {
                    Some(answer) if answer.allows() => ask.allow(),
                    Some(_) => ask.deny(),
                    None => ask.not_now(),
                }
            }
        }
        if answer.is_some_and(Answer::allows) {
            permissions.used(&closed.kinds);
        }
    }

    /// The document went: what it asked is refused, and nothing is remembered.
    pub fn refuse_all(&mut self) {
        for (_, ask) in std::mem::take(&mut self.asks) {
            ask.not_now();
        }
    }

    /// One round of the window's work for permissions, in the order the rules need: the page
    /// that is on screen (`address` is `None` unless it is a page of the web that the engine
    /// drew), whether a new document began, and then what pages asked.
    pub fn step(
        &mut self,
        permissions: &mut Permissions,
        address: Option<&str>,
        new_document: bool,
        asks: Vec<PermissionAsk>,
    ) -> Step {
        self.step_in(permissions, address, new_document, asks, address.is_some())
    }

    /// The same, saying whether the tab is in front of the window (rule PG4), which it is not
    /// only while the window shows a page of its own in the place of the engine's page, or
    /// another tab is in front.
    pub fn step_in(
        &mut self,
        permissions: &mut Permissions,
        address: Option<&str>,
        new_document: bool,
        asks: Vec<PermissionAsk>,
        front: bool,
    ) -> Step {
        let mut replaced = permissions.show(address);
        if new_document {
            let closed = permissions.document_replaced();
            replaced = Some(closed.or(replaced.flatten()));
        }
        permissions.set_front(front);
        if replaced.is_some() {
            self.refuse_all();
        }
        let outcomes = asks
            .into_iter()
            .map(|ask| self.ask(permissions, ask))
            .collect();
        Step {
            replaced: replaced.map(|closed| closed.is_some()),
            outcomes,
        }
    }

    /// How many requests are held.
    pub fn len(&self) -> usize {
        self.asks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.asks.is_empty()
    }
}

/// What one round of [`Held::step`] came to.
pub struct Step {
    /// The document was replaced: whether a question was open and went with it (rule PQ9).
    pub replaced: Option<bool>,
    /// What happened to each request of the round, in order.
    pub outcomes: Vec<Outcome>,
}

/// The style of the pages' scroll bars for what the system says.
fn scroll_bar_style(contrast: Option<SystemColours>, always_shown: bool) -> ScrollBarStyle {
    ScrollBarStyle {
        wide: always_shown,
        contrast: contrast.map(|theme| ScrollBarColours {
            thumb: theme[SystemColour::WindowText as usize],
            track: theme[SystemColour::Window as usize],
        }),
    }
}

#[cfg(test)]
mod scroll_bar_style_tests {
    #[test]
    fn the_scroll_bar_has_the_text_and_window_colours_of_a_contrast_theme() {
        let theme = [[0, 0, 0], [1, 1, 1], [2, 2, 2], [3, 3, 3], [4, 4, 4]];
        let style = super::scroll_bar_style(Some(theme), false);
        let colours = style.contrast.unwrap();
        assert_eq!((colours.thumb, colours.track), ([1, 1, 1], [0, 0, 0]));
        assert!(!style.wide);
        let style = super::scroll_bar_style(None, true);
        assert!(style.wide && style.contrast.is_none());
    }
}

#[cfg(test)]
mod webassembly_tests {
    use super::webassembly_on_boa;

    #[test]
    fn a_release_has_it_only_with_content_processes_under_the_lockdown() {
        for (content_processes, lockdown) in
            [(false, false), (false, true), (true, false), (true, true)]
        {
            assert_eq!(
                webassembly_on_boa(true, content_processes, lockdown),
                content_processes && lockdown
            );
            assert!(webassembly_on_boa(false, content_processes, lockdown));
        }
    }
}

#[cfg(test)]
mod wheel_tests {
    use super::PageWheel;

    #[test]
    fn only_a_step_of_a_mouse_wheel_glides() {
        let lines = |x, y| PageWheel::Lines { x, y }.is_a_step();
        assert!(lines(0.0, 1.0));
        assert!(lines(0.0, -3.0));
        assert!(lines(1.0, 0.0));
        assert!(!lines(0.0, 0.25));
        assert!(!lines(0.5, 1.0));
        assert!(!lines(1.0, -1.5));
        assert!(!PageWheel::Pixels { x: 0.0, y: 40.0 }.is_a_step());
    }
}

#[cfg(test)]
mod crash_tests {
    use super::{Crash, PageState};
    use crate::broken::failure::Kind;
    use crate::notice::{self, Which};

    /// The page of ours that the window has for this report.
    fn shown(reason: &str, backtrace: Option<&str>) -> Which {
        let crash = Crash::new(reason.to_owned(), backtrace);
        let page = PageState {
            crashed: Some(crash.reason),
            no_lockdown: crash.no_lockdown,
            no_private_session: crash.no_private_session,
            no_process: crash.no_process,
            ..PageState::default()
        };
        let screen = notice::State::default().screen(&page);
        screen.expect("a page of ours").which
    }

    #[test]
    fn a_refused_private_view_has_a_page_that_says_so_and_no_button() {
        let reason = servo::NO_PRIVATE_SESSION;
        assert_eq!(shown(reason, None), Which::NoPrivateSession);
        // A content process's own panic with these words has the ordinary crash page.
        for backtrace in ["", "at a frame"] {
            assert_eq!(shown(reason, Some(backtrace)), Which::Failure(Kind::Crash));
        }
        let page = PageState {
            crashed: Some(reason.to_owned()),
            no_private_session: true,
            ..PageState::default()
        };
        let screen = notice::State::default()
            .screen(&page)
            .expect("a page of ours");
        assert_eq!(
            screen.title(),
            Some("The private window could not be opened")
        );
        assert!(screen.buttons.is_empty());
    }

    #[test]
    fn only_a_report_without_a_backtrace_can_call_up_the_page_for_no_process() {
        let words = "Could not start a content process (why)";
        assert_eq!(shown(words, None), Which::NoProcess);
        // With no lockdown to be had, the page for that says more.
        let lockdown = format!("{words}: {}", preck_process::NO_PATH_RULE);
        assert_eq!(shown(&lockdown, None), Which::NoLockdown);
        // A content process's own panic, whatever it says, has the ordinary crash page.
        for backtrace in ["", "at a frame"] {
            assert_eq!(shown(words, Some(backtrace)), Which::Failure(Kind::Crash));
        }
    }

    #[test]
    fn only_a_report_without_a_backtrace_can_call_up_the_page_for_no_lockdown() {
        let ours = preck_process::NO_PATH_RULE;
        let words = format!("No process: {ours}: why");
        assert_eq!(shown(&words, None), Which::NoLockdown);
        assert_eq!(shown("another", None), Which::Failure(Kind::Crash));
        // A content process's own panic, whatever it says, has the ordinary crash page.
        for reason in [ours, words.as_str()] {
            for backtrace in ["", "at a frame"] {
                assert_eq!(
                    shown(reason, Some(backtrace)),
                    Which::Failure(Kind::Crash),
                    "{reason:?} {backtrace:?}"
                );
            }
        }
    }
}

#[cfg(test)]
mod another_site_tests {
    use servo::{ServoUrl, WebResourceRequest};

    use super::goes_to_another_site;

    fn request(address: &str) -> WebResourceRequest {
        WebResourceRequest {
            webview_id: None,
            pipeline_id: None,
            method: Default::default(),
            headers: Default::default(),
            url: ServoUrl::parse(address).expect("an address"),
            destination: serde_json::from_str("\"Image\"").expect("a destination"),
            referrer_url: None,
            is_for_main_frame: false,
            is_redirect: false,
            is_reading_ahead: false,
            is_background_refresh: false,
            is_own_download: false,
            keeps_connection_open: false,
            redirect_url: None,
            is_already_refused: false,
            page_url: Some(ServoUrl::parse("https://shop.example/").expect("an address")),
        }
    }

    #[test]
    fn what_is_sent_to_another_site_is_judged_by_the_address_it_goes_to() {
        let mut other = request("https://pay.example/");
        assert!(goes_to_another_site(&other, None));
        other.page_url = None;
        assert!(goes_to_another_site(&other, Some("https://shop.example/")));
        assert!(!goes_to_another_site(&other, None));

        // A page that the first process does not know is not a site of its own.
        let mut own = request("https://shop.example/picture");
        own.page_url =
            Some(ServoUrl::parse(preck_blocker::request::UNKNOWN_PAGE).expect("an address"));
        assert!(!goes_to_another_site(&own, Some("https://shop.example/")));
        assert!(!goes_to_another_site(&own, None));

        // Redirected to a sign-in on another site, and back again.
        let mut redirected = request("https://shop.example/account");
        assert!(!goes_to_another_site(&redirected, None));
        redirected.is_redirect = true;
        redirected.redirect_url = Some(ServoUrl::parse("https://login.example/").unwrap());
        assert!(goes_to_another_site(&redirected, None));
        redirected.url = ServoUrl::parse("https://login.example/").unwrap();
        redirected.redirect_url = Some(ServoUrl::parse("https://shop.example/done").unwrap());
        assert!(!goes_to_another_site(&redirected, None));
    }

    #[test]
    fn nothing_is_refused_to_the_page_itself_a_refused_request_or_a_download() {
        for change in [
            |request: &mut WebResourceRequest| request.is_for_main_frame = true,
            |request: &mut WebResourceRequest| request.is_already_refused = true,
            |request: &mut WebResourceRequest| request.is_own_download = true,
        ] {
            let mut other = request("https://pay.example/");
            change(&mut other);
            assert!(!goes_to_another_site(&other, None));
        }
    }
}

#[cfg(test)]
mod icon_tests {
    use super::*;

    #[test]
    fn an_icon_stands_only_on_the_site_that_it_was_given_for() {
        let url = |address: &str| Url::parse(address).expect("an address");
        let icon = SiteIcon::new(1, 1, &[1, 2, 3, 4]).expect("an icon");
        let site = site_of(&url("https://example.org/one")).expect("a site");
        let kept = (icon.clone(), site);
        let on = |address: &str| icon_on(Some(&kept), Some(&url(address)));
        assert_eq!(on("https://example.org:443/two"), Some(icon));
        for other in [
            "http://example.org/one",
            "https://example.com/one",
            "https://example.org:8443/one",
        ] {
            assert_eq!(on(other), None, "{other}");
        }
        assert_eq!(icon_on(Some(&kept), None), None);
    }

    #[test]
    fn an_icon_is_of_the_site_of_its_document_and_not_of_the_address_said_last() {
        let url = |address: &str| Url::parse(address).expect("an address");
        let icon = SiteIcon::new(1, 1, &[1, 2, 3, 4]).expect("an icon");
        let shared = Shared::default();
        let shown = |address: &str| icon_on(shared.icon.borrow().as_ref(), Some(&url(address)));

        // The icon of a page of another site is here before that page's address is.
        *shared.url.borrow_mut() = Some(url("https://example.org/one"));
        shared.keep_icon(Some((icon.clone(), url("https://example.com/"))));
        assert_eq!(shown("https://example.org/one"), None);
        assert_eq!(shown("https://example.com/"), Some(icon));
    }
}
