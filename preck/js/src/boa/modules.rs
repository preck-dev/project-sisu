// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Module records for `script`'s module scripts on Boa. Not names of `mozjs`.
//!
//! `script` loads a module graph itself, because the loader of Boa is a future and the job executor of
//! [`jobs`](super::jobs) runs none that waits: it asks a record for its [`requests`](CompiledModule::requests),
//! gives each the record that stands for it ([`set_imported`](CompiledModule::set_imported)), and then calls
//! [`link`] and [`evaluate`].
//!
//! An `import()` and `import.meta` come to the host through [`ModuleHooks`]. The host finds the script that asks
//! by the data that it gave the record ([`CompiledModule::set_host_data`],
//! [`CompiledScript::set_host_data`](super::rust::CompiledScript::set_host_data)).

use std::any::Any;
use std::rc::Rc;

use boa_engine::module::{Module, ModuleRequest, Referrer};
use boa_engine::object::builtins::{JsPromise, JsWeakMap};
use boa_engine::object::{FunctionObjectBuilder, JsObject};
use boa_engine::vm::ActiveRunnable;
use boa_engine::{
    Context, JsData, JsError, JsNativeError, JsResult, JsString, JsValue, NativeFunction, js_string,
};
use boa_gc::{Finalize, Trace};

use super::context::{JSContext, in_native_function};
use super::jsapi::JSObject;
use super::rust::{ErrorInfo, HandleValue};

/// A module record. A holder that is on the collector's heap traces it, as with
/// [`CompiledScript`](super::rust::CompiledScript).
#[derive(Clone, Finalize, Trace)]
pub struct CompiledModule(Module);

/// One entry of a record's `[[RequestedModules]]`.
pub struct RequestedModule {
    pub specifier: String,
    /// The `type` import attribute, if there is one.
    pub module_type: Option<String>,
    /// Whether it has an import attribute other than `type`. No record's request has one ([`compile_module`]
    /// refuses it); that of an `import()` may.
    pub unsupported_attribute: bool,
    request: ModuleRequest,
}

impl RequestedModule {
    fn new(request: &ModuleRequest) -> Self {
        RequestedModule {
            specifier: request.specifier().to_std_string_lossy(),
            module_type: request
                .get_attribute("type")
                .map(|value| value.to_std_string_lossy()),
            unsupported_attribute: has_unsupported_attribute(request),
            request: request.clone(),
        }
    }
}

fn has_unsupported_attribute(request: &ModuleRequest) -> bool {
    request.attributes().iter().any(|a| *a.key() != "type")
}

/// The place of each `SyntaxError` of a module or a script whose text was not parsed, and of each that [`link`]
/// made of an import: a `WeakMap` of the context's, from the error object to its [`ParsePlace`]. A `SyntaxError` of
/// Boa's does not carry it, and such an error is reported long after it was parsed or linked, also from the module
/// or script that imports it.
struct ParsePlaces(JsWeakMap);

#[derive(Finalize, Trace, JsData)]
struct ParsePlace {
    // Text and numbers: nothing of the collector's.
    #[unsafe_ignore_trace]
    filename: String,
    line: u32,
    col: u32,
}

/// `error` as the value that it is from now on, with `info`'s place kept for it.
pub(super) fn keep_parse_place(ctx: &mut Context, error: JsError, info: ErrorInfo) -> JsError {
    let value = match error.into_opaque(ctx) {
        Ok(value) => value,
        Err(error) => return error,
    };
    if let Some(object) = value.as_object() {
        let places = if let Some(places) = ctx.get_data::<ParsePlaces>() {
            places.0.clone()
        } else {
            let places = super::jobs::weak_map(ctx);
            ctx.insert_data(ParsePlaces(places.clone()));
            places
        };
        let place = ParsePlace {
            filename: info.filename,
            line: info.line,
            col: info.col,
        };
        let place = JsObject::from_proto_and_data(None, place);
        // The key is an object, which is all that a `WeakMap` asks.
        let kept: JsResult<_> = places.set(&object, place.into(), ctx);
        debug_assert!(kept.is_ok());
    }
    JsError::from_opaque(value)
}

/// The file, the line and the column of the fault, if `value` is a `SyntaxError` for which [`keep_parse_place`]
/// kept one.
pub(super) fn parse_place(ctx: &mut Context, value: &JsValue) -> Option<(String, u32, u32)> {
    let object = value.as_object()?;
    let places = ctx.get_data::<ParsePlaces>()?.0.clone();
    let place = places.get(&object, ctx).ok()?.as_object()?;
    let place = place.downcast_ref::<ParsePlace>()?;
    Some((place.filename.clone(), place.line, place.col))
}

