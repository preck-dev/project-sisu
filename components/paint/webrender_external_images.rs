/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::rc::Rc;

use euclid::default::Size2D;
use log::debug;
use paint_api::rendering_context::RenderingContext;
use paint_api::{ExternalImageSource, WebRenderExternalImageApi};
use rustc_hash::FxHashMap;
use servo_canvas_traits::webgl::{WebGLContextId, WebGLThreads};
use surfman::chains::{SwapChainAPI, SwapChains, SwapChainsAPI};
use surfman::{Device, SurfaceTexture};
use webgl::webgl_thread::WebGLContextBusyMap;

/// Bridge between the webrender::ExternalImage callbacks and the WebGLThreads.
pub struct WebGLExternalImages {
    webgl_threads: WebGLThreads,
    rendering_context: Rc<dyn RenderingContext>,
    swap_chains: SwapChains<WebGLContextId, Device>,
    busy_webgl_context_map: WebGLContextBusyMap,
    locked_front_buffers: FxHashMap<WebGLContextId, SurfaceTexture>,
}

impl WebGLExternalImages {
    pub fn new(
        webgl_threads: WebGLThreads,
        rendering_context: Rc<dyn RenderingContext>,
        swap_chains: SwapChains<WebGLContextId, Device>,
        busy_webgl_context_map: WebGLContextBusyMap,
    ) -> Self {
        Self {
            webgl_threads,
            rendering_context,
            swap_chains,
            busy_webgl_context_map,
            locked_front_buffers: FxHashMap::default(),
        }
    }

    fn lock_swap_chain(&mut self, id: WebGLContextId) -> Option<(u32, Size2D<i32>)> {
        debug!("... locking chain {:?}", id);

        {
            let mut busy_webgl_context_map = self.busy_webgl_context_map.write();
            *busy_webgl_context_map.entry(id).or_default() += 1;
        }

        let front_buffer = self.swap_chains.get(id)?.take_surface()?;
        let (surface_texture, gl_texture, size) =
            self.rendering_context.create_texture(front_buffer)?;
        self.locked_front_buffers.insert(id, surface_texture);

        Some((gl_texture, size))
    }

    fn unlock_swap_chain(&mut self, id: WebGLContextId) -> Option<()> {
        debug!("... unlocked chain {:?}", id);

        if let Some(locked_front_buffer) = self.locked_front_buffers.remove(&id) &&
            let Some(locked_front_buffer) =
                self.rendering_context.destroy_texture(locked_front_buffer)
        {
            self.swap_chains
                .get(id)
                .expect("Should always have a SwapChain for a busy WebGLContext")
                .recycle_surface(locked_front_buffer);
        }

        {
            let mut busy_webgl_context_map = self.busy_webgl_context_map.write();
            *busy_webgl_context_map.entry(id).or_insert(1) -= 1;
        }

        let _ = self.webgl_threads.finished_rendering_to_context(id);

        Some(())
    }
}

/// WebRender can panic between locking a picture and unlocking it, on a lost device. The pictures
/// that are still locked are given back with it: a window that is renewed has the same WebGL
/// contexts, which would otherwise stay busy and keep their pictures.
impl Drop for WebGLExternalImages {
    fn drop(&mut self) {
        let locked: Vec<_> = self.locked_front_buffers.keys().copied().collect();
        for id in locked {
            self.unlock_swap_chain(id);
        }
    }
}

impl WebRenderExternalImageApi for WebGLExternalImages {
    fn lock(&mut self, id: u64) -> (ExternalImageSource<'_>, Size2D<i32>) {
        let (texture_id, size) = self.lock_swap_chain(WebGLContextId(id)).unwrap_or_default();
        (ExternalImageSource::NativeTexture(texture_id), size)
    }

    fn unlock(&mut self, id: u64) {
        self.unlock_swap_chain(WebGLContextId(id));
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use dpi::PhysicalSize;
    use paint_api::rendering_context::SoftwareRenderingContext;
    use paint_api::{
        CrossProcessPaintApi, PainterSurfmanDetails, PainterSurfmanDetailsMap,
        WebRenderExternalImageIdManager,
    };
    use servo_base::generic_channel::channel;
    use servo_base::id::{TEST_PAINTER_ID, TEST_WEBVIEW_ID};
    use servo_canvas_traits::webgl::{GLContextAttributes, WebGLMsg, WebGLVersion};
    use webgl::WebGLComm;

    use super::*;

    #[test]
    fn a_picture_that_is_still_locked_is_given_back_with_the_images() {
        let rendering_context: Rc<dyn RenderingContext> = Rc::new(
            SoftwareRenderingContext::new(PhysicalSize::new(8, 8)).expect("a rendering context"),
        );
        let painters = PainterSurfmanDetailsMap::default();
        painters.insert(
            TEST_PAINTER_ID,
            PainterSurfmanDetails {
                connection: rendering_context.connection().expect("a connection"),
                adapter: rendering_context.adapter().expect("an adapter"),
            },
        );
        let comm = WebGLComm::new(
            CrossProcessPaintApi::dummy(),
            WebRenderExternalImageIdManager::default(),
            painters,
            |_| {},
        );
        let threads = comm.webgl_threads;
        let create = || {
            let (sender, receiver) = channel().expect("a channel");
            threads
                .0
                .send(WebGLMsg::CreateContext(
                    TEST_WEBVIEW_ID,
                    WebGLVersion::WebGL1,
                    Size2D::new(4, 4),
                    GLContextAttributes {
                        alpha: true,
                        depth: false,
                        stencil: false,
                        antialias: false,
                        premultiplied_alpha: true,
                        preserve_drawing_buffer: false,
                    },
                    sender,
                ))
                .expect("the thread is there");
            let created = receiver.recv().expect("the thread answers");
            created.expect("a context").sender.context_id()
        };

        let id = create();
        threads
            .0
            .send(WebGLMsg::SwapBuffers(vec![id], None, 0))
            .expect("the thread is there");
        // The thread has swapped once it answers what came after.
        create();

        let busy = comm.busy_webgl_context_map;
        let mut images = WebGLExternalImages::new(
            threads.clone(),
            rendering_context.clone(),
            comm.swap_chains,
            busy.clone(),
        );
        assert!(images.lock_swap_chain(id).is_some(), "a picture");
        assert_eq!(busy.read().get(&id), Some(&1));
        drop(images);
        assert_eq!(busy.read().get(&id), Some(&0));

        threads.exit();
        comm.join_handle.join().expect("the thread ends well");
    }
}
