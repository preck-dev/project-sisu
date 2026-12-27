/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use paint_api::{PaintMessage, PaintProxy};
use servo_base::id::PainterId;
use webrender_api::{DocumentId, FramePublishId, FrameReadyParams};

use crate::drawing::DrawingWatch;

#[derive(Clone)]
pub(crate) struct RenderNotifier {
    painter_id: PainterId,
    /// Which of the painter's WebRender instances this reports for.
    generation: u32,
    paint_proxy: PaintProxy,
    /// The render backend owns a notifier, so this hears of its end (#968).
    drawing: DrawingWatch,
}

impl RenderNotifier {
    pub(crate) fn new(
        painter_id: PainterId,
        generation: u32,
        paint_proxy: PaintProxy,
        drawing: DrawingWatch,
    ) -> RenderNotifier {
        RenderNotifier {
            painter_id,
            generation,
            paint_proxy,
            drawing,
        }
    }
}

impl Drop for RenderNotifier {
    fn drop(&mut self) {
        self.drawing.end_if_panicking();
    }
}

impl webrender_api::RenderNotifier for RenderNotifier {
    fn clone(&self) -> Box<dyn webrender_api::RenderNotifier> {
        Box::new(RenderNotifier::new(
            self.painter_id,
            self.generation,
            self.paint_proxy.clone(),
            self.drawing.clone(),
        ))
    }

    fn wake_up(&self, _composite_needed: bool) {}

    fn new_frame_ready(
        &self,
        document_id: DocumentId,
        _: FramePublishId,
        frame_ready_params: &FrameReadyParams,
    ) {
        log::trace!("A frame of {document_id:?} is ready.");
        self.paint_proxy.send(PaintMessage::NewWebRenderFrameReady(
            self.painter_id,
            document_id,
            frame_ready_params.render,
            self.generation,
        ));
    }
}

#[cfg(test)]
mod tests {
    use embedder_traits::EventLoopWaker;
    use paint_api::CrossProcessPaintApi;

    use super::*;

    struct NoWake;

    impl EventLoopWaker for NoWake {
        fn clone_box(&self) -> Box<dyn EventLoopWaker> {
            Box::new(NoWake)
        }

        fn wake(&self) {}
    }

    #[test]
    fn a_render_backend_that_panics_ends_drawing() {
        let drawing = DrawingWatch::new(Box::new(NoWake));
        let (sender, _receiver) = crossbeam_channel::unbounded();
        let paint_proxy = PaintProxy {
            sender,
            cross_process_paint_api: CrossProcessPaintApi::dummy(),
            event_loop_waker: Box::new(NoWake),
        };
        // The render backend owns a notifier, so its panic drops one.
        let notifier = RenderNotifier::new(PainterId::next(), 0, paint_proxy, drawing.clone());
        let thread = std::thread::spawn(move || {
            let _notifier = notifier;
            panic!("the render backend ends");
        });
        assert!(thread.join().is_err());
        assert!(drawing.has_ended());
    }
}
