// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How a font is handed to WebRender (#805), and which fonts it has been handed (#968).

use std::cell::RefCell;
use std::hash::{BuildHasher, RandomState};
use std::rc::Rc;

use log::warn;
use paint_api::{UNUSED_KEY_NUMBER, unused_font_instance_key, unused_font_key};
use rustc_hash::{FxHashMap, FxHashSet};
use servo_base::id::{PainterId, PipelineId};
use webrender::{AddFont, ResourceUpdate, Transaction};
use webrender_api::{
    FontInstanceKey, FontInstanceOptions, FontInstancePlatformOptions, FontKey, FontVariation,
    IdNamespace,
};

/// The fonts of one painter's WebRender instance. WebRender `assert!`s, in the thread that
/// sends the transaction, that the font of a new instance is one that it knows.
#[derive(Clone, Default)]
pub(crate) struct KnownFonts {
    /// Each with what added it, for a new WebRender after a lost device (#1416).
    added: FxHashMap<FontKey, AddFont>,
    /// The instances that WebRender has been given: only their deletions are passed on to it.
    instances: FxHashMap<FontInstanceKey, Instance>,
    /// The numbers of the keys that [`new_font_keys`] has given out for this window and that
    /// have not been deleted: the only ones that a new font or instance is added under.
    /// WebRender forgets a deleted font later, in its own thread, and until then ignores an
    /// addition under the same key. So a number is let go of when its key is deleted, and is
    /// never given again ([`KeyNumbers`]).
    open: FxHashSet<u32>,
    /// One count for all the painters of an id, which each have a record of their own.
    numbers: Rc<RefCell<KeyNumbers>>,
    /// The keys of content processes that have ended, while pages of theirs are still here.
    ended: Vec<EndedProcess>,
}

/// What a content process that has ended leaves of one window.
#[derive(Clone)]
struct EndedProcess {
    pipelines: Vec<PipelineId>,
    fonts: Vec<FontKey>,
    instances: Vec<FontInstanceKey>,
}

/// The numbers of a window's keys: a count, put through a permutation of all 32-bit numbers
/// that is drawn for the window. So no number comes twice, and nothing has to be kept for
/// that. WebRender's own numbers are one count, so a process could tell from the keys that it
/// was given how many the other processes of its window had asked for (#1357).
#[derive(Default)]
struct KeyNumbers {
    key: RandomState,
    used: u64,
}

impl KeyNumbers {
    /// The next number, or [`UNUSED_KEY_NUMBER`] once all have been given.
    fn next(&mut self) -> u32 {
        while let Ok(count) = u32::try_from(self.used) {
            self.used += 1;
            let number = self.permuted(count);
            if number != UNUSED_KEY_NUMBER {
                return number;
            }
        }
        UNUSED_KEY_NUMBER
    }

    /// A Feistel network over the two halves of `count`, with SipHash for its rounds.
    fn permuted(&self, count: u32) -> u32 {
        let (mut left, mut right) = ((count >> 16) as u16, count as u16);
        for round in 0..8u8 {
            (left, right) = (right, left ^ self.key.hash_one((round, right)) as u16);
        }
        (u32::from(left) << 16) | u32::from(right)
    }
}

/// What a font instance was added with.
#[derive(Clone)]
struct Instance {
    font: FontKey,
    size: f32,
    options: FontInstanceOptions,
    platform_options: FontInstancePlatformOptions,
    variations: Vec<FontVariation>,
}

impl Instance {
    fn add_to(&self, transaction: &mut Transaction, key: FontInstanceKey) {
        transaction.add_font_instance(
            key,
            self.font,
            self.size,
            Some(self.options),
            Some(self.platform_options),
            self.variations.clone(),
        );
    }
}

impl KnownFonts {
    /// The transactions that give a new WebRender the fonts and instances that are held, the
    /// fonts first.
    pub(crate) fn replay(&self) -> Vec<Transaction> {
        let mut transactions: Vec<_> = self
            .added
            .values()
            .map(|font| transaction_adding_font(font.clone()))
            .collect();
        let mut instances = Transaction::new();
        for (key, instance) in &self.instances {
            // An instance may outlive its font, and WebRender `assert!`s that it is there.
            if self.added.contains_key(&instance.font) {
                instance.add_to(&mut instances, *key);
            }
        }
        transactions.push(instances);
        transactions
    }

    fn new_key_number(&mut self) -> u32 {
        let number = self.numbers.borrow_mut().next();
        if number != UNUSED_KEY_NUMBER {
            self.open.insert(number);
        }
        number
    }

    /// Takes keys that another painter of the same id has given out as this one's too.
    pub(crate) fn also_given(&mut self, fonts: &[FontKey], instances: &[FontInstanceKey]) {
        let numbers = fonts.iter().map(|key| key.1);
        self.open.extend(
            numbers
                .chain(instances.iter().map(|key| key.1))
                .filter(|number| *number != UNUSED_KEY_NUMBER),
        );
    }