/// ParseModule, for the current realm. `filename` and `first_line` are as for
/// [`compile_script`](super::rust::compile_script).
///
/// # Errors
///
/// The `SyntaxError` is the pending exception: the text was not parsed, or asks for an import attribute other
/// than `type`, which is all that the web has.
// The error is the pending exception of the context, as with `compile_script`'s callers.
#[allow(clippy::result_unit_err)]
pub fn compile_module(
    cx: &mut JSContext,
    source: &str,
    filename: &str,
    first_line: u32,
) -> Result<CompiledModule, ()> {
    let first_line = first_line.max(1);
    let padded = super::rust::start_on_line(source, first_line);
    let code =
        boa_engine::Source::from_bytes(padded.as_bytes()).with_path(std::path::Path::new(filename));
    let module = match Module::parse(code, None, &mut cx.state().ctx) {
        Ok(module) => module,
        Err(error) => {
            let (error, info) = super::rust::syntax_error(error, &padded, filename, first_line);
            let error = keep_parse_place(&mut cx.state().ctx, error, info);
            cx.set_pending(error);
            return Err(());
        },
    };
    let unsupported = module
        .requested_modules()
        .iter()
        .any(has_unsupported_attribute);
    if unsupported {
        cx.set_pending(
            JsNativeError::syntax()
                .with_message("unsupported import attribute")
                .into(),
        );
        return Err(());
    }
    Ok(CompiledModule(module))
}

/// `ParseJSONModule(source)`: a record whose default export is what `source` parses to, with the intrinsics of
/// the current realm and none of the page's code.
///
/// # Errors
///
/// The `SyntaxError` is the pending exception.
// The error is the pending exception of the context, as with `compile_module`.
#[allow(clippy::result_unit_err)]
pub fn compile_json_module(cx: &mut JSContext, source: &str) -> Result<CompiledModule, ()> {
    match Module::parse_json(JsString::from(source), &mut cx.state().ctx) {
        Ok(module) => Ok(CompiledModule(module)),
        Err(error) => {
            // A request to interrupt the thread stops the parser with an error that no script can catch, and
            // that cannot be a pending exception: the caller is given an ordinary one.
            let error = match error.into_opaque(&mut cx.state().ctx) {
                Ok(value) => JsError::from_opaque(value),
                Err(_) => JsNativeError::error()
                    .with_message("the script was stopped")
                    .into(),
            };
            cx.set_pending(error);
            Err(())
        },
    }
}

/// `CreateDefaultExportSyntheticModule(value)`, for the current realm: what a CSS and a text module are.
pub fn create_default_export_module(cx: &mut JSContext, value: HandleValue) -> CompiledModule {
    // SAFETY: what a handle points at is rooted.
    let value = unsafe { super::value::from_jsval(value.get()) };
    CompiledModule(Module::from_value_as_default(value, &mut cx.state().ctx))
}

impl CompiledModule {
    /// The record's `[[RequestedModules]]`, in the order of the source.
    #[must_use]
    pub fn requests(&self) -> Vec<RequestedModule> {
        self.0
            .requested_modules()
            .iter()
            .map(RequestedModule::new)
            .collect()
    }

    /// Keeps `data` with the record, for [`ModuleHooks`]. It holds nothing of the collector's.
    pub fn set_host_data(&self, data: Rc<dyn Any>) {
        self.0.set_host_data(data);
    }

    /// Records `module` as what `request`, one of [`requests`](Self::requests), stands for.
    ///
    /// # Panics
    /// If the request is another record's.
    pub fn set_imported(&self, request: &RequestedModule, module: &CompiledModule) {
        self.0
            .set_imported_module(request.request.clone(), &module.0);
    }
}

/// The `SyntaxError` of an import that is not found, or is ambiguous, ends in Boa with " at line L, col C of
/// `path`". The place is taken out of the message, which the page reads, and kept beside the error. It is that
/// of the module with the import, which may be a dependency of the one that is linked. Any other error is left
/// as it is.
fn keep_link_place(ctx: &mut Context, error: JsError) -> JsError {
    let Some(native) = error.as_native() else {
        return error;
    };
    if !native.is_syntax() {
        return error;
    }
    let Some((message, info)) = split_link_place(native.message()) else {
        return error;
    };
    let placed = native.clone().with_message(message);
    keep_parse_place(ctx, placed.into(), info)
}

/// `text` without the place at its end, and the place.
fn split_link_place(text: &str) -> Option<(String, ErrorInfo)> {
    let (message, place) = text.rsplit_once(" at line ")?;
    let (line, place) = place.split_once(", col ")?;
    let (col, path) = place.split_once(" of `")?;
    let info = ErrorInfo {
        message: message.to_owned(),
        filename: path.strip_suffix('`')?.to_owned(),
        line: line.parse().ok()?,
        col: col.parse().ok()?,
        muted_errors: false,
    };
    Some((message.to_owned(), info))
}

