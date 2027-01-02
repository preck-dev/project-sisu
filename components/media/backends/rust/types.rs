// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What `canPlayType` answers, from a fixed table of what is decoded.

use servo_media::SupportsMediaType;

const WAVE: &[&str] = &["1", "2", "3", "6", "7", "11"];

/// With this, and only with it, AV1 pictures are shown: `canPlayType` answers by the same rule
/// as the making of the decoder (docs/design/media-rust.md, "The gate").
const VIDEO: bool = cfg!(feature = "media-video-in-page-process");

/// `probably` for a type with codecs that are all decoded, `maybe` for a container without
/// codecs, `no` for everything else. No video is played without [`VIDEO`], and no AAC.
pub fn can_play_type(media_type: &str) -> SupportsMediaType {
    let mut parts = media_type.split(';');
    let essence = parts.next().unwrap_or_default().trim().to_ascii_lowercase();
    let decoded: &[&str] = match essence.as_str() {
        "audio/mpeg" | "audio/mp3" => &["mp3"],
        "audio/flac" | "audio/x-flac" => &["flac"],
        "audio/wav" | "audio/wave" | "audio/x-wav" | "audio/vnd.wave" => WAVE,
        "audio/ogg" | "application/ogg" => &["vorbis", "opus", "flac"],
        "video/webm" if VIDEO => &["av01", "vorbis", "opus"],
        "video/mp4" if VIDEO => &["av01", "opus"],
        _ => return SupportsMediaType::No,
    };
    let codecs = parts.find_map(|parameter| {
        let (name, value) = parameter.split_once('=')?;
        name.trim()
            .eq_ignore_ascii_case("codecs")
            .then(|| value.trim().trim_matches('"'))
    });
    let Some(codecs) = codecs else {
        return SupportsMediaType::Maybe;
    };
    let all_decoded = codecs.split(',').all(|codec| {
        let codec = codec.trim();
        decoded.iter().any(|known| {
            // AV1 says its profile, level and depth after the name.
            codec.eq_ignore_ascii_case(known) || (*known == "av01" && codec.starts_with("av01."))
        })
    });
    if all_decoded {
        SupportsMediaType::Probably
    } else {
        SupportsMediaType::No
    }
}

#[cfg(test)]
mod tests {
    use servo_media::SupportsMediaType::{Maybe, No, Probably};

    use super::can_play_type;

    #[test]
    fn yes_only_to_what_is_decoded() {
        for (media_type, answer) in [
            ("audio/mpeg", Maybe),
            ("audio/mpeg; codecs=\"mp3\"", Probably),
            ("AUDIO/MP3", Maybe),
            ("audio/flac", Maybe),
            ("audio/x-flac; codecs=flac", Probably),
            ("audio/wav; codecs=\"1\"", Probably),
            ("audio/ogg", Maybe),
            ("audio/ogg; codecs=\"vorbis\"", Probably),
            ("audio/ogg; codecs=\"opus\"", Probably),
            ("application/ogg; codecs=\"vorbis, opus\"", Probably),
            ("audio/ogg; codecs=\"vorbis, speex\"", No),
            ("audio/ogg; codecs=\"\"", No),
            ("audio/mp4", No),
            ("audio/mp4; codecs=\"mp4a.40.2\"", No),
            ("audio/aac", No),
            ("audio/webm; codecs=\"opus\"", No),
            ("video/ogg", No),
            ("", No),
        ] {
            assert_eq!(can_play_type(media_type), answer, "{media_type}");
        }
    }

    #[test]
    fn video_only_with_the_feature() {
        for (media_type, maybe) in [
            ("video/mp4", Maybe),
            ("video/webm", Maybe),
            ("video/mp4; codecs=\"av01.0.04M.08\"", Probably),
            ("video/webm; codecs=\"av01.0.04M.08, opus\"", Probably),
        ] {
            // Not `VIDEO`: the test is to fail if that says something else than the feature.
            let answer = if cfg!(feature = "media-video-in-page-process") {
                maybe
            } else {
                No
            };
            assert_eq!(can_play_type(media_type), answer, "{media_type}");
        }
        for media_type in [
            "video/mp4; codecs=\"avc1.42E01E\"",
            "video/webm; codecs=vp9",
            "video/ogg",
        ] {
            assert_eq!(can_play_type(media_type), No, "{media_type}");
        }
    }
}
