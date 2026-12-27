/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use js::context::NoGC;
use rustc_hash::FxBuildHasher;
use script_bindings::cell::DomRefCell;
use script_bindings::inheritance::Castable;
use script_bindings::root::{Dom, DomRoot};
use servo_base::generic_channel;
use servo_base::id::{BrowsingContextId, PipelineId, WebViewId};
use servo_constellation_traits::ScriptToConstellationMessage;

use crate::dom::bindings::trace::HashMapTracedValues;
use crate::dom::html::htmliframeelement::HTMLIFrameElement;
use crate::dom::node::NodeTraits;
use crate::dom::types::{GlobalScope, Window};
use crate::dom::windowproxy::{CreatorBrowsingContextInfo, WindowProxy};
use crate::messaging::ScriptThreadSenders;

#[derive(JSTraceable, Default, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::allow_unrooted_in_rc)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub(crate) struct ScriptWindowProxies {
    map: DomRefCell<HashMapTracedValues<BrowsingContextId, Dom<WindowProxy>, FxBuildHasher>>,
    /// What `window.opener` gave for a browsing context that `map` does not hold. A page may
    /// keep such a handle, so it must be found when the opener's tab is severed.
    openers: DomRefCell<HashMapTracedValues<BrowsingContextId, Dom<WindowProxy>, FxBuildHasher>>,
}

impl ScriptWindowProxies {
    pub(crate) fn find_window_proxy(&self, id: BrowsingContextId) -> Option<DomRoot<WindowProxy>> {
        self.map
            .borrow()
            .get(&id)
            .map(|context| DomRoot::from_ref(&**context))
    }

    pub(crate) fn find_opener_proxy(&self, id: BrowsingContextId) -> Option<DomRoot<WindowProxy>> {
        self.openers
            .borrow()
            .get(&id)
            .map(|context| DomRoot::from_ref(&**context))
    }

    pub(crate) fn insert_opener_proxy(
        &self,
        no_gc: &NoGC,
        id: BrowsingContextId,
        proxy: &WindowProxy,
    ) {
        self.openers
            .safe_borrow_mut(no_gc)
            .insert(id, Dom::from_ref(proxy));
    }

    /// Make every handle to a browsing context of the tab `webview_id` report `closed`, and
    /// forget it, so that no name finds it. A later page of the tab is in another thread.
    pub(crate) fn sever(&self, no_gc: &NoGC, webview_id: WebViewId) {
        self.discard_where(no_gc, |_, proxy| proxy.webview_id() == webview_id);
    }

    /// The browsing context `id` of the tab `webview_id` is gone: handles to it report
    /// `closed`, and it is forgotten.
    pub(crate) fn discard(&self, no_gc: &NoGC, webview_id: WebViewId, id: BrowsingContextId) {
        self.discard_where(no_gc, |held, proxy| {
            held == id && proxy.webview_id() == webview_id
        });
    }

    fn discard_where(&self, no_gc: &NoGC, gone: impl Fn(BrowsingContextId, &WindowProxy) -> bool) {
        for map in [&self.map, &self.openers] {
            let discarded: Vec<BrowsingContextId> = map
                .borrow()
                .0
                .iter()
                .filter(|(id, proxy)| gone(**id, proxy))
                .map(|(id, proxy)| {
                    proxy.discard_browsing_context();
                    *id
                })
                .collect();
            for id in discarded {
                map.safe_borrow_mut(no_gc).remove(&id);
            }
        }
    }

    /// How many `WindowProxy`s this thread keeps, for `ServoTestUtils`.
    #[cfg(feature = "testbinding")]
    pub(crate) fn count(&self) -> usize {
        self.map.borrow().0.len() + self.openers.borrow().0.len()
    }

    pub(crate) fn top_level_window_proxies(&self) -> Vec<DomRoot<WindowProxy>> {
        self.map
            .borrow()
            .values()
            .filter(|proxy| proxy.parent().is_none())
            .map(|proxy| proxy.as_rooted())
            .collect()
    }

    pub(crate) fn insert(&self, no_gc: &NoGC, id: BrowsingContextId, proxy: &WindowProxy) {
        self.map
            .safe_borrow_mut(no_gc)
            .insert(id, Dom::from_ref(proxy));
    }

    pub(crate) fn remove(&self, no_gc: &NoGC, id: BrowsingContextId) {
        self.map.safe_borrow_mut(no_gc).remove(&id);
    }

