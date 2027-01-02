/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::sync::Arc;

use app_units::Au;
use fonts::{
    FallbackFontSelectionOptions, FontContext, FontDataAndIndex, FontDescriptor,
    FontFamilyDescriptor, FontSearchScope, fallback_font_families,
};
use icu_locale_core::subtags::Language;
use net_traits::image_cache::FontResolver;
use parking_lot::Mutex;
use resvg::usvg::{Font, FontFamily, FontKey, FontStretch, FontStyle};
use rustc_hash::{FxHashMap, FxHashSet};
use style::computed_values::font_optical_sizing::T as FontOpticalSizing;
use style::properties::longhands::font_variant_caps::computed_value::T as FontVariantCaps;
use style::values::computed::font::{
    FamilyName, FontFamilyNameSyntax, GenericFontFamily, SingleFontFamily,
};
use style::values::computed::{
    FontStyle as ServoFontStyle, FontSynthesis, FontSynthesisStyle, FontWeight,
    FontWidth as ServoFontWidth,
};
use webrender_api::FontVariation;

/// Used to dynamically query fonts used in SVGs and insert them into the fontDB used when rasterizing.
#[derive(MallocSizeOf)]
pub struct SvgFontResolver {
    #[conditional_malloc_size_of]
    context: Arc<FontContext>,
    /// A small cache mapping [`resvg::usvg::Font`] to [`resvg::usvg::FontKey`], with the
    /// [`FontContext::web_font_generation`] that it was filled at.
    font_cache: Mutex<(usize, FxHashMap<Font, FontKey>)>,
    /// A small cache for the Fallback
    fallback_cache: Mutex<FxHashMap<(char, Font), FxHashSet<FontKey>>>,
    /// The main database storing the FontData
    database: Mutex<Vec<FontDataAndIndex>>,
}

impl SvgFontResolver {
    pub(crate) fn new(context: Arc<FontContext>) -> Self {
        Self {
            context,
            database: Mutex::new(Vec::new()),
            font_cache: Mutex::default(),
            fallback_cache: Mutex::new(FxHashMap::default()),
        }
    }

    /// The key of a font. A font that is already in the database keeps the key that it has: `usvg`
    /// tells by the key which fonts it has used, and the data is kept only once.
    fn key_for(&self, font: &FontDataAndIndex) -> FontKey {
        let mut database = self.database.lock();
        let position = database
            .iter()
            .position(|known| is_same_font(known, font))
            .unwrap_or_else(|| {
                database.push(font.clone());
                database.len() - 1
            });
        FontKey(position as u64)
    }
}

fn is_same_font(one: &FontDataAndIndex, other: &FontDataAndIndex) -> bool {
    let (one_data, other_data) = (one.data.as_ref(), other.data.as_ref());
    // The bytes are only read if two fonts of the same size are at different places in memory.
    one.index == other.index && (std::ptr::eq(one_data, other_data) || one_data == other_data)
}

fn font_to_fontdescriptor(font: &Font) -> FontDescriptor {
    let style = match font.style() {
        FontStyle::Normal => ServoFontStyle::normal(),
        FontStyle::Italic => ServoFontStyle::ITALIC,
        FontStyle::Oblique => ServoFontStyle::OBLIQUE,
    };

    let width = match font.stretch() {
        FontStretch::UltraCondensed => ServoFontWidth::ULTRA_CONDENSED,
        FontStretch::ExtraCondensed => ServoFontWidth::EXTRA_CONDENSED,
        FontStretch::Condensed => ServoFontWidth::CONDENSED,
        FontStretch::SemiCondensed => ServoFontWidth::SEMI_CONDENSED,
        FontStretch::Normal => ServoFontWidth::NORMAL,
        FontStretch::SemiExpanded => ServoFontWidth::SEMI_EXPANDED,
        FontStretch::Expanded => ServoFontWidth::EXPANDED,
        FontStretch::ExtraExpanded => ServoFontWidth::EXTRA_EXPANDED,
        FontStretch::UltraExpanded => ServoFontWidth::ULTRA_EXPANDED,
    };

    let variation_settings = font
        .variations()
        .iter()
        .map(|variation| FontVariation {
            tag: u32::from_be_bytes(variation.tag),
            value: variation.value,
        })
        .collect();

    FontDescriptor {
        weight: FontWeight::from_float(font.weight() as f32),
        width,
        style,
        variant: FontVariantCaps::Normal,
        pt_size: Au::from_px(16),
        variation_settings,
        synthesis_weight: FontSynthesis::Auto,
        synthesis_style: FontSynthesisStyle::Auto,
        synthesis_small_caps: FontSynthesis::Auto,
        optical_sizing: FontOpticalSizing::Auto,
    }
}

