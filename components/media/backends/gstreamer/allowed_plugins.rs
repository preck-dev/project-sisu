/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! GStreamer must not use the network (`docs/media/gstreamer-plugins.md`).
//!
//! The engine fetches the bytes of media itself and hands them to GStreamer. Any element that
//! opens connections of its own goes around the engine's proxy, cookies, request interception and
//! content blocking. So only the plugins listed here stay in the registry; a plugin that a system
//! or a later GStreamer adds is removed without anybody having to know its name.

use gstreamer::prelude::*;

/// The plugins that stay, by the name they register. Before adding one, check every element in
/// it: none may open a connection, and `docs/media/gstreamer-plugins.md` says why for each kind.
const ALLOWED_PLUGINS: &[&str] = &[
    // Plumbing between elements, and the pipelines themselves.
    "staticelements",
    "coreelements",
    "app",
    "playback",
    // Only the four elements in `ALLOWED_RTP_ELEMENTS`.
    "rtp",
    "proxy",
    "typefindfunctions",
    // Containers, tags and stream parsers: they read the bytes they are given.
    "aiff",
    "apetag",
    "asf",
    "audioparsers",
    "auparse",
    "avi",
    "flv",
    "icydemux",
    "id3demux",
    "id3tag",
    "isomp4",
    "matroska",
    "mpegpsdemux",
    "mpegtsdemux",
    "ogg",
    "subparse",
    "videoparsersbad",
    "wavparse",
    // Codecs, in software or on the graphics card.
    "a52dec",
    "adpcmdec",
    "alaw",
    "amrnb",
    "amrwbdec",
    "aom",
    "dav1d",
    "de265",
    "faad",
    "flac",
    "jpeg",
    "libav", // Only its decoders, see `is_allowed_feature`.
    "mpeg2dec",
    "mpg123",
    "mulaw",
    "nvcodec",
    "openh264",
    "opus",
    "opusparse",
    "speex",
    "theora",
    "v4l2codecs",
    "vorbis",
    "vpx",
    "wavpack",
    // Processing of decoded audio and video.
    "audiobuffersplit",
    "audioconvert",
    "audiofx",
    "audiomixer",
    "audiorate",
    "audioresample",
    "deinterlace",
    "interleave",
    "opengl",
    "videoconvert",
    "videoconvertscale",
    "videocrop",
    "videofilter",
    "videorate",
    "videoscale",
    "volume",
    // The sound and video devices of this computer.
    "alsa",
    "applemedia",
    "audiotestsrc",
    "autodetect",
    "directsound",
    "oss4",
    "ossaudio",
    "osxaudio",
    "osxvideo",
    "pipewire",
    "pulseaudio",
    "video4linux2",
    "videotestsrc",
    "wasapi",
    "wasapi2",
];

/// The elements of `rtp` that stay. Playing a `MediaStream` needs them, not only WebRTC
/// (`GStreamerMediaStream::encoded`). They repack the bytes that pass through them and have no
/// address, although their class says `Network`.
const ALLOWED_RTP_ELEMENTS: &[&str] = &["rtpopuspay", "rtpvp8pay", "rtpopusdepay", "rtpvp8depay"];

/// Single elements that go although their plugin stays.
fn is_allowed_feature(plugin: &str, feature: &gstreamer::PluginFeature) -> bool {
    // libav also has muxers that connect by themselves (`avmux_rtsp`, `avmux_sap`), and which of
    // FFmpeg's formats it wraps is decided by the system. Only its decoders are needed.
    if plugin == "libav" {
        return feature.name().starts_with("avdec_");
    }
    if plugin == "rtp" {
        return ALLOWED_RTP_ELEMENTS.contains(&feature.name().as_str());
    }
    // Some containers' plugins also bring network protocol parts (`rtpasfdepay`, `rtspwms`).
    !feature
        .downcast_ref::<gstreamer::ElementFactory>()
        .and_then(|factory| factory.metadata("klass"))
        .is_some_and(|klass| klass.contains("Network"))
}

/// The allowed plugins that open a device of this computer. A media process has none of them.
const DEVICE_PLUGINS: &[&str] = &[
    "alsa",
    "nvcodec",
    "oss4",
    "ossaudio",
    "pipewire",
    "pulseaudio",
    "v4l2codecs",
    "video4linux2",
];

pub(crate) fn remove_devices() -> Removed {
    let registry = gstreamer::Registry::get();
    let mut removed = Removed::default();
    for plugin in registry.plugins() {
        let name = plugin.plugin_name();
        if DEVICE_PLUGINS.contains(&name.as_str()) {
            removed.features.extend(registry.features_by_plugin(&name));
            registry.remove_plugin(&plugin);
            removed.plugins.push(plugin);
        }
    }
    removed
}

