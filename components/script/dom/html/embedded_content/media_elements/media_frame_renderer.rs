/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};

use euclid::default::Size2D;
use layout_api::MediaFrame;
use media::{GLPlayerMsg, GLPlayerMsgForward, WindowGLContext};
use paint_api::{CrossProcessPaintApi, ImageUpdate, SerializableImageData};
use pixels::RasterImage;
use servo_base::generic_channel::{GenericCallback, GenericSharedMemory};
use servo_base::id::WebViewId;
use servo_media::player::video::{VideoFrame, VideoFrameRenderer};
use webrender_api::{
    ExternalImageData, ExternalImageId, ExternalImageType, ImageBufferKind, ImageDescriptor,
    ImageDescriptorFlags, ImageFormat, ImageKey,
};

use crate::dom::html::htmlmediaelement::HeldPicture;
use crate::tasks::task_source::SendableTaskSource;

#[derive(MallocSizeOf, PartialEq)]
enum FrameStatus {
    Locked,
    Unlocked,
}

#[derive(MallocSizeOf)]
pub(crate) struct FrameHolder(FrameStatus, VideoFrame);

impl FrameHolder {
    fn new(frame: VideoFrame) -> FrameHolder {
        FrameHolder(FrameStatus::Unlocked, frame)
    }

    fn lock(&mut self) {
        if self.0 == FrameStatus::Unlocked {
            self.0 = FrameStatus::Locked;
        };
    }

    fn unlock(&mut self) {
        if self.0 == FrameStatus::Locked {
            self.0 = FrameStatus::Unlocked;
        };
    }

    fn set(&mut self, new_frame: VideoFrame) {
        if self.0 == FrameStatus::Unlocked {
            self.1 = new_frame
        };
    }

    fn get(&self) -> (u32, Size2D<i32>, usize) {
        if self.0 == FrameStatus::Locked {
            (
                self.1.get_texture_id(),
                Size2D::new(self.1.get_width(), self.1.get_height()),
                0,
            )
        } else {
            unreachable!();
        }
    }

    pub(crate) fn get_frame(&self) -> VideoFrame {
        self.1.clone()
    }
}

#[derive(MallocSizeOf)]
pub(crate) struct MediaFrameRenderer {
    webview_id: WebViewId,
    /// Set while the tab of the element is hidden.
    #[conditional_malloc_size_of]
    webview_hidden: Arc<AtomicBool>,
    player_id: Option<usize>,
    #[conditional_malloc_size_of]
    glplayer_id: Arc<RwLock<Option<u64>>>,
    paint_api: CrossProcessPaintApi,
    player_context: WindowGLContext,
    current_frame: Option<MediaFrame>,
    old_frame: Option<ImageKey>,
    very_old_frame: Option<ImageKey>,
    current_frame_holder: Option<FrameHolder>,
    /// <https://html.spec.whatwg.org/multipage/#poster-frame>
    poster_frame: Option<MediaFrame>,
    /// Holds pictures back while a new player is catching up.
    held: HeldPicture<VideoFrame>,
    /// The picture that was to be presented when a video frame last asked for layout. A later
    /// frame of the same picture reaches the screen without it. Forgotten whenever the show
    /// poster flag is set, as layout may have been run for another picture in between.
    /// Kept here and not in the element, whose size is watched.
    frame_laid_out: Option<ImageKey>,
}

impl MediaFrameRenderer {
    pub(crate) fn new(
        webview_id: WebViewId,
        paint_api: CrossProcessPaintApi,
        player_context: WindowGLContext,
        webview_hidden: Arc<AtomicBool>,
    ) -> Self {
        Self {
            webview_id,
            webview_hidden,
            player_id: None,
            glplayer_id: Arc::new(RwLock::new(None)),
            paint_api,
            player_context,
            current_frame: None,
            old_frame: None,
            very_old_frame: None,
            current_frame_holder: None,
            poster_frame: None,
            held: Default::default(),
            frame_laid_out: None,
        }
    }

    pub(crate) fn replace_frame_laid_out(&mut self, key: Option<ImageKey>) -> Option<ImageKey> {
        std::mem::replace(&mut self.frame_laid_out, key)
    }

    pub(crate) fn current_frame(&self) -> Option<MediaFrame> {
        self.current_frame
    }

    pub(crate) fn poster_frame(&self) -> Option<MediaFrame> {
        self.poster_frame
    }

    pub(crate) fn current_frame_holder(&self) -> Option<&FrameHolder> {
        self.current_frame_holder.as_ref()
    }

