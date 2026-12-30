/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use fonts_traits::{
    FontDataAndIndex, LocalFontIdentifier, SystemFontServiceMessage, SystemFontServiceProxySender,
};
use hashlink::LruCache;
use log::{debug, warn};
use malloc_size_of_derive::MallocSizeOf;
use paint_api::{unused_font_instance_key, unused_font_key};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{self, GenericSender};
use servo_base::id::PainterId;
use style::values::computed::font::SingleFontFamily;
use webrender_api::units::Au;
use webrender_api::{
    FontInstanceKey, FontInstanceOptions, FontInstancePlatformOptions, FontKey, FontVariation,
};

use crate::font_context::FontCacheKey;
use crate::{FontDescriptor, FontIdentifier, FontRef, FontTemplateRef, SkrifaFont};

const SYSTEM_FONT_CACHE_CAPACITY: usize = 256;

#[derive(Debug, Eq, Hash, MallocSizeOf, PartialEq)]
struct FontTemplateCacheKey {
    font_descriptor: Option<FontDescriptor>,
    family_descriptor: SingleFontFamily,
}

#[derive(MallocSizeOf)]
enum SkrifaFontCacheEntry {
    /// A cache entry exists for a particular [`FontIdentifier`], but the `skrifa::Font`
    /// for it could not be created. This typically means the font data is corrupted.
    CouldNotCreate,
    /// A cache entry exists for a [`SkrifaFont`], which may or may not be upgradeable
    /// if there are any surviving references to it elsewhere in Servo.
    Font(Weak<SkrifaFont>),
}

impl SkrifaFontCacheEntry {
    /// Returns `Some(Some(...))` when this entry can be converted into a non-weak [`SkrifaFont`]
    /// reference, `Some(None)` when the font entry represents a font that could not be created
    /// properly, and `None` when the entry is for a dropped [`SkrifaFont`].
    fn get(&self) -> Option<Option<Arc<SkrifaFont>>> {
        match self {
            Self::CouldNotCreate => Some(None),
            Self::Font(weak) => weak.upgrade().map(Some),
        }
    }

    fn is_stale(&self) -> bool {
        matches!(self, Self::Font(weak_font) if weak_font.strong_count() == 0)
    }
}

impl From<Option<&Arc<SkrifaFont>>> for SkrifaFontCacheEntry {
    fn from(maybe_font: Option<&Arc<SkrifaFont>>) -> Self {
        match maybe_font {
            Some(font) => Self::Font(Arc::downgrade(font)),
            None => Self::CouldNotCreate,
        }
    }
}

/// The public interface to the [`SystemFontService`], used by per-Document
/// `FontContext` instances.
#[derive(MallocSizeOf)]
pub struct SystemFontServiceProxy {
    sender: GenericSender<SystemFontServiceMessage>,
    templates: RwLock<HashMap<FontTemplateCacheKey, Vec<FontTemplateRef>>>,
    system_font_cache: Mutex<LruCache<FontCacheKey, Option<FontRef>>>,
    skrifa_fonts: RwLock<HashMap<FontIdentifier, SkrifaFontCacheEntry>>,
    /// The bytes of the system fonts that this process has asked the [`SystemFontService`] for,
    /// so that each is asked for once. `None` is an answer too: the service could not read it.
    local_font_data: RwLock<HashMap<LocalFontIdentifier, Option<FontDataAndIndex>>>,
}

impl SystemFontServiceProxy {
    pub fn new(sender: &SystemFontServiceProxySender) -> Arc<Self> {
        Self {
            sender: sender.0.clone(),
            templates: Default::default(),
            system_font_cache: Mutex::new(LruCache::new(SYSTEM_FONT_CACHE_CAPACITY)),
            skrifa_fonts: Default::default(),
            local_font_data: Default::default(),
        }
        .into()
    }

    pub fn exit(&self) {
        if self.ask(SystemFontServiceMessage::Exit).is_none() {
            warn!("The system font service did not answer the message to exit");
        }
    }

    /// Ask the service and wait for its answer. `None` if there is none: no channel could be
    /// made, the service is gone, or it dropped the sender of the answer.
    fn ask<T>(
        &self,
        message: impl FnOnce(GenericSender<T>) -> SystemFontServiceMessage,
    ) -> Option<T>
    where
        T: for<'de> Deserialize<'de> + Serialize,
    {
        let (sender, receiver) = generic_channel::channel()?;
        self.sender.send(message(sender)).ok()?;
        receiver.recv().ok()
    }

    pub fn to_sender(&self) -> SystemFontServiceProxySender {
        SystemFontServiceProxySender(self.sender.clone())
    }

