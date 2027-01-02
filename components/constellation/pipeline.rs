/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::rc::Rc;

use content_security_policy::sandboxing_directive::SandboxingFlagSet;
use embedder_traits::{AnimationState, FocusSequenceNumber, LoadStatus};
use layout_api::ScriptThreadFactory;
use log::{debug, error, warn};
use paint_api::{CompositionPipeline, PaintMessage, PaintProxy};
use rustc_hash::FxHashSet;
use script_traits::{
    DiscardBrowsingContext, DocumentActivity, NewPipelineInfo, ScriptThreadMessage,
};
use servo_base::generic_channel::SendError;
use servo_base::id::{BrowsingContextId, HistoryStateId, PipelineId, WebViewId, WorkerId};
#[cfg(feature = "multiprocess")]
use servo_constellation_traits::TargetSnapshotParams;
use servo_constellation_traits::{
    HistoryEntryKey, LoadData, LoadOrigin, ServiceWorkerManagerFactory, determine_the_origin,
};
use servo_url::{ImmutableOrigin, MutableOrigin, OriginSnapshot, ServoUrl};

use crate::Constellation;
use crate::event_loop::EventLoop;

/// The address of the page at the top of a tab, by which the requests of that page and of its
/// frames are judged (docs/design/process-broker.md, check 45). The first process keeps it, and
/// the frames share it with the page. It holds nothing when the engine is built without several
/// processes.
#[derive(Clone)]
pub(crate) struct TabPage(#[cfg(feature = "multiprocess")] preck_broker::PageAddress);

impl TabPage {
    fn new(url: &ServoUrl) -> TabPage {
        #[cfg(not(feature = "multiprocess"))]
        let _ = url;
        TabPage(
            #[cfg(feature = "multiprocess")]
            preck_broker::PageAddress::new(url),
        )
    }

    fn set(&self, url: &ServoUrl) {
        #[cfg(feature = "multiprocess")]
        self.0.set(url);
        #[cfg(not(feature = "multiprocess"))]
        let _ = url;
    }

    #[cfg(feature = "multiprocess")]
    pub(crate) fn address(&self) -> &preck_broker::PageAddress {
        &self.0
    }

    /// Say to the process of `event_loop` that `pipeline` is in the tab of this address.
    pub(crate) fn tell(&self, event_loop: &EventLoop, pipeline: PipelineId) {
        #[cfg(feature = "multiprocess")]
        event_loop.set_page_of(pipeline, self.0.clone());
        #[cfg(not(feature = "multiprocess"))]
        let _ = (event_loop, pipeline);
    }
}

/// A `Pipeline` is the constellation's view of a `Window`. Each pipeline has an event loop
/// (executed by a script thread). A script thread may be responsible for many pipelines.
pub struct Pipeline {
    /// The ID of the pipeline.
    pub id: PipelineId,

    /// The ID of the browsing context that contains this Pipeline.
    pub browsing_context_id: BrowsingContextId,

    /// The [`WebViewId`] of the `WebView` that contains this Pipeline.
    pub webview_id: WebViewId,

    pub opener: Option<BrowsingContextId>,

    /// The event loop handling this pipeline.
    pub event_loop: Rc<EventLoop>,

    /// A channel to `Paint`.
    pub paint_proxy: PaintProxy,

    /// The most recently loaded URL in this pipeline.
    /// Note that this URL can change, for example if the page navigates
    /// to a hash URL. Written by [`Pipeline::set_url`] alone, which tells the first process too.
    url: ServoUrl,

    /// Whether this is an iframe of another page.
    is_frame: bool,

    /// The address of the tab's page: this one's own, or the one of the page that it is a frame
    /// of. `None` for a frame of a page that the constellation no longer knows.
    pub(crate) tab_page: Option<TabPage>,

    /// Whether this pipeline is currently running animations. Pipelines that are running
    /// animations cause composites to be continually scheduled.
    pub animation_state: AnimationState,

    /// Whether the document for this pipeline has active animation frame callbacks.
    pub document_callbacks_active: bool,

    /// Workers in this pipeline with active animation frame callbacks.
    pub worker_callbacks_active: FxHashSet<WorkerId>,

    /// The last aggregate animation-callback state sent to Paint.
    pub last_callbacks_active_sent_to_paint: bool,

    /// The child browsing contexts of this pipeline (these are iframes in the document).
    pub children: Vec<BrowsingContextId>,

    /// Those of [`Self::children`] whose `<iframe>`s are in the document tree, in insertion order,
    /// as the page's script thread said. What another page finds in this one by `length` and by
    /// number: HTML's "document-tree child navigables".
    pub document_tree_children: Vec<BrowsingContextId>,

    /// The Load Data used to create this pipeline.
    pub load_data: LoadData,

    /// The origin and the internal ancestor origin objects list of this pipeline's document, as
    /// its script thread said them. `None` until it has a document. A page below this one is
    /// answered from here, so that its script thread does not wait for this one's (#1260).
    pub document_origin_details: Option<(OriginSnapshot, Vec<ImmutableOrigin>)>,

    /// The opaque origin that the pages below count this document by, if its origin is opaque.
    /// It is made here, not taken from what the process says, and is the same at each use, so
    /// that frames of one origin below it share what is partitioned by the site at the top.
    pub(crate) opaque_origin_for_third_party: ImmutableOrigin,

    /// The active history state for this pipeline.
    pub history_state_id: Option<HistoryStateId>,

    /// For a page that history loaded again: the history states that the document before
    /// stored. This one cannot read them itself, so it is sent their data.
    pub inherited_history_states: FxHashSet<HistoryStateId>,

    /// When the document was last left, counted over all tabs: the pages that history keeps
    /// alive are let go of in this order (issue #1170).
    pub left_at: Option<u64>,

    /// The entry of its own that the document is on, as `history_state_id` is its state.
    pub history_entry_key: Option<HistoryEntryKey>,

    /// For a page that history loaded again: where the one before was scrolled to, until this
    /// one has loaded.
    pub scroll_to_restore: Option<(f32, f32)>,

    /// The sandbox flags that the constellation knows this page to be limited by: those it was
    /// made with. A window or nested frame that it makes gets no fewer (`sandbox_limits.rs`).
    pub sandboxing_flags: SandboxingFlagSet,

    /// Has this pipeline received a notification that it is completely loaded?
    pub completely_loaded: bool,

    /// Has this pipeline reported the end of its load? (No matter aborted or not)
    pub load_finished: bool,

    /// How far the load of this page is, if it is the page of a tab. It is kept while another
    /// page is shown, and told to the embedder when this one is shown again (issue #1245).
    pub load_status: LoadStatus,

    /// The title of this pipeline's document.
    pub title: String,

    /// The [`FocusSequenceNumber`] of this [`Pipeline`].
    pub focus_sequence: FocusSequenceNumber,

    /// The person has clicked, touched or typed into this page or a frame inside it. Only the
    /// constellation writes it, from the input that it passes on.
    pub used_by_person: bool,

    /// Whether or not this [`Pipeline`] has an actively loading/loaded document. When there is
    /// no active document, the [`Pipeline`] will never be unthrottled. Throttled pipelines do
    /// not update animations and their timers are slowed.
    has_active_document: bool,

    /// What the page was made with, for the process that takes its load over after a redirect to
    /// another site (issue #941).
    #[cfg(feature = "multiprocess")]
    pub(crate) target_snapshot_params: TargetSnapshotParams,
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        // The process may still name the page for a while: it has not heard that it is closed.
        self.event_loop.release_pipeline(self.id);
    }
}