/// What [`remove_devices`] took out of the registry.
#[derive(Default)]
pub(crate) struct Removed {
    plugins: Vec<gstreamer::Plugin>,
    features: Vec<gstreamer::PluginFeature>,
}

impl Removed {
    pub(crate) fn put_back(self) {
        let registry = gstreamer::Registry::get();
        for plugin in self.plugins {
            if let Err(error) = registry.add_plugin(&plugin) {
                log::warn!("A plug-in of a device could not be put back: {error}");
            }
        }
        for feature in self.features {
            if let Err(error) = registry.add_feature(&feature) {
                log::warn!("An element of a device could not be put back: {error}");
            }
        }
    }
}

/// Loads the library of every plugin that is in the registry, and takes out one that cannot be
/// loaded.
pub(crate) fn load_all() {
    let registry = gstreamer::Registry::get();
    for plugin in registry.plugins() {
        if plugin.load().is_err() {
            registry.remove_plugin(&plugin);
        }
    }
    // Loading registers a plugin's elements again.
    remove_all_others();
}

/// Takes everything that is not allowed out of the registry. To be called after `gstreamer::init`
/// and after any plugin has been loaded, and before the first element is made.
pub(crate) fn remove_all_others() {
    remove(true);
}

/// As [`remove_all_others`], but no plugin is loaded: for the table of `canPlayType`, which the
/// first process reads from the registry alone. What the first process makes elements of later, to
/// play the sound of media processes, is loaded at its first use.
pub(crate) fn remove_all_others_without_loading() {
    remove(false);
}

