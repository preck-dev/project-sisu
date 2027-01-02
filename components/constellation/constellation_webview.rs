/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use embedder_traits::user_contents::UserContentManagerId;
use embedder_traits::{
    InputEvent, InputEventId, LoadStatus, MouseButtonAction, MouseLeftViewportEvent, Theme,
    TouchEventType, ViewportDetails,
};
use euclid::Size2D;
use keyboard_types::{Key, KeyState, NamedKey};
use log::{debug, warn};
use paint_api::{PaintMessage, PaintProxy};
use rustc_hash::{FxHashMap, FxHashSet};
use script_traits::{ConstellationInputEvent, MouseButtons, ScriptThreadMessage, WebViewState};
use servo_base::Epoch;
use servo_base::id::{BrowsingContextId, HistoryStateId, PipelineId, WebViewId};
use servo_constellation_traits::{
    HistoryTraversalSource, LoadData, ScreenshotReadinessResponse, SessionHistoryTraversalRequest,
};
use servo_url::{ImmutableOrigin, ServoUrl};

use crate::browsingcontext::{
    BrowsingContext, FullyActiveBrowsingContextsIterator, NewBrowsingContextInfo,
};
use crate::constellation::{BrowsingContextGroup, is_in_shown_page, is_shown};
use crate::event_loop::EventLoop;
use crate::kept_entry_scrolls::KeptEntryScrolls;
use crate::kept_history_states::KeptHistoryStates;
use crate::pipeline::Pipeline;
use crate::screenshot_readiness_request::{ScreenshotReadinessRequest, ScreenshotRequestState};
use crate::session_history::{
    JointSessionHistory, LoadAskedBy, NeedsToReload, SessionHistoryChange, SessionHistoryDiff,
};

/// The next share of the WebAssembly compilers. 0 is the first process.
static NEXT_COMPILE_SHARE: AtomicU64 = AtomicU64::new(1);

/// <https://html.spec.whatwg.org/multipage/#activation-triggering-input-event>
fn is_activating(event: &InputEvent) -> bool {
    match event {
        InputEvent::MouseButton(button) => matches!(button.action, MouseButtonAction::Down),
        InputEvent::Touch(touch) => matches!(touch.event_type, TouchEventType::Up),
        InputEvent::Keyboard(keyboard) => {
            keyboard.event.state == KeyState::Down &&
                // A key that is held down is one act.
                !keyboard.event.repeat &&
                !matches!(
                    keyboard.event.key,
                    Key::Named(
                        NamedKey::Escape |
                            NamedKey::Alt |
                            NamedKey::AltGraph |
                            NamedKey::Control |
                            NamedKey::Meta |
                            NamedKey::Shift
                    )
                )
        },
        _ => false,
    }
}

/// A press of a mouse button that stands, and the page that it was made on (issue #2688).
#[derive(Clone, Copy)]
pub(crate) struct HeldPress {
    pub(crate) pipeline_id: PipelineId,
    pub(crate) buttons: MouseButtons,
}

/// Whether `event` may be sent to `target`. While a button is held, moves and buttons are for
/// the page of the press, as long as that page is shown. Which page that is, the first process
/// records from the press itself; no content process can say it.
fn allowed_by_held_press(
    held: &mut Option<HeldPress>,
    event: &InputEvent,
    target: PipelineId,
    is_shown: impl FnOnce(PipelineId) -> bool,
) -> bool {
    let button = match event {
        InputEvent::MouseMove(event) if !event.is_compatibility_event_for_touch => None,
        InputEvent::MouseButton(event) => {
            Some((MouseButtons::try_from(event.button).ok(), event.action))
        },
        _ => return true,
    };
    if held.is_some_and(|press| !is_shown(press.pipeline_id)) {
        *held = None;
    }
    let allowed = held.is_none_or(|press| press.pipeline_id == target);
    let Some((Some(button), action)) = button else {
        return allowed;
    };
    match action {
        MouseButtonAction::Down => match held {
            // A button cannot be pressed twice: its release was lost, and the press with it.
            Some(press) if !press.buttons.contains(button) => {
                if allowed {
                    press.buttons |= button;
                }
                allowed
            },
            _ => {
                *held = Some(HeldPress {
                    pipeline_id: target,
                    buttons: button,
                });
                true
            },
        },
        MouseButtonAction::Up => {
            if let Some(press) = held {
                press.buttons &= !button;
                if press.buttons.is_empty() {
                    *held = None;
                }
            }
            allowed
        },
    }
}

/// The `Constellation`'s view of a `WebView` in the embedding layer. This tracks all of the
/// `Constellation` state for this `WebView`.
pub(crate) struct ConstellationWebView {
    /// The [`WebViewId`] of this [`ConstellationWebView`].
    webview_id: WebViewId,

    /// Whether this is a private web view. The last one to close ends the private session.
    pub is_private: bool,

    /// Whose turn the WebAssembly compiles of its pages are (issue #2070): its own for a
    /// window that the person opened, and its opener's for one that a page opened.
    pub compile_share: u64,

    /// A page opened this window: its compile share is its opener's.
    pub opened_by_page: bool,

    /// Set for a window that a page opened with `noopener`.
    pub opened_with_noopener: Option<OpenedWithNoopener>,

    /// The last load status sent to the embedder. This is initialized to `LoadStatus::Started` to
    /// match the embedder.
    load_status: LoadStatus,

    /// The [`PipelineId`] of the currently active pipeline at the top level of this WebView.
    pub active_top_level_pipeline_id: Option<PipelineId>,

    /// A counter for changes to [`Self::active_top_level_pipeline_id`].
    pub active_top_level_pipeline_epoch: Epoch,

    /// When a navigation is performed, we do not immediately update
    /// the session history, instead we ask the event loop to begin loading
    /// the new document, and do not update the browsing context until the
    /// document is active. Between starting the load and it activating,
    /// we store a `SessionHistoryChange` object for the navigation in progress.
    pub pending_changes: Vec<SessionHistoryChange>,

    /// The address of the pending top-level page that the embedder was last told of.
    pub reported_pending_load: Option<ServoUrl>,

