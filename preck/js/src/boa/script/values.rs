// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The names of `mozjs` that files of several areas of `script` lack, and that issue 9 of
//! `docs/design/boa-swap/milestone-4.md` adds (section 6.1 of that document says who waits for each).
//!
//! Each submodule is one module of `js`, and `jsapi.rs`, `jsval.rs`, `glue.rs` and `rust.rs` re-export it with a
//! glob (decision D4), so a name is at the path that `mozjs` has it at:
//!
//! | `mozjs` path | Names |
//! | --- | --- |
//! | `js::jsapi` | `Handle`, `HandleObject`, `HandleValue`, `HandleId`, `HandleString` and the `Mutable` forms (the raw handles of the C++ interface; here the same types as `js::gc`'s, because `Handle::from_raw` is the identity); `CallArgs`; `JSErrNum`; `IsConstructor`; `ClippedTime`; `CompilationType` |
//! | `js::jsval` | `PrivateValue`, and `JSVal::to_private` |
//! | `js::glue` | `UnwrapObjectStatic` |
//! | `js::rust` | `IntoHandle`, `IntoMutableHandle`; `ScriptedCaller` and `describe_scripted_caller`; `ErrorInfo` and `error_info_from_exception_stack` |
//! | `js::rust::wrappers2` | `GetArrayLength`, `SameValue`, `Construct1`, `JS_ParseJSON`, `JS_HasOwnPropertyById`, `JS_DefineProperty`, `JS_GetPrototype`, `JS_SetPrototype`, the dates (`NewDateObject`, `ObjectIsDate`, `DateGetMsecSinceEpoch`) |
//!
//! Not names of `mozjs`, and so offered on Boa only: [`jsapi::NativeCall`], which owns the values that a
//! [`jsapi::CallArgs`] points at (a native function of Boa is given a slice, not SpiderMonkey's `vp`), and
//! [`rust::error_info_from_error_object`], which stands where `script` reads a `JSErrorReport`. The list of
//! what is different from `mozjs` is in `docs/design/boa-swap/stand-in-slice-1.md`.

/// `js::jsapi`.
pub mod jsapi {
    use std::ptr::NonNull;

    use boa_engine::JsValue;
    use boa_engine::object::JsObject;

    use crate::boa::context::JSContext;
    use crate::boa::gc::Heap;
    // The raw handles of `mozjs::jsapi`. On Boa a raw handle and a safe one are the same type: `Handle::from_raw`
    // is the identity (`gc.rs`), so code that converts one into the other is one text for both engines.
    pub use crate::boa::gc::{
        Handle, HandleId, HandleObject, HandleString, HandleValue, MutableHandle, MutableHandleId,
        MutableHandleObject, MutableHandleString, MutableHandleValue,
    };
    use crate::boa::jsapi::JSObject;
    use crate::boa::jsval::{JSVal, ObjectValue};
    use crate::boa::object::{object_from_raw, object_to_raw};
    use crate::boa::value::{from_jsval, to_jsval};

    /// `JS::CallArgs`'s `rval()` is a raw handle that `MutableHandle::from_raw` makes the safe one of. On Boa a
    /// raw handle is the same type, so it gives the handle back; it is `unsafe` as on SpiderMonkey, where the raw
    /// handle may point anywhere.
    impl<'a, T> MutableHandle<'a, T> {
        /// The mutable handle that `handle` is.
        ///
        /// # Safety
        /// As on SpiderMonkey: `handle` must be a handle to a rooted location that is alive.
        #[must_use]
        pub unsafe fn from_raw(handle: MutableHandle<'a, T>) -> Self {
            handle
        }
    }

    /// The kinds of error that `script` gives a proxy's trap to report (`JS::ObjectOpResult::code_`): the names
    /// and the numbers of `mozjs` for the ones that the scripting crates use. Boa has no table of messages, so
    /// the number is what a trap writes into the result and nothing reads it; a name that a file of `script`
    /// needs and is not here is added with its number from `mozjs`.
    #[repr(u32)]
    #[derive(Debug, Copy, Clone, Hash, PartialEq, Eq)]
    pub enum JSErrNum {
        /// `JSMSG_READ_ONLY`.
        JSMSG_READ_ONLY = 9,
        /// `JSMSG_CANT_SET_PROTO`.
        JSMSG_CANT_SET_PROTO = 75,
        /// `JSMSG_CANT_DEFINE_WINDOW_ELEMENT`.
        JSMSG_CANT_DEFINE_WINDOW_ELEMENT = 643,
        /// `JSMSG_CANT_DELETE_WINDOW_ELEMENT`.
        JSMSG_CANT_DELETE_WINDOW_ELEMENT = 644,
        /// `JSMSG_CANT_DEFINE_WINDOW_NAMED_PROPERTY`.
        JSMSG_CANT_DEFINE_WINDOW_NAMED_PROPERTY = 645,
        /// `JSMSG_CANT_DELETE_WINDOW_NAMED_PROPERTY`.
        JSMSG_CANT_DELETE_WINDOW_NAMED_PROPERTY = 646,
        /// `JSMSG_CANT_PREVENT_EXTENSIONS`.
        JSMSG_CANT_PREVENT_EXTENSIONS = 647,
        /// `JSMSG_WASM_ERROR_CONSUMING_RESPONSE`.
        JSMSG_WASM_ERROR_CONSUMING_RESPONSE = 687,
    }

