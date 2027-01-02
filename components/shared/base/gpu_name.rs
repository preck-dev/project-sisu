// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a page is told about the graphics card: WebGL's `WEBGL_debug_renderer_info` (issue #1735)
//! and WebGPU's `GPUAdapterInfo` (issue #1741).
//!
//! The driver's own words name the exact model and often the driver's version, which helps to
//! recognise a person again. A page gets the maker and the family of the card instead. Every
//! answer is a fixed string, so nothing of the driver's text can be in it.

/// The maker and the family of a graphics card.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CoarseGpuName {
    pub vendor: &'static str,
    pub renderer: &'static str,
}

const fn name(vendor: &'static str, renderer: &'static str) -> CoarseGpuName {
    CoarseGpuName { vendor, renderer }
}

const SOFTWARE: CoarseGpuName = name("Software", "Software Renderer");
const UNKNOWN: CoarseGpuName = name("Unknown", "Unknown Graphics");

#[derive(Clone, Copy)]
enum Maker {
    Amd,
    Apple,
    Intel,
    Nvidia,
}

/// The words of a driver's string, in lower case.
fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
}

/// Whether the driver's `GL_RENDERER` is one of a renderer in software: Mesa's, SwiftShader,
/// Windows' WARP or Apple's.
pub fn is_software(renderer: &str) -> bool {
    let renderer = renderer.to_ascii_lowercase();
    [
        "llvmpipe",
        "softpipe",
        "swiftshader",
        "software rasterizer",
        "software renderer",
        "basic render driver",
        "gdi generic",
    ]
    .iter()
    .any(|sign| renderer.contains(sign))
}

fn maker_of(word: &str) -> Option<Maker> {
    match word {
        "amd" | "ati" | "radeon" => Some(Maker::Amd),
        "apple" => Some(Maker::Apple),
        "intel" => Some(Maker::Intel),
        "nvidia" | "geforce" | "quadro" | "nouveau" => Some(Maker::Nvidia),
        _ => None,
    }
}

/// The name of a chip as Mesa's driver for NVIDIA cards gives it, such as `NV137` or `NVE4`.
fn is_nouveau_chip(word: &str) -> bool {
    word.strip_prefix("nv").is_some_and(|number| {
        (2..=3).contains(&number.len()) && number.chars().all(|c| c.is_ascii_hexdigit())
    })
}