impl Pipeline {
    /// Possibly starts a script thread, in a new process if requested.
    #[expect(clippy::fn_params_excessive_bools)]
    pub(crate) fn spawn<STF: ScriptThreadFactory, SWF: ServiceWorkerManagerFactory>(
        new_pipeline_info: NewPipelineInfo,
        event_loop: Rc<EventLoop>,
        constellation: &Constellation<STF, SWF>,
        webview_hidden: bool,
        is_in_its_tab: bool,
    ) -> Result<Self, SendError> {
        let sandboxing_flags = new_pipeline_info.target_snapshot_params.sandboxing_flags;
        // The process holds the page before it is sent it, so that what the page says in its
        // first moments is already its own (docs/design/process-broker.md, F4).
        event_loop.hold_pipeline(
            new_pipeline_info.new_pipeline_id,
            new_pipeline_info.webview_state.id,
            &new_pipeline_info.load_data.url,
            new_pipeline_info.parent_info.is_some(),
            is_in_its_tab,
            sandboxing_flags,
        );
        let tab_page = match new_pipeline_info.parent_info {
            Some(parent) => constellation.tab_page_of(parent),
            None => Some(TabPage::new(&new_pipeline_info.load_data.url)),
        };
        if let Some(tab_page) = &tab_page {
            tab_page.tell(&event_loop, new_pipeline_info.new_pipeline_id);
        }
        if let Err(error) = event_loop.send(ScriptThreadMessage::SpawnPipeline(
            new_pipeline_info.clone(),
        )) {
            error!("Could not spawn Pipeline in EventLoop: {error}");
            return Err(error);
        }

        #[cfg_attr(not(feature = "multiprocess"), expect(unused_mut))]
        let mut pipeline = Self::new_already_spawned(
            new_pipeline_info.new_pipeline_id,
            new_pipeline_info.browsing_context_id,
            new_pipeline_info.webview_state.id,
            new_pipeline_info.opener,
            event_loop,
            constellation.paint_proxy.clone(),
            webview_hidden,
            new_pipeline_info.load_data,
            new_pipeline_info.parent_info.is_some(),
            is_in_its_tab,
            tab_page,
            sandboxing_flags,
        );
        #[cfg(feature = "multiprocess")]
        {
            pipeline.target_snapshot_params = new_pipeline_info.target_snapshot_params;
        }
        Ok(pipeline)
    }