    /// What a piece of script is compiled as, for the check of the content security policy (`JS::CompilationType`).
    #[repr(i32)]
    #[derive(Debug, Copy, Clone, Hash, PartialEq, Eq)]
    pub enum CompilationType {
        /// `eval(..)` called directly.
        DirectEval = 0,
        /// `eval(..)` called by another name.
        IndirectEval = 1,
        /// The `Function` constructor.
        Function = 2,
        /// None of the above.
        Undefined = 3,
    }

    /// A time as a number of milliseconds since the epoch, or `NaN` for no time (`JS::ClippedTime`).
    #[repr(C)]
    #[derive(Debug, Copy, Clone, PartialEq)]
    pub struct ClippedTime {
        /// The milliseconds.
        pub t: f64,
    }

    /// Whether `obj` is a constructor: a function that `new` may be applied to. Null is not.
    ///
    /// # Safety
    /// `obj` must be null or point to a live object.
    pub unsafe fn IsConstructor(obj: *mut JSObject) -> bool {
        match NonNull::new(obj) {
            // SAFETY: the caller promises that the object is alive.
            Some(obj) => unsafe { object_from_raw(obj) }.is_constructor(),
            None => false,
        }
    }

    /// The values of one call of a native function, rooted: its callee, its `this`, its arguments, its
    /// `new.target` when it is a construction, and the slot for the result. A [`CallArgs`] points into it, so it
    /// must live as long as any copy of the `CallArgs` is used.
    ///
    /// Not a name of `mozjs`. On SpiderMonkey a native function is given `vp` and `argc` and builds a `CallArgs` from
    /// them (`CallArgs::from_vp`); a native function of Boa is given `this`, a slice of arguments and the context,
    /// so the values are copied into slots that something roots, and the result is read back with
    /// [`NativeCall::result`] when the function that was given the `CallArgs` returns.
    pub struct NativeCall {
        callee: Heap<JSVal>,
        this: Heap<JSVal>,
        new_target: Heap<JSVal>,
        rval: Heap<JSVal>,
        args: Vec<Heap<JSVal>>,
        undefined: Heap<JSVal>,
        constructing: bool,
    }

    impl NativeCall {
        /// The call of `callee` with `this` and `args`; with `new_target`, it is a construction. Every value has a
        /// `JSVal`, so the result is always `Some`. The result is boxed because a `CallArgs` holds its address.
        #[must_use]
        pub fn new(
            cx: &mut JSContext,
            callee: &JsObject,
            this: &JsValue,
            args: &[JsValue],
            new_target: Option<&JsValue>,
        ) -> Option<Box<NativeCall>> {
            let mut call = Box::new(NativeCall {
                callee: Heap::default(),
                this: Heap::default(),
                new_target: Heap::default(),
                rval: Heap::default(),
                args: Vec::with_capacity(args.len()),
                undefined: Heap::default(),
                constructing: new_target.is_some(),
            });
            call.callee.set(ObjectValue(object_to_raw(callee)));
            call.this.set(to_jsval(cx, this)?);
            if let Some(new_target) = new_target {
                call.new_target.set(to_jsval(cx, new_target)?);
            }
            for value in args {
                let slot = Heap::default();
                // The value is rooted by the slot before anything else can allocate.
                slot.set(to_jsval(cx, value)?);
                call.args.push(slot);
            }
            Some(call)
        }

        /// The arguments, for the function that is called.
        ///
        /// # Safety
        /// The `NativeCall` must outlive every copy of the returned [`CallArgs`] (it is `Copy`, and holds the
        /// address of this call, not a borrow of it), and must not be moved: keep the `Box` that
        /// [`NativeCall::new`] gave. As with `CallArgs::from_vp` of `mozjs`, which is `unsafe` for the same
        /// reason.
        #[must_use]
        pub unsafe fn args(&self) -> CallArgs {
            CallArgs {
                call: self,
                argc_: u32::try_from(self.args.len()).expect("fewer than 2^32 arguments"),
            }
        }

        /// What the function wrote through [`CallArgs::rval`]: `undefined` if it wrote nothing.
        #[must_use]
        pub fn result(&self) -> JsValue {
            // SAFETY: the slot roots the value that it holds.
            unsafe { from_jsval(self.rval.get()) }
        }
    }

