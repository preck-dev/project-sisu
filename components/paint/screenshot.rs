/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::RefCell;
use std::rc::Rc;

use embedder_traits::ScreenshotCaptureError;
use euclid::{Point2D, Size2D};
use image::RgbaImage;
use log::error;
use rustc_hash::{FxHashMap, FxHashSet};
use servo_base::Epoch;
use servo_base::id::{PipelineId, WebViewId};
use servo_constellation_traits::EmbedderToConstellationMessage;
use webrender_api::units::{DeviceIntRect, DeviceRect};

use crate::paint::{PendingCallbacks, RepaintReason};
use crate::painter::Painter;

pub(crate) struct ScreenshotRequest {
    webview_id: WebViewId,
    rect: Option<DeviceRect>,
    callback: Box<dyn FnOnce(Result<RgbaImage, ScreenshotCaptureError>) + 'static>,
    phase: ScreenshotRequestPhase,
}

/// What the display lists that have arrived mean for a request that waits for them.
#[derive(Debug, PartialEq)]
enum DisplayLists {
    /// All of them are here.
    Arrived,
    /// Some are still on their way.
    Awaited,
    /// One is missing from a pipeline that has left the frame tree. It may never come: such a
    /// page no longer draws, and the first process drops what a content process still sends for
    /// it. The pages of the `WebView` have to be asked again (issue #1395).
    Outdated,
}

fn display_lists(
    expected_epochs: &FxHashMap<PipelineId, Epoch>,
    left_pipelines: &FxHashSet<PipelineId>,
    epoch_of: impl Fn(PipelineId) -> Option<Epoch>,
) -> DisplayLists {
    let mut result = DisplayLists::Arrived;
    for (pipeline_id, expected_epoch) in expected_epochs {
        if epoch_of(*pipeline_id).is_some_and(|epoch| epoch >= *expected_epoch) {
            continue;
        }
        if left_pipelines.contains(pipeline_id) {
            return DisplayLists::Outdated;
        }
        result = DisplayLists::Awaited;
    }
    result
}

/// Screenshots requests happen in three phases:
#[derive(PartialEq)]
pub(crate) enum ScreenshotRequestPhase {
    /// A request is sent to the Constellation, asking each Pipeline in a WebView,
    /// to report the display list epoch to render for the screenshot. Each Pipeline
    /// will wait to send an epoch that happens after the Pipeline is ready in a
    /// variety of ways:
    ///
    ///  - The `load` event has fired.
    ///  - All render blocking elements are no longer blocking the rendering.
    ///  - All images are loaded and displayed.
    ///  - All web fonts are loaded.
    ///  - The `reftest-wait` and `test-wait` classes have been removed from the root element.
    ///  - The rendering is up-to-date
    ///
    /// When all Pipelines have reported this epoch to the Constellation it sends a
    /// ScreenshotReadinessResponse back to the renderer.
    ConstellationRequest,
    /// The renderer has received the ScreenshotReadinessReponse from the Constellation
    /// and is now waiting for all display lists to be received from the Pipelines and
    /// sent to WebRender. If one of them is missing from a Pipeline that has left the frame
    /// tree, the request goes back to [`Self::ConstellationRequest`].
    WaitingOnPipelineDisplayLists(Rc<FxHashMap<PipelineId, Epoch>>),
    /// Once the renderer has received all of the Pipeline display lists necessary to take
    /// the screenshot and uploaded them to WebRender, it waits for an appropriate frame to
    /// be ready. Currently this just waits for the [`FrameDelayer`] to stop delaying frames
    /// and for there to be no pending WebRender frames (ones sent to WebRender that are not
    /// ready yet). Once that happens, and a potential extra repaint is triggered, the renderer
    /// will take the screenshot and fufill the request.
    WaitingOnFrame,
}

pub(crate) struct ScreenshotTaker {
    /// A vector of pending screenshots to be taken. These will be resolved once the
    /// pages have finished loading all content and the rendering reflects the finished
    /// state. See [`ScreenshotRequestPhase`] for more information.
    requests: RefCell<Vec<ScreenshotRequest>>,
    /// Where the callbacks of answered requests wait to be called.
    pending_callbacks: PendingCallbacks,
}

impl ScreenshotTaker {
    pub(crate) fn new(pending_callbacks: PendingCallbacks) -> Self {
        Self {
            requests: Default::default(),
            pending_callbacks,
        }
    }

    /// Fails the pending requests for the removed `WebView` with `webview_id`, which would
    /// otherwise never be answered.
    pub(crate) fn fail_requests_for_removed_webview(&self, webview_id: WebViewId) {
        for screenshot_request in self
            .requests
            .borrow_mut()
            .extract_if(.., |screenshot_request| {
                screenshot_request.webview_id == webview_id
            })
        {
            self.pending_callbacks.borrow_mut().push(Box::new(move || {
                (screenshot_request.callback)(Err(ScreenshotCaptureError::WebViewDoesNotExist))
            }));
        }
    }