    /// The [`BrowsingContextGroup`] associated with this [`ConstellationWebView`]. Every
    /// `WebView` has a single [`BrowsingContextGroup`], but that group may be shared amongst
    /// multiple `WebView`s in the case of `window.open()`.
    browsing_context_group: Rc<RefCell<BrowsingContextGroup>>,

    /// The currently focused browsing context in this webview for key events.
    /// The focused pipeline is the current entry of the focused browsing
    /// context.
    pub focused_browsing_context_id: BrowsingContextId,

    /// The [`BrowsingContextId`] of the currently hovered browsing context, to use for
    /// knowing which frame is currently receiving cursor events.
    pub hovered_browsing_context_id: Option<BrowsingContextId>,

    /// The mouse buttons that are held, and the page that the press was made on.
    held_press: Option<HeldPress>,

    /// The page that the user's last activating input was sent to: a press of a button, the end
    /// of a touch or a key press. Kept here, so that which pages a click reaches is not for a
    /// page's process to say.
    /// Which input that was is kept with it, so that an embedder can tell it from a later one.
    pub last_activation: Option<(PipelineId, InputEventId)>,

    /// The joint session history for this webview.
    pub session_history: JointSessionHistory,

    /// <https://html.spec.whatwg.org/multipage/#tn-session-history-traversal-queue>
    ///
    /// A queue of traversals that should be applied sequentially. The next item from
    /// the queue is applied once [`Self::ongoing_history_traversal_request`] has finished.
    pub session_history_traversal_request_queue: VecDeque<SessionHistoryTraversalRequest>,

    /// A frame that got a new address while history loaded it again, with traversals queued
    /// behind that one. They are applied when the new page of the frame has arrived, or will not.
    pub traversals_wait_for_frame: Option<BrowsingContextId>,

    /// Pages of the tab that were shown when the history, waiting before them for the page of
    /// another one, took an entry of one of their frames. Their frames are not where the
    /// history is, and are put there when the history comes to the page again.
    pub frames_left_ahead: FxHashSet<PipelineId>,
    /// The `about:blank` that the embedder began the tab with: the first address that the
    /// person gives the tab takes its place (issue #1170). A window that a page opened has none.
    pub first_blank: Option<PipelineId>,
    /// A page other than the one shown may have sent its title or icon after that one did
    /// (issues #2308 and #2316).
    pub title_in_doubt: bool,
    /// Where each page at the top of the tab was scrolled to when it was last left, for a page
    /// that history has to load again.
    pub left_scroll_positions: FxHashMap<PipelineId, (f32, f32)>,
    /// The pages that were left before they were put back where the one before them was.
    pub unrestored_scroll: FxHashSet<PipelineId>,

    /// The scroll places and modes of the entries within the pages of this web view.
    pub(crate) kept_entry_scrolls: KeptEntryScrolls,

    /// Documents that added an entry while the history was waiting before them. The history
    /// holds them at the state they had before; they are told when it comes to them again.
    pub not_put_back: FxHashSet<PipelineId>,

    /// What a page that history loads again is sent of the history states.
    pub kept_history_states: KeptHistoryStates,

    /// The currently running session history traversal. This will be completed once all
    /// `Pipeline`s in a traversal become active or their load fails for some other reason.
    pub ongoing_history_traversal_request: Option<OngoingHistoryTraversalRequest>,

    /// Pending viewport changes for browsing contexts that are not
    /// yet known to the constellation.
    pending_viewport_details: HashMap<BrowsingContextId, ViewportDetails>,

    /// The [`UserContentManagerId`] for all pipelines in this `WebView`. This is `Some`
    /// if the embedder has set a `UserContentManager` using the WebViewBuilder API and
    /// it is `None` otherwise.
    pub user_content_manager_id: Option<UserContentManagerId>,

    /// The [`Theme`] that this [`ConstellationWebView`] uses. This is communicated to all
    /// `ScriptThread`s so that they know how to render the contents of a particular `WebView.
    theme: Theme,

    /// Whether or not this entire [`ConstellationWebView`] is hidden. `WebView`s that
    /// are hidden will be throttled.
    hidden: bool,

    /// Whether or not this [`ConstellationWebView`] has system focus. This is
    /// a distinct piece of state from [`Self::focused_browsing_context_id`] which
    /// tracks the frame with focus regardless of system focus state.
    has_system_focus: bool,

    /// Whether accessibility is active for this webview.
    ///
    /// Set by [`crate::Constellation::set_accessibility_active()`], and forwarded to the
    /// webview’s *active* pipelines (of those that represent documents) at any given moment
    /// via [`ScriptThreadMessage::SetAccessibilityActive`] in `set_accessibility_active()`
    /// and [`crate::Constellation::set_frame_tree_for_webview()`].
    pub accessibility_active: bool,

    /// Pending screenshot readiness requests. These are collected until the screenshot is
    /// ready to take place, at which point the Constellation informs the renderer that it
    /// can start the process of taking the screenshot.
    screenshot_readiness_requests: Vec<ScreenshotReadinessRequest>,

    /// The page that was last lost to a crash, with what loads it again. The top-level browsing
    /// context goes on naming it, although it is gone from the constellation's pipelines, until
    /// the crash page or another page takes its place.
    pub lost_page: Option<LostPage>,

    /// The crash page that is on its way for a load of the tab's page whose process is gone,
    /// with the reason and backtrace that the embedder is told when it is there.
    pub crash_to_report: Option<(PipelineId, String, Option<String>)>,

    /// What the tab was to be made with, when the load of its first page was given up (an answer
    /// of 204 or 205, or a download), so that there is no browsing context and nothing pending.
    /// The next address that the person asks for makes the page with it (issue #1508).
    pub first_page_given_up: Option<(NewBrowsingContextInfo, ViewportDetails)>,
}

