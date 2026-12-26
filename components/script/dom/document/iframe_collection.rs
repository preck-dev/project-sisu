/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::{Cell, Ref};
use std::default::Default;
use std::iter;

use embedder_traits::ViewportDetails;
use js::context::{JSContext, NoGC};
use layout_api::IFrameSizes;
use paint_api::PinchZoomInfos;
use script_bindings::cell::DomRefCell;
use servo_base::id::BrowsingContextId;
use servo_constellation_traits::{IFrameSizeMsg, ScriptToConstellationMessage, WindowSizeType};

use crate::dom::NodeTraits;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::{Dom, DomRoot};
use crate::dom::html::htmliframeelement::HTMLIFrameElement;
use crate::dom::iterators::ShadowIncluding;
use crate::dom::node::Node;
use crate::dom::types::Window;
use crate::event_loop::script_thread::with_script_thread;

#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub(crate) struct IFrame {
    pub(crate) element: Dom<HTMLIFrameElement>,
    #[no_trace]
    pub(crate) size: Option<ViewportDetails>,
}

#[derive(Default, JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub(crate) struct IFrameCollection {
    /// The `<iframe>`s in the collection. These are kept in DOM tree order to ensure that
    /// requestAnimationFrame callbacks respect that order.
    iframes: DomRefCell<Vec<IFrame>>,
    /// The same `<iframe>`s in [`Self::iframes`], but stored in insertion order for use
    /// in the `WindowProxy` subframe getter.
    iframes_in_insertion_order: DomRefCell<Vec<Dom<HTMLIFrameElement>>>,
    /// Whether [`Self::document_tree_browsing_context_ids`] may differ from
    /// [`Self::sent_document_tree_children`] by a new or a moved `<iframe>`.
    document_tree_children_may_have_changed: Cell<bool>,
    /// What the `Constellation` was last told of the document tree's child browsing contexts.
    #[no_trace]
    sent_document_tree_children: DomRefCell<Vec<BrowsingContextId>>,
}

impl IFrameCollection {
    pub(crate) fn new() -> Self {
        Self {
            iframes: Default::default(),
            iframes_in_insertion_order: Default::default(),
            document_tree_children_may_have_changed: Default::default(),
            sent_document_tree_children: Default::default(),
        }
    }

    pub(crate) fn add(&self, no_gc: &NoGC, iframe_element: &HTMLIFrameElement) {
        let iframe_node = iframe_element.upcast::<Node>();

        // During `moveBefore`, nodes are attached to the tree again without detaching
        // them in order to preserve state. Here we remove any pre-existing entry for
        // this iframe element from the collection and preserve its old size.
        let size = self.remove(no_gc, iframe_element);

        // Look forward for the next `<iframe>` in the document in order to find the new
        // insertion point in the DOM-ordered list of frames. This optimizes for the parser
        // case where the `<iframe>` is likely being inserted at the end of the DOM and there
        // are very few subsequent nodes.
        let insertion_index = iframe_node
            .following_nodes(
                iframe_element.owner_document().upcast::<Node>(),
                ShadowIncluding::Yes,
            )
            .find_map(DomRoot::downcast::<HTMLIFrameElement>)
            .and_then(|following_iframe| {
                self.iframes
                    .borrow()
                    .iter()
                    .position(|iframe| *iframe.element == *following_iframe)
            })
            .unwrap_or(self.iframes.borrow().len());

        self.iframes.safe_borrow_mut(no_gc).insert(
            insertion_index,
            IFrame {
                element: Dom::from_ref(iframe_element),
                size,
            },
        );

        self.iframes_in_insertion_order
            .safe_borrow_mut(no_gc)
            .push(Dom::from_ref(iframe_element));
    }

    pub(crate) fn remove(
        &self,
        no_gc: &NoGC,
        iframe_element: &HTMLIFrameElement,
    ) -> Option<ViewportDetails> {
        self.iframes_in_insertion_order
            .safe_borrow_mut(no_gc)
            .retain(|iframe| *iframe != iframe_element);
        let mut iframes = self.iframes.safe_borrow_mut(no_gc);
        iframes
            .iter()
            .position(|iframe| &*iframe.element == iframe_element)
            .and_then(|index| iframes.remove(index).size)
    }

