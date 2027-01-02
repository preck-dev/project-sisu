/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

#![cfg_attr(crown, feature(register_tool))]
// Register the linter `crown`, which is the Servo-specific linter for the script crate.
#![cfg_attr(crown, register_tool(crown))]
// On Boa the files that do not compile yet are left out, and what is left leaves some of its imports and
// helpers without a user until the issue named by each marker above a `cfg` ports them back. The
// check on Boa (docs/checks.md) is about errors until then; the warnings come back with the files. The test
// build (the feature `generator-tests`, issue 7) is in the same case with either engine: the small set
// has no user for most of what the 589 files import.
#![cfg_attr(
    any(not(feature = "spidermonkey"), feature = "generator-tests"),
    allow(unused_imports, dead_code, unused_variables, unused_mut)
)]
// The WebIDL dictates the type of arguments for web content, which we can't change
#![expect(clippy::fn_params_excessive_bools)]

#[macro_use]
extern crate js as mozjs;
#[macro_use]
extern crate jstraceable_derive;
#[macro_use]
extern crate log;
#[macro_use]
extern crate malloc_size_of_derive;

pub mod assert;
pub mod buffer_source;
pub mod callback;
#[cfg(feature = "spidermonkey")]
pub mod cell;
// The memory files, over `js::dom` (milestone 3, issue 6).
#[cfg(not(feature = "spidermonkey"))]
#[path = "boa/cell.rs"]
pub mod cell;
mod constant;
// What a generated constructor does around the call of the interface's `Constructor` (milestone 3, issue 11).
#[cfg(not(feature = "spidermonkey"))]
#[path = "boa/constructor.rs"]
pub mod constructor;
#[cfg(feature = "spidermonkey")]
mod constructor;
pub mod conversions;
#[cfg(feature = "spidermonkey")]
pub mod dom;
// The memory files, over `js::dom` (milestone 3, issue 6).
#[cfg(not(feature = "spidermonkey"))]
#[path = "boa/dom.rs"]
pub mod dom;
pub mod domstring;
pub mod error;
#[cfg(feature = "spidermonkey")]
mod finalize;
#[cfg(not(feature = "spidermonkey"))]
#[path = "boa/finalize.rs"]
mod finalize;
pub mod guard;
mod import;
pub mod inheritance;
// SpiderMonkey's: the `JSClass` of an interface and of a global (`init_domjs_class`). Boa has no classes (D5): what a
// global's class gives it (`JSCLASS_DOM_GLOBAL`, the table of prototypes, the hooks) is `create_global_object`'s,
// a realm that is a world (issue 22, `docs/design/boa-swap/global-interfaces.md`).
#[cfg(feature = "spidermonkey")]
mod init;
#[cfg(feature = "spidermonkey")]
pub mod interface;
// The interface objects and prototype objects of a realm, made eagerly (milestone 3, issue 10).
#[cfg(not(feature = "spidermonkey"))]
#[path = "boa/interface.rs"]
pub mod interface;
pub mod interfaces;
pub mod iterable;
pub mod js;
pub mod like;
mod lock;
mod mem;
// SpiderMonkey's: `create_namespace_object` and `create_namespace_interface_objects`. Boa's are in `boa/interface.rs`
// (`create_namespace_interface_objects`, over `js::dom::interface::create_namespace_object`), which writes the
// members of a namespace as well since issue 22.
#[cfg(feature = "spidermonkey")]
mod namespace;
pub mod num;
// The observable arrays (milestone 3, issue 20): the attribute's getter and setter and the two algorithms that the
// generated glue calls; the arrays themselves are `js::dom::observable_array`'s.
#[cfg(feature = "spidermonkey")]
pub mod observablearray;
#[cfg(not(feature = "spidermonkey"))]
#[path = "boa/observablearray.rs"]
pub mod observablearray;
#[cfg(feature = "spidermonkey")]
pub mod permanent_root;
// The memory files, over `js::dom` (milestone 3, issue 6).
#[cfg(not(feature = "spidermonkey"))]
#[path = "boa/permanent_root.rs"]
pub mod permanent_root;
// The principals of a realm: a `JSPrincipals` of the engine on SpiderMonkey, a value in the realm's host data on Boa
// (milestone 4, issue 5).
pub mod principals;
// The proxies of interfaces with indexed or named properties (milestone 3, issue 20): the five functions that the
// generated operations are written around; the traps are `js::dom::proxy`'s.
#[cfg(not(feature = "spidermonkey"))]
#[path = "boa/proxyhandler.rs"]
pub mod proxyhandler;
#[cfg(feature = "spidermonkey")]
pub mod proxyhandler;
pub mod realms;
pub mod record;
#[cfg(feature = "spidermonkey")]
pub mod refcounted;
// The memory files, over `js::dom` (milestone 3, issue 6).
#[cfg(not(feature = "spidermonkey"))]
#[path = "boa/refcounted.rs"]
pub mod refcounted;
pub mod reflector;
#[cfg(feature = "spidermonkey")]
pub mod root;
// The memory files, over `js::dom` (milestone 3, issue 6).
#[cfg(not(feature = "spidermonkey"))]
#[path = "boa/root.rs"]
pub mod root;
pub mod routed_promise;
pub mod script_runtime;
pub mod serializable;
pub mod settings_stack;
pub mod str;
pub mod structuredclone;
pub mod tasks;
pub mod trace;
pub mod traits;
pub mod utils;
#[cfg(feature = "spidermonkey")]
pub mod weakref;
// The memory files, over `js::dom` (milestone 3, issue 6).
#[cfg(not(feature = "spidermonkey"))]
#[path = "boa/weakref.rs"]
pub mod weakref;
// Whether a `Window` of another realm may be reached: the host's half of the window proxy's check (milestone 5).
#[cfg(not(feature = "spidermonkey"))]
#[path = "boa/window_access.rs"]
pub mod window_access;
pub mod wrap;

