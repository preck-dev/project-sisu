/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use script::test::size_of;

// Each size is given twice: `$sm_size` for SpiderMonkey (the default build) and `$boa_size` for Boa
// (`--no-default-features --features boa`). A DOM struct begins with the `Reflector`, which is 16 bytes on
// SpiderMonkey and 80 on Boa (the page world's slot, the table for the other worlds, the prototype id and the
// count of associated memory), so every DOM struct is 64 bytes larger on Boa. `Dom<T>` and `Option<Dom<T>>` are
// one word on both. `docs/design/boa-swap/measure/dom_nodes_real.rs` prints these sizes and measures what a tree
// of the structs costs in Boa's collector.
//
// Macro so that we can stringify type names
// I'd really prefer the tests themselves to be run at plugin time,
// however rustc::middle doesn't have access to the full type data
macro_rules! sizeof_checker (
    ($testname: ident, $t: ident, $sm_size: expr, $boa_size: expr) => (
        #[test]
        fn $testname() {
            let new = size_of::$t();
            let old = if cfg!(all(feature = "boa", not(feature = "spidermonkey"))) {
                $boa_size
            } else {
                $sm_size
            };
            if new < old {
                panic!("Your changes have decreased the stack size of commonly used DOM struct {} from {} to {}. \
                        Good work! Please update the size in tests/unit/script/size_of.rs.",
                        stringify!($t), old, new)
            } else if new > old {
                panic!("Your changes have increased the stack size of commonly used DOM struct {} from {} to {}. \
                        These structs are present in large quantities in the DOM, and increasing the size \
                        may dramatically affect our memory footprint. Please consider choosing a design which \
                        avoids this increase. If you feel that the increase is necessary, \
                        update to the new size in tests/unit/script/size_of.rs.",
                        stringify!($t), old, new)
        }
    });
);

// Update the sizes here (SpiderMonkey, then Boa)
sizeof_checker!(size_dom, Dom, 8, 8);
sizeof_checker!(size_option_dom, OptionDom, 8, 8);
sizeof_checker!(size_reflector, Reflector, 16, 80);
sizeof_checker!(size_event_target, EventTarget, 32, 96);
sizeof_checker!(size_node, Node, 136, 200);
sizeof_checker!(size_element, Element, 288, 352);
sizeof_checker!(size_htmlelement, HTMLElement, 304, 368);
sizeof_checker!(size_div, HTMLDivElement, 304, 368);
sizeof_checker!(size_span, HTMLSpanElement, 304, 368);
sizeof_checker!(size_htmlscript, HTMLScriptElement, 456, 520);
sizeof_checker!(size_htmlimage, HTMLImageElement, 552, 616);
// HTMLVideoElement has a 16-byte `planar_texture` under the `webgpu` feature. `./mach test-unit` builds with
// it (1208 on SpiderMonkey); the Boa figure was measured with `--no-default-features --features boa`, without it
// (with `webgpu` on Boa it would be 1272).
// On Windows it is 16 bytes larger: the element's fetch controller holds the sending end of a channel, and our
// fork of `ipc-channel` keeps with each end which child reads there (issue #772), 8 bytes, and whether the
// handle is an overlapped pipe, which `discard` needs (issue #1285), another 8, and the queue of what waits
// to be written into the end (issue #1804), a third 8. Measured on SpiderMonkey only.
const CHANNEL_END: usize = if cfg!(windows) { 24 } else { 0 };
sizeof_checker!(
    size_htmlvideo,
    HTMLVideoElement,
    1208 + CHANNEL_END,
    1256 + CHANNEL_END
);
sizeof_checker!(size_text, Text, 168, 232);
sizeof_checker!(size_characterdata, CharacterData, 168, 232);
sizeof_checker!(size_contentattributedata, ContentAttributeData, 72, 72);
