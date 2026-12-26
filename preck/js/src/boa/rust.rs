// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::rust`: handles, the engine and runtime, and the global class, plus
//! `js::rust::wrappers2`, the functions of SpiderMonkey's interface that this slice offers.

use std::borrow::Cow;
use std::cell::Cell;
use std::marker::PhantomData;
use std::ops::{ControlFlow, Deref, DerefMut};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use boa_engine::{JsError, JsNativeError, JsValue};
use boa_gc::Finalize;

use super::context::{JSContext, RawJSContext};
pub use super::gc::{
    CustomAutoRooterGuard, CustomTrace, GCMethods, Handle, HandleId, HandleObject, HandleString,
    HandleValue, MutableHandle, MutableHandleId, MutableHandleObject, MutableHandleString,
    MutableHandleValue, Trace,
};
use super::gc::{Keep, RootKind};
use super::jsapi;
use super::jsapi::{JSClass, JSClassOps, MutableHandleIdVector, jsid};
// The names that the scripting crates need, one module for each issue of milestone 4 (`script/`, decision D4).
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::clone::rust::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::execution::rust::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::globals::rust::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::promises::rust::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::runtime::rust::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::tracing::rust::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::values::rust::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::web::rust::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::webapis::rust::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::window_proxy::rust::*;
#[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
pub use super::script::workers::rust::*;

thread_local! {
    /// The context of this thread's runtime, while there is one ([`Runtime::get`]).
    static RUNTIME_CONTEXT: Cell<Option<NonNull<RawJSContext>>> = const { Cell::new(None) };
}

/// Options for a new realm. Not used by this slice.
#[derive(Default)]
pub struct RealmOptions(jsapi::RealmOptions);