    /// Fails every pending request: WebRender draws no more (#968).
    pub(crate) fn fail_all_requests(&self) {
        for screenshot_request in self.requests.borrow_mut().drain(..) {
            self.fail_new_request(screenshot_request.callback);
        }
    }

    /// Fails a request that is made when WebRender draws no more.
    pub(crate) fn fail_new_request(
        &self,
        callback: Box<dyn FnOnce(Result<RgbaImage, ScreenshotCaptureError>) + 'static>,
    ) {
        self.pending_callbacks.borrow_mut().push(Box::new(move || {
            callback(Err(ScreenshotCaptureError::DrawingStopped))
        }));
    }

    pub(crate) fn request_screenshot(
        &self,
        webview_id: WebViewId,
        rect: Option<DeviceRect>,
        callback: Box<dyn FnOnce(Result<RgbaImage, ScreenshotCaptureError>) + 'static>,
    ) {
        self.requests.borrow_mut().push(ScreenshotRequest {
            webview_id,
            rect,
            callback,
            phase: ScreenshotRequestPhase::ConstellationRequest,
        });
    }

    pub(crate) fn handle_screenshot_readiness_reply(
        &self,
        webview_id: WebViewId,
        expected_epochs: FxHashMap<PipelineId, Epoch>,
        renderer: &Painter,
    ) {
        let expected_epochs = Rc::new(expected_epochs);

        for screenshot_request in self.requests.borrow_mut().iter_mut() {
            if screenshot_request.webview_id != webview_id ||
                screenshot_request.phase != ScreenshotRequestPhase::ConstellationRequest
            {
                continue;
            }
            screenshot_request.phase =
                ScreenshotRequestPhase::WaitingOnPipelineDisplayLists(expected_epochs.clone());
        }

        // Maybe when the message is received, the renderer already has the all of the necessary
        // display lists from the Pipelines. In that case, the renderer should move immediately
        // to the next phase of the screenshot state machine.
        self.prepare_screenshot_requests_for_render(renderer);
    }

    pub(crate) fn prepare_screenshot_requests_for_render(&self, renderer: &Painter) {
        let mut any_became_ready = false;
        let mut to_ask_again = Vec::new();

        for screenshot_request in self.requests.borrow_mut().iter_mut() {
            let ScreenshotRequestPhase::WaitingOnPipelineDisplayLists(pipelines) =
                &screenshot_request.phase
            else {
                continue;
            };

            let Some(webview) = renderer.webview_renderer(screenshot_request.webview_id) else {
                continue;
            };

            match display_lists(pipelines, &webview.left_pipelines, |pipeline_id| {
                webview
                    .pipelines
                    .get(&pipeline_id)
                    .and_then(|pipeline| pipeline.display_list_epoch)
            }) {
                DisplayLists::Arrived => {
                    screenshot_request.phase = ScreenshotRequestPhase::WaitingOnFrame;
                    any_became_ready = true;
                },
                DisplayLists::Awaited => {},
                DisplayLists::Outdated => {
                    screenshot_request.phase = ScreenshotRequestPhase::ConstellationRequest;
                    to_ask_again.push(screenshot_request.webview_id);
                },
            }
        }

        for webview_id in to_ask_again {
            renderer.send_to_constellation(
                EmbedderToConstellationMessage::RequestScreenshotReadiness(webview_id),
            );
        }

        // If there are now screenshots waiting on a frame, and there are no pending frames,
        // immediately trigger a repaint so that screenshots can be taken when the repaint
        // is done.
        if any_became_ready {
            self.maybe_trigger_paint_for_screenshot(renderer);
        }
    }

    pub(crate) fn maybe_trigger_paint_for_screenshot(&self, renderer: &Painter) {
        if renderer.has_pending_frames() {
            return;
        }

        if self.requests.borrow().iter().any(|screenshot_request| {
            matches!(
                screenshot_request.phase,
                ScreenshotRequestPhase::WaitingOnFrame
            )
        }) {
            renderer.set_needs_repaint(RepaintReason::ReadyForScreenshot);
        }
    }