/// What the pages of a window that was opened with `noopener` cannot get from an opener.
pub(crate) struct OpenedWithNoopener {
    /// The blank page that the window began with, in its opener's event loop.
    pub blank: PipelineId,
    /// That event loop, which is not one of the window's group and keeps a `WindowProxy` for
    /// the window until it is told that the window is closed.
    pub blank_event_loop: Weak<EventLoop>,
    /// The name that the window was opened under. The page that takes the blank one's place is
    /// in another event loop, which has to be told.
    pub name: Option<String>,
}

/// A page of a web view that a crash took.
pub(crate) struct LostPage {
    /// Its pipeline, which is gone.
    pub pipeline_id: PipelineId,
    /// What had opened it, which an address of the same site keeps.
    pub opener: Option<BrowsingContextId>,
    /// What loads it again.
    pub load_data: LoadData,
    /// What stands for it in the history entry that is shown. If the page had added entries of
    /// its own, this is not under `pipeline_id`, which the first of them kept.
    pub entry: NeedsToReload,
    /// The history state of the entry shown, and the origin of the document that stored it.
    pub history_state: Option<(HistoryStateId, ImmutableOrigin)>,
}

/// Whose tab a worker manager's compiles count for, from weakest to strongest.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
pub(crate) enum ManagerClaim {
    /// The tab that the manager was started for, whatever its site.
    Starter,
    /// A tab of the manager's own site that a page opened.
    OpenedTabOfItsSite,
    /// A tab of the manager's own site that the person opened.
    PersonsTabOfItsSite,
}

/// Whose turn the WebAssembly compiles of a shared or service worker manager are (issue #2070).
/// The manager serves every tab of its origin, and the page of another site that started it must
/// not hold up the compiles of its own site's tab, so it moves to the share of such a tab.
pub(crate) struct ManagerShare {
    /// Read by the manager's gate at each compile.
    pub share: Arc<AtomicU64>,
    claim: ManagerClaim,
    /// The tab whose claim it is. None while the share is the starter's.
    holder: Option<WebViewId>,
}

impl ManagerShare {
    pub(crate) fn new(starter: u64) -> Self {
        Self {
            share: Arc::new(AtomicU64::new(starter)),
            claim: ManagerClaim::Starter,
            holder: None,
        }
    }

    pub(crate) fn holder(&self) -> Option<WebViewId> {
        self.holder
    }

    /// While the holder's page is of the manager's site, only a stronger claim moves the share: a
    /// window that another page opened on the site cannot take it from the person's tab. A holder
    /// that has left, to another site or by being closed, also gives way to a claim as strong as
    /// its own, never to a weaker one.
    pub(crate) fn claim(
        &mut self,
        claim: ManagerClaim,
        tab: WebViewId,
        share: u64,
        holder_left: bool,
    ) {
        if claim > self.claim || (holder_left && claim >= self.claim) {
            self.claim = claim;
            self.holder = Some(tab);
            self.share.store(share, Ordering::Relaxed);
        }
    }
}

impl ConstellationWebView {
    pub(crate) fn new(
        webview_id: WebViewId,
        browsing_context_group: Rc<RefCell<BrowsingContextGroup>>,
        focused_browsing_context_id: BrowsingContextId,
        user_content_manager_id: Option<UserContentManagerId>,
        is_private: bool,
    ) -> Self {
        Self {
            webview_id,
            is_private,
            compile_share: NEXT_COMPILE_SHARE.fetch_add(1, Ordering::Relaxed),
            opened_by_page: false,
            opened_with_noopener: None,
            load_status: LoadStatus::Started,
            user_content_manager_id,
            active_top_level_pipeline_id: None,
            active_top_level_pipeline_epoch: Epoch::default(),
            pending_changes: Default::default(),
            reported_pending_load: None,
            browsing_context_group,
            focused_browsing_context_id,
            hovered_browsing_context_id: None,
            held_press: None,
            last_activation: None,
            session_history: JointSessionHistory::new(),
            session_history_traversal_request_queue: Default::default(),
            ongoing_history_traversal_request: None,
            traversals_wait_for_frame: None,
            frames_left_ahead: Default::default(),
            first_blank: None,
            title_in_doubt: false,
            left_scroll_positions: Default::default(),
            unrestored_scroll: Default::default(),
            kept_entry_scrolls: Default::default(),
            not_put_back: Default::default(),
            kept_history_states: Default::default(),
            pending_viewport_details: Default::default(),
            theme: Theme::Light,
            hidden: false,
            has_system_focus: true,
            accessibility_active: false,
            lost_page: None,
            crash_to_report: None,
            first_page_given_up: None,
            screenshot_readiness_requests: Default::default(),
        }
    }

    pub(crate) fn browsing_context_group(&self) -> Rc<RefCell<BrowsingContextGroup>> {
        self.browsing_context_group.clone()
    }

    /// Move the tab to another browsing context group, and return the one that it was in.
    pub(crate) fn set_browsing_context_group(
        &mut self,
        group: Rc<RefCell<BrowsingContextGroup>>,
    ) -> Rc<RefCell<BrowsingContextGroup>> {
        std::mem::replace(&mut self.browsing_context_group, group)
    }

    /// Set the [`Theme`] on this [`ConstellationWebView`] returning true if the theme changed.
    pub(crate) fn set_theme(&mut self, new_theme: Theme) -> bool {
        let old_theme = std::mem::replace(&mut self.theme, new_theme);
        old_theme != self.theme
    }

    /// Get the [`Theme`] of this [`ConstellationWebView`].
    pub(crate) fn theme(&self) -> Theme {
        self.theme
    }

    /// Whether or not the [`ConstellationWebView`] is hidden.
    pub(crate) fn hidden(&self) -> bool {
        self.hidden
    }

    /// Create a [`WebViewState`] for this [`ConstellationWebView`] to pass during pipeline
    /// creation.
    pub(crate) fn state(&self) -> WebViewState {
        WebViewState {
            id: self.webview_id,
            theme: Cell::new(self.theme),
            has_system_focus: Cell::new(self.has_system_focus),
            closable_by_script: self.opened_with_noopener.is_some(),
        }
    }

    pub(crate) fn load_status(&self) -> LoadStatus {
        self.load_status
    }

