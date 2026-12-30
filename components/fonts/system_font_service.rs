/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::borrow::ToOwned;
use std::cell::OnceCell;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::thread;

use app_units::Au;
use fonts_traits::{
    FontData, FontDataAndIndex, FontDescriptor, FontIdentifier, FontTemplate, FontTemplateRef,
    LocalFontIdentifier, LowercaseFontFamilyName, ProcessFontRequest, SystemFontServiceMessage,
    SystemFontServiceProxySender,
};
use malloc_size_of::MallocSizeOf as MallocSizeOfTrait;
use malloc_size_of_derive::MallocSizeOf;
use paint_api::CrossProcessPaintApi;
use profile_traits::mem::{
    ProcessReports, ProfilerChan, Report, ReportKind, ReportsChan, perform_memory_report,
};
use profile_traits::path;
use rustc_hash::FxHashMap;
use servo_base::generic_channel::{self, GenericReceiver, ReceiveError, use_ipc};
use servo_base::id::PainterId;
use servo_config::pref;
use style::values::computed::font::{GenericFontFamily, SingleFontFamily};
use webrender_api::{
    FontInstanceKey, FontInstanceOptions, FontInstancePlatformOptions, FontKey, FontVariation,
};

use crate::font_store::FontStore;
use crate::platform::font_list::{
    default_system_generic_font_family, for_each_available_family, for_each_variation,
};

#[derive(Default, MallocSizeOf)]
struct ResolvedGenericFontFamilies {
    default: OnceCell<LowercaseFontFamilyName>,
    serif: OnceCell<LowercaseFontFamilyName>,
    sans_serif: OnceCell<LowercaseFontFamilyName>,
    monospace: OnceCell<LowercaseFontFamilyName>,
    fantasy: OnceCell<LowercaseFontFamilyName>,
    cursive: OnceCell<LowercaseFontFamilyName>,
    system_ui: OnceCell<LowercaseFontFamilyName>,
}

#[derive(Eq, Hash, MallocSizeOf, PartialEq)]
struct FontInstancesMapKey {
    font_key: FontKey,
    pt_size: Au,
    variations: Vec<FontVariation>,
    painter_id: PainterId,
    font_instance_options: FontInstanceOptions,
    font_instance_platform_options: FontInstancePlatformOptions,
    /// Each process has instances, and so keys, of its own: a key that another process was
    /// given would tell that it had used the font at this size.
    process: u64,
}

/// The system font service. There is one of these for every Servo instance. This is a thread,
/// responsible for reading the list of system fonts, handling requests to match against
/// them, and ensuring that only one copy of system font data is loaded at a time.
#[derive(MallocSizeOf)]
pub struct SystemFontService {
    port: GenericReceiver<SystemFontServiceMessage>,
    local_families: FontStore,
    paint_api: CrossProcessPaintApi,
    // keys already have the IdNamespace for webrender
    webrender_fonts: HashMap<(FontIdentifier, PainterId), FontKey>,
    font_instances: HashMap<FontInstancesMapKey, FontInstanceKey>,
    /// The bytes of the system font files that were asked for with
    /// [`SystemFontServiceMessage::GetFontData`], read once. With more than one process they
    /// are shared memory, so that every content process maps the same pages.
    local_font_data: HashMap<LocalFontIdentifier, Option<FontDataAndIndex>>,
    /// The system fonts that this service has named to each process in an answer to
    /// [`SystemFontServiceMessage::GetFontTemplates`], so that no answer depends on what
    /// another process asked for. A process is given the identifier of a
    /// font only that way, so it is the only set of fonts that the service reads the file of
    /// ([`SystemFontServiceMessage::GetFontData`]) or asks `Paint` to load
    /// ([`SystemFontServiceMessage::GetFontInstance`]). On most systems an identifier holds the
    /// path of the font's file, and a process that has been taken over can write any path in one.
    known_local_fonts: HashMap<u64, HashSet<LocalFontIdentifier>>,
    generic_fonts: ResolvedGenericFontFamilies,

