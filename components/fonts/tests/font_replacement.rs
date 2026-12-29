// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A named font that is not installed is replaced by one with the same letter widths, and by no
//! other (issue #2204). The real system font service and a real `FontContext` are used, on test
//! fonts that a Fontconfig file of the test's own lists under the names that the cases need, so
//! nothing depends on the fonts of the machine.
//!
//! Fontconfig reads its file once in a process, so each case runs this test program again, with
//! that file in the environment.

#![cfg(target_os = "linux")]

mod font_replacement {
    use std::fmt::Write;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::Arc;
    use std::thread;

    use fonts::{FontContext, FontIdentifier, SystemFontService, SystemFontServiceProxy};
    use icu_locale_core::subtags::Language;
    use net_traits::ResourceThreads;
    use paint_api::CrossProcessPaintApi;
    use profile_traits::mem::{ProfilerChan, ProfilerMsg};
    use servo_arc::Arc as ServoArc;
    use servo_base::generic_channel;
    use style::ArcSlice;
    use style::computed_values::font_optical_sizing::T as FontOpticalSizing;
    use style::properties::longhands::font_variant_caps::computed_value::T as FontVariantCaps;
    use style::properties::style_structs::Font as FontStyleStruct;
    use style::values::computed::font::{
        FamilyName, FontFamily, FontFamilyList, FontFamilyNameSyntax, FontStyle, FontSynthesis,
        FontSynthesisStyle, FontWeight, FontWidth, SingleFontFamily,
    };
    use stylo_atoms::Atom;

    const CASE: &str = "PRECK_TEST_FONT_REPLACEMENT";

    /// The test fonts, and the family name under which Fontconfig lists each.
    const FONTS: &[(&str, &str)] = &[
        (
            "dejavu-fonts-ttf-2.37/ttf/DejaVuSans.ttf",
            "Liberation Sans",
        ),
        (
            "dejavu-fonts-ttf-2.37/ttf/DejaVuSans-Bold.ttf",
            "Liberation Sans",
        ),
        (
            "dejavu-fonts-ttf-2.37/ttf/DejaVuSans-Oblique.ttf",
            "Liberation Sans",
        ),
        (
            "dejavu-fonts-ttf-2.37/ttf/DejaVuSans-BoldOblique.ttf",
            "Liberation Sans",
        ),
        (
            "dejavu-fonts-ttf-2.37/ttf/DejaVuSansMono.ttf",
            "Liberation Mono",
        ),
        ("CSSTest/csstest-ascii.ttf", "Another Font"),
        ("CSSTest/csstest-basic-regular.ttf", "Next Font"),
    ];

    /// What Fontconfig names in place of a font that is not installed. The first three are fonts
    /// with the same letter widths, the others are not.
    const ALIASES: &[(&str, &str)] = &[
        ("Arial", "Liberation Sans"),
        ("Courier New", "Liberation Mono"),
        ("Times New Roman", "Liberation Serif"),
        ("Helvetica", "Another Font"),
        ("Calibri", "Another Font"),
        ("Google Sans", "Another Font"),
    ];

    /// What a case has besides [`FONTS`] and [`ALIASES`].
    struct Extra {
        fonts: &'static [(&'static str, &'static str)],
        /// A name for which Fontconfig is told to prefer another font, installed or not.
        preferred: Option<(&'static str, &'static str)>,
    }

    const NOTHING: Extra = Extra {
        fonts: &[],
        preferred: None,
    };

    struct Case {
        context: FontContext,
        proxy: Arc<SystemFontServiceProxy>,
    }

    impl Drop for Case {
        fn drop(&mut self) {
            self.proxy.exit();
        }
    }

    impl Case {
        fn start() -> Case {
            let (profiler, port) = generic_channel::channel::<ProfilerMsg>().expect("a channel");
            thread::spawn(move || while port.recv().is_ok() {});
            let paint = CrossProcessPaintApi::dummy();
            let proxy = SystemFontServiceProxy::new(&SystemFontService::spawn(
                paint.clone(),
                ProfilerChan(profiler),
            ));
            let (core, _) = generic_channel::channel().expect("a channel");
            let context = FontContext::new(proxy.clone(), paint, ResourceThreads::new(core));
            Case { context, proxy }
        }