    /// The arguments of a call, as `JS::CallArgs`: the arguments, `this`, the callee, `new.target` and the place for
    /// the result. It is `Copy`, as the type of `mozjs` is, and points into a [`NativeCall`].
    ///
    /// The handles that it gives are the raw handles of this module, which are `js::gc`'s (`Handle::from_raw` is the
    /// identity), and are good for as long as the `NativeCall` is.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct CallArgs {
        call: *const NativeCall,
        /// The number of arguments.
        pub argc_: u32,
    }

    impl CallArgs {
        fn call(&self) -> &NativeCall {
            // SAFETY: a `CallArgs` is made by `NativeCall::args`, and the call lives as long as its arguments are
            // used (the documentation of `NativeCall`).
            unsafe { &*self.call }
        }

        /// The argument at `i`, or `undefined` if the call had fewer.
        #[must_use]
        pub fn get(&self, i: u32) -> HandleValue<'_> {
            let call = self.call();
            let slot = call.args.get(i as usize).unwrap_or(&call.undefined);
            // SAFETY: the slot is alive as long as the call, which is boxed and not changed after it is made.
            unsafe { slot.handle() }
        }

        /// The argument at `i`.
        ///
        /// # Panics
        /// If the call had fewer arguments.
        #[must_use]
        pub fn index(&self, i: u32) -> HandleValue<'_> {
            assert!(i < self.argc_, "the call has {} arguments", self.argc_);
            self.get(i)
        }

        /// The argument at `i`, to write.
        ///
        /// # Panics
        /// If the call had fewer arguments.
        #[must_use]
        pub fn index_mut(&self, i: u32) -> MutableHandleValue<'_> {
            assert!(i < self.argc_, "the call has {} arguments", self.argc_);
            let slot = &self.call().args[i as usize];
            // SAFETY: the value of a `Heap` is the value of a rooting slot, and it is alive as long as the call.
            unsafe { MutableHandle::from_marked_location(slot.get_unsafe()) }
        }

        /// The place for the result.
        #[must_use]
        pub fn rval(&self) -> MutableHandleValue<'_> {
            // SAFETY: as for `index_mut`.
            unsafe { MutableHandle::from_marked_location(self.call().rval.get_unsafe()) }
        }

        /// `this`.
        #[must_use]
        pub fn thisv(&self) -> HandleValue<'_> {
            // SAFETY: as for `get`.
            unsafe { self.call().this.handle() }
        }

        /// The function that is called, as a value.
        #[must_use]
        pub fn calleev(&self) -> HandleValue<'_> {
            // SAFETY: as for `get`.
            unsafe { self.call().callee.handle() }
        }

        /// The function that is called.
        #[must_use]
        pub fn callee(&self) -> *mut JSObject {
            self.call().callee.get().to_object()
        }

        /// Whether the function was called with `new`.
        #[must_use]
        pub fn is_constructing(&self) -> bool {
            self.call().constructing
        }

        /// `new.target`.
        ///
        /// # Panics
        /// If the call is not a construction.
        #[must_use]
        pub fn new_target(&self) -> MutableHandleValue<'_> {
            assert!(self.is_constructing(), "the call is not a construction");
            // SAFETY: as for `index_mut`.
            unsafe { MutableHandle::from_marked_location(self.call().new_target.get_unsafe()) }
        }
    }
}

/// `js::jsval`.
pub mod jsval {
    use std::ffi::c_void;

    use crate::boa::jsval::{DoubleValue, JSVal};

    /// A pointer that a native function keeps in a slot of an object, as `JSVal` (`JS::PrivateValue`). It is not
    /// a value that script can see, and it keeps nothing alive. As on SpiderMonkey it is the pointer shifted
    /// right by one bit and read as the bits of a double, so a `JSVal` that holds one answers `is_double`.
    ///
    /// # Panics
    /// If the pointer does not fit in 48 bits, which every address of a user space does.
    #[must_use]
    pub fn PrivateValue(o: *const c_void) -> JSVal {
        let bits = o as usize as u64;
        assert!(bits >> 48 == 0, "a private pointer fits in 48 bits: {o:p}");
        debug_assert!(
            bits & 1 == 0,
            "a private pointer is even, or it loses its low bit: {o:p}"
        );
        DoubleValue(f64::from_bits(bits >> 1))
    }

    impl JSVal {
        /// The pointer that [`PrivateValue`] made this value of.
        ///
        /// # Panics
        /// If the value is not a double, which is what a private value is.
        #[must_use]
        pub fn to_private(&self) -> *const c_void {
            assert!(self.is_double(), "a private value is a double");
            ((self.asBits() << 1) as usize) as *const c_void
        }
    }
}