    /// This is an optimization that allows the [`SystemFontService`] to send font data to
    /// `Paint` asynchronously for creating WebRender fonts, while immediately
    /// returning a font key for that data. Once the free keys are exhausted, the
    /// [`SystemFontService`] will fetch a new batch.
    /// TODO: We currently do not delete the free keys if a `WebView` is removed.
    free_font_keys: FxHashMap<PainterId, Vec<FontKey>>,

    /// This is an optimization that allows the [`SystemFontService`] to create WebRender font
    /// instances in `Paint` asynchronously, while immediately returning a font
    /// instance key for the instance. Once the free keys are exhausted, the
    /// [`SystemFontService`] will fetch a new batch.
    free_font_instance_keys: FxHashMap<PainterId, Vec<FontInstanceKey>>,
}

impl SystemFontService {
    pub fn spawn(
        paint_api: CrossProcessPaintApi,
        memory_profiler_sender: ProfilerChan,
    ) -> SystemFontServiceProxySender {
        let (sender, receiver) = generic_channel::channel().unwrap();
        let memory_reporter_sender = sender.clone();

        thread::Builder::new()
            .name("SystemFontService".to_owned())
            .spawn(move || {
                let mut cache = SystemFontService {
                    port: receiver,
                    local_families: Default::default(),
                    paint_api,
                    webrender_fonts: HashMap::new(),
                    font_instances: HashMap::new(),
                    local_font_data: HashMap::new(),
                    known_local_fonts: HashMap::new(),
                    generic_fonts: Default::default(),
                    free_font_keys: Default::default(),
                    free_font_instance_keys: Default::default(),
                };

                cache.refresh_local_families();

                memory_profiler_sender.run_with_memory_reporting(
                    || cache.run(),
                    "system-fonts".to_owned(),
                    memory_reporter_sender,
                    SystemFontServiceMessage::CollectMemoryReport,
                );
            })
            .expect("Thread spawning failed");

        SystemFontServiceProxySender(sender)
    }

    fn run(&mut self) {
        loop {
            // A message whose descriptors the system could not give to this process cannot be
            // read (issue #2399). Who sent it hears no answer; the thread goes on.
            let msg = match self.port.recv() {
                Ok(msg) => msg,
                Err(ReceiveError::Disconnected) => break,
                Err(error) => {
                    log::warn!("A font message cannot be read: {error:?}");
                    continue;
                },
            };

            let _span = profile_traits::trace_span!("SystemFontServiceMessage").entered();
            // 0 is the first process itself; its gates number the content processes from 1.
            match msg {
                SystemFontServiceMessage::GetFontTemplates(descriptor, family, sender) => {
                    self.answer(
                        0,
                        ProcessFontRequest::GetFontTemplates(descriptor, family, sender),
                    );
                },
                SystemFontServiceMessage::GetFontInstance(
                    painter_id,
                    identifier,
                    pt_size,
                    font_instance_options,
                    font_instance_platform_options,
                    variations,
                    result,
                ) => {
                    self.answer(
                        0,
                        ProcessFontRequest::GetFontInstance(
                            painter_id,
                            identifier,
                            pt_size,
                            font_instance_options,
                            font_instance_platform_options,
                            variations,
                            result,
                        ),
                    );
                },
                SystemFontServiceMessage::GetFontData(identifier, sender) => {
                    self.answer(0, ProcessFontRequest::GetFontData(identifier, sender));
                },
                SystemFontServiceMessage::ForProcess(process, request) => {
                    self.answer(process, request);
                },
                SystemFontServiceMessage::GetFontKey(painter_id, result_sender) => {
                    self.fetch_font_keys_if_needed(painter_id);

                    // With no key to give, the sender is dropped, and who asked hears that.
                    if let Some(key) = self.free_font_keys.get_mut(&painter_id).and_then(Vec::pop) {
                        let _ = result_sender.send(key);
                    }
                },
                SystemFontServiceMessage::GetFontInstanceKey(painter_id, result_sender) => {
                    self.fetch_font_keys_if_needed(painter_id);
                    if let Some(key) = self
                        .free_font_instance_keys
                        .get_mut(&painter_id)
                        .and_then(Vec::pop)
                    {
                        let _ = result_sender.send(key);
                    }
                },
                SystemFontServiceMessage::PrefetchFontKeys(painter_id) => {
                    self.fetch_font_keys_if_needed(painter_id);
                },
                SystemFontServiceMessage::CollectMemoryReport(report_sender) => {
                    self.collect_memory_report(report_sender);
                },
                SystemFontServiceMessage::Ping => (),
                SystemFontServiceMessage::ProcessEnded(process) => self.forget_process(process),
                SystemFontServiceMessage::Exit(result) => {
                    let _ = result.send(());
                    break;
                },
            }
        }
    }

