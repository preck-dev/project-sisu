// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What leaves the WebGPU thread about an adapter (issue #1741): the same coarse name that WebGL
//! gives ([`coarse_gpu_name`]). The adapter's name, its device number, its place on the bus and
//! the driver's name and version are dropped here.

use servo_base::gpu_name::coarse_gpu_name;
use webgpu_traits::PageAdapterInfo;
use wgpu_types::AdapterInfo;

/// The maker behind a PCI vendor number. It counts where the adapter's name does not say it.
fn maker_of_pci_vendor(vendor: u32) -> &'static str {
    match vendor {
        0x1002 | 0x1022 => "AMD",
        0x106b => "Apple",
        0x10de => "NVIDIA",
        0x8086 => "Intel",
        _ => "",
    }
}

pub(crate) fn page_adapter_info(info: AdapterInfo) -> PageAdapterInfo {
    let name = coarse_gpu_name(maker_of_pci_vendor(info.vendor), &info.name);
    // `GPUAdapterInfo.vendor` is a normalized identifier: lower case, and empty if not known.
    let vendor = match name.vendor {
        "Unknown" => String::new(),
        vendor => vendor.to_ascii_lowercase(),
    };
    PageAdapterInfo {
        vendor,
        description: name.renderer.to_owned(),
        device_type: info.device_type,
        subgroup_min_size: info.subgroup_min_size,
        subgroup_max_size: info.subgroup_max_size,
    }
}

#[cfg(test)]
mod tests {
    use wgpu_types::{Backend, DeviceType};

    use super::*;

    fn adapter(vendor: u32, name: &str) -> AdapterInfo {
        AdapterInfo {
            name: name.to_owned(),
            vendor,
            device: 0x2206,
            device_type: DeviceType::DiscreteGpu,
            device_pci_bus_id: "0000:01:00.0".to_owned(),
            driver: "NVIDIA".to_owned(),
            driver_info: "535.183.01".to_owned(),
            backend: Backend::Vulkan,
            subgroup_min_size: 32,
            subgroup_max_size: 64,
            transient_saves_memory: None,
            limit_bucket: None,
        }
    }

    #[track_caller]
    fn assert_told(vendor: u32, name: &str, told_vendor: &str, description: &str) {
        let told = page_adapter_info(adapter(vendor, name));
        assert_eq!(
            (told.vendor.as_str(), told.description.as_str()),
            (told_vendor, description),
            "{vendor:#x} / {name}"
        );
    }

    #[test]
    fn a_page_is_told_the_maker_and_family() {
        assert_told(
            0x10de,
            "NVIDIA GeForce RTX 3080",
            "nvidia",
            "NVIDIA GeForce",
        );
        assert_told(0x1002, "AMD Radeon RX 6800 XT", "amd", "AMD Radeon");
        assert_told(0, "Apple M1 Pro", "apple", "Apple GPU");
        assert_told(
            0x10005,
            "llvmpipe (LLVM 15.0.7, 256 bits)",
            "software",
            "Software Renderer",
        );
        assert_told(0x5143, "Adreno (TM) 640", "", "Unknown Graphics");
    }

    #[test]
    fn the_vendor_number_names_the_maker_where_the_name_does_not() {
        for (number, vendor, description) in [
            (0x1002, "amd", "AMD Graphics"),
            (0x1022, "amd", "AMD Graphics"),
            (0x106b, "apple", "Apple GPU"),
            (0x10de, "nvidia", "NVIDIA Graphics"),
            (0x8086, "intel", "Intel Graphics"),
        ] {
            assert_told(number, "Model 1234", vendor, description);
        }
    }

    #[test]
    fn the_subgroup_sizes_and_the_kind_are_kept() {
        let told = page_adapter_info(adapter(0x10de, "Tesla T4"));
        assert_eq!(told.device_type, DeviceType::DiscreteGpu);
        assert_eq!((told.subgroup_min_size, told.subgroup_max_size), (32, 64));
    }
}