/// `js::glue`.
pub mod glue {
    use crate::boa::jsapi::JSObject;

    /// The object that `obj` is a wrapper of, with no check of who asks: `obj` itself on Boa, which has no
    /// wrappers between compartments (`js::rust::wrappers2::JS_WrapObject` does nothing either).
    ///
    /// # Safety
    /// `obj` must be null or point to a live object.
    #[must_use]
    pub unsafe fn UnwrapObjectStatic(obj: *mut JSObject) -> *mut JSObject {
        obj
    }
}

/// `js::rust`.
pub mod rust {

    use boa_engine::builtins::error::Error as ErrorObject;
    use boa_engine::{Context, JsError, JsValue, js_string};

    use crate::boa::context::JSContext;
    use crate::boa::gc::{Handle, HandleObject, MutableHandle, MutableHandleValue};
    use crate::boa::object::object_from_raw;
    use crate::boa::value::to_jsval;

    /// Makes the raw handle of C++ out of a handle: `mozjs::rust::IntoHandle`. On Boa a raw handle is the handle
    /// (`js::jsapi::Handle` is `js::gc::Handle`), so each conversion gives the handle back.
    pub trait IntoHandle<'a> {
        /// What the handle points at.
        type Target;

        /// The raw handle.
        fn into_handle(self) -> Handle<'a, Self::Target>;
    }

    impl<'a, T> IntoHandle<'a> for Handle<'a, T> {
        type Target = T;

        fn into_handle(self) -> Handle<'a, T> {
            self
        }
    }

    /// Makes the raw mutable handle of C++ out of a mutable handle: `mozjs::rust::IntoMutableHandle`, as
    /// [`IntoHandle`].
    pub trait IntoMutableHandle<'a> {
        /// What the handle points at.
        type Target;

        /// The raw handle.
        fn into_handle_mut(self) -> MutableHandle<'a, Self::Target>;
    }

    impl<'a, T> IntoMutableHandle<'a> for MutableHandle<'a, T> {
        type Target = T;

        fn into_handle_mut(self) -> MutableHandle<'a, T> {
            self
        }
    }

    /// Where script that is running was called from (`mozjs::rust::ScriptedCaller`).
    #[derive(Debug, Default)]
    pub struct ScriptedCaller {
        /// The name of the file or the URL of the script.
        pub filename: String,
        /// The line, counted from 1.
        pub line: u32,
        /// The column, counted from 0.
        pub col: u32,
    }

    /// The innermost piece of script that is running, as the place that it is at: the file, the line and the column
    /// (counted from 0, as `mozjs` gives it). `Err(())` if no script is running, or none that has a source. This is
    /// what `window.open` and the error report ask.
    ///
    /// # Errors
    /// `Err(())` when there is no scripted caller.
    #[allow(clippy::result_unit_err)]
    pub fn describe_scripted_caller(cx: &JSContext) -> Result<ScriptedCaller, ()> {
        // SAFETY: the caller holds a `&JSContext`, so no `&mut JSContext` is in use; the stack of calls is read and
        // nothing runs.
        let ctx: &Context = unsafe { &(*cx.raw_cx_no_gc()).ctx };
        for frame in ctx.stack_trace() {
            let location = frame.position();
            let Some(position) = location.position else {
                continue;
            };
            let filename = location.path.to_string();
            if filename.is_empty() || is_no_file(&filename) {
                continue;
            }
            return Ok(ScriptedCaller {
                filename,
                line: position.line_number(),
                col: position.column_number().saturating_sub(1),
            });
        }
        Err(())
    }

    /// Whether Boa's name of a frame's source says that it has no file, as a native function, `eval`'s code and
    /// `JSON.parse` have none. The empty name is that of a script that was compiled without one (WebDriver, the
    /// embedder), which is a script like any other.
    pub(crate) fn is_no_file(name: &str) -> bool {
        ["native", "eval at", "unknown at", "json at"]
            .iter()
            .any(|none| name.starts_with(none))
    }

    /// One call of the stack of calls, as `console.trace()` shows it.
    #[derive(Debug)]
    pub struct StackEntry {
        /// The name of the function, or `<anonymous>`.
        pub function_name: String,
        /// The name of the file or the URL of the script.
        pub filename: String,
        /// The line, counted from 1.
        pub line: u32,
        /// The column, counted from 1.
        pub col: u32,
    }

    /// The calls of script that are running, the innermost first, at most `max` of them. A call of a native function
    /// is left out, and so is `eval`'s own code, which has no file. Not a name of `mozjs`: it stands where `script`
    /// walks the saved frames of a `CapturedJSStack`.
    #[must_use]
    pub fn capture_stack(cx: &JSContext, max: usize) -> Vec<StackEntry> {
        // SAFETY: as in `describe_scripted_caller`.
        let ctx: &Context = unsafe { &(*cx.raw_cx_no_gc()).ctx };
        ctx.stack_trace()
            .filter_map(|frame| {
                let location = frame.position();
                let position = location.position?;
                let filename = location.path.to_string();
                if is_no_file(&filename) {
                    return None;
                }
                let function_name = location.function_name.to_std_string_escaped();
                Some(StackEntry {
                    // Boa calls a script's own code `<main>`; it is in no function.
                    function_name: if function_name.is_empty() || function_name == "<main>" {
                        String::from("<anonymous>")
                    } else {
                        function_name
                    },
                    filename,
                    line: position.line_number(),
                    col: position.column_number(),
                })
            })
            .take(max)
            .collect()
    }

    /// The promises that are rejected while a script of the file `filename` runs are not told to the host from now
    /// on, and an exception that its code throws is reported as muted ([`ErrorInfo::muted_errors`]), also code that
    /// it made with `eval` or `new Function`: the script has muted errors (a classic script of another origin), and
    /// HTML's `HostPromiseRejectionTracker` returns at once for it. Boa keeps no such flag on a script, so the
    /// file's name stands for the script. Not a name of `mozjs`, which has the flag in its compile options.
    pub fn mute_rejections_of(cx: &mut JSContext, filename: &str) {
        if let Some(hooks) = crate::boa::jobs::hooks_of(&cx.state().ctx) {
            hooks.mute(&mut cx.state().ctx, filename);
        }
    }

    /// An uncaught exception, as the page's error handler is told of it (`mozjs::rust::ErrorInfo`).
    #[derive(Clone, Debug, Default)]
    pub struct ErrorInfo {
        /// The message.
        pub message: String,
        /// The file or URL. Empty if the engine did not record where the error was made.
        pub filename: String,
        /// The line, counted from 1; 0 if not recorded.
        pub line: u32,
        /// The column, counted from 1; 0 if not recorded.
        pub col: u32,
        /// Whether the code that threw the error belongs to a script whose errors are muted
        /// ([`mute_rejections_of`]), so that the page may be told nothing of it. It does not go by `filename`, which
        /// is another script's for the code of `eval`. Only [`error_info_from_exception_stack`] sets it.
        pub muted_errors: bool,
    }

    /// The message of an exception value: the `message` of an error object, and `uncaught exception: ` and the
    /// value as a string for anything else, as SpiderMonkey's report has it.
    fn message_of(ctx: &mut Context, value: &JsValue) -> String {
        if let Some(object) = value.as_object() &&
            object.is::<ErrorObject>()
        {
            return object
                .get(js_string!("message"), ctx)
                .and_then(|message| message.to_string(ctx))
                .map(|message| message.to_std_string_escaped())
                .unwrap_or_default();
        }
        // `ToString` throws for a symbol; SpiderMonkey's report has its descriptive text.
        let text = match value.as_symbol() {
            Some(symbol) => Ok(symbol.descriptive_string()),
            None => value.to_string(ctx),
        };
        let text = text
            .map(|text| text.to_std_string_escaped())
            .unwrap_or_else(|_| String::from("<a value that has no string>"));
        format!("uncaught exception: {text}")
    }

    /// The report of `object` if it is an error object (`Error`, `TypeError` and the like): its message, and the
    /// place where it was made, or where it was first thrown if the engine made it. The `filename` is empty and the
    /// `line` and `col` are 0 if Boa recorded no place in a file. Not a name of `mozjs`: it stands where `script`
    /// reads a `JSErrorReport` with `borrowed_error_report` and `JS_ErrorFromException`, which a Boa error has no
    /// counterpart of.
    #[must_use]
    pub fn error_info_from_error_object(
        cx: &mut JSContext,
        object: HandleObject,
    ) -> Option<ErrorInfo> {
        let pointer = std::ptr::NonNull::new(object.get())?;
        // SAFETY: the handle holds a live object.
        let object = unsafe { object_from_raw(pointer) };
        if !object.is::<ErrorObject>() {
            return None;
        }
        let value = JsValue::from(object);
        // The error object carries the calls that it was made in, which `from_opaque` takes back out of it.
        let (filename, line, col) = crate::boa::modules::parse_place(&mut cx.state().ctx, &value)
            .or_else(|| place_of(&JsError::from_opaque(value.clone())))
            .unwrap_or_default();
        let message = message_of(&mut cx.state().ctx, &value);
        Some(ErrorInfo {
            message,
            filename,
            line,
            col,
            muted_errors: false,
        })
    }

    /// Where `error` was thrown: the file, the line and the column of the innermost call that is in a named file.
    /// Boa keeps this in the error's backtrace, which only its `Display` gives: after the value, a line
    /// `    at function (file:line:column)` for each call, the innermost first. `eval`'s own code has no file, so
    /// the place is then that of the call of `eval`.
    fn place_of(error: &JsError) -> Option<(String, u32, u32)> {
        let text = error.to_string();
        let lines: Vec<&str> = text.lines().collect();
        let calls = lines
            .iter()
            .rev()
            .take_while(|line| line.starts_with("    at "))
            .count();
        lines[lines.len() - calls..].iter().find_map(|line| {
            let (_, place) = line.strip_suffix(')')?.rsplit_once(" (")?;
            let (place, col) = place.rsplit_once(':')?;
            let (file, line) = place.rsplit_once(':')?;
            if is_no_file(file) {
                return None;
            }
            Some((file.to_owned(), line.parse().ok()?, col.parse().ok()?))
        })
    }

    /// Takes the pending exception off the context, gives its value in `rval`, and tells what it says
    /// (`mozjs::rust::error_info_from_exception_stack`). `None` if no exception is pending, or if it cannot be
    /// reported (an engine error that script cannot catch); the exception is taken off the context either way, as it
    /// is on SpiderMonkey.
    pub fn error_info_from_exception_stack(
        cx: &mut JSContext,
        mut rval: MutableHandleValue,
    ) -> Option<ErrorInfo> {
        let error = cx.take_pending()?;
        let (filename, line, col) = place_of(&error).unwrap_or_default();
        let muted_errors = crate::boa::jobs::hooks_of(&cx.state().ctx)
            .is_some_and(|hooks| hooks.threw_muted(&error));
        let value = error.into_opaque(&mut cx.state().ctx).ok()?;
        let message = message_of(&mut cx.state().ctx, &value);
        // A module that was not parsed: the calls are those of whoever throws its error on.
        let (filename, line, col) = crate::boa::modules::parse_place(&mut cx.state().ctx, &value)
            .unwrap_or((filename, line, col));
        let Some(raw) = to_jsval(cx, &value) else {
            cx.clear_pending();
            return None;
        };
        rval.set(raw);
        Some(ErrorInfo {
            message,
            filename,
            line,
            col,
            muted_errors,
        })
    }
}