    /// Creates a new `Pipeline`, after it has been spawned in its [`EventLoop`].
    #[expect(clippy::too_many_arguments)]
    #[expect(clippy::fn_params_excessive_bools)]
    pub fn new_already_spawned(
        id: PipelineId,
        browsing_context_id: BrowsingContextId,
        webview_id: WebViewId,
        opener: Option<BrowsingContextId>,
        event_loop: Rc<EventLoop>,
        paint_proxy: PaintProxy,
        webview_hidden: bool,
        load_data: LoadData,
        is_frame: bool,
        is_in_its_tab: bool,
        frame_of: Option<TabPage>,
        sandboxing_flags: SandboxingFlagSet,
    ) -> Self {
        // For a page that the process made in its own iframe, the pipeline was not sent by
        // `spawn`: it is the process's from the moment the constellation knows it.
        event_loop.hold_pipeline(
            id,
            webview_id,
            &load_data.url,
            is_frame,
            is_in_its_tab,
            sandboxing_flags,
        );
        // A page at the top of a tab that was not sent by `spawn` has an address of its own.
        let tab_page = match frame_of {
            Some(tab_page) => Some(tab_page),
            None => (!is_frame).then(|| TabPage::new(&load_data.url)),
        };
        if let Some(tab_page) = &tab_page {
            tab_page.tell(&event_loop, id);
        }
        let pipeline = Self {
            id,
            browsing_context_id,
            webview_id,
            opener,
            event_loop,
            paint_proxy,
            url: load_data.url.clone(),
            is_frame,
            tab_page,
            children: vec![],
            document_tree_children: vec![],
            animation_state: AnimationState::NoAnimationsPresent,
            document_callbacks_active: false,
            worker_callbacks_active: FxHashSet::default(),
            last_callbacks_active_sent_to_paint: false,
            load_data,
            document_origin_details: None,
            opaque_origin_for_third_party: ImmutableOrigin::new_opaque(),
            history_state_id: None,
            inherited_history_states: Default::default(),
            left_at: None,
            history_entry_key: None,
            scroll_to_restore: None,
            sandboxing_flags,
            completely_loaded: false,
            load_finished: false,
            load_status: LoadStatus::Started,
            title: String::new(),
            focus_sequence: FocusSequenceNumber::default(),
            used_by_person: false,
            // Assume that every new Pipeline has an active document until told otherwise.
            has_active_document: true,
            // A page that was not sent by `spawn` is an `about:blank`, which is not fetched.
            #[cfg(feature = "multiprocess")]
            target_snapshot_params: Default::default(),
        };

        if webview_hidden {
            pipeline.send_throttle_messages(true);
        }
        // Sent either way: a frame that a script thread made has taken the state of its
        // parent, which may have changed since.
        pipeline.send_webview_hidden(webview_hidden);

        pipeline
    }