    /// Answer a request by the process that asks: what it was named, and its own instances.
    fn answer(&mut self, process: u64, request: ProcessFontRequest) {
        match request {
            ProcessFontRequest::GetFontTemplates(descriptor, family, sender) => {
                let _ = sender.send(self.get_font_templates(process, descriptor, family));
            },
            ProcessFontRequest::GetFontInstance(
                painter_id,
                identifier,
                pt_size,
                font_instance_options,
                font_instance_platform_options,
                variations,
                result,
            ) => {
                // Only a system font that this service named is loaded, and only a system
                // font is: a web font's instance is made by the page's own process. A
                // request that is not that is dropped, and the sender is let go with it.
                let FontIdentifier::Local(identifier) = identifier else {
                    log::warn!(
                        "SystemFontService: an instance of a font that is not a system font"
                    );
                    return;
                };
                if !self.has_named(process, &identifier) {
                    log::warn!("SystemFontService: an instance of a font that it never named");
                    return;
                }
                if let Some(key) = self.get_font_instance(
                    process,
                    painter_id,
                    identifier,
                    pt_size,
                    font_instance_options,
                    font_instance_platform_options,
                    variations,
                ) {
                    let _ = result.send(key);
                }
            },
            ProcessFontRequest::GetFontData(identifier, result_sender) => {
                // Not a font that this service named: there is no file of it to read.
                let data = if self.has_named(process, &identifier) {
                    self.get_font_data(identifier)
                } else {
                    log::warn!("SystemFontService: the bytes of a font that it never named");
                    None
                };
                let _ = result_sender.send(data);
            },
        }
    }

    fn collect_memory_report(&self, report_sender: ReportsChan) {
        perform_memory_report(|ops| {
            let reports = vec![Report {
                path: path!["system-fonts"],
                kind: ReportKind::ExplicitSystemHeapSize,
                size: self.size_of(ops),
            }];
            report_sender.send(ProcessReports::new(reports));
        });
    }

    #[servo_tracing::instrument(skip_all)]
    fn fetch_font_keys_if_needed(&mut self, painter_id: PainterId) {
        let free_font_keys = self.free_font_keys.entry(painter_id).or_default();
        let free_font_instance_keys = self.free_font_instance_keys.entry(painter_id).or_default();
        if !free_font_keys.is_empty() && !free_font_instance_keys.is_empty() {
            return;
        }

        const FREE_FONT_KEYS_BATCH_SIZE: usize = 40;
        const FREE_FONT_INSTANCE_KEYS_BATCH_SIZE: usize = 40;
        let (mut new_font_keys, mut new_font_instance_keys) = self.paint_api.fetch_font_keys(
            FREE_FONT_KEYS_BATCH_SIZE - free_font_keys.len(),
            FREE_FONT_INSTANCE_KEYS_BATCH_SIZE - free_font_instance_keys.len(),
            painter_id,
        );

        free_font_keys.append(&mut new_font_keys);
        free_font_instance_keys.append(&mut new_font_instance_keys);
    }

    fn has_named(&self, process: u64, identifier: &LocalFontIdentifier) -> bool {
        self.known_local_fonts
            .get(&process)
            .is_some_and(|named| named.contains(identifier))
    }