/// `js::gc`. Empty: issue 1's `gc.rs` re-exports it with a glob (decision D4), and no name of issue 9 is in it yet.
pub mod gc {}

/// `js::rust::wrappers2`.
pub mod wrappers2 {
    use std::ffi::{CStr, c_char};

    use boa_engine::builtins::object::OrdinaryObject;
    use boa_engine::object::JsObject;
    use boa_engine::object::builtins::JsDate;
    use boa_engine::property::{PropertyDescriptor as BoaPropertyDescriptor, PropertyKey};
    use boa_engine::{JsNativeError, JsString, JsValue, js_string};

    use super::jsapi::ClippedTime;
    use crate::boa::callbacks::jsapi::HandleValueArray;
    use crate::boa::context::JSContext;
    use crate::boa::gc::{
        HandleId, HandleObject, HandleValue, MutableHandleObject, MutableHandleValue,
    };
    use crate::boa::jsapi::{JSObject, JSPROP_ENUMERATE, JSPROP_PERMANENT, JSPROP_READONLY};
    use crate::boa::object::{id_to_key, object_from_raw, object_to_raw};
    use crate::boa::value::{from_jsval, set_pending, set_pending_type_error, to_jsval};

    /// The object that a handle holds.
    ///
    /// # Safety
    /// The handle must hold a live object, which is not null.
    unsafe fn object_of(handle: HandleObject) -> JsObject {
        let pointer = std::ptr::NonNull::new(handle.get()).expect("the object is not null");
        // SAFETY: as for the caller.
        unsafe { object_from_raw(pointer) }
    }

