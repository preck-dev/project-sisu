/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// The tests are the same on every platform; only the way that the test fonts are made differs
// (see `TestContext::make_template`). The test fonts are not installed, so they have no system
// identifier. Where the backend reads a system font from a path (Linux, Android and FreeBSD),
// the test fonts are system fonts named by their paths. Windows and macOS ask the operating
// system for a system font by name, which cannot find a font that is not installed, so there
// the test fonts are made from their bytes, as web fonts are.
mod font_context {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
    use std::thread;

    use app_units::Au;
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "freebsd")))]
    use fonts::CSSFontFaceDescriptors;
    use fonts::{
        FallbackFontSelectionOptions, FontContext, FontDescriptor, FontFamilyDescriptor,
        FontIdentifier, FontSearchScope, FontTemplate, FontTemplates, SystemFontServiceMessage,
        SystemFontServiceProxy, SystemFontServiceProxySender, fallback_font_families,
    };
    #[cfg(any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "windows"
    ))]
    use fonts::{
        FontData, FontDataAndIndex, FontTemplateDescriptor, LocalFontIdentifier, SkrifaFont,
    };
    use icu_locale_core::subtags::Language;
    use net_traits::ResourceThreads;
    use paint_api::{CrossProcessPaintApi, unused_font_instance_key, unused_font_key};
    use parking_lot::Mutex;
    use servo_arc::Arc as ServoArc;
    use servo_base::generic_channel::{self, GenericReceiver};
    use servo_base::id::PainterId;
    #[cfg(any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "windows"
    ))]
    use skrifa::font::Blob;
    use style::ArcSlice;
    use style::computed_values::font_optical_sizing::T as FontOpticalSizing;
    use style::properties::longhands::font_variant_caps::computed_value::T as FontVariantCaps;
    use style::properties::style_structs::Font as FontStyleStruct;
    use style::values::computed::font::{
        FamilyName, FontFamily, FontFamilyList, FontFamilyNameSyntax, FontStyle, FontSynthesis,
        FontSynthesisStyle, FontWeight, FontWidth, SingleFontFamily,
    };
    use stylo_atoms::Atom;
    use webrender_api::{
        FontInstanceFlags, FontInstanceKey, FontInstanceOptions, FontInstancePlatformOptions,
        FontKey, IdNamespace,
    };

    struct TestContext {
        context: FontContext,
        system_font_service: Arc<MockSystemFontService>,
        system_font_service_proxy: Arc<SystemFontServiceProxy>,
    }

    impl TestContext {
        fn new() -> TestContext {
            let (system_font_service, system_font_service_proxy) = MockSystemFontService::spawn();
            let (core_sender, _) = generic_channel::channel().unwrap();
            let mock_resource_threads = ResourceThreads::new(core_sender);
            let mock_paint_api = CrossProcessPaintApi::dummy();

            let test_context = Self {
                context: FontContext::new(
                    system_font_service_proxy.clone(),
                    mock_paint_api,
                    mock_resource_threads,
                ),
                system_font_service,
                system_font_service_proxy,
            };

            test_context.add_family("CSSTest ASCII", "csstest-ascii");
            test_context.add_family("CSSTest Basic", "csstest-basic-regular");
            // The font that the platform asks for first when no family has the glyph.
            test_context.add_family(
                fallback_font_families(FallbackFontSelectionOptions::default())[0],
                "csstest-basic-regular",
            );
            #[cfg(any(
                target_os = "linux",
                target_os = "android",
                target_os = "freebsd",
                target_os = "windows"
            ))]
            test_context.add_moved_family();

            test_context
        }

        /// Add a family of one face, the test font of the file `name`, to the mock font service.
        fn add_family(&self, family: &str, name: &str) {
            let mut templates = FontTemplates::default();
            templates.add_template(self.make_template(name));
            self.system_font_service
                .families
                .lock()
                .insert(family.to_owned(), templates);
        }

        /// The name of the file of a test font, which is how the tests tell the fonts apart.
        fn face_name(&self, identifier: &FontIdentifier) -> String {
            self.system_font_service
                .face_names
                .lock()
                .get(identifier)
                .cloned()
                .expect("Could not extract font face name.")
        }

        /// A test font that is a system font named by the path of its file.
        #[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd"))]
        fn make_template(&self, name: &str) -> FontTemplate {
            let path = support_path(&format!("{name}.ttf"));
            self.make_template_at(name, path.clone(), &path)
        }

        /// A test font that is a system font named by `path`, and described by the file at `file`.
        #[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd"))]
        fn make_template_at(
            &self,
            name: &str,
            path: PathBuf,
            file: &std::path::Path,
        ) -> FontTemplate {
            let local_font_identifier = LocalFontIdentifier {
                path: path.to_str().expect("Could not load test font").into(),
                face_index: 0,
                named_instance_index: 0,
            };

            let bytes = std::fs::read(file).unwrap();
            let skrifa_font = SkrifaFont::new(Blob::Shared(Arc::new(bytes)), 0).unwrap();
            let descriptor = FontTemplateDescriptor::from_skrifa_font(&skrifa_font);

            let identifier = FontIdentifier::Local(local_font_identifier);
            self.system_font_service
                .face_names
                .lock()
                .insert(identifier.clone(), name.to_owned());
            FontTemplate::new(identifier, descriptor, None)
        }

        /// A system font that Windows names by family, described by the file of the test font
        /// `name`. No font of the family `family` is installed.
        #[cfg(target_os = "windows")]
        fn make_system_template(&self, name: &str, family: &str) -> FontTemplate {
            let local_font_identifier = LocalFontIdentifier {
                font_descriptor: Arc::new(dwrote::FontDescriptor {
                    family_name: family.to_owned(),
                    weight: dwrote::FontWeight::Regular,
                    stretch: dwrote::FontStretch::Normal,
                    style: dwrote::FontStyle::Normal,
                }),
                face_index: 0,
            };

            let bytes = std::fs::read(support_path(&format!("{name}.ttf"))).unwrap();
            let skrifa_font = SkrifaFont::new(Blob::Shared(Arc::new(bytes)), 0).unwrap();
            let descriptor = FontTemplateDescriptor::from_skrifa_font(&skrifa_font);

            let identifier = FontIdentifier::Local(local_font_identifier);
            self.system_font_service
                .face_names
                .lock()
                .insert(identifier.clone(), name.to_owned());
            FontTemplate::new(identifier, descriptor, None)
        }

        #[cfg(target_os = "windows")]
        fn add_moved_family(&self) {
            // A font whose bytes the service sends, and a font that is installed and whose
            // bytes it does not send.
            for (family, system_family) in [
                ("CSSTest Moved", MOVED_FAMILY),
                ("CSSTest Unreadable", "Arial"),
            ] {
                let mut templates = FontTemplates::default();
                templates.add_template(
                    self.make_system_template("csstest-basic-regular", system_family),
                );
                self.system_font_service
                    .families
                    .lock()
                    .insert(family.to_owned(), templates);
            }
        }

        /// A family of a font whose path does not exist, for the test that a system font is
        /// made from the bytes of the font service.
        #[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd"))]
        fn add_moved_family(&self) {
            let mut templates = FontTemplates::default();
            templates.add_template(self.make_template_at(
                "csstest-basic-regular",
                PathBuf::from(MOVED_DIRECTORY).join("csstest-basic-regular.ttf"),
                &support_path("csstest-basic-regular.ttf"),
            ));
            self.system_font_service
                .families
                .lock()
                .insert("CSSTest Moved".to_owned(), templates);
        }

        /// A test font made from the bytes of its file. The identifier is that of a font made
        /// from an array buffer, and this context holds the bytes. The sanitiser that a web font
        /// goes through is left out: it rejects the hand-made test fonts, which the platforms
        /// read without trouble.
        #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "freebsd")))]
        fn make_template(&self, name: &str) -> FontTemplate {
            let bytes = std::fs::read(support_path(&format!("{name}.ttf"))).unwrap();
            let (_, template) = self
                .context
                .construct_web_font_from_sanitised_data(
                    fonts::FontData::from_vec(bytes),
                    CSSFontFaceDescriptors::new(name),
                )
                .expect("Could not load test font");
            self.system_font_service
                .face_names
                .lock()
                .insert(template.identifier().clone(), name.to_owned());
            template
        }
    }

    impl Drop for TestContext {
        fn drop(&mut self) {
            self.system_font_service_proxy.exit();
        }
    }

    struct MockSystemFontService {
        families: Mutex<HashMap<String, FontTemplates>>,
        /// The name of the file of each test font.
        face_names: Mutex<HashMap<FontIdentifier, String>>,
        find_font_count: AtomicI32,
        /// How many times the bytes of a font were asked for.
        #[cfg_attr(
            not(any(target_os = "linux", target_os = "android", target_os = "freebsd")),
            allow(dead_code)
        )]
        font_data_count: AtomicI32,
        /// Whether the service answers nothing.
        silent: AtomicBool,
    }

    /// The directory a test font's path names, if the font has been "moved": the path of a
    /// font in `MOVED_DIRECTORY` does not exist, and the mock service, which is the only one
    /// that may read files, serves the bytes of the font of that name from `tests/support`.
    #[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd"))]
    const MOVED_DIRECTORY: &str = "/nonexistent-preck-test-fonts";

    /// A family name that no installed font has: only the mock service, which sends the bytes of
    /// a test font for it, knows such a font.
    #[cfg(target_os = "windows")]
    const MOVED_FAMILY: &str = "Preck Test Font That Is Not Installed";

    fn support_path(name: &str) -> PathBuf {
        let mut path: PathBuf = [env!("CARGO_MANIFEST_DIR"), "tests", "support", "CSSTest"]
            .iter()
            .collect();
        path.push(name);
        path
    }

    impl MockSystemFontService {
        fn spawn() -> (Arc<MockSystemFontService>, Arc<SystemFontServiceProxy>) {
            let (sender, receiver) = generic_channel::channel().unwrap();
            let system_font_service = Arc::new(Self::new());

            let system_font_service_clone = system_font_service.clone();
            thread::Builder::new()
                .name("MockSystemFontService".to_owned())
                .spawn(move || system_font_service_clone.run(receiver))
                .expect("Thread spawning failed");
            (
                system_font_service,
                SystemFontServiceProxy::new(&SystemFontServiceProxySender(sender)),
            )
        }

        fn run(&self, receiver: GenericReceiver<SystemFontServiceMessage>) {
            loop {
                let message = receiver.recv().unwrap();
                // A silent service drops what it is asked, and the sender of the answer with it.
                if self.silent.load(Ordering::Relaxed) &&
                    !matches!(message, SystemFontServiceMessage::Exit(..))
                {
                    continue;
                }
                match message {
                    SystemFontServiceMessage::GetFontTemplates(
                        descriptor_to_match,
                        font_family,
                        result_sender,
                    ) => {
                        self.find_font_count.fetch_add(1, Ordering::Relaxed);

                        let SingleFontFamily::FamilyName(family_name) = font_family else {
                            let _ = result_sender.send(vec![]);
                            continue;
                        };

                        // A family that the service does not hold has no templates. The
                        // fallback families that a platform asks for differ by platform, by
                        // character and by presentation, and the service holds one of them.
                        let _ = result_sender.send(
                            self.families
                                .lock()
                                .get_mut(&*family_name.name)
                                .map(|family| {
                                    family.find_for_descriptor(descriptor_to_match.as_ref())
                                })
                                .unwrap_or_default()
                                .into_iter()
                                .map(|template| template.borrow().clone())
                                .collect(),
                        );
                    },
                    SystemFontServiceMessage::GetFontInstanceKey(_, result_sender) |
                    SystemFontServiceMessage::GetFontInstance(_, _, _, _, _, _, result_sender) => {
                        let _ = result_sender.send(FontInstanceKey(IdNamespace(0), 0));
                    },
                    SystemFontServiceMessage::GetFontData(identifier, result_sender) => {
                        self.font_data_count.fetch_add(1, Ordering::Relaxed);
                        // Only the backends that make a system font from its bytes ask for
                        // them (`PlatformFont::LOCAL_FONTS_FROM_DATA`).
                        #[cfg(any(
                            target_os = "linux",
                            target_os = "android",
                            target_os = "freebsd"
                        ))]
                        let data = {
                            let path = PathBuf::from(&*identifier.path);
                            let path = match path.strip_prefix(MOVED_DIRECTORY) {
                                Ok(name) => support_path(name.to_str().unwrap()),
                                Err(_) => path,
                            };
                            std::fs::read(path).ok().map(|bytes| FontDataAndIndex {
                                data: FontData::from_vec(bytes),
                                index: identifier.index(),
                            })
                        };
                        #[cfg(target_os = "windows")]
                        let data =
                            (identifier.font_descriptor.family_name == MOVED_FAMILY).then(|| {
                                FontDataAndIndex {
                                    data: FontData::from_vec(
                                        std::fs::read(support_path("csstest-basic-regular.ttf"))
                                            .unwrap(),
                                    ),
                                    index: identifier.index(),
                                }
                            });
                        #[cfg(target_os = "macos")]
                        let data = {
                            let _ = identifier;
                            None
                        };
                        let _ = result_sender.send(data);
                    },
                    SystemFontServiceMessage::GetFontKey(_, result_sender) => {
                        let _ = result_sender.send(FontKey(IdNamespace(0), 0));
                    },
                    SystemFontServiceMessage::Exit(result_sender) => {
                        let _ = result_sender.send(());
                        break;
                    },
                    SystemFontServiceMessage::PrefetchFontKeys(_) => {},
                    SystemFontServiceMessage::Ping => {},
                    SystemFontServiceMessage::CollectMemoryReport(..) => {},
                    SystemFontServiceMessage::ForProcess(..) |
                    SystemFontServiceMessage::ProcessEnded(_) => unreachable!("the gate's own"),
                }
            }
        }

        fn new() -> Self {
            Self {
                families: Default::default(),
                face_names: Default::default(),
                find_font_count: AtomicI32::new(0),
                font_data_count: AtomicI32::new(0),
                silent: AtomicBool::new(false),
            }
        }
    }

    fn family_name(name: &str) -> FamilyName {
        FamilyName {
            name: Atom::from(name),
            syntax: FontFamilyNameSyntax::Quoted,
        }
    }

    fn style() -> FontStyleStruct {
        let mut style = FontStyleStruct::initial_values();
        style.compute_font_hash();
        style
    }

    fn font_family(names: Vec<&str>) -> FontFamily {
        let names = names.into_iter().map(|name| {
            SingleFontFamily::FamilyName(FamilyName {
                name: Atom::from(name),
                syntax: FontFamilyNameSyntax::Quoted,
            })
        });

        FontFamily {
            families: FontFamilyList {
                list: ArcSlice::from_iter(names),
            },
            is_system_font: false,
            is_initial: false,
        }
    }

    /// Issue #2327: a font service that does not answer gives an empty result, which is not
    /// kept, and nothing panics.
    #[test]
    fn a_font_service_that_does_not_answer_gives_an_empty_result() {
        let test = TestContext::new();
        let group = |name: &str| {
            let mut style = style();
            style.set_font_family(font_family(vec![name]));
            style.compute_font_hash();
            test.context.font_group(ServoArc::new(style))
        };
        let font = group("CSSTest ASCII")
            .first(&test.context)
            .expect("the service answers");
        let painter_id = PainterId::from(IdNamespace(3));
        let unused = unused_font_instance_key(painter_id);
        let proxy = &test.system_font_service_proxy;

        test.system_font_service
            .silent
            .store(true, Ordering::Relaxed);
        assert!(group("CSSTest Basic").first(&test.context).is_none());
        let basic = SingleFontFamily::FamilyName(family_name("CSSTest Basic"));
        assert!(proxy.find_matching_font_templates(None, &basic).is_empty());
        assert_eq!(
            font.key(painter_id, &test.context, FontInstanceFlags::empty()),
            unused
        );
        assert_eq!(
            proxy.generate_font_key(painter_id),
            unused_font_key(painter_id)
        );
        assert_eq!(proxy.generate_font_instance_key(painter_id), unused);
        assert_eq!(
            proxy.get_system_font_instance(
                (*font.identifier()).clone(),
                Au::from_px(16),
                FontInstanceOptions::default(),
                FontInstancePlatformOptions::default(),
                Vec::new(),
                painter_id,
            ),
            unused
        );

        // Neither the templates that did not come nor the key that did not were kept.
        test.system_font_service
            .silent
            .store(false, Ordering::Relaxed);
        assert!(!proxy.find_matching_font_templates(None, &basic).is_empty());
        assert_eq!(
            font.key(painter_id, &test.context, FontInstanceFlags::empty()),
            FontInstanceKey(IdNamespace(0), 0)
        );
    }

    #[test]
    fn test_font_group_is_cached_by_style() {
        let context = TestContext::new();

        let style1 = style();

        let mut style2 = style();
        style2.set_font_style(FontStyle::ITALIC);

        assert!(
            std::ptr::eq(
                &*context.context.font_group(ServoArc::new(style1.clone())),
                &*context.context.font_group(ServoArc::new(style1.clone())),
            ),
            "the same font group should be returned for two styles with the same hash"
        );

        assert!(
            !std::ptr::eq(
                &*context.context.font_group(ServoArc::new(style1.clone())),
                &*context.context.font_group(ServoArc::new(style2.clone())),
            ),
            "different font groups should be returned for two styles with different hashes"
        )
    }

    #[test]
    fn test_font_group_find_by_codepoint() {
        let mut context = TestContext::new();

        let mut style = style();
        style.set_font_family(font_family(vec!["CSSTest ASCII", "CSSTest Basic"]));

        let group = context.context.font_group(ServoArc::new(style));

        let font = group
            .find_by_codepoint(&mut context.context, 'a', None, Language::UNKNOWN)
            .unwrap();
        assert_eq!(&context.face_name(&font.identifier()), "csstest-ascii");
        assert_eq!(
            context
                .system_font_service
                .find_font_count
                .fetch_add(0, Ordering::Relaxed),
            1,
            "only the first font in the list should have been loaded"
        );

        let font = group
            .find_by_codepoint(&mut context.context, 'a', None, Language::UNKNOWN)
            .unwrap();
        assert_eq!(&context.face_name(&font.identifier()), "csstest-ascii");
        assert_eq!(
            context
                .system_font_service
                .find_font_count
                .fetch_add(0, Ordering::Relaxed),
            1,
            "we shouldn't load the same font a second time"
        );

        let font = group
            .find_by_codepoint(&mut context.context, 'á', None, Language::UNKNOWN)
            .unwrap();
        assert_eq!(
            &context.face_name(&font.identifier()),
            "csstest-basic-regular"
        );
        assert_eq!(
            context
                .system_font_service
                .find_font_count
                .fetch_add(0, Ordering::Relaxed),
            2,
            "both fonts should now have been loaded"
        );
    }

    #[test]
    fn test_font_fallback() {
        let mut context = TestContext::new();

        let mut style = style();
        style.set_font_family(font_family(vec!["CSSTest ASCII"]));

        let group = context.context.font_group(ServoArc::new(style));

        let font = group
            .find_by_codepoint(&mut context.context, 'a', None, Language::UNKNOWN)
            .unwrap();
        assert_eq!(
            &context.face_name(&font.identifier()),
            "csstest-ascii",
            "a family in the group should be used if there is a matching glyph"
        );

        let font = group
            .find_by_codepoint(&mut context.context, 'á', None, Language::UNKNOWN)
            .unwrap();
        assert_eq!(
            &context.face_name(&font.identifier()),
            "csstest-basic-regular",
            "a fallback font should be used if there is no matching glyph in the group"
        );
    }

    #[test]
    fn test_font_template_is_cached() {
        let context = TestContext::new();

        let mut font_descriptor = FontDescriptor {
            weight: FontWeight::normal(),
            width: FontWidth::hundred(),
            style: FontStyle::normal(),
            variant: FontVariantCaps::Normal,
            pt_size: Au(10),
            variation_settings: vec![],
            synthesis_weight: FontSynthesis::Auto,
            synthesis_style: FontSynthesisStyle::Auto,
            synthesis_small_caps: FontSynthesis::Auto,
            optical_sizing: FontOpticalSizing::Auto,
        };

        let family = SingleFontFamily::FamilyName(FamilyName {
            name: "CSSTest Basic".into(),
            syntax: FontFamilyNameSyntax::Quoted,
        });
        let family_descriptor = FontFamilyDescriptor::new(family, FontSearchScope::Any);

        let font_template = context
            .context
            .matching_templates(&font_descriptor, &family_descriptor)[0]
            .clone();

        let _ = context
            .context
            .matching_templates(&font_descriptor, &family_descriptor);

        assert_eq!(
            context
                .system_font_service
                .find_font_count
                .fetch_add(0, Ordering::Relaxed),
            1,
            "we should only have requested matching templates from the font service once"
        );

        let font1 = context
            .context
            .font(font_template.clone(), &font_descriptor)
            .unwrap();

        font_descriptor.pt_size = Au(20);
        let font2 = context
            .context
            .font(font_template.clone(), &font_descriptor)
            .unwrap();

        assert_ne!(
            font1.descriptor.pt_size, font2.descriptor.pt_size,
            "the same font should not have been returned"
        );

        assert_eq!(
            context
                .system_font_service
                .find_font_count
                .fetch_add(0, Ordering::Relaxed),
            1,
            "we should only have fetched the template data from the cache thread once"
        );
    }

    /// A system font whose bytes the service does not send is not made: asking DirectWrite for it
    /// by name, which would find this one, opens its file in this process.
    #[cfg(target_os = "windows")]
    #[test]
    fn a_system_font_whose_bytes_are_not_sent_is_not_looked_up_by_name() {
        let context = TestContext::new();

        let font_descriptor = FontDescriptor {
            weight: FontWeight::normal(),
            width: FontWidth::hundred(),
            style: FontStyle::normal(),
            variant: FontVariantCaps::Normal,
            pt_size: Au(10),
            variation_settings: vec![],
            synthesis_weight: FontSynthesis::Auto,
            synthesis_style: FontSynthesisStyle::Auto,
            synthesis_small_caps: FontSynthesis::Auto,
            optical_sizing: FontOpticalSizing::Auto,
        };
        let family = SingleFontFamily::FamilyName(FamilyName {
            name: "CSSTest Unreadable".into(),
            syntax: FontFamilyNameSyntax::Quoted,
        });
        let family_descriptor = FontFamilyDescriptor::new(family, FontSearchScope::Any);
        let font_template = context
            .context
            .matching_templates(&font_descriptor, &family_descriptor)[0]
            .clone();

        assert!(
            context
                .context
                .font(font_template, &font_descriptor)
                .is_none(),
            "the font was made without the bytes of the service"
        );
        assert_eq!(
            context
                .system_font_service
                .font_data_count
                .load(Ordering::Relaxed),
            1,
            "the bytes should have been asked for"
        );
    }

    /// A process that may not open files makes its system fonts from the bytes that the
    /// system font service sends. The font here is named by a path that does not exist, so
    /// opening the file would fail, and the font service is asked for the bytes once.
    ///
    /// On Windows the font is named by a family that no installed font has, so asking
    /// DirectWrite for it would fail.
    ///
    /// Not run on macOS: its backend asks the operating system for a system font by name and
    /// never makes one from bytes (`PlatformFont::LOCAL_FONTS_FROM_DATA` is false), so there is
    /// no such path to test there.
    #[cfg(any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "windows"
    ))]
    #[test]
    fn test_system_font_is_made_from_the_bytes_the_service_sends() {
        let context = TestContext::new();

        let mut font_descriptor = FontDescriptor {
            weight: FontWeight::normal(),
            width: FontWidth::hundred(),
            style: FontStyle::normal(),
            variant: FontVariantCaps::Normal,
            pt_size: Au(10),
            variation_settings: vec![],
            synthesis_weight: FontSynthesis::Auto,
            synthesis_style: FontSynthesisStyle::Auto,
            synthesis_small_caps: FontSynthesis::Auto,
            optical_sizing: FontOpticalSizing::Auto,
        };

        let family = SingleFontFamily::FamilyName(FamilyName {
            name: "CSSTest Moved".into(),
            syntax: FontFamilyNameSyntax::Quoted,
        });
        let family_descriptor = FontFamilyDescriptor::new(family, FontSearchScope::Any);
        let font_template = context
            .context
            .matching_templates(&font_descriptor, &family_descriptor)[0]
            .clone();

        let FontIdentifier::Local(local_identifier) = font_template.borrow().identifier().clone()
        else {
            unreachable!("The test font is a system font.");
        };
        #[cfg(target_os = "windows")]
        assert_eq!(local_identifier.font_descriptor.family_name, MOVED_FAMILY);
        #[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd"))]
        assert!(
            !std::path::Path::new(&*local_identifier.path).exists(),
            "the file of the test font must not exist, or the test shows nothing"
        );

        let font1 = context
            .context
            .font(font_template.clone(), &font_descriptor)
            .expect("the font should be made from the bytes the service sent");
        assert!(font1.glyph_index('a').is_some());

        font_descriptor.pt_size = Au(20);
        let font2 = context
            .context
            .font(font_template.clone(), &font_descriptor)
            .expect("a second size of the font should be made too");
        assert_ne!(font1.descriptor.pt_size, font2.descriptor.pt_size);

        let expected = std::fs::read(support_path("csstest-basic-regular.ttf")).unwrap();
        let data_and_index = font1
            .font_data_and_index()
            .expect("the font should already have its bytes, and not open the file");
        let actual: &[u8] = data_and_index.data.as_ref();
        assert_eq!(actual, expected.as_slice());
        assert_eq!(data_and_index.index, 0);

        assert_eq!(
            context
                .system_font_service
                .font_data_count
                .fetch_add(0, Ordering::Relaxed),
            1,
            "the bytes of a font should be asked for once, not once for each size"
        );
    }
}