/// `record.Link()`. Every request of the graph must have its record.
///
/// # Errors
/// The exception is pending.
#[allow(clippy::result_unit_err)]
pub fn link(cx: &mut JSContext, module: &CompiledModule) -> Result<(), ()> {
    let result = module.0.link(&mut cx.state().ctx);
    result.map_err(|error| {
        let error = keep_link_place(&mut cx.state().ctx, error);
        cx.set_pending(error);
    })
}

/// How [`evaluate`] ended.
pub enum Evaluation {
    /// The graph ran to its end.
    Done,
    /// It threw: the error is the pending exception.
    Threw,
    /// A top-level `await` waits: the promise of the evaluation, which nothing keeps alive yet.
    Waiting(*mut JSObject),
}

/// `record.Evaluate()` of a linked record. A promise that is rejected at once counts as handled: the caller
/// reports the exception.
pub fn evaluate(cx: &mut JSContext, module: &CompiledModule) -> Evaluation {
    let result = module.0.evaluate(&mut cx.state().ctx);
    // As after a classic script: a panic of a native function goes on here.
    super::panic::maybe_resume_unwind();
    let result = result.and_then(|promise| match promise.state() {
        boa_engine::builtins::promise::PromiseState::Fulfilled(_) => Ok(Evaluation::Done),
        boa_engine::builtins::promise::PromiseState::Rejected(reason) => {
            handle(cx, &promise);
            Err(JsError::from_opaque(reason))
        },
        boa_engine::builtins::promise::PromiseState::Pending => Ok(Evaluation::Waiting(
            super::object::object_to_raw(&promise.into()),
        )),
    });
    result.unwrap_or_else(|error| {
        cx.set_pending(error);
        Evaluation::Threw
    })
}

/// Gives a rejected promise a handler that does nothing. `catch` reads the page's `Symbol.species`, so
/// this runs the page's code.
fn handle(cx: &mut JSContext, promise: &JsPromise) {
    let context = &mut cx.state().ctx;
    let nothing = NativeFunction::from_copy_closure(|_, _, _| Ok(JsValue::undefined()))
        .to_js_function(context.realm());
    // What the page's code throws here is dropped: the caller reports the error of the evaluation.
    let _ = promise.catch(nothing, context);
}

/// What the host keeps on a script or module, if it was given any.
pub type HostData = Option<Rc<dyn Any>>;

/// The data of the script or module whose code is running (HTML's "active script"), the code of a function being
/// that of the script that made it: `None` if the host itself is running, or if the record was given none.
pub fn active_host_data(cx: &mut JSContext) -> HostData {
    match cx.state().ctx.get_active_script_or_module()? {
        ActiveRunnable::Script(script) => script.host_data(),
        ActiveRunnable::Module(module) => module.host_data(),
    }
}

/// What the host does for `import()` and `import.meta`. The data is that of the script or module that asks.
#[derive(Clone, Copy)]
pub struct ModuleHooks {
    /// Loads what an `import()` asks for, and ends it with [`DynamicImport::finish`] or
    /// [`DynamicImport::reject`], at once or later. Called in the realm of the `import()`.
    pub import: fn(&mut JSContext, HostData, RequestedModule, DynamicImport),
    /// `import.meta.url`.
    pub url: fn(HostData) -> String,
    /// `import.meta.resolve(specifier)`: `None` with an exception pending.
    pub resolve: fn(&mut JSContext, HostData, String) -> Option<String>,
}

/// Gives the runtime of `cx` its [`ModuleHooks`].
///
/// # Panics
/// If the context is not a [`Runtime`](super::rust::Runtime)'s.
pub fn set_module_hooks(cx: &mut JSContext, hooks: ModuleHooks) {
    super::jobs::keep_module_hooks(cx, hooks);
}

/// An `import()` that waits for the host. A holder that is on the collector's heap traces it. One that is dropped
/// leaves its promise pending.
#[derive(Finalize, Trace)]
pub struct DynamicImport(
    /// `None` once it has ended. An `Option`, because a type that traces has a `Drop` of its own: nothing can be
    /// moved out of it.
    Option<boa_engine::module::DynamicImport>,
);

impl DynamicImport {
    /// Links and evaluates `module`, whose graph the host has loaded, and fulfils the promise with its namespace;
    /// what linking or evaluating throws rejects it.
    pub fn finish(mut self, cx: &mut JSContext, module: &CompiledModule) {
        if let Some(import) = self.0.take() {
            // An error here is the engine's own, and there is nobody to give it to.
            let _ = import.finish(Ok(module.0.clone()), &mut cx.state().ctx);
        }
    }