    /// The length of an array or of anything that has a `length`: `ToLength(obj.length)`, in `*lengthp`. Returns
    /// false, with an exception pending, if reading it fails.
    ///
    /// # Safety
    /// `obj` must hold a live object and `lengthp` must be writable.
    pub unsafe fn GetArrayLength(cx: &mut JSContext, obj: HandleObject, lengthp: *mut u32) -> bool {
        // SAFETY: the handle holds a live object.
        let object = unsafe { object_of(obj) };
        let ctx = &mut cx.state().ctx;
        match object
            .get(js_string!("length"), ctx)
            .and_then(|length| length.to_length(ctx))
        {
            Ok(length) => {
                // SAFETY: the caller promises a writable `lengthp`. An array has at most `u32::MAX` items.
                unsafe { *lengthp = u32::try_from(length).unwrap_or(u32::MAX) };
                true
            },
            Err(error) => {
                set_pending(cx, error);
                false
            },
        }
    }

    /// Whether the two values are the same by `SameValue` of the standard (`Object.is`), in `*same`.
    ///
    /// # Safety
    /// The handles must hold live values and `same` must be writable.
    pub unsafe fn SameValue(
        _cx: &crate::boa::context::JSContext,
        v1: HandleValue,
        v2: HandleValue,
        same: *mut bool,
    ) -> bool {
        // SAFETY: the handles hold live values, and the caller promises a writable `same`.
        unsafe {
            *same = JsValue::same_value(&from_jsval(v1.get()), &from_jsval(v2.get()));
        }
        true
    }