    // Get the browsing context for a pipeline that may exist in another
    // script thread.  If the browsing context already exists in the
    // `window_proxies` map, we return it, otherwise we recursively
    // get the browsing context for the parent if there is one,
    // construct a new dissimilar-origin browsing context, add it
    // to the `window_proxies` map, and return it.
    #[expect(clippy::too_many_arguments)]
    pub(crate) fn remote_window_proxy(
        &self,
        cx: &mut js::context::JSContext,
        senders: &ScriptThreadSenders,
        global_to_clone: &GlobalScope,
        webview_id: WebViewId,
        asking_pipeline_id: PipelineId,
        pipeline_id: PipelineId,
        opener: Option<BrowsingContextId>,
    ) -> Option<DomRoot<WindowProxy>> {
        let (browsing_context_id, parent_pipeline_id) = self
            .ask_constellation_for_browsing_context_info(
                senders,
                webview_id,
                asking_pipeline_id,
                pipeline_id,
            )?;
        if let Some(window_proxy) = self.find_window_proxy(browsing_context_id) {
            return Some(window_proxy);
        }

        let parent_browsing_context = match parent_pipeline_id {
            // Without an answer the page that asks is being closed. A proxy without its parent
            // would stay in the map, and other pages would take it for a top-level one.
            Some(parent_id) => Some(self.remote_window_proxy(
                cx,
                senders,
                global_to_clone,
                webview_id,
                asking_pipeline_id,
                parent_id,
                opener,
            )?),
            None => None,
        };

        let opener_browsing_context = opener.and_then(|id| self.find_window_proxy(id));

        let creator = CreatorBrowsingContextInfo::from(
            parent_browsing_context.as_deref(),
            opener_browsing_context.as_deref(),
        );

        let window_proxy = WindowProxy::new_dissimilar_origin(
            cx,
            global_to_clone,
            browsing_context_id,
            webview_id,
            parent_browsing_context.as_deref(),
            opener,
            creator,
        );
        self.insert(cx, browsing_context_id, &window_proxy);
        Some(window_proxy)
    }

    // Get the browsing context for a pipeline that exists in this
    // script thread.  If the browsing context already exists in the
    // `window_proxies` map, we return it, otherwise we recursively
    // get the browsing context for the parent if there is one,
    // construct a new similar-origin browsing context, add it
    // to the `window_proxies` map, and return it.
    #[expect(clippy::too_many_arguments)]
    pub(crate) fn local_window_proxy(
        &self,
        cx: &mut js::context::JSContext,
        senders: &ScriptThreadSenders,
        window: &Window,
        browsing_context_id: BrowsingContextId,
        webview_id: WebViewId,
        parent_info: Option<PipelineId>,
        iframe: Option<&HTMLIFrameElement>,
        opener: Option<BrowsingContextId>,
        pipeline_id: PipelineId,
    ) -> DomRoot<WindowProxy> {
        if let Some(window_proxy) = self.find_window_proxy(browsing_context_id) {
            // Note: we do not set the window to be the currently-active one,
            // this will be done instead when the script-thread handles the `SetDocumentActivity` msg.
            return window_proxy;
        }
        let parent_browsing_context = match (parent_info, iframe.as_ref()) {
            (_, Some(iframe)) => Some(iframe.owner_window().window_proxy()),
            (Some(parent_id), _) => self.remote_window_proxy(
                cx,
                senders,
                window.upcast(),
                webview_id,
                pipeline_id,
                parent_id,
                opener,
            ),
            _ => None,
        };

        let opener_browsing_context = opener.and_then(|id| self.find_window_proxy(id));

        let creator = CreatorBrowsingContextInfo::from(
            parent_browsing_context.as_deref(),
            opener_browsing_context.as_deref(),
        );

        let window_proxy = WindowProxy::new(
            cx,
            window,
            browsing_context_id,
            webview_id,
            iframe.map(Castable::upcast),
            parent_browsing_context.as_deref(),
            opener,
            creator,
            pipeline_id,
        );
        self.insert(cx, browsing_context_id, &window_proxy);
        window_proxy
    }

    /// Ask about the page `pipeline_id`, which may be in another process, for the page
    /// `asking_pipeline_id` of this script thread: the constellation answers for the pages above it.
    fn ask_constellation_for_browsing_context_info(
        &self,
        senders: &ScriptThreadSenders,
        webview_id: WebViewId,
        asking_pipeline_id: PipelineId,
        pipeline_id: PipelineId,
    ) -> Option<(BrowsingContextId, Option<PipelineId>)> {
        let (result_sender, result_receiver) = generic_channel::channel().unwrap();
        let msg = ScriptToConstellationMessage::GetBrowsingContextInfo(pipeline_id, result_sender);
        senders
            .pipeline_to_constellation_sender
            .send((webview_id, asking_pipeline_id, msg))
            .expect("Failed to send to constellation.");
        result_receiver
            .recv()
            .expect("Failed to get browsing context info from constellation.")
    }
}