/// The coarse name for the two strings of a driver: who made the card and what it is called, as
/// OpenGL's `GL_VENDOR` and `GL_RENDERER` give them.
pub fn coarse_gpu_name(vendor: &str, renderer: &str) -> CoarseGpuName {
    if is_software(renderer) {
        return SOFTWARE;
    }

    // The renderer says more than the vendor, which is "Mesa" or "Google Inc." for many makers.
    // The first word that names a maker counts: what follows it may be the version of a kernel.
    let maker = words(renderer)
        .chain(words(vendor))
        .find_map(|word| maker_of(&word))
        .or_else(|| {
            words(renderer)
                .next()
                .filter(|word| is_nouveau_chip(word))
                .map(|_| Maker::Nvidia)
        });
    let Some(maker) = maker else {
        return UNKNOWN;
    };

    let has = |family: &str| words(renderer).any(|word| word == family);
    match maker {
        Maker::Amd if has("radeon") => name("AMD", "AMD Radeon"),
        Maker::Amd => name("AMD", "AMD Graphics"),
        Maker::Apple => name("Apple", "Apple GPU"),
        Maker::Intel if has("arc") => name("Intel", "Intel Arc"),
        Maker::Intel if has("iris") => name("Intel", "Intel Iris"),
        Maker::Intel if has("uhd") => name("Intel", "Intel UHD Graphics"),
        Maker::Intel if has("hd") => name("Intel", "Intel HD Graphics"),
        Maker::Intel => name("Intel", "Intel Graphics"),
        Maker::Nvidia if has("geforce") => name("NVIDIA", "NVIDIA GeForce"),
        Maker::Nvidia if has("quadro") => name("NVIDIA", "NVIDIA Quadro"),
        Maker::Nvidia => name("NVIDIA", "NVIDIA Graphics"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn assert_names(expected: CoarseGpuName, driver: &[(&str, &str)]) {
        for (vendor, renderer) in driver {
            assert_eq!(
                coarse_gpu_name(vendor, renderer),
                expected,
                "{vendor} / {renderer}"
            );
        }
    }

    #[test]
    fn intel_of_angle_and_mesa() {
        assert_names(
            name("Intel", "Intel UHD Graphics"),
            &[
                (
                    "Google Inc. (Intel)",
                    "ANGLE (Intel, Intel(R) UHD Graphics 630 (0x00003E92) Direct3D11 vs_5_0 ps_5_0, D3D11-27.20.100.9466)",
                ),
                ("Intel", "Mesa Intel(R) UHD Graphics 620 (KBL GT2)"),
            ],
        );
        assert_names(
            name("Intel", "Intel HD Graphics"),
            &[
                (
                    "Google Inc.",
                    "ANGLE (Intel(R) HD Graphics 4600 Direct3D11 vs_5_0 ps_5_0)",
                ),
                (
                    "Intel Open Source Technology Center",
                    "Mesa DRI Intel(R) HD Graphics 520 (Skylake GT2)",
                ),
            ],
        );
        assert_names(
            name("Intel", "Intel Iris"),
            &[
                ("Intel", "Mesa Intel(R) Iris(R) Xe Graphics (TGL GT2)"),
                (
                    "Google Inc. (Intel)",
                    "ANGLE (Intel, Intel(R) Iris(R) Xe Graphics Direct3D11 vs_5_0 ps_5_0, D3D11)",
                ),
            ],
        );
        assert_names(
            name("Intel", "Intel Arc"),
            &[("Intel", "Mesa Intel(R) Arc(tm) A770 Graphics (DG2)")],
        );
        assert_names(
            name("Intel", "Intel Graphics"),
            &[("Intel", "Mesa Intel(R) Graphics (ADL GT2)")],
        );
    }

    #[test]
    fn amd_of_angle_and_mesa() {
        assert_names(
            name("AMD", "AMD Radeon"),
            &[
                (
                    "Google Inc. (AMD)",
                    "ANGLE (AMD, AMD Radeon RX 6800 XT Direct3D11 vs_5_0 ps_5_0, D3D11-30.0.13025.1000)",
                ),
                (
                    "AMD",
                    "AMD Radeon RX 580 Series (polaris10, LLVM 15.0.7, DRM 3.49, 6.1.0-18-amd64)",
                ),
                (
                    "X.Org",
                    "AMD Radeon Graphics (radeonsi, renoir, LLVM 15.0.7, DRM 3.54, 6.5.0-1004-nvidia)",
                ),
            ],
        );
        assert_names(
            name("AMD", "AMD Graphics"),
            &[("AMD", "AMD VERDE (DRM 2.50.0, 5.10.0-8-amd64, LLVM 11.0.1)")],
        );
    }

    #[test]
    fn nvidia_of_angle_and_mesa() {
        assert_names(
            name("NVIDIA", "NVIDIA GeForce"),
            &[
                (
                    "Google Inc. (NVIDIA)",
                    "ANGLE (NVIDIA, NVIDIA GeForce RTX 3080 (0x00002206) Direct3D11 vs_5_0 ps_5_0, D3D11)",
                ),
                ("NVIDIA Corporation", "NVIDIA GeForce RTX 3060/PCIe/SSE2"),
                (
                    "Mesa",
                    "zink Vulkan 1.3(NVIDIA GeForce GTX 1650 (NVIDIA_PROPRIETARY))",
                ),
            ],
        );
        assert_names(
            name("NVIDIA", "NVIDIA Quadro"),
            &[("NVIDIA Corporation", "Quadro P2000/PCIe/SSE2")],
        );
        assert_names(
            name("NVIDIA", "NVIDIA Graphics"),
            &[
                ("nouveau", "NV137"),
                ("Mesa", "NVE4"),
                // Only the vendor names the maker.
                ("NVIDIA Corporation", "Tesla T4/PCIe/SSE2"),
            ],
        );
    }

    #[test]
    fn apple() {
        assert_names(name("Apple", "Apple GPU"), &[("Apple", "Apple M1 Pro")]);
    }

    #[test]
    fn every_software_renderer_has_one_name() {
        assert_names(
            SOFTWARE,
            &[
                ("Mesa", "llvmpipe (LLVM 15.0.7, 256 bits)"),
                ("Mesa/X.org", "llvmpipe (LLVM 12.0.0, 128 bits)"),
                ("VMware, Inc.", "softpipe"),
                (
                    "Google Inc. (Google)",
                    "ANGLE (Google, Vulkan 1.3.0 (SwiftShader Device (Subzero) (0x0000C0DE)), SwiftShader driver)",
                ),
                (
                    "Google Inc. (Microsoft)",
                    "ANGLE (Microsoft, Microsoft Basic Render Driver (0x0000008C) Direct3D11 vs_5_0 ps_5_0, D3D11-10.0.19041.1)",
                ),
                ("Apple Inc.", "Apple Software Renderer"),
                ("Mesa Project", "Software Rasterizer"),
                ("Microsoft Corporation", "GDI Generic"),
            ],
        );
    }

    #[test]
    fn an_unknown_string_has_a_fixed_answer() {
        assert_names(
            UNKNOWN,
            &[
                ("", ""),
                ("Qualcomm", "Adreno (TM) 640"),
                ("Mesa", "virgl"),
                // "ati" and "nv" inside another word are not a maker.
                ("Imagination Corporation", "PowerVR Rogue GE8320"),
                ("Mesa", "NVirtio 1.0"),
            ],
        );
    }
}