    pub(crate) fn maybe_take_screenshots(&self, renderer: &Painter) {
        if renderer.has_pending_frames() {
            return;
        }

        let mut requests = self.requests.borrow_mut();
        if requests.is_empty() {
            return;
        }

        // TODO: This can eventually just be `extract_if`. We need to have ownership
        // of the ScreenshotRequest in order to call the `FnOnce` callabck.
        let screenshots = requests.drain(..);
        *requests = screenshots
            .filter_map(|screenshot_request| {
                if !matches!(
                    screenshot_request.phase,
                    ScreenshotRequestPhase::WaitingOnFrame
                ) {
                    return Some(screenshot_request);
                }

                let Some(webview_renderer) =
                    renderer.webview_renderer(screenshot_request.webview_id)
                else {
                    let callback = screenshot_request.callback;
                    self.pending_callbacks.borrow_mut().push(Box::new(move || {
                        callback(Err(ScreenshotCaptureError::WebViewDoesNotExist))
                    }));
                    return None;
                };

                let viewport_rect = webview_renderer.rect.to_i32();
                let viewport_size = viewport_rect.size();
                let rect = screenshot_request.rect.map_or(viewport_rect, |rect| {
                    // We need to convert to the bottom-left origin coordinate
                    // system used by OpenGL
                    // If dpi > 1, y can be computed to be -1 due to rounding issue, resulting in panic.
                    // https://github.com/servo/servo/issues/39306#issuecomment-3342204869
                    let x = rect.min.x as i32;
                    let y = 0.max(
                        (viewport_size.height as f32 - rect.min.y - rect.size().height) as i32,
                    );
                    let w = (rect.size().width as i32).min(viewport_size.width - x);
                    let h = (rect.size().height as i32).min(viewport_size.height - y);

                    DeviceIntRect::from_origin_and_size(Point2D::new(x, y), Size2D::new(w, h))
                });
                if let Err(error) = renderer.rendering_context.make_current() {
                    error!("Failed to make the rendering context current: {error:?}");
                }
                let image = renderer.rendering_context.read_to_image(rect);
                // What was read from a lost device is no picture of the page. The request
                // waits for the new device, or for the end of drawing.
                if renderer.device_is_lost(gleam::gl::NO_ERROR) {
                    return Some(screenshot_request);
                }
                let callback = screenshot_request.callback;
                let result = image.ok_or(ScreenshotCaptureError::CouldNotReadImage);
                self.pending_callbacks
                    .borrow_mut()
                    .push(Box::new(move || callback(result)));
                None
            })
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use rustc_hash::{FxHashMap, FxHashSet};
    use servo_base::Epoch;
    use servo_base::id::{PipelineId, PipelineNamespaceId, TEST_PIPELINE_ID, TEST_PIPELINE_INDEX};

    use super::{DisplayLists, display_lists};
    use crate::webview_renderer::note_frame_tree_change;

    fn pipelines() -> [PipelineId; 2] {
        let frame = PipelineId {
            namespace_id: PipelineNamespaceId(1),
            index: TEST_PIPELINE_INDEX,
        };
        [TEST_PIPELINE_ID, frame]
    }

    #[test]
    fn a_screenshot_waits_for_the_display_list_of_a_page_that_is_shown() {
        let [page, frame] = pipelines();
        let expected = FxHashMap::from_iter([(page, Epoch(2)), (frame, Epoch(5))]);
        let left = FxHashSet::default();
        let with_frame_at = |frame_epoch: Option<Epoch>| {
            let epoch_of = |id| {
                if id == page {
                    Some(Epoch(2))
                } else {
                    frame_epoch
                }
            };
            display_lists(&expected, &left, epoch_of)
        };
        assert_eq!(with_frame_at(None), DisplayLists::Awaited);
        assert_eq!(with_frame_at(Some(Epoch(4))), DisplayLists::Awaited);
        assert_eq!(with_frame_at(Some(Epoch(5))), DisplayLists::Arrived);
        assert_eq!(with_frame_at(Some(Epoch(6))), DisplayLists::Arrived);
    }

    #[test]
    fn a_screenshot_does_not_wait_for_a_page_that_was_left() {
        let [page, frame] = pipelines();
        let expected = FxHashMap::from_iter([(page, Epoch(2)), (frame, Epoch(5))]);
        let left = FxHashSet::from_iter([frame]);
        assert_eq!(
            display_lists(&expected, &left, |_| Some(Epoch(4))),
            DisplayLists::Outdated
        );
        // Also while another page is still awaited.
        assert_eq!(
            display_lists(&expected, &left, |_| None),
            DisplayLists::Outdated
        );
        // What has arrived from the page that was left is as good as before.
        assert_eq!(
            display_lists(&expected, &left, |_| Some(Epoch(5))),
            DisplayLists::Arrived
        );
    }

    #[test]
    fn a_page_is_left_from_when_the_frame_tree_drops_it_until_it_is_back() {
        let [page, frame] = pipelines();
        let both = FxHashSet::from_iter([page, frame]);
        let page_only = FxHashSet::from_iter([page]);
        let mut left = FxHashSet::default();

        note_frame_tree_change(&mut left, &both, &page_only);
        assert_eq!(left, FxHashSet::from_iter([frame]));
        note_frame_tree_change(&mut left, &page_only, &page_only);
        assert_eq!(left, FxHashSet::from_iter([frame]));
        note_frame_tree_change(&mut left, &page_only, &both);
        assert!(left.is_empty());
    }
}
