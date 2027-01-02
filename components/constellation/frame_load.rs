// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A page that is made in a frame: whether its number is a new one, and how it goes into the
//! history. The message that asks for it comes from the content process of the page that holds the
//! frame, so it is not believed about what is there already: the constellation knows.

use servo_base::id::{BrowsingContextId, PipelineId};
use servo_constellation_traits::{NavigationHistoryBehavior, ScriptToConstellationMessage};

use crate::event_loop::EventLoop;

/// Whether `message` makes a page in a frame with the number of a page that is there, or a new
/// frame with the number of one that is there. The process makes these numbers. Such a message
/// must be dropped, so that nothing takes the place of another page or frame, and is counted here
/// against the process of the page that the frame is in. The gate of the process refuses it too;
/// the constellation does not rely on that
/// (docs/design/process-broker/1072-numbers-of-new-frames.md).
///
/// `event_loop_of` gives the event loop of a page that is there, and `is_context` says whether a
/// browsing context is.
pub(crate) fn uses_a_number_again<'a>(
    message: &ScriptToConstellationMessage,
    event_loop_of: impl Fn(PipelineId) -> Option<&'a EventLoop>,
    is_context: impl Fn(BrowsingContextId) -> bool,
) -> bool {
    use ScriptToConstellationMessage as M;
    let (name, info, is_new_frame) = match message {
        M::ScriptNewIFrame(load) => ("ScriptNewIFrame", &load.info, true),
        M::ScriptLoadedURLInIFrame(load) => ("ScriptLoadedURLInIFrame", &load.info, false),
        _ => return false,
    };
    let (page, frame) = (info.new_pipeline_id, info.browsing_context_id);
    let reason = if event_loop_of(page).is_some() {
        format!("it made the new page {page:?}, and there is one with that number")
    } else if is_new_frame && is_context(frame) {
        format!("it made the new iframe {frame:?}, and there is one with that number")
    } else {
        return false;
    };
    if let Some(sender) = event_loop_of(info.parent_pipeline_id) {
        sender.refuse(name, reason);
    }
    true
}

/// What becomes of `asked`, how the process wants the load to go into the history, when the frame
/// shows the page `shown`: that page is replaced if it has not completely loaded.
/// `completely_loaded` says whether a page has, `None` for one that is gone or that script has
/// looked at itself.
///
/// <https://html.spec.whatwg.org/multipage/#the-iframe-element:completely-loaded>
pub(crate) fn history_handling<Id>(
    asked: NavigationHistoryBehavior,
    shown: Id,
    completely_loaded: impl Fn(Id) -> Option<bool>,
) -> NavigationHistoryBehavior {
    if completely_loaded(shown) == Some(false) {
        return NavigationHistoryBehavior::Replace;
    }
    asked
}

/// Whether the parent's own load into its frame is believed when it says that it is a reload.
/// `shown` is the event loop of the page that the frame shows and `parent` that of the page around
/// it, `None` for a page that is gone. A frame of another event loop asks for its reload itself:
/// a parent there that says so would have the frame's history state sent to the process of the
/// address that it names (docs/design/process-broker/1454-history-states-for-a-reload.md).
pub(crate) fn parent_may_reload<EventLoopId: PartialEq>(
    shown: Option<EventLoopId>,
    parent: Option<EventLoopId>,
) -> bool {
    shown.is_some() && shown == parent
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Page 1 has completely loaded, page 2 has not, and any other is gone.
    fn completely_loaded(page: u32) -> Option<bool> {
        match page {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        }
    }

    #[test]
    fn check_17_a_frame_is_replaced_while_the_page_that_it_shows_is_loading() {
        use NavigationHistoryBehavior::{Auto, Push, Replace};
        assert_eq!(history_handling(Auto, 2, completely_loaded), Replace);
        assert_eq!(history_handling(Push, 2, completely_loaded), Replace);
        for shown in [1, 3] {
            assert_eq!(history_handling(Auto, shown, completely_loaded), Auto);
            assert_eq!(history_handling(Push, shown, completely_loaded), Push);
            assert_eq!(history_handling(Replace, shown, completely_loaded), Replace);
        }
    }

    #[test]
    fn check_21_a_parent_reloads_only_a_frame_of_its_event_loop() {
        assert!(parent_may_reload(Some(1), Some(1)));
        for (shown, parent) in [
            (Some(1), Some(2)),
            (None, Some(1)),
            (Some(1), None),
            (None, None),
        ] {
            assert!(!parent_may_reload(shown, parent), "{shown:?} {parent:?}");
        }
    }
}