    /// Drop the names and the font instances of a process that has ended. The fonts and their
    /// bytes stay: they are every process's.
    fn forget_process(&mut self, process: u64) {
        self.known_local_fonts.remove(&process);
        let mut gone: FxHashMap<PainterId, Vec<FontInstanceKey>> = Default::default();
        self.font_instances.retain(|entry, key| {
            if entry.process != process {
                return true;
            }
            gone.entry(entry.painter_id).or_default().push(*key);
            false
        });
        for (painter_id, instance_keys) in gone {
            self.paint_api
                .remove_unused_font_resources(painter_id, Vec::new(), instance_keys);
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn get_font_templates(
        &mut self,
        process: u64,
        font_descriptor: Option<FontDescriptor>,
        font_family: SingleFontFamily,
    ) -> Vec<FontTemplate> {
        let templates = self.find_font_templates(font_descriptor.as_ref(), &font_family);
        let templates: Vec<FontTemplate> = templates
            .into_iter()
            .map(|template| template.borrow().clone())
            .collect();
        // This is how a process is given the identifier of a system font.
        let named = self.known_local_fonts.entry(process).or_default();
        for template in &templates {
            if let FontIdentifier::Local(identifier) = &template.identifier {
                named.insert(identifier.clone());
            }
        }
        templates
    }

    #[servo_tracing::instrument(skip_all)]
    fn refresh_local_families(&mut self) {
        self.local_families.clear();
        for_each_available_family(|family_name| {
            self.local_families
                .families
                .entry(family_name.into())
                .or_default();
        });
    }

    #[servo_tracing::instrument(skip_all)]
    fn find_font_templates(
        &mut self,
        descriptor_to_match: Option<&FontDescriptor>,
        family: &SingleFontFamily,
    ) -> Vec<FontTemplateRef> {
        // TODO(Issue #188): look up localized font family names if canonical name not found
        // look up canonical name
        let mut family_name = self.family_name_for_single_font_family(family);
        // A search with no descriptor is one for `@font-face`'s `local()`, which names a font
        // that is installed and, as in Chromium, is given no other (issue #2204).
        if descriptor_to_match.is_some() &&
            let Some(replacement) = self.replacement_for_missing_family(&family_name)
        {
            family_name = replacement;
        }
        self.local_families
            .families
            .get_mut(&family_name)
            .map(|font_templates| {
                if font_templates.templates.is_empty() {
                    for_each_variation(&family_name, |font_template| {
                        font_templates.add_template(font_template);
                    });
                }

                font_templates.find_for_descriptor(descriptor_to_match)
            })
            .unwrap_or_default()
    }

    /// The installed family with the same letter widths as `family_name`, if that is not
    /// installed. Only Fontconfig is asked for one.
    fn replacement_for_missing_family(
        &self,
        family_name: &LowercaseFontFamilyName,
    ) -> Option<LowercaseFontFamilyName> {
        let families = &self.local_families.families;
        if families.contains_key(family_name) {
            return None;
        }
        #[cfg(any(
            all(target_os = "linux", not(target_env = "ohos"), not(ohos_mock)),
            target_os = "freebsd"
        ))]
        {
            crate::platform::freetype::same_widths::replacement_family(family_name, |name| {
                families.contains_key(&name.into())
            })
            .map(Into::into)
        }
        #[cfg(not(any(
            all(target_os = "linux", not(target_env = "ohos"), not(ohos_mock)),
            target_os = "freebsd"
        )))]
        None
    }

    /// Read the file of a system font, for a process that is not allowed to open it. This is
    /// the only place that opens a system font's file on behalf of the other processes.
    #[servo_tracing::instrument(skip_all)]
    fn get_font_data(&mut self, identifier: LocalFontIdentifier) -> Option<FontDataAndIndex> {
        self.local_font_data
            .entry(identifier)
            .or_insert_with_key(|identifier| {
                let Some(data_and_index) = identifier.font_data_and_index() else {
                    log::warn!(
                        "SystemFontService: a font file cannot be opened or read, so the font \
                         is passed over: {identifier:?}"
                    );
                    return None;
                };
                // With one process the memory map is shared as it is. With more, a map of the
                // file cannot cross the boundary, so the bytes are copied once into shared
                // memory, which every later request and every process maps.
                let data = if use_ipc() {
                    FontData::SharedMemory(data_and_index.data.as_ipc_shared_memory())
                } else {
                    data_and_index.data
                };
                Some(FontDataAndIndex {
                    data,
                    index: data_and_index.index,
                })
            })
            .clone()
    }

    #[expect(clippy::too_many_arguments)]
    #[servo_tracing::instrument(skip_all)]
    fn get_font_instance(
        &mut self,
        process: u64,
        painter_id: PainterId,
        identifier: LocalFontIdentifier,
        pt_size: Au,
        font_instance_options: FontInstanceOptions,
        font_instance_platform_options: FontInstancePlatformOptions,
        variations: Vec<FontVariation>,
    ) -> Option<FontInstanceKey> {
        self.fetch_font_keys_if_needed(painter_id);

        // How WebRender is to get the font: from its file, or, if the file cannot be opened
        // any more, from the bytes that were read while it could.
        let font_map_key = (FontIdentifier::Local(identifier.clone()), painter_id);
        let mut source = None;
        if !self.webrender_fonts.contains_key(&font_map_key) {
            source = Some(match identifier.native_font_handle() {
                Some(handle) => Ok(handle),
                None => Err(self.get_font_data(identifier)?),
            });
        }

        let paint_api = &self.paint_api;
        let webrender_fonts = &mut self.webrender_fonts;

        let font_key = match webrender_fonts.entry(font_map_key) {
            Entry::Occupied(entry) => *entry.get(),
            Entry::Vacant(entry) => {
                // No key, if no channel to ask for more could be made: no font instance.
                let font_key = self.free_font_keys.get_mut(&painter_id)?.pop()?;
                match source.expect("Found above for a font that WebRender does not have") {
                    Ok(handle) => paint_api.add_system_font(font_key, handle),
                    Err(font) => {
                        paint_api.add_font(font_key, font.data.as_ipc_shared_memory(), font.index)
                    },
                }
                *entry.insert(font_key)
            },
        };

        let entry_key = FontInstancesMapKey {
            font_key,
            pt_size,
            variations: variations.clone(),
            painter_id,
            font_instance_options,
            font_instance_platform_options,
            process,
        };
        let key = match self.font_instances.entry(entry_key) {
            Entry::Occupied(entry) => *entry.get(),
            Entry::Vacant(entry) => {
                let font_instance_key = self.free_font_instance_keys.get_mut(&painter_id)?.pop()?;
                paint_api.add_font_instance(
                    font_instance_key,
                    font_key,
                    pt_size.to_f32_px(),
                    font_instance_options,
                    font_instance_platform_options,
                    variations,
                );
                *entry.insert(font_instance_key)
            },
        };
        Some(key)
    }

    pub(crate) fn family_name_for_single_font_family(
        &mut self,
        family: &SingleFontFamily,
    ) -> LowercaseFontFamilyName {
        let generic = match family {
            SingleFontFamily::FamilyName(family_name) => return family_name.name.clone().into(),
            SingleFontFamily::Generic(generic) => generic,
        };

        let resolved_font = match generic {
            GenericFontFamily::None => &self.generic_fonts.default,
            GenericFontFamily::Serif => &self.generic_fonts.serif,
            GenericFontFamily::SansSerif => &self.generic_fonts.sans_serif,
            GenericFontFamily::Monospace => &self.generic_fonts.monospace,
            GenericFontFamily::Cursive => &self.generic_fonts.cursive,
            GenericFontFamily::Fantasy => &self.generic_fonts.fantasy,
            GenericFontFamily::SystemUi => &self.generic_fonts.system_ui,
        };

        resolved_font
            .get_or_init(|| {
                // First check whether the font is set in the preferences.
                let family_name = match generic {
                    GenericFontFamily::None => pref!(fonts_default),
                    GenericFontFamily::Serif => pref!(fonts_serif),
                    GenericFontFamily::SansSerif => pref!(fonts_sans_serif),
                    GenericFontFamily::Monospace => pref!(fonts_monospace),
                    _ => String::new(),
                };

                if !family_name.is_empty() {
                    return family_name.into();
                }

                // Otherwise ask the platform for the default family for the generic font.
                default_system_generic_font_family(*generic)
            })
            .clone()
    }
}