    pub(crate) fn set_load_status(&mut self, load_status: LoadStatus) {
        self.load_status = load_status;
    }

    /// Set whether or not this [`ConstellationWebView`] is hidden, returning true if the
    /// value changed.
    pub(crate) fn set_hidden(&mut self, hidden: bool) -> bool {
        let old_hidden = std::mem::replace(&mut self.hidden, hidden);
        old_hidden != self.hidden
    }

    /// End the record of the press that stands, if one does: its release will not come.
    pub(crate) fn take_held_press(&mut self) -> Option<HeldPress> {
        self.held_press.take()
    }

    /// Whether or not this [`ConstellationWebView`] has system focus.
    pub(crate) fn has_system_focus(&self) -> bool {
        self.has_system_focus
    }

    /// Set whether or not this [`ConstellationWebView`] has system focus, returning true
    /// if the value changed.
    pub(crate) fn set_has_system_focus(&mut self, has_system_focus: bool) -> bool {
        let old_has_system_focus = std::mem::replace(&mut self.has_system_focus, has_system_focus);
        old_has_system_focus != self.has_system_focus
    }

    fn target_pipeline_id_for_input_event(
        &self,
        event: &ConstellationInputEvent,
        browsing_contexts: &FxHashMap<BrowsingContextId, BrowsingContext>,
    ) -> Option<PipelineId> {
        if let Some(hit_test_result) = &event.hit_test_result {
            return Some(hit_test_result.pipeline_id);
        }

        // If there's no hit test, send the event to either the hovered or focused browsing context,
        // depending on the event type.
        let browsing_context_id = if matches!(event.event.event, InputEvent::MouseLeftViewport(_)) {
            self.hovered_browsing_context_id
                .unwrap_or(self.focused_browsing_context_id)
        } else {
            self.focused_browsing_context_id
        };

        Some(browsing_contexts.get(&browsing_context_id)?.pipeline_id)
    }

    /// Forward the [`InputEvent`] to this [`ConstellationWebView`]. Returns false if
    /// the event could not be forwarded or true otherwise.
    pub(crate) fn forward_input_event(
        &mut self,
        event: ConstellationInputEvent,
        pipelines: &FxHashMap<PipelineId, Pipeline>,
        browsing_contexts: &FxHashMap<BrowsingContextId, BrowsingContext>,
    ) -> bool {
        let Some(pipeline_id) = self.target_pipeline_id_for_input_event(&event, browsing_contexts)
        else {
            warn!("Unknown pipeline for input event. Ignoring.");
            return false;
        };
        let Some(pipeline) = pipelines.get(&pipeline_id) else {
            warn!("Unknown pipeline id {pipeline_id:?} for input event. Ignoring.");
            return false;
        };
        // Whatever page painting names, the input stays in the web view that it happened in.
        if pipeline.webview_id != self.webview_id {
            warn!("Input event for {pipeline_id:?}, a page of another web view. Ignoring.");
            return false;
        }
        // A frame goes on showing its document when a page around it has gone: look at all.
        let is_on_screen = |pipeline_id| {
            is_shown(pipelines, browsing_contexts, pipeline_id) &&
                pipelines.get(&pipeline_id).is_some_and(|pipeline| {
                    is_in_shown_page(pipelines, browsing_contexts, pipeline.browsing_context_id)
                })
        };
        if !allowed_by_held_press(
            &mut self.held_press,
            &event.event.event,
            pipeline_id,
            is_on_screen,
        ) {
            warn!("Input event for {pipeline_id:?} while another page has the press. Ignoring.");
            return false;
        }

        let mut update_hovered_browsing_context =
            |newly_hovered_browsing_context_id, focus_moving_to_another_iframe: bool| {
                let old_hovered_context_id = std::mem::replace(
                    &mut self.hovered_browsing_context_id,
                    newly_hovered_browsing_context_id,
                );
                if old_hovered_context_id == newly_hovered_browsing_context_id {
                    return;
                }
                let Some(old_hovered_context_id) = old_hovered_context_id else {
                    return;
                };
                let Some(pipeline) = browsing_contexts
                    .get(&old_hovered_context_id)
                    .and_then(|browsing_context| pipelines.get(&browsing_context.pipeline_id))
                else {
                    return;
                };

                // Whether the newly hovered frame lies inside the one that was hovered.
                let moving_into_child_frame = std::iter::successors(
                    newly_hovered_browsing_context_id,
                    |browsing_context_id| {
                        let parent = browsing_contexts
                            .get(browsing_context_id)?
                            .parent_pipeline_id?;
                        Some(pipelines.get(&parent)?.browsing_context_id)
                    },
                )
                .skip(1)
                .any(|ancestor_id| ancestor_id == old_hovered_context_id);

                let mut synthetic_mouse_leave_event = event.clone();
                synthetic_mouse_leave_event.event.event =
                    InputEvent::MouseLeftViewport(MouseLeftViewportEvent {
                        focus_moving_to_another_iframe,
                        moving_into_child_frame,
                    });

                let _ = pipeline
                    .event_loop
                    .send(ScriptThreadMessage::SendInputEvent(
                        self.webview_id,
                        pipeline.id,
                        synthetic_mouse_leave_event,
                    ));
            };

        if let InputEvent::MouseLeftViewport(_) = &event.event.event {
            update_hovered_browsing_context(None, false);
            // The pointer has left the documents around the hovered one too: tell each.
            let parent_of = |pipeline_id: &PipelineId| {
                pipelines
                    .get(pipeline_id)
                    .and_then(|pipeline| browsing_contexts.get(&pipeline.browsing_context_id))
                    .and_then(|browsing_context| browsing_context.parent_pipeline_id)
            };
            for parent_id in std::iter::successors(parent_of(&pipeline_id), |id| parent_of(id)) {
                if let Some(parent) = pipelines.get(&parent_id) {
                    let _ = parent.event_loop.send(ScriptThreadMessage::SendInputEvent(
                        self.webview_id,
                        parent_id,
                        event.clone(),
                    ));
                }
            }
            return true;
        }

        if let InputEvent::MouseMove(_) = &event.event.event {
            update_hovered_browsing_context(Some(pipeline.browsing_context_id), true);
        }

        // The first process records what kind of act of the user this is, for this page: it lets
        // the page write to the clipboard for a while, and read it once (docs/design/
        // process-broker.md, checks 5 and 28).
        if is_activating(&event.event.event) {
            self.last_activation = Some((pipeline.id, event.event.id));
        }
        pipeline
            .event_loop
            .note_input_event(pipeline.id, &event.event.event);
        let _ = pipeline
            .event_loop
            .send(ScriptThreadMessage::SendInputEvent(
                self.webview_id,
                pipeline.id,
                event,
            ));
        true
    }