    pub(crate) fn setup(
        &mut self,
        player_id: usize,
        task_source: SendableTaskSource,
        weak_video_renderer: Weak<Mutex<MediaFrameRenderer>>,
    ) {
        self.player_id = Some(player_id);
        let glplayer_id = self.glplayer_id.clone();
        let callback = GenericCallback::new(move |message| {
            let message = message.unwrap();
            let weak_video_renderer = weak_video_renderer.clone();

            let glplayer_id = glplayer_id.clone();
            task_source.queue(task!(handle_glplayer_message: move || {
                trace!("GLPlayer message {:?}", message);

                let Some(video_renderer) = weak_video_renderer.upgrade() else {
                    return;
                };

                match message {
                    GLPlayerMsgForward::Lock(sender) => {
                        if let Some(holder) = video_renderer
                            .lock()
                            .unwrap()
                            .current_frame_holder
                            .as_mut() {
                                holder.lock();
                                // The player may be gone by now.
                                let _ = sender.send(holder.get());
                            };
                    },
                    GLPlayerMsgForward::Unlock() => {
                        if let Some(holder) = video_renderer
                            .lock()
                            .unwrap()
                            .current_frame_holder
                            .as_mut() { holder.unlock() }
                    },
                    GLPlayerMsgForward::PlayerId(id) => {
                        let mut glplayer_id = glplayer_id.write().unwrap();
                        if let Some(already_set_id) = *glplayer_id {
                            error!("Player id already set to {already_set_id} will be replaced with {id}");
                        }
                        *glplayer_id = Some(id);
                    },
                }
            }));
        })
        .expect("Could not create callback");

        if let Some(glplayer_thread_sender) = &self.player_context.glplayer_thread_sender &&
            let Err(error) = glplayer_thread_sender.send(GLPlayerMsg::RegisterPlayer(callback))
        {
            warn!("Could not register with the player thread: {error}");
        }
    }

    fn forget_player(&mut self) {
        self.player_id = None;
        self.held = Default::default();

        if let Some(glplayer_id) = self.glplayer_id.write().unwrap().take() {
            self.player_context
                .send(GLPlayerMsg::UnregisterPlayer(glplayer_id));
        }
    }

    /// Whether the picture can stay when the player goes. A texture belongs to the player.
    pub(crate) fn has_picture_to_keep(&self) -> bool {
        self.current_frame_holder
            .as_ref()
            .is_some_and(|holder| !holder.get_frame().is_gl_texture())
    }

    /// The player goes, and the last picture stays.
    pub(crate) fn detach(&mut self) {
        if !self.has_picture_to_keep() {
            self.reset();
            return;
        }
        self.forget_player();
        let updates: smallvec::SmallVec<[ImageUpdate; 1]> = self
            .old_frame
            .take()
            .into_iter()
            .chain(self.very_old_frame.take())
            .map(ImageUpdate::DeleteImage)
            .collect();
        if !updates.is_empty() {
            self.paint_api
                .update_images(self.webview_id.into(), updates.into_iter().collect());
        }
    }

    pub(crate) fn freeze(&mut self) {
        self.held.freeze();
    }

    /// The new player is told to seek: what it has drawn so far must not be shown.
    pub(crate) fn set_aside_pending_picture(&mut self) {
        self.held.set_aside_pending();
    }

    /// The seek cannot be done, and the new player's first picture is the one to show.
    pub(crate) fn take_back_set_aside_picture(&mut self) {
        self.held.take_back_set_aside();
    }

    pub(crate) fn thaw(&mut self) {
        if let Some(frame) = self.held.thaw() {
            self.render(frame);
        }
    }

    pub(crate) fn reset(&mut self) {
        self.forget_player();

        self.current_frame_holder = None;

        let mut updates = smallvec::smallvec![];

        if let Some(current_frame) = self.current_frame.take() {
            updates.push(ImageUpdate::DeleteImage(current_frame.image_key));
        }

        if let Some(old_image_key) = self.old_frame.take() {
            updates.push(ImageUpdate::DeleteImage(old_image_key));
        }

        if let Some(very_old_image_key) = self.very_old_frame.take() {
            updates.push(ImageUpdate::DeleteImage(very_old_image_key));
        }

        if !updates.is_empty() {
            self.paint_api
                .update_images(self.webview_id.into(), updates);
        }
    }

    pub(crate) fn set_poster_frame(&mut self, image: Option<Arc<RasterImage>>) {
        self.poster_frame = image.and_then(|image| {
            image.id.map(|image_key| MediaFrame {
                image_key,
                width: image.metadata.width as i32,
                height: image.metadata.height as i32,
                load_time: image.load_time,
            })
        });
    }
}