        /// The file of the font that draws "a" where the style names these families.
        fn draws(&self, families: &[&str], weight: FontWeight, slant: FontStyle) -> String {
            let mut style = FontStyleStruct::initial_values();
            style.set_font_family(FontFamily {
                families: FontFamilyList {
                    list: ArcSlice::from_iter(families.iter().map(|name| family(name))),
                },
                is_system_font: false,
                is_initial: false,
            });
            style.set_font_style(slant);
            style.set_font_weight(weight);
            style.set_font_width(FontWidth::hundred());
            style.set_font_variant_caps(FontVariantCaps::Normal);
            style.set_font_optical_sizing(FontOpticalSizing::Auto);
            style.set_font_synthesis_weight(FontSynthesis::Auto);
            style.set_font_synthesis_style(FontSynthesisStyle::Auto);
            let font = self
                .context
                .font_group(ServoArc::new(style))
                .find_by_codepoint(&self.context, 'a', None, Language::UNKNOWN)
                .expect("a font");
            let FontIdentifier::Local(ref identifier) = *font.identifier() else {
                panic!("a system font");
            };
            Path::new(&*identifier.path)
                .file_name()
                .expect("a file name")
                .to_string_lossy()
                .into_owned()
        }

        /// The same for one name followed by "Next Font", in the regular face.
        fn regular(&self, name: &str) -> String {
            self.draws(
                &[name, "Next Font"],
                FontWeight::normal(),
                FontStyle::normal(),
            )
        }
    }

    fn family(name: &str) -> SingleFontFamily {
        SingleFontFamily::FamilyName(FamilyName {
            name: Atom::from(name),
            syntax: FontFamilyNameSyntax::Quoted,
        })
    }

    const NEXT: &str = "csstest-basic-regular.ttf";

    fn same_widths(case: &Case) {
        assert_eq!(case.regular("Arial"), "DejaVuSans.ttf");
        assert_eq!(case.regular("aRIAL"), "DejaVuSans.ttf");
        assert_eq!(case.regular("Courier New"), "DejaVuSansMono.ttf");
        // Under its other name, as in Chromium.
        assert_eq!(case.regular("Helvetica"), "DejaVuSans.ttf");
        assert_eq!(case.regular("Courier"), "DejaVuSansMono.ttf");
    }

    fn other_widths(case: &Case) {
        // A font that Fontconfig names, but with other widths.
        assert_eq!(case.regular("Calibri"), NEXT);
        assert_eq!(case.regular("Google Sans"), NEXT);
        // No alias at all: Fontconfig answers with some font all the same.
        assert_eq!(case.regular("Cambria"), NEXT);
        assert_eq!(case.regular("Preck No Such Font"), NEXT);
        assert_eq!(
            case.draws(
                &["Preck No Such Font", "Arial", "Next Font"],
                FontWeight::normal(),
                FontStyle::normal()
            ),
            "DejaVuSans.ttf"
        );
    }

    fn installed_first(case: &Case) {
        assert_eq!(case.regular("Times New Roman"), "csstest-verify.ttf");
    }

    /// Fontconfig has no font of the same widths for "Times New Roman" here.
    fn other_name_installed(case: &Case) {
        assert_eq!(case.regular("Times New Roman"), "csstest-verify.ttf");
    }

    fn faces(case: &Case) {
        let draws = |weight, slant| case.draws(&["Arial"], weight, slant);
        assert_eq!(
            draws(FontWeight::BOLD, FontStyle::normal()),
            "DejaVuSans-Bold.ttf"
        );
        assert_eq!(
            draws(FontWeight::normal(), FontStyle::ITALIC),
            "DejaVuSans-Oblique.ttf"
        );
        assert_eq!(
            draws(FontWeight::BOLD, FontStyle::ITALIC),
            "DejaVuSans-BoldOblique.ttf"
        );
    }

    /// `@font-face { src: local(...) }` asks with no descriptor, and is given only a font that is
    /// installed under the name, as in Chromium.
    fn local(case: &Case) {
        for name in ["Arial", "Helvetica", "Courier New"] {
            let templates = case.proxy.find_matching_font_templates(None, &family(name));
            assert!(templates.is_empty(), "{name}");
        }
        let installed = case
            .proxy
            .find_matching_font_templates(None, &family("Liberation Sans"));
        assert_eq!(installed.len(), 4);
    }