    pub(crate) fn close_browsing_context(&mut self, browsing_context_id: BrowsingContextId) {
        self.take_pending_viewport_details(&browsing_context_id);
        // The entries that go may lie on the way back of a pending traversal.
        for change in &mut self.pending_changes {
            change.history_distance = self
                .session_history
                .distance_without(change.history_distance, browsing_context_id);
        }
        self.session_history
            .remove_entries_for_browsing_context(browsing_context_id);
    }

    /// If there is an ongoing history traversal request that is waiting on documents to
    /// reload, check to see if none of its pipelines are awaiting activation. If that's the
    /// case unset the ongoing request and return it.
    pub(crate) fn maybe_finish_ongoing_session_history_traversal_request(
        &mut self,
    ) -> Option<SessionHistoryTraversalRequest> {
        let ongoing_history_traversal_request = self.ongoing_history_traversal_request.as_mut()?;

        let pipelines_with_pending_changes = self
            .pending_changes
            .iter()
            .map(|change| change.new_pipeline_id)
            .collect::<FxHashSet<_>>();
        ongoing_history_traversal_request
            .pipelines_awaiting_activation
            .retain(|pipeline_id| pipelines_with_pending_changes.contains(pipeline_id));

        if !ongoing_history_traversal_request
            .pipelines_awaiting_activation
            .is_empty()
        {
            return None;
        }
        Some(
            self.ongoing_history_traversal_request
                .take()
                .expect("Guaranteed above")
                .traversal_request,
        )
    }

    /// How many entries the history is before the one of the documents shown, while it loads
    /// the page of the tab again from there.
    fn entries_behind_the_documents_shown(&self) -> Option<usize> {
        let top_level = BrowsingContextId::from(self.webview_id);
        self.pending_changes
            .iter()
            .find(|change| change.browsing_context_id == top_level && change.history_distance < 0)
            .map(|change| change.history_distance.unsigned_abs())
    }

    /// The document of `pipeline_id` replaced the state or the address of the entry it is on.
    pub(crate) fn replace_history_entry(
        &mut self,
        pipeline_id: PipelineId,
        history_state_id: Option<HistoryStateId>,
        url: ServoUrl,
    ) {
        // Only a document that is held was not told that the history went back: its entry is
        // still the one it added. Any other is on the entry that it was last put on.
        let behind = if self.not_put_back.contains(&pipeline_id) {
            self.entries_behind_the_documents_shown().unwrap_or(0)
        } else {
            0
        };
        self.session_history
            .replace_history_state(pipeline_id, history_state_id, url, behind);
    }

    /// True once the new page of the frame that the queued traversals wait for has arrived, or
    /// will not, and they can be applied. The wait is then forgotten.
    pub(crate) fn take_ended_wait_of_traversals(
        &mut self,
        browsing_contexts: &FxHashMap<BrowsingContextId, BrowsingContext>,
    ) -> bool {
        let Some(frame) = self.traversals_wait_for_frame else {
            return false;
        };
        let queued = !self.session_history_traversal_request_queue.is_empty();
        let loading = browsing_contexts.contains_key(&frame) &&
            self.pending_changes
                .iter()
                .any(|change| change.browsing_context_id == frame);
        if queued && loading {
            return false;
        }
        self.traversals_wait_for_frame = None;
        queued && self.ongoing_history_traversal_request.is_none()
    }

    /// Add `diff` to the history: an entry that the documents shown made. Returns the entries
    /// that are gone with it, and whether history is loading the page of the tab again from
    /// before these documents.
    ///
    /// In that case a page cannot cancel the person's way back: the load goes on, the new entry
    /// follows the ones of the documents shown, and the history stays on the entry it goes to.
    /// Otherwise the history is now on the new entry, and no load takes it elsewhere.
    pub(crate) fn add_history_entry(
        &mut self,
        diff: SessionHistoryDiff,
    ) -> (Vec<SessionHistoryDiff>, bool) {
        let behind = self.entries_behind_the_documents_shown();
        let removed = match behind {
            Some(behind) => self.session_history.push_diff_ahead(diff, behind),
            None => self.session_history.push_diff(diff),
        };
        for change in &mut self.pending_changes {
            change.history_distance = match behind {
                Some(_) if change.history_distance != 0 => change.history_distance - 1,
                _ => 0,
            };
        }
        (removed, behind.is_some())
    }

    /// Whether something that the person asked for has not arrived yet: a Back or Forward, or a
    /// load of the tab's page.
    pub(crate) fn person_navigation_is_pending(&self) -> bool {
        let top_level = BrowsingContextId::from(self.webview_id);
        self.ongoing_history_traversal_request
            .iter()
            .map(|ongoing| &ongoing.traversal_request)
            .chain(&self.session_history_traversal_request_queue)
            .any(|request| request.source == HistoryTraversalSource::Embedder) ||
            self.pending_changes.iter().any(|change| {
                change.browsing_context_id == top_level && change.asked_by == LoadAskedBy::Person
            })
    }

    /// Drop the traversals that pages asked for and that have not been applied yet.
    pub(crate) fn drop_history_calls_of_pages(&mut self) {
        self.session_history_traversal_request_queue
            .retain(|request| request.source == HistoryTraversalSource::Embedder);
    }