impl Drop for MediaFrameRenderer {
    fn drop(&mut self) {
        self.reset();
    }
}

impl VideoFrameRenderer for MediaFrameRenderer {
    fn is_hidden(&self) -> bool {
        self.webview_hidden.load(Ordering::Relaxed)
    }

    fn render(&mut self, frame: VideoFrame) {
        if self.player_id.is_none() ||
            (frame.is_gl_texture() && self.glplayer_id.read().unwrap().is_none())
        {
            return;
        }

        let Some(frame) = self.held.offer(frame) else {
            return;
        };

        let mut updates = smallvec::smallvec![];

        if let Some(old_image_key) =
            std::mem::replace(&mut self.very_old_frame, self.old_frame.take())
        {
            updates.push(ImageUpdate::DeleteImage(old_image_key));
        }

        let descriptor = ImageDescriptor::new(
            frame.get_width(),
            frame.get_height(),
            ImageFormat::BGRA8,
            ImageDescriptorFlags::empty(),
        );

        match &mut self.current_frame {
            Some(current_frame)
                if current_frame.width == frame.get_width() &&
                    current_frame.height == frame.get_height() =>
            {
                if !frame.is_gl_texture() {
                    updates.push(ImageUpdate::UpdateImage(
                        current_frame.image_key,
                        descriptor,
                        SerializableImageData::Raw(GenericSharedMemory::from_arc_vec(
                            frame.get_data(),
                        )),
                        None,
                    ));
                }

                self.current_frame_holder
                    .get_or_insert_with(|| FrameHolder::new(frame.clone()))
                    .set(frame);

                if let Some(old_image_key) = self.old_frame.take() {
                    updates.push(ImageUpdate::DeleteImage(old_image_key));
                }
            },
            Some(current_frame) => {
                self.old_frame = Some(current_frame.image_key);

                let Some(new_image_key) =
                    self.paint_api.generate_image_key_blocking(self.webview_id)
                else {
                    return;
                };

                /* update current_frame */
                current_frame.image_key = new_image_key;
                current_frame.width = frame.get_width();
                current_frame.height = frame.get_height();

                // FIXME: This code is duplicated below this branch
                let image_data = self
                    .glplayer_id
                    .read()
                    .unwrap()
                    .filter(|_| frame.is_gl_texture())
                    .map(|glplayer_id| {
                        let texture_target = if frame.is_external_oes() {
                            ImageBufferKind::TextureExternal
                        } else {
                            ImageBufferKind::Texture2D
                        };

                        SerializableImageData::External(ExternalImageData {
                            id: ExternalImageId(glplayer_id),
                            channel_index: 0,
                            image_type: ExternalImageType::TextureHandle(texture_target),
                            normalized_uvs: false,
                        })
                    })
                    .unwrap_or_else(|| {
                        SerializableImageData::Raw(GenericSharedMemory::from_arc_vec(
                            frame.get_data(),
                        ))
                    });

                self.current_frame_holder
                    .get_or_insert_with(|| FrameHolder::new(frame.clone()))
                    .set(frame);

                updates.push(ImageUpdate::AddImage(
                    new_image_key,
                    descriptor,
                    image_data,
                    false,
                ));
            },
            None => {
                let Some(image_key) = self.paint_api.generate_image_key_blocking(self.webview_id)
                else {
                    return;
                };

                self.current_frame = Some(MediaFrame {
                    image_key,
                    width: frame.get_width(),
                    height: frame.get_height(),
                    load_time: None,
                });

                let image_data = self
                    .glplayer_id
                    .read()
                    .unwrap()
                    .filter(|_| frame.is_gl_texture())
                    .map(|glplayer_id| {
                        let texture_target = if frame.is_external_oes() {
                            ImageBufferKind::TextureExternal
                        } else {
                            ImageBufferKind::Texture2D
                        };

                        SerializableImageData::External(ExternalImageData {
                            id: ExternalImageId(glplayer_id),
                            channel_index: 0,
                            image_type: ExternalImageType::TextureHandle(texture_target),
                            normalized_uvs: false,
                        })
                    })
                    .unwrap_or_else(|| {
                        SerializableImageData::Raw(GenericSharedMemory::from_arc_vec(
                            frame.get_data(),
                        ))
                    });

                self.current_frame_holder = Some(FrameHolder::new(frame));

                updates.push(ImageUpdate::AddImage(
                    image_key, descriptor, image_data, false,
                ));
            },
        }
        self.paint_api
            .update_images(self.webview_id.into(), updates);
    }
}