    /// How many numbers of keys the record of the window holds.
    pub(crate) fn numbers_held(&self) -> usize {
        self.open.len()
    }

    /// A content process that had `pipelines` has ended, and these are the keys that it had
    /// not deleted. [`KnownFonts::take_ended`] gives them back once its pages are gone.
    pub(crate) fn process_ended(
        &mut self,
        pipelines: Vec<PipelineId>,
        fonts: Vec<FontKey>,
        instances: Vec<FontInstanceKey>,
    ) {
        self.ended.push(EndedProcess {
            pipelines,
            fonts,
            instances,
        });
    }

    /// The keys of the ended processes none of whose pages is still here, to be removed.
    pub(crate) fn take_ended(
        &mut self,
        is_here: impl Fn(PipelineId) -> bool,
    ) -> Vec<(Vec<FontKey>, Vec<FontInstanceKey>)> {
        self.ended
            .extract_if(.., |ended| {
                !ended.pipelines.iter().any(|page| is_here(*page))
            })
            .map(|ended| (ended.fonts, ended.instances))
            .collect()
    }

    /// The transaction that adds `font`, or `None` for a key that has been deleted or was not
    /// given out, and for the key of no font ([`unused_font_key`]).
    pub(crate) fn add(&mut self, font: AddFont) -> Option<Transaction> {
        let key = match &font {
            AddFont::Raw(key, ..) => *key,
            AddFont::Native(key, _) => *key,
        };
        if key.1 == UNUSED_KEY_NUMBER {
            warn!("Left out a font: {key:?} is the key of no font.");
            return None;
        }
        if !self.added.contains_key(&key) && !self.open.contains(&key.1) {
            warn!("Left out a font: the key {key:?} is deleted or was never given.");
            return None;
        }
        self.added.insert(key, font.clone());
        Some(transaction_adding_font(font))
    }

    /// The transaction that deletes those of the fonts and instances that WebRender holds, or
    /// `None` if it holds none of them.
    pub(crate) fn remove(
        &mut self,
        keys: Vec<FontKey>,
        instance_keys: Vec<FontInstanceKey>,
    ) -> Option<Transaction> {
        let mut transaction = Transaction::new();
        let mut holds_any = false;
        for instance in instance_keys {
            self.open.remove(&instance.1);
            if self.instances.remove(&instance).is_some() {
                transaction.delete_font_instance(instance);
                holds_any = true;
            }
        }
        for key in keys {
            self.open.remove(&key.1);
            if self.added.remove(&key).is_some() {
                transaction.delete_font(key);
                holds_any = true;
            }
        }
        holds_any.then_some(transaction)
    }

    /// The transaction that adds an instance of `font`, or `None` if WebRender has no such font,
    /// or the instance's key has been deleted, was not given out or is the key of no instance
    /// ([`unused_font_instance_key`]).
    pub(crate) fn add_instance(
        &mut self,
        instance: FontInstanceKey,
        font: FontKey,
        size: f32,
        options: FontInstanceOptions,
        platform_options: FontInstancePlatformOptions,
        variations: Vec<FontVariation>,
    ) -> Option<Transaction> {
        if !self.added.contains_key(&font) {
            warn!("Left out an instance of a font: there is no font {font:?}.");
            return None;
        }
        if instance.1 == UNUSED_KEY_NUMBER {
            warn!("Left out a font instance: {instance:?} is the key of no instance.");
            return None;
        }
        if !self.instances.contains_key(&instance) && !self.open.contains(&instance.1) {
            warn!("Left out a font instance: the key {instance:?} is deleted or was never given.");
            return None;
        }
        let added = Instance {
            font,
            size,
            options,
            platform_options,
            variations,
        };
        let mut transaction = Transaction::new();
        added.add_to(&mut transaction, instance);
        self.instances.insert(instance, added);
        Some(transaction)
    }
}

/// The namespace of the keys that WebRender makes itself, for the fonts and instances that it
/// shares between equal ones. No page's keys are in it: a page's namespace is its painter's
/// number, which starts at 1. With one namespace for both, an instance that the painter did not
/// know was looked up as the shared one of the same number, and text was drawn in another font
/// (#1143).
pub(crate) const SHARED_FONT_NAMESPACE: IdNamespace = IdNamespace(0);