    /// Whether the history has an entry `delta` away from the one it is on.
    pub(crate) fn history_reaches(&self, delta: isize) -> bool {
        let entries = if delta > 0 {
            &self.session_history.future
        } else {
            &self.session_history.past
        };
        delta.unsigned_abs() <= entries.len()
    }

    pub(crate) fn has_pending_change(&self) -> bool {
        !self.pending_changes.is_empty()
    }

    /// Whether a navigation is in flight in this [`ConstellationWebView`] that will
    /// report its own end: a queued or ongoing history traversal,
    /// or a `top_level_pipeline` has not finished loading,
    /// or a top-level pending change.
    pub(crate) fn is_navigating(&self, top_level_pipeline: Option<&Pipeline>) -> bool {
        let top_level_browsing_context_id = BrowsingContextId::from(self.webview_id);
        !self.session_history_traversal_request_queue.is_empty() ||
            self.ongoing_history_traversal_request.is_some() ||
            top_level_pipeline.is_some_and(|pipeline| !pipeline.load_finished) ||
            self.pending_changes
                .iter()
                .any(|change| change.browsing_context_id == top_level_browsing_context_id)
    }

    pub(crate) fn pipeline_is_pending(&self, pipeline_id: PipelineId) -> bool {
        self.pending_changes
            .iter()
            .any(|pending_change| pending_change.new_pipeline_id == pipeline_id)
    }

    pub(crate) fn pending_change_for_pipeline(
        &self,
        pipeline_id: PipelineId,
    ) -> Option<&SessionHistoryChange> {
        self.pending_changes
            .iter()
            .find(|change| change.new_pipeline_id == pipeline_id)
    }

    /// The pending page `old` is started again as `new` (a redirect to another site, #941): a
    /// traversal that waits for the one waits for the other.
    #[cfg(feature = "multiprocess")]
    pub(crate) fn pending_pipeline_replaced(&mut self, old: PipelineId, new: PipelineId) {
        if let Some(ongoing) = self.ongoing_history_traversal_request.as_mut() &&
            ongoing.pipelines_awaiting_activation.remove(&old)
        {
            ongoing.pipelines_awaiting_activation.insert(new);
        }
    }

    pub(crate) fn add_pending_change(&mut self, change: SessionHistoryChange) {
        debug!(
            "adding pending session history change with {}",
            if change.replace.is_some() {
                "replacement"
            } else {
                "no replacement"
            },
        );
        self.pending_changes.push(change);
    }

    pub(crate) fn remove_pending_change_for_pipeline(
        &mut self,
        pipeline_id: PipelineId,
    ) -> Option<SessionHistoryChange> {
        let pending_index = self
            .pending_changes
            .iter()
            .rposition(|change| change.new_pipeline_id == pipeline_id)?;
        Some(self.pending_changes.swap_remove(pending_index))
    }

    pub(crate) fn remove_pending_changes_for_browsing_context_id(
        &mut self,
        browsing_context_id: BrowsingContextId,
    ) -> Vec<SessionHistoryChange> {
        self.pending_changes
            .extract_if(.., |change| {
                change.browsing_context_id == browsing_context_id
            })
            .collect()
    }

    /// As `remove_pending_changes_for_browsing_context_id`, without the crash page for a page
    /// that is gone.
    pub(crate) fn remove_pending_changes_that_can_end(
        &mut self,
        browsing_context_id: BrowsingContextId,
    ) -> Vec<SessionHistoryChange> {
        self.pending_changes
            .extract_if(.., |change| {
                change.browsing_context_id == browsing_context_id && !change.in_place_of_lost_page
            })
            .collect()
    }

    /// Removes the crash page that is still pending for `browsing_context_id`, if there is one.
    pub(crate) fn remove_pending_crash_pages(
        &mut self,
        browsing_context_id: BrowsingContextId,
    ) -> Vec<SessionHistoryChange> {
        self.pending_changes
            .extract_if(.., |change| {
                change.browsing_context_id == browsing_context_id && change.in_place_of_lost_page
            })
            .collect()
    }

    #[servo_tracing::instrument(skip_all)]
    pub(crate) fn handle_screenshot_readiness_request(
        &mut self,
        browsing_contexts: &FxHashMap<BrowsingContextId, BrowsingContext>,
        pipelines: &FxHashMap<PipelineId, Pipeline>,
    ) {
        self.screenshot_readiness_requests
            .push(ScreenshotReadinessRequest {
                pipeline_states: Default::default(),
                state: Default::default(),
            });
        self.send_screenshot_readiness_requests_to_pipelines(browsing_contexts, pipelines);
    }

    pub(crate) fn send_screenshot_readiness_requests_to_pipelines(
        &mut self,
        browsing_contexts: &FxHashMap<BrowsingContextId, BrowsingContext>,
        pipelines: &FxHashMap<PipelineId, Pipeline>,
    ) {
        // If there are pending loads, wait for those to complete.
        if self.has_pending_change() {
            return;
        }

        for screenshot_request in self.screenshot_readiness_requests.iter_mut() {
            // Ignore this request if it is not pending.
            if screenshot_request.state != ScreenshotRequestState::Pending {
                continue;
            }

            screenshot_request.pipeline_states = FullyActiveBrowsingContextsIterator::new(
                self.webview_id.into(),
                browsing_contexts,
                pipelines,
            )
            .filter_map(|browsing_context| {
                let pipeline_id = browsing_context.pipeline_id;
                let Some(pipeline) = pipelines.get(&pipeline_id) else {
                    // This can happen while Servo is shutting down, so just ignore it for now.
                    return None;
                };
                // If the rectangle for this BrowsingContext is zero, it will never be
                // painted. In this case, don't query screenshot readiness as it won't
                // contribute to the final output image.
                if browsing_context.viewport_details.size == Size2D::zero() {
                    return None;
                }
                let _ = pipeline
                    .event_loop
                    .send(ScriptThreadMessage::RequestScreenshotReadiness(
                        pipeline.webview_id,
                        pipeline_id,
                    ));
                Some((pipeline_id, None))
            })
            .collect();
            screenshot_request.state = ScreenshotRequestState::WaitingOnScript;
        }
    }