    fn configuration(directory: &Path, fonts: &Path, extra: &Extra) -> PathBuf {
        let mut configuration = format!(
            "<?xml version=\"1.0\"?>\n<fontconfig>\n<dir>{}</dir>\n<cachedir>{}</cachedir>\n",
            fonts.display(),
            directory.join("cache").display()
        );
        for (file, family) in FONTS.iter().chain(extra.fonts) {
            let name = Path::new(file).file_name().expect("a file name");
            let support = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/support")
                .join(file);
            std::fs::copy(support, fonts.join(name)).expect("a copy of a test font");
            writeln!(
                configuration,
                "<match target=\"scan\"><test name=\"file\" compare=\"contains\">\
                 <string>/{}</string></test><edit name=\"family\" mode=\"assign_replace\">\
                 <string>{family}</string></edit></match>",
                name.to_string_lossy()
            )
            .expect("a string");
        }
        for (name, other) in ALIASES {
            writeln!(
                configuration,
                "<alias binding=\"same\"><family>{name}</family>\
                 <accept><family>{other}</family></accept></alias>"
            )
            .expect("a string");
        }
        if let Some((name, other)) = extra.preferred {
            writeln!(
                configuration,
                "<alias binding=\"same\"><family>{name}</family>\
                 <prefer><family>{other}</family></prefer></alias>"
            )
            .expect("a string");
        }
        configuration.push_str("</fontconfig>\n");
        let path = directory.join("fonts.conf");
        std::fs::write(&path, configuration).expect("a Fontconfig file");
        path
    }

    /// Run `test` of this program again, on fonts of its own.
    fn run(test: &str, extra: Extra, case: fn(&Case)) {
        if std::env::var_os(CASE).is_some() {
            case(&Case::start());
            println!("the case ran");
            return;
        }
        let directory = std::env::temp_dir().join(format!(
            "preck-font-replacement-{}-{test}",
            std::process::id()
        ));
        let fonts = directory.join("fonts");
        std::fs::create_dir_all(&fonts).expect("a directory");
        let output = Command::new(std::env::current_exe().expect("this program"))
            .args([
                &format!("font_replacement::{test}"),
                "--exact",
                "--nocapture",
            ])
            .env(CASE, "1")
            .env("FONTCONFIG_FILE", configuration(&directory, &fonts, &extra))
            .output()
            .expect("this program runs again");
        let _ = std::fs::remove_dir_all(&directory);
        let said = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && said.contains("the case ran"),
            "{said}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn a_font_with_the_same_widths_takes_the_place_of_a_missing_one() {
        run(
            "a_font_with_the_same_widths_takes_the_place_of_a_missing_one",
            NOTHING,
            same_widths,
        );
    }

    #[test]
    fn a_name_without_a_font_of_the_same_widths_is_passed_over() {
        run(
            "a_name_without_a_font_of_the_same_widths_is_passed_over",
            NOTHING,
            other_widths,
        );
    }

    #[test]
    fn an_installed_font_wins_over_a_replacement() {
        run(
            "an_installed_font_wins_over_a_replacement",
            Extra {
                fonts: &[
                    (
                        "dejavu-fonts-ttf-2.37/ttf/DejaVuSerif.ttf",
                        "Liberation Serif",
                    ),
                    ("CSSTest/csstest-verify.ttf", "Times New Roman"),
                ],
                preferred: Some(("Times New Roman", "Liberation Serif")),
            },
            installed_first,
        );
    }

    #[test]
    fn a_font_installed_under_the_other_name_is_taken() {
        run(
            "a_font_installed_under_the_other_name_is_taken",
            Extra {
                fonts: &[("CSSTest/csstest-verify.ttf", "Times")],
                preferred: None,
            },
            other_name_installed,
        );
    }

    #[test]
    fn a_replacement_has_its_bold_and_italic_faces() {
        run(
            "a_replacement_has_its_bold_and_italic_faces",
            NOTHING,
            faces,
        );
    }

    #[test]
    fn local_is_given_no_replacement() {
        run("local_is_given_no_replacement", NOTHING, local);
    }
}