fn remove(load: bool) {
    let registry = gstreamer::Registry::get();
    for plugin in registry.plugins() {
        let name = plugin.plugin_name();
        if !ALLOWED_PLUGINS.contains(&name.as_str()) {
            registry.remove_plugin(&plugin);
            continue;
        }
        if registry
            .features_by_plugin(&name)
            .iter()
            .all(|feature| is_allowed_feature(&name, feature))
        {
            continue;
        }
        // GStreamer reads a plugin's library at the first use of one of its elements, and the
        // library then registers all of them again. So it is loaded before anything is taken out.
        if load && plugin.load().is_err() {
            registry.remove_plugin(&plugin);
            continue;
        }
        for feature in registry.features_by_plugin(&name) {
            if !is_allowed_feature(&name, &feature) {
                registry.remove_feature(&feature);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use servo_media::BackendInit;

    use super::*;
    use crate::GStreamerBackend;

    /// URI schemes whose handlers do not leave this computer.
    const LOCAL_PROTOCOLS: &[&str] = &["appsink", "appsrc", "data", "fd", "file", "radio", "v4l2"];

    /// Walks what is really in the registry after the backend started, so that it does not depend
    /// on the list above being right.
    #[test]
    fn nothing_that_stays_in_the_registry_can_connect() {
        gstreamer::init().unwrap();
        let registry = gstreamer::Registry::get();
        // As on Windows and macOS, where the plugins that are shipped are loaded by file name:
        // one that connects is loaded here, and has to be gone afterwards.
        let udp = registry
            .find_plugin("udp")
            .and_then(|plugin| plugin.filename())
            .expect("the udp plugin of gst-plugins-good");
        let backend = GStreamerBackend::init_with_plugins(
            udp.parent().unwrap().to_owned(),
            &[udp.file_name().unwrap().to_str().unwrap()],
        )
        .unwrap();
        assert!(!backend.supports_webrtc());
        // The first use of an element loads its plugin's library, which registers elements.
        for element in ["avdec_h264", "asfdemux", "qtdemux", "rtpopuspay"] {
            gstreamer::ElementFactory::make(element)
                .build()
                .expect(element);
        }
        // Their class says `Network`, but they only repack bytes. Not taken from the list above,
        // so that a name added there is noticed here.
        let repacking = ["rtpopuspay", "rtpvp8pay", "rtpopusdepay", "rtpvp8depay"];
        let mut found = vec![];
        for plugin in registry.plugins() {
            let name = plugin.plugin_name();
            for feature in registry.features_by_plugin(&name) {
                if name == "libav" && !feature.name().starts_with("avdec_") {
                    found.push(format!("{name}: {} is not a decoder", feature.name()));
                }
                let Ok(factory) = feature.downcast::<gstreamer::ElementFactory>() else {
                    continue;
                };
                for protocol in factory.uri_protocols() {
                    if !LOCAL_PROTOCOLS.contains(&protocol.as_str()) {
                        found.push(format!("{name}: {} handles {protocol}:", factory.name()));
                    }
                }
                let klass = factory.metadata("klass").unwrap_or_default();
                let only_repacks = name == "rtp" && repacking.contains(&factory.name().as_str());
                if name == "rtp" && !only_repacks {
                    found.push(format!("{name}: {} stays", factory.name()));
                }
                if klass.contains("Network") && !only_repacks {
                    found.push(format!("{name}: {} is a {klass}", factory.name()));
                }
            }
            if !ALLOWED_PLUGINS.contains(&name.as_str()) {
                found.push(format!("plugin {name} is not on the list"));
            }
        }
        assert!(found.is_empty(), "{found:#?}");
    }

    /// The device plug-ins and their elements that are in the registry.
    fn devices() -> Vec<String> {
        let registry = gstreamer::Registry::get();
        let mut found = vec![];
        for plugin in registry.plugins() {
            let name = plugin.plugin_name();
            if !DEVICE_PLUGINS.contains(&name.as_str()) {
                continue;
            }
            found.push(name.to_string());
            for feature in registry.features_by_plugin(&name) {
                found.push(format!("{name}: {}", feature.name()));
            }
        }
        found.sort();
        found
    }

    /// The table of `canPlayType` that the first process makes (issue #460) is what a media
    /// process, which has loaded its plug-ins, can play. The first process keeps its device
    /// plug-ins: it plays the sound of the media processes.
    #[test]
    fn the_table_made_without_loading_is_that_of_a_media_process() {
        gstreamer::init().unwrap();
        let before = devices();
        let table = crate::type_table_without_loading().unwrap();
        assert_eq!(devices(), before, "the first process lost a device");
        // What was put back makes elements too. Making one opens no device.
        if let Some(sink) = ["alsasink", "pulsesink", "pipewiresink", "osssink"]
            .into_iter()
            .find(|sink| {
                before
                    .iter()
                    .any(|found| found.ends_with(&format!(": {sink}")))
            })
        {
            gstreamer::ElementFactory::make(sink).build().expect(sink);
        }
        // A media process has no device plug-in.
        remove_devices();
        load_all();
        let loaded = crate::registry_scanner::GStreamerRegistryScanner::new().supported_types();
        assert!(!loaded.0.is_empty() && !loaded.1.is_empty());
        assert_eq!(table, loaded);
    }

    /// Windows and macOS builds ship the plugins on these lists. One that the list above refuses
    /// would be shipped and never loaded, and code that is not there cannot be attacked.
    #[test]
    fn nothing_is_shipped_that_is_not_loaded() {
        const COMMON: &[&str] = &include!("../../../servo/gstreamer_plugin_lists/common.rs.in");
        const WINDOWS: &[&str] = &include!("../../../servo/gstreamer_plugin_lists/windows.rs.in");
        const MACOS: &[&str] = &include!("../../../servo/gstreamer_plugin_lists/macos.rs.in");

        // The file `gstfoo` holds the plugin that registers as `foo`.
        let refused: Vec<_> = [COMMON, WINDOWS, MACOS]
            .concat()
            .into_iter()
            .filter(|file| {
                !file
                    .strip_prefix("gst")
                    .is_some_and(|name| ALLOWED_PLUGINS.contains(&name))
            })
            .collect();
        assert!(refused.is_empty(), "shipped but never loaded: {refused:?}");
    }

    /// The elements that playing and Web Audio are made of. A name missing from the list above
    /// would show here.
    #[test]
    fn playing_still_has_its_elements() {
        let _backend = GStreamerBackend::init();
        for element in [
            "appsink",
            "appsrc",
            "audiobuffersplit",
            "audioconvert",
            "audioresample",
            "autoaudiosink",
            "decodebin",
            "decodebin3",
            "deinterleave",
            "matroskademux",
            "oggdemux",
            "pipeline",
            "playbin",
            "playbin3",
            "uridecodebin",
            "proxysrc",
            "qtdemux",
            "queue",
            "wavparse",
            // Playing a `MediaStream`.
            "audiotestsrc",
            "capsfilter",
            "opusdec",
            "opusenc",
            "proxysink",
            "rtpopusdepay",
            "rtpopuspay",
            "rtpvp8depay",
            "rtpvp8pay",
            "videoconvert",
            "videotestsrc",
            "vp8dec",
            "vp8enc",
        ] {
            assert!(
                gstreamer::ElementFactory::find(element).is_some(),
                "{element} is missing"
            );
        }
    }
}
