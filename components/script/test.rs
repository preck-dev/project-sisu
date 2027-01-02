/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// For compile-fail tests only.
// pub use script_bindings::cell::DomRefCell;
// pub use crate::dom::bindings::root::Dom;
pub use crate::dom::bindings::str::{ByteString, DOMString};
// pub use crate::dom::node::Node;

pub mod animation_event_times {
    pub use crate::dom::animations::eventorder::microseconds;
}

pub mod gathering {
    pub use crate::event_loop::gathering::{ask_once, gather, put_behind_older};
}

pub mod idle_period {
    pub use crate::event_loop::idle_period::{
        Busy, Conditions, FRAME, HIDDEN_PERIOD_INTERVAL, LONGEST_IDLE_PERIOD, SCROLL_QUIET,
        end_of_period, idle_deadline, next_period_allowed,
    };
}

pub mod picture_due {
    pub use crate::event_loop::picture_due::{HELD_BACK_LIMIT, INPUT_INTERVAL, picture_is_due};
}

pub mod service_worker {
    pub use crate::event_loop::script_thread::takes_worker_state;
}

#[cfg(feature = "spidermonkey")]
pub mod engine {
    pub use crate::engine::handle::{CountedRuntime, leave_runtime};
}

pub mod area {
    pub use crate::dom::html::htmlareaelement::{Area, Shape};
}

#[expect(non_snake_case)]
pub mod size_of {
    use std::mem::size_of;

    use crate::dom::bindings::root::Dom as DomHandle;
    use crate::dom::characterdata::CharacterData;
    use crate::dom::element::Element;
    use crate::dom::element::storage::ContentAttributeData;
    use crate::dom::eventtarget::EventTarget;
    use crate::dom::html::htmldivelement::HTMLDivElement;
    use crate::dom::html::htmlelement::HTMLElement;
    use crate::dom::html::htmlimageelement::HTMLImageElement;
    use crate::dom::html::htmlscriptelement::HTMLScriptElement;
    use crate::dom::html::htmlspanelement::HTMLSpanElement;
    use crate::dom::html::htmlvideoelement::HTMLVideoElement;
    use crate::dom::node::Node;
    use crate::dom::text::Text;

    /// A handle to a DOM object: one word on both engines, and `Option` of one costs nothing.
    pub fn Dom() -> usize {
        size_of::<DomHandle<Node>>()
    }

    pub fn OptionDom() -> usize {
        size_of::<Option<DomHandle<Node>>>()
    }

    /// What every DOM struct starts with: 16 bytes on SpiderMonkey, and on Boa the page world's slot, the table
    /// for the other worlds, the prototype id and the count of associated memory.
    pub fn Reflector() -> usize {
        size_of::<script_bindings::reflector::Reflector>()
    }

    pub fn CharacterData() -> usize {
        size_of::<CharacterData>()
    }

    pub fn Element() -> usize {
        size_of::<Element>()
    }

    pub fn EventTarget() -> usize {
        size_of::<EventTarget>()
    }

    pub fn HTMLDivElement() -> usize {
        size_of::<HTMLDivElement>()
    }

    pub fn HTMLElement() -> usize {
        size_of::<HTMLElement>()
    }

    pub fn HTMLImageElement() -> usize {
        size_of::<HTMLImageElement>()
    }

    pub fn HTMLScriptElement() -> usize {
        size_of::<HTMLScriptElement>()
    }

    pub fn HTMLSpanElement() -> usize {
        size_of::<HTMLSpanElement>()
    }

    pub fn HTMLVideoElement() -> usize {
        size_of::<HTMLVideoElement>()
    }

    pub fn Node() -> usize {
        size_of::<Node>()
    }

    pub fn Text() -> usize {
        size_of::<Text>()
    }

    pub fn ContentAttributeData() -> usize {
        size_of::<ContentAttributeData>()
    }
}

/// The real `Node`, `Element` and `Text` in trees, for `docs/design/boa-swap/measure/dom_nodes_real.rs` (issue 17 of
/// `docs/design/boa-swap/milestone-4.md`): the program that measures what a node costs in Boa's collector.
///
/// The structs are the real ones, made by the constructors of the structs with no document: a real `Document` needs
/// a `Window` and a script thread, and the real glue that runs them is issue 18's. The tree has the links of a real
/// one (`Node::link_last_child`). What is missing from a node of a page is what a document, a parser and script
/// give it: attributes, a parent that is an element with a document, listeners, rare data.
#[cfg(all(feature = "boa", not(feature = "spidermonkey")))]
pub mod real_nodes {
    use html5ever::{local_name, ns};
    use js::dom::interface::JsObject;
    use js::dom::{
        ContextAccess, DomObject, DomRoot, HasPrototype, MaybeUnreflectedDom, PrototypeInitializer,
        wrap_object,
    };

    use crate::dom::bindings::inheritance::Castable;
    use crate::dom::bindings::str::DOMString;
    use crate::dom::element::Element;
    use crate::dom::node::Node;
    use crate::dom::text::Text;