    /// The most recently loaded URL in this pipeline.
    pub(crate) fn url(&self) -> &ServoUrl {
        &self.url
    }

    /// The origin of this pipeline's document: the one place that says of which site a document
    /// is. It goes by what the constellation knows of the document, and what its process says
    /// (`document_origin_details`) can only take the site away: a document that says that its
    /// origin is opaque, as one does that a `sandbox` in its `Content-Security-Policy` header
    /// sandboxes, gets an opaque one here too. Two calls then give two origins that are not equal.
    ///
    /// Its address may be used, because a content process cannot choose it: `SetFinalUrl` is held
    /// to what the network answered (check 16 of docs/design/process-broker.md), and the address
    /// of a history entry to an origin that the page was at (check 15).
    pub(crate) fn origin(&self) -> ImmutableOrigin {
        origin_of_document(
            &self.url,
            &self.load_data.load_origin,
            self.sandboxing_flags,
            self.says_it_is_opaque(),
        )
    }

    fn says_it_is_opaque(&self) -> bool {
        self.document_origin_details
            .as_ref()
            .is_some_and(|(origin, _)| !origin.immutable().is_tuple())
    }

    /// Whether the document has an opaque origin whatever its address is, by a `sandbox` of the
    /// frame around it or by what its process says.
    pub(crate) fn is_sandboxed_from_its_origin(&self) -> bool {
        self.sandboxing_flags
            .contains(SandboxingFlagSet::SANDBOXED_ORIGIN_BROWSING_CONTEXT_FLAG) ||
            self.says_it_is_opaque()
    }

    /// The origin of this pipeline's document, if the document has the same one at `claimed`, an
    /// address that its process says it is at. An opaque origin is never the same.
    pub(crate) fn origin_if_at(&self, claimed: &ServoUrl) -> Option<ImmutableOrigin> {
        origin_if_at(
            &self.url,
            claimed,
            &self.load_data.load_origin,
            self.sandboxing_flags,
            self.says_it_is_opaque(),
        )
    }

    /// A step in the history moves this pipeline's document to another of its entries. An
    /// address that the document could not have is refused, and the answer is `false`.
    pub(crate) fn move_to_entry(
        &mut self,
        history_state_id: Option<HistoryStateId>,
        history_entry_key: Option<HistoryEntryKey>,
        url: ServoUrl,
    ) -> bool {
        if !self.url.can_be_rewritten_to(&url) {
            warn!(
                "{}: Ignoring a history entry that is not of this document",
                self.id
            );
            return false;
        }
        self.history_state_id = history_state_id;
        self.history_entry_key = history_entry_key;
        self.set_url(url);
        true
    }

    /// The page is at `url` from now on. The frames of a page at the top of a tab are judged by
    /// its new address too.
    pub(crate) fn set_url(&mut self, url: ServoUrl) -> ServoUrl {
        if !self.is_frame &&
            let Some(tab_page) = &self.tab_page
        {
            tab_page.set(&url);
        }
        std::mem::replace(&mut self.url, url)
    }

