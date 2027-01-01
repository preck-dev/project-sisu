// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The decoded pixels of a picture, which can be given back and decoded again. See
//! `docs/design/hidden-pictures.md`.

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use malloc_size_of::{MallocConditionalSizeOf, MallocSizeOf, MallocSizeOfOps};

use crate::{ImageCodec, catch_decoder_panic};

/// Pictures with fewer decoded bytes than this stay as they are.
const SMALLEST_TO_GIVE_BACK: usize = 64 * 1024;

/// The pixels of a picture. Clones share them.
#[derive(Clone)]
pub struct PixelData(Arc<Store>);

struct Store {
    held: Mutex<Option<Arc<Vec<u8>>>>,
    source: OnceLock<Source>,
    length: usize,
}

/// What the pixels are decoded from again.
struct Source {
    encoded: Arc<Vec<u8>>,
    decoder: Arc<dyn ImageCodec>,
}

impl PixelData {
    pub fn new(pixels: Vec<u8>) -> Self {
        Self(Arc::new(Store {
            length: pixels.len(),
            held: Mutex::new(Some(Arc::new(pixels))),
            source: OnceLock::new(),
        }))
    }

    fn held(&self) -> MutexGuard<'_, Option<Arc<Vec<u8>>>> {
        // Nothing is left half done by a panic while the lock is held.
        self.0.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The pixels. If they were given back, they are decoded again here.
    pub fn load(&self) -> Arc<Vec<u8>> {
        self.held()
            .get_or_insert_with(|| {
                let pixels = self.0.source.get().and_then(|source| {
                    catch_decoder_panic(|| source.decoder.decode_image(&source.encoded))?
                });
                match pixels {
                    Some(image) if image.bytes.len() == self.0.length => Arc::new(image.bytes),
                    // A decoder of the embedder that answers differently the second time.
                    _ => {
                        log::warn!("A picture could not be decoded again");
                        Arc::new(vec![0; self.0.length])
                    },
                }
            })
            .clone()
    }

    /// Keep what the pixels were decoded from, so that they can be given back. This is only done
    /// where that saves memory: not for small pictures, and not if the source is about as large.
    pub fn keep_source(&self, encoded: Arc<Vec<u8>>, decoder: Arc<dyn ImageCodec>) {
        if self.0.length >= SMALLEST_TO_GIVE_BACK && encoded.len() <= self.0.length / 2 {
            let _ = self.0.source.set(Source { encoded, decoder });
        }
    }

    pub fn can_be_given_back(&self) -> bool {
        self.0.source.get().is_some()
    }

    /// Drop the pixels, if they can be decoded again.
    pub fn give_back(&self) {
        if self.can_be_given_back() {
            *self.held() = None;
        }
    }

    /// Whether the pixels are in memory.
    pub fn is_held(&self) -> bool {
        self.held().is_some()
    }
}

impl MallocSizeOf for PixelData {
    fn size_of(&self, ops: &mut MallocSizeOfOps) -> usize {
        let pixels = self
            .held()
            .as_ref()
            .map_or(0, |pixels| pixels.conditional_size_of(ops));
        let encoded = self
            .0
            .source
            .get()
            .map_or(0, |source| source.encoded.conditional_size_of(ops));
        pixels + encoded
    }
}