    /// The `<iframe>`s of the document tree, in tree order: those in shadow trees are left
    /// out. A window's names are looked up in these.
    pub(crate) fn document_tree_iframes(
        &self,
    ) -> impl Iterator<Item = DomRoot<HTMLIFrameElement>> + use<'_> {
        self.iter()
            .filter(|iframe| !iframe.upcast::<Node>().is_in_a_shadow_tree())
    }

    /// The browsing contexts of the `<iframe>`s of the document tree, in the order in which
    /// the `<iframe>`s were inserted: what a window's `length` and numbered members are about.
    pub(crate) fn document_tree_browsing_context_ids(
        &self,
    ) -> impl Iterator<Item = BrowsingContextId> + use<> {
        self.iframes_in_insertion_order
            .borrow()
            .iter()
            .filter(|iframe| !iframe.upcast::<Node>().is_in_a_shadow_tree())
            .filter_map(|iframe| iframe.browsing_context_id())
            .collect::<Vec<_>>()
            .into_iter()
    }

    /// Note that an `<iframe>` got a browsing context or was moved. The `Constellation` hears
    /// of it from [`Self::send_document_tree_children`], once for all that a task does.
    pub(crate) fn note_document_tree_children_may_have_changed(&self) {
        self.document_tree_children_may_have_changed.set(true);
    }

    /// Tell the `Constellation` which child browsing contexts a script thread of another
    /// site is to find in this page, if that is not what it was told before. A removed
    /// `<iframe>` needs no word: the `Constellation` drops it itself.
    pub(crate) fn send_document_tree_children(&self, window: &Window) {
        if !self.document_tree_children_may_have_changed.replace(false) {
            return;
        }
        let children: Vec<_> = self.document_tree_browsing_context_ids().collect();
        if *self.sent_document_tree_children.borrow() == children {
            return;
        }
        *self.sent_document_tree_children.borrow_mut() = children.clone();
        window.send_to_constellation(ScriptToConstellationMessage::SetDocumentTreeChildren(
            children,
        ));
    }

    /// Get an iframe elment matching the provided browsing context id, if it exists.
    pub(crate) fn element(
        &self,
        browsing_context_id: BrowsingContextId,
    ) -> Option<DomRoot<HTMLIFrameElement>> {
        self.iframes
            .borrow()
            .iter()
            .find(|iframe| iframe.element.browsing_context_id() == Some(browsing_context_id))
            .map(|iframe| iframe.element.as_rooted())
    }

    /// Get the viewport details for the iframe matching the provided browsing context id, if it exists.
    pub(crate) fn viewport_details(
        &self,
        browsing_context_id: BrowsingContextId,
    ) -> Option<ViewportDetails> {
        self.iframes
            .borrow()
            .iter()
            .find(|iframe| iframe.element.browsing_context_id() == Some(browsing_context_id))
            .and_then(|iframe| iframe.size)
    }

    /// Set the size of an `<iframe>` in the collection given its `BrowsingContextId` and
    /// the new size. Returns the old size.
    fn set_viewport_details(
        &self,
        no_gc: &NoGC,
        browsing_context_id: BrowsingContextId,
        new_size: ViewportDetails,
    ) -> Option<ViewportDetails> {
        // Top-level document destruction can destroy an entire tree of frames, which
        // means that the the `<iframe>` we are targeting at this moment might not exist.
        self.iframes
            .safe_borrow_mut(no_gc)
            .iter_mut()
            .find(|iframe| iframe.element.browsing_context_id() == Some(browsing_context_id))
            .and_then(|iframe| iframe.size.replace(new_size))
    }

    /// Update the recorded iframe sizes of the contents of layout. Return a
    /// [`Vec<IFrameSizeMsg>`] containing the messages to send to the `Constellation`. A
    /// message is only sent when the size actually changes.
    pub(crate) fn handle_new_iframe_sizes_after_layout(
        &self,
        cx: &mut JSContext,
        window: &Window,
        new_iframe_sizes: IFrameSizes,
    ) {
        if new_iframe_sizes.is_empty() {
            return;
        }

        let size_messages: Vec<_> = new_iframe_sizes
            .into_iter()
            .filter_map(|(browsing_context_id, iframe_size)| {
                // Batch resize message to any local `Pipeline`s now, rather than waiting for them
                // to filter asynchronously through the `Constellation`. This allows the new value
                // to be reflected immediately in layout.
                let viewport_details = iframe_size.viewport_details;
                with_script_thread(|script_thread| {
                    script_thread.handle_resize_message(
                        iframe_size.pipeline_id,
                        viewport_details,
                        WindowSizeType::Resize,
                    );

                    // Additionally, update the `VisualViewport` of the `Iframe`. This allows us
                    // to process the resize for `VisualViewport` in the corrent timing. Note that
                    // `VisualViewport` for iframes would practically follow layout viewport.
                    script_thread.handle_update_pinch_zoom_infos(
                        cx,
                        iframe_size.pipeline_id,
                        PinchZoomInfos::new_from_viewport_size(viewport_details.size),
                    )
                });

                let old_viewport_details =
                    self.set_viewport_details(cx.no_gc(), browsing_context_id, viewport_details);
                // The `Constellation` should be up-to-date even when the in-ScriptThread pipelines
                // might not be.
                if old_viewport_details == Some(viewport_details) {
                    return None;
                }

                let size_type = match old_viewport_details {
                    Some(_) => WindowSizeType::Resize,
                    None => WindowSizeType::Initial,
                };

                Some(IFrameSizeMsg {
                    browsing_context_id,
                    size: viewport_details,
                    type_: size_type,
                })
            })
            .collect();

        if !size_messages.is_empty() {
            window.send_to_constellation(ScriptToConstellationMessage::IFrameSizes(size_messages));
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = DomRoot<HTMLIFrameElement>> + use<'_> {
        let mut items = Some(Ref::map(self.iframes.borrow(), |vec| &vec[..]));
        iter::from_fn(move || {
            let mut item = None;
            let rest = Ref::map(items.take()?, |items| {
                let mut iter = items.iter();
                item = iter.next().map(|item| item.element.as_rooted());
                iter.as_slice()
            });
            if item.is_some() {
                items = Some(rest);
            }
            item
        })
    }
}