    /// A node that script reaches: the program asks it for its wrapper (`wrapper` makes it if it is not there).
    pub struct Reached<'a>(&'a Node);

    impl Reached<'_> {
        pub fn wrapper(&self, cx: &mut impl ContextAccess) -> JsObject {
            wrap_object(self.0, cx)
        }
    }

    /// The tree that `build` makes: held by its root, and the only thing the program does with it is to drop it.
    pub struct Tree(#[allow(dead_code)] DomRoot<Node>);

    /// The text of every `Text` node: 16 bytes, one allocation of the string's own.
    const TEXT: &str = "a text node here";

    /// What the nodes of a tree are.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Kind {
        /// Every node is a bare `Node`.
        Node,
        /// Every node is an `Element` (a `div`, with no attributes).
        Element,
        /// Every node is a `Text` of 16 bytes.
        Text,
        /// Elements and texts in turn: what a page is made of, in the proportion of one to one.
        Page,
    }

    impl Kind {
        pub const ALL: [Kind; 4] = [Kind::Node, Kind::Element, Kind::Text, Kind::Page];

        pub fn name(self) -> &'static str {
            match self {
                Kind::Node => "node",
                Kind::Element => "element",
                Kind::Text => "text",
                Kind::Page => "page",
            }
        }

        pub fn parse(text: &str) -> Kind {
            Kind::ALL
                .into_iter()
                .find(|kind| kind.name() == text)
                .unwrap_or_else(|| panic!("no such kind of tree: {text}"))
        }
    }

    /// The prototype ids of the three interfaces, for `js::dom::set_world_prototype`: a wrapper is made from the
    /// world's prototype for the id of its object, and there is no realm here that has defined the interfaces.
    pub fn prototype_ids() -> [u16; 3] {
        [
            <Node as HasPrototype>::PROTOTYPE_ID,
            <Element as HasPrototype>::PROTOTYPE_ID,
            <Text as HasPrototype>::PROTOTYPE_ID,
        ]
    }

    fn put_in_collector<T, C>(value: T, cx: &mut C, eager: bool) -> DomRoot<T>
    where
        T: DomObject + PrototypeInitializer + HasPrototype,
        C: ContextAccess,
    {
        let unreflected = MaybeUnreflectedDom::from_box(Box::new(value));
        if eager {
            unreflected.reflect_in_realm(cx)
        } else {
            unreflected.into_root()
        }
    }

    /// The `i`th node of a tree of this kind (the root is the 0th and is always a `Node`).
    fn node_of<C: ContextAccess>(kind: Kind, i: usize, cx: &mut C, eager: bool) -> DomRoot<Node> {
        let kind = if i == 0 { Kind::Node } else { kind };
        match kind {
            Kind::Node => put_in_collector(Node::new_without_document(), cx, eager),
            Kind::Element => element(cx, eager),
            Kind::Text => text(cx, eager),
            Kind::Page if i.is_multiple_of(2) => element(cx, eager),
            Kind::Page => text(cx, eager),
        }
    }

    fn element<C: ContextAccess>(cx: &mut C, eager: bool) -> DomRoot<Node> {
        let element = Element::new_without_document(local_name!("div"), ns!(html));
        let root = put_in_collector(element, cx, eager);
        DomRoot::from_ref(root.upcast::<Node>())
    }

    fn text<C: ContextAccess>(cx: &mut C, eager: bool) -> DomRoot<Node> {
        let text = Text::new_without_document(DOMString::from(TEXT.to_owned()));
        let root = put_in_collector(text, cx, eager);
        DomRoot::from_ref(root.upcast::<Node>())
    }

    /// The tree of `n` nodes of this kind: the root and `n - 1` nodes under it, each parent with up to eight
    /// children, level by level (as `dom_nodes.rs` and the probe's `gcpause` build theirs). With `eager`, every node
    /// has its page wrapper at once (decision D4), as a reflected node has. `reach` is called on one node in ten
    /// (and on the root), as script reaching it: the program makes the wrapper there (mode `lazy`) and gives it a
    /// property. Returns the root; the other nodes are held by the tree alone.
    pub fn build<C: ContextAccess>(
        cx: &mut C,
        kind: Kind,
        eager: bool,
        n: usize,
        mut reach: impl FnMut(Reached<'_>, usize, &mut C),
    ) -> Tree {
        let root = node_of(kind, 0, cx, eager);
        if n > 0 {
            reach(Reached(&root), 0, cx);
        }
        let mut level = vec![root.clone()];
        let mut made = 1;
        'levels: loop {
            let mut next = Vec::new();
            for parent in &level {
                for _ in 0..8 {
                    if made >= n {
                        break 'levels;
                    }
                    let child = node_of(kind, made, cx, eager);
                    Node::link_last_child(parent, &child);
                    if made % 10 == 0 {
                        reach(Reached(&child), made, cx);
                    }
                    next.push(child);
                    made += 1;
                }
            }
            level = next;
        }
        Tree(root)
    }
}