    /// Constructs a new object with `fun` as the constructor and the values of `args` as the arguments (`new
    /// fun(..args)`), in `*objp`. Returns false, with an exception pending, if `fun` is not a constructor or throws.
    ///
    /// # Safety
    /// `fun` and the values of `args` must be live, `args` must point at `length_` values, and `objp` must be
    /// the handle of a rooted slot.
    pub unsafe fn Construct1(
        cx: &mut JSContext,
        fun: HandleValue,
        args: *const HandleValueArray,
        mut objp: MutableHandleObject,
    ) -> bool {
        // SAFETY: the caller promises that the handles and the values of `args` are live.
        let (fun, args) = unsafe {
            let list = &*args;
            let values: Vec<JsValue> = if list.length_ == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(list.elements_, list.length_)
                    .iter()
                    .map(|value| from_jsval(*value))
                    .collect()
            };
            (from_jsval(fun.get()), values)
        };
        let Some(constructor) = fun.as_constructor() else {
            set_pending_type_error(cx, "the value that is constructed is not a constructor");
            return false;
        };
        match constructor.construct(&args, None, &mut cx.state().ctx) {
            Ok(object) => {
                objp.set(object_to_raw(&object));
                true
            },
            Err(error) => {
                set_pending(cx, error);
                false
            },
        }
    }

    /// Parses the `len` UTF-16 code units at `chars` as JSON (`JSON.parse`), in `vp`. Returns false, with a
    /// `SyntaxError` pending, if it is not JSON.
    ///
    /// It calls the `parse` that the realm's `JSON` has when it is called, which script can have replaced
    /// (SpiderMonkey's cannot be); milestone 4 runs no script, and capturing the function when the realm is made
    /// belongs to the realm's creation (issue 5 of the milestone).
    ///
    /// # Safety
    /// `chars` must point at `len` code units (it may be null if `len` is 0), and `vp` must be the handle of a
    /// rooted slot.
    pub unsafe fn JS_ParseJSON(
        cx: &mut JSContext,
        chars: *const u16,
        len: u32,
        mut vp: MutableHandleValue,
    ) -> bool {
        let units: &[u16] = if len == 0 {
            &[]
        } else {
            // SAFETY: the caller promises `len` code units at `chars`.
            unsafe { std::slice::from_raw_parts(chars, len as usize) }
        };
        let text = JsString::from(units);
        let ctx = &mut cx.state().ctx;
        let json = ctx.intrinsics().objects().json();
        let parsed =
            json.get(js_string!("parse"), ctx)
                .and_then(|parse| match parse.as_callable() {
                    Some(parse) => {
                        parse.call(&JsValue::from(json.clone()), &[JsValue::from(text)], ctx)
                    },
                    None => Err(JsNativeError::typ()
                        .with_message("JSON.parse is not a function")
                        .into()),
                });
        match parsed {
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

    /// Whether `obj` has the own property `id`, in `*foundp`. Returns false, with an exception pending, if asking
    /// fails (a proxy's trap that throws), or if `id` is the key that is nothing.
    ///
    /// # Safety
    /// `obj` and `id` must hold a live object and a live key, and `foundp` must be writable.
    pub unsafe fn JS_HasOwnPropertyById(
        cx: &mut JSContext,
        obj: HandleObject,
        id: HandleId,
        foundp: *mut bool,
    ) -> bool {
        // SAFETY: the handles hold a live object and a live key.
        let (object, key) = unsafe { (object_of(obj), id_to_key(id.get())) };
        let Some(key) = key else {
            set_pending_type_error(cx, "the key of a property is void");
            return false;
        };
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

    /// Defines the data property `name` on `obj` itself, with `value` and the attributes `attrs`
    /// (`JSPROP_ENUMERATE`, `JSPROP_READONLY`, `JSPROP_PERMANENT`): no setter of the prototype chain runs. Returns
    /// false, with an exception pending, if the object refuses.
    ///
    /// # Safety
    /// `name` must be a valid C string, and `obj` and `value` must hold a live object and a live value.
    pub unsafe fn JS_DefineProperty(
        cx: &mut JSContext,
        obj: HandleObject,
        name: *const c_char,
        value: HandleValue,
        attrs: u32,
    ) -> bool {
        // SAFETY: the caller promises a valid C string.
        let name = unsafe { CStr::from_ptr(name) };
        let key = PropertyKey::from(JsString::from(name.to_string_lossy().as_ref()));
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

    /// The prototype of `obj` (`Object.getPrototypeOf`, so a proxy's trap runs), in `result`: null if there is
    /// none. Returns false, with an exception pending, if asking fails.
    ///
    /// # Safety
    /// `obj` must hold a live object and `result` must be the handle of a rooted slot.
    pub unsafe fn JS_GetPrototype(
        cx: &mut JSContext,
        obj: HandleObject,
        mut result: MutableHandleObject,
    ) -> bool {
        // SAFETY: the handle holds a live object.
        let object = unsafe { object_of(obj) };
        let ctx = &mut cx.state().ctx;
        match OrdinaryObject::get_prototype_of(&JsValue::undefined(), &[JsValue::from(object)], ctx)
        {
            Ok(prototype) => {
                result.set(
                    prototype
                        .as_object()
                        .map_or(std::ptr::null_mut(), |prototype| object_to_raw(&prototype)),
                );
                true
            },
            Err(error) => {
                set_pending(cx, error);
                false
            },
        }
    }

    /// Sets the prototype of `obj` to `proto` (`Object.setPrototypeOf`; null is no prototype). Returns false, with an
    /// exception pending, if it cannot (the object is not extensible, or the change would make a cycle). Not in
    /// section 6.1's list of names; `constructor.rs`'s HTML constructor gives the element the prototype of
    /// `new.target` with it, as SpiderMonkey's text does.
    ///
    /// # Safety
    /// The handles must hold live objects (`proto` may be null).
    pub unsafe fn JS_SetPrototype(
        cx: &mut JSContext,
        obj: HandleObject,
        proto: HandleObject,
    ) -> bool {
        // SAFETY: the handle holds a live object.
        let object = unsafe { object_of(obj) };
        let proto = match std::ptr::NonNull::new(proto.get()) {
            // SAFETY: the handle holds a live object.
            Some(pointer) => JsValue::from(unsafe { object_from_raw(pointer) }),
            None => JsValue::null(),
        };
        let ctx = &mut cx.state().ctx;
        match OrdinaryObject::set_prototype_of(
            &JsValue::undefined(),
            &[JsValue::from(object), proto],
            ctx,
        ) {
            Ok(_) => true,
            Err(error) => {
                set_pending(cx, error);
                false
            },
        }
    }

    /// A new `Date` with the time `time`, in the current realm (`NaN` is an invalid date). The result is not
    /// rooted: root it before anything else can allocate. Null, with an exception pending, if it cannot be made.
    ///
    /// # Safety
    /// As on SpiderMonkey, the result must be rooted before anything else can allocate.
    pub unsafe fn NewDateObject(cx: &mut JSContext, time: ClippedTime) -> *mut JSObject {
        let ctx = &mut cx.state().ctx;
        let date = JsDate::new(ctx);
        match date.set_time(time.t, ctx) {
            Ok(_) => object_to_raw(&JsObject::from(date)),
            Err(error) => {
                set_pending(cx, error);
                std::ptr::null_mut()
            },
        }
    }

    /// Whether `obj` is a `Date`, in `*isDate`. Returns true: on Boa asking cannot fail.
    ///
    /// # Safety
    /// `obj` must hold a live object and `isDate` must be writable.
    pub unsafe fn ObjectIsDate(_cx: &mut JSContext, obj: HandleObject, isDate: *mut bool) -> bool {
        // SAFETY: the handle holds a live object, and the caller promises a writable `isDate`.
        unsafe { *isDate = JsDate::from_object(object_of(obj)).is_ok() };
        true
    }

    /// The time of the `Date` `obj` in milliseconds since the epoch, in `*msecSinceEpoch` (`NaN` for an invalid
    /// date). Returns false, with a `TypeError` pending, if `obj` is not a `Date`.
    ///
    /// # Safety
    /// `obj` must hold a live object and `msecSinceEpoch` must be writable.
    pub unsafe fn DateGetMsecSinceEpoch(
        cx: &mut JSContext,
        obj: HandleObject,
        msecSinceEpoch: *mut f64,
    ) -> bool {
        // SAFETY: the handle holds a live object.
        let object = unsafe { object_of(obj) };
        let result = JsDate::from_object(object)
            .and_then(|date| date.get_time(&mut cx.state().ctx))
            .map(|time| time.as_number().unwrap_or(f64::NAN));
        match result {
            Ok(time) => {
                // SAFETY: the caller promises a writable `msecSinceEpoch`.
                unsafe { *msecSinceEpoch = time };
                true
            },
            Err(error) => {
                set_pending(cx, error);
                false
            },
        }
    }
}
