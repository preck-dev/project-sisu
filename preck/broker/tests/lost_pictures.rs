// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! #744: a picture or a font that is refused because the process's share of the descriptors is
//! used up never reaches painting. The process does not know, and goes on naming it: that is no
//! fault of its own.

use std::sync::Arc;

use paint_api::{ImageUpdate, PaintMessage, SerializableImageData};
use preck_broker::{AnswerBounds, DescriptorBudget, ProcessRecord, paint};
use servo_base::generic_channel::GenericSharedMemory;
use servo_base::id::{PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId};
use servo_config::opts::{self, Opts};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use webrender_api::units::DeviceIntSize;
use webrender_api::{
    FontInstanceKey, FontInstanceOptions, FontInstancePlatformOptions, FontKey, IdNamespace,
    ImageDescriptor, ImageDescriptorFlags, ImageFormat, ImageKey,
};

const NAMESPACE: IdNamespace = IdNamespace(21);
/// More regions than the whole budget of the test.
const TOO_MANY: u32 = 100;

fn key(number: u32) -> ImageKey {
    ImageKey::new(NAMESPACE, number)
}

fn descriptor() -> ImageDescriptor {
    ImageDescriptor {
        format: ImageFormat::BGRA8,
        size: DeviceIntSize::new(1, 1),
        stride: None,
        offset: 0,
        flags: ImageDescriptorFlags::empty(),
    }
}

fn data() -> SerializableImageData {
    SerializableImageData::Raw(GenericSharedMemory::from_bytes(&[0; 4]))
}

fn add(number: u32) -> ImageUpdate {
    ImageUpdate::AddImage(key(number), descriptor(), data(), false)
}

fn update(number: u32) -> ImageUpdate {
    ImageUpdate::UpdateImage(key(number), descriptor(), data(), None)
}

/// The keys of the updates of a message that painting is to get.
fn passed(record: &Arc<ProcessRecord>, updates: Vec<ImageUpdate>) -> Vec<ImageKey> {
    let message = PaintMessage::UpdateImages(PainterId::from(NAMESPACE), updates.into());
    let Some(PaintMessage::UpdateImages(_, updates)) = paint::rule(record, message) else {
        panic!("not passed on: {:?}", record.refusals());
    };
    updates
        .iter()
        .map(|update| match update {
            ImageUpdate::AddImage(key, ..) |
            ImageUpdate::UpdateImage(key, ..) |
            ImageUpdate::DeleteImage(key) => *key,
            _ => panic!("another update"),
        })
        .collect()
}

#[test]
fn check_744_what_is_refused_for_the_share_is_left_out_later_and_not_counted() {
    opts::initialize_options(Opts {
        multiprocess: true,
        ..Opts::default()
    });
    let painter = PainterId::from(NAMESPACE);
    let record = ProcessRecord::quiet_with_budget(
        "painting",
        AnswerBounds::with_channels(8),
        DescriptorBudget::for_limit(85),
    );
    PipelineNamespace::install(PipelineNamespaceId(744));
    let url = ServoUrl::parse("http://own.example/").expect("an address");
    record.hold_pipeline(PipelineId::new(), WebViewId::new(painter), &url);
    record.hold_image_keys((0..=TOO_MANY).map(key));

    assert_eq!(passed(&record, vec![add(0)]), [key(0)]);
    let too_many = PaintMessage::UpdateImages(painter, (1..=TOO_MANY).map(add).collect());
    assert!(paint::rule(&record, too_many).is_none());
    assert_eq!(record.refused(), 1);

    assert_eq!(passed(&record, vec![update(1), update(0)]), [key(0)]);
    assert_eq!(passed(&record, vec![ImageUpdate::DeleteImage(key(1))]), []);
    // Deleted, and late from then on, as any deleted image.
    assert_eq!(passed(&record, vec![update(1)]), []);
    assert_eq!(record.refused(), 1, "{:?}", record.refusals());

    // The same for a font: its instances are left out.
    let font = FontKey::new(NAMESPACE, 1);
    let instance = FontInstanceKey::new(NAMESPACE, 1);
    record.hold_font_key(font);
    record.hold_font_instance_key(instance);
    // Take what is left of the share with pictures, one at a time.
    record.hold_image_keys((TOO_MANY + 1..=2 * TOO_MANY).map(key));
    let mut waiting = Vec::new();
    for number in TOO_MANY + 1..=2 * TOO_MANY {
        let message = PaintMessage::UpdateImages(painter, vec![add(number)].into());
        match paint::rule(&record, message) {
            Some(message) => waiting.push(message),
            None => break,
        }
    }
    assert_eq!(record.refused(), 2);
    let add_font = PaintMessage::AddFont(
        painter,
        font,
        Arc::new(GenericSharedMemory::from_bytes(b"a font")),
        0,
    );
    assert!(paint::rule(&record, add_font).is_none());
    assert_eq!(record.refused(), 3);
    let add_instance = PaintMessage::AddFontInstance(
        painter,
        instance,
        font,
        16.0,
        FontInstanceOptions::default(),
        FontInstancePlatformOptions::default(),
        Vec::new(),
    );
    assert!(paint::rule(&record, add_instance).is_none());
    assert_eq!(record.refused(), 3, "{:?}", record.refusals());
}