impl Deref for RealmOptions {
    type Target = jsapi::RealmOptions;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for RealmOptions {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

#[derive(PartialEq)]
enum EngineState {
    Uninitialized,
    Initialized,
    ShutDown,
}

static ENGINE_STATE: Mutex<EngineState> = Mutex::new(EngineState::Uninitialized);

/// Why the engine could not be started.
#[derive(Debug)]
pub enum JSEngineError {
    /// It is running already.
    AlreadyInitialized,
    /// It was shut down, and cannot be started again.
    AlreadyShutDown,
    /// Not used on Boa.
    InitFailed,
}

/// The engine of the process. As on SpiderMonkey, it can be started once.
pub struct JSEngine {
    outstanding_handles: Arc<AtomicU32>,
    // Keeps the type on the thread that made it.
    marker: PhantomData<*mut ()>,
}

/// A handle that a `Runtime` needs, to keep the engine alive.
pub struct JSEngineHandle(Arc<AtomicU32>);

impl Clone for JSEngineHandle {
    fn clone(&self) -> JSEngineHandle {
        self.0.fetch_add(1, Ordering::SeqCst);
        JSEngineHandle(self.0.clone())
    }
}

impl Drop for JSEngineHandle {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl JSEngine {
    /// Starts the engine.
    pub fn init() -> Result<JSEngine, JSEngineError> {
        let mut state = ENGINE_STATE
            .lock()
            .expect("the engine state is not poisoned");
        match *state {
            EngineState::Initialized => Err(JSEngineError::AlreadyInitialized),
            EngineState::ShutDown => Err(JSEngineError::AlreadyShutDown),
            EngineState::Uninitialized => {
                *state = EngineState::Initialized;
                Ok(JSEngine {
                    outstanding_handles: Arc::new(AtomicU32::new(0)),
                    marker: PhantomData,
                })
            },
        }
    }

    /// Whether every handle has been given back.
    pub fn can_shutdown(&self) -> bool {
        self.outstanding_handles.load(Ordering::SeqCst) == 0
    }

    /// A handle for a `Runtime`.
    pub fn handle(&self) -> JSEngineHandle {
        self.outstanding_handles.fetch_add(1, Ordering::SeqCst);
        JSEngineHandle(self.outstanding_handles.clone())
    }
}

impl Drop for JSEngine {
    fn drop(&mut self) {
        let mut state = ENGINE_STATE
            .lock()
            .expect("the engine state is not poisoned");
        *state = EngineState::ShutDown;
        assert!(
            self.can_shutdown(),
            "There are outstanding JSEngineHandles."
        );
    }
}

/// A runtime: Boa's context, with the thread's collector. One per thread.
pub struct Runtime {
    /// The context, from `Box::leak`: owned by the runtime, given back in `drop`, and reached
    /// only through this pointer and copies of it (`cx`, [`Runtime::get`]), so that no `Box` of
    /// it is moved or used while they are.
    state: NonNull<RawJSContext>,
    cx: JSContext,
    _engine: JSEngineHandle,
}

impl Runtime {
    /// Makes the runtime of this thread.
    pub fn new(engine: JSEngineHandle) -> Runtime {
        assert!(
            RUNTIME_CONTEXT.get().is_none(),
            "this thread has a runtime already"
        );
        // The context has the job executor and the rejection hook of `js::jobs`.
        let mut state = Box::new(RawJSContext::new(super::jobs::RuntimeJobs::context()));
        // What `ThreadSafeJSContext::request_interrupt_callback` sets, the engine reads (issue 855).
        state
            .ctx
            .set_interrupt_flag(super::script::runtime::interrupt_flag());
        // The realm that the context starts in, so that `AutoRealm::new` on its global enters it
        // from another realm.
        let global = state.ctx.global_object();
        let realm = state.ctx.realm().clone();
        super::object::register_realm(&mut state.ctx, &global, &realm);
        // With the feature `gc-stress`, the thread is in the mode that collects at every
        // allocation from here on (`js::dom::start_thread`). Not before: the thousands of objects
        // that Boa makes for its built-ins are not what the mode is for.
        #[cfg(target_pointer_width = "64")]
        super::dom::start_thread();
        let state = NonNull::from(Box::leak(state));
        // SAFETY: the context is alive as long as the runtime, and this is its first `JSContext`.
        let cx = unsafe { JSContext::from_ptr(state) };
        RUNTIME_CONTEXT.set(Some(state));
        Runtime {
            state,
            cx,
            _engine: engine,
        }
    }

    /// The context of this thread's runtime, or `None` if the thread has none, as on
    /// SpiderMonkey. `script_bindings` uses it where no `JSContext` is at hand (when a
    /// `PermanentRoot` is dropped, for instance).
    ///
    /// The pointer is the one that every `JSContext` of the runtime holds. A `JSContext` made
    /// from it with [`JSContext::from_ptr`] is subject to that function's rules: in particular,
    /// `from_ptr` panics while a native function that `js::context::in_native_function` runs is
    /// running on the thread, because that function's own `JSContext` is the one to use then.
    pub fn get() -> Option<NonNull<RawJSContext>> {
        RUNTIME_CONTEXT.get()
    }

    /// The context.
    pub fn cx(&mut self) -> &mut JSContext {
        &mut self.cx
    }

    /// The context, for what cannot collect.
    pub fn cx_no_gc(&self) -> &JSContext {
        &self.cx
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // Boa frees what is left while the thread's other state is being destroyed, and a
        // thread must not be left with live objects (the plan, 4.1: "Leaving a thread in
        // order"). So what the thread holds for pointers (the realms and the strings that were
        // handed out) goes, the context goes, and everything is collected.
        super::object::clear_thread_state();
        super::roots::clear();
        RUNTIME_CONTEXT.set(None);
        // SAFETY: made by `Box::leak` in `new` and given back here only; `cx` is not used again,
        // and `Runtime::get` gives no pointer from now on.
        drop(unsafe { Box::from_raw(self.state.as_ptr()) });
        boa_gc::force_collect();
    }
}

/// What `evaluate_script` is told about a script: its name and its first line, for the messages and the
/// stack of an error. SpiderMonkey's wrapper of this name also holds the options that its compiler is given;
/// on Boa there are none, so only the name and the line are kept.
pub struct CompileOptionsWrapper {
    filename: std::ffi::CString,
    line: u32,
}

impl CompileOptionsWrapper {
    /// The options for a script called `filename` that begins at `line`.
    pub fn new(_cx: &JSContext, filename: std::ffi::CString, line: u32) -> Self {
        CompileOptionsWrapper { filename, line }
    }

    /// The name of the script.
    pub fn filename(&self) -> &str {
        self.filename.to_str().unwrap_or("<not UTF-8>")
    }

    /// The first line of the script.
    pub fn line(&self) -> u32 {
        self.line
    }
}

/// A classic script that [`compile_script`] made: Boa's script record, or why the text could not be parsed (the
/// script's "error to rethrow"). It is bound to the realm that it was compiled in. A holder that is on the
/// collector's heap traces it, or the script keeps its realm, and with it the window, alive for good.
///
/// Not a name of `mozjs`: there a compiled script is a `JSScript`.
#[derive(Finalize, boa_gc::Trace)]
pub struct CompiledScript(Result<boa_engine::Script, ParseError>);

#[derive(Finalize, boa_gc::Trace)]
struct ParseError {
    error: JsError,
    // Text and numbers: nothing of the collector's.
    #[unsafe_ignore_trace]
    info: ErrorInfo,
}

impl CompiledScript {
    /// Keeps `data` with the script, for [`ModuleHooks`](super::modules::ModuleHooks): an `import()` of its code
    /// is told it. It holds nothing of the collector's. A script that was not parsed runs no code.
    pub fn set_host_data(&self, data: std::rc::Rc<dyn std::any::Any>) {
        if let Ok(script) = &self.0 {
            script.set_host_data(data);
        }
    }

    /// The message and the place of the parse error, or `None` if the script was parsed. The place is here
    /// because a `SyntaxError` of Boa's parser does not carry it.
    #[must_use]
    pub fn parse_error(&self) -> Option<&ErrorInfo> {
        self.0.as_ref().err().map(|error| &error.info)
    }
}

/// Parses `source` as a classic script of the current realm. `filename` is the name that errors and the stack of
/// calls give, and `first_line` the line of that file on which the script begins (0 counts as 1): as many
/// newlines are put in front of the source, less one. The column of the first line is that of the source alone.
///
/// The bytecode is made when the script first runs, and kept in the script.
pub fn compile_script(
    cx: &mut JSContext,
    source: &str,
    filename: &str,
    first_line: u32,
) -> CompiledScript {
    let first_line = first_line.max(1);
    let padded = start_on_line(source, first_line);
    let code =
        boa_engine::Source::from_bytes(padded.as_bytes()).with_path(std::path::Path::new(filename));
    CompiledScript(
        boa_engine::Script::parse(code, None, &mut cx.state().ctx)
            .map_err(|error| parse_error(error, &padded, filename, first_line)),
    )
}

/// `source` behind the newlines that put its first line on line `first_line`.
pub(super) fn start_on_line(source: &str, first_line: u32) -> Cow<'_, str> {
    if first_line <= 1 {
        return Cow::Borrowed(source);
    }
    let mut padded = "\n".repeat(first_line as usize - 1);
    // A hashbang comment is one only at the very start of the text; behind the newlines it is a line comment.
    match source.strip_prefix("#!") {
        Some(rest) => {
            padded.push_str("//");
            padded.push_str(rest);
        },
        None => padded.push_str(source),
    }
    Cow::Owned(padded)
}

/// The `SyntaxError` of [`parse_error`] and what it says of the place, for a module (`js::modules`).
pub(super) fn syntax_error(
    error: JsError,
    padded: &str,
    filename: &str,
    first_line: u32,
) -> (JsError, ErrorInfo) {
    let parsed = parse_error(error, padded, filename, first_line);
    // Both are cloned: `ParseError` is traced, so nothing can be moved out of it.
    (parsed.error.clone(), parsed.info.clone())
}

/// The error to keep for a text that Boa could not parse: the `SyntaxError` without the place in its message, and
/// the place beside it.
fn parse_error(error: JsError, padded: &str, filename: &str, first_line: u32) -> ParseError {
    let text = error
        .as_native()
        .map_or_else(|| error.to_string(), |native| native.message().to_owned());
    // Boa's parser ends most messages with "at line L, col C".
    let placed = text.rsplit_once(" at line ").and_then(|(message, place)| {
        let (line, col) = place.split_once(", col ")?;
        Some((message.to_owned(), line.parse().ok()?, col.parse().ok()?))
    });
    let (message, line, col) = placed.unwrap_or_else(|| {
        // The text ended too early: its last line. Anything else without a place: the first.
        let line = if text == "abrupt end" {
            u32::try_from(padded.lines().count()).map_or(first_line, |last| last.max(first_line))
        } else {
            first_line
        };
        (text.clone(), line, 0)
    });
    ParseError {
        error: JsNativeError::syntax().with_message(message.clone()).into(),
        info: ErrorInfo {
            message,
            filename: filename.to_owned(),
            line,
            col,
            muted_errors: false,
        },
    }
}

/// Runs a compiled script in its realm, which the caller has entered, and stores what it gives in `rval`, if the
/// caller wants it. If the script throws, or was not parsed, the error is the pending exception of the context and
/// the result is `Err(())`.
///
/// Boa gives the value of the last statement, as SpiderMonkey does. `rval` must be a rooted slot, as the
/// result of `rooted!` is.
// The error is the pending exception of the context, as with `evaluate_script`.
#[allow(clippy::result_unit_err)]
pub fn execute_script(
    cx: &mut JSContext,
    script: &CompiledScript,
    rval: Option<MutableHandleValue>,
) -> Result<(), ()> {
    let result = match &script.0 {
        Ok(script) => script.evaluate(&mut cx.state().ctx),
        Err(error) => Err(error.error.clone()),
    };
    // A Rust panic that a native function of the DOM caught (`js::panic::wrap_panic`) stopped the script as an
    // error that script cannot catch: it goes on here, on the Rust side of the call, as it does after
    // `mozjs`'s `evaluate_script`.
    super::panic::maybe_resume_unwind();
    match (result, rval) {
        (Ok(value), Some(mut rval)) => match super::value::to_jsval(cx, &value) {
            Some(value) => {
                rval.set(value);
                Ok(())
            },
            None => Err(()),
        },
        (Ok(_), None) => Ok(()),
        (Err(error), _) => {
            super::value::set_pending(cx, error);
            Err(())
        },
    }
}

/// Compiles and runs a script in the realm of `glob` and stores what it gives in `rval`. If it throws, or cannot
/// be parsed, the error is the pending exception of the context and the result is `Err(())`, as on SpiderMonkey.
/// The rest is as for [`compile_script`] and [`execute_script`].
// The error is the pending exception of the context, and the signature copies mozjs's `evaluate_script`.
#[allow(clippy::result_unit_err)]
pub fn evaluate_script(
    cx: &mut JSContext,
    glob: HandleObject,
    script: &str,
    rval: MutableHandleValue,
    options: CompileOptionsWrapper,
) -> Result<(), ()> {
    let mut realm = super::realm::AutoRealm::new_from_handle(cx, glob);
    let script = compile_script(&mut realm, script, options.filename(), options.line());
    execute_script(&mut realm, &script, Some(rval))
}

/// Whether the script is one function expression in parentheses and nothing else.
fn is_one_function(script: &boa_engine::ast::Script) -> bool {
    use boa_engine::ast::{Expression, Statement, StatementListItem};

    let [StatementListItem::Statement(statement)] = script.statements().statements() else {
        return false;
    };
    matches!(
        &**statement,
        Statement::Expression(Expression::Parenthesized(inner))
            if matches!(inner.expression(), Expression::FunctionExpression(_))
    )
}

/// Makes the function of an event handler content attribute ("getting the current value of the event handler",
/// steps 3.7 to 3.12, of the HTML Standard) in the realm that the caller has entered, and stores it in `function`.
///
/// The function is called `name`, has the parameters `params` and the body `body`, which begins on line `line` of
/// `filename` (0 counts as 1). `scopes` are the objects whose properties the body can name, the outermost first,
/// each like the object of a `with` statement (with its `Symbol.unscopables`). `name` and `params` are put into
/// source text as they are, so they must be identifiers.
///
/// The body is parsed alone first: one that closes the function early (`}`) is a `SyntaxError` and runs nothing.
/// Boa has no scope chain for a function that is compiled from text, so the body is then compiled inside one
/// factory function for each scope, which opens it with `with` and is called here. Two known differences from
/// SpiderMonkey's `CompileFunction`: the function's `toString` gives no name (`function (event) {..`), and the
/// column of an error on the body's first line can count the text in front of it.
///
/// Not a name of `mozjs`.
///
/// # Errors
///
/// The exception is pending. `Some` tells the place of a parse error, which a `SyntaxError` of Boa's does not carry.
///
/// # Safety
/// Each of `scopes` must hold a live object, as every handle does.
#[allow(clippy::too_many_arguments)]
pub unsafe fn compile_event_handler(
    cx: &mut JSContext,
    name: &str,
    params: &[&str],
    body: &str,
    scopes: &[HandleObject],
    filename: &str,
    line: u32,
    mut function: MutableHandleObject,
) -> Result<(), Option<ErrorInfo>> {
    let line = line.max(1);
    let before = "\n".repeat(line as usize - 1);
    // Both are cloned: `ParseError` is traced, so nothing can be moved out of it.
    let fail = |cx: &mut JSContext, error: &ParseError| {
        super::value::set_pending(cx, error.error.clone());
        Some(error.info.clone())
    };

    // The text is the body inside a function, which must be all there is in it. (Boa's `parse_function_body` stops
    // at a `}` that opens nothing and does not say so.)
    let alone = format!("{before}(function ({}) {{{body}\n}})", params.join(", "));
    let parsed = boa_engine::parser::Parser::new(boa_engine::Source::from_bytes(alone.as_bytes()))
        .parse_eval(false, cx.state().ctx.interner_mut())
        .map_err(|error| error.to_string())
        .and_then(|(script, _)| {
            if is_one_function(&script) {
                Ok(())
            } else {
                Err("the body closes its function".to_owned())
            }
        });
    if let Err(message) = parsed {
        let error = JsNativeError::syntax().with_message(message).into();
        return Err(fail(cx, &parse_error(error, &alone, filename, line)));
    }

    // A factory's own `arguments` is nearer than the objects around it, so no property of one of them is taken
    // for it.
    let source = format!(
        "{factories}({{ {name}: function ({params}) {{{body}\n}} }}).{name}{ends}",
        factories = "(function () { with (arguments[0]) return ".repeat(scopes.len()),
        params = params.join(", "),
        ends = "; })".repeat(scopes.len()),
    );
    let compiled = compile_script(cx, &source, filename, line);
    let script = match &compiled.0 {
        Ok(script) => script,
        Err(error) => return Err(fail(cx, error)),
    };
    let mut value = script.evaluate(&mut cx.state().ctx);
    for scope in scopes {
        let pointer = std::ptr::NonNull::new(scope.get()).expect("the scope is an object");
        // SAFETY: the caller promises that the object is alive.
        let scope = unsafe { super::object::object_from_raw(pointer) };
        value = value.and_then(|factory| {
            factory
                .as_callable()
                .expect("the text gives a factory for each scope")
                .call(&JsValue::undefined(), &[scope.into()], &mut cx.state().ctx)
        });
    }
    match value {
        Ok(value) => {
            let object = value.as_object().expect("the text gives a function");
            function.set(super::object::object_to_raw(&object));
            Ok(())
        },
        Err(error) => {
            super::value::set_pending(cx, error);
            Err(None)
        },
    }
}

/// `ToString` of ECMAScript (`mozjs::rust::ToString`): the string that `value` converts to, or null with the
/// exception pending if the conversion throws (a symbol, an object whose `toString` throws).
///
/// The string is not rooted: the caller puts it in a rooting slot before anything else can allocate, as on
/// SpiderMonkey.
///
/// # Safety
/// `value` must hold a live value, as every handle does.
pub unsafe fn ToString(cx: &mut JSContext, value: HandleValue) -> *mut jsapi::JSString {
    // SAFETY: a handle holds a live value.
    let value = unsafe { super::value::from_jsval(value.get()) };
    match value.to_string(&mut cx.state().ctx) {
        Ok(string) => super::object::string_to_raw(string),
        Err(error) => {
            super::value::set_pending(cx, error);
            std::ptr::null_mut()
        },
    }
}

/// What an [`IdVector`] holds: the keys, and for each the counted handle that keeps its string or its symbol
/// alive (an integer key has none).
pub(crate) struct IdVectorData {
    ids: Vec<jsid>,
    keep: Vec<Keep>,
}

impl IdVectorData {
    /// Adds `id` at the end, and roots it.
    ///
    /// # Safety
    /// A string or a symbol in `id` must be alive.
    pub(crate) unsafe fn push(&mut self, id: jsid) {
        self.keep.push(<jsid as RootKind>::keep(&id));
        self.ids.push(id);
    }
}

/// A rooted list of the keys of properties (`mozjs`'s `IdVector`): what `GetPropertyKeys` fills through
/// [`IdVector::handle_mut`]. It derefs to the keys, which stay alive for as long as the vector does.
pub struct IdVector(Box<IdVectorData>);

impl IdVector {
    /// An empty list.
    pub fn new(_cx: &mut JSContext) -> IdVector {
        IdVector(Box::new(IdVectorData {
            ids: Vec::new(),
            keep: Vec::new(),
        }))
    }

    /// The handle through which the list is filled. The vector must outlive every use of it, as on
    /// SpiderMonkey.
    pub fn handle_mut(&mut self) -> MutableHandleIdVector {
        MutableHandleIdVector {
            ptr: &raw mut *self.0,
        }
    }
}

impl Deref for IdVector {
    type Target = [jsid];

    fn deref(&self) -> &[jsid] {
        &self.0.ids
    }
}

/// Why [`for_of`] stopped before the end.
#[derive(Clone, Copy, Debug)]
pub enum ForOfIterationFailure<OtherError> {
    /// The value has no `Symbol.iterator` method. No exception is pending.
    ValueIsNotIterable,
    /// There is a pending exception.
    JSFailed,
    /// What the callback gave.
    Other(OtherError),
}

impl<OtherError> From<OtherError> for ForOfIterationFailure<OtherError> {
    fn from(value: OtherError) -> Self {
        Self::Other(value)
    }
}

fn for_of_type_error<OtherError>(
    cx: &mut JSContext,
    message: &str,
) -> ForOfIterationFailure<OtherError> {
    super::value::set_pending_type_error(cx, message);
    ForOfIterationFailure::JSFailed
}

fn for_of_failed<OtherError>(
    cx: &mut JSContext,
    error: boa_engine::JsError,
) -> ForOfIterationFailure<OtherError> {
    super::value::set_pending(cx, error);
    ForOfIterationFailure::JSFailed
}

/// Runs `callback` on each value that `iterable` gives, as `for (const value of iterable)` does
/// (`mozjs::rust::for_of`): the iterator is the result of the value's `Symbol.iterator` method, and each step
/// calls the `next` that the iterator had when it was made and reads `done` and `value` of what it returns
/// (ECMAScript's `GetIterator` and `IteratorStep`). This is how a `sequence<T>` is read.
///
/// The callback gives `ControlFlow::Break(())` to stop early. As in `mozjs`, the iterator's `return` is not
/// called when the loop stops early or the callback fails.
///
/// Two differences from `mozjs`. A `Symbol.iterator` that is `null` counts as none
/// (`ValueIsNotIterable`), as the standard's `GetMethod` has it; SpiderMonkey throws a `TypeError`. And the
/// context is a `&mut JSContext`, not any type that can give one.
pub fn for_of<Callback, OtherError>(
    cx: &mut JSContext,
    iterable: HandleValue<'_>,
    mut callback: Callback,
) -> Result<(), ForOfIterationFailure<OtherError>>
where
    Callback: FnMut(
        &mut JSContext,
        HandleValue<'_>,
    ) -> Result<ControlFlow<()>, ForOfIterationFailure<OtherError>>,
{
    use boa_engine::{JsSymbol, JsValue, js_string};

    // SAFETY: a handle holds a live value.
    let iterable = unsafe { super::value::from_jsval(iterable.get()) };
    // The counted handles below (`iterable`, `iterator`, `next`) are outside Boa's heap, so they are roots.
    let object = match iterable.to_object(&mut cx.state().ctx) {
        Ok(object) => object,
        Err(error) => return Err(for_of_failed(cx, error)),
    };
    let method = match object.get(JsSymbol::iterator(), &mut cx.state().ctx) {
        Ok(method) => method,
        Err(error) => return Err(for_of_failed(cx, error)),
    };
    if method.is_null_or_undefined() {
        return Err(ForOfIterationFailure::ValueIsNotIterable);
    }
    let Some(method) = method.as_callable() else {
        return Err(for_of_type_error(cx, "the value is not iterable"));
    };
    let iterator = match method.call(&iterable, &[], &mut cx.state().ctx) {
        Ok(iterator) => iterator,
        Err(error) => return Err(for_of_failed(cx, error)),
    };
    let Some(iterator) = iterator.as_object() else {
        return Err(for_of_type_error(
            cx,
            "the result of the Symbol.iterator method is not an object",
        ));
    };
    let next = match iterator.get(js_string!("next"), &mut cx.state().ctx) {
        Ok(next) => next,
        Err(error) => return Err(for_of_failed(cx, error)),
    };
    let iterator = JsValue::from(iterator);

    // SAFETY: the slot does not use the raw context.
    crate::rooted!(in(unsafe { cx.raw_cx_no_gc() }) let mut value = super::jsval::UndefinedValue());
    loop {
        let Some(next) = next.as_callable() else {
            return Err(for_of_type_error(
                cx,
                "the iterator's next is not a function",
            ));
        };
        let result = match next.call(&iterator, &[], &mut cx.state().ctx) {
            Ok(result) => result,
            Err(error) => return Err(for_of_failed(cx, error)),
        };
        let Some(result) = result.as_object() else {
            return Err(for_of_type_error(
                cx,
                "the iterator's result is not an object",
            ));
        };
        let done = match result.get(js_string!("done"), &mut cx.state().ctx) {
            Ok(done) => done.to_boolean(),
            Err(error) => return Err(for_of_failed(cx, error)),
        };
        if done {
            break;
        }
        let item = match result.get(js_string!("value"), &mut cx.state().ctx) {
            Ok(item) => item,
            Err(error) => return Err(for_of_failed(cx, error)),
        };
        match super::value::to_jsval(cx, &item) {
            // `item` holds the value until the slot does.
            Some(item) => value.set(item),
            None => return Err(ForOfIterationFailure::JSFailed),
        }
        if callback(cx, value.handle())?.is_break() {
            break;
        }
    }

    Ok(())
}

static SIMPLE_GLOBAL_CLASS_OPS: JSClassOps = JSClassOps {
    addProperty: None,
    delProperty: None,
    enumerate: None,
    newEnumerate: None,
    resolve: None,
    mayResolve: None,
    finalize: None,
    call: None,
    construct: None,
    trace: None,
};

/// A simple class for global objects, mainly for tests. On Boa the class of a global is not
/// used: every global is Boa's own global object.
pub static SIMPLE_GLOBAL_CLASS: JSClass = JSClass {
    name: c"Global".as_ptr(),
    flags: 0,
    cOps: &raw const SIMPLE_GLOBAL_CLASS_OPS,
    spec: std::ptr::null(),
    ext: std::ptr::null(),
    oOps: std::ptr::null(),
};

/// The functions of SpiderMonkey's interface that this slice offers, as `js::rust::wrappers2`.
pub mod wrappers2 {
    use std::ffi::{CStr, c_char};

    use boa_engine::builtins::object::OrdinaryObject;
    use boa_engine::builtins::typed_array::TypedArray;
    use boa_engine::object::builtins::{JsArray, JsPromise, JsWeakMap};
    use boa_engine::object::{IntegrityLevel, JsObject};
    use boa_engine::property::{PropertyDescriptor as BoaPropertyDescriptor, PropertyKey};
    use boa_engine::{Context, JsError, JsString, JsValue, js_string};

    // The functions on array buffers and views that take the context (milestone 3, issue 19).
    pub use super::super::buffers::wrappers2::*;
    // `Call`, `EnterRealm`, `LeaveRealm` and `JS_WrapObject` (milestone 3, issue 17).
    pub use super::super::callbacks::wrappers2::*;
    use super::super::context::JSContext;
    use super::super::gc::{
        HandleId, HandleObject, HandleValue, MutableHandle, MutableHandleValue,
    };
    use super::super::jsapi::{
        ExceptionStackBehavior, GCReason, JSClass, JSITER_HIDDEN, JSITER_OWNONLY, JSITER_SYMBOLS,
        JSObject, JSPROP_ENUMERATE, JSPROP_PERMANENT, JSPROP_READONLY, JSPrincipals,
        MutableHandleIdVector, OnNewGlobalHookOption, PromiseState, PropertyDescriptor,
        RealmOptions, Value, jsid,
    };
    use super::super::jsval::{Int32Value, StringValue, SymbolValue, UndefinedValue};
    use super::super::object::{ClassData, id_to_key, key_to_id, object_to_raw, register_realm};
    use super::super::roots;
    // The names that the scripting crates need, one module for each issue of milestone 4 (`script/`, decision D4).
    #[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
    pub use super::super::script::clone::wrappers2::*;
    #[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
    pub use super::super::script::execution::wrappers2::*;
    #[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
    pub use super::super::script::globals::wrappers2::*;
    #[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
    pub use super::super::script::promises::wrappers2::*;
    #[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
    pub use super::super::script::runtime::wrappers2::*;
    #[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
    pub use super::super::script::tracing::wrappers2::*;
    #[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
    pub use super::super::script::values::wrappers2::*;
    #[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
    pub use super::super::script::web::wrappers2::*;
    #[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
    pub use super::super::script::webapis::wrappers2::*;
    #[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
    pub use super::super::script::window_proxy::wrappers2::*;
    #[allow(unused_imports)] // Empty until an issue of milestone 4 adds names.
    pub use super::super::script::workers::wrappers2::*;
    use super::super::value::{from_jsval, set_pending, set_pending_type_error, to_jsval};

    fn property_key(name: *const c_char) -> JsString {
        // SAFETY: the caller of the public functions promises a valid C string.
        let name = unsafe { CStr::from_ptr(name) };
        JsString::from(name.to_string_lossy().as_ref())
    }

    /// Makes a new realm with a global object and returns the global.
    ///
    /// The class, the principals and the options are ignored: the global is Boa's. Returns null,
    /// with an exception pending, if Boa cannot make the realm.
    ///
    /// # Safety
    /// As on SpiderMonkey, the result must be rooted before anything else can allocate.
    pub unsafe fn JS_NewGlobalObject(
        cx: &mut JSContext,
        _clasp: *const JSClass,
        _principals: *mut JSPrincipals,
        _hook_option: OnNewGlobalHookOption,
        _options: *const RealmOptions,
    ) -> *mut JSObject {
        let realm = match cx.state().ctx.create_realm() {
            Ok(realm) => realm,
            Err(error) => {
                set_pending(cx, error);
                return std::ptr::null_mut();
            },
        };
        let ctx = &mut cx.state().ctx;
        let old = ctx.enter_realm(realm.clone());
        let global = ctx.global_object();
        ctx.enter_realm(old);
        register_realm(ctx, &global, &realm);
        object_to_raw(&global)
    }

    /// Makes an object like `{}` in the current realm.
    ///
    /// # Safety
    /// As on SpiderMonkey, the result must be rooted before anything else can allocate.
    pub unsafe fn JS_NewPlainObject(cx: &mut JSContext) -> *mut JSObject {
        let ctx = &mut cx.state().ctx;
        let object = JsObject::with_object_proto(ctx.intrinsics());
        object_to_raw(&object)
    }

    /// Makes an object of a class in the current realm. Boa calls the class's `finalize` when it
    /// frees the object. The first argument is null (there is no `GCContext`); the second is the
    /// dying object's address (`ClassData::this`), which is good while the finalizer runs and
    /// must not be used to make a handle (`stand-in-slice-1.md`, row 10). A null `clasp` is
    /// SpiderMonkey's plain class: the object is the one that [`JS_NewPlainObject`] makes.
    ///
    /// # Safety
    /// `clasp` must be null or outlive the object. As on SpiderMonkey, the result must be rooted
    /// before anything else can allocate.
    pub unsafe fn JS_NewObject(cx: &mut JSContext, clasp: *const JSClass) -> *mut JSObject {
        if clasp.is_null() {
            // SAFETY: as for this function.
            return unsafe { JS_NewPlainObject(cx) };
        }
        let ctx = &mut cx.state().ctx;
        let prototype = ctx.intrinsics().constructors().object().prototype();
        let realm = ctx.realm().clone();
        let object = ClassData::object(clasp, realm, prototype);
        object_to_raw(&object)
    }

    /// Whether `obj` or its prototype chain has the property `name`, in `*foundp`. Returns false,
    /// with an exception pending, if asking fails (a proxy's trap that throws).
    ///
    /// # Safety
    /// `name` must be a valid C string, `obj` a live object and `foundp` writable.
    pub unsafe fn JS_HasProperty(
        cx: &mut JSContext,
        obj: HandleObject,
        name: *const c_char,
        foundp: *mut bool,
    ) -> bool {
        let key = property_key(name);
        // SAFETY: the handle holds a live object.
        let object = unsafe { object_of(obj) };
        match object.has_property(key, &mut cx.state().ctx) {
            Ok(found) => {
                // SAFETY: the caller promises a writable `foundp`.
                unsafe { *foundp = found };
                true
            },
            Err(error) => {
                set_pending(cx, error);
                false
            },
        }
    }

    /// Whether `obj` has the own property `name`, in `*foundp`. Returns false, with an exception
    /// pending, if asking fails.
    ///
    /// # Safety
    /// `name` must be a valid C string, `obj` a live object and `foundp` writable.
    pub unsafe fn JS_HasOwnProperty(
        cx: &mut JSContext,
        obj: HandleObject,
        name: *const c_char,
        foundp: *mut bool,
    ) -> bool {
        let key = property_key(name);
        // SAFETY: the handle holds a live object.
        let object = unsafe { object_of(obj) };
        match object.has_own_property(key, &mut cx.state().ctx) {
            Ok(found) => {
                // SAFETY: the caller promises a writable `foundp`.
                unsafe { *foundp = found };
                true
            },
            Err(error) => {
                set_pending(cx, error);
                false
            },
        }
    }

    /// Reads a property. Returns false, with an exception pending, if reading fails.
    ///
    /// # Safety
    /// `name` must be a valid C string and `obj` a live object.
    pub unsafe fn JS_GetProperty(
        cx: &mut JSContext,
        obj: HandleObject,
        name: *const c_char,
        mut vp: MutableHandleValue,
    ) -> bool {
        let key = property_key(name);
        // SAFETY: the handle holds a live object.
        let object = unsafe { object_of(obj) };
        match object.get(key, &mut cx.state().ctx) {
            Ok(value) => match to_jsval(cx, &value) {
                Some(value) => {
                    vp.set(value);
                    true
                },
                None => false,
            },
            Err(error) => {
                set_pending(cx, error);
                false
            },
        }
    }

    /// Writes a property. Returns false, with an exception pending, if writing fails.
    ///
    /// # Safety
    /// `name` must be a valid C string, `obj` a live object, and `v` a live value.
    pub unsafe fn JS_SetProperty(
        cx: &mut JSContext,
        obj: HandleObject,
        name: *const c_char,
        v: HandleValue,
    ) -> bool {
        let key = property_key(name);
        // SAFETY: the handles hold live values.
        let (object, value) = unsafe { (object_of(obj), from_jsval(v.get())) };
        match object.set(key, value, true, &mut cx.state().ctx) {
            Ok(_) => true,
            Err(error) => {
                set_pending(cx, error);
                false
            },
        }
    }

    /// The key of Boa's for `id`, or a `TypeError` and `None` for the key that is nothing.
    ///
    /// # Safety
    /// A string or a symbol in `id` must be alive.
    unsafe fn key_of(cx: &mut JSContext, id: jsid) -> Option<PropertyKey> {
        // SAFETY: as for the caller.
        let key = unsafe { id_to_key(id) };
        if key.is_none() {
            set_pending_type_error(cx, "the key of a property is void");
        }
        key
    }

    /// What `[[GetOwnProperty]]` of `object` gives for `key`, as the object that
    /// `Object.getOwnPropertyDescriptor` returns (Boa's own function, called from Rust and not looked up on
    /// the global, which script can change): `None` if the object has no such property, and `Err(())`, with
    /// the exception pending, if asking throws (a proxy's trap). The descriptor object is a new, ordinary one
    /// with data properties only, so reading it runs no script.
    fn own_property(
        cx: &mut JSContext,
        object: &JsObject,
        key: &PropertyKey,
    ) -> Result<Option<JsObject>, ()> {
        let arguments = [JsValue::from(object.clone()), JsValue::from(key)];
        let found = OrdinaryObject::get_own_property_descriptor(
            &JsValue::undefined(),
            &arguments,
            &mut cx.state().ctx,
        );
        match found {
            Ok(found) => Ok(found.as_object()),
            Err(error) => {
                set_pending(cx, error);
                Err(())
            },
        }
    }

    /// The field `name` of a descriptor object that [`own_property`] made, if it has one.
    fn descriptor_field(
        cx: &mut JSContext,
        descriptor: &JsObject,
        name: JsString,
    ) -> Result<Option<JsValue>, ()> {
        let ctx = &mut cx.state().ctx;
        let found = descriptor
            .has_own_property(name.clone(), ctx)
            .and_then(|has| {
                if has {
                    descriptor.get(name, ctx).map(Some)
                } else {
                    Ok(None)
                }
            });
        found.map_err(|error| set_pending(cx, error))
    }

    /// The own keys of `obj`, added to `props` in the order of the standard (`[[OwnPropertyKeys]]`: the
    /// array indices in ascending order, then the strings and then the symbols, each in the order in which
    /// they were made). `flags` must have `JSITER_OWNONLY`: the stand-in does not walk the prototype chain.
    /// Without `JSITER_SYMBOLS` the symbols are left out, and without `JSITER_HIDDEN` the keys of properties
    /// that are not enumerable. Returns false, with an exception pending, if asking fails (a proxy's trap).
    ///
    /// # Safety
    /// `obj` must hold a live object, and `props` must be the handle of a live `IdVector`.
    pub unsafe fn GetPropertyKeys(
        cx: &mut JSContext,
        obj: HandleObject,
        flags: u32,
        props: MutableHandleIdVector,
    ) -> bool {
        assert!(
            flags & JSITER_OWNONLY != 0,
            "GetPropertyKeys of the stand-in lists own keys only"
        );
        // SAFETY: the handle holds a live object.
        let object = unsafe { object_of(obj) };
        // The keys are counted handles outside Boa's heap, so what they point at is alive until the end.
        let keys = match object.own_property_keys(&mut cx.state().ctx) {
            Ok(keys) => keys,
            Err(error) => {
                set_pending(cx, error);
                return false;
            },
        };
        let mut wanted = Vec::with_capacity(keys.len());
        for key in &keys {
            if flags & JSITER_SYMBOLS == 0 && matches!(key, PropertyKey::Symbol(_)) {
                continue;
            }
            if flags & JSITER_HIDDEN == 0 {
                // An index of an array or a typed array is looked up without the descriptor object that
                // `own_property` makes: `console.log` asks this of arrays with millions of elements.
                if let PropertyKey::Index(_) = key {
                    if object.is::<TypedArray>() {
                        wanted.push(key);
                        continue;
                    }
                    if object.is_array() {
                        let found = object.borrow().properties().get(key);
                        if found.is_some_and(|found| found.enumerable() == Some(true)) {
                            wanted.push(key);
                        }
                        continue;
                    }
                }
                let Ok(found) = own_property(cx, &object, key) else {
                    return false;
                };
                let Some(found) = found else {
                    continue;
                };
                match descriptor_field(cx, &found, js_string!("enumerable")) {
                    Ok(Some(enumerable)) if enumerable.to_boolean() => {},
                    Ok(_) => continue,
                    Err(()) => return false,
                }
            }
            wanted.push(key);
        }
        // SAFETY: the caller promises that `props` is the handle of a live `IdVector`.
        let props = unsafe { &mut *props.ptr };
        for key in wanted {
            // SAFETY: `keys` keeps the string or the symbol of the key alive.
            unsafe { props.push(key_to_id(key)) };
        }
        true
    }

    /// The own property `id` of `obj`, in `desc`; `*isNone` says whether there is none (`desc` is then the
    /// empty descriptor). Returns false, with an exception pending, if asking fails (a proxy's trap).
    ///
    /// # Safety
    /// `obj` and `id` must hold a live object and a live key, `desc` must be the handle of a rooted slot, and
    /// `isNone` must be writable.
    pub unsafe fn JS_GetOwnPropertyDescriptorById(
        cx: &mut JSContext,
        obj: HandleObject,
        id: HandleId,
        mut desc: MutableHandle<PropertyDescriptor>,
        isNone: *mut bool,
    ) -> bool {
        // SAFETY: the handles hold a live object and a live key.
        let (object, key) = unsafe { (object_of(obj), key_of(cx, id.get())) };
        let Some(key) = key else {
            return false;
        };
        let Ok(found) = own_property(cx, &object, &key) else {
            return false;
        };
        let Some(found) = found else {
            desc.set(PropertyDescriptor::default());
            // SAFETY: the caller promises a writable `isNone`.
            unsafe { *isNone = true };
            return true;
        };
        // The values that are read here are held by `found`, the descriptor object, until `desc` holds them.
        let Ok(fields) = descriptor_fields(cx, &found) else {
            return false;
        };
        desc.set(fields);
        // SAFETY: the caller promises a writable `isNone`.
        unsafe { *isNone = false };
        true
    }

    /// The `PropertyDescriptor` for a descriptor object that [`own_property`] made. Nothing roots the value,
    /// the getter and the setter in it: the caller holds the descriptor object until a slot holds the result.
    fn descriptor_fields(cx: &mut JSContext, found: &JsObject) -> Result<PropertyDescriptor, ()> {
        let mut result = PropertyDescriptor::default();
        for (name, has, flag) in [
            (
                js_string!("configurable"),
                &mut result.has_configurable,
                &mut result.configurable,
            ),
            (
                js_string!("enumerable"),
                &mut result.has_enumerable,
                &mut result.enumerable,
            ),
            (
                js_string!("writable"),
                &mut result.has_writable,
                &mut result.writable,
            ),
        ] {
            if let Some(value) = descriptor_field(cx, found, name)? {
                *has = true;
                *flag = value.to_boolean();
            }
        }
        if let Some(value) = descriptor_field(cx, found, js_string!("value"))? {
            result.value_ = to_jsval(cx, &value).ok_or(())?;
            result.has_value = true;
        }
        for (name, has, function) in [
            (
                js_string!("get"),
                &mut result.has_getter,
                &mut result.getter_,
            ),
            (
                js_string!("set"),
                &mut result.has_setter,
                &mut result.setter_,
            ),
        ] {
            if let Some(value) = descriptor_field(cx, found, name)? {
                *has = true;
                // A getter or a setter that is `undefined` is null.
                if let Some(object) = value.as_object() {
                    *function = object_to_raw(&object);
                }
            }
        }
        Ok(result)
    }

    /// Reads the property `id`. Returns false, with an exception pending, if reading fails.
    ///
    /// # Safety
    /// `obj` and `id` must hold a live object and a live key.
    pub unsafe fn JS_GetPropertyById(
        cx: &mut JSContext,
        obj: HandleObject,
        id: HandleId,
        mut vp: MutableHandleValue,
    ) -> bool {
        // SAFETY: the handles hold a live object and a live key.
        let (object, key) = unsafe { (object_of(obj), key_of(cx, id.get())) };
        let Some(key) = key else {
            return false;
        };
        match object.get(key, &mut cx.state().ctx) {
            Ok(value) => match to_jsval(cx, &value) {
                Some(value) => {
                    vp.set(value);
                    true
                },
                None => false,
            },
            Err(error) => {
                set_pending(cx, error);
                false
            },
        }
    }

    /// The value for a key: the integer, the string, the symbol, or `undefined` for the key that is nothing.
    /// It does not fail.
    ///
    /// # Safety
    /// A string or a symbol in `id` must be alive, and `vp` must be the handle of a rooted slot.
    pub unsafe fn JS_IdToValue(_cx: &mut JSContext, id: jsid, mut vp: MutableHandleValue) -> bool {
        if id.is_int() {
            vp.set(Int32Value(id.to_int()));
        } else if id.is_string() {
            // SAFETY: the caller promises that the string is alive, and `set` takes a counted handle.
            vp.set(StringValue(unsafe { &*id.to_string() }));
        } else if id.is_symbol() {
            // `set` takes a counted handle, as for a string.
            vp.set(SymbolValue(id.to_symbol()));
        } else {
            vp.set(UndefinedValue());
        }
        true
    }

    /// Defines the data property whose name is the `namelen` UTF-16 code units at `name`, with `value` and
    /// the attributes `attrs` (`JSPROP_ENUMERATE`, `JSPROP_READONLY`, `JSPROP_PERMANENT`), on `obj` itself:
    /// no setter of the prototype chain runs. Returns false, with an exception pending, if the object refuses.
    ///
    /// # Safety
    /// `name` must point at `namelen` code units, and `obj` and `value` must hold a live object and value.
    pub unsafe fn JS_DefineUCProperty2(
        cx: &mut JSContext,
        obj: HandleObject,
        name: *const u16,
        namelen: usize,
        value: HandleValue,
        attrs: u32,
    ) -> bool {
        // SAFETY: the caller promises `namelen` code units at `name`.
        let name = unsafe { std::slice::from_raw_parts(name, namelen) };
        let key = PropertyKey::from(JsString::from(name));
        // SAFETY: the handles hold live values.
        let (object, value) = unsafe { (object_of(obj), from_jsval(value.get())) };
        let descriptor = BoaPropertyDescriptor::builder()
            .value(value)
            .writable(attrs & u32::from(JSPROP_READONLY) == 0)
            .enumerable(attrs & u32::from(JSPROP_ENUMERATE) != 0)
            .configurable(attrs & u32::from(JSPROP_PERMANENT) == 0);
        match object.define_property_or_throw(key, descriptor, &mut cx.state().ctx) {
            Ok(_) => true,
            Err(error) => {
                set_pending(cx, error);
                false
            },
        }
    }

    /// Whether `value` is an array, in `*isArray`. Returns true: on Boa asking cannot fail.
    ///
    /// A proxy whose target is an array is not one here, where SpiderMonkey (and `Array.isArray`) says that it
    /// is: Boa does not offer the standard's `IsArray` to an embedder.
    ///
    /// # Safety
    /// `value` must hold a live value and `isArray` must be writable.
    pub unsafe fn IsArrayObject(
        _cx: &mut JSContext,
        value: HandleValue,
        isArray: *mut bool,
    ) -> bool {
        // SAFETY: the handle holds a live value.
        let value = unsafe { from_jsval(value.get()) };
        let is_array = value.as_object().is_some_and(|object| object.is_array());
        // SAFETY: the caller promises a writable `isArray`.
        unsafe { *isArray = is_array };
        true
    }

    /// Freezes `obj`, as `Object.freeze` does. Returns false, with an exception pending, if the object
    /// refuses (a proxy's trap).
    ///
    /// # Safety
    /// `obj` must hold a live object.
    pub unsafe fn JS_FreezeObject(cx: &mut JSContext, obj: HandleObject) -> bool {
        // SAFETY: the handle holds a live object.
        let object = unsafe { object_of(obj) };
        match object.set_integrity_level(IntegrityLevel::Frozen, &mut cx.state().ctx) {
            Ok(frozen) => frozen,
            Err(error) => {
                set_pending(cx, error);
                false
            },
        }
    }

    /// Runs a full collection.
    ///
    /// # Safety
    /// As on SpiderMonkey, anything that is not rooted may be freed.
    pub unsafe fn JS_GC(_cx: &mut JSContext, _reason: GCReason) {
        boa_gc::force_collect();
    }

    /// Whether an exception is pending.
    ///
    /// # Safety
    /// None needed beyond a live context; `unsafe` as on SpiderMonkey.
    pub unsafe fn JS_IsExceptionPending(cx: &JSContext) -> bool {
        cx.is_pending()
    }

    /// Clears the pending exception.
    ///
    /// # Safety
    /// None needed beyond a live context; `unsafe` as on SpiderMonkey.
    pub unsafe fn JS_ClearPendingException(cx: &JSContext) {
        cx.clear_pending();
    }

    /// Makes `v` the pending exception, in place of any that was: what script sees thrown when the native
    /// function that is running returns. `behavior` is not used (Boa keeps no stack with the exception).
    ///
    /// # Safety
    /// `v` must hold a live value; `unsafe` as on SpiderMonkey.
    pub unsafe fn JS_SetPendingException(
        cx: &mut JSContext,
        v: HandleValue,
        _behavior: ExceptionStackBehavior,
    ) {
        // SAFETY: the handle holds a live value.
        let value = unsafe { from_jsval(v.get()) };
        set_pending(cx, JsError::from_opaque(value));
    }

    /// The pending exception, as a value, in `vp`, and leaves it pending. Returns false, and leaves `vp`
    /// as it was, if none is pending. An error that the engine made (a `TypeError` of a conversion, say) is
    /// made an object here, and that object stays pending, so that a second call gives the same object.
    ///
    /// # Safety
    /// None needed beyond a live context; `unsafe` as on SpiderMonkey.
    pub unsafe fn JS_GetPendingException(cx: &mut JSContext, mut vp: MutableHandleValue) -> bool {
        let Some(error) = cx.take_pending() else {
            return false;
        };
        let value = error.into_opaque(&mut cx.state().ctx);
        let value = match value {
            Ok(value) => value,
            // An error that cannot be made a value (an engine error that script cannot catch) stays
            // pending as it was, and there is no value to give.
            Err(error) => {
                set_pending(cx, error);
                return false;
            },
        };
        // The value is put back first: the pending slot roots it while it is converted.
        set_pending(cx, JsError::from_opaque(value.clone()));
        match to_jsval(cx, &value) {
            Some(raw) => {
                vp.set(raw);
                true
            },
            None => false,
        }
    }

    /// The resolving functions of the promises that [`NewPromiseObject`] made, by promise: a `WeakMap` of
    /// the context's, in its host data, from the promise to `[resolve, reject]`. Boa resolves a promise
    /// only through the functions that were made with it, so they are kept for [`ResolvePromise`] and
    /// [`RejectPromise`]; the map holds an entry only as long as its promise is alive (an ephemeron), so
    /// a promise that nothing else holds is freed with its functions, as on SpiderMonkey.
    struct PromiseResolvers(JsWeakMap);

    fn promise_resolvers(ctx: &mut Context) -> JsWeakMap {
        if let Some(resolvers) = ctx.get_data::<PromiseResolvers>() {
            return resolvers.0.clone();
        }
        let resolvers = crate::boa::jobs::weak_map(ctx);
        ctx.insert_data(PromiseResolvers(resolvers.clone()));
        resolvers
    }

    /// Makes a pending promise in the current realm. With an `executor` (an object that is not null), calls
    /// it with the promise's resolving functions, as `new Promise(executor)` does: a function that throws
    /// rejects the promise with what it threw. Returns null, with an exception pending, if the executor
    /// cannot be called.
    ///
    /// # Safety
    /// `executor` must hold null or a live object. As on SpiderMonkey, the result must be rooted before
    /// anything else can allocate.
    pub unsafe fn NewPromiseObject(cx: &mut JSContext, executor: HandleObject) -> *mut JSObject {
        let executor = std::ptr::NonNull::new(executor.get())
            // SAFETY: the handle holds a live object.
            .map(|pointer| unsafe { super::super::object::object_from_raw(pointer) });
        if executor
            .as_ref()
            .is_some_and(|executor| !executor.is_callable())
        {
            set_pending_type_error(cx, "the executor of a promise is not a function");
            return std::ptr::null_mut();
        }
        let ctx = &mut cx.state().ctx;
        let (promise, functions) = JsPromise::new_pending(ctx);
        let promise = JsObject::from(promise);
        let pair = JsArray::from_iter(
            [
                functions.resolve.clone().into(),
                functions.reject.clone().into(),
            ],
            ctx,
        );
        let made = promise_resolvers(ctx)
            .set(&promise, pair.into(), ctx)
            .map(|_| ());
        // An executor that throws rejects the promise with what it threw, as `new Promise` does.
        let called = made.and_then(|()| match executor {
            Some(executor) => {
                let arguments = [
                    functions.resolve.clone().into(),
                    functions.reject.clone().into(),
                ];
                match executor.call(&JsValue::undefined(), &arguments, ctx) {
                    Ok(_) => Ok(()),
                    Err(error) => error.into_opaque(ctx).and_then(|reason| {
                        functions
                            .reject
                            .call(&JsValue::undefined(), &[reason], ctx)
                            .map(|_| ())
                    }),
                }
            },
            None => Ok(()),
        });
        match called {
            Ok(()) => object_to_raw(&promise),
            Err(error) => {
                set_pending(cx, error);
                std::ptr::null_mut()
            },
        }
    }

    /// Calls the resolving function at `index` (0 resolves, 1 rejects) of a promise that
    /// [`NewPromiseObject`] made, with `value`.
    ///
    /// # Safety
    /// The handles must hold a live object and a live value.
    unsafe fn settle_promise(
        cx: &mut JSContext,
        promise: HandleObject,
        index: u32,
        value: HandleValue,
    ) -> bool {
        // SAFETY: the handles hold a live object and a live value.
        let (promise, value) = unsafe { (object_of(promise), from_jsval(value.get())) };
        let ctx = &mut cx.state().ctx;
        let pair = match promise_resolvers(ctx).get(&promise, ctx) {
            Ok(pair) => pair,
            Err(error) => {
                set_pending(cx, error);
                return false;
            },
        };
        let Some(pair) = pair.as_object() else {
            set_pending_type_error(
                cx,
                "the stand-in resolves and rejects only the promises that NewPromiseObject made",
            );
            return false;
        };
        let called = pair.get(index, ctx).and_then(|function| {
            let function = function
                .as_callable()
                .expect("NewPromiseObject keeps the resolving functions")
                .clone();
            function.call(&JsValue::undefined(), &[value], ctx)
        });
        match called {
            Ok(_) => true,
            Err(error) => {
                set_pending(cx, error);
                false
            },
        }
    }

    /// Resolves a promise that [`NewPromiseObject`] made with `resolutionValue`, as its resolving function
    /// `resolve` does: a promise or a thenable is followed, and a promise that is settled already, or
    /// resolved with another, stays as it is. Returns false, with a `TypeError` pending, for a promise that
    /// `NewPromiseObject` did not make (a stand-in's limit: SpiderMonkey resolves any promise).
    ///
    /// # Safety
    /// `promiseObj` must hold a live promise and `resolutionValue` a live value.
    pub unsafe fn ResolvePromise(
        cx: &mut JSContext,
        promiseObj: HandleObject,
        resolutionValue: HandleValue,
    ) -> bool {
        // SAFETY: as for this function.
        unsafe { settle_promise(cx, promiseObj, 0, resolutionValue) }
    }

    /// Rejects a promise that [`NewPromiseObject`] made with `rejectionValue`, as its resolving function
    /// `reject` does. Returns false, with a `TypeError` pending, for a promise that `NewPromiseObject` did
    /// not make.
    ///
    /// # Safety
    /// `promiseObj` must hold a live promise and `rejectionValue` a live value.
    pub unsafe fn RejectPromise(
        cx: &mut JSContext,
        promiseObj: HandleObject,
        rejectionValue: HandleValue,
    ) -> bool {
        // SAFETY: as for this function.
        unsafe { settle_promise(cx, promiseObj, 1, rejectionValue) }
    }

    /// `Promise.resolve(resolutionValue)` with the realm's original `Promise`: the value itself if it is a
    /// promise of that constructor, else a new promise that is resolved with it (and so follows a
    /// thenable). Returns null, with the exception pending, if that throws (a `then` getter that throws
    /// rejects the promise instead, as the language says).
    ///
    /// # Safety
    /// `resolutionValue` must hold a live value. As on SpiderMonkey, the result must be rooted before
    /// anything else can allocate.
    pub unsafe fn CallOriginalPromiseResolve(
        cx: &mut JSContext,
        resolutionValue: HandleValue,
    ) -> *mut JSObject {
        // SAFETY: the handle holds a live value.
        let value = unsafe { from_jsval(resolutionValue.get()) };
        match JsPromise::resolve(value, &mut cx.state().ctx) {
            Ok(promise) => object_to_raw(&JsObject::from(promise)),
            Err(error) => {
                set_pending(cx, error);
                std::ptr::null_mut()
            },
        }
    }

    /// `Promise.reject(rejectionValue)` with the realm's original `Promise`: a new promise that is
    /// rejected with the value. The engine's rejection hook is told, as for any promise rejected with no
    /// handler.
    ///
    /// # Safety
    /// `rejectionValue` must hold a live value. As on SpiderMonkey, the result must be rooted before
    /// anything else can allocate.
    pub unsafe fn CallOriginalPromiseReject(
        cx: &mut JSContext,
        rejectionValue: HandleValue,
    ) -> *mut JSObject {
        // SAFETY: the handle holds a live value.
        let reason = unsafe { from_jsval(rejectionValue.get()) };
        match JsPromise::reject(JsError::from_opaque(reason), &mut cx.state().ctx) {
            Ok(promise) => object_to_raw(&JsObject::from(promise)),
            Err(error) => {
                set_pending(cx, error);
                std::ptr::null_mut()
            },
        }
    }

    /// The state of a promise.
    ///
    /// # Safety
    /// `promise` must hold a live object.
    ///
    /// # Panics
    /// If the object is not a promise (SpiderMonkey asserts that it is one).
    pub unsafe fn GetPromiseState(promise: HandleObject) -> PromiseState {
        // SAFETY: the handle holds a live object.
        let promise = unsafe { object_of(promise) };
        match JsPromise::from_object(promise)
            .expect("GetPromiseState is given a promise")
            .state()
        {
            boa_engine::builtins::promise::PromiseState::Pending => PromiseState::Pending,
            boa_engine::builtins::promise::PromiseState::Fulfilled(_) => PromiseState::Fulfilled,
            boa_engine::builtins::promise::PromiseState::Rejected(_) => PromiseState::Rejected,
        }
    }

    /// Makes the location `vp` a root until [`RemoveRawValueRoot`]: the value in it is kept alive
    /// even if `vp` is in an object that the collector traces. Returns true. `name` is not used.
    ///
    /// On Boa the root is a counted handle in a table of the thread, made now; a write to a
    /// stand-in slot (`Heap::set`) is followed, a write through the pointer is not.
    ///
    /// # Safety
    /// `vp` must point at a live `JSVal` that holds a live value, and must stay valid until the
    /// root is removed or the runtime ends.
    pub unsafe fn AddRawValueRoot(_cx: &JSContext, vp: *mut Value, _name: *const c_char) -> bool {
        // SAFETY: as for the caller.
        unsafe { roots::add(vp) }
    }

    /// Ends the root that [`AddRawValueRoot`] made at `vp`. Nothing happens if there is none.
    ///
    /// # Safety
    /// None needed beyond a live context; `unsafe` as on SpiderMonkey.
    pub unsafe fn RemoveRawValueRoot(_cx: &JSContext, vp: *mut Value) {
        roots::remove(vp);
    }

    /// # Safety
    /// The handle must hold a live object.
    unsafe fn object_of(handle: HandleObject) -> JsObject {
        let pointer = std::ptr::NonNull::new(handle.get()).expect("the object is not null");
        // SAFETY: the caller promises that the object is alive.
        unsafe { super::super::object::object_from_raw(pointer) }
    }
}