#[cfg(all(test, feature = "multiprocess"))]
mod number_tests {
    use embedder_traits::ViewportDetails;
    use preck_broker::ProcessRecord;
    use servo_base::id::{Index, PipelineNamespaceId, TEST_WEBVIEW_ID};
    use servo_constellation_traits::{IFrameLoadInfo, IFrameLoadInfoWithData, LoadData};
    use servo_url::ServoUrl;

    use super::*;
    use crate::event_loop::tests::event_loop_of;

    fn page(index: u32) -> PipelineId {
        PipelineId {
            namespace_id: PipelineNamespaceId(1),
            index: Index::new(index).expect("an index"),
        }
    }

    fn frame(index: u32) -> BrowsingContextId {
        BrowsingContextId {
            namespace_id: PipelineNamespaceId(1),
            index: Index::new(index).expect("an index"),
        }
    }

    /// Page `new_page` in frame `in_frame` of page `parent`.
    fn load(parent: u32, in_frame: u32, new_page: u32) -> IFrameLoadInfoWithData {
        let url = ServoUrl::parse("about:blank").expect("an address");
        IFrameLoadInfoWithData {
            info: IFrameLoadInfo {
                parent_pipeline_id: page(parent),
                browsing_context_id: frame(in_frame),
                webview_id: TEST_WEBVIEW_ID,
                new_pipeline_id: page(new_page),
                inherited_secure_context: None,
                history_handling: NavigationHistoryBehavior::Push,
                target_snapshot_params: Default::default(),
                name: None,
                frame_request: None,
            },
            load_data: LoadData::new_for_new_unrelated_webview(url),
            viewport_details: ViewportDetails::default(),
        }
    }

    /// Pages 1 and 2 are there, each in a process of its own, and so is frame 1.
    #[test]
    fn check_14_the_constellation_makes_nothing_with_a_number_that_is_there() {
        use ScriptToConstellationMessage::{ScriptLoadedURLInIFrame, ScriptNewIFrame};
        let records = [ProcessRecord::quiet("one"), ProcessRecord::quiet("two")];
        let (one, _script_one, _hang_one) = event_loop_of(records[0].clone());
        let (two, _script_two, _hang_two) = event_loop_of(records[1].clone());
        let is_dropped = |message: &ScriptToConstellationMessage| {
            let event_loop_of = |named| {
                if named == page(1) {
                    Some(&one)
                } else if named == page(2) {
                    Some(&two)
                } else {
                    None
                }
            };
            uses_a_number_again(message, event_loop_of, |context| context == frame(1))
        };

        // A new page in a new frame, and one in a frame that is there.
        assert!(!is_dropped(&ScriptNewIFrame(load(1, 2, 3))));
        assert!(!is_dropped(&ScriptLoadedURLInIFrame(load(1, 1, 3))));
        assert_eq!(records[0].refused(), 0);

        let again = [
            ScriptNewIFrame(load(1, 2, 1)),
            ScriptNewIFrame(load(1, 2, 2)),
            ScriptNewIFrame(load(1, 1, 3)),
            ScriptLoadedURLInIFrame(load(1, 1, 1)),
            ScriptLoadedURLInIFrame(load(1, 1, 2)),
        ];
        for (before, message) in again.iter().enumerate() {
            assert!(is_dropped(message), "{message:?}");
            assert_eq!(records[0].refused(), before + 1, "{message:?}");
        }
        assert_eq!(records[1].refused(), 0, "only the sender is blamed");

        // The page that the frame is in is gone: there is nobody to blame.
        assert!(is_dropped(&ScriptNewIFrame(load(9, 2, 1))));
        assert_eq!(records[0].refused(), again.len());
    }
}