    #[servo_tracing::instrument(skip_all)]
    pub(crate) fn handle_screenshot_readiness_response(
        &mut self,
        updated_pipeline_id: PipelineId,
        response: ScreenshotReadinessResponse,
        paint_proxy: &PaintProxy,
    ) {
        if self.screenshot_readiness_requests.is_empty() {
            return;
        }

        self.screenshot_readiness_requests
            .retain_mut(|screenshot_request| {
                if screenshot_request.state != ScreenshotRequestState::WaitingOnScript {
                    return true;
                }

                let mut has_pending_pipeline = false;
                screenshot_request
                    .pipeline_states
                    .retain(|pipeline_id, state| {
                        if *pipeline_id != updated_pipeline_id {
                            has_pending_pipeline |= state.is_none();
                            return true;
                        }
                        match response {
                            ScreenshotReadinessResponse::Ready(epoch) => {
                                *state = Some(epoch);
                                true
                            },
                            ScreenshotReadinessResponse::NoLongerActive => false,
                        }
                    });

                if has_pending_pipeline {
                    return true;
                }

                let pipelines_and_epochs = screenshot_request
                    .pipeline_states
                    .iter()
                    .map(|(pipeline_id, epoch)| {
                        (
                            *pipeline_id,
                            epoch.expect("Should have an epoch when pipeline is ready."),
                        )
                    })
                    .collect();
                paint_proxy.send(PaintMessage::ScreenshotReadinessReponse(
                    self.webview_id,
                    pipelines_and_epochs,
                ));

                false
            });
    }

    pub(crate) fn add_viewport_details(
        &mut self,
        browsing_context_id: BrowsingContextId,
        viewport_details: ViewportDetails,
    ) {
        self.pending_viewport_details
            .insert(browsing_context_id, viewport_details);
    }

    pub(crate) fn take_pending_viewport_details(
        &mut self,
        browsing_context_id: &BrowsingContextId,
    ) -> Option<ViewportDetails> {
        self.pending_viewport_details.remove(browsing_context_id)
    }
}

/// A [`HistoryTraversalRequest`] that is in progress because it is waiting
/// for documents that need reloading.
pub(crate) struct OngoingHistoryTraversalRequest {
    /// The [`HistoryTraversalRequest`] that spawned this series of navigations.
    pub traversal_request: SessionHistoryTraversalRequest,
    /// The ids of all the `Pipeline`s that needed reloading for this traversal.
    /// Multiple pipelines can be traversed if the top-level document contained
    /// `<iframe>`s / browsing contexts. The traversal is only done when all of
    /// the pipelines are ready or have failed to load.
    pub pipelines_awaiting_activation: FxHashSet<PipelineId>,
}

#[cfg(test)]
mod manager_share_tests {
    use std::sync::atomic::Ordering;

    use servo_base::id::{BrowsingContextId, Index, PipelineNamespaceId, WebViewId};

    use super::{ManagerClaim, ManagerShare};

    fn tab(index: u32) -> WebViewId {
        WebViewId::mock_for_testing(BrowsingContextId {
            namespace_id: PipelineNamespaceId(1),
            index: Index::new(index).expect("an index"),
        })
    }

    #[test]
    fn a_holder_that_has_left_gives_way() {
        use ManagerClaim::{OpenedTabOfItsSite as Opened, PersonsTabOfItsSite as Persons};

        let mut share = ManagerShare::new(7);
        let now = |share: &ManagerShare| (share.share.load(Ordering::Relaxed), share.holder());
        share.claim(Persons, tab(1), 1, false);
        assert_eq!(now(&share), (1, Some(tab(1))));
        // While the holder shows the site, neither an equal claim nor a weaker one moves it.
        share.claim(Persons, tab(2), 2, false);
        share.claim(Opened, tab(3), 3, false);
        assert_eq!(now(&share), (1, Some(tab(1))));
        // It has left the site, or is closed.
        share.claim(Persons, tab(2), 2, true);
        assert_eq!(now(&share), (2, Some(tab(2))));
        // A window that a page opened takes nothing from a person's tab, also one that has left.
        share.claim(Opened, tab(3), 3, true);
        assert_eq!(now(&share), (2, Some(tab(2))));

        // A holder that a page opened gives way to another such window once it has left.
        let mut share = ManagerShare::new(7);
        share.claim(Opened, tab(3), 3, false);
        share.claim(Opened, tab(5), 5, false);
        assert_eq!(now(&share), (3, Some(tab(3))));
        share.claim(Opened, tab(5), 5, true);
        assert_eq!(now(&share), (5, Some(tab(5))));
    }
}

#[cfg(all(test, feature = "multiprocess"))]
mod tests {
    use std::time::Duration;

    use content_security_policy::sandboxing_directive::SandboxingFlagSet;
    use embedder_traits::{
        EventLoopWaker, MouseButton, MouseButtonEvent, MouseMoveEvent, PaintHitTestResult,
        TouchAction, WebViewPoint,
    };
    use euclid::Point2D;
    use paint_api::CrossProcessPaintApi;
    use preck_broker::ProcessRecord;
    use servo_base::id::{Index, PipelineNamespaceId, TEST_BROWSING_CONTEXT_ID, TEST_WEBVIEW_ID};
    use servo_constellation_traits::LoadData;
    use servo_url::ServoUrl;
    use webrender_api::ExternalScrollId;

    use super::*;
    use crate::event_loop::tests::event_loop_of;

    struct NoWaker;

    impl EventLoopWaker for NoWaker {
        fn clone_box(&self) -> Box<dyn EventLoopWaker> {
            Box::new(NoWaker)
        }

        fn wake(&self) {}
    }

