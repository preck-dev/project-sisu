/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

pub(crate) mod accessibility_data;
pub(crate) mod animation_manager;
#[expect(clippy::module_inception, reason = "The interface name is Document")]
pub(crate) mod document;
pub(crate) mod document_embedder_controls;
pub(crate) mod document_event_handler;
pub(crate) mod document_overlay_handler;
pub(crate) mod documentfragment;
pub(crate) mod documentorshadowroot;
pub(crate) mod documenttype;
pub(crate) mod domimplementation;
pub(crate) mod domparser;
pub(crate) mod editing;
pub(crate) mod favicon;
pub(crate) mod focus;
pub(crate) mod idle_callbacks;
mod iframe_collection;
mod interactive_element_command;
mod name_filter;
#[cfg(feature = "spidermonkey")]
mod named_access;
pub(crate) mod script_animations;
mod tree_ordered_index_map;
pub(crate) mod visibilitystateentry;
pub(crate) mod websocket;

pub(crate) use self::document::*;
#[cfg(feature = "spidermonkey")]
pub(crate) use self::named_access::document_shadow_check;