    /// Let the `ScriptThread` for this [`Pipeline`] know that it has exited. If the `ScriptThread` hasn't
    /// panicked and is still alive, it will send a `PipelineExited` message back to the `Constellation`
    /// when it finishes cleaning up.
    ///
    /// Returns `true` if the channel is still alive or `false` otherwise.
    pub fn send_exit_message_to_script(&self, discard_bc: DiscardBrowsingContext) -> bool {
        debug!("{:?} Sending exit message to script", self.id);

        // Script thread handles shutting down layout, and layout handles shutting down the painter.
        // For now, if the script thread has failed, we give up on clean shutdown.
        let result = self
            .event_loop
            .send(ScriptThreadMessage::ExitPipeline(
                self.webview_id,
                self.id,
                discard_bc,
            ))
            .inspect_err(|error| warn!("Sending script exit message failed ({error})."));
        !matches!(result, Err(SendError::Disconnected))
    }

    /// Notify this pipeline of its activity.
    pub fn set_activity(&self, activity: DocumentActivity) {
        let msg = ScriptThreadMessage::SetDocumentActivity(self.id, activity);
        if let Err(e) = self.event_loop.send(msg) {
            warn!("Sending activity message failed ({}).", e);
        }
    }

    /// `Paint`'s view of a pipeline.
    pub fn to_sendable(&self) -> CompositionPipeline {
        CompositionPipeline {
            id: self.id,
            webview_id: self.webview_id,
        }
    }

    /// Add a new child browsing context.
    pub fn add_child(&mut self, browsing_context_id: BrowsingContextId) {
        self.children.push(browsing_context_id);
    }

    /// Keeps what the page's script thread says its document tree has of [`Self::children`].
    pub fn set_document_tree_children(&mut self, sent: Vec<BrowsingContextId>) {
        self.document_tree_children = Self::children_among(&self.children, sent);
    }

    /// Those of `sent` that are in `children`, each once, in the order of `sent`. The list is
    /// the sender's to choose, and this runs on the thread that serves every tab: it takes
    /// time in proportion to the two lengths, not to their product.
    fn children_among(
        children: &[BrowsingContextId],
        mut sent: Vec<BrowsingContextId>,
    ) -> Vec<BrowsingContextId> {
        let mut not_yet_named: FxHashSet<_> = children.iter().copied().collect();
        sent.retain(|id| not_yet_named.remove(id));
        sent.shrink_to_fit();
        sent
    }

    /// Remove a child browsing context.
    pub fn remove_child(&mut self, browsing_context_id: BrowsingContextId) {
        self.document_tree_children
            .retain(|id| *id != browsing_context_id);
        match self
            .children
            .iter()
            .position(|id| *id == browsing_context_id)
        {
            None => {
                warn!(
                    "Pipeline remove child already removed ({:?}).",
                    browsing_context_id
                )
            },
            Some(index) => {
                self.children.remove(index);
            },
        }
    }

    /// Set whether or not this [`Pipeline`] has an active document.
    pub(crate) fn set_has_active_document(&mut self, has_active_document: bool) {
        if self.has_active_document == has_active_document {
            return;
        }

        self.has_active_document = has_active_document;

        // If the active document has gone away, throttle the WebView.
        if !self.has_active_document {
            self.send_throttle_messages(true);
        }
    }

    /// Tell the page whether its `WebView` is hidden.
    pub(crate) fn send_webview_hidden(&self, hidden: bool) {
        if let Err(error) = self
            .event_loop
            .send(ScriptThreadMessage::SetWebViewHidden(self.id, hidden))
        {
            warn!("Sending SetWebViewHidden to script failed ({error}).");
        }
    }

    /// Tell the page's process whether its `WebView` is muted.
    #[cfg(feature = "multiprocess")]
    pub(crate) fn send_media_muted(&self, muted: bool) {
        if let Err(error) = self
            .event_loop
            .send(ScriptThreadMessage::SetMediaMuted(self.id, muted))
        {
            warn!("Sending SetMediaMuted to script failed ({error}).");
        }
    }

    /// Set whether this [`Pipeline`] is throttled or unthrottled. If the Pipeline
    /// does not have an active Document, it will not be unthrottled until it does.
    pub(crate) fn send_throttle_messages(&self, throttled: bool) {
        // Never unthrottle Pipelines that do not have an active Document.
        let throttled = !self.has_active_document || throttled;

        if let Err(error) = self
            .event_loop
            .send(ScriptThreadMessage::SetThrottled(self.id, throttled))
        {
            warn!("Sending SetThrottled to script failed ({error}).");
        }
        self.paint_proxy.send(PaintMessage::SetThrottled(
            self.webview_id,
            self.id,
            throttled,
        ));
    }
}