    /// Issue #1489: the gate of the process adds these to what the process states for a new frame.
    #[test]
    fn the_record_of_a_process_has_the_sandboxing_flags_that_its_page_was_made_with() {
        let record = ProcessRecord::quiet("sandboxed");
        let (event_loop, _script_port, _hang_monitor_port) = event_loop_of(record.clone());
        let paint_proxy = PaintProxy {
            sender: crossbeam_channel::unbounded().0,
            cross_process_paint_api: CrossProcessPaintApi::dummy(),
            event_loop_waker: Box::new(NoWaker),
        };
        let id = PipelineId {
            namespace_id: PipelineNamespaceId(1),
            index: Index::new(1).expect("an index"),
        };
        let url = ServoUrl::parse("about:blank").expect("an address");
        let sandboxing = SandboxingFlagSet::SANDBOXED_ORIGIN_BROWSING_CONTEXT_FLAG;
        let pipeline = Pipeline::new_already_spawned(
            id,
            TEST_BROWSING_CONTEXT_ID,
            TEST_WEBVIEW_ID,
            None,
            Rc::new(event_loop),
            paint_proxy,
            false,
            LoadData::new_for_new_unrelated_webview(url),
            true,
            true,
            None,
            sandboxing,
        );
        assert_eq!(pipeline.sandboxing_flags, sandboxing);
        assert_eq!(record.sandboxing_of(id), sandboxing);
    }

    /// Whatever page painting names.
    #[test]
    fn input_goes_to_a_page_of_the_web_view_that_it_happened_in_and_to_no_other() {
        let (event_loop, script_port, _hang_monitor_port) =
            event_loop_of(ProcessRecord::quiet("input"));
        let event_loop = Rc::new(event_loop);
        let paint_proxy = PaintProxy {
            sender: crossbeam_channel::unbounded().0,
            cross_process_paint_api: CrossProcessPaintApi::dummy(),
            event_loop_waker: Box::new(NoWaker),
        };
        let page_of = |index, webview_id| {
            let id = PipelineId {
                namespace_id: PipelineNamespaceId(1),
                index: Index::new(index).expect("an index"),
            };
            let url = ServoUrl::parse("about:blank").expect("an address");
            let pipeline = Pipeline::new_already_spawned(
                id,
                BrowsingContextId::from(webview_id),
                webview_id,
                None,
                event_loop.clone(),
                paint_proxy.clone(),
                false,
                LoadData::new_for_new_unrelated_webview(url),
                false,
                true,
                None,
                SandboxingFlagSet::empty(),
            );
            (id, pipeline)
        };
        let other_webview = WebViewId::mock_for_testing(BrowsingContextId {
            namespace_id: PipelineNamespaceId(1),
            index: Index::new(1).expect("an index"),
        });
        let (own, own_page) = page_of(1, TEST_WEBVIEW_ID);
        let (other, other_page) = page_of(2, other_webview);
        let pipelines = FxHashMap::from_iter([(own, own_page), (other, other_page)]);
        let mut webview = ConstellationWebView::new(
            TEST_WEBVIEW_ID,
            Default::default(),
            TEST_BROWSING_CONTEXT_ID,
            None,
            false,
        );
        let mut move_over = |pipeline_id: PipelineId| {
            let point = Point2D::new(1.0, 1.0);
            let event = ConstellationInputEvent {
                hit_test_result: Some(PaintHitTestResult {
                    pipeline_id,
                    point_in_viewport: point,
                    external_scroll_id: ExternalScrollId(0, pipeline_id.into()),
                    touch_action: TouchAction::Auto,
                    blocks: Default::default(),
                }),
                pressed_mouse_buttons: Default::default(),
                active_keyboard_modifiers: Default::default(),
                event: InputEvent::MouseMove(MouseMoveEvent::new(WebViewPoint::Page(point))).into(),
            };
            webview.forward_input_event(event, &pipelines, &FxHashMap::default())
        };

        assert!(!move_over(other));
        assert!(move_over(own));
        // Each new page is first told whether its web view is hidden. What the process hears
        // after that is for the page of this web view.
        let message = loop {
            let message = script_port
                .try_recv_timeout(Duration::from_secs(10))
                .ok()
                .expect("the input event");
            if !matches!(message, ScriptThreadMessage::SetWebViewHidden(..)) {
                break message;
            }
        };
        assert!(
            matches!(
                message,
                ScriptThreadMessage::SendInputEvent(to_webview, to, _)
                    if to_webview == TEST_WEBVIEW_ID && to == own
            ),
            "{message:?}"
        );
    }

    /// Moves and buttons go to no other page while a press stands (issue #2688).
    #[test]
    fn test_a_held_press_is_for_its_own_page_only() {
        let page = |index| PipelineId {
            namespace_id: PipelineNamespaceId(1),
            index: Index::new(index).expect("an index"),
        };
        let (own, other) = (page(1), page(2));
        let point = WebViewPoint::Page(Point2D::new(1.0, 1.0));
        let button =
            |action, button| InputEvent::MouseButton(MouseButtonEvent::new(action, button, point));
        let down = |b| button(MouseButtonAction::Down, b);
        let up = |b| button(MouseButtonAction::Up, b);
        let moved = InputEvent::MouseMove(MouseMoveEvent::new(point));
        let mut held = None;
        let mut allowed = |event: &InputEvent, target, shown: bool| {
            allowed_by_held_press(&mut held, event, target, |_| shown)
        };

        // Without a press the pointer goes where it is.
        assert!(allowed(&moved, other, true));
        assert!(allowed(&down(MouseButton::Primary), own, true));
        assert!(allowed(&moved, own, true));
        assert!(!allowed(&moved, other, true));
        // A second button is part of the same press.
        assert!(!allowed(&down(MouseButton::Secondary), other, true));
        assert!(allowed(&down(MouseButton::Secondary), own, true));
        assert!(!allowed(&up(MouseButton::Secondary), other, true));
        assert!(!allowed(&moved, other, true));
        assert!(allowed(&up(MouseButton::Primary), own, true));
        assert!(allowed(&moved, other, true));
        // A press whose release was lost gives way to the next press of that button.
        assert!(allowed(&down(MouseButton::Primary), own, true));
        assert!(allowed(&down(MouseButton::Primary), other, true));
        assert!(!allowed(&moved, own, true));
        // The press goes with its page.
        assert!(allowed(&moved, own, false));
        assert!(allowed(&moved, other, true));
    }
}