/// New keys for fonts and font instances of the window of `painter_id`, whose namespace and
/// fonts are `window`, or, if the window is gone (`window` is `None`), keys that nothing is
/// drawn with.
pub(crate) fn new_font_keys(
    mut window: Option<(IdNamespace, &mut KnownFonts)>,
    painter_id: PainterId,
    number_of_font_keys: usize,
    number_of_font_instance_keys: usize,
) -> (Vec<FontKey>, Vec<FontInstanceKey>) {
    let font_keys = (0..number_of_font_keys)
        .map(|_| match window.as_mut() {
            Some((namespace, fonts)) => FontKey::new(*namespace, fonts.new_key_number()),
            None => unused_font_key(painter_id),
        })
        .collect();
    let font_instance_keys = (0..number_of_font_instance_keys)
        .map(|_| match window.as_mut() {
            Some((namespace, fonts)) => FontInstanceKey::new(*namespace, fonts.new_key_number()),
            None => unused_font_instance_key(painter_id),
        })
        .collect();
    (font_keys, font_instance_keys)
}

/// The transaction that adds a font. It must not wait in the scene builder's queue.
///
/// WebRender notes a font and its instances in shared tables as soon as the transaction is sent,
/// but its glyph rasterizer gets the font only when the transaction reaches the render backend.
/// A display list may arrive before the font it names: the two come from different processes. If
/// such a list is still waiting in the scene builder's queue, it is built with the instance found
/// in the shared tables, while a font that was queued behind the list is not in the rasterizer
/// yet. The render backend then panics (`has_font`), and no frame is ever made again. Sent
/// straight to the render backend, the font is there before any scene that could know of it.
pub(crate) fn transaction_adding_font(font: AddFont) -> Transaction {
    let mut transaction = Transaction::new();
    transaction.update_resources(vec![ResourceUpdate::AddFont(font)]);
    transaction.skip_scene_builder();
    transaction
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::time::Duration;

    use dpi::PhysicalSize;
    use paint_api::rendering_context::{RenderingContext, SoftwareRenderingContext};
    use servo_base::id::{Index, PipelineNamespaceId};
    use webrender::{RenderApi, SceneBuilderHooks};
    use webrender_api::units::{
        DeviceIntRect, DeviceIntSize, LayoutPoint, LayoutRect, LayoutSize, LayoutVector2D,
    };
    use webrender_api::{
        ColorF, CommonItemProperties, DocumentId, Epoch, ExternalScrollId, FontInstanceKey,
        FontKey, FramePublishId, FrameReadyParams, GlyphInstance, HasScrollLinkedEffect,
        IdNamespace, PipelineId, RenderNotifier, RenderReasons, SampledScrollOffset,
        SpaceAndClipInfo, SpatialId,
    };

    use super::*;

    const FONT: &[u8] = include_bytes!("../../tests/wpt/tests/fonts/Ahem.ttf");

    /// A record that has given out `numbers`, for keys that a test makes by hand.
    fn given(numbers: &[u32]) -> KnownFonts {
        let mut fonts = KnownFonts::default();
        fonts.open.extend(numbers);
        fonts
    }

    /// The painters of one id, one for each rendering context that a page of it has moved to,
    /// give out numbers from one count: none of them gives a number twice.
    #[test]
    fn test_a_further_painter_of_an_id_gives_out_no_number_again() {
        let mut first = KnownFonts::default();
        let before = first.new_key_number();
        let mut second = first.clone();
        let numbers = [before, second.new_key_number(), first.new_key_number()];
        assert_eq!(numbers.len(), HashSet::from(numbers).len());
    }

    struct FrameReady(Sender<()>);

    impl RenderNotifier for FrameReady {
        fn clone(&self) -> Box<dyn RenderNotifier> {
            Box::new(FrameReady(self.0.clone()))
        }

        fn wake_up(&self, _composite_needed: bool) {}

        fn new_frame_ready(&self, _: DocumentId, _: FramePublishId, _: &FrameReadyParams) {
            let _ = self.0.send(());
        }
    }

    /// Keeps the scene builder busy before its next build, as a loaded machine does.
    struct HeldSceneBuilder {
        reached: Sender<()>,
        go_on: Receiver<()>,
    }

    impl SceneBuilderHooks for HeldSceneBuilder {
        fn register(&self) {}
        fn pre_scene_build(&self) {
            let _ = self.reached.send(());
            // Returns at once when the test has dropped the sender.
            let _ = self.go_on.recv();
        }
        fn pre_scene_swap(&self) {}
        fn post_scene_swap(&self, _: &Vec<DocumentId>, _: webrender::PipelineInfo, _: bool) {}
        fn post_resource_update(&self, _: &Vec<DocumentId>) {}
        fn post_empty_scene_build(&self) {}
        fn poke(&self) {}
        fn deregister(&self) {}
    }

    /// A frame with one glyph of a font instance that need not be known yet.
    fn send_text(api: &mut RenderApi, document: DocumentId, instance: FontInstanceKey) {
        send_texts(api, document, &[(instance, 8.0)], 40.0);
    }

    /// A frame with one glyph of each instance, at its distance from the left, all on the
    /// line `line` from the top.
    fn send_texts(
        api: &mut RenderApi,
        document: DocumentId,
        texts: &[(FontInstanceKey, f32)],
        line: f32,
    ) {
        let pipeline = PipelineId(0, 1);
        let mut builder = webrender_api::DisplayListBuilder::new(pipeline);
        builder.begin();
        let space = SpaceAndClipInfo {
            spatial_id: SpatialId::root_reference_frame(pipeline),
            clip_chain_id: webrender_api::ClipChainId::INVALID,
        };
        let bounds = LayoutRect::from_size(LayoutSize::new(64.0, 64.0));
        for &(instance, x) in texts {
            builder.push_text(
                &CommonItemProperties::new(bounds, space),
                bounds,
                &[GlyphInstance {
                    index: 5,
                    point: LayoutPoint::new(x, line),
                }],
                instance,
                ColorF::BLACK,
                None,
            );
        }

        let mut transaction = Transaction::new();
        transaction.set_root_pipeline(pipeline);
        transaction.set_display_list(Epoch(0), builder.end());
        transaction.generate_frame(0, true, false, RenderReasons::empty());
        api.send_transaction(document, transaction);
    }

    #[test]
    fn a_font_added_after_a_queued_display_list_that_names_it_does_not_stop_frames() {
        let context = SoftwareRenderingContext::new(PhysicalSize::new(64, 64))
            .expect("no software rendering context");
        context
            .make_current()
            .expect("cannot make the context current");

        let (frame_sender, frames) = channel();
        let (reached_sender, reached) = channel();
        let (go_on, go_on_receiver) = channel();
        let (renderer, sender) = webrender::create_webrender_instance(
            context.gleam_gl_api(),
            Box::new(FrameReady(frame_sender)),
            webrender::WebRenderOptions {
                scene_builder_hooks: Some(Box::new(HeldSceneBuilder {
                    reached: reached_sender,
                    go_on: go_on_receiver,
                })),
                ..Default::default()
            },
            None,
        )
        .expect("Unable to initialize WebRender.");
        let mut api = sender.create_api();
        let document = api.add_document(DeviceIntSize::new(64, 64));
        let font = FontKey::new(api.get_namespace_id(), 1);
        let instance = FontInstanceKey::new(api.get_namespace_id(), 2);

        // The display list is queued first, and its build waits.
        send_text(&mut api, document, instance);
        reached
            .recv_timeout(Duration::from_secs(30))
            .expect("the scene was not built");

        api.send_transaction(
            document,
            transaction_adding_font(AddFont::Raw(font, Arc::new(FONT.to_vec()), 0)),
        );
        let mut transaction = Transaction::new();
        transaction.add_font_instance(instance, font, 32.0, None, None, Vec::new());
        api.send_transaction(document, transaction);
        drop(go_on);

        // Without the font in the rasterizer the render backend panics and reports nothing.
        frames
            .recv_timeout(Duration::from_secs(30))
            .expect("no frame was reported ready");

        api.shut_down(true);
        renderer.deinit();
    }

    #[test]
    fn an_instance_of_a_font_that_is_not_there_is_left_out() {
        let context = SoftwareRenderingContext::new(PhysicalSize::new(64, 64))
            .expect("no software rendering context");
        context
            .make_current()
            .expect("cannot make the context current");
        let (frame_sender, frames) = channel();
        let (renderer, sender) = webrender::create_webrender_instance(
            context.gleam_gl_api(),
            Box::new(FrameReady(frame_sender)),
            webrender::WebRenderOptions::default(),
            None,
        )
        .expect("Unable to initialize WebRender.");
        let mut api = sender.create_api();
        let document = api.add_document(DeviceIntSize::new(64, 64));
        let font = FontKey::new(api.get_namespace_id(), 1);
        let instance = FontInstanceKey::new(api.get_namespace_id(), 2);
        let raw = || AddFont::Raw(font, Arc::new(FONT.to_vec()), 0);

        let mut fonts = given(&[1, 2, 3, 7]);
        let add_instance = |fonts: &mut KnownFonts, api: &mut RenderApi| {
            let transaction = fonts.add_instance(
                instance,
                font,
                32.0,
                Default::default(),
                Default::default(),
                Vec::new(),
            );
            let added = transaction.is_some();
            if let Some(transaction) = transaction {
                // WebRender panics here for a font that it does not know.
                api.send_transaction(document, transaction);
            }
            added
        };

        assert!(!add_instance(&mut fonts, &mut api), "before the font");
        api.send_transaction(document, fonts.add(raw()).expect("a new font"));
        assert!(add_instance(&mut fonts, &mut api), "with the font");

        let deletion = fonts.remove(vec![font], vec![instance]);
        api.send_transaction(document, deletion.expect("both are held"));
        assert!(
            fonts.remove(vec![font], vec![instance]).is_none(),
            "deleted once"
        );
        assert!(
            !add_instance(&mut fonts, &mut api),
            "after the font was deleted"
        );
        assert!(fonts.add(raw()).is_none(), "a key is not used again");
        assert!(
            !add_instance(&mut fonts, &mut api),
            "after the key was named again"
        );

        // Nor is the instance's key used again, with another font.
        let other = FontKey::new(api.get_namespace_id(), 3);
        let added = fonts.add(AddFont::Raw(other, Arc::new(FONT.to_vec()), 0));
        api.send_transaction(document, added.expect("a new font"));
        let again = fonts.add_instance(
            instance,
            other,
            32.0,
            Default::default(),
            Default::default(),
            Vec::new(),
        );
        assert!(again.is_none(), "an instance key is not used again");

        // WebRender still draws.
        send_text(&mut api, document, instance);
        frames
            .recv_timeout(Duration::from_secs(30))
            .expect("no frame was reported ready");

        api.shut_down(true);
        renderer.deinit();
    }

    #[test]
    fn an_instance_that_the_page_never_added_draws_nothing() {
        let context = SoftwareRenderingContext::new(PhysicalSize::new(64, 64))
            .expect("no software rendering context");
        context
            .make_current()
            .expect("cannot make the context current");
        let (frame_sender, frames) = channel();
        // As the painter makes it.
        let namespace = IdNamespace(1);
        let (mut renderer, sender) = webrender::create_webrender_instance(
            context.gleam_gl_api(),
            Box::new(FrameReady(frame_sender)),
            webrender::WebRenderOptions {
                namespace_alloc_by_client: true,
                shared_font_namespace: Some(SHARED_FONT_NAMESPACE),
                ..Default::default()
            },
            None,
        )
        .expect("Unable to initialize WebRender.");
        let mut api = sender.create_api_by_client(namespace);
        let document = api.add_document(DeviceIntSize::new(64, 64));
        let font = FontKey::new(namespace, 7);
        let instance = FontInstanceKey::new(namespace, 7);

        let mut fonts = given(&[7]);
        let added = fonts.add(AddFont::Raw(font, Arc::new(FONT.to_vec()), 0));
        api.send_transaction(document, added.expect("a new font"));
        let added = fonts.add_instance(
            instance,
            font,
            32.0,
            Default::default(),
            Default::default(),
            Vec::new(),
        );
        api.send_transaction(document, added.expect("an instance of it"));

        // Sends the text, draws the frame and counts the black pixels of it.
        let mut draw = |instance: FontInstanceKey| {
            send_text(&mut api, document, instance);
            frames
                .recv_timeout(Duration::from_secs(30))
                .expect("no frame was reported ready");
            renderer.update();
            renderer
                .render(DeviceIntSize::new(64, 64), 0)
                .expect("the frame was not drawn");
            let image = context
                .read_to_image(DeviceIntRect::from_size(DeviceIntSize::new(64, 64)))
                .expect("no picture");
            image
                .pixels()
                .filter(|pixel| pixel.0 == [0, 0, 0, 255])
                .count()
        };
        // The glyph is a square of the font's size, on a light ground.
        let square = 500..2000;
        assert!(square.contains(&draw(instance)), "the page's own instance");
        // WebRender numbers its shared keys from 1: this is the number of the one that it made
        // for the instance above, in the page's namespace.
        assert_eq!(draw(FontInstanceKey::new(namespace, 1)), 0);

        api.shut_down(true);
        renderer.deinit();
    }

    #[test]
    fn a_deletion_of_what_was_never_added_deletes_nothing() {
        let context = SoftwareRenderingContext::new(PhysicalSize::new(64, 64))
            .expect("no software rendering context");
        context
            .make_current()
            .expect("cannot make the context current");
        let (frame_sender, frames) = channel();
        // As the painter makes it.
        let namespace = IdNamespace(1);
        let (mut renderer, sender) = webrender::create_webrender_instance(
            context.gleam_gl_api(),
            Box::new(FrameReady(frame_sender)),
            webrender::WebRenderOptions {
                namespace_alloc_by_client: true,
                shared_font_namespace: Some(SHARED_FONT_NAMESPACE),
                ..Default::default()
            },
            None,
        )
        .expect("Unable to initialize WebRender.");
        let mut api = sender.create_api_by_client(namespace);
        let document = api.add_document(DeviceIntSize::new(64, 64));
        // Keys of the page that nothing was added under, but for these.
        let font = FontKey::new(namespace, 7);
        let instance = FontInstanceKey::new(namespace, 7);

        let mut fonts = given(&[1, 2, 3, 7]);
        let added = fonts.add(AddFont::Raw(font, Arc::new(FONT.to_vec()), 0));
        api.send_transaction(document, added.expect("a new font"));
        let added = fonts.add_instance(
            instance,
            font,
            32.0,
            Default::default(),
            Default::default(),
            Vec::new(),
        );
        api.send_transaction(document, added.expect("an instance of it"));

        // Sends the text, draws the frame and counts the black pixels of it.
        let mut draw = |api: &mut RenderApi| {
            send_text(api, document, instance);
            frames
                .recv_timeout(Duration::from_secs(30))
                .expect("no frame was reported ready");
            renderer.update();
            renderer
                .render(DeviceIntSize::new(64, 64), 0)
                .expect("the frame was not drawn");
            let image = context
                .read_to_image(DeviceIntRect::from_size(DeviceIntSize::new(64, 64)))
                .expect("no picture");
            image
                .pixels()
                .filter(|pixel| pixel.0 == [0, 0, 0, 255])
                .count()
        };
        // The glyph is a square of the font's size, on a light ground.
        let square = 500..2000;
        assert!(square.contains(&draw(&mut api)), "before the deletions");

        let deletion = fonts.remove(
            vec![FontKey::new(namespace, 1)],
            vec![FontInstanceKey::new(namespace, 1)],
        );
        let sent_nothing = deletion.is_none();
        if let Some(deletion) = deletion {
            api.send_transaction(document, deletion);
        }
        // The rasterizer forgets a font only at the end of the next frame.
        for frame in 1..=2 {
            assert!(
                square.contains(&draw(&mut api)),
                "frame {frame} after the deletions"
            );
        }
        assert!(sent_nothing, "no deletion is sent");

        api.shut_down(true);
        renderer.deinit();
    }

    /// A page that ends takes its fonts back while WebRender's scene still shows its text (#969).
    #[test]
    fn text_of_a_removed_font_is_left_out_of_later_frames() {
        let context = SoftwareRenderingContext::new(PhysicalSize::new(64, 64))
            .expect("no software rendering context");
        context
            .make_current()
            .expect("cannot make the context current");
        let (frame_sender, frames) = channel();
        let (mut renderer, sender) = webrender::create_webrender_instance(
            context.gleam_gl_api(),
            Box::new(FrameReady(frame_sender)),
            webrender::WebRenderOptions::default(),
            None,
        )
        .expect("Unable to initialize WebRender.");
        let mut api = sender.create_api();
        let document = api.add_document(DeviceIntSize::new(64, 64));
        let font = FontKey::new(api.get_namespace_id(), 1);
        let instance = FontInstanceKey::new(api.get_namespace_id(), 2);

        let mut fonts = given(&[1, 2, 3, 7]);
        let added = fonts.add(AddFont::Raw(font, Arc::new(FONT.to_vec()), 0));
        api.send_transaction(document, added.expect("a new font"));
        let added = fonts.add_instance(
            instance,
            font,
            32.0,
            Default::default(),
            Default::default(),
            Vec::new(),
        );
        api.send_transaction(document, added.expect("an instance of it"));

        // A line of text every 250 pixels down a scroll frame, so that a scroll draws text
        // again without a new scene.
        let pipeline = PipelineId(0, 1);
        let mut builder = webrender_api::DisplayListBuilder::new(pipeline);
        builder.begin();
        let content = LayoutRect::from_size(LayoutSize::new(64.0, 4000.0));
        let scroll_id = ExternalScrollId(1, pipeline);
        let spatial_id = builder.define_scroll_frame(
            SpatialId::root_reference_frame(pipeline),
            scroll_id,
            content,
            LayoutRect::from_size(LayoutSize::new(64.0, 64.0)),
            Default::default(),
            0,
            HasScrollLinkedEffect::No,
        );
        let space = SpaceAndClipInfo {
            spatial_id,
            clip_chain_id: webrender_api::ClipChainId::INVALID,
        };
        let glyphs: Vec<_> = (0..16)
            .map(|line| GlyphInstance {
                index: 5,
                point: LayoutPoint::new(8.0, 40.0 + 250.0 * line as f32),
            })
            .collect();
        builder.push_text(
            &CommonItemProperties::new(content, space),
            content,
            &glyphs,
            instance,
            ColorF::BLACK,
            None,
        );
        let mut transaction = Transaction::new();
        transaction.set_root_pipeline(pipeline);
        transaction.set_display_list(Epoch(0), builder.end());

        // Draws the next frame and counts the black pixels of it.
        let mut draw = |api: &mut RenderApi, mut transaction: Transaction| {
            transaction.generate_frame(0, true, false, RenderReasons::empty());
            api.send_transaction(document, transaction);
            frames
                .recv_timeout(Duration::from_secs(30))
                .expect("no frame was reported ready");
            renderer.update();
            renderer
                .render(DeviceIntSize::new(64, 64), 0)
                .expect("the frame was not drawn");
            let image = context
                .read_to_image(DeviceIntRect::from_size(DeviceIntSize::new(64, 64)))
                .expect("no picture");
            image
                .pixels()
                .filter(|pixel| pixel.0 == [0, 0, 0, 255])
                .count()
        };
        assert!(draw(&mut api, transaction) > 500, "before the removal");

        let removal = fonts.remove(vec![font], vec![instance]);
        api.send_transaction(document, removal.expect("both are held"));
        // Twice: WebRender's glyph rasterizer forgets a font at the end of a frame.
        for round in 1..=2u8 {
            let mut transaction = Transaction::new();
            transaction.set_scroll_offsets(
                scroll_id,
                vec![SampledScrollOffset {
                    offset: LayoutVector2D::new(0.0, 1000.0 * f32::from(round)),
                    generation: u64::from(round).into(),
                }],
            );
            assert_eq!(draw(&mut api, transaction), 0, "frame {round} after");
        }

        api.shut_down(true);
        renderer.deinit();
    }

    /// The order that #1031 is about: a font is deleted while its instance, and a display
    /// list that draws with it, are still there.
    #[test]
    fn text_of_a_deleted_font_is_left_out_and_the_rest_is_drawn() {
        let context = SoftwareRenderingContext::new(PhysicalSize::new(64, 64))
            .expect("no software rendering context");
        context
            .make_current()
            .expect("cannot make the context current");
        let (frame_sender, frames) = channel();
        let (mut renderer, sender) = webrender::create_webrender_instance(
            context.gleam_gl_api(),
            Box::new(FrameReady(frame_sender)),
            webrender::WebRenderOptions::default(),
            None,
        )
        .expect("Unable to initialize WebRender.");
        let mut api = sender.create_api();
        let document = api.add_document(DeviceIntSize::new(64, 64));

        // Two fonts, which differ in a byte after the end: the same data would be one
        // font for WebRender.
        let mut other_data = FONT.to_vec();
        other_data.push(0);
        let mut fonts = KnownFonts::default();
        let mut add = |api: &mut RenderApi, data: Vec<u8>| {
            let font = api.generate_font_key();
            let instance = api.generate_font_instance_key();
            // WebRender's numbers, as if the record had given them out.
            fonts.open.extend([font.1, instance.1]);
            let added = fonts.add(AddFont::Raw(font, Arc::new(data), 0));
            api.send_transaction(document, added.expect("a new font"));
            let added = fonts.add_instance(
                instance,
                font,
                24.0,
                Default::default(),
                Default::default(),
                Vec::new(),
            );
            api.send_transaction(document, added.expect("an instance of it"));
            (font, instance)
        };
        let (deleted, deleted_instance) = add(&mut api, FONT.to_vec());
        let (_, kept_instance) = add(&mut api, other_data);

        // Draws a frame and counts the black pixels of its left and its right half. The
        // text is on another line each time: WebRender keeps the picture of what has not
        // changed, and would not draw it again.
        let mut line = 40.0;
        let mut draw = |api: &mut RenderApi| {
            line += 1.0;
            send_texts(
                api,
                document,
                &[(deleted_instance, 4.0), (kept_instance, 36.0)],
                line,
            );
            frames
                .recv_timeout(Duration::from_secs(30))
                .expect("no frame was reported ready");
            renderer.update();
            renderer
                .render(DeviceIntSize::new(64, 64), 0)
                .expect("the frame was not drawn");
            let image = context
                .read_to_image(DeviceIntRect::from_size(DeviceIntSize::new(64, 64)))
                .expect("no picture");
            let black = |left: bool| {
                image
                    .enumerate_pixels()
                    .filter(|(x, _, pixel)| (*x < 32) == left && pixel.0 == [0, 0, 0, 255])
                    .count()
            };
            (black(true), black(false))
        };
        let (left, right) = draw(&mut api);
        assert!(
            left > 200 && right > 200,
            "before the deletion: {left}, {right}"
        );

        let deletion = fonts.remove(vec![deleted], vec![]);
        api.send_transaction(document, deletion.expect("the font is held"));
        // The rasterizer drops the font only at the end of the first of these frames.
        for frame in 1..=3 {
            let (left, right) = draw(&mut api);
            assert!(
                left == 0 && right > 200,
                "frame {frame} after the deletion: {left}, {right}"
            );
        }

        api.shut_down(true);
        renderer.deinit();
    }

    /// A process that is out of keys is answered with these, and adds its fonts under them.
    #[test]
    fn a_font_or_instance_under_the_key_of_no_font_is_left_out() {
        let namespace = IdNamespace(1);
        let painter = PainterId::from(namespace);
        let data = || Arc::new(FONT.to_vec());
        let mut fonts = given(&[1, 2, 3, 7]);
        let none = unused_font_key(painter);
        assert!(fonts.add(AddFont::Raw(none, data(), 0)).is_none());
        let font = FontKey::new(namespace, 1);
        assert!(fonts.add(AddFont::Raw(font, data(), 0)).is_some());

        let mut add_instance = |instance, font| {
            fonts
                .add_instance(
                    instance,
                    font,
                    32.0,
                    Default::default(),
                    Default::default(),
                    Vec::new(),
                )
                .is_some()
        };
        assert!(!add_instance(unused_font_instance_key(painter), font));
        let instance = FontInstanceKey::new(namespace, 2);
        assert!(!add_instance(instance, none));
        assert!(add_instance(instance, font));
    }

    /// The numbers of the keys of a window say nothing about how many were given before
    /// (#1357): they are not WebRender's count.
    #[test]
    fn the_keys_of_a_window_are_not_numbered_in_order() {
        let namespace = IdNamespace(7);
        let mut known = KnownFonts::default();
        let painter = PainterId::from(namespace);
        let (fonts, instances) = new_font_keys(Some((namespace, &mut known)), painter, 40, 40);
        let numbers: Vec<u32> = fonts
            .iter()
            .map(|key| key.1)
            .chain(instances.iter().map(|key| key.1))
            .collect();
        assert!(fonts.iter().all(|key| key.0 == namespace));
        assert!(instances.iter().all(|key| key.0 == namespace));
        assert_eq!(numbers.iter().collect::<FxHashSet<_>>().len(), 80);
        // 80 numbers drawn at random are in order once in 80! times.
        assert!(!numbers.is_sorted(), "{numbers:?}");
        assert!(!numbers.contains(&UNUSED_KEY_NUMBER));
    }

    #[test]
    fn the_keys_for_a_window_that_is_gone_are_keys_of_no_font() {
        let context = SoftwareRenderingContext::new(PhysicalSize::new(64, 64))
            .expect("no software rendering context");
        context
            .make_current()
            .expect("cannot make the context current");
        let (frame_sender, _frames) = channel();
        // As the painter makes it.
        let namespace = IdNamespace(1);
        let (renderer, sender) = webrender::create_webrender_instance(
            context.gleam_gl_api(),
            Box::new(FrameReady(frame_sender)),
            webrender::WebRenderOptions {
                namespace_alloc_by_client: true,
                shared_font_namespace: Some(SHARED_FONT_NAMESPACE),
                ..Default::default()
            },
            None,
        )
        .expect("Unable to initialize WebRender.");
        let api = sender.create_api_by_client(namespace);
        let painter = PainterId::from(namespace);

        let mut known = KnownFonts::default();
        let window = Some((api.get_namespace_id(), &mut known));
        let (fonts, instances) = new_font_keys(window, painter, 2, 2);
        let (gone_fonts, gone_instances) = new_font_keys(None, painter, 2, 1);

        assert_eq!(gone_fonts, [FontKey::new(namespace, u32::MAX); 2]);
        assert_eq!(gone_instances, [FontInstanceKey::new(namespace, u32::MAX)]);
        assert!(fonts.iter().all(|key| !gone_fonts.contains(key)));
        assert!(instances.iter().all(|key| !gone_instances.contains(key)));

        api.shut_down(true);
        renderer.deinit();
    }

    /// A deleted key leaves the record, and what comes late under it is still refused (#1501).
    #[test]
    fn a_deleted_key_leaves_the_record_and_is_still_refused() {
        let namespace = IdNamespace(7);
        let painter = PainterId::from(namespace);
        let mut known = KnownFonts::default();
        let data = || Arc::new(FONT.to_vec());
        for round in 0..100 {
            let (fonts, instances) = new_font_keys(Some((namespace, &mut known)), painter, 2, 1);
            assert!(known.add(AddFont::Raw(fonts[0], data(), 0)).is_some());
            assert_eq!(known.numbers_held(), 3, "round {round}");
            // Also the keys that nothing was added under.
            known.remove(fonts.clone(), instances.clone());
            assert_eq!(known.numbers_held(), 0, "round {round}");
            for font in fonts {
                assert!(known.add(AddFont::Raw(font, data(), 0)).is_none());
            }
        }
    }

    /// The keys of a process that has ended wait for its last page (#1501).
    #[test]
    fn the_keys_of_an_ended_process_wait_for_its_pages() {
        let page = |index| servo_base::id::PipelineId {
            namespace_id: PipelineNamespaceId(1),
            index: Index::new(index).expect("an index"),
        };
        let font = FontKey::new(IdNamespace(7), 1);
        let mut known = KnownFonts::default();
        known.process_ended(vec![page(1), page(2)], vec![font], Vec::new());
        assert!(known.take_ended(|here| here == page(2)).is_empty());
        assert_eq!(known.take_ended(|_| false), [(vec![font], Vec::new())]);
        assert!(known.take_ended(|_| false).is_empty());
    }

    /// The numbers of a window are all different (#1501): the permutation loses none.
    #[test]
    fn no_number_of_a_window_comes_twice() {
        let mut numbers = KeyNumbers::default();
        let drawn: FxHashSet<u32> = (0..100_000).map(|_| numbers.next()).collect();
        assert_eq!(drawn.len(), 100_000);
        numbers.used = u64::from(u32::MAX) + 1;
        assert_eq!(numbers.next(), UNUSED_KEY_NUMBER);
    }
}
