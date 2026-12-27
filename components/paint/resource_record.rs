// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The images and display lists that a painter's WebRender holds, so that a new WebRender can
//! be given them again after the graphics device is lost (#1416). Content processes send
//! nothing again. Fonts are kept by [`crate::font_resources::KnownFonts`].
//!
//! The bytes of images are shared with WebRender; the display lists are a second copy.

use paint_api::{WebRenderExternalImageIdManager, WebRenderImageHandlerType};
use rustc_hash::FxHashMap;
use webrender::Transaction;
use webrender_api::{BuiltDisplayList, Epoch, ImageData, ImageDescriptor, ImageKey, PipelineId};

#[derive(Default)]
pub(crate) struct ResourceRecord {
    /// Each image as it was last added or updated; of an animated one, the frame that shows.
    images: FxHashMap<ImageKey, (ImageDescriptor, ImageData)>,
    /// The last display list of each pipeline.
    display_lists: FxHashMap<PipelineId, (Epoch, BuiltDisplayList)>,
}

impl ResourceRecord {
    pub(crate) fn set_image(&mut self, key: ImageKey, desc: ImageDescriptor, data: ImageData) {
        self.images.insert(key, (desc, data));
    }

    /// An update of an image that was not added is no image for WebRender either.
    pub(crate) fn update_image(&mut self, key: ImageKey, desc: ImageDescriptor, data: ImageData) {
        if let Some(image) = self.images.get_mut(&key) {
            *image = (desc, data);
        }
    }

    pub(crate) fn delete_image(&mut self, key: ImageKey) {
        self.images.remove(&key);
    }

    pub(crate) fn set_display_list(
        &mut self,
        pipeline: PipelineId,
        epoch: Epoch,
        list: BuiltDisplayList,
    ) {
        self.display_lists.insert(pipeline, (epoch, list));
    }

    pub(crate) fn remove_display_list(&mut self, pipeline: PipelineId) {
        self.display_lists.remove(&pipeline);
    }

    pub(crate) fn take_display_list(
        &mut self,
        pipeline: PipelineId,
    ) -> Option<(Epoch, BuiltDisplayList)> {
        self.display_lists.remove(&pipeline)
    }

    /// The images alone, for a further painter of the same id.
    pub(crate) fn without_display_lists(&self) -> Self {
        Self {
            images: self.images.clone(),
            display_lists: Default::default(),
        }
    }

    /// Whether an image is a texture on the graphics device itself that a new device would not
    /// have: a video that is drawn with GL, or a WebGL canvas unless it may be done without: WebGL
    /// outlives the renewal, or its pages are told of a loss. The record cannot bring such a
    /// picture to a new device.
    pub(crate) fn has_images_left_behind(
        &self,
        ids: &WebRenderExternalImageIdManager,
        without_webgl: bool,
    ) -> bool {
        self.images.values().any(|(_, data)| {
            let ImageData::External(image) = data else {
                return false;
            };
            match ids.get(&image.id) {
                Some(WebRenderImageHandlerType::WebGl) => !without_webgl,
                Some(WebRenderImageHandlerType::Media) => true,
                _ => false,
            }
        })
    }

    /// Gives a new WebRender the images, and then the display lists that show them.
    pub(crate) fn replay(&self) -> Transaction {
        let mut transaction = Transaction::new();
        for (key, (desc, data)) in &self.images {
            transaction.add_image(*key, *desc, data.clone(), None);
        }
        for (pipeline, (epoch, list)) in &self.display_lists {
            transaction.set_display_list(*epoch, (*pipeline, list.clone()));
        }
        transaction
    }
}