pub mod srcset {
    pub use crate::dom::srcset::{Descriptor, ImageSource, parse_a_srcset_attribute};
}

pub mod media_players {
    pub use crate::dom::html::htmlmediaelement::{
        HeldPicture, PlayerOrder, player_order, position_when_ended, seek_is_done_without_player,
    };
}

pub mod timers {
    use std::collections::VecDeque;
    use std::time::Instant;

    /// Takes what is due at `now` of timers that are only the times they are due at.
    pub fn take_due_timers(
        timers: &mut VecDeque<Instant>,
        due: &mut VecDeque<Instant>,
        now: Instant,
    ) -> bool {
        crate::event_loop::timers::take_due_timers(timers, due, now, |timer| *timer)
    }
}

pub mod timeranges {
    pub use crate::dom::timeranges::TimeRangesContainer;
}

pub mod text_input {
    pub use embedder_traits::EditingDirection;

    pub use crate::dom::html::form_controls::text_input::{
        ClipboardProvider, Lines, SelectionDirection, TextInput,
    };
}

pub mod held_responses {
    pub use crate::event_loop::held_responses::{
        HELD_MESSAGE_COST, HELD_RESPONSE_LIMIT, HeldResponses,
    };
}

pub mod encoding_detection {
    pub use crate::dom::servoparser::encoding::{
        get_xml_encoding, prescan_the_byte_stream_to_determine_the_encoding,
    };
}

pub mod unminify {
    pub use crate::dom::html::htmlscriptelement::substitute_with_local_script;
    pub use crate::unminify::create_output_file_in_directory;
}

pub mod console {
    pub use crate::dom::console::{ConsoleTable, TableRow};
}

#[cfg(feature = "webgl")]
pub mod webgl {
    pub use glow::{HALF_FLOAT, HALF_FLOAT_OES};
    use servo_canvas_traits::webgl::WebGLSLVersion;
    pub use servo_canvas_traits::webgl::{GlType, TexFormat, WebGLVersion};

    use crate::dom::webgl::extensions::oestexturehalffloat::OESTextureHalfFloat;
    use crate::dom::webgl::extensions::{WebGLExtension, WebGLExtensions};

    /// Returns the data type an upload of `type_` sends to a GL context listing `gl_extensions`.
    #[cfg_attr(crown, expect(crown::unrooted_must_root))]
    pub fn effective_type(
        webgl_version: WebGLVersion,
        api_type: GlType,
        gl_extensions: &str,
        type_: u32,
    ) -> u32 {
        // Upload types do not depend on the GLSL version.
        let glsl_version = WebGLSLVersion { major: 0, minor: 0 };
        let extensions = WebGLExtensions::new(webgl_version, api_type, glsl_version);
        extensions.init_once(|| gl_extensions.to_owned());
        extensions.effective_type(type_)
    }

    /// Returns the internal format used when uploading `internal_format` with `type_` to a GL
    /// context with the extensions listed in `gl_extensions` and OES_texture_half_float enabled.
    #[cfg_attr(crown, expect(crown::unrooted_must_root))]
    pub fn effective_half_float_internal_format(
        webgl_version: WebGLVersion,
        api_type: GlType,
        gl_extensions: &str,
        internal_format: TexFormat,
        type_: u32,
    ) -> TexFormat {
        // Upload formats do not depend on the GLSL version.
        let glsl_version = WebGLSLVersion { major: 0, minor: 0 };
        let extensions = WebGLExtensions::new(webgl_version, api_type, glsl_version);
        extensions.init_once(|| gl_extensions.to_owned());
        OESTextureHalfFloat::enable(&extensions);
        extensions.get_effective_tex_internal_format(internal_format, type_)
    }
}

pub mod svg_file {
    use std::rc::Rc;

    use servo_url::ServoUrl;

    use crate::dom::svg::svg_file::{FileDefinitions, FileReference, SvgFile};

    /// The source of the elements with these ids of an SVG file, as a picture gets it, or `None` if
    /// the file is refused.
    pub fn source_of_elements<'a>(
        file: &str,
        ids: impl IntoIterator<Item = &'a str>,
    ) -> Option<String> {
        let url = ServoUrl::parse("https://example.com/icons.svg").expect("This is a URL");
        let file = Rc::new(SvgFile::parse(file, url.clone(), url.clone())?);
        let mut definitions = FileDefinitions::default();
        for id in ids {
            let mut url = url.clone();
            url.set_fragment(Some(id));
            definitions.name(FileReference::new(url));
        }
        Some(definitions.into_source(|_| Some(file.clone())))
    }
}

/// A real `Window` on Boa for the tests of the generated glue (issue 18 of `docs/design/boa-swap/milestone-4.md`).
#[cfg(all(feature = "boa", not(feature = "spidermonkey")))]
pub mod real_window {
    pub use crate::boa::test_window::*;
}