#[allow(non_snake_case, unsafe_op_in_unsafe_fn)]
pub mod codegen {
    pub mod Globals {
        include!(concat!(env!("OUT_DIR"), "/Globals.rs"));
    }
    #[allow(unused_imports, clippy::enum_variant_names)]
    pub mod InheritTypes {
        include!(concat!(env!("OUT_DIR"), "/InheritTypes.rs"));
    }
    #[allow(clippy::upper_case_acronyms)]
    pub mod PrototypeList {
        include!(concat!(env!("OUT_DIR"), "/PrototypeList.rs"));
    }
    pub(crate) mod DomTypes {
        include!(concat!(env!("OUT_DIR"), "/DomTypes.rs"));
    }
    #[allow(
        clippy::extra_unused_type_parameters,
        clippy::missing_safety_doc,
        clippy::result_unit_err
    )]
    pub mod GenericBindings {
        include!(concat!(env!("OUT_DIR"), "/Bindings/mod.rs"));
    }
    #[allow(
        non_camel_case_types,
        unused_imports,
        unused_variables,
        clippy::large_enum_variant,
        clippy::upper_case_acronyms,
        clippy::enum_variant_names
    )]
    pub mod GenericUnionTypes {
        include!(concat!(env!("OUT_DIR"), "/GenericUnionTypes.rs"));
    }
    pub mod RegisterBindings {
        include!(concat!(env!("OUT_DIR"), "/RegisterBindings.rs"));
    }
}

// These trait exports are public, because they are used in the DOM bindings.
// Since they are used in derive macros,
// it is useful that they are accessible at the root of the crate.
pub(crate) use ::js::gc::Traceable as JSTraceable;

pub use crate::codegen::DomTypes::DomTypes;
pub(crate) use crate::reflector::{DomObject, MutDomObject, Reflector};
pub(crate) use crate::trace::CustomTraceable;