/// The origin of a document at `url`, determined as script does when it makes the document:
/// `load_origin` started its load, and `sandboxing_flags` are those that it was made with.
///
/// The flags that a response adds are not known here. Script gives such a document an opaque
/// origin and says so (`said_opaque`). Each opaque origin that this gives is
/// a new one, so a document that has one is never found to have the origin that it names. That
/// goes for an opaque origin of the page that started the load too: script lets a `srcdoc` or
/// blank document inherit it, and this does not.
fn origin_of_document(
    url: &ServoUrl,
    load_origin: &LoadOrigin,
    sandboxing_flags: SandboxingFlagSet,
    said_opaque: bool,
) -> ImmutableOrigin {
    if said_opaque {
        return ImmutableOrigin::new_opaque();
    }
    // A document can go to a fragment of its address, and keeps its origin. Only the addresses
    // that inherit one are compared whole; another may be long (`data:`), and is not copied.
    let mut url = url.clone();
    if url.scheme() == "about" {
        url.set_fragment(None);
    }
    let source_origin = match load_origin {
        LoadOrigin::Script(origin) if origin.immutable().is_tuple() => {
            Some(MutableOrigin::from_snapshot(origin.clone()))
        },
        LoadOrigin::Script(_) | LoadOrigin::Constellation | LoadOrigin::WebDriver => None,
    };
    determine_the_origin(Some(&url), sandboxing_flags, source_origin)
        .immutable()
        .clone()
}