    pub fn get_system_font_instance(
        &self,
        identifier: FontIdentifier,
        size: Au,
        font_instance_options: FontInstanceOptions,
        font_instance_platform_options: FontInstancePlatformOptions,
        variations: Vec<FontVariation>,
        painter_id: PainterId,
    ) -> FontInstanceKey {
        self.ask(|response| {
            SystemFontServiceMessage::GetFontInstance(
                painter_id,
                identifier,
                size,
                font_instance_options,
                font_instance_platform_options,
                variations,
                response,
            )
        })
        .unwrap_or_else(|| {
            warn!("The system font service gave no font instance");
            unused_font_instance_key(painter_id)
        })
    }

    pub fn find_matching_font_templates(
        &self,
        descriptor_to_match: Option<&FontDescriptor>,
        family_descriptor: &SingleFontFamily,
    ) -> Vec<FontTemplateRef> {
        let cache_key = FontTemplateCacheKey {
            font_descriptor: descriptor_to_match.cloned(),
            family_descriptor: family_descriptor.clone(),
        };
        if let Some(templates) = self.templates.read().get(&cache_key).cloned() {
            return templates;
        }

        debug!(
            "SystemFontServiceProxy: cache miss for template_descriptor={:?} family_descriptor={:?}",
            descriptor_to_match, family_descriptor
        );

        let Some(templates) = self.ask(|response| {
            SystemFontServiceMessage::GetFontTemplates(
                descriptor_to_match.cloned(),
                family_descriptor.clone(),
                response,
            )
        }) else {
            // Not cached: the next question may be answered.
            warn!("The system font service gave no font templates");
            return Vec::new();
        };

        let templates: Vec<_> = templates.into_iter().map(FontTemplateRef::new).collect();
        self.templates.write().insert(cache_key, templates.clone());

        templates
    }

    /// The bytes of a system font's file, from the [`SystemFontService`], which is the one
    /// that reads the file. A process that is not allowed to open files gets the font this way.
    /// `None` if the service could not read the file or is gone.
    pub fn local_font_data(&self, identifier: &LocalFontIdentifier) -> Option<FontDataAndIndex> {
        if let Some(data) = self.local_font_data.read().get(identifier) {
            return data.clone();
        }

        let (response_chan, response_port) =
            generic_channel::channel().expect("failed to create IPC channel");
        self.sender
            .send(SystemFontServiceMessage::GetFontData(
                identifier.clone(),
                response_chan,
            ))
            .ok()?;
        // A reply that does not come is not cached: the service may be on its way out.
        let data = response_port.recv().ok()?;
        self.local_font_data
            .write()
            .insert(identifier.clone(), data.clone());
        data
    }

    /// The unused key if the service does not answer: nothing is drawn with it.
    pub fn generate_font_key(&self, painter_id: PainterId) -> FontKey {
        self.ask(|response| SystemFontServiceMessage::GetFontKey(painter_id, response))
            .unwrap_or_else(|| {
                warn!("The system font service gave no font key");
                unused_font_key(painter_id)
            })
    }

    /// The unused key if the service does not answer: nothing is drawn with it.
    pub fn generate_font_instance_key(&self, painter_id: PainterId) -> FontInstanceKey {
        self.ask(|response| SystemFontServiceMessage::GetFontInstanceKey(painter_id, response))
            .unwrap_or_else(|| {
                warn!("The system font service gave no font instance key");
                unused_font_instance_key(painter_id)
            })
    }

    pub fn prefetch_font_keys_for_painter(&self, painter_id: PainterId) {
        let _ = self
            .sender
            .send(SystemFontServiceMessage::PrefetchFontKeys(painter_id));
    }

    pub fn skrifa_font(
        &self,
        font_identifier: &FontIdentifier,
        create_function: impl FnOnce() -> Option<Arc<SkrifaFont>>,
    ) -> Option<Arc<SkrifaFont>> {
        if let Some(font) = self
            .skrifa_fonts
            .read()
            .get(font_identifier)
            .and_then(SkrifaFontCacheEntry::get)
        {
            return font;
        }

        let mut cache = self.skrifa_fonts.write();
        if let Some(font) = cache
            .get(font_identifier)
            .and_then(SkrifaFontCacheEntry::get)
        {
            return font;
        }

        let font = create_function();
        cache.retain(|_, entry| !entry.is_stale());
        cache.insert(font_identifier.clone(), font.as_ref().into());
        font
    }

    pub(crate) fn system_font_cache(&self) -> &Mutex<LruCache<FontCacheKey, Option<FontRef>>> {
        &self.system_font_cache
    }
}