fn fallback_descriptor() -> FontDescriptor {
    FontDescriptor {
        weight: FontWeight::normal(),
        width: ServoFontWidth::hundred(),
        style: ServoFontStyle::normal(),
        variant: FontVariantCaps::Normal,
        pt_size: Au::from_px(16),
        variation_settings: vec![],
        synthesis_weight: FontSynthesis::Auto,
        synthesis_style: FontSynthesisStyle::Auto,
        synthesis_small_caps: FontSynthesis::Auto,
        optical_sizing: FontOpticalSizing::Auto,
    }
}

fn fontfamily_to_singlefontfamily(family: &FontFamily) -> SingleFontFamily {
    match family {
        FontFamily::Serif => SingleFontFamily::Generic(GenericFontFamily::Serif),
        FontFamily::SansSerif => SingleFontFamily::Generic(GenericFontFamily::SansSerif),
        FontFamily::Cursive => SingleFontFamily::Generic(GenericFontFamily::Cursive),
        FontFamily::Fantasy => SingleFontFamily::Generic(GenericFontFamily::Fantasy),
        FontFamily::Monospace => SingleFontFamily::Generic(GenericFontFamily::Monospace),
        FontFamily::Named(name) => SingleFontFamily::FamilyName(FamilyName {
            name: name.as_str().into(),
            syntax: FontFamilyNameSyntax::Quoted,
        }),
    }
}

impl resvg::usvg::FontResolver for SvgFontResolver {
    fn select_font(&self, font: &Font) -> Option<resvg::usvg::FontKey> {
        // A web font that has come since can stand before what was found.
        let generation = self.context.web_font_generation();
        {
            let (cached_generation, cache) = &mut *self.font_cache.lock();
            if *cached_generation != generation {
                *cached_generation = generation;
                cache.clear();
            } else if let Some(font_key) = cache.get(font) {
                return Some(*font_key);
            }
        }

        let font_descriptor = font_to_fontdescriptor(font);

        for family in font.families() {
            let family_descriptor = FontFamilyDescriptor::new(
                fontfamily_to_singlefontfamily(family),
                FontSearchScope::Any,
            );

            let Some(font_template) = self
                .context
                .matching_templates(&font_descriptor, &family_descriptor)
                .into_iter()
                .next()
            else {
                log::debug!(
                    "Cannot find matching font_template from font {font:?}, font-descriptor {font_descriptor:?}, family_descriptor: {family_descriptor:?} for this family {family:?}"
                );
                continue;
            };

            let Some(font_ref) = self.context.font(font_template, &font_descriptor) else {
                continue;
            };

            let Ok(data_and_index) = font_ref.font_data_and_index() else {
                continue;
            };

            let font_key = self.key_for(data_and_index);
            // Another thread may have emptied the cache for newer web fonts during the search.
            let (cached_generation, cache) = &mut *self.font_cache.lock();
            if *cached_generation == generation {
                cache.insert(font.clone(), font_key);
            }
            return Some(font_key);
        }

        None
    }

    fn select_fallback(
        &self,
        character: char,
        font: &Font,
        used: &[resvg::usvg::FontKey],
    ) -> Option<resvg::usvg::FontKey> {
        if let Some(key_set) = self.fallback_cache.lock().get(&(character, font.clone())) {
            let used_hashset = FxHashSet::from_iter(used.iter().cloned());
            if let Some(valid_key) = key_set.difference(&used_hashset).next() {
                return Some(*valid_key);
            }
        }

        let fallback_options =
            FallbackFontSelectionOptions::new(character, None, Language::UNKNOWN);

        for family in fallback_font_families(fallback_options) {
            let family = FontFamilyDescriptor::new(
                SingleFontFamily::FamilyName(FamilyName {
                    name: family.into(),
                    syntax: FontFamilyNameSyntax::Quoted,
                }),
                FontSearchScope::Any,
            );
            let fallback_descriptor = fallback_descriptor();

            let font_templates = self
                .context
                .matching_templates(&fallback_descriptor, &family);

            for font_template in font_templates {
                let Some(font_ref) = self.context.font(font_template, &fallback_descriptor) else {
                    continue;
                };
                if !font_ref.has_glyph_for(character) {
                    continue;
                }

                let Ok(data_and_index) = font_ref.font_data_and_index() else {
                    continue;
                };

                let font_key = self.key_for(data_and_index);
                if used.contains(&font_key) {
                    continue;
                }

                let mut fallback_cache = self.fallback_cache.lock();
                let entry = fallback_cache.entry((character, font.clone())).or_default();
                entry.insert(font_key);

                return Some(font_key);
            }
        }
        None
    }

    fn load(&self, key: resvg::usvg::FontKey) -> Option<resvg::usvg::FontData> {
        self.database
            .lock()
            .get(key.0 as usize)
            .map(|data_and_index| resvg::usvg::FontData {
                data: Arc::new(data_and_index.data.clone()),
                index: data_and_index.index,
            })
    }
}

impl FontResolver for SvgFontResolver {}
