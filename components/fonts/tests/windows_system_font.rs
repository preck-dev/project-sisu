// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A system font on Windows that is not the first face of its file, from the real system font
//! service to the font that a content process makes of the bytes (issue #943). The service says
//! which face of the file the font is, because a content process does not ask DirectWrite.
//!
//! The font is "Cambria Math", the second face of `cambria.ttc`, which Windows installs. It has a
//! `MATH` table; Cambria, the first face, has none.

#![cfg(target_os = "windows")]

use std::thread;

use app_units::Au;
use fonts::platform::font::PlatformFont;
use fonts::{
    FontContext, FontData, FontDescriptor, FontFamilyDescriptor, FontIdentifier, FontSearchScope,
    PlatformFontMethods, SystemFontService, SystemFontServiceProxy,
};
use net_traits::ResourceThreads;
use paint_api::CrossProcessPaintApi;
use profile_traits::mem::{ProfilerChan, ProfilerMsg};
use read_fonts::types::Tag;
use servo_base::generic_channel;
use style::computed_values::font_optical_sizing::T as FontOpticalSizing;
use style::properties::longhands::font_variant_caps::computed_value::T as FontVariantCaps;
use style::values::computed::font::{
    FamilyName, FontFamilyNameSyntax, FontStyle, FontSynthesis, FontSynthesisStyle, FontWeight,
    FontWidth, SingleFontFamily,
};

#[test]
fn a_font_that_is_not_the_first_face_of_its_file_is_made_from_that_face() {
    // The memory profiler, a stand-in that reads what the service registers with it.
    let (profiler, port) = generic_channel::channel::<ProfilerMsg>().expect("a channel");
    thread::spawn(move || while port.recv().is_ok() {});
    let sender = SystemFontService::spawn(CrossProcessPaintApi::dummy(), ProfilerChan(profiler));
    let proxy = SystemFontServiceProxy::new(&sender);
    let (core_sender, _) = generic_channel::channel().expect("a channel");
    let context = FontContext::new(
        proxy.clone(),
        CrossProcessPaintApi::dummy(),
        ResourceThreads::new(core_sender),
    );

    let size = Au::from_px(100);
    let font_descriptor = FontDescriptor {
        weight: FontWeight::normal(),
        width: FontWidth::hundred(),
        style: FontStyle::normal(),
        variant: FontVariantCaps::Normal,
        pt_size: size,
        variation_settings: vec![],
        synthesis_weight: FontSynthesis::Auto,
        synthesis_style: FontSynthesisStyle::Auto,
        synthesis_small_caps: FontSynthesis::Auto,
        optical_sizing: FontOpticalSizing::Auto,
    };
    let family = SingleFontFamily::FamilyName(FamilyName {
        name: "Cambria Math".into(),
        syntax: FontFamilyNameSyntax::Quoted,
    });
    let family_descriptor = FontFamilyDescriptor::new(family, FontSearchScope::Any);
    let template = context
        .matching_templates(&font_descriptor, &family_descriptor)
        .first()
        .cloned()
        .expect("Windows installs Cambria Math");

    let FontIdentifier::Local(identifier) = template.borrow().identifier().clone() else {
        unreachable!("Cambria Math is a system font");
    };
    assert_eq!(identifier.face_index, 1, "the face that the service lists");

    let font = context
        .font(template.clone(), &font_descriptor)
        .expect("the font should be made from the bytes of the service");
    assert_eq!(
        font.font_data_and_index().expect("the bytes").index,
        1,
        "the index that goes with the bytes"
    );
    // The bytes are a map of the file and not a copy of it, which would be private memory of the
    // browser for every font file in use (issue #1082). With one process, as here, the service
    // hands the map on as it is.
    assert!(
        matches!(
            font.font_data_and_index().expect("the bytes").data,
            FontData::MemoryMapped(_)
        ),
        "the file of the font was read into memory and not mapped"
    );
    // The face that was made of the bytes, asked for a table of its own. Which letters it has
    // does not tell the two faces apart, and neither does the height of its lines.
    let data = font.font_data_and_index().expect("the bytes").data.clone();
    let face =
        PlatformFont::new_from_template(template, None, &Some(data)).expect("the same face again");
    assert!(
        face.table_for_tag(Tag::new(b"MATH")).is_some(),
        "the font was made from another face of the file: no MATH table"
    );

    proxy.exit();
}