    /// Rejects the promise with `reason`.
    pub fn reject(mut self, cx: &mut JSContext, reason: HandleValue) {
        // SAFETY: the handle holds a live value.
        let value = unsafe { super::value::from_jsval(reason.get()) };
        if let Some(import) = self.0.take() {
            let _ = import.finish(Err(JsError::from_opaque(value)), &mut cx.state().ctx);
        }
    }
}

/// Gives an `import()` to the host. Gives it back if the host's function could not be called.
pub(super) fn offer_import(
    hooks: ModuleHooks,
    referrer: &Referrer,
    request: &ModuleRequest,
    import: boa_engine::module::DynamicImport,
    context: &mut Context,
) -> Option<boa_engine::module::DynamicImport> {
    let data = match referrer {
        Referrer::Module(module) => module.host_data(),
        Referrer::Script(script) => script.host_data(),
        Referrer::Realm(_) => None,
    };
    let request = RequestedModule::new(request);
    let mut import = Some(import);
    // The host's function leaves no exception pending: it rejects the promise.
    let _ = in_native_function(context, |cx| {
        if let Some(import) = import.take() {
            (hooks.import)(cx, data, request, DynamicImport(Some(import)));
        }
    });
    import
}

/// What `import.meta.resolve` of one module keeps.
#[derive(Finalize, Trace)]
struct Resolver {
    #[unsafe_ignore_trace]
    data: Option<Rc<dyn Any>>,
    #[unsafe_ignore_trace]
    hooks: ModuleHooks,
}

/// <https://html.spec.whatwg.org/multipage/#hostgetimportmetaproperties>: `url` and `resolve`.
pub(super) fn fill_import_meta(
    hooks: ModuleHooks,
    import_meta: &JsObject,
    module: &Module,
    context: &mut Context,
) {
    let data = module.host_data();
    let url = JsString::from((hooks.url)(data.clone()).as_str());
    let resolve = NativeFunction::from_copy_closure_with_captures(
        |_, args, resolver: &Resolver, context| {
            let specifier = args.first().cloned().unwrap_or_default();
            let specifier = specifier.to_string(context)?.to_std_string_lossy();
            let url = in_native_function(context, |cx| {
                (resolver.hooks.resolve)(cx, resolver.data.clone(), specifier)
            })?;
            Ok(url.map_or_else(JsValue::undefined, |url| {
                JsString::from(url.as_str()).into()
            }))
        },
        Resolver { data, hooks },
    );
    let resolve = FunctionObjectBuilder::new(context.realm(), resolve)
        .name(js_string!("resolve"))
        .length(1)
        .build();
    // The object is new and has no prototype: neither definition can fail.
    let _ = import_meta.create_data_property(js_string!("url"), url, context);
    let _ = import_meta.create_data_property(js_string!("resolve"), resolve, context);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The message that the page reads after `error` went through [`keep_link_place`], and the kept place.
    fn placed(error: JsNativeError) -> (String, Option<(String, u32, u32)>) {
        let ctx = &mut Context::default();
        let value = keep_link_place(ctx, error.into())
            .into_opaque(ctx)
            .expect("an error that a script can catch");
        let object = value.as_object().expect("an error object");
        let message = object
            .get(js_string!("message"), ctx)
            .expect("the message is read")
            .to_string(ctx)
            .expect("the message is a string")
            .to_std_string_escaped();
        (message, parse_place(ctx, &value))
    }

    #[test]
    fn the_place_of_a_link_error_is_kept_beside_the_message() {
        let error = JsNativeError::syntax().with_message(
            "could not find export `x` in module `./c.js` at line 3, col 10 of `https://a.test/b.js`",
        );
        assert_eq!(
            placed(error),
            (
                String::from("could not find export `x` in module `./c.js`"),
                Some((String::from("https://a.test/b.js"), 3, 10))
            )
        );
    }

    #[test]
    fn an_error_without_a_whole_place_is_left_as_it_is() {
        for text in [
            "could not find export `x` in module `./c.js`",
            "not found at line 3, col 10",
            "not found at line 3, col x of `a.js`",
            "not found at line 3, col 10 of `a.js",
        ] {
            let error = JsNativeError::syntax().with_message(text);
            assert_eq!(placed(error), (text.to_owned(), None));
        }
        // Only a `SyntaxError` is one of the linker's with a place.
        let text = "too deep at line 3, col 10 of `a.js`";
        let error = JsNativeError::range().with_message(text);
        assert_eq!(placed(error), (text.to_owned(), None));
    }
}