/// The origin of a document at `url`, if it has the same one at `claimed`.
fn origin_if_at(
    url: &ServoUrl,
    claimed: &ServoUrl,
    load_origin: &LoadOrigin,
    sandboxing_flags: SandboxingFlagSet,
    said_opaque: bool,
) -> Option<ImmutableOrigin> {
    let of = |url| origin_of_document(url, load_origin, sandboxing_flags, said_opaque);
    let origin = of(url);
    (of(claimed) == origin).then_some(origin)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use servo_base::id::{PipelineNamespace, PipelineNamespaceId};

    use super::*;

    fn url(text: &str) -> ServoUrl {
        ServoUrl::parse(text).expect("an address")
    }

    fn started_by(text: &str) -> LoadOrigin {
        LoadOrigin::Script(MutableOrigin::new(url(text).origin()).snapshot())
    }

    #[test]
    fn a_document_has_the_origin_of_its_address_and_not_of_the_page_that_started_it() {
        let origin = origin_of_document(
            &url("https://www.own.example/page.html#top"),
            &started_by("https://other.example/"),
            SandboxingFlagSet::empty(),
            false,
        );
        assert_eq!(origin, url("https://www.own.example/").origin());
    }

    #[test]
    fn a_srcdoc_or_blank_document_has_the_origin_of_the_page_that_started_it() {
        for address in [
            "about:srcdoc",
            "about:blank",
            "about:srcdoc#top",
            "about:blank#top",
            "about:blank?query#top",
        ] {
            let origin = origin_of_document(
                &url(address),
                &started_by("https://www.own.example/page.html"),
                SandboxingFlagSet::empty(),
                false,
            );
            assert_eq!(
                origin,
                url("https://www.own.example/").origin(),
                "{address}"
            );
        }
    }

    #[test]
    fn a_sandboxed_document_or_one_without_an_origin_to_inherit_matches_nothing() {
        let sandboxed = SandboxingFlagSet::SANDBOXED_ORIGIN_BROWSING_CONTEXT_FLAG;
        let none = SandboxingFlagSet::empty();
        let own = || started_by("https://www.own.example/");
        for (address, load_origin, flags) in [
            ("https://www.own.example/", own(), sandboxed),
            ("about:srcdoc", own(), sandboxed),
            ("about:blank", own(), sandboxed),
            ("about:blank", LoadOrigin::Constellation, none),
            ("about:srcdoc", LoadOrigin::WebDriver, none),
            ("data:text/html,page", own(), none),
        ] {
            let origin = || origin_of_document(&url(address), &load_origin, flags, false);
            assert!(!origin().is_tuple(), "{address}");
            assert_ne!(origin(), origin(), "{address}");
        }
    }

    #[test]
    fn a_srcdoc_or_blank_document_of_a_page_with_an_opaque_origin_does_not_match_that_page() {
        let opaque = ImmutableOrigin::new_opaque();
        let load_origin = LoadOrigin::Script(MutableOrigin::new(opaque.clone()).snapshot());
        for address in ["about:srcdoc", "about:blank", "about:blank#top"] {
            let none = SandboxingFlagSet::empty();
            let origin = origin_of_document(&url(address), &load_origin, none, false);
            assert!(!origin.is_tuple(), "{address}");
            assert_ne!(origin, opaque, "{address}");
        }
    }

    #[test]
    fn a_document_may_say_that_it_is_at_an_address_of_its_origin_only() {
        let none = SandboxingFlagSet::empty();
        let own = url("https://www.own.example/").origin();
        let by_own = started_by("https://www.own.example/page.html");
        let by_other = started_by("https://other.example/");
        let page = "https://www.own.example/page.html";
        // A blank page can get the address of the page that made it (`document.open()`).
        for (address, claimed, load_origin) in [
            (page, "https://www.own.example/other#top", &by_other),
            ("about:srcdoc", "about:srcdoc", &by_own),
            ("about:blank", "about:blank#top", &by_own),
            ("about:blank", page, &by_own),
        ] {
            assert_eq!(
                origin_if_at(&url(address), &url(claimed), load_origin, none, false),
                Some(own.clone()),
                "{claimed} at {address}"
            );
        }
        for (address, claimed, load_origin) in [
            (page, "https://login.own.example/", &by_own),
            (page, "http://www.own.example/", &by_own),
            (page, "about:blank", &by_other),
            ("about:srcdoc", "https://login.own.example/", &by_own),
            ("about:blank", page, &by_other),
            ("data:text/html,page", "data:text/html,page", &by_own),
        ] {
            assert_eq!(
                origin_if_at(&url(address), &url(claimed), load_origin, none, false),
                None,
                "{claimed} at {address}"
            );
        }
        let sandboxed = SandboxingFlagSet::SANDBOXED_ORIGIN_BROWSING_CONTEXT_FLAG;
        assert_eq!(
            origin_if_at(&url(page), &url(page), &by_own, sandboxed, false),
            None
        );
    }

    #[test]
    fn a_document_that_says_its_origin_is_opaque_has_the_origin_of_no_other() {
        let page = url("https://www.own.example/");
        let load_origin = LoadOrigin::Constellation;
        let none = SandboxingFlagSet::empty();
        let of = |said_opaque| origin_of_document(&page, &load_origin, none, said_opaque);
        assert_eq!(of(false), page.origin());
        assert!(!of(true).is_tuple());
        assert_ne!(of(true), of(true));
        assert_eq!(
            origin_if_at(&page, &page, &load_origin, none, true),
            None,
            "a storage event of it is not sent on"
        );
    }

    #[test]
    fn a_long_list_of_document_tree_children_is_checked_at_once() {
        PipelineNamespace::install(PipelineNamespaceId(1));
        let children: Vec<_> = (0..100_000).map(|_| BrowsingContextId::new()).collect();

        let before = Instant::now();
        let kept = Pipeline::children_among(&children, children.clone());
        assert!(before.elapsed() < Duration::from_secs(2));
        assert_eq!(kept, children);
    }

    #[test]
    fn a_document_tree_child_is_one_of_the_children_and_named_once() {
        PipelineNamespace::install(PipelineNamespaceId(1));
        let [first, second, unknown] = std::array::from_fn(|_| BrowsingContextId::new());

        let kept = Pipeline::children_among(&[first, second], vec![second, unknown, second, first]);
        assert_eq!(kept, [second, first]);
    }
}
